//! Worker-only input shaping for the two native Settings layout menus.
//!
//! The compositor still draws the entire transparent/shadow-padded client.
//! Only Shape INPUT is changed. No bounding shape, WM ancestor, other process,
//! restacking, focus or visibility is modified here. The caller must keep a
//! newly created menu hidden until this operation returns a verified success.

#![forbid(unsafe_code)]

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::io::Errno;
use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::io;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClipOrdering, ConnectionExt as _, GetPropertyReply, Rectangle, Window,
    WindowClass,
};
use x11rb::protocol::ErrorKind;
use x11rb::reexports::x11rb_protocol::{parse_display, xauth};
use x11rb::rust_connection::{DefaultStream, PollMode, RustConnection, Stream};
use x11rb::utils::RawFdContainer;

const LIMIT: Duration = Duration::from_secs(2);
const MAX_NODES: usize = 4096;
const MAX_PROPERTY_WORDS: u32 = 1024;
const TITLES: [&str; 2] = ["WacOS Layout Menu", "WacOS Layout Fullscreen"];

fn error(value: impl std::fmt::Display) -> String {
    format!("X11 窗口排列菜单输入区域：{value}")
}

fn gone(value: &ReplyError) -> bool {
    matches!(value, ReplyError::X11Error(e) if e.error_kind == ErrorKind::Window)
}

/// Keep this adapter on the menu's worker thread. A successful call retains its
/// X11 connection; a failure closes it (also releasing any failed server grab).
/// No connection, enumeration, or protocol wait belongs on a UI paint callback.
#[derive(Default)]
pub(super) struct Adapter {
    server: Option<Server>,
}

impl Adapter {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn ensure_input_region(
        &mut self,
        pid: u32,
        title: &str,
        inset_px: i32,
        size_px: [u32; 2],
    ) -> Result<(), String> {
        validate_owner(pid, title)?;
        let body = body_rectangle(inset_px, size_px)?;
        let display = local_display()?;
        if self
            .server
            .as_ref()
            .is_some_and(|server| server.display != display)
        {
            self.server = None;
        }
        if self.server.is_none() {
            self.server = Some(Server::connect(display)?);
        }
        let result = self
            .server
            .as_ref()
            .expect("server connected above")
            .ensure(pid, title, size_px, body);
        if result.is_err() {
            self.server = None;
        }
        result
    }
}

fn validate_owner(pid: u32, title: &str) -> Result<(), String> {
    if pid != std::process::id() || !TITLES.contains(&title) {
        return Err(error("只允许本进程的两个窗口排列菜单客户端"));
    }
    Ok(())
}

fn body_rectangle(inset: i32, size: [u32; 2]) -> Result<Rectangle, String> {
    let inset = u32::try_from(inset).map_err(|_| error("阴影边距不能为负数"))?;
    if inset > i16::MAX as u32 || size.iter().any(|&side| side == 0 || side > u16::MAX as u32) {
        return Err(error("物理像素几何超出 X Shape 可表示范围"));
    }
    let twice = inset * 2;
    if size.iter().any(|&side| side <= twice) {
        return Err(error("阴影边距没有留下非空菜单实体区域"));
    }
    Ok(Rectangle {
        x: inset as i16,
        y: inset as i16,
        width: (size[0] - twice) as u16,
        height: (size[1] - twice) as u16,
    })
}

fn local_display() -> Result<String, String> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s == "wayland")
    {
        return Err(error("Wayland 菜单输入区域尚未接入"));
    }
    let display = std::env::var("DISPLAY").map_err(|_| error("没有本机 X11 DISPLAY"))?;
    let parsed = parse_display::parse_display(Some(&display)).map_err(error)?;
    if !parsed
        .connect_instruction()
        .any(|a| matches!(a, parse_display::ConnectAddress::Socket(_)))
    {
        return Err(error("只支持本机 X11 Unix socket"));
    }
    Ok(display)
}

