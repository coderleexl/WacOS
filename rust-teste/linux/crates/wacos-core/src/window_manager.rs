//! Bounded X11 and hosted Wayland window discovery and explicit user-requested window actions.
//!
//! This is a platform adapter, not a compositor. On a Wayland session with an
//! XWayland DISPLAY it sees only XWayland clients, never native Wayland windows.
//! Read with `WindowSnapshot::request`; call actions only after a user's click.

use crate::system_status::command_with_timeout;
use std::{
    env, fmt,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

pub type WindowId = u32;
const ROOT_TIMEOUT: Duration = Duration::from_millis(800);
const WINDOW_TIMEOUT: Duration = Duration::from_millis(350);
const SNAPSHOT_BUDGET: Duration = Duration::from_secs(3);
const MAX_WINDOWS: usize = 128;
const PARALLEL_READS: usize = 8;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WindowBackend {
    X11,
    HostedWayland,
    /// Only X11 clients attached to XWayland; native Wayland clients are absent.
    XWaylandOnly,
    #[default]
    Unavailable,
}

/// Catalog metadata. Supply StartupWMClass from the desktop entry when known.
/// Matching never guesses from a localized title or application display name.
#[derive(Clone, Debug, Default)]
pub struct ApplicationIdentity {
    pub desktop_id: String,
    pub startup_wm_class: Option<String>,
    pub executable: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowInfo {
    pub id: WindowId,
    pub title: String,
    pub class: String,
    pub instance: String,
    pub pid: Option<u32>,
    pub active: bool,
    /// None when neither EWMH nor ICCCM reports a state.
    pub minimized: Option<bool>,
    /// True when the window advertises `_NET_WM_STATE_DEMANDS_ATTENTION`.
    pub demands_attention: bool,
    pub app_id: Option<String>,
    pub executable: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct WindowSnapshot {
    pub backend: WindowBackend,
    /// True only if the window manager's client list was actually read.
    pub available: bool,
    /// In stacking order, bottom to top, when the WM supplies that property.
    pub windows: Vec<WindowInfo>,
    pub active_window: Option<WindowId>,
    /// Time/count limits, disappearing windows, or the XWayland-only boundary.
    pub partial: bool,
    pub unavailable: Vec<String>,
}

// The host owns the Wayland foreign-toplevel handles. It publishes only
// window metadata in the private runtime directory of this nested session.
fn host_dir() -> Option<PathBuf> {
    if env::var("WACOS_SESSION").as_deref() != Ok("AIOS") {
        return None;
    }
    env::var_os("AIOS_DESKTOP").map(PathBuf::from)
}

#[derive(serde::Deserialize)]
struct HostView {
    id: WindowId,
    app: String,
    active: bool,
    hidden: bool,
}

fn host_snapshot(dir: &Path, apps: &[ApplicationIdentity]) -> WindowSnapshot {
    let mut snapshot = WindowSnapshot { backend: WindowBackend::HostedWayland, ..Default::default() };
    let views = std::fs::read(dir.join("windows.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<HostView>>(&bytes).ok());
    let Some(views) = views else { return snapshot };
    snapshot.available = true;
    snapshot.partial = views.len() > MAX_WINDOWS;
    for view in views.into_iter().take(MAX_WINDOWS) {
        let mut window = WindowInfo {
            id: view.id,
            active: view.active,
            minimized: Some(view.hidden),
            class: view.app,
            ..Default::default()
        };
        window.app_id = match window.class.as_str() {
            "wacos-finder-gpui" => Some(crate::catalog::FINDER_ID.into()),
            "wacos-settings-gpui" => Some(crate::catalog::SETTINGS_ID.into()),
            _ => associate_application(&window, apps),
        };
        if view.active { snapshot.active_window = Some(view.id); }
        snapshot.windows.push(window);
    }
    snapshot
}

impl WindowSnapshot {
    /// Run on a worker. Reading never raises, minimizes, closes or moves windows.
    pub fn read(apps: &[ApplicationIdentity]) -> Self {
        if let Some(dir) = host_dir() {
            return host_snapshot(&dir, apps);
        }
        let started = Instant::now();
        let mut snapshot = Self {
            backend: session_backend(),
            ..Self::default()
        };
        if snapshot.backend == WindowBackend::Unavailable {
            snapshot.unavailable.push(
                "No X11 DISPLAY is available; native Wayland window management is not implemented"
                    .into(),
            );
            return snapshot;
        }
        if snapshot.backend == WindowBackend::XWaylandOnly {
            snapshot.partial = true;
            snapshot.unavailable.push(
                "XWayland clients only; native Wayland windows are not exposed by this backend"
                    .into(),
            );
        }
        let root = match command_with_timeout(
            "xprop",
            &[
                "-root",
                "_NET_CLIENT_LIST_STACKING",
                "_NET_CLIENT_LIST",
                "_NET_ACTIVE_WINDOW",
            ],
            ROOT_TIMEOUT,
        ) {
            Ok(output) => output.stdout,
            Err(error) => {
                snapshot.unavailable.push(error.to_string());
                return snapshot;
            }
        };
        let Some(client_list) = property(&root, "_NET_CLIENT_LIST_STACKING")
            .or_else(|| property(&root, "_NET_CLIENT_LIST"))
        else {
            snapshot
                .unavailable
                .push("The X11 window manager does not expose an EWMH client list".into());
            return snapshot;
        };
        snapshot.available = true;
        snapshot.active_window = property(&root, "_NET_ACTIVE_WINDOW")
            .and_then(|value| window_ids(value).into_iter().next());
        let mut ids = window_ids(client_list);
        if ids.len() > MAX_WINDOWS {
            snapshot.partial = true;
            snapshot.unavailable.push(format!(
                "Window list exceeds the {MAX_WINDOWS}-window snapshot limit"
            ));
            // Preserve the topmost clients rather than dropping them at the limit.
            ids.drain(..ids.len() - MAX_WINDOWS);
        }
        for batch in ids.chunks(PARALLEL_READS) {
            let remaining = SNAPSHOT_BUDGET.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                snapshot.partial = true;
                snapshot
                    .unavailable
                    .push("Window snapshot time budget reached".into());
                break;
            }
            let results = thread::scope(|scope| {
                let readers: Vec<_> = batch
                    .iter()
                    .map(|id| scope.spawn(move || read_window(*id, WINDOW_TIMEOUT.min(remaining))))
                    .collect();
                readers
                    .into_iter()
                    .map(|reader| {
                        reader.join().unwrap_or_else(|_| {
                            Err(WindowError::Unavailable("Window reader failed".into()))
                        })
                    })
                    .collect::<Vec<_>>()
            });
            for result in results {
                match result {
                    Ok(Some(mut window)) => {
                        window.active = snapshot.active_window == Some(window.id);
                        window.app_id = associate_application(&window, apps);
                        snapshot.windows.push(window);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        snapshot.partial = true;
                        snapshot.unavailable.push(error.to_string());
                    }
                }
            }
        }
        // An active excluded utility or our own preview is not an app window.
        if !snapshot
            .windows
            .iter()
            .any(|window| Some(window.id) == snapshot.active_window)
        {
            snapshot.active_window = None;
        }
        snapshot
    }

    /// One background request; the GUI should poll the receiver with try_recv.
    pub fn request(apps: Vec<ApplicationIdentity>) -> Receiver<Self> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(Self::read(&apps));
        });
        receiver
    }

    pub fn for_app<'a>(&'a self, desktop_id: &'a str) -> impl Iterator<Item = &'a WindowInfo> + 'a {
        self.windows
            .iter()
            .filter(move |window| window.app_id.as_deref() == Some(desktop_id))
    }
}

