//! Worker-only X11 input and stacking for the permanently transparent Dock.
//!
//! Only an unambiguous client owned by this process can be leased. A private
//! nonce prevents a delayed worker from touching a recycled XID. Discovery is
//! bounded and cached; updates reuse the connection and never run on a UI frame.
//! The caller creates the window hidden and input-empty, with WM_HINTS input=false,
//! and must not subsequently overwrite its input shape through cursor passthrough.
//! This module never claims the compositor or configures another application's client. Keyboard focus is leased only by explicit menu-open/menu-close calls;
//! ordinary input and stacking updates never change focus. Restacking configures only the Dock's own root sibling
//! (its WM frame when reparented) after proving that frame contains no other client.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering,
    ConfigureWindowAux, ConnectionExt, EventMask, GetPropertyReply, InputFocus, MapState, PropMode,
    Rectangle, StackMode, Window,
};
use x11rb::protocol::{ErrorKind, Event};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const MAX_NODES: usize = 4096;
const MAX_REGIONS: usize = 2048;
const MAX_READBACK_REGIONS: usize = 16384;
const MAX_PROPERTY_BYTES: u32 = 65536;
const ENUMERATION_BUDGET: Duration = Duration::from_secs(2);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// All geometry uses root client physical `[x, y, width, height]` pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowSpec {
    pub title: String,
    pub rect: [i32; 4],
}

#[derive(Clone, Debug)]
pub struct DockUpdate {
    /// Must match the actual new client geometry before any shape is written.
    pub rect: [i32; 4],
    /// Local physical `[x, y, width, height]`. Empty means fully click-through.
    pub input_regions: Vec<[i32; 4]>,
    pub root: WindowSpec,
    /// Supply only the current real Genie overlay, not a not-yet-created window.
    pub genie: Option<WindowSpec>,
}

#[derive(Clone, Debug)]
pub struct DockStatus {
    pub window: u32,
    /// Canonical union read back from the server, not just the submitted list.
    pub input_rectangles: Vec<[i32; 4]>,
    /// Client XIDs whose root siblings were observed below the Dock's sibling.
    pub above: Vec<u32>,
}

fn error(e: impl std::fmt::Display) -> String {
    format!("X11 Dock: {e}")
}

fn gone(e: &ReplyError) -> bool {
    matches!(e, ReplyError::X11Error(e) if e.error_kind == ErrorKind::Window)
}

fn valid_rect(rect: [i32; 4]) -> Result<(), String> {
    if rect[2] <= 0 || rect[3] <= 0 || rect[2] > u16::MAX.into() || rect[3] > u16::MAX.into() {
        return Err(error("invalid physical client size"));
    }
    Ok(())
}

fn rect_matches(actual: [i32; 4], expected: [i32; 4]) -> bool {
    actual
        .into_iter()
        .zip(expected)
        .all(|(a, b)| (i64::from(a) - i64::from(b)).abs() <= 1)
}

/// Integer sweep union. This also accepts the X server's differently decomposed
/// rectangles, so a successful comparison proves the actual covered pixels.
fn canonical_union(rectangles: &[[i32; 4]]) -> Vec<[i32; 4]> {
    let ys: BTreeSet<i32> = rectangles
        .iter()
        .flat_map(|r| [r[1], r[1] + r[3]])
        .collect();
    let ys: Vec<_> = ys.into_iter().collect();
    let mut output: Vec<[i32; 4]> = Vec::new();
    let mut previous: BTreeMap<(i32, i32), usize> = BTreeMap::new();
    for pair in ys.windows(2) {
        let (top, bottom) = (pair[0], pair[1]);
        let mut spans: Vec<_> = rectangles
            .iter()
            .filter(|r| r[1] <= top && r[1] + r[3] >= bottom && r[2] > 0 && r[3] > 0)
            .map(|r| (r[0], r[0] + r[2]))
            .collect();
        spans.sort_unstable();
        let mut merged: Vec<(i32, i32)> = Vec::new();
        for (left, right) in spans {
            if let Some(last) = merged.last_mut().filter(|last| left <= last.1) {
                last.1 = last.1.max(right);
            } else {
                merged.push((left, right));
            }
        }
        let mut next = BTreeMap::new();
        for span in merged {
            let index = if let Some(&index) = previous.get(&span) {
                output[index][3] += bottom - top;
                index
            } else {
                output.push([span.0, top, span.1 - span.0, bottom - top]);
                output.len() - 1
            };
            next.insert(span, index);
        }
        previous = next;
    }
    output.sort_unstable();
    output
}

fn input_union(regions: &[[i32; 4]], size: [i32; 2]) -> Result<Vec<[i32; 4]>, String> {
    if regions.len() > MAX_REGIONS {
        return Err(error("input region exceeds the bounded rectangle count"));
    }
    let mut clipped = Vec::new();
    for &[x, y, width, height] in regions {
        if width < 0 || height < 0 {
            return Err(error("negative input region size"));
        }
        let left = i64::from(x).clamp(0, size[0].into());
        let top = i64::from(y).clamp(0, size[1].into());
        let right = (i64::from(x) + i64::from(width)).clamp(0, size[0].into());
        let bottom = (i64::from(y) + i64::from(height)).clamp(0, size[1].into());
        if right > left && bottom > top {
            clipped.push([
                left as i32,
                top as i32,
                (right - left) as i32,
                (bottom - top) as i32,
            ]);
        }
    }
    let result = canonical_union(&clipped);
    if result
        .iter()
        .any(|r| r[0] > i16::MAX.into() || r[1] > i16::MAX.into())
    {
        return Err(error("input region origin is not representable by X Shape"));
    }
    Ok(result)
}

