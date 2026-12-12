//! Worker-only native observation for the ordinary Settings zoom animation.
//!
//! The lease is the existing shared Genie/Zoom visibility lease. Observations
//! never move, focus, map, redirect or change a window. A successful first-cover
//! check reads the compositor's named backing pixmap after drawing/swap; it is
//! not a compositor presentation or display scanout fence.

#![forbid(unsafe_code)]

use super::window_effects_x11::{self, OpacityLease};
use eframe::egui::ColorImage;
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::io::Errno;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io;
use std::time::{Duration, Instant};
use wacos_linux_preview::window_layout::RectI;
use wacos_linux_preview::window_layout_x11::{self, LayoutContext, TargetHint, WindowIdentity};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::composite::ConnectionExt as _;
use x11rb::protocol::render::{ConnectionExt as _, Directformat, PictType};
use x11rb::protocol::shape::{ConnectionExt as _, SK};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, GetPropertyReply, ImageFormat, ImageOrder, MapState,
    Window, WindowClass,
};
use x11rb::protocol::ErrorKind;
use x11rb::reexports::x11rb_protocol::{parse_display, xauth};
use x11rb::rust_connection::{DefaultStream, PollMode, RustConnection, Stream};
use x11rb::utils::RawFdContainer;

const LIMIT: Duration = Duration::from_secs(2);
const MAX_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_NODES: usize = 4096;
const MAX_PROPERTY_WORDS: u32 = 16384;
const TITLE: &str = "WacOS Zoom";
/// Fixed physical inset excludes the source's rounded-corner boundary. Each
/// sample lies within the remaining client interior.
const INTERIOR_MARGIN: i32 = 16;

type Result<T> = std::result::Result<T, String>;

fn error(value: impl std::fmt::Display) -> String {
    format!("X11 window zoom: {value}")
}

fn gone(value: &ReplyError) -> bool {
    matches!(value, ReplyError::X11Error(e) if e.error_kind == ErrorKind::Window)
}

