//! Native X11 execution for Settings' original green-button layout actions.
//!
//! `context` only reads the server. `execute` is intended for an explicit user
//! selection on a worker, never the UI thread. All positions are physical root
//! coordinates, right/bottom exclusive. No root screenshots or foreign window
//! contents are read. XWayland exposes X11 clients only, not native Wayland ones.
//!
//! EWMH: wm-spec/latest/ar01s04.html#idm46002773980624 (moveresize),
//! ar01s05.html (_NET_FRAME_EXTENTS, _NET_WM_STRUT_PARTIAL, _NET_WM_STATE).
//! StaticGravity requests use the compensated client origin and client size.
//! Each result is checked against the actual visible frame; constrained/rejected
//! geometry is a failure with its observed rectangle, not a claimed success.

use crate::window_layout::{placement_rects, LayoutAction, RectI};
use std::collections::{HashMap, HashSet};
use std::io;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, MapState, Window,
};
use x11rb::reexports::x11rb_protocol::{parse_display, xauth};
use x11rb::rust_connection::{DefaultStream, PollMode, RustConnection, Stream};
use x11rb::utils::RawFdContainer;

const MAX_CLIENTS: usize = 512;
const MAX_PROPERTY_WORDS: u32 = 4096;
const CONTEXT_LIMIT: Duration = Duration::from_secs(4);
const EXECUTE_LIMIT: Duration = Duration::from_secs(10);
const WM_REPLY_LIMIT: Duration = Duration::from_millis(1300);

#[derive(Clone, Debug)]
pub struct TargetHint {
    pub pid: u32,
    pub title: String,
    /// Client rectangle, not the WM frame; from the target viewport in pixels.
    pub client: RectI,
}

/// A read-only identity snapshot. Exact XID/PID/class/title/leader checks reject
/// stale menu requests; this is not an enduring security capability or an XID
/// generation counter (X11 offers neither for another client's window).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowIdentity {
    pub window: Window,
    pub pid: u32,
    pub title: String,
    pub class: Vec<u8>,
    pub client_leader: Option<Window>,
    pub root: Window,
    display: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutBackend {
    X11,
    /// Only windows managed by this X server are observable/controllable.
    XWaylandOnly,
}

#[derive(Clone, Debug)]
pub struct LayoutContext {
    pub target: WindowIdentity,
    pub menu_workarea: RectI,
    pub target_monitor: RectI,
    pub target_workarea: RectI,
    pub target_rect: RectI,
    pub backend: LayoutBackend,
}

#[derive(Clone, Debug)]
pub struct PlacementOutcome {
    pub target: WindowIdentity,
    pub requested: RectI,
    pub observed: Option<RectI>,
    pub maximized: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LayoutOutcome {
    pub backend: LayoutBackend,
    pub placements: Vec<PlacementOutcome>,
    pub activated: bool,
    pub activation_error: Option<String>,
}

impl LayoutOutcome {
    pub fn succeeded(&self) -> bool {
        !self.placements.is_empty()
            && self.placements.iter().all(|p| p.error.is_none())
            && self.activated
    }
}

// Stream::poll explicitly permits a non-busy spurious wake. This adapter uses
// that contract to bound *all* blocking reply/flush/setup calls, not just the
// outer WM-poll loop. No detached timeout threads or unsafe fd access. The
// connection is local Unix only; TCP/DNS/SSH-forwarded displays are rejected.
struct DeadlineStream {
    inner: DefaultStream,
    deadline: Instant,
}

impl DeadlineStream {
    fn check(&self) -> io::Result<()> {
        if Instant::now() >= self.deadline {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "X11 窗口排列请求超时",
            ))
        } else {
            Ok(())
        }
    }
}

