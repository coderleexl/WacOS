//! Reversible opacity leases for this process's own X11 client windows.
//!
//! Preparation belongs on a worker. It requires an existing compositor owner;
//! this module never claims a compositor selection, redirects windows, changes
//! WM animation settings, or operates on another process's window. Geometry is
//! `[root_client_x, root_client_y, client_width, client_height]`, in physical px.
//!
//! A private per-lease property distinguishes a surviving window from a reused
//! XID. Short server grabs cover only identity/property transactions, preventing
//! destruction/reuse between validation and a write; no application rendering,
//! disk I/O, waiting for a compositor, or client enumeration occurs in a grab.

use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, GetPropertyReply, PropMode, Window};
use x11rb::protocol::ErrorKind;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const MAX_NODES: usize = 4096;
const MAX_PROPERTY_BYTES: u32 = 65536;
const ENUMERATION_BUDGET: Duration = Duration::from_secs(2);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn error(e: impl std::fmt::Display) -> String {
    format!("X11 window opacity: {e}")
}

fn destroyed(e: &ReplyError) -> bool {
    matches!(e, ReplyError::X11Error(e) if e.error_kind == ErrorKind::Window)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Property {
    Absent,
    Present {
        type_: Atom,
        format: u8,
        count: u32,
        bytes: Vec<u8>,
    },
}

impl Property {
    fn from_reply(reply: GetPropertyReply) -> Result<Self, String> {
        if reply.bytes_after != 0 {
            return Err(error(
                "property exceeds the bounded read; refusing to truncate it",
            ));
        }
        if reply.type_ == u32::from(AtomEnum::NONE) {
            return Ok(Self::Absent);
        }
        if !matches!(reply.format, 8 | 16 | 32)
            || reply.value.len() != reply.value_len as usize * usize::from(reply.format / 8)
        {
            return Err(error("malformed property format/length"));
        }
        Ok(Self::Present {
            type_: reply.type_,
            format: reply.format,
            count: reply.value_len,
            bytes: reply.value,
        })
    }

    fn zero_opacity() -> Self {
        Self::Present {
            type_: AtomEnum::CARDINAL.into(),
            format: 32,
            count: 1,
            bytes: 0_u32.to_ne_bytes().to_vec(),
        }
    }
}

struct Atoms {
    pid: Atom,
    name: Atom,
    utf8: Atom,
    opacity: Atom,
    token: Atom,
    clients: Atom,
    compositor: Atom,
}

impl Atoms {
    fn read(connection: &RustConnection, screen: usize) -> Result<Self, String> {
        let intern = |name: &[u8]| {
            connection
                .intern_atom(false, name)
                .map_err(error)?
                .reply()
                .map(|r| r.atom)
                .map_err(error)
        };
        Ok(Self {
            pid: intern(b"_NET_WM_PID")?,
            name: intern(b"_NET_WM_NAME")?,
            utf8: intern(b"UTF8_STRING")?,
            opacity: intern(b"_NET_WM_WINDOW_OPACITY")?,
            token: intern(b"_WACOS_GENIE_OPACITY_LEASE")?,
            clients: intern(b"_NET_CLIENT_LIST")?,
            compositor: intern(format!("_NET_WM_CM_S{screen}").as_bytes())?,
        })
    }
}

fn pid(connection: &RustConnection, atoms: &Atoms, window: Window) -> Result<Option<u32>, String> {
    let result = connection
        .get_property(false, window, atoms.pid, AtomEnum::CARDINAL, 0, 2)
        .map_err(error)?
        .reply();
    let reply = match result {
        Ok(reply) => reply,
        Err(e) if destroyed(&e) => return Ok(None),
        Err(e) => return Err(error(e)),
    };
    if reply.type_ != u32::from(AtomEnum::CARDINAL)
        || reply.format != 32
        || reply.value_len != 1
        || reply.bytes_after != 0
    {
        return Ok(None);
    }
    Ok(reply.value32().and_then(|mut values| values.next()))
}

fn read_property(
    connection: &RustConnection,
    window: Window,
    atom: Atom,
) -> Result<Property, String> {
    let reply = connection
        .get_property(
            false,
            window,
            atom,
            AtomEnum::ANY,
            0,
            MAX_PROPERTY_BYTES / 4,
        )
        .map_err(error)?
        .reply()
        .map_err(error)?;
    Property::from_reply(reply)
}

fn write_property(
    connection: &RustConnection,
    window: Window,
    atom: Atom,
    value: &Property,
) -> Result<(), String> {
    match value {
        Property::Absent => connection
            .delete_property(window, atom)
            .map_err(error)?
            .check()
            .map_err(error)?,
        Property::Present {
            type_,
            format,
            count,
            bytes,
        } => {
            connection
                .change_property(
                    PropMode::REPLACE,
                    window,
                    atom,
                    *type_,
                    *format,
                    *count,
                    bytes,
                )
                .map_err(error)?
                .check()
                .map_err(error)?;
        }
    }
    connection.flush().map_err(error)
}

fn compositor_present(connection: &RustConnection, atoms: &Atoms) -> Result<bool, String> {
    Ok(connection
        .get_selection_owner(atoms.compositor)
        .map_err(error)?
        .reply()
        .map_err(error)?
        .owner
        != x11rb::NONE)
}

fn candidates(
    connection: &RustConnection,
    atoms: &Atoms,
    root: Window,
) -> Result<Vec<Window>, String> {
    let started = Instant::now();
    let mut found = BTreeSet::new();
    let clients = connection
        .get_property(
            false,
            root,
            atoms.clients,
            AtomEnum::WINDOW,
            0,
            MAX_NODES as u32,
        )
        .map_err(error)?
        .reply()
        .map_err(error)?;
    if clients.bytes_after != 0 {
        return Err(error("client list exceeds the enumeration limit"));
    }
    if let Some(ids) = clients.value32() {
        found.extend(ids);
    }
    let mut queue = VecDeque::from([root]);
    let mut visited = BTreeSet::new();
    while let Some(window) = queue.pop_front() {
        if !visited.insert(window) {
            continue;
        }
        if visited.len() > MAX_NODES || started.elapsed() > ENUMERATION_BUDGET {
            return Err(error(
                "incomplete window enumeration; cannot prove a unique match",
            ));
        }
        // WM reparenting frames usually have no PID; descend until the client.
        // Do not include arbitrary app child widgets as top-level matches.
        if window != root && pid(connection, atoms, window)?.is_some() {
            found.insert(window);
            continue;
        }
        let result = connection.query_tree(window).map_err(error)?.reply();
        match result {
            Ok(tree) => queue.extend(tree.children),
            Err(e) if destroyed(&e) => {}
            Err(e) => return Err(error(e)),
        }
    }
    Ok(found.into_iter().collect())
}

fn title_matches(
    connection: &RustConnection,
    atoms: &Atoms,
    window: Window,
    expected: &str,
) -> Result<bool, String> {
    let name = read_property(connection, window, atoms.name)?;
    match name {
        Property::Present {
            type_,
            format: 8,
            bytes,
            ..
        } if type_ == atoms.utf8 => Ok(bytes == expected.as_bytes()),
        Property::Absent => Ok(
            matches!(read_property(connection, window, AtomEnum::WM_NAME.into())?,
                Property::Present { format: 8, bytes, .. } if bytes == expected.as_bytes()),
        ),
        _ => Ok(false),
    }
}

fn rect_matches(actual: [i32; 4], expected: [i32; 4]) -> bool {
    actual
        .into_iter()
        .zip(expected)
        .all(|(a, b)| (i64::from(a) - i64::from(b)).abs() <= 1)
}

fn geometry_matches(
    connection: &RustConnection,
    root: Window,
    window: Window,
    expected: [i32; 4],
) -> Result<bool, String> {
    let geometry = connection
        .get_geometry(window)
        .map_err(error)?
        .reply()
        .map_err(error)?;
    let position = connection
        .translate_coordinates(window, root, 0, 0)
        .map_err(error)?
        .reply()
        .map_err(error)?;
    Ok(position.same_screen
        && geometry.root == root
        && rect_matches(
            [
                i32::from(position.dst_x),
                i32::from(position.dst_y),
                i32::from(geometry.width),
                i32::from(geometry.height),
            ],
            expected,
        ))
}

/// Scoped serialization of a few X requests. The server also releases a grab
/// automatically if this connection is lost. No grab is held by a lease itself.
struct ServerGrab<'a>(&'a RustConnection);