pub(super) struct PreparedNative {
    pub lease: OpacityLease,
    pub context: LayoutContext,
    pub observer: SnapshotObserver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TargetGeometry {
    pub rect: [i32; 4],
    pub maximized_axes: [bool; 2],
    pub mapped: bool,
}

/// Capture/prepare uses the real target title, not the overlay's TITLE.
pub(super) fn prepare(title: &str, rect: [i32; 4]) -> Result<PreparedNative> {
    validate_rect(rect)?;
    let right = rect[0]
        .checked_add(rect[2])
        .ok_or_else(|| error("target x overflow"))?;
    let bottom = rect[1]
        .checked_add(rect[3])
        .ok_or_else(|| error("target y overflow"))?;
    let hint = TargetHint {
        pid: std::process::id(),
        title: title.to_owned(),
        client: RectI::new(rect[0], rect[1], right, bottom),
    };
    let context = window_layout_x11::context(&hint, [rect[0], rect[1]])?;
    let lease = window_effects_x11::prepare_owned(title, rect)?;
    if lease.window_id() != context.target.window {
        return Err(error(
            "target changed between context and opacity preparation",
        ));
    }
    // Failure drops the prepared lease, removing only its own nonce.
    let observer = SnapshotObserver::connect(&context.target)?;
    Ok(PreparedNative {
        lease,
        context,
        observer,
    })
}

struct DeadlineStream {
    inner: DefaultStream,
    deadline: Cell<Instant>,
}

impl DeadlineStream {
    fn timeout() -> io::Error {
        io::Error::new(io::ErrorKind::TimedOut, "window zoom observation timed out")
    }
    fn check(&self) -> io::Result<()> {
        if Instant::now() >= self.deadline.get() {
            Err(Self::timeout())
        } else {
            Ok(())
        }
    }
}

impl Stream for DeadlineStream {
    fn poll(&self, mode: PollMode) -> io::Result<()> {
        let mut flags = PollFlags::empty();
        if mode.readable() {
            flags |= PollFlags::IN;
        }
        if mode.writable() {
            flags |= PollFlags::OUT;
        }
        let mut fds = [PollFd::new(&self.inner, flags)];
        loop {
            let remaining = self
                .deadline
                .get()
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or_else(Self::timeout)?;
            let timeout = Timespec::try_from(remaining)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid X11 timeout"))?;
            fds[0].clear_revents();
            match poll(&mut fds, Some(&timeout)) {
                Ok(0) | Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
                Ok(_) => {
                    self.check()?;
                    if fds[0].revents().contains(PollFlags::NVAL) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "invalid X11 socket",
                        ));
                    }
                    return Ok(());
                }
            }
        }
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
    leader: Atom,
    nonce: Atom,
    state: Atom,
    max_h: Atom,
    max_v: Atom,
    above: Atom,
    type_: Atom,
    utility: Atom,
    active: Atom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    window: Window,
    pid: u32,
    title: String,
    class: Vec<u8>,
    leader: Option<Window>,
    root: Window,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TargetSample {
    identity: Identity,
    nonce: Vec<u32>,
    rect: [i32; 4],
    mapped: MapState,
    states: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OverlaySample {
    identity: Identity,
    rect: [i32; 4],
    mapped: MapState,
    visual: u32,
    depth: u8,
    border: u16,
    override_redirect: bool,
    states: Vec<u32>,
    types: Vec<u32>,
    hints: Vec<u32>,
    input: Vec<(i16, i16, u16, u16)>,
    focus: Window,
    active: Vec<u32>,
}

/// Single-worker connection. Keep this with the still-owned OpacityLease;
/// any changed target nonce/identity is a hard error, never a new match.
pub(super) struct SnapshotObserver {
    connection: Conn,
    display: String,
    root: Window,
    atoms: Atoms,
    target: Identity,
    nonce: Vec<u32>,
    visuals: HashMap<u32, Directformat>,
    pending_reason: Cell<&'static str>,
}

impl SnapshotObserver {
    fn connect(target: &WindowIdentity) -> Result<Self> {
        let display = std::env::var("DISPLAY").map_err(error)?;
        let parsed = parse_display::parse_display(Some(&display)).map_err(error)?;
        let address = parsed
            .connect_instruction()
            .find(|a| matches!(a, parse_display::ConnectAddress::Socket(_)))
            .ok_or_else(|| error("only local X11 Unix sockets are supported"))?;
        let (inner, (family, address)) = DefaultStream::connect(&address).map_err(error)?;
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
        let screen = usize::from(parsed.screen);
        let root = connection
            .setup()
            .roots
            .get(screen)
            .ok_or_else(|| error("invalid X11 screen"))?
            .root;
        if target.pid != std::process::id() || target.root != root {
            return Err(error("target is not owned on the connected X11 root"));
        }
        let version = connection
            .composite_query_version(0, 4)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if version.major_version == 0 && version.minor_version < 2 {
            return Err(error("XComposite 0.2 is required"));
        }
        let shape = connection
            .shape_query_version()
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if (shape.major_version, shape.minor_version) < (1, 1) {
            return Err(error("X Shape INPUT 1.1 is required"));
        }
        let formats = connection
            .render_query_pict_formats()
            .map_err(error)?
            .reply()
            .map_err(error)?;
        let mut visuals = HashMap::new();
        for depth in &formats
            .screens
            .get(screen)
            .ok_or_else(|| error("missing Render screen"))?
            .depths
        {
            for visual in &depth.visuals {
                if let Some(format) = formats
                    .formats
                    .iter()
                    .find(|f| f.id == visual.format && f.type_ == PictType::DIRECT)
                {
                    visuals.insert(visual.visual, format.direct);
                }
            }
        }
        let atom = |name: &[u8]| -> Result<Atom> {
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
            leader: atom(b"WM_CLIENT_LEADER")?,
            nonce: atom(b"_WACOS_GENIE_OPACITY_LEASE")?,
            state: atom(b"_NET_WM_STATE")?,
            max_h: atom(b"_NET_WM_STATE_MAXIMIZED_HORZ")?,
            max_v: atom(b"_NET_WM_STATE_MAXIMIZED_VERT")?,
            above: atom(b"_NET_WM_STATE_ABOVE")?,
            type_: atom(b"_NET_WM_WINDOW_TYPE")?,
            utility: atom(b"_NET_WM_WINDOW_TYPE_UTILITY")?,
            active: atom(b"_NET_ACTIVE_WINDOW")?,
        };
        let expected = Identity {
            window: target.window,
            pid: target.pid,
            title: target.title.clone(),
            class: target.class.clone(),
            leader: target.client_leader,
            root: target.root,
        };
        let mut observer = Self {
            connection,
            display,
            root,
            atoms,
            target: expected,
            nonce: Vec::new(),
            visuals,
            pending_reason: Cell::new(""),
        };
        if observer.identity(target.window)? != observer.target {
            return Err(error("target identity changed before observer binding"));
        }
        observer.nonce = observer.words(
            target.window,
            observer.atoms.nonce,
            AtomEnum::CARDINAL.into(),
        )?;
        if observer.nonce.len() != 3 || observer.nonce[0] != target.pid {
            return Err(error("target has no valid prepared opacity nonce"));
        }
        observer.read_target()?;
        Ok(observer)
    }

    fn begin(&self) -> Result<()> {
        if std::env::var("DISPLAY").ok().as_deref() != Some(self.display.as_str()) {
            return Err(error("DISPLAY changed after target binding"));
        }
        self.connection
            .stream()
            .deadline
            .set(Instant::now() + LIMIT);
        Ok(())
    }

    pub fn root_rect(&self) -> Result<[i32; 4]> {
        self.begin()?;
        let a = self
            .connection
            .get_geometry(self.root)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        let b = self
            .connection
            .get_geometry(self.root)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if (a.root, a.width, a.height) != (b.root, b.width, b.height) {
            return Err(error("root resized while observing"));
        }
        let rect = [0, 0, i32::from(b.width), i32::from(b.height)];
        validate_rect(rect)?;
        Ok(rect)
    }

    pub fn read_target(&self) -> Result<TargetGeometry> {
        self.begin()?;
        let before = self.target_sample()?;
        let after = self.target_sample()?;
        if before != after {
            return Err(error("target changed during observation; retry"));
        }
        let axes = [
            after.states.contains(&self.atoms.max_h),
            after.states.contains(&self.atoms.max_v),
        ];
        Ok(TargetGeometry {
            rect: after.rect,
            maximized_axes: axes,
            mapped: after.mapped == MapState::VIEWABLE,
        })
    }

    fn property(&self, window: Window, atom: Atom) -> Result<Option<GetPropertyReply>> {
        let reply = self
            .connection
            .get_property(false, window, atom, AtomEnum::ANY, 0, MAX_PROPERTY_WORDS)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if reply.bytes_after != 0 {
            return Err(error("property exceeds bounded read"));
        }
        Ok((reply.type_ != u32::from(AtomEnum::NONE)).then_some(reply))
    }

    fn words(&self, window: Window, atom: Atom, type_: Atom) -> Result<Vec<u32>> {
        let Some(reply) = self.property(window, atom)? else {
            return Ok(Vec::new());
        };
        if reply.type_ != type_ || reply.format != 32 {
            return Err(error("invalid word property"));
        }
        let words = reply
            .value32()
            .ok_or_else(|| error("invalid word payload"))?
            .collect();
        Ok(words)
    }

    fn bytes(&self, window: Window, atom: Atom, type_: Atom) -> Result<Vec<u8>> {
        let Some(reply) = self.property(window, atom)? else {
            return Ok(Vec::new());
        };
        if reply.type_ != type_ || reply.format != 8 {
            return Err(error("invalid text property"));
        }
        Ok(reply.value)
    }

    fn identity(&self, window: Window) -> Result<Identity> {
        let pids = self.words(window, self.atoms.pid, AtomEnum::CARDINAL.into())?;
        let [pid] = pids.as_slice() else {
            return Err(error("missing unique PID"));
        };
        let name = self.bytes(window, self.atoms.title, self.atoms.utf8)?;
        let title = if name.is_empty() {
            String::from_utf8_lossy(&self.bytes(
                window,
                AtomEnum::WM_NAME.into(),
                AtomEnum::STRING.into(),
            )?)
            .into_owned()
        } else {
            String::from_utf8(name).map_err(error)?
        };
        let class = self.bytes(window, AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into())?;
        let leaders = self.words(window, self.atoms.leader, AtomEnum::WINDOW.into())?;
        if title.is_empty() || class.is_empty() || leaders.len() > 1 {
            return Err(error("incomplete window identity"));
        }
        let geometry = self
            .connection
            .get_geometry(window)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        Ok(Identity {
            window,
            pid: *pid,
            title,
            class,
            leader: leaders.first().copied(),
            root: geometry.root,
        })
    }

    fn geometry(&self, window: Window) -> Result<([i32; 4], u8, u16)> {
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
        if g.root != self.root || !p.same_screen {
            return Err(error("window moved to another X11 root"));
        }
        let rect = [
            i32::from(p.dst_x),
            i32::from(p.dst_y),
            i32::from(g.width),
            i32::from(g.height),
        ];
        validate_rect(rect)?;
        Ok((rect, g.depth, g.border_width))
    }

    fn target_sample(&self) -> Result<TargetSample> {
        let identity = self.identity(self.target.window)?;
        let nonce = self.words(
            self.target.window,
            self.atoms.nonce,
            AtomEnum::CARDINAL.into(),
        )?;
        if identity != self.target || nonce != self.nonce {
            return Err(error("target identity or opacity nonce changed"));
        }
        let (rect, _, _) = self.geometry(self.target.window)?;
        let attributes = self
            .connection
            .get_window_attributes(self.target.window)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        let states = self.words(self.target.window, self.atoms.state, AtomEnum::ATOM.into())?;
        Ok(TargetSample {
            identity,
            nonce,
            rect,
            mapped: attributes.map_state,
            states,
        })
    }

    fn find_overlay(&self, rect: [i32; 4]) -> Result<Option<Window>> {
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::from([self.root]);
        let mut matches = Vec::new();
        while let Some(window) = queue.pop_front() {
            self.connection.stream().check().map_err(error)?;
            if !seen.insert(window) {
                continue;
            }
            if seen.len() > MAX_NODES {
                return Err(error("incomplete overlay tree enumeration"));
            }
            let tree = match self.connection.query_tree(window).map_err(error)?.reply() {
                Ok(tree) => tree,
                Err(e) if gone(&e) => continue,
                Err(e) => return Err(error(e)),
            };
            queue.extend(tree.children);
            if window == self.root {
                continue;
            }
            if self.words(window, self.atoms.pid, AtomEnum::CARDINAL.into())?
                != [std::process::id()]
            {
                continue;
            }
            if self.bytes(window, self.atoms.title, self.atoms.utf8)? != TITLE.as_bytes() {
                continue;
            }
            if self.geometry(window)?.0 == rect {
                matches.push(window);
            }
        }
        match matches.as_slice() {
            [] => Ok(None),
            [window] => Ok(Some(*window)),
            _ => Err(error("ambiguous owned Zoom overlay")),
        }
    }

    fn overlay_sample(&self, window: Window) -> Result<OverlaySample> {
        let identity = self.identity(window)?;
        if identity.pid != std::process::id()
            || identity.title != TITLE
            || identity.root != self.root
        {
            return Err(error("Zoom overlay identity changed"));
        }
        let (rect, depth, border) = self.geometry(window)?;
        let attrs = self
            .connection
            .get_window_attributes(window)
            .map_err(error)?
            .reply()
            .map_err(error)?;
        if attrs.class != WindowClass::INPUT_OUTPUT {
            return Err(error("Zoom overlay is not InputOutput"));
        }
        let input = self
            .connection
            .shape_get_rectangles(window, SK::INPUT)
            .map_err(error)?
            .reply()
            .map_err(error)?
            .rectangles;
        if input.len() > 16384 {
            return Err(error("overlay input shape exceeds limit"));
        }
        Ok(OverlaySample {
            identity,
            rect,
            mapped: attrs.map_state,
            visual: attrs.visual,
            depth,
            border,
            override_redirect: attrs.override_redirect,
            input: input
                .into_iter()
                .map(|r| (r.x, r.y, r.width, r.height))
                .collect(),
            states: self.words(window, self.atoms.state, AtomEnum::ATOM.into())?,
            types: self.words(window, self.atoms.type_, AtomEnum::ATOM.into())?,
            hints: self.words(window, AtomEnum::WM_HINTS.into(), AtomEnum::WM_HINTS.into())?,
            focus: self
                .connection
                .get_input_focus()
                .map_err(error)?
                .reply()
                .map_err(error)?
                .focus,
            active: self.words(self.root, self.atoms.active, AtomEnum::WINDOW.into())?,
        })
    }

    fn root_child(&self, mut window: Window) -> Result<Window> {
        for _ in 0..16 {
            let tree = self
                .connection
                .query_tree(window)
                .map_err(error)?
                .reply()
                .map_err(error)?;
            if tree.root != self.root || tree.parent == x11rb::NONE {
                return Err(error("overlay has no ancestor on this root"));
            }
            if tree.parent == self.root {
                return Ok(window);
            }
            window = tree.parent;
        }
        Err(error("overlay ancestry exceeds bound"))
    }

    fn pending(&self, reason: &'static str, details: impl FnOnce() -> String) -> Result<bool> {
        if self.pending_reason.replace(reason) != reason
            && std::env::var_os("WACOS_ZOOM_TRACE").is_some_and(|v| v == "1")
        {
            eprintln!("Zoom readback pending: {reason} {}", details());
        }
        Ok(false)
    }

    /// True only after the currently named native backing pixmap contains the
    /// old snapshot in separated interior regions, with at most one UNORM8
    /// code difference per channel. This bounds readback work on large clients.
    /// False is pending mapping/geometry/protocol/pixels, not permission to hide.
    /// Err is invalid identity, failed transport, unsupported format or resource.
    pub fn first_snapshot_ready(
        &self,
        overlay_rect: [i32; 4],
        source_rect: [i32; 4],
        captured: &ColorImage,
    ) -> Result<bool> {
        self.begin()?;
        validate_rect(overlay_rect)?;
        validate_rect(source_rect)?;
        if captured.size != [source_rect[2] as usize, source_rect[3] as usize]
            || captured.pixels.len() != captured.size[0] * captured.size[1]
        {
            return Err(error("snapshot dimensions do not match the source client"));
        }
        interior_crop(overlay_rect, source_rect)?;
        let target_before = self.target_sample()?;
        let Some(window) = self.find_overlay(overlay_rect)? else {
            return self.pending("window", || format!("{overlay_rect:?}"));
        };
        let before = self.overlay_sample(window)?;
        if before.rect != overlay_rect || before.mapped != MapState::VIEWABLE {
            return self.pending("mapping", || format!("{before:?}"));
        }
        if before.depth != 32 || before.border != 0 || before.override_redirect {
            return Err(error("Zoom requires a managed borderless depth-32 client"));
        }
        if !before.input.is_empty()
            || before.hints.len() < 2
            || before.hints[0] & 1 == 0
            || before.hints[1] != 0
            || before.focus == window
            || before.active.contains(&window)
            || !before.states.contains(&self.atoms.above)
            || !before.types.contains(&self.atoms.utility)
        {
            return self.pending("protocol", || format!("{before:?}"));
        }
        // KWin redirects the outer WM frame. Some compositors redirect the
        // client itself, so prefer it and fall back only on Composite BadMatch.
        let frame = self.root_child(window)?;
        let pixmap = self.connection.generate_id().map_err(error)?;
        let name = |drawable| -> Result<bool> {
            match self
                .connection
                .composite_name_window_pixmap(drawable, pixmap)
                .map_err(error)?
                .check()
            {
                Ok(()) => Ok(true),
                Err(ReplyError::X11Error(e)) if e.error_kind == ErrorKind::Match => Ok(false),
                Err(e) => Err(error(e)),
            }
        };
        let drawable = if name(window)? {
            window
        } else if frame != window && name(frame)? {
            frame
        } else {
            return self.pending("Composite redirection", String::new);
        };
        let result = (|| {
            let (drawable_rect, depth, border) = self.geometry(drawable)?;
            if depth != 32 || border != 0 {
                return Err(error("Zoom backing is not a borderless depth-32 drawable"));
            }
            let crop = interior_crop(drawable_rect, source_rect)?;
            let attrs = self
                .connection
                .get_window_attributes(drawable)
                .map_err(error)?
                .reply()
                .map_err(error)?;
            let format = self
                .visuals
                .get(&attrs.visual)
                .ok_or_else(|| error("unknown Zoom visual format"))?;
            if format.alpha_mask != 255
                || [format.red_mask, format.green_mask, format.blue_mask] != [255; 3]
            {
                return Err(error("Zoom backing requires 8-bit RGBA channels"));
            }
            let geometry = self
                .connection
                .get_geometry(pixmap)
                .map_err(error)?
                .reply()
                .map_err(error)?;
            if [i32::from(geometry.width), i32::from(geometry.height)]
                != [drawable_rect[2], drawable_rect[3]]
            {
                return self.pending("pixmap geometry", || {
                    format!(
                        "size={}x{} expected={drawable_rect:?}",
                        geometry.width, geometry.height,
                    )
                });
            }
            let width = crop.width.min(64);
            let height = crop.height.min(32);
            let max_x = crop.width - width;
            let max_y = crop.height - height;
            let positions = [(0, 0), (max_x / 2, max_y / 2), (max_x, max_y)];
            let mut reads = Vec::with_capacity(positions.len());
            for (x, y) in positions {
                let left = i16::try_from(i32::from(crop.x) + i32::from(x)).map_err(error)?;
                let top = i16::try_from(i32::from(crop.y) + i32::from(y)).map_err(error)?;
                reads.push((
                    x,
                    y,
                    self.connection
                        .get_image(
                            ImageFormat::Z_PIXMAP,
                            pixmap,
                            left,
                            top,
                            width,
                            height,
                            u32::MAX,
                        )
                        .map_err(error)?,
                ));
            }
            let images = reads
                .into_iter()
                .map(|(x, y, cookie)| Ok((x, y, cookie.reply().map_err(error)?)))
                .collect::<Result<Vec<_>>>()?;
            let after = self.overlay_sample(window)?;
            let target_after = self.target_sample()?;
            if before != after
                || target_before != target_after
                || self.root_child(window)? != frame
                || self.geometry(drawable)? != (drawable_rect, depth, border)
            {
                return self.pending("changing bracket", String::new);
            }
            let storage = self
                .connection
                .setup()
                .pixmap_formats
                .iter()
                .find(|f| f.depth == 32)
                .ok_or_else(|| error("unsupported backing storage"))?;
            if storage.bits_per_pixel != 32 || ![8, 16, 32].contains(&storage.scanline_pad) {
                return Err(error("unsupported depth-32 backing packing"));
            }
            let stride = usize::from(width) * 4;
            let order = self.connection.setup().image_byte_order;
            let offsets = [
                format.red_shift,
                format.green_shift,
                format.blue_shift,
                format.alpha_shift,
            ];
            if offsets.iter().any(|&shift| shift > 24) {
                return Err(error("invalid backing channel shift"));
            }
            for (left, top, image) in images {
                if image.depth != 32 || image.data.len() < stride * usize::from(height) {
                    return Err(error("invalid backing image depth or size"));
                }
                for y in 0..usize::from(height) {
                    for x in 0..usize::from(width) {
                        let at = y * stride + x * 4;
                        let bytes: [u8; 4] = image.data[at..at + 4].try_into().map_err(error)?;
                        let value = if order == ImageOrder::LSB_FIRST {
                            u32::from_le_bytes(bytes)
                        } else {
                            u32::from_be_bytes(bytes)
                        };
                        let actual = offsets.map(|shift| ((value >> shift) & 255) as u8);
                        let row = y + usize::from(top) + INTERIOR_MARGIN as usize;
                        let column = x + usize::from(left) + INTERIOR_MARGIN as usize;
                        let expected = captured.pixels[row * captured.size[0] + column].to_array();
                        if !channels_match(actual, expected) {
                            return self.pending("pixels", || {
                                format!("({column},{row}) actual={actual:?} expected={expected:?}")
                            });
                        }
                    }
                }
            }
            Ok(true)
        })();
        // Even failed GetImage/identity checks release the newly named resource.
        // If the transport is already gone, closing this connection reclaims it.
        let cleanup = self
            .connection
            .free_pixmap(pixmap)
            .map_err(error)?
            .check()
            .map_err(error);
        match (result, cleanup) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(e), _) | (_, Err(e)) => Err(e),
        }
    }
}