fn session_backend() -> WindowBackend {
    backend_for(
        env::var("DISPLAY").ok().as_deref(),
        env::var("WAYLAND_DISPLAY").ok().as_deref(),
        env::var("XDG_SESSION_TYPE").ok().as_deref(),
    )
}

fn backend_for(
    display: Option<&str>,
    wayland_display: Option<&str>,
    session: Option<&str>,
) -> WindowBackend {
    if display.is_none_or(|value| value.trim().is_empty()) {
        return WindowBackend::Unavailable;
    }
    if session.is_some_and(|value| value.eq_ignore_ascii_case("wayland"))
        || wayland_display.is_some_and(|value| !value.trim().is_empty())
    {
        WindowBackend::XWaylandOnly
    } else {
        WindowBackend::X11
    }
}

fn read_window(id: WindowId, timeout: Duration) -> Result<Option<WindowInfo>, WindowError> {
    let handle = format!("0x{id:x}");
    let result = command_with_timeout(
        "xprop",
        &[
            "-id",
            &handle,
            "WM_CLASS",
            "_NET_WM_NAME",
            "WM_NAME",
            "_NET_WM_PID",
            "_NET_WM_STATE",
            "WM_STATE",
            "_NET_WM_WINDOW_TYPE",
        ],
        timeout,
    )
    .map_err(|error| WindowError::Command(format!("Window {handle}: {error}")))?;
    let Some(mut window) = parse_window(id, &result.stdout, std::process::id()) else {
        return Ok(None);
    };
    window.executable = window
        .pid
        .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok());
    Ok(Some(window))
}