impl<'a> ServerGrab<'a> {
    fn new(connection: &'a RustConnection) -> Result<Self, String> {
        connection
            .grab_server()
            .map_err(error)?
            .check()
            .map_err(error)?;
        Ok(Self(connection))
    }
}

impl Drop for ServerGrab<'_> {
    fn drop(&mut self) {
        if let Ok(cookie) = self.0.ungrab_server() {
            let _ = cookie.check();
        }
        let _ = self.0.flush();
    }
}

trait LeaseAccess {
    fn compositor_present(&self) -> Result<bool, String>;
    fn identity_matches(&self, strict: bool) -> Result<bool, String>;
    fn token_matches(&self) -> Result<bool, String>;
    fn opacity(&self) -> Result<Property, String>;
    fn set_opacity(&self, value: &Property) -> Result<(), String>;
    fn remove_token(&self) -> Result<(), String>;
}

struct Backend {
    connection: RustConnection,
    atoms: Atoms,
    root: Window,
    window: Window,
    pid: u32,
    title: String,
    rect: [i32; 4],
    token: [u32; 3],
}

impl LeaseAccess for Backend {
    fn compositor_present(&self) -> Result<bool, String> {
        compositor_present(&self.connection, &self.atoms)
    }

    fn identity_matches(&self, strict: bool) -> Result<bool, String> {
        if pid(&self.connection, &self.atoms, self.window)? != Some(self.pid) {
            return Ok(false);
        }
        if !strict {
            return Ok(true);
        }
        Ok(
            title_matches(&self.connection, &self.atoms, self.window, &self.title)?
                && geometry_matches(&self.connection, self.root, self.window, self.rect)?,
        )
    }