struct Atoms {
    pid: Atom,
    name: Atom,
    utf8: Atom,
    token: Atom,
    clients: Atom,
    compositor: Atom,
    restack: Atom,
    net_wm_state: Atom,
    above: Atom,
    wm_state: Atom,
    active: Atom,
}

impl Atoms {
    fn new(connection: &RustConnection, screen: usize) -> Result<Self, String> {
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
            token: intern(b"_WACOS_DOCK_INPUT_LEASE")?,
            clients: intern(b"_NET_CLIENT_LIST")?,
            compositor: intern(format!("_NET_WM_CM_S{screen}").as_bytes())?,
            restack: intern(b"_NET_RESTACK_WINDOW")?,
            net_wm_state: intern(b"_NET_WM_STATE")?,
            above: intern(b"_NET_WM_STATE_ABOVE")?,
            wm_state: intern(b"WM_STATE")?,
            active: intern(b"_NET_ACTIVE_WINDOW")?,
        })
    }
}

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

/// A persistent connection and exclusive lease. Construct, update and drop on
/// the worker. An update error is not a ready acknowledgement: retain the root
/// fallback or hide the native Dock until a later complete update succeeds.
pub struct DockBackend {
    connection: RustConnection,
    atoms: Atoms,
    root: Window,
    window: Window,
    process: u32,
    title: String,
    token: [u32; 3],
    leased: bool,
    targets: Vec<(WindowSpec, Window)>,
    menu_focus: Option<MenuFocus>,
}

impl DockBackend {
    pub fn connect(title: &str, rect: [i32; 4]) -> Result<Self, String> {
        valid_rect(rect)?;
        if title != "WacOS Dock" {
            return Err(error("unexpected Dock title"));
        }
        let (connection, screen) = RustConnection::connect(None).map_err(error)?;
        let root = connection.setup().roots[screen].root;
        let version = connection
            .shape_query_version()
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if (version.major_version, version.minor_version) < (1, 1) {
            return Err(error("X Shape 1.1 input regions are unavailable"));
        }
        let atoms = Atoms::new(&connection, screen)?;
        let sequence = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let mut this = Self {
            connection,
            atoms,
            root,
            window: x11rb::NONE,
            process: std::process::id(),
            title: title.to_owned(),
            token: [std::process::id(), sequence as u32, (sequence >> 32) as u32],
            leased: false,
            targets: Vec::new(),
            menu_focus: None,
        };
        this.require_compositor()?;
        this.window = this.find_owned(&WindowSpec {
            title: title.to_owned(),
            rect,
        })?;
        {
            let _grab = ServerGrab::new(&this.connection)?;
            this.require_compositor()?;
            if !this.matches(
                this.window,
                &WindowSpec {
                    title: title.to_owned(),
                    rect,
                },
            )? {
                return Err(error("Dock changed during discovery"));
            }
            let original = this.property(this.window, this.atoms.token)?;
            if original.is_some_and(|p| p.type_ != u32::from(AtomEnum::NONE)) {
                return Err(error("Dock already has an input lease"));
            }
            // Mark before sending: if acknowledgement fails, Drop still attempts
            // guarded cleanup of this exact nonce, never somebody else's lease.
            this.leased = true;
            this.connection
                .change_property32(
                    PropMode::REPLACE,
                    this.window,
                    this.atoms.token,
                    AtomEnum::CARDINAL,
                    &this.token,
                )
                .map_err(error)?
                .check()
                .map_err(error)?;
            this.set_shape(&[])?;
            if !this.shape()?.is_empty() {
                return Err(error("initial empty input shape was not applied"));
            }
        }
        Ok(this)
    }

    /// Atomically replace this Dock's input union after matching the new client
    /// geometry. Stacking is read back after both EWMH and any own-frame fallback.
    pub fn update(&mut self, update: &DockUpdate) -> Result<DockStatus, String> {
        valid_rect(update.rect)?;
        valid_rect(update.root.rect)?;
        if let Some(spec) = &update.genie {
            valid_rect(spec.rect)?;
        }
        let wanted = input_union(&update.input_regions, [update.rect[2], update.rect[3]])?;
        self.require_compositor()?;
        // A resize handshake must finish first. In particular do not clip a new
        // layout against the old viewport and then accidentally acknowledge it.
        self.require_identity(Some(update.rect))?;
        let mut above = vec![self.resolve(&update.root)?];
        if let Some(spec) = &update.genie {
            above.push(self.resolve(spec)?);
        }
        above.sort_unstable();
        above.dedup();
        if above.contains(&self.window) {
            return Err(error("Dock cannot be its own stacking reference"));
        }
        self.targets
            .retain(|(spec, _)| *spec == update.root || update.genie.as_ref() == Some(spec));
        self.require_viewable(self.window)?;
        self.require_topmost(update.rect)?;
        if update.genie.is_some() {
            let genie = self
                .targets
                .iter()
                .find(|(spec, _)| Some(spec) == update.genie.as_ref())
                .ok_or_else(|| error("Genie reference disappeared"))?
                .1;
            self.require_viewable(genie)?;
            if !self.is_topmost(genie)? {
                return Err(error("Genie topmost state is pending"));
            }
        }
        // Establish the visual layer before making a new input region active.
        self.restack(&above, update.rect)?;
        let _grab = ServerGrab::new(&self.connection)?;
        self.require_compositor()?;
        self.require_identity(Some(update.rect))?;
        self.require_viewable(self.window)?;
        if !self.stack_state(&above)?.is_above {
            return Err(error("Dock stack changed before input update"));
        }
        self.set_shape(&wanted)?;
        let input_rectangles = self.shape()?;
        if input_rectangles != wanted {
            return Err(error("input shape readback differs from requested union"));
        }
        Ok(DockStatus {
            window: self.window,
            input_rectangles,
            above,
        })
    }