fn validate_rect(rect: [i32; 4]) -> Result<()> {
    if rect[2] <= 0
        || rect[3] <= 0
        || rect[2] > i32::from(u16::MAX)
        || rect[3] > i32::from(u16::MAX)
        || (rect[2] as u64) * (rect[3] as u64) > MAX_PIXELS
    {
        return Err(error("physical rectangle exceeds the 32-Mpixel limit"));
    }
    rect[0]
        .checked_add(rect[2])
        .ok_or_else(|| error("rectangle x overflow"))?;
    rect[1]
        .checked_add(rect[3])
        .ok_or_else(|| error("rectangle y overflow"))?;
    Ok(())
}

struct Crop {
    x: i16,
    y: i16,
    width: u16,
    height: u16,
}

fn interior_crop(overlay: [i32; 4], source: [i32; 4]) -> Result<Crop> {
    let [ox, oy, ow, oh] = overlay.map(i64::from);
    let [sx, sy, sw, sh] = source.map(i64::from);
    let margin = i64::from(INTERIOR_MARGIN);
    let x = sx - ox + margin;
    let y = sy - oy + margin;
    let width = sw - 2 * margin;
    let height = sh - 2 * margin;
    if x < 0 || y < 0 || width <= 0 || height <= 0 || x + width > ow || y + height > oh {
        return Err(error("old source interior is outside the overlay"));
    }
    Ok(Crop {
        x: i16::try_from(x).map_err(error)?,
        y: i16::try_from(y).map_err(error)?,
        width: u16::try_from(width).map_err(error)?,
        height: u16::try_from(height).map_err(error)?,
    })
}

fn channels_match(actual: [u8; 4], expected: [u8; 4]) -> bool {
    actual
        .into_iter()
        .zip(expected)
        .all(|(a, b)| a.abs_diff(b) <= 1)
}