    fn token_matches(&self) -> Result<bool, String> {
        let reply = self
            .connection
            .get_property(
                false,
                self.window,
                self.atoms.token,
                AtomEnum::CARDINAL,
                0,
                4,
            )
            .map_err(error)?
            .reply()
            .map_err(error)?;
        Ok(reply.type_ == u32::from(AtomEnum::CARDINAL)
            && reply.format == 32
            && reply.bytes_after == 0
            && reply.value32().is_some_and(|values| values.eq(self.token)))
    }

    fn opacity(&self) -> Result<Property, String> {
        read_property(&self.connection, self.window, self.atoms.opacity)
    }

    fn set_opacity(&self, value: &Property) -> Result<(), String> {
        write_property(&self.connection, self.window, self.atoms.opacity, value)
    }

    fn remove_token(&self) -> Result<(), String> {
        write_property(
            &self.connection,
            self.window,
            self.atoms.token,
            &Property::Absent,
        )
    }
}

#[derive(Debug)]
struct LeaseState {
    original: Property,
    hidden: bool,
    hide_confirmed: bool,
    released: bool,
}

impl LeaseState {
    fn hide(&mut self, backend: &impl LeaseAccess) -> Result<(), String> {
        if self.released {
            return Err(error("lease has already been released"));
        }
        if self.hidden {
            return if self.hide_confirmed {
                Ok(())
            } else {
                Err(error(
                    "hide was not confirmed; restore this lease before retrying",
                ))
            };
        }
        if !backend.compositor_present()? {
            return Err(error("no compositor owns this X11 screen"));
        }
        if !backend.identity_matches(true)? || !backend.token_matches()? {
            return Err(error("prepared window identity or geometry changed"));
        }
        if backend.opacity()? != self.original {
            return Err(error("window opacity changed during preparation"));
        }
        // If a write reaches the server but its checked reply fails, Drop must
        // still attempt restoration. The original is retained until success.
        self.hidden = true;
        backend.set_opacity(&Property::zero_opacity())?;
        self.hide_confirmed = true;
        Ok(())
    }

    fn restore(&mut self, backend: &impl LeaseAccess) -> Result<(), String> {
        if self.released {
            return Ok(());
        }
        if !backend.identity_matches(false)? || !backend.token_matches()? {
            self.hidden = false;
            self.hide_confirmed = false;
            self.released = true;
            return Ok(());
        }
        if self.hidden {
            backend.set_opacity(&self.original)?;
            self.hidden = false;
            self.hide_confirmed = false;
        }
        backend.remove_token()?;
        self.released = true;
        Ok(())
    }
}

/// A Send-able, single-window lease. Keep it alive while the window's snapshot
/// owns visibility. Drop restores best-effort; explicit restore reports errors.
pub struct OpacityLease {
    #[cfg(not(any(test, feature = "test-support")))]
    backend: Backend,
    #[cfg(any(test, feature = "test-support"))]
    backend: Option<Backend>,
    #[cfg(any(test, feature = "test-support"))]
    test_probe: Option<TestOpacityProbe>,
    state: LeaseState,
}

impl std::fmt::Debug for OpacityLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpacityLease")
            .field("window", &self.window_id())
            .field("hidden", &self.state.hidden)
            .field("released", &self.state.released)
            .finish()
    }
}