    /// Real physical root pointer position. Read on the worker; no input region
    /// expansion or synthetic motion/button events are needed for auto-hide.
    pub fn pointer_position(&self) -> Result<Option<[i32; 2]>, String> {
        let pointer = self
            .connection
            .query_pointer(self.root)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        Ok(pointer
            .same_screen
            .then_some([pointer.root_x.into(), pointer.root_y.into()]))
    }

    /// Temporarily enable keyboard focus only for an open Dock context menu.
    /// Repeated `open=true` is idempotent and never reclaims a focus the user moved.
    /// Closing restores WM_HINTS exactly. `restore_previous=false` is required
    /// when a menu action already activated another app; ordinary updates never
    /// call this method. Previous external clients receive only a standard EWMH
    /// activation request, never direct focus/geometry/property changes.
    pub fn set_menu_focus(&mut self, open: bool, restore_previous: bool) -> Result<(), String> {
        if !open {
            return self.end_menu_focus(restore_previous);
        }
        if let Some(menu) = &self.menu_focus {
            return if menu.closing {
                Err(error("previous menu focus cleanup is pending"))
            } else {
                Ok(())
            };
        }
        let result = (|| {
            let _grab = ServerGrab::new(&self.connection)?;
            self.require_identity(None)?;
            self.require_viewable(self.window)?;
            let original = self.saved_property(self.window, AtomEnum::WM_HINTS.into())?;
            let enabled = menu_input_hints(&original)?;
            drain_focus_events(&self.connection, None)?;
            let previous = self.observe_previous_focus()?;
            // Store recovery state before the first write, including the case
            // where the server processes it but the checked reply is lost.
            self.menu_focus = Some(MenuFocus {
                original,
                previous,
                closing: false,
            });
            self.write_saved(self.window, AtomEnum::WM_HINTS.into(), &enabled)?;
            if self.saved_property(self.window, AtomEnum::WM_HINTS.into())? != enabled {
                return Err(error("menu WM_HINTS readback differs"));
            }
            self.activate(self.window)?;
            self.connection
                .set_input_focus(InputFocus::POINTER_ROOT, self.window, x11rb::CURRENT_TIME)
                .map_err(error)?
                .check()
                .map_err(error)?;
            let focused = self
                .connection
                .get_input_focus()
                .map_err(error)?
                .reply()
                .map_err(error)?
                .focus;
            if focused != self.window {
                return Err(error("Dock menu did not receive keyboard focus"));
            }
            Ok(())
        })();
        if let Err(open_error) = result {
            return match self.end_menu_focus(true) {
                Ok(()) => Err(open_error),
                Err(cleanup_error) => Err(error(format!(
                    "{open_error}; focus cleanup remains pending: {cleanup_error}"
                ))),
            };
        }
        Ok(())
    }

    fn saved_property(&self, window: Window, atom: Atom) -> Result<SavedProperty, String> {
        let reply = self
            .property(window, atom)?
            .ok_or_else(|| error("window destroyed while reading property"))?;
        SavedProperty::from_reply(reply)
    }

    fn write_saved(
        &self,
        window: Window,
        atom: Atom,
        property: &SavedProperty,
    ) -> Result<(), String> {
        match property {
            SavedProperty::Absent => self
                .connection
                .delete_property(window, atom)
                .map_err(error)?
                .check()
                .map_err(error)?,
            SavedProperty::Present {
                type_,
                format,
                count,
                bytes,
            } => {
                self.connection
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
        self.connection.flush().map_err(error)
    }

    fn active_window(&self) -> Result<Option<Window>, String> {
        Ok(self.property(self.root, self.atoms.active)?.and_then(|p| {
            if p.type_ != u32::from(AtomEnum::WINDOW) || p.format != 32 || p.value_len != 1 {
                return None;
            }
            p.value32()
                .and_then(|mut values| values.next())
                .filter(|window| *window != x11rb::NONE)
        }))
    }

    // Called under a short server grab. StructureNotify is this connection's
    // own observation subscription; it changes no foreign property or geometry.
    // A DestroyNotify invalidates the saved object even if its XID, PID and class
    // are later reused. Titles and geometry can change normally while a menu is open.
    fn observe_previous_focus(&self) -> Result<Option<PreviousFocus>, String> {
        let Some(window) = self
            .active_window()?
            .filter(|w| *w != self.window && *w != self.root)
        else {
            return Ok(None);
        };
        let attributes = match self
            .connection
            .get_window_attributes(window)
            .map_err(error)?
            .reply()
        {
            Ok(attributes) => attributes,
            Err(e) if gone(&e) => return Ok(None),
            Err(e) => return Err(error(e)),
        };
        let pid = self.pid(window)?;
        let class = self.saved_property(window, AtomEnum::WM_CLASS.into())?;
        let mask = attributes.your_event_mask;
        self.connection
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new().event_mask(mask | EventMask::STRUCTURE_NOTIFY),
            )
            .map_err(error)?
            .check()
            .map_err(error)?;
        Ok(Some(PreviousFocus {
            window,
            pid,
            class,
            event_mask: mask,
            destroyed: false,
        }))
    }

    fn activate(&self, window: Window) -> Result<(), String> {
        let current = self.active_window()?.unwrap_or(x11rb::NONE);
        let event = ClientMessageEvent::new(
            32,
            window,
            self.atoms.active,
            [2, x11rb::CURRENT_TIME, current, 0, 0],
        );
        self.connection
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )
            .map_err(error)?
            .check()
            .map_err(error)?;
        self.connection.flush().map_err(error)
    }