// Per-call deadlines cover blocking X11 setup/reply/flush, including a stopped
// X server. Readiness uses the same safe poll as x11rb's DefaultStream, with
// the operation's remaining timeout instead of an unbounded wait. Cell is
// deliberate: this is a single worker's
// connection, not a concurrently shared UI resource.
struct DeadlineStream {
    inner: DefaultStream,
    deadline: Cell<Instant>,
}

impl DeadlineStream {
    fn timed_out() -> io::Error {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "menu input-shape operation timed out",
        )
    }

    fn check(&self) -> io::Result<()> {
        if Instant::now() >= self.deadline.get() {
            Err(Self::timed_out())
        } else {
            Ok(())
        }
    }

    fn poll_with(
        &self,
        mode: PollMode,
        mut wait: impl FnMut(&mut [PollFd<'_>], &Timespec) -> rustix::io::Result<usize>,
    ) -> io::Result<()> {
        let mut flags = PollFlags::empty();
        if mode.readable() {
            flags |= PollFlags::IN;
        }
        if mode.writable() {
            flags |= PollFlags::OUT;
        }
        let mut fds = [PollFd::new(&self.inner, flags)];
        loop {
            // Never restart the two-second operation budget after EINTR or a
            // spurious wake. This also handles deadline resets between calls.
            let remaining = self
                .deadline
                .get()
                .checked_duration_since(Instant::now())
                .filter(|duration| !duration.is_zero())
                .ok_or_else(Self::timed_out)?;
            let timeout = Timespec::try_from(remaining)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid poll timeout"))?;
            fds[0].clear_revents();
            match wait(&mut fds, &timeout) {
                Ok(0) | Err(Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
                Ok(_) => {
                    self.check()?;
                    if fds[0].revents().contains(PollFlags::NVAL) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "invalid X11 socket",
                        ));
                    }
                    // HUP/ERR also wake the caller so its nonblocking read or
                    // write can report EOF/the actual transport error.
                    return Ok(());
                }
            }
        }
    }
}

impl Stream for DeadlineStream {
    fn poll(&self, mode: PollMode) -> io::Result<()> {
        self.poll_with(mode, |fds, timeout| poll(fds, Some(timeout)))
    }