impl Stream for DeadlineStream {
    fn poll(&self, _mode: PollMode) -> io::Result<()> {
        self.check()?;
        std::thread::sleep(Duration::from_millis(1));
        self.check()
    }
    fn read(&self, buf: &mut [u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.check()?;
        self.inner.read(buf, fds)
    }
    fn write(&self, buf: &[u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.check()?;
        self.inner.write(buf, fds)
    }
}

type Conn = RustConnection<DeadlineStream>;
type Result<T> = std::result::Result<T, String>;

fn err(error: impl std::fmt::Display) -> String {
    format!("X11 窗口排列：{error}")
}

struct Server {
    conn: Conn,
    root: Window,
    root_rect: RectI,
    display: String,
    atoms: HashMap<&'static str, Atom>,
    backend: LayoutBackend,
    desktop: u32,
    deadline: Instant,
}

const ATOMS: &[&str] = &[
    "_NET_CLIENT_LIST_STACKING",
    "_NET_CLIENT_LIST",
    "_NET_CURRENT_DESKTOP",
    "_NET_WORKAREA",
    "_NET_WM_STRUT_PARTIAL",
    "_NET_WM_STRUT",
    "_NET_WM_PID",
    "_NET_WM_NAME",
    "UTF8_STRING",
    "WM_CLIENT_LEADER",
    "WM_STATE",
    "_NET_WM_STATE",
    "_NET_WM_STATE_HIDDEN",
    "_NET_WM_STATE_SKIP_TASKBAR",
    "_NET_WM_STATE_MAXIMIZED_HORZ",
    "_NET_WM_STATE_MAXIMIZED_VERT",
    "_NET_WM_STATE_FULLSCREEN",
    "_NET_WM_WINDOW_TYPE",
    "_NET_WM_WINDOW_TYPE_NORMAL",
    "_NET_WM_DESKTOP",
    "_NET_FRAME_EXTENTS",
    "_GTK_FRAME_EXTENTS",
    "_NET_MOVERESIZE_WINDOW",
    "_NET_ACTIVE_WINDOW",
    "_NET_SUPPORTED",
    "_NET_SUPPORTING_WM_CHECK",
    "_NET_WM_ALLOWED_ACTIONS",
    "_NET_WM_ACTION_MOVE",
    "_NET_WM_ACTION_RESIZE",
    "_NET_WM_ACTION_MAXIMIZE_HORZ",
    "_NET_WM_ACTION_MAXIMIZE_VERT",
];

impl Server {
    fn connect(display: &str, limit: Duration) -> Result<Self> {
        let deadline = Instant::now() + limit;
        let parsed = parse_display::parse_display(Some(display)).map_err(err)?;
        let address = parsed
            .connect_instruction()
            .find(|a| matches!(a, parse_display::ConnectAddress::Socket(_)))
            .ok_or_else(|| "窗口排列仅支持本机 X11 Unix socket，不支持远程转发显示".to_owned())?;
        let (inner, (family, address)) = DefaultStream::connect(&address).map_err(err)?;
        // Match RustConnection::connect: a missing/unreadable authority file is
        // not proof that the server requires a cookie. Let the actual X server
        // accept or reject the setup; never change its access-control policy.
        let (auth_name, auth_data) = xauth::get_auth(family, &address, parsed.display)
            .unwrap_or(None)
            .unwrap_or_default();
        let conn = Conn::connect_to_stream_with_auth_info(
            DeadlineStream { inner, deadline },
            usize::from(parsed.screen),
            auth_name,
            auth_data,
        )
        .map_err(err)?;
        let screen = &conn.setup().roots[usize::from(parsed.screen)];
        let root = screen.root;
        let root_rect = RectI::new(
            0,
            0,
            i32::from(screen.width_in_pixels),
            i32::from(screen.height_in_pixels),
        );
        let mut atoms = HashMap::new();
        for &name in ATOMS {
            // only_if_exists: a context query does not create server atoms.
            atoms.insert(
                name,
                conn.intern_atom(true, name.as_bytes())
                    .map_err(err)?
                    .reply()
                    .map_err(err)?
                    .atom,
            );
        }
        let mut result = Self {
            conn,
            root,
            root_rect,
            display: display.to_owned(),
            atoms,
            backend: if std::env::var_os("WAYLAND_DISPLAY").is_some()
                || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland")
            {
                LayoutBackend::XWaylandOnly
            } else {
                LayoutBackend::X11
            },
            desktop: 0,
            deadline,
        };
        result.desktop = result
            .words(root, "_NET_CURRENT_DESKTOP", AtomEnum::CARDINAL.into())?
            .first()
            .copied()
            .unwrap_or(0);
        if result
            .words(root, "_NET_SUPPORTING_WM_CHECK", AtomEnum::WINDOW.into())?
            .is_empty()
        {
            return Err("当前 X11 服务没有可用的 EWMH 窗口管理器".into());
        }
        Ok(result)
    }

    fn atom(&self, name: &str) -> Atom {
        self.atoms.get(name).copied().unwrap_or(0)
    }

    fn words(&self, window: Window, name: &str, type_: Atom) -> Result<Vec<u32>> {
        self.words_atom(window, self.atom(name), type_)
    }

    fn words_atom(&self, window: Window, property: Atom, type_: Atom) -> Result<Vec<u32>> {
        if property == 0 {
            return Ok(Vec::new());
        }
        let value = self
            .conn
            .get_property(false, window, property, type_, 0, MAX_PROPERTY_WORDS)
            .map_err(err)?
            .reply()
            .map_err(err)?;
        if value.type_ == 0 {
            return Ok(Vec::new());
        }
        if value.type_ != type_ || value.format != 32 || value.bytes_after != 0 {
            return Err(format!("窗口 {window:#x} 属性类型或长度无效"));
        }
        let result = value
            .value32()
            .ok_or_else(|| "X11 属性不是 32 位值".to_owned())?
            .collect();
        Ok(result)
    }

    fn bytes(&self, window: Window, property: Atom, type_: Atom) -> Result<Vec<u8>> {
        if property == 0 {
            return Ok(Vec::new());
        }
        let value = self
            .conn
            .get_property(false, window, property, type_, 0, MAX_PROPERTY_WORDS)
            .map_err(err)?
            .reply()
            .map_err(err)?;
        if value.type_ == 0 {
            return Ok(Vec::new());
        }
        if value.type_ != type_ || value.format != 8 || value.bytes_after != 0 {
            return Err("窗口文本属性类型或长度无效".into());
        }
        Ok(value.value)
    }

    fn clients(&self) -> Result<Vec<Window>> {
        let mut clients = self.words(
            self.root,
            "_NET_CLIENT_LIST_STACKING",
            AtomEnum::WINDOW.into(),
        )?;
        // Do not substitute creation order for z-order in multi-window layouts.
        if clients.is_empty() {
            return Err("窗口管理器未提供实际窗口层级列表".into());
        }
        if clients.len() > MAX_CLIENTS {
            return Err("窗口列表超过安全枚举上限".into());
        }
        let mut seen = HashSet::new();
        clients.retain(|id| *id != 0 && seen.insert(*id));
        Ok(clients)
    }

    fn identity(&self, window: Window) -> Result<WindowIdentity> {
        let pids = self.words(window, "_NET_WM_PID", AtomEnum::CARDINAL.into())?;
        let pid = match pids.as_slice() {
            [pid] if *pid != 0 => *pid,
            _ => return Err("窗口没有有效进程身份".into()),
        };
        let name = self.bytes(window, self.atom("_NET_WM_NAME"), self.atom("UTF8_STRING"))?;
        let title = if name.is_empty() {
            String::from_utf8_lossy(&self.bytes(
                window,
                AtomEnum::WM_NAME.into(),
                AtomEnum::STRING.into(),
            )?)
            .into_owned()
        } else {
            String::from_utf8(name).map_err(err)?
        };
        let class = self.bytes(window, AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into())?;
        if title.trim().is_empty() || class.is_empty() {
            return Err("窗口标题或 WM_CLASS 身份缺失".into());
        }
        let leaders = self.words(window, "WM_CLIENT_LEADER", AtomEnum::WINDOW.into())?;
        if leaders.len() > 1 {
            return Err("窗口 client leader 属性无效".into());
        }
        let geometry = self
            .conn
            .get_geometry(window)
            .map_err(err)?
            .reply()
            .map_err(err)?;
        if geometry.root != self.root {
            return Err("窗口属于其他 X11 屏幕".into());
        }
        Ok(WindowIdentity {
            window,
            pid,
            title,
            class,
            client_leader: leaders.first().copied(),
            root: self.root,
            display: self.display.clone(),
        })
    }

    fn verify(&self, expected: &WindowIdentity) -> Result<()> {
        if self.identity(expected.window)? != *expected {
            return Err("窗口身份已变化，请重新打开窗口排列菜单".into());
        }
        if !self.clients()?.contains(&expected.window) || !self.eligible(expected)? {
            return Err("目标窗口已关闭、最小化或不再适合排列".into());
        }
        Ok(())
    }

    fn eligible(&self, id: &WindowIdentity) -> Result<bool> {
        let attrs = self
            .conn
            .get_window_attributes(id.window)
            .map_err(err)?
            .reply()
            .map_err(err)?;
        let types = self.words(id.window, "_NET_WM_WINDOW_TYPE", AtomEnum::ATOM.into())?;
        let states = self.words(id.window, "_NET_WM_STATE", AtomEnum::ATOM.into())?;
        let wm_state = self.words(id.window, "WM_STATE", self.atom("WM_STATE"))?;
        let transient = self.words_atom(
            id.window,
            AtomEnum::WM_TRANSIENT_FOR.into(),
            AtomEnum::WINDOW.into(),
        )?;
        let hints = self.words_atom(
            id.window,
            AtomEnum::WM_HINTS.into(),
            AtomEnum::WM_HINTS.into(),
        )?;
        let desktops = self.words(id.window, "_NET_WM_DESKTOP", AtomEnum::CARDINAL.into())?;
        Ok(eligible_properties(
            attrs.map_state == MapState::VIEWABLE,
            attrs.override_redirect,
            types
                .first()
                .is_none_or(|v| *v == self.atom("_NET_WM_WINDOW_TYPE_NORMAL")),
            states.contains(&self.atom("_NET_WM_STATE_HIDDEN")) || wm_state.first() == Some(&3),
            states.contains(&self.atom("_NET_WM_STATE_SKIP_TASKBAR")),
            !transient.is_empty(),
            hints.len() >= 2 && hints[0] & 1 != 0 && hints[1] == 0,
            desktops
                .first()
                .is_none_or(|d| *d == self.desktop || *d == u32::MAX),
            id.pid,
            &id.title,
        ))
    }

    fn geometry(&self, window: Window) -> Result<Geometry> {
        let g = self
            .conn
            .get_geometry(window)
            .map_err(err)?
            .reply()
            .map_err(err)?;
        let p = self
            .conn
            .translate_coordinates(window, self.root, 0, 0)
            .map_err(err)?
            .reply()
            .map_err(err)?;
        if !p.same_screen || g.root != self.root {
            return Err("窗口坐标不在当前 X11 屏幕".into());
        }
        let client = RectI::new(
            i32::from(p.dst_x),
            i32::from(p.dst_y),
            i32::from(p.dst_x) + i32::from(g.width),
            i32::from(p.dst_y) + i32::from(g.height),
        );
        let frame =
            extents(&self.words(window, "_NET_FRAME_EXTENTS", AtomEnum::CARDINAL.into())?)?;
        let csd = extents(&self.words(window, "_GTK_FRAME_EXTENTS", AtomEnum::CARDINAL.into())?)?;
        let margins = [
            frame[0] - csd[0],
            frame[1] - csd[1],
            frame[2] - csd[2],
            frame[3] - csd[3],
        ];
        let visible = visible_rect(client, margins)?;
        Ok(Geometry {
            client,
            visible,
            margins,
        })
    }

    fn monitors(&self) -> Result<Vec<RectI>> {
        let version = self
            .conn
            .randr_query_version(1, 5)
            .map_err(err)?
            .reply()
            .map_err(err)?;
        let mut result = Vec::new();
        if (version.major_version, version.minor_version) >= (1, 5) {
            for m in self
                .conn
                .randr_get_monitors(self.root, true)
                .map_err(err)?
                .reply()
                .map_err(err)?
                .monitors
            {
                let r = RectI::new(
                    i32::from(m.x),
                    i32::from(m.y),
                    i32::from(m.x) + i32::from(m.width),
                    i32::from(m.y) + i32::from(m.height),
                );
                if r.valid() && !result.contains(&r) {
                    result.push(r);
                }
            }
        } else if (version.major_version, version.minor_version) >= (1, 3) {
            let resources = self
                .conn
                .randr_get_screen_resources_current(self.root)
                .map_err(err)?
                .reply()
                .map_err(err)?;
            for crtc in resources.crtcs {
                let c = self
                    .conn
                    .randr_get_crtc_info(crtc, resources.config_timestamp)
                    .map_err(err)?
                    .reply()
                    .map_err(err)?;
                let r = RectI::new(
                    i32::from(c.x),
                    i32::from(c.y),
                    i32::from(c.x) + i32::from(c.width),
                    i32::from(c.y) + i32::from(c.height),
                );
                if c.mode != 0 && r.valid() && !result.contains(&r) {
                    result.push(r);
                }
            }
        }
        if result.is_empty() {
            return Err("RandR 没有可用的真实显示器几何".into());
        }
        Ok(result)
    }

    fn workarea(&self, monitor: RectI, clients: &[Window]) -> Result<RectI> {
        let all = self.words(self.root, "_NET_WORKAREA", AtomEnum::CARDINAL.into())?;
        let at = usize::try_from(self.desktop)
            .map_err(err)?
            .checked_mul(4)
            .ok_or_else(|| "桌面索引无效".to_owned())?;
        let global = all.get(at..at + 4).and_then(rect_from_cardinals);
        let mut struts = Vec::new();
        for &window in clients {
            let Ok(attrs) = self
                .conn
                .get_window_attributes(window)
                .map_err(err)?
                .reply()
            else {
                continue;
            };
            if attrs.map_state != MapState::VIEWABLE {
                continue;
            }
            let Ok(desktops) = self.words(window, "_NET_WM_DESKTOP", AtomEnum::CARDINAL.into())
            else {
                continue;
            };
            if desktops
                .first()
                .is_some_and(|d| *d != self.desktop && *d != u32::MAX)
            {
                continue;
            }
            if let Ok(values) =
                self.words(window, "_NET_WM_STRUT_PARTIAL", AtomEnum::CARDINAL.into())
            {
                if values.len() == 12 {
                    struts.push(values);
                    continue;
                }
            }
            if let Ok(v) = self.words(window, "_NET_WM_STRUT", AtomEnum::CARDINAL.into()) {
                if v.len() == 4 {
                    struts.push(vec![
                        v[0],
                        v[1],
                        v[2],
                        v[3],
                        0,
                        (self.root_rect.bottom - 1) as u32,
                        0,
                        (self.root_rect.bottom - 1) as u32,
                        0,
                        (self.root_rect.right - 1) as u32,
                        0,
                        (self.root_rect.right - 1) as u32,
                    ]);
                }
            }
        }
        if global.is_none() && struts.is_empty() {
            return Err("窗口管理器未提供有效工作区或保留边缘".into());
        }
        workarea_from_struts(monitor, self.root_rect, global, &struts)
    }

    fn supports(&self, names: &[&str]) -> Result<()> {
        let supported = self.words(self.root, "_NET_SUPPORTED", AtomEnum::ATOM.into())?;
        if let Some(name) = names
            .iter()
            .find(|name| self.atom(name) == 0 || !supported.contains(&self.atom(name)))
        {
            return Err(format!("窗口管理器不支持 {name}"));
        }
        Ok(())
    }

    fn message(&self, id: &WindowIdentity, name: &str, data: [u32; 5]) -> Result<()> {
        self.verify(id)?;
        self.conn
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ClientMessageEvent::new(32, id.window, self.atom(name), data),
            )
            .map_err(err)?
            .check()
            .map_err(err)?;
        self.conn.flush().map_err(err)
    }

    fn max_state(&self, window: Window) -> Result<[bool; 2]> {
        let state = self.words(window, "_NET_WM_STATE", AtomEnum::ATOM.into())?;
        Ok([
            state.contains(&self.atom("_NET_WM_STATE_MAXIMIZED_HORZ")),
            state.contains(&self.atom("_NET_WM_STATE_MAXIMIZED_VERT")),
        ])
    }

    fn wait(&self, mut ready: impl FnMut() -> Result<bool>) -> Result<()> {
        let end = (Instant::now() + WM_REPLY_LIMIT).min(self.deadline);
        loop {
            if ready()? {
                return Ok(());
            }
            if Instant::now() >= end {
                return Err("窗口管理器未在限时内确认请求".into());
            }
            std::thread::sleep(Duration::from_millis(12));
        }
    }

    fn place(&self, id: WindowIdentity, requested: RectI, maximize: bool) -> PlacementOutcome {
        let mut result = PlacementOutcome {
            target: id.clone(),
            requested,
            observed: None,
            maximized: false,
            error: None,
        };
        let operation = (|| -> Result<()> {
            self.verify(&id)?;
            if !requested.valid() {
                return Err("排列区域过小或无效".into());
            }
            let allowed =
                self.words(id.window, "_NET_WM_ALLOWED_ACTIONS", AtomEnum::ATOM.into())?;
            let needed = if maximize {
                [
                    "_NET_WM_ACTION_MAXIMIZE_HORZ",
                    "_NET_WM_ACTION_MAXIMIZE_VERT",
                ]
            } else {
                ["_NET_WM_ACTION_MOVE", "_NET_WM_ACTION_RESIZE"]
            };
            if !allowed.is_empty() && needed.iter().any(|n| !allowed.contains(&self.atom(n))) {
                return Err("窗口管理器限制此窗口的移动、缩放或最大化".into());
            }
            let state = self.words(id.window, "_NET_WM_STATE", AtomEnum::ATOM.into())?;
            if state.contains(&self.atom("_NET_WM_STATE_FULLSCREEN")) {
                return Err("请先退出窗口的独占全屏再排列".into());
            }
            let h = self.atom("_NET_WM_STATE_MAXIMIZED_HORZ");
            let v = self.atom("_NET_WM_STATE_MAXIMIZED_VERT");
            if maximize {
                self.message(&id, "_NET_WM_STATE", [1, h, v, 2, 0])?;
                self.wait(|| {
                    Ok(self.max_state(id.window)? == [true, true]
                        && self.geometry(id.window)?.visible == requested)
                })?;
            } else {
                if self.max_state(id.window)? != [false, false] {
                    self.message(&id, "_NET_WM_STATE", [0, h, v, 2, 0])?;
                    self.wait(|| Ok(self.max_state(id.window)? == [false, false]))?;
                }
                // Re-read extents after restoration: a WM may remove decorations
                // in maximized state, so the pre-restore frame is not reusable.
                let geometry = self.geometry(id.window)?;
                let client = client_rect(requested, geometry.margins)?;
                let flags = 10 | (0b1111 << 8) | (2 << 12); // StaticGravity, pager/taskbar
                self.message(
                    &id,
                    "_NET_MOVERESIZE_WINDOW",
                    [
                        flags,
                        client.left as u32,
                        client.top as u32,
                        client.width() as u32,
                        client.height() as u32,
                    ],
                )?;
                self.wait(|| Ok(self.geometry(id.window)?.visible == requested))?;
            }
            self.verify(&id)?;
            Ok(())
        })();
        result.observed = self.geometry(id.window).ok().map(|g| g.visible);
        let final_state = self.max_state(id.window).ok();
        result.maximized = final_state == Some([true, true]);
        // A user/WM can change the frame between the successful wait and this
        // last observation. The returned status must describe this observation,
        // not an earlier transient success. Preserve any original request error.
        result.error = operation
            .and_then(|()| verify_final_readback(requested, result.observed, maximize, final_state))
            .err();
        result
    }
}

#[derive(Clone, Copy, Debug)]
struct Geometry {
    client: RectI,
    visible: RectI,
    margins: [i32; 4],
}

fn verify_final_readback(
    requested: RectI,
    observed: Option<RectI>,
    maximize: bool,
    state: Option<[bool; 2]>,
) -> Result<()> {
    let actual = observed.ok_or_else(|| "排列后无法读取实际窗口位置".to_owned())?;
    if actual != requested {
        return Err("窗口位置在最终读回时已变化，未确认所请求的排列".into());
    }
    if state != Some([maximize; 2]) {
        return Err("窗口最大化状态在最终读回时不符合请求".into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn eligible_properties(
    mapped: bool,
    override_redirect: bool,
    normal: bool,
    hidden: bool,
    skip_taskbar: bool,
    transient: bool,
    no_input: bool,
    current_desktop: bool,
    pid: u32,
    title: &str,
) -> bool {
    mapped
        && !override_redirect
        && normal
        && !hidden
        && !skip_taskbar
        && !transient
        && !no_input
        && current_desktop
        && !title.trim().is_empty()
        && !(pid == std::process::id()
            && matches!(
                title,
                "WacOS Linux"
                    | "WacOS Dock"
                    | "WacOS Genie"
                    | "WacOS Layout Menu"
                    | "WacOS Layout Fullscreen"
            ))
}

fn extents(values: &[u32]) -> Result<[i32; 4]> {
    if values.is_empty() {
        return Ok([0; 4]);
    }
    if values.len() != 4 || values.iter().any(|v| *v > 32767) {
        return Err("窗口边框范围无效".into());
    }
    Ok([
        values[0] as i32,
        values[1] as i32,
        values[2] as i32,
        values[3] as i32,
    ])
}

fn visible_rect(client: RectI, m: [i32; 4]) -> Result<RectI> {
    checked_rect([
        i64::from(client.left) - i64::from(m[0]),
        i64::from(client.top) - i64::from(m[2]),
        i64::from(client.right) + i64::from(m[1]),
        i64::from(client.bottom) + i64::from(m[3]),
    ])
}

fn client_rect(visible: RectI, m: [i32; 4]) -> Result<RectI> {
    checked_rect([
        i64::from(visible.left) + i64::from(m[0]),
        i64::from(visible.top) + i64::from(m[2]),
        i64::from(visible.right) - i64::from(m[1]),
        i64::from(visible.bottom) - i64::from(m[3]),
    ])
}

fn checked_rect(v: [i64; 4]) -> Result<RectI> {
    let [Ok(l), Ok(t), Ok(r), Ok(b)] = v.map(i32::try_from) else {
        return Err("窗口坐标超出可表示范围".into());
    };
    let rect = RectI::new(l, t, r, b);
    if !rect.valid() {
        return Err("窗口尺寸无效或小于其边框".into());
    }
    Ok(rect)
}

fn rect_from_cardinals(values: &[u32]) -> Option<RectI> {
    let [x, y, w, h] = *<&[u32; 4]>::try_from(values).ok()?;
    // EWMH root positions are signed 32-bit coordinates carried as CARDINAL.
    checked_rect([
        i64::from(x as i32),
        i64::from(y as i32),
        i64::from(x as i32) + i64::from(w),
        i64::from(y as i32) + i64::from(h),
    ])
    .ok()
}

fn overlap(a0: i32, a1: i32, b0: i64, b1: i64) -> bool {
    i64::from(a0) < b1 && b0 < i64::from(a1)
}

fn workarea_from_struts(
    m: RectI,
    root: RectI,
    global: Option<RectI>,
    struts: &[Vec<u32>],
) -> Result<RectI> {
    let mut out = m;
    // Global workarea cannot represent partial reservations on multiple monitors.
    // Replace only edges actually described by struts; retain unexplained WM
    // reservations on other edges. Partial intervals are inclusive in EWMH.
    let known: [bool; 4] =
        std::array::from_fn(|side| struts.iter().any(|s| s.len() == 12 && s[side] > 0));
    if let Some(g) = global {
        if !known[0] {
            out.left = out.left.max(g.left);
        }
        if !known[1] {
            out.right = out.right.min(g.right);
        }
        if !known[2] {
            out.top = out.top.max(g.top);
        }
        if !known[3] {
            out.bottom = out.bottom.min(g.bottom);
        }
    }
    for s in struts.iter().filter(|s| s.len() == 12) {
        for side in 0..4 {
            if s[side] == 0 {
                continue;
            }
            let i = 4 + side * 2;
            if s[i] > s[i + 1] {
                return Err("保留边缘范围无效".into());
            }
            let cross = if side < 2 {
                overlap(m.top, m.bottom, i64::from(s[i]), i64::from(s[i + 1]) + 1)
            } else {
                overlap(m.left, m.right, i64::from(s[i]), i64::from(s[i + 1]) + 1)
            };
            if !cross {
                continue;
            }
            let depth = i32::try_from(s[side]).map_err(err)?;
            match side {
                0 => out.left = out.left.max(root.left.saturating_add(depth).min(m.right)),
                1 => out.right = out.right.min(root.right.saturating_sub(depth).max(m.left)),
                2 => out.top = out.top.max(root.top.saturating_add(depth).min(m.bottom)),
                _ => out.bottom = out.bottom.min(root.bottom.saturating_sub(depth).max(m.top)),
            }
        }
    }
    if out.valid() {
        Ok(out)
    } else {
        Err("显示器可用工作区为空或无效".into())
    }
}

fn nearest_monitor(monitors: &[RectI], rect: RectI) -> Result<RectI> {
    // MonitorFromWindow: greatest intersection, then nearest center when outside.
    let center = [
        (i64::from(rect.left) + i64::from(rect.right)) / 2,
        (i64::from(rect.top) + i64::from(rect.bottom)) / 2,
    ];
    monitors
        .iter()
        .copied()
        .max_by_key(|m| {
            let w = i64::from(m.right.min(rect.right)) - i64::from(m.left.max(rect.left));
            let h = i64::from(m.bottom.min(rect.bottom)) - i64::from(m.top.max(rect.top));
            let area = w.max(0) * h.max(0);
            let dx = center[0] - center[0].clamp(i64::from(m.left), i64::from(m.right));
            let dy = center[1] - center[1].clamp(i64::from(m.top), i64::from(m.bottom));
            (
                area,
                -(i128::from(dx) * i128::from(dx) + i128::from(dy) * i128::from(dy)),
            )
        })
        .ok_or_else(|| "没有可用显示器".into())
}

pub fn context(hint: &TargetHint, pointer_px: [i32; 2]) -> Result<LayoutContext> {
    if hint.pid == 0 || hint.title.is_empty() || !hint.client.valid() {
        return Err("目标窗口提示无效".into());
    }
    let display = std::env::var("DISPLAY")
        .map_err(|_| "原生 Wayland 窗口排列尚未接入；当前没有 X11 DISPLAY".to_owned())?;
    let server = Server::connect(&display, CONTEXT_LIMIT)?;
    let clients = server.clients()?;
    let mut matches = Vec::new();
    for &window in clients.iter().rev() {
        let Ok(id) = server.identity(window) else {
            continue;
        };
        if id.pid != hint.pid || id.title != hint.title {
            continue;
        }
        let Ok(g) = server.geometry(window) else {
            continue;
        };
        if g.client == hint.client && server.eligible(&id)? {
            matches.push((id, g));
        }
    }
    if matches.len() != 1 {
        return Err("无法唯一确认目标原生窗口，请稍候重新打开菜单".into());
    }
    let (target, g) = matches.remove(0);
    let monitors = server.monitors()?;
    let target_monitor = nearest_monitor(&monitors, g.visible)?;
    let p = checked_rect([
        i64::from(pointer_px[0]),
        i64::from(pointer_px[1]),
        i64::from(pointer_px[0]) + 1,
        i64::from(pointer_px[1]) + 1,
    ])?;
    let menu_monitor = nearest_monitor(&monitors, p)?;
    Ok(LayoutContext {
        target,
        menu_workarea: server.workarea(menu_monitor, &clients)?,
        target_monitor,
        target_workarea: server.workarea(target_monitor, &clients)?,
        target_rect: g.visible,
        backend: server.backend,
    })
}

pub fn execute(target: &WindowIdentity, action: LayoutAction) -> Result<LayoutOutcome> {
    let server = Server::connect(&target.display, EXECUTE_LIMIT)?;
    server.verify(target)?;
    server.supports(&[
        "_NET_ACTIVE_WINDOW",
        "_NET_WM_STATE",
        "_NET_WM_STATE_MAXIMIZED_HORZ",
        "_NET_WM_STATE_MAXIMIZED_VERT",
    ])?;
    if action != LayoutAction::Maximize {
        server.supports(&["_NET_MOVERESIZE_WINDOW"])?;
    }
    let clients = server.clients()?;
    let current = server.geometry(target.window)?.visible;
    let monitor = nearest_monitor(&server.monitors()?, current)?;
    let workarea = server.workarea(monitor, &clients)?;
    let rects = if action == LayoutAction::Maximize {
        vec![workarea]
    } else {
        placement_rects(action, monitor, workarea, current)
    };
    if rects.is_empty() {
        return Err("无法为此动作计算有效区域".into());
    }
    let mut windows = vec![target.clone()];
    for &window in clients.iter().rev() {
        if windows.len() >= rects.len() {
            break;
        }
        if window == target.window {
            continue;
        }
        if let Ok(id) = server.identity(window) {
            if server.eligible(&id).unwrap_or(false) {
                windows.push(id);
            }
        }
    }
    let placements = windows
        .into_iter()
        .zip(rects)
        .map(|(id, rect)| server.place(id, rect, action == LayoutAction::Maximize))
        .collect();
    let activation = server
        .message(target, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0])
        .and_then(|()| {
            server.wait(|| {
                Ok(server
                    .words(server.root, "_NET_ACTIVE_WINDOW", AtomEnum::WINDOW.into())?
                    .first()
                    == Some(&target.window))
            })
        });
    Ok(LayoutOutcome {
        backend: server.backend,
        placements,
        activated: activation.is_ok(),
        activation_error: activation.err(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_wait_cannot_mask_a_different_final_frame_or_state() {
        let requested = RectI::new(0, 24, 640, 800);
        assert!(verify_final_readback(requested, Some(requested), false, Some([false; 2])).is_ok());
        assert!(verify_final_readback(requested, Some(requested), true, Some([true; 2])).is_ok());
        // Simulate the user/WM moving the frame after the wait condition passed.
        let moved = RectI::new(1, 24, 641, 800);
        assert!(verify_final_readback(requested, Some(moved), false, Some([false; 2])).is_err());
        assert!(verify_final_readback(requested, None, false, Some([false; 2])).is_err());
        // A half-maximized state is not equivalent to either requested mode.
        for maximize in [false, true] {
            assert!(verify_final_readback(
                requested,
                Some(requested),
                maximize,
                Some([true, false])
            )
            .is_err());
            assert!(verify_final_readback(requested, Some(requested), maximize, None).is_err());
            assert!(verify_final_readback(
                requested,
                Some(requested),
                maximize,
                Some([!maximize; 2])
            )
            .is_err());
        }
    }

    #[test]
    fn visible_client_compensation_is_reversible_for_wm_and_csd() {
        let desired = RectI::new(-800, 32, 0, 900);
        for margins in [[4, 4, 28, 4], [-12, -12, -12, -12], [0; 4]] {
            assert_eq!(
                visible_rect(client_rect(desired, margins).unwrap(), margins).unwrap(),
                desired
            );
        }
        assert!(client_rect(RectI::new(0, 0, 5, 5), [4, 4, 28, 4]).is_err());
        assert!(extents(&[u32::MAX, 0, 0, 0]).is_err());
    }

    #[test]
    fn partial_strut_does_not_shrink_neighbor_monitor() {
        let root = RectI::new(0, 0, 3840, 1080);
        let global = Some(RectI::new(0, 30, 3840, 1080));
        let struts = vec![vec![0, 0, 30, 0, 0, 0, 0, 0, 0, 1919, 0, 0]];
        assert_eq!(
            workarea_from_struts(RectI::new(0, 0, 1920, 1080), root, global, &struts).unwrap(),
            RectI::new(0, 30, 1920, 1080)
        );
        assert_eq!(
            workarea_from_struts(RectI::new(1920, 0, 3840, 1080), root, global, &struts).unwrap(),
            RectI::new(1920, 0, 3840, 1080)
        );
    }

    #[test]
    fn right_bottom_and_global_workarea_use_actual_root_edges() {
        let root = RectI::new(0, 0, 3000, 1200);
        let struts = vec![vec![0, 50, 0, 60, 0, 0, 0, 1199, 0, 0, 1500, 2999]];
        assert_eq!(
            workarea_from_struts(
                RectI::new(1500, 0, 3000, 1200),
                root,
                Some(RectI::new(0, 24, 2950, 1140)),
                &struts
            )
            .unwrap(),
            RectI::new(1500, 24, 2950, 1140)
        );
        assert_eq!(
            workarea_from_struts(
                RectI::new(0, 0, 1500, 1200),
                root,
                Some(RectI::new(0, 24, 2950, 1140)),
                &struts
            )
            .unwrap(),
            RectI::new(0, 24, 1500, 1200)
        );
    }

    #[test]
    fn same_pid_normal_windows_survive_role_filter() {
        let pid = std::process::id();
        let eligible = |title: &str| {
            eligible_properties(
                true, false, true, false, false, false, false, true, pid, title,
            )
        };
        assert!(eligible("系统设置 — WacOS"));
        assert!(eligible("项目 — Finder"));
        assert!(!eligible("WacOS Linux"));
        assert!(!eligible("WacOS Dock"));
        assert!(!eligible("WacOS Genie"));
        assert!(!eligible_properties(
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            pid,
            "工具窗口"
        ));
        assert!(!eligible_properties(
            true,
            false,
            true,
            true,
            false,
            false,
            false,
            true,
            pid,
            "最小化"
        ));
        assert!(!eligible_properties(
            true,
            false,
            true,
            false,
            false,
            true,
            false,
            true,
            pid,
            "对话框"
        ));
    }

    #[test]
    fn monitor_uses_largest_intersection_and_pointer_nearest() {
        let a = RectI::new(-1920, 0, 0, 1080);
        let b = RectI::new(0, 0, 1920, 1080);
        assert_eq!(
            nearest_monitor(&[a, b], RectI::new(-50, 20, 600, 600)).unwrap(),
            b
        );
        assert_eq!(
            nearest_monitor(&[a, b], RectI::new(-2500, 400, -2499, 401)).unwrap(),
            a
        );
        assert_eq!(
            rect_from_cardinals(&[(-1920_i32) as u32, 0, 1920, 1080]),
            Some(a)
        );
    }
}