    fn end_menu_focus(&mut self, restore_previous: bool) -> Result<(), String> {
        let Some(mut menu) = self.menu_focus.take() else {
            return Ok(());
        };
        menu.closing = true;
        let result = (|| {
            let _grab = ServerGrab::new(&self.connection)?;
            // A round trip is also a barrier: DestroyNotify events ordered before
            // this reply have now arrived, including destroy-and-reuse races.
            let focused = self
                .connection
                .get_input_focus()
                .map_err(error)?
                .reply()
                .map_err(error)?
                .focus;
            drain_focus_events(&self.connection, menu.previous.as_mut())?;
            let owned = self.owns_lease()?;
            if owned {
                self.write_saved(self.window, AtomEnum::WM_HINTS.into(), &menu.original)?;
                if self.saved_property(self.window, AtomEnum::WM_HINTS.into())? != menu.original {
                    return Err(error("passive Dock WM_HINTS restoration was not confirmed"));
                }
            }
            if owned && focused == self.window {
                // input=false prevents future WM focus grants, but does not
                // revoke focus already held by this client. Relinquish only our
                // own focus; a pending menu-action activation remains untouched.
                self.connection
                    .set_input_focus(InputFocus::POINTER_ROOT, x11rb::NONE, x11rb::CURRENT_TIME)
                    .map_err(error)?
                    .check()
                    .map_err(error)?;
            }
            if let Some(previous) = &menu.previous {
                let identity = if previous.destroyed {
                    false
                } else {
                    self.pid(previous.window)? == previous.pid
                        && self
                            .property(previous.window, AtomEnum::WM_CLASS.into())?
                            .map(SavedProperty::from_reply)
                            .transpose()?
                            .as_ref()
                            == Some(&previous.class)
                };
                if should_restore_focus(
                    restore_previous,
                    owned && focused == self.window,
                    previous.destroyed,
                    identity,
                ) {
                    // This is a WM request, not a claim the external client has
                    // already accepted focus. Never call SetInputFocus on it.
                    self.activate(previous.window)?;
                }
                if !previous.destroyed {
                    match self
                        .connection
                        .change_window_attributes(
                            previous.window,
                            &ChangeWindowAttributesAux::new().event_mask(previous.event_mask),
                        )
                        .map_err(error)?
                        .check()
                    {
                        Ok(()) => {}
                        Err(e) if gone(&e) => {}
                        Err(e) => return Err(error(e)),
                    }
                }
            }
            Ok(())
        })();
        if result.is_err() {
            // Keep the exact hints and observation lease for an explicit retry
            // or Drop. Never silently discard a possibly-focusable Dock state.
            self.menu_focus = Some(menu);
        }
        result
    }

    fn property(&self, window: Window, atom: Atom) -> Result<Option<GetPropertyReply>, String> {
        let reply = match self
            .connection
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
        {
            Ok(reply) => reply,
            Err(e) if gone(&e) => return Ok(None),
            Err(e) => return Err(error(e)),
        };
        if reply.bytes_after != 0 {
            return Err(error("property exceeds bounded read"));
        }
        Ok(Some(reply))
    }

    fn pid(&self, window: Window) -> Result<Option<u32>, String> {
        Ok(self.property(window, self.atoms.pid)?.and_then(|p| {
            (p.type_ == u32::from(AtomEnum::CARDINAL) && p.format == 32 && p.value_len == 1)
                .then(|| p.value32().and_then(|mut v| v.next()))
                .flatten()
        }))
    }

    fn title_matches(&self, window: Window, title: &str) -> Result<bool, String> {
        let Some(name) = self.property(window, self.atoms.name)? else {
            return Ok(false);
        };
        if name.type_ == u32::from(AtomEnum::NONE) {
            return Ok(self
                .property(window, AtomEnum::WM_NAME.into())?
                .is_some_and(|p| p.format == 8 && p.value == title.as_bytes()));
        }
        Ok(name.type_ == self.atoms.utf8 && name.format == 8 && name.value == title.as_bytes())
    }

    fn geometry(&self, window: Window) -> Result<[i32; 4], String> {
        let g = self
            .connection
            .get_geometry(window)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        let p = self
            .connection
            .translate_coordinates(window, self.root, 0, 0)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if !p.same_screen || g.root != self.root {
            return Err(error("window moved to a different X screen"));
        }
        Ok([
            p.dst_x.into(),
            p.dst_y.into(),
            g.width.into(),
            g.height.into(),
        ])
    }

    fn matches(&self, window: Window, spec: &WindowSpec) -> Result<bool, String> {
        Ok(self.pid(window)? == Some(self.process)
            && self.title_matches(window, &spec.title)?
            && rect_matches(self.geometry(window)?, spec.rect))
    }

    fn require_compositor(&self) -> Result<(), String> {
        let owner = self
            .connection
            .get_selection_owner(self.atoms.compositor)
            .map_err(error)?
            .reply()
            .map_err(error)?
            .owner;
        if owner == x11rb::NONE {
            return Err(error("no compositor owns the current X11 screen"));
        }
        Ok(())
    }

    fn owns_lease(&self) -> Result<bool, String> {
        let marker = self
            .property(self.window, self.atoms.token)?
            .and_then(decode_token);
        Ok(self.leased && lease_matches(self.token, self.pid(self.window)?, marker))
    }

    fn require_viewable(&self, window: Window) -> Result<(), String> {
        let attrs = self
            .connection
            .get_window_attributes(window)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if attrs.map_state != MapState::VIEWABLE {
            return Err(error("native window mapping is pending"));
        }
        Ok(())
    }

    fn require_identity(&self, rect: Option<[i32; 4]>) -> Result<(), String> {
        if !self.owns_lease()? || !self.title_matches(self.window, &self.title)? {
            return Err(error(
                "Dock lease identity changed or the window was destroyed",
            ));
        }
        if let Some(rect) = rect {
            if !rect_matches(self.geometry(self.window)?, rect) {
                return Err(error("Dock resize/position handshake is pending"));
            }
        }
        Ok(())
    }