    fn read(&self, buffer: &mut [u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.check()?;
        self.inner.read(buffer, fds)
    }

    fn write(&self, buffer: &[u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.check()?;
        self.inner.write(buffer, fds)
    }
}

type Conn = RustConnection<DeadlineStream>;

struct Atoms {
    pid: Atom,
    title: Atom,
    utf8: Atom,
    clients: Atom,
    type_: Atom,
    popup: Atom,
    menu: Atom,
    leader: Atom,
}

struct Server {
    connection: Conn,
    root: Window,
    display: String,
    atoms: Atoms,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    window: Window,
    pid: u32,
    title: Vec<u8>,
    class: Vec<u8>,
    leader: Vec<u32>,
    types: Vec<u32>,
}

impl Server {
    fn connect(display: String) -> Result<Self, String> {
        let parsed = parse_display::parse_display(Some(&display)).map_err(error)?;
        let address = parsed
            .connect_instruction()
            .find(|a| matches!(a, parse_display::ConnectAddress::Socket(_)))
            .ok_or_else(|| error("没有本机 X11 Unix socket"))?;
        let (inner, (family, address)) = DefaultStream::connect(&address).map_err(error)?;
        // Same policy as x11rb's normal connector: missing .Xauthority is not
        // proof that this local server requires a cookie. The server decides.
        let (auth_name, auth_data) = xauth::get_auth(family, &address, parsed.display)
            .unwrap_or(None)
            .unwrap_or_default();
        let connection = Conn::connect_to_stream_with_auth_info(
            DeadlineStream {
                inner,
                deadline: Cell::new(Instant::now() + LIMIT),
            },
            usize::from(parsed.screen),
            auth_name,
            auth_data,
        )
        .map_err(error)?;
        let root = connection.setup().roots[usize::from(parsed.screen)].root;
        let version = connection
            .shape_query_version()
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if (version.major_version, version.minor_version) < (1, 1) {
            return Err(error("X Shape 1.1 INPUT 扩展不可用"));
        }
        let atom = |name: &[u8]| -> Result<Atom, String> {
            Ok(connection
                .intern_atom(false, name)
                .map_err(error)?
                .reply()
                .map_err(error)?
                .atom)
        };
        let atoms = Atoms {
            pid: atom(b"_NET_WM_PID")?,
            title: atom(b"_NET_WM_NAME")?,
            utf8: atom(b"UTF8_STRING")?,
            clients: atom(b"_NET_CLIENT_LIST")?,
            type_: atom(b"_NET_WM_WINDOW_TYPE")?,
            popup: atom(b"_NET_WM_WINDOW_TYPE_POPUP_MENU")?,
            menu: atom(b"_NET_WM_WINDOW_TYPE_MENU")?,
            leader: atom(b"WM_CLIENT_LEADER")?,
        };
        Ok(Self {
            connection,
            root,
            display,
            atoms,
        })
    }

    fn property(&self, window: Window, atom: Atom) -> Result<Option<GetPropertyReply>, String> {
        match self
            .connection
            .get_property(false, window, atom, AtomEnum::ANY, 0, MAX_PROPERTY_WORDS)
            .map_err(error)?
            .reply()
        {
            Ok(value) if value.type_ == 0 => Ok(None),
            Ok(value) if value.bytes_after != 0 => Err(error("客户端属性超出读取上限")),
            Ok(value) => Ok(Some(value)),
            Err(e) if gone(&e) => Ok(None),
            Err(e) => Err(error(e)),
        }
    }

    fn words(&self, window: Window, atom: Atom, type_: Atom) -> Result<Vec<u32>, String> {
        let Some(value) = self.property(window, atom)? else {
            return Ok(Vec::new());
        };
        if value.type_ != type_ || value.format != 32 {
            return Err(error("客户端属性类型无效"));
        }
        let words = value
            .value32()
            .ok_or_else(|| error("客户端属性不是 32 位值"))?
            .collect();
        Ok(words)
    }

    fn identity(&self, window: Window, pid: u32, title: &str) -> Result<Option<Identity>, String> {
        if self.words(window, self.atoms.pid, AtomEnum::CARDINAL.into())? != [pid] {
            return Ok(None);
        }
        let Some(name) = self.property(window, self.atoms.title)? else {
            return Ok(None);
        };
        if name.type_ != self.atoms.utf8 || name.format != 8 || name.value != title.as_bytes() {
            return Ok(None);
        }
        let Some(class) = self.property(window, AtomEnum::WM_CLASS.into())? else {
            return Ok(None);
        };
        if class.type_ != u32::from(AtomEnum::STRING) || class.format != 8 || class.value.is_empty()
        {
            return Ok(None);
        }
        let types = self.words(window, self.atoms.type_, AtomEnum::ATOM.into())?;
        if !types
            .first()
            .is_some_and(|t| *t == self.atoms.popup || *t == self.atoms.menu)
        {
            return Ok(None);
        }
        let leader = self.words(window, self.atoms.leader, AtomEnum::WINDOW.into())?;
        if leader.len() > 1 {
            return Err(error("客户端 leader 身份无效"));
        }
        Ok(Some(Identity {
            window,
            pid,
            title: name.value,
            class: class.value,
            leader,
            types,
        }))
    }

    fn discover(&self, pid: u32, title: &str) -> Result<Identity, String> {
        let mut possible: HashSet<Window> = self
            .words(self.root, self.atoms.clients, AtomEnum::WINDOW.into())?
            .into_iter()
            .collect();
        let mut visited = HashSet::new();
        let mut queue = VecDeque::from([self.root]);
        // QueryTree is essential: initially hidden clients and override-redirect
        // popups need not appear in any EWMH client list. Walk through ancestors;
        // never treat a WM frame as the client or stop at a foreign ancestor PID.
        while let Some(window) = queue.pop_front() {
            if !visited.insert(window) {
                continue;
            }
            if visited.len() > MAX_NODES || possible.len() > MAX_NODES {
                return Err(error("窗口枚举超限，无法证明菜单身份唯一"));
            }
            self.connection.stream().check().map_err(error)?;
            if window != self.root {
                possible.insert(window);
            }
            match self.connection.query_tree(window).map_err(error)?.reply() {
                Ok(tree) => queue.extend(tree.children),
                Err(e) if gone(&e) => {}
                Err(e) => return Err(error(e)),
            }
        }
        let mut found = None;
        for window in possible {
            self.connection.stream().check().map_err(error)?;
            if let Some(identity) = self.identity(window, pid, title)? {
                if found.is_some() {
                    return Err(error("同名菜单客户端不唯一，暂不修改输入区域"));
                }
                found = Some(identity);
            }
        }
        found.ok_or_else(|| error("未发现本进程的精确菜单客户端，窗口可能尚未创建"))
    }

    fn verify(&self, identity: &Identity, title: &str, size: [u32; 2]) -> Result<(), String> {
        if self
            .identity(identity.window, identity.pid, title)?
            .as_ref()
            != Some(identity)
        {
            return Err(error("菜单客户端身份已变化"));
        }
        let geometry = self
            .connection
            .get_geometry(identity.window)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if geometry.root != self.root
            || [u32::from(geometry.width), u32::from(geometry.height)] != size
        {
            return Err(error("菜单实际物理尺寸尚未与请求一致"));
        }
        let attributes = self
            .connection
            .get_window_attributes(identity.window)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if attributes.class != WindowClass::INPUT_OUTPUT {
            return Err(error("菜单不是可绘制客户端窗口"));
        }
        // Deliberately no VIEWABLE requirement: this handshake precedes map.
        Ok(())
    }

    fn shape(&self, window: Window) -> Result<Vec<Rectangle>, String> {
        let shape = self
            .connection
            .shape_get_rectangles(window, SK::INPUT)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        Ok(shape.rectangles)
    }

    fn ensure(&self, pid: u32, title: &str, size: [u32; 2], body: Rectangle) -> Result<(), String> {
        self.connection
            .stream()
            .deadline
            .set(Instant::now() + LIMIT);
        let identity = self.discover(pid, title)?;
        // Keep only identity/geometry/shape requests in the short grab. No tree
        // enumeration, rendering, filesystem I/O, mapping or WM acknowledgement
        // occurs while other clients are stopped. This closes the recycled-XID
        // race between ownership validation and the sole input-shape mutation.
        let mut grab = ServerGrab::new(&self.connection)?;
        self.verify(&identity, title, size)?;
        if !shape_is_body(&self.shape(identity.window)?, body) {
            self.connection
                .shape_rectangles(
                    SO::SET,
                    SK::INPUT,
                    ClipOrdering::UNSORTED,
                    identity.window,
                    0,
                    0,
                    &[body],
                )
                .map_err(error)?
                .check()
                .map_err(error)?;
        }
        self.verify(&identity, title, size)?;
        if !shape_is_body(&self.shape(identity.window)?, body) {
            return Err(error("菜单 INPUT 区域读回与实体矩形不一致"));
        }
        // Releasing the short grab is part of successful acknowledgement. In
        // particular, a deadline expiring on ungrab cannot silently retain a
        // frozen server through this adapter's cached connection.
        grab.release()
    }
}

fn shape_is_body(rectangles: &[Rectangle], expected: Rectangle) -> bool {
    matches!(rectangles, [actual] if actual.x == expected.x && actual.y == expected.y
        && actual.width == expected.width && actual.height == expected.height)
}

struct ServerGrab<'a> {
    connection: &'a Conn,
    active: bool,
}

impl<'a> ServerGrab<'a> {
    fn new(connection: &'a Conn) -> Result<Self, String> {
        connection
            .grab_server()
            .map_err(error)?
            .check()
            .map_err(error)?;
        Ok(Self {
            connection,
            active: true,
        })
    }