fn parse_window(id: WindowId, text: &str, own_pid: u32) -> Option<WindowInfo> {
    let types = property(text, "_NET_WM_WINDOW_TYPE").unwrap_or("");
    let state = property(text, "_NET_WM_STATE");
    if [
        "_DOCK",
        "_DESKTOP",
        "_TOOLTIP",
        "_MENU",
        "_POPUP_MENU",
        "_DROPDOWN_MENU",
        "_NOTIFICATION",
        "_SPLASH",
    ]
    .iter()
    .any(|suffix| {
        types
            .split(',')
            .any(|kind| kind.trim() == format!("_NET_WM_WINDOW_TYPE{suffix}"))
    }) || state.is_some_and(|value| {
        value
            .split(',')
            .any(|atom| atom.trim() == "_NET_WM_STATE_SKIP_TASKBAR")
    }) {
        return None;
    }
    let names = property(text, "WM_CLASS")
        .map(quoted_strings)
        .unwrap_or_default();
    let instance = names.first().cloned().unwrap_or_default();
    let class = names.get(1).cloned().unwrap_or_default();
    let pid = property(text, "_NET_WM_PID").and_then(|value| value.trim().parse().ok());
    if pid == Some(own_pid)
        || [&class, &instance].iter().any(|value| {
            matches!(
                value.to_ascii_lowercase().as_str(),
                "wacos-linux-preview"
                    | "wacos_linux_preview"
                    | "wacos-linux-gpui"
                    | "wacos_linux_gpui"
            )
        })
    {
        return None;
    }
    let title = ["_NET_WM_NAME", "WM_NAME"]
        .iter()
        .find_map(|key| {
            let value = quoted_strings(property(text, key)?).into_iter().next()?;
            if value.is_empty() {
                None
            } else {
                Some(value)
            }
        })
        .unwrap_or_default();
    // ICCCM WM_STATE is printed on subsequent lines by xprop.
    let icccm = text.lines().find_map(|line| {
        let line = line.trim().to_ascii_lowercase();
        if line == "window state: iconic" {
            Some(true)
        } else if line == "window state: normal" {
            Some(false)
        } else {
            None
        }
    });
    let minimized = if state.is_some_and(|value| {
        value
            .split(',')
            .any(|atom| atom.trim() == "_NET_WM_STATE_HIDDEN")
    }) {
        Some(true)
    } else {
        icccm.or_else(|| state.map(|_| false))
    };
    let demands_attention = state.is_some_and(|value| {
        value
            .split(',')
            .any(|atom| atom.trim() == "_NET_WM_STATE_DEMANDS_ATTENTION")
    });
    Some(WindowInfo {
        id,
        title,
        class,
        instance,
        pid,
        minimized,
        demands_attention,
        ..WindowInfo::default()
    })
}

/// Exact StartupWMClass, desktop ID and executable matching, in that order.
/// Equal-strength matches to different desktop entries remain ambiguous (None).
pub fn associate_application(window: &WindowInfo, apps: &[ApplicationIdentity]) -> Option<String> {
    let mut best = 0;
    let mut matched: Option<&str> = None;
    let mut ambiguous = false;
    for app in apps {
        let score = association_score(window, app);
        if score > best {
            best = score;
            matched = Some(&app.desktop_id);
            ambiguous = false;
        } else if score > 0 && score == best && matched != Some(app.desktop_id.as_str()) {
            ambiguous = true;
        }
    }
    if ambiguous {
        None
    } else {
        matched.map(str::to_owned)
    }
}