impl OpacityLease {
    pub fn window_id(&self) -> u32 {
        #[cfg(not(any(test, feature = "test-support")))]
        {
            self.backend.window
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            self.backend
                .as_ref()
                .map_or_else(|| self.test_probe.as_ref().unwrap().window, |b| b.window)
        }
    }

    /// Only call after the overlay's first frame is ready to replace the real
    /// window. This sets this owned window's opacity, not its minimized state.
    pub fn hide(&mut self) -> Result<(), String> {
        #[cfg(not(any(test, feature = "test-support")))]
        let backend = &self.backend;
        #[cfg(any(test, feature = "test-support"))]
        let Some(backend) = &self.backend
        else {
            return self.state.hide(self.test_probe.as_ref().unwrap());
        };
        let _grab = ServerGrab::new(&backend.connection)?;
        self.state.hide(backend)
    }

    pub fn restore(&mut self) -> Result<(), String> {
        if self.state.released {
            return Ok(());
        }
        #[cfg(not(any(test, feature = "test-support")))]
        let backend = &self.backend;
        #[cfg(any(test, feature = "test-support"))]
        let Some(backend) = &self.backend
        else {
            return self.state.restore(self.test_probe.as_ref().unwrap());
        };
        let _grab = ServerGrab::new(&backend.connection)?;
        self.state.restore(backend)
    }
}