    fn find_owned(&self, spec: &WindowSpec) -> Result<Window, String> {
        let started = Instant::now();
        let mut found = BTreeSet::new();
        if let Some(clients) = self.property(self.root, self.atoms.clients)? {
            if clients.type_ == u32::from(AtomEnum::WINDOW) {
                if let Some(ids) = clients.value32() {
                    found.extend(ids);
                }
            }
        }
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::from([self.root]);
        while let Some(window) = queue.pop_front() {
            if !visited.insert(window) {
                continue;
            }
            if visited.len() > MAX_NODES || started.elapsed() > ENUMERATION_BUDGET {
                return Err(error("incomplete window discovery; uniqueness is unproven"));
            }
            if window != self.root && self.pid(window)?.is_some() {
                found.insert(window);
                continue;
            }
            match self.connection.query_tree(window).map_err(error)?.reply() {
                Ok(tree) => queue.extend(tree.children),
                Err(e) if gone(&e) => {}
                Err(e) => return Err(error(e)),
            }
        }
        let mut matches = Vec::new();
        for window in found {
            // An unrelated disappearing client is not a reason to guess a match.
            if self.pid(window)? == Some(self.process) && self.matches(window, spec)? {
                matches.push(window);
            }
        }
        match matches.as_slice() {
            [window] => Ok(*window),
            [] => Err(error(format!(
                "no unique owned window matches {:?} {:?}",
                spec.title, spec.rect
            ))),
            _ => Err(error(format!(
                "ambiguous owned windows match {:?}",
                spec.title
            ))),
        }
    }

    fn resolve(&mut self, spec: &WindowSpec) -> Result<Window, String> {
        if let Some((_, window)) = self.targets.iter().find(|(s, _)| s == spec) {
            if self.matches(*window, spec)? {
                return Ok(*window);
            }
        }
        let window = self.find_owned(spec)?;
        self.targets.retain(|(s, _)| s != spec);
        self.targets.push((spec.clone(), window));
        Ok(window)
    }

    fn set_shape(&self, rectangles: &[[i32; 4]]) -> Result<(), String> {
        let rectangles: Vec<_> = rectangles
            .iter()
            .map(|r| Rectangle {
                x: r[0] as i16,
                y: r[1] as i16,
                width: r[2] as u16,
                height: r[3] as u16,
            })
            .collect();
        self.connection
            .shape_rectangles(
                SO::SET,
                SK::INPUT,
                ClipOrdering::UNSORTED,
                self.window,
                0,
                0,
                &rectangles,
            )
            .map_err(error)?
            .check()
            .map_err(error)?;
        self.connection.flush().map_err(error)
    }

    fn shape(&self) -> Result<Vec<[i32; 4]>, String> {
        let reply = self
            .connection
            .shape_get_rectangles(self.window, SK::INPUT)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        let rectangles: Vec<_> = reply
            .rectangles
            .iter()
            .map(|r| [r.x.into(), r.y.into(), r.width.into(), r.height.into()])
            .collect();
        if rectangles.len() > MAX_READBACK_REGIONS {
            return Err(error("input shape readback exceeds limit"));
        }
        Ok(canonical_union(&rectangles))
    }

    fn frame(&self, client: Window) -> Result<Window, String> {
        let mut window = client;
        let mut visited = BTreeSet::new();
        for _ in 0..32 {
            if !visited.insert(window) {
                return Err(error("cycle in window ancestry"));
            }
            let tree = self
                .connection
                .query_tree(window)
                .map_err(error)?
                .reply()
                .map_err(error)?;
            if tree.root != self.root {
                return Err(error("stack reference belongs to another X screen"));
            }
            if tree.parent == self.root {
                return Ok(window);
            }
            if tree.parent == x11rb::NONE {
                return Err(error("stack reference has no root sibling"));
            }
            window = tree.parent;
        }
        Err(error("window ancestry exceeds bound"))
    }

    fn exclusive_frame(&self, frame: Window) -> Result<(), String> {
        if frame == self.window {
            return Ok(());
        }
        // PID is not mandatory for a foreign legacy client. Also consult the
        // WM's actual client list and ICCCM WM_STATE before moving a shared frame.
        let managed: BTreeSet<_> = self
            .property(self.root, self.atoms.clients)?
            .filter(|p| p.type_ == u32::from(AtomEnum::WINDOW))
            .and_then(|p| p.value32().map(|ids| ids.collect()))
            .unwrap_or_default();
        let mut queue = VecDeque::from([frame]);
        let mut visited = BTreeSet::new();
        let mut found_dock = false;
        while let Some(window) = queue.pop_front() {
            if !visited.insert(window) {
                continue;
            }
            if visited.len() > 64 {
                return Err(error("Dock frame subtree exceeds safety bound"));
            }
            if window == self.window {
                found_dock = true;
                continue;
            }
            if window != frame
                && (managed.contains(&window)
                    || self.pid(window)?.is_some()
                    || self
                        .property(window, self.atoms.wm_state)?
                        .is_some_and(|p| p.type_ != u32::from(AtomEnum::NONE)))
            {
                return Err(error("Dock shares a WM frame with another client"));
            }
            let tree = self
                .connection
                .query_tree(window)
                .map_err(error)?
                .reply()
                .map_err(error)?;
            queue.extend(tree.children);
        }
        if !found_dock {
            return Err(error("Dock is no longer in the proposed frame"));
        }
        Ok(())
    }

    fn stack_state(&self, clients: &[Window]) -> Result<StackState, String> {
        let dock_frame = self.frame(self.window)?;
        let mut frames = Vec::new();
        for &client in clients {
            let spec = self
                .targets
                .iter()
                .find(|(_, window)| *window == client)
                .map(|(spec, _)| spec)
                .ok_or_else(|| error("unknown stack reference"))?;
            if !self.matches(client, spec)? {
                return Err(error("stack reference identity or geometry changed"));
            }
            frames.push(self.frame(client)?);
        }
        let tree = self
            .connection
            .query_tree(self.root)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        stacking(&tree.children, dock_frame, &frames)
            .ok_or_else(|| error("stacking references disappeared or share a frame"))
    }