fn association_score(window: &WindowInfo, app: &ApplicationIdentity) -> u8 {
    let exact = |a: &str, b: &str| !a.is_empty() && !b.is_empty() && a.eq_ignore_ascii_case(b);
    let desktop = app
        .desktop_id
        .strip_suffix(".desktop")
        .unwrap_or(&app.desktop_id);
    if app
        .startup_wm_class
        .as_deref()
        .is_some_and(|value| exact(value, &window.class))
    {
        return 100;
    }
    if app
        .startup_wm_class
        .as_deref()
        .is_some_and(|value| exact(value, &window.instance))
    {
        return 95;
    }
    if exact(desktop, &window.class) {
        return 90;
    }
    if exact(desktop, &window.instance) {
        return 85;
    }
    let short = desktop.rsplit('.').next().unwrap_or(desktop);
    if exact(short, &window.class) {
        return 80;
    }
    if exact(short, &window.instance) {
        return 75;
    }
    let executable = app
        .executable
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if exact(executable, &window.class) || exact(executable, &window.instance) {
        return 60;
    }
    if window
        .executable
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|value| value.to_str())
        .is_some_and(|value| exact(value, executable))
    {
        return 40;
    }
    0
}

fn property<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let mut rest = line.strip_prefix(key)?;
        // Do not mistake WM_NAME_SOMETHING for WM_NAME.
        if rest.starts_with('(') {
            rest = rest.split_once(')')?.1;
        }
        rest = rest.trim_start();
        if let Some(value) = rest.strip_prefix('=') {
            return Some(value.trim());
        }
        let value = rest.strip_prefix(':')?.trim();
        if value.starts_with("window id #") {
            Some(value)
        } else {
            None
        }
    })
}

fn window_ids(value: &str) -> Vec<WindowId> {
    let mut ids = Vec::new();
    for token in value.split(|ch: char| ch.is_whitespace() || ch == ',') {
        if let Some(hex) = token.strip_prefix("0x") {
            if let Ok(id) = WindowId::from_str_radix(hex, 16) {
                if id != 0 && !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
    }
    ids
}

fn quoted_strings(value: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut text = Vec::new();
    let mut quoted = false;
    let bytes = value.as_bytes();
    let mut offset = 0;
    while offset < bytes.len() {
        let ch = bytes[offset];
        offset += 1;
        if !quoted {
            if ch == b'"' {
                quoted = true;
                text.clear();
            }
        } else if ch == b'\\' && offset < bytes.len() {
            let escaped = bytes[offset];
            offset += 1;
            if (b'0'..=b'7').contains(&escaped) {
                // xprop can octal-escape UTF-8 bytes under the fixed C locale.
                let mut octal = (escaped - b'0') as u16;
                for _ in 0..2 {
                    if offset >= bytes.len() || !(b'0'..=b'7').contains(&bytes[offset]) {
                        break;
                    }
                    octal = octal * 8 + (bytes[offset] - b'0') as u16;
                    offset += 1;
                }
                text.push(octal as u8);
            } else {
                text.push(match escaped {
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    other => other,
                });
            }
        } else if ch == b'"' {
            strings.push(String::from_utf8_lossy(&text).into_owned());
            quoted = false;
        } else {
            text.push(ch);
        }
    }
    strings
}

#[derive(Clone, Debug)]
pub enum WindowError {
    Unavailable(String),
    Command(String),
    InvalidTarget,
}
impl fmt::Display for WindowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(message) | Self::Command(message) => f.write_str(message),
            Self::InvalidTarget => f.write_str("Window is absent, excluded, or belongs to WacOS"),
        }
    }
}
impl std::error::Error for WindowError {}

#[derive(Clone, Copy, Debug)]
pub enum WindowAction {
    Activate(WindowId),
    Minimize(WindowId),
}

/// Request activation/restoration through the user's WM. Explicit click only.
/// Success means the request was sent; refresh the snapshot to observe its effect.
pub fn activate(id: WindowId) -> Result<(), WindowError> {
    perform(WindowAction::Activate(id))
}

/// Request minimization through X11. Does not implement WacOS group-hide/Genie.
/// Explicit click only; run on a worker and refresh to observe actual state.
pub fn minimize(id: WindowId) -> Result<(), WindowError> {
    perform(WindowAction::Minimize(id))
}