impl Drop for OpacityLease {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

/// Find exactly one current-process client by title and physical client rect.
/// No opacity changes during preparation. A private identity token is added to
/// the owned target, removed on release, and blocks concurrent overlapping leases.
pub fn prepare_owned(title: &str, rect: [i32; 4]) -> Result<OpacityLease, String> {
    if title.is_empty() || title.as_bytes().contains(&0) || rect[2] <= 0 || rect[3] <= 0 {
        return Err(error(
            "expected a nonempty title and [x,y,width,height] with positive size",
        ));
    }
    let (connection, screen) = x11rb::connect(None).map_err(error)?;
    let root = connection
        .setup()
        .roots
        .get(screen)
        .ok_or_else(|| error("invalid DISPLAY screen"))?
        .root;
    let atoms = Atoms::read(&connection, screen)?;
    if !compositor_present(&connection, &atoms)? {
        return Err(error("no compositor owns this X11 screen"));
    }
    let own_pid = std::process::id();
    let mut matches = Vec::new();
    for window in candidates(&connection, &atoms, root)? {
        if pid(&connection, &atoms, window)? != Some(own_pid) {
            continue;
        }
        // Destruction during discovery may fail this preparation safely; do
        // not guess a different match after an incomplete identity read.
        if title_matches(&connection, &atoms, window, title)?
            && geometry_matches(&connection, root, window, rect)?
        {
            matches.push(window);
        }
    }
    let [window] = matches.as_slice() else {
        return Err(error(format!(
            "expected one owned client matching title and rectangle; found {}",
            matches.len()
        )));
    };
    let sequence = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    let backend = Backend {
        connection,
        atoms,
        root,
        window: *window,
        pid: own_pid,
        title: title.to_owned(),
        rect,
        token: [own_pid, sequence as u32, (sequence >> 32) as u32],
    };
    let original;
    {
        let _grab = ServerGrab::new(&backend.connection)?;
        if !backend.identity_matches(true)? || !backend.compositor_present()? {
            return Err(error(
                "owned window or compositor changed during preparation",
            ));
        }
        if read_property(&backend.connection, backend.window, backend.atoms.token)?
            != Property::Absent
        {
            return Err(error("owned window already has an opacity lease"));
        }
        original = backend.opacity()?;
        let installed = backend
            .connection
            .change_property32(
                PropMode::REPLACE,
                backend.window,
                backend.atoms.token,
                AtomEnum::CARDINAL,
                &backend.token,
            )
            .map_err(error)
            .and_then(|cookie| cookie.check().map_err(error))
            .and_then(|()| backend.connection.flush().map_err(error));
        if let Err(e) = installed {
            // A checked reply can fail after the property request was sent.
            // Only remove our exact token, never another pending lease's token.
            if backend.token_matches().unwrap_or(false) {
                let _ = backend.remove_token();
            }
            return Err(e);
        }
    }
    Ok(OpacityLease {
        #[cfg(not(any(test, feature = "test-support")))]
        backend,
        #[cfg(any(test, feature = "test-support"))]
        backend: Some(backend),
        #[cfg(any(test, feature = "test-support"))]
        test_probe: None,
        state: LeaseState {
            original,
            hidden: false,
            hide_confirmed: false,
            released: false,
        },
    })
}

/// Headless coordinator tests exercise the actual lease state/Drop code without
/// constructing an X connection. None of these fields/branches ship in a build.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone)]
pub struct TestOpacityProbe {
    window: u32,
    shared: std::sync::Arc<std::sync::Mutex<TestOpacityState>>,
}

#[cfg(any(test, feature = "test-support"))]
struct TestOpacityState {
    property: Property,
    token: bool,
    events: Vec<&'static str>,
}

#[cfg(any(test, feature = "test-support"))]
impl TestOpacityProbe {
    pub fn events(&self) -> Vec<&'static str> {
        self.shared.lock().unwrap().events.clone()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl LeaseAccess for TestOpacityProbe {
    fn compositor_present(&self) -> Result<bool, String> {
        Ok(true)
    }
    fn identity_matches(&self, _: bool) -> Result<bool, String> {
        Ok(true)
    }
    fn token_matches(&self) -> Result<bool, String> {
        Ok(self.shared.lock().unwrap().token)
    }
    fn opacity(&self) -> Result<Property, String> {
        Ok(self.shared.lock().unwrap().property.clone())
    }
    fn set_opacity(&self, property: &Property) -> Result<(), String> {
        let mut state = self.shared.lock().unwrap();
        state.events.push(if *property == Property::zero_opacity() {
            "hide"
        } else {
            "restore"
        });
        state.property = property.clone();
        Ok(())
    }
    fn remove_token(&self) -> Result<(), String> {
        let mut state = self.shared.lock().unwrap();
        state.events.push("release");
        state.token = false;
        Ok(())
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn test_opacity_lease(window: u32) -> (OpacityLease, TestOpacityProbe) {
    let probe = TestOpacityProbe {
        window,
        shared: std::sync::Arc::new(std::sync::Mutex::new(TestOpacityState {
            property: Property::Absent,
            token: true,
            events: Vec::new(),
        })),
    };
    (
        OpacityLease {
            backend: None,
            test_probe: Some(probe.clone()),
            state: LeaseState {
                original: Property::Absent,
                hidden: false,
                hide_confirmed: false,
                released: false,
            },
        },
        probe,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Fake {
        compositor: Cell<bool>,
        identity: Cell<bool>,
        strict: Cell<bool>,
        token: Cell<bool>,
        opacity: RefCell<Property>,
        writes: RefCell<Vec<Property>>,
        fail_write: Cell<bool>,
    }

    impl Fake {
        fn new(value: Property) -> Self {
            Self {
                compositor: Cell::new(true),
                identity: Cell::new(true),
                strict: Cell::new(true),
                token: Cell::new(true),
                opacity: RefCell::new(value),
                writes: RefCell::new(Vec::new()),
                fail_write: Cell::new(false),
            }
        }
    }

    impl LeaseAccess for Fake {
        fn compositor_present(&self) -> Result<bool, String> {
            Ok(self.compositor.get())
        }
        fn identity_matches(&self, strict: bool) -> Result<bool, String> {
            Ok(self.identity.get() && (!strict || self.strict.get()))
        }
        fn token_matches(&self) -> Result<bool, String> {
            Ok(self.token.get())
        }
        fn opacity(&self) -> Result<Property, String> {
            Ok(self.opacity.borrow().clone())
        }
        fn set_opacity(&self, value: &Property) -> Result<(), String> {
            self.writes.borrow_mut().push(value.clone());
            *self.opacity.borrow_mut() = value.clone();
            if self.fail_write.replace(false) {
                Err("checked reply failed after server applied write".into())
            } else {
                Ok(())
            }
        }
        fn remove_token(&self) -> Result<(), String> {
            self.token.set(false);
            Ok(())
        }
    }

    fn state(original: Property) -> LeaseState {
        LeaseState {
            original,
            hidden: false,
            hide_confirmed: false,
            released: false,
        }
    }

    #[test]
    fn exact_property_absence_and_nonstandard_raw_values_survive_restore() {
        for original in [
            Property::Absent,
            Property::zero_opacity(),
            Property::Present {
                type_: AtomEnum::CARDINAL.into(),
                format: 32,
                count: 1,
                bytes: 0x8765_4321_u32.to_ne_bytes().to_vec(),
            },
            Property::Present {
                type_: AtomEnum::STRING.into(),
                format: 8,
                count: 5,
                bytes: b"value".to_vec(),
            },
            Property::Present {
                type_: 222,
                format: 16,
                count: 2,
                bytes: vec![1, 2, 3, 4],
            },
        ] {
            let backend = Fake::new(original.clone());
            let mut lease = state(original.clone());
            lease.hide(&backend).unwrap();
            assert_eq!(*backend.opacity.borrow(), Property::zero_opacity());
            lease.hide(&backend).unwrap();
            lease.restore(&backend).unwrap();
            lease.restore(&backend).unwrap();
            assert_eq!(*backend.opacity.borrow(), original);
            assert_eq!(
                *backend.writes.borrow(),
                [Property::zero_opacity(), original]
            );
            assert!(!backend.token.get());
        }
    }

    #[test]
    fn prepared_release_does_not_overwrite_an_external_opacity_change() {
        let backend = Fake::new(Property::Absent);
        let mut lease = state(Property::Absent);
        *backend.opacity.borrow_mut() = Property::zero_opacity();
        assert!(lease.hide(&backend).is_err());
        lease.restore(&backend).unwrap();
        assert!(backend.writes.borrow().is_empty());
        assert_eq!(*backend.opacity.borrow(), Property::zero_opacity());
        assert!(!backend.token.get());
    }

    #[test]
    fn no_compositor_or_changed_identity_never_hides() {
        for kind in 0..3 {
            let backend = Fake::new(Property::Absent);
            match kind {
                0 => backend.compositor.set(false),
                1 => backend.identity.set(false),
                _ => backend.strict.set(false),
            }
            assert!(state(Property::Absent).hide(&backend).is_err());
            assert!(backend.writes.borrow().is_empty());
        }
    }

    #[test]
    fn destroyed_or_reused_xid_is_not_modified_on_restore() {
        for same_pid in [true, false] {
            let backend = Fake::new(Property::Absent);
            let mut lease = state(Property::Absent);
            lease.hide(&backend).unwrap();
            backend.identity.set(same_pid);
            backend.token.set(false); // new same-process window has no old token
            backend.writes.borrow_mut().clear();
            lease.restore(&backend).unwrap();
            assert!(backend.writes.borrow().is_empty());
            assert!(lease.released);
        }
    }

    #[test]
    fn changed_title_or_geometry_does_not_prevent_owned_window_restoration() {
        let backend = Fake::new(Property::Absent);
        let mut lease = state(Property::Absent);
        lease.hide(&backend).unwrap();
        backend.strict.set(false);
        backend.compositor.set(false); // restoration is needed even if CM exits
        lease.restore(&backend).unwrap();
        assert_eq!(*backend.opacity.borrow(), Property::Absent);
    }

    #[test]
    fn uncertain_write_still_restores_and_failed_restore_can_retry() {
        let backend = Fake::new(Property::Absent);
        let mut lease = state(Property::Absent);
        backend.fail_write.set(true);
        assert!(lease.hide(&backend).is_err());
        assert!(lease.hidden);
        assert!(lease.hide(&backend).is_err());
        backend.fail_write.set(true);
        assert!(lease.restore(&backend).is_err());
        assert!(!lease.released);
        assert!(backend.token.get());
        lease.restore(&backend).unwrap();
        assert_eq!(*backend.opacity.borrow(), Property::Absent);
        assert!(!backend.token.get());
    }

    #[test]
    fn physical_geometry_tolerance_is_one_pixel_without_integer_overflow() {
        assert!(rect_matches([239, 69, 800, 626], [240, 68, 801, 625]));
        assert!(!rect_matches([238, 68, 801, 625], [240, 68, 801, 625]));
        assert!(!rect_matches([i32::MIN, 0, 1, 1], [i32::MAX, 0, 1, 1]));
        assert!(!rect_matches([0, 0, 802, 600], [0, 0, 800, 600]));
    }

    #[test]
    fn property_decoder_rejects_truncation_and_keeps_zero_length_presence() {
        let mut reply = GetPropertyReply {
            format: 8,
            sequence: 0,
            length: 0,
            type_: AtomEnum::STRING.into(),
            bytes_after: 0,
            value_len: 0,
            value: vec![],
        };
        assert_eq!(
            Property::from_reply(reply.clone()).unwrap(),
            Property::Present {
                type_: AtomEnum::STRING.into(),
                format: 8,
                count: 0,
                bytes: vec![]
            }
        );
        reply.bytes_after = 4;
        assert!(Property::from_reply(reply).is_err());
    }
}