    fn is_topmost(&self, window: Window) -> Result<bool, String> {
        Ok(self
            .property(window, self.atoms.net_wm_state)?
            .as_ref()
            .is_some_and(|states| {
                states.type_ == u32::from(AtomEnum::ATOM)
                    && states
                        .value32()
                        .is_some_and(|mut atoms| atoms.any(|atom| atom == self.atoms.above))
            }))
    }

    fn require_topmost(&self, rect: [i32; 4]) -> Result<(), String> {
        // winit sends the initial level as a client message even if the window
        // starts hidden. A WM may ignore it before managing that window. Verify
        // the actual mapped state before relying on a shared topmost layer.
        {
            let _grab = ServerGrab::new(&self.connection)?;
            self.require_identity(Some(rect))?;
            self.require_viewable(self.window)?;
            if self.is_topmost(self.window)? {
                return Ok(());
            }
            self.connection
                .send_event(
                    false,
                    self.root,
                    EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                    ClientMessageEvent::new(
                        32,
                        self.window,
                        self.atoms.net_wm_state,
                        [1, self.atoms.above, 0, 1, 0], // ADD, application source
                    ),
                )
                .map_err(error)?
                .check()
                .map_err(error)?;
        }
        self.connection.flush().map_err(error)?;
        // Sending is not acknowledgement. The worker retries after the WM has
        // processed its queue; only an actual property readback unlocks restack.
        Err(error("Dock topmost state is pending"))
    }

    fn restack(&self, clients: &[Window], rect: [i32; 4]) -> Result<(), String> {
        let before;
        {
            let _grab = ServerGrab::new(&self.connection)?;
            self.require_identity(Some(rect))?;
            before = self.stack_state(clients)?;
            if before.is_above {
                return Ok(());
            }
            self.exclusive_frame(before.dock_frame)?;
            // EWMH's sibling is a managed client, not its WM frame. Source 2
            // means pager-style request. Delivery alone does not count as success.
            let event = ClientMessageEvent::new(
                32,
                self.window,
                self.atoms.restack,
                [
                    2,
                    clients[before.highest_index],
                    u32::from(StackMode::ABOVE),
                    0,
                    0,
                ],
            );
            self.connection
                .send_event(
                    false,
                    self.root,
                    EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                    event,
                )
                .map_err(error)?
                .check()
                .map_err(error)?;
        }
        self.connection.flush().map_err(error)?;
        // Give the WM a small worker-only opportunity to process its queue.
        // A later frame never assumes this request kept the Dock above the Genie.
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(4));
            let _grab = ServerGrab::new(&self.connection)?;
            self.require_identity(Some(rect))?;
            if self.stack_state(clients)?.is_above {
                return Ok(());
            }
        }
        let _grab = ServerGrab::new(&self.connection)?;
        self.require_identity(Some(rect))?;
        let current = self.stack_state(clients)?;
        self.exclusive_frame(current.dock_frame)?;
        // Only the Dock's own sibling is configured. Re-resolve ancestry under
        // this same grab; no cached foreign frame is ever used as the target.
        self.connection
            .configure_window(
                current.dock_frame,
                &ConfigureWindowAux::new()
                    .sibling(current.highest_frame)
                    .stack_mode(StackMode::ABOVE),
            )
            .map_err(error)?
            .check()
            .map_err(error)?;
        self.connection.flush().map_err(error)?;
        if !self.stack_state(clients)?.is_above {
            return Err(error(
                "WM/frame restack did not put Dock above the references",
            ));
        }
        Ok(())
    }
}