/// Background action entry point; do not call automatically during discovery.
pub fn request_action(action: WindowAction) -> Receiver<Result<(), WindowError>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(perform(action));
    });
    receiver
}

fn perform(action: WindowAction) -> Result<(), WindowError> {
    if let Some(dir) = host_dir() {
        let (op, id) = match action {
            WindowAction::Activate(id) => ("focus", id),
            WindowAction::Minimize(id) => ("min", id),
        };
        if !host_snapshot(&dir, &[]).windows.iter().any(|view| view.id == id) {
            return Err(WindowError::InvalidTarget);
        }
        return std::os::unix::net::UnixDatagram::unbound()
            .and_then(|sock| sock.send_to(format!("{op} {id}").as_bytes(), dir.join("panel.sock")))
            .map(|_| ())
            .map_err(|e| WindowError::Command(e.to_string()));
    }
    if session_backend() == WindowBackend::Unavailable {
        return Err(WindowError::Unavailable(
            "No X11 DISPLAY; native Wayland actions are unsupported".into(),
        ));
    }
    let id = match action {
        WindowAction::Activate(id) | WindowAction::Minimize(id) => id,
    };
    if id == 0 {
        return Err(WindowError::InvalidTarget);
    }
    // Revalidate membership before acting: never target the root or an
    // arbitrary utility window from a stale or manually constructed handle.
    let root = command_with_timeout("xprop", &["-root", "_NET_CLIENT_LIST"], ROOT_TIMEOUT)
        .map_err(|error| WindowError::Command(error.to_string()))?;
    let managed = property(&root.stdout, "_NET_CLIENT_LIST")
        .map(window_ids)
        .is_some_and(|ids| ids.contains(&id));
    if !managed || read_window(id, WINDOW_TIMEOUT)?.is_none() {
        return Err(WindowError::InvalidTarget);
    }
    let handle = format!("0x{id:x}");
    let result = match action {
        WindowAction::Activate(_) => {
            command_with_timeout("wmctrl", &["-i", "-a", &handle], ROOT_TIMEOUT)
        }
        WindowAction::Minimize(_) => command_with_timeout(
            "xdotool",
            &["windowminimize", "--sync", &handle],
            ROOT_TIMEOUT,
        ),
    };
    result
        .map(|_| ())
        .map_err(|error| WindowError::Command(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT: &str = "WM_CLASS(STRING) = \"editor\", \"Code\"\n_NET_WM_NAME(UTF8_STRING) = \"你好 — notes \\\"draft\\\"\"\nWM_NAME(STRING) = \"fallback\"\n_NET_WM_PID(CARDINAL) = 1234\n_NET_WM_STATE(ATOM) = _NET_WM_STATE_MAXIMIZED_VERT\nWM_STATE(WM_STATE):\n\twindow state: Normal\n\ticon window: 0x0\n_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_NORMAL\n";

    fn app(id: &str, class: Option<&str>, executable: &str) -> ApplicationIdentity {
        ApplicationIdentity {
            desktop_id: id.into(),
            startup_wm_class: class.map(str::to_owned),
            executable: executable.into(),
        }
    }

    #[test]
    fn reads_title_class_pid_and_state_from_xprop() {
        let window = parse_window(0x1234, CLIENT, 999).unwrap();
        assert_eq!(window.title, "你好 — notes \"draft\"");
        assert_eq!(window.class, "Code");
        assert_eq!(window.instance, "editor");
        assert_eq!(window.pid, Some(1234));
        assert_eq!(window.minimized, Some(false));
        assert_eq!(
            parse_window(
                1,
                &CLIENT.replace("_NET_WM_STATE_MAXIMIZED_VERT", "_NET_WM_STATE_HIDDEN"),
                999
            )
            .unwrap()
            .minimized,
            Some(true)
        );
    }

    #[test]
    fn octal_utf8_and_escaped_titles_survive_the_c_locale() {
        assert_eq!(
            quoted_strings(r#""\344\275\240\345\245\275 — \\""#),
            vec!["你好 — \\"]
        );
        assert_eq!(
            quoted_strings(r#""line\nbreak", "a\"b""#),
            vec!["line\nbreak", "a\"b"]
        );
    }

    #[test]
    fn unknown_state_remains_unknown_and_icccm_is_supported() {
        assert_eq!(
            parse_window(1, "WM_CLASS(STRING) = \"foo\", \"Foo\"", 999)
                .unwrap()
                .minimized,
            None
        );
        assert_eq!(
            parse_window(1, "WM_STATE(WM_STATE):\n\twindow state: Iconic\n", 999)
                .unwrap()
                .minimized,
            Some(true)
        );
    }

    #[test]
    fn excludes_own_windows_and_non_taskbar_surfaces() {
        assert!(parse_window(1, CLIENT, 1234).is_none());
        assert!(parse_window(
            1,
            &CLIENT.replace("\"Code\"", "\"wacos-linux-preview\""),
            999
        )
        .is_none());
        for surface in ["DOCK", "DESKTOP", "TOOLTIP", "NOTIFICATION"] {
            assert!(parse_window(
                1,
                &CLIENT.replace(
                    "_NET_WM_WINDOW_TYPE_NORMAL",
                    &format!("_NET_WM_WINDOW_TYPE_{surface}")
                ),
                999
            )
            .is_none());
        }
        assert!(parse_window(
            1,
            &CLIENT.replace("_NET_WM_STATE_MAXIMIZED_VERT", "_NET_WM_STATE_SKIP_TASKBAR"),
            999
        )
        .is_none());
    }

    #[test]
    fn root_property_parser_distinguishes_missing_and_empty_lists() {
        let output = "_NET_CLIENT_LIST_STACKING(WINDOW): window id # 0x10, 0x20, 0x10\n_NET_ACTIVE_WINDOW(WINDOW): window id # 0x20\n";
        assert_eq!(
            window_ids(property(output, "_NET_CLIENT_LIST_STACKING").unwrap()),
            vec![0x10, 0x20]
        );
        assert!(property(
            "_NET_CLIENT_LIST_STACKING:  not found.",
            "_NET_CLIENT_LIST_STACKING"
        )
        .is_none());
        assert_eq!(
            window_ids(
                property("_NET_CLIENT_LIST(WINDOW): window id #", "_NET_CLIENT_LIST").unwrap()
            ),
            Vec::<u32>::new()
        );
        assert!(property("WM_NAME_EXTRA(STRING) = \"wrong\"", "WM_NAME").is_none());
    }

    #[test]
    fn startup_class_has_priority_over_executable_and_title() {
        let mut window = parse_window(1, CLIENT, 999).unwrap();
        window.executable = Some("/usr/bin/unrelated".into());
        let apps = [
            app("special-editor.desktop", Some("Code"), "/usr/bin/editor"),
            app("unrelated.desktop", None, "/usr/bin/unrelated"),
        ];
        assert_eq!(
            associate_application(&window, &apps),
            Some("special-editor.desktop".into())
        );
        assert_eq!(
            associate_application(&window, &[app("notes.desktop", None, "/usr/bin/notes")]),
            None
        );
    }

    #[test]
    fn desktop_matching_is_exact_and_ambiguous_matches_stay_unassigned() {
        let window = WindowInfo {
            class: "Nautilus".into(),
            ..WindowInfo::default()
        };
        assert_eq!(
            associate_application(
                &window,
                &[app("org.gnome.Nautilus.desktop", None, "/usr/bin/nautilus")]
            ),
            Some("org.gnome.Nautilus.desktop".into())
        );
        assert_eq!(
            associate_application(
                &window,
                &[
                    app("org.gnome.Nautilus.desktop", None, ""),
                    app("org.other.Nautilus.desktop", None, "")
                ]
            ),
            None
        );
        assert_eq!(
            associate_application(&window, &[app("nautilus-helper.desktop", None, "")]),
            None
        );
    }

    #[test]
    fn wayland_capabilities_are_never_claimed_from_display_alone() {
        assert_eq!(
            backend_for(None, Some("wayland-0"), Some("wayland")),
            WindowBackend::Unavailable
        );
        assert_eq!(
            backend_for(Some(":1"), Some("wayland-0"), Some("wayland")),
            WindowBackend::XWaylandOnly
        );
        assert_eq!(
            backend_for(Some(":1"), None, Some("x11")),
            WindowBackend::X11
        );
        assert_eq!(
            backend_for(Some(""), None, None),
            WindowBackend::Unavailable
        );
    }
}