    fn release(&mut self) -> Result<(), String> {
        self.connection
            .ungrab_server()
            .map_err(error)?
            .check()
            .map_err(error)?;
        self.connection.flush().map_err(error)?;
        self.active = false;
        Ok(())
    }
}

impl Drop for ServerGrab<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if let Ok(cookie) = self.connection.ungrab_server() {
            let _ = cookie.check();
        }
        let _ = self.connection.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};

    fn socket_pair(timeout: Duration) -> (DeadlineStream, UnixStream) {
        let (reader, peer) = UnixStream::pair().unwrap();
        let (inner, _) = DefaultStream::from_unix_stream(reader).unwrap();
        (
            DeadlineStream {
                inner,
                deadline: Cell::new(Instant::now() + timeout),
            },
            peer,
        )
    }

    fn peer_watchdog(
        peer: UnixStream,
    ) -> (
        Arc<AtomicBool>,
        mpsc::Sender<()>,
        std::thread::JoinHandle<()>,
    ) {
        let closed = Arc::new(AtomicBool::new(false));
        let triggered = Arc::clone(&closed);
        let (cancel, wait) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            if matches!(
                wait.recv_timeout(Duration::from_millis(500)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                triggered.store(true, Ordering::SeqCst);
            }
            drop(peer);
        });
        (closed, cancel, thread)
    }

    #[test]
    fn deadline_socket_readiness_modes_and_peer_close_reach_real_io() {
        let (stream, mut peer) = socket_pair(Duration::from_secs(1));
        let mut fds = Vec::new();
        let mut byte = [0];
        assert_eq!(
            stream.read(&mut byte, &mut fds).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        stream.poll(PollMode::Writable).unwrap();
        stream.poll(PollMode::ReadAndWritable).unwrap();
        peer.write_all(b"x").unwrap();
        stream.poll(PollMode::Readable).unwrap();
        assert_eq!(stream.read(&mut byte, &mut fds).unwrap(), 1);
        assert_eq!(byte, *b"x");
        drop(peer);
        stream.poll(PollMode::Readable).unwrap();
        assert_eq!(stream.read(&mut byte, &mut fds).unwrap(), 0);
    }

    #[test]
    fn deadline_socket_readable_wait_does_not_wake_for_writability() {
        let (stream, mut peer) = socket_pair(Duration::from_secs(1));
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let writer = std::thread::spawn(move || {
            entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            peer.write_all(b"r").unwrap();
            peer
        });
        let mut entered = Some(entered_tx);
        stream
            .poll_with(PollMode::Readable, |fds, timeout| {
                if let Some(tx) = entered.take() {
                    tx.send(()).unwrap();
                }
                poll(fds, Some(timeout))
            })
            .unwrap();
        let mut byte = [0];
        // If OUT was requested accidentally, poll would return before this
        // byte exists. A real nonblocking read distinguishes the two paths.
        assert_eq!(stream.read(&mut byte, &mut Vec::new()).unwrap(), 1);
        assert_eq!(byte, *b"r");
        drop(writer.join().unwrap());
    }

    #[test]
    fn deadline_socket_timeout_is_bounded_and_can_be_reset_between_operations() {
        let timeout = Duration::from_millis(30);
        let (stream, peer) = socket_pair(timeout);
        // Bound this regression even if poll accidentally reverts to an
        // unbounded wait: closing our peer wakes that incorrect implementation.
        let (watchdog_closed, cancel_watchdog, watchdog) = peer_watchdog(peer);
        let deadline = stream.deadline.get();
        assert_eq!(
            stream.poll(PollMode::Readable).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert!(
            !watchdog_closed.load(Ordering::SeqCst),
            "poll must reach its own deadline before peer-close wakes it"
        );
        assert!(Instant::now() >= deadline);
        assert_eq!(stream.deadline.get(), deadline);
        // Even a writable socket must reject the already-expired operation.
        assert_eq!(
            stream.poll(PollMode::Writable).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        stream.deadline.set(Instant::now() + Duration::from_secs(1));
        stream.poll(PollMode::Writable).unwrap();
        cancel_watchdog.send(()).unwrap();
        watchdog.join().unwrap();
    }

    #[test]
    fn deadline_socket_injected_eintr_retries_real_poll_with_remaining_budget() {
        let (stream, peer) = socket_pair(Duration::from_millis(60));
        let (watchdog_closed, cancel_watchdog, watchdog) = peer_watchdog(peer);
        let deadline = stream.deadline.get();
        let mut timeouts = Vec::new();
        let result = stream.poll_with(PollMode::Readable, |fds, timeout| {
            timeouts.push(Duration::try_from(*timeout).unwrap());
            if timeouts.len() <= 2 {
                // Inject only the syscall's EINTR result, not its retry or
                // clock. The final wait uses this actual Unix socket/kernel.
                std::thread::sleep(Duration::from_millis(10));
                Err(Errno::INTR)
            } else {
                poll(fds, Some(timeout))
            }
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(
            !watchdog_closed.load(Ordering::SeqCst),
            "interrupted waits must retain the deadline, not await peer-close"
        );
        assert!(timeouts.len() >= 3, "must retry both interrupted waits");
        assert!(timeouts[1] + Duration::from_millis(8) < timeouts[0]);
        assert!(timeouts[2] + Duration::from_millis(8) < timeouts[1]);
        assert_eq!(stream.deadline.get(), deadline);
        cancel_watchdog.send(()).unwrap();
        watchdog.join().unwrap();
    }

    #[test]
    fn deadline_socket_interruption_at_expiry_does_not_make_another_syscall() {
        let (stream, _peer) = socket_pair(Duration::from_millis(5));
        let mut calls = 0;
        let result = stream.poll_with(PollMode::Readable, |_, _| {
            calls += 1;
            std::thread::sleep(Duration::from_millis(10));
            Err(Errno::INTR)
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(calls, 1);
    }

    #[test]
    fn shadow_padding_never_becomes_input_body_at_one_or_two_x() {
        for scale in [1, 2] {
            let body =
                body_rectangle(24 * scale, [312 * scale as u32, 266 * scale as u32]).unwrap();
            assert_eq!([body.x, body.y], [24 * scale as i16; 2]);
            assert_eq!(
                [body.width, body.height],
                [264 * scale as u16, 218 * scale as u16]
            );
            assert!(shape_is_body(&[body], body));
            let full = Rectangle {
                x: 0,
                y: 0,
                width: 312 * scale as u16,
                height: 266 * scale as u16,
            };
            assert!(!shape_is_body(&[full], body));
            assert!(!shape_is_body(&[], body));
        }
    }

    #[test]
    fn no_wrapping_clipping_empty_body_or_other_process_can_be_authorized() {
        for (inset, size) in [
            (-1, [312, 266]),
            (24, [48, 266]),
            (24, [312, 0]),
            (32768, [65535, 65535]),
            (0, [65536, 266]),
            (i32::MAX, [312, 266]),
        ] {
            assert!(body_rectangle(inset, size).is_err());
        }
        assert!(validate_owner(std::process::id(), TITLES[0]).is_ok());
        assert!(validate_owner(std::process::id(), TITLES[1]).is_ok());
        assert!(validate_owner(std::process::id(), "WacOS Linux").is_err());
        assert!(validate_owner(std::process::id(), "WacOS Layout Menu ").is_err());
        assert!(validate_owner(std::process::id().wrapping_add(1), TITLES[0]).is_err());
    }
}