impl Drop for DockBackend {
    fn drop(&mut self) {
        let _ = self.end_menu_focus(true);
        if !self.leased {
            return;
        }
        if let Ok(_grab) = ServerGrab::new(&self.connection) {
            // Title/geometry may legitimately change on shutdown. PID + nonce
            // still prevent touching another owner or a reused XID.
            if self.owns_lease() == Ok(true) {
                let _ = self.set_shape(&[]);
                if let Ok(cookie) = self
                    .connection
                    .delete_property(self.window, self.atoms.token)
                {
                    let _ = cookie.check();
                }
                let _ = self.connection.flush();
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SavedProperty {
    Absent,
    Present {
        type_: Atom,
        format: u8,
        count: u32,
        bytes: Vec<u8>,
    },
}

impl SavedProperty {
    fn from_reply(reply: GetPropertyReply) -> Result<Self, String> {
        if reply.bytes_after != 0 {
            return Err(error("cannot preserve truncated property"));
        }
        if reply.type_ == u32::from(AtomEnum::NONE) {
            return Ok(Self::Absent);
        }
        if !matches!(reply.format, 8 | 16 | 32)
            || reply.value.len() != reply.value_len as usize * usize::from(reply.format / 8)
        {
            return Err(error("cannot preserve malformed property"));
        }
        Ok(Self::Present {
            type_: reply.type_,
            format: reply.format,
            count: reply.value_len,
            bytes: reply.value,
        })
    }
}

struct PreviousFocus {
    window: Window,
    pid: Option<u32>,
    class: SavedProperty,
    event_mask: EventMask,
    destroyed: bool,
}

struct MenuFocus {
    original: SavedProperty,
    previous: Option<PreviousFocus>,
    closing: bool,
}

fn menu_input_hints(original: &SavedProperty) -> Result<SavedProperty, String> {
    let SavedProperty::Present {
        type_,
        format: 32,
        count,
        bytes,
    } = original
    else {
        return Err(error(
            "passive Dock WM_HINTS must be initialized before opening a menu",
        ));
    };
    if *type_ != u32::from(AtomEnum::WM_HINTS) || *count < 2 || bytes.len() < 8 {
        return Err(error("invalid Dock WM_HINTS"));
    }
    let flags = u32::from_ne_bytes(bytes[0..4].try_into().unwrap());
    let input = u32::from_ne_bytes(bytes[4..8].try_into().unwrap());
    if flags & 1 == 0 || input != 0 {
        return Err(error(
            "ordinary Dock is not explicitly passive (WM_HINTS input=false)",
        ));
    }
    let mut changed = bytes.clone();
    changed[4..8].copy_from_slice(&1u32.to_ne_bytes());
    Ok(SavedProperty::Present {
        type_: *type_,
        format: 32,
        count: *count,
        bytes: changed,
    })
}

fn record_focus_event(previous: &mut PreviousFocus, event: &Event) {
    if matches!(event, Event::DestroyNotify(destroy) if destroy.window == previous.window) {
        previous.destroyed = true;
    }
}

fn drain_focus_events(
    connection: &RustConnection,
    mut previous: Option<&mut PreviousFocus>,
) -> Result<(), String> {
    while let Some(event) = connection.poll_for_event().map_err(error)? {
        if let Some(previous) = previous.as_deref_mut() {
            record_focus_event(previous, &event);
        }
    }
    Ok(())
}

fn should_restore_focus(
    requested: bool,
    dock_focused: bool,
    destroyed: bool,
    identity_matches: bool,
) -> bool {
    requested && dock_focused && !destroyed && identity_matches
}

fn decode_token(property: GetPropertyReply) -> Option<[u32; 3]> {
    if property.type_ != u32::from(AtomEnum::CARDINAL)
        || property.format != 32
        || property.value_len != 3
        || property.bytes_after != 0
    {
        return None;
    }
    let values: Vec<_> = property.value32()?.collect();
    values.try_into().ok()
}

fn lease_matches(
    expected: [u32; 3],
    actual_pid: Option<u32>,
    actual_marker: Option<[u32; 3]>,
) -> bool {
    actual_pid == Some(expected[0]) && actual_marker == Some(expected)
}

struct StackState {
    dock_frame: Window,
    highest_frame: Window,
    highest_index: usize,
    is_above: bool,
}

// QueryTree returns siblings bottom-to-top; unlike EWMH client list this order
// includes override-redirect overlays and resolves reparenting frame positions.
fn stacking(order: &[Window], dock: Window, targets: &[Window]) -> Option<StackState> {
    let dock_position = order.iter().position(|&w| w == dock)?;
    let (highest_index, highest_position) = targets
        .iter()
        .enumerate()
        .map(|(i, target)| {
            if *target == dock {
                None
            } else {
                order.iter().position(|w| w == target).map(|p| (i, p))
            }
        })
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .max_by_key(|(_, p)| *p)?;
    Some(StackState {
        dock_frame: dock,
        highest_frame: order[highest_position],
        highest_index,
        is_above: dock_position > highest_position,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(rectangles: &[[i32; 4]]) -> BTreeSet<(i32, i32)> {
        let mut points = BTreeSet::new();
        for &[x, y, w, h] in rectangles {
            for j in y..y + h {
                for i in x..x + w {
                    points.insert((i, j));
                }
            }
        }
        points
    }

    #[test]
    fn union_preserves_holes_and_overlap_without_full_window_interception() {
        let raw = [[0, 0, 4, 3], [2, 1, 4, 2], [8, 0, 2, 3]];
        let canonical = input_union(&raw, [12, 5]).unwrap();
        assert_eq!(pixels(&canonical), pixels(&raw));
        assert!(!pixels(&canonical).contains(&(7, 1)));
        assert!(!pixels(&canonical).contains(&(3, 4)));
        assert_eq!(canonical_union(&canonical), canonical);
    }

    #[test]
    fn clipping_handles_negative_coordinates_and_i32_overflow() {
        let got = input_union(
            &[
                [-3, -2, 6, 4],
                [i32::MAX, 0, i32::MAX, 2],
                [-1, 3, i32::MAX, 3],
            ],
            [9, 5],
        )
        .unwrap();
        assert_eq!(got, [[0, 0, 3, 2], [0, 3, 9, 2]]);
        assert!(input_union(&[[0, 0, -1, 3]], [9, 5]).is_err());
        assert!(input_union(&[], [9, 5]).unwrap().is_empty());
    }

    #[test]
    fn equivalent_server_decomposition_compares_as_a_region() {
        let submitted = [[0, 0, 8, 2], [0, 2, 3, 4]];
        let server = [[0, 0, 3, 6], [3, 0, 5, 2]];
        assert_eq!(canonical_union(&submitted), canonical_union(&server));
        let extra_input = [[0, 0, 8, 6]];
        assert_ne!(canonical_union(&submitted), canonical_union(&extra_input));
    }

    #[test]
    fn region_union_is_invariant_to_order_duplicates_and_adjacent_tiles() {
        for mask in 0u32..512 {
            let raw: Vec<_> = (0..9)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| [i % 3, i / 3, 1, 1])
                .collect();
            let mut doubled = raw.clone();
            doubled.reverse();
            doubled.extend(&raw);
            assert_eq!(pixels(&canonical_union(&doubled)), pixels(&raw));
            assert_eq!(canonical_union(&doubled), canonical_union(&raw));
        }
    }

    #[test]
    fn protocol_limits_are_rejected_instead_of_wrapping_coordinates() {
        assert!(valid_rect([0, 0, 0, 800]).is_err());
        assert!(valid_rect([0, 0, 65536, 800]).is_err());
        assert!(input_union(&[[40000, 0, 10, 10]], [50000, 800]).is_err());
        assert!(input_union(&vec![[0, 0, 1, 1]; MAX_REGIONS + 1], [10, 10]).is_err());
    }

    #[test]
    fn geometry_tolerance_does_not_overflow_or_accept_stale_size() {
        assert!(rect_matches([-100, 20, 1920, 1080], [-99, 19, 1921, 1080]));
        assert!(!rect_matches([0, 0, 1920, 1080], [0, 0, 1922, 1080]));
        assert!(!rect_matches([i32::MIN, 0, 1, 1], [i32::MAX, 0, 1, 1]));
    }

    fn passive_hints() -> SavedProperty {
        SavedProperty::Present {
            type_: AtomEnum::WM_HINTS.into(),
            format: 32,
            count: 9,
            bytes: [0x101u32, 0, 1, 400, 500, 600, 700, 800, 900]
                .into_iter()
                .flat_map(u32::to_ne_bytes)
                .collect(),
        }
    }

    #[test]
    fn menu_focus_changes_only_input_word_and_retains_exact_original_hints() {
        let original = passive_hints();
        let before = original.clone();
        let enabled = menu_input_hints(&original).unwrap();
        let SavedProperty::Present { bytes: a, .. } = &original else {
            panic!()
        };
        let SavedProperty::Present { bytes: b, .. } = enabled else {
            panic!()
        };
        assert_eq!(&a[..4], &b[..4]);
        assert_eq!(&a[8..], &b[8..]);
        assert_eq!(u32::from_ne_bytes(b[4..8].try_into().unwrap()), 1);
        assert_eq!(original, before);
    }

    #[test]
    fn uninitialized_or_already_focusable_dock_cannot_enter_menu_lease() {
        assert!(menu_input_hints(&SavedProperty::Absent).is_err());
        let enabled = menu_input_hints(&passive_hints()).unwrap();
        assert!(menu_input_hints(&enabled).is_err());
        let mut malformed = passive_hints();
        if let SavedProperty::Present { bytes, .. } = &mut malformed {
            bytes[0..4].copy_from_slice(&0u32.to_ne_bytes());
        }
        assert!(menu_input_hints(&malformed).is_err());
    }

    #[test]
    fn menu_close_never_steals_focus_after_an_action_or_outside_click() {
        assert!(should_restore_focus(true, true, false, true));
        assert!(!should_restore_focus(false, true, false, true));
        assert!(!should_restore_focus(true, false, false, true));
        assert!(!should_restore_focus(true, true, true, true));
        assert!(!should_restore_focus(true, true, false, false));
    }

    #[test]
    fn observed_destruction_permanently_rejects_same_pid_class_xid_reuse() {
        use x11rb::protocol::xproto::DestroyNotifyEvent;
        let mut previous = PreviousFocus {
            window: 81,
            pid: Some(900),
            class: SavedProperty::Absent,
            event_mask: EventMask::PROPERTY_CHANGE,
            destroyed: false,
        };
        let unrelated = Event::DestroyNotify(DestroyNotifyEvent {
            response_type: 17,
            sequence: 0,
            event: 80,
            window: 80,
        });
        record_focus_event(&mut previous, &unrelated);
        assert!(!previous.destroyed);
        let old_window = Event::DestroyNotify(DestroyNotifyEvent {
            response_type: 17,
            sequence: 1,
            event: 81,
            window: 81,
        });
        record_focus_event(&mut previous, &old_window);
        assert!(previous.destroyed);
        assert!(!should_restore_focus(true, true, previous.destroyed, true));
        record_focus_event(&mut previous, &unrelated);
        assert!(previous.destroyed);
        assert_eq!(previous.event_mask, EventMask::PROPERTY_CHANGE);
    }

    #[test]
    fn stale_lease_never_authorizes_reused_xid_even_with_the_same_pid() {
        let original = [800, 4, 0];
        assert!(lease_matches(original, Some(800), Some(original)));
        assert!(!lease_matches(original, None, Some(original)));
        assert!(!lease_matches(original, Some(801), Some(original)));
        assert!(!lease_matches(original, Some(800), None));
        assert!(!lease_matches(original, Some(800), Some([800, 5, 0])));
        assert!(!lease_matches(original, Some(800), Some([800, 4, 1])));
    }

    #[test]
    fn nonce_property_requires_exact_cardinal_type_length_and_no_truncation() {
        let mut property = GetPropertyReply {
            format: 32,
            sequence: 0,
            length: 3,
            type_: AtomEnum::CARDINAL.into(),
            bytes_after: 0,
            value_len: 3,
            value: [800u32, 4, 0]
                .into_iter()
                .flat_map(u32::to_ne_bytes)
                .collect(),
        };
        assert_eq!(decode_token(property.clone()), Some([800, 4, 0]));
        property.bytes_after = 4;
        assert_eq!(decode_token(property.clone()), None);
        property.bytes_after = 0;
        property.type_ = AtomEnum::WINDOW.into();
        assert_eq!(decode_token(property.clone()), None);
        property.type_ = AtomEnum::CARDINAL.into();
        property.value_len = 4;
        assert_eq!(decode_token(property), None);
    }

    #[test]
    fn stacking_uses_actual_root_sibling_order_and_highest_reference() {
        let order = [90, 101, 999, 202, 303];
        let state = stacking(&order, 202, &[303, 101]).unwrap();
        assert!(!state.is_above);
        assert_eq!(state.highest_frame, 303);
        assert_eq!(state.highest_index, 0);
        assert!(
            stacking(&[90, 101, 999, 303, 202], 202, &[101, 303])
                .unwrap()
                .is_above
        );
        assert!(stacking(&order, 202, &[202]).is_none());
        assert!(stacking(&order, 202, &[404]).is_none());
    }
}
