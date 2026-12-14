//! WacOS Linux Tahoe desktop shell rendered with GPUI + custom Skia backend.

use crate::{
    finder_view,
    glass::{GlassPreset, paint_glass_surface, rect},
    images::ImageCache,
    settings_view,
    state::SharedSettings,
};
use gpui::{
    AnyElement, BorderStyle, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, RenderImage, ScrollDelta, ScrollEvent,
    SharedString, Window, canvas, div, fill, img, prelude::*, px, quad, rgb, rgba,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
use wacos_core::{
    brightness,
    catalog::{self, AppCategory, Application},
    cli::{LaunchOptions, Panel},
    connectivity::{ActionOutcome, ConnectivityError, ConnectivityStatus},
    control_edit::ControlEdit,
    control_layout::{Detail, PANEL_WIDTH},
    control_services::{ControlOperation, ControlServices},
    dock_layout::{self, DockItem, DockLayout, DockOptions, DockPreferences, ItemKind},
    finder_model::uri_for_path,
    motion::{self, Bounce},
    notifications::{NotificationEvent, NotificationMonitor, match_notification_to_app},
    settings::{AppearanceMode, Settings},
    settings_model::PageId,
    shell_state::{
        Press, Transition, app_identity, format_clock, local_hour, menubar_height, short_name,
    },
    spotlight_layout::{self, GridLayout, SearchLayout},
    system_status::{self, SystemStatus},
    window_manager::{self, WindowAction, WindowSnapshot},
};

#[derive(Clone)]
enum DockEntry {
    App { app: Application, running: bool },
    Apps,
    Separator,
    Downloads,
    Trash,
}

impl DockEntry {
    fn kind(&self) -> ItemKind {
        match self {
            Self::App { .. } | Self::Apps => ItemKind::App,
            Self::Separator => ItemKind::Separator,
            Self::Downloads | Self::Trash => ItemKind::Fixed,
        }
    }

    fn key(&self) -> String {
        match self {
            Self::App { app, .. } => app.id.clone(),
            Self::Apps => "__apps__".into(),
            Self::Separator => "__sep__".into(),
            Self::Downloads => "__downloads__".into(),
            Self::Trash => "__trash__".into(),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::App { app, .. } => app.name.clone(),
            Self::Apps => "应用程序".into(),
            Self::Separator => String::new(),
            Self::Downloads => "下载".into(),
            Self::Trash => "废纸篓".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActiveMenu {
    Wacos,
    File,
    Display,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DragSlider {
    Volume,
    Brightness,
}

#[derive(Clone)]
struct PaintedDockIcon {
    bounds: Bounds<Pixels>,
    image: Option<Arc<RenderImage>>,
    indicator: Option<(f32, f32, f32)>,
}

#[derive(Clone)]
struct DockBadgeOverlay {
    right_x: f32,
    top_y: f32,
    count: usize,
}

#[derive(Clone)]
struct PaintedCanvasData {
    dark: bool,
    wallpaper: Option<Arc<RenderImage>>,
    wallpaper_size: [f32; 2],
    menubar_h: f32,
    dock_plate: Option<(Bounds<Pixels>, f32)>,
    dock_separator: Option<Bounds<Pixels>>,
    dock_icons: Vec<PaintedDockIcon>,
    dock_tooltip: Option<(Bounds<Pixels>, String)>,
    control_cards: Vec<(Bounds<Pixels>, f32, f32)>,
    spotlight_panel: Option<(Bounds<Pixels>, f32, f32)>,
    menu_dropdown: Option<Bounds<Pixels>>,
}

pub struct WacOSShell {
    focus: FocusHandle,
    pub(crate) font_family: &'static str,
    pub(crate) images: ImageCache,
    apps: Vec<Application>,
    pub(crate) shared: SharedSettings,
    last_settings_rev: u64,
    pub(crate) settings: Settings,
    pub(crate) system: SystemStatus,
    pub(crate) control_services: ControlServices,
    pub(crate) control_edit: ControlEdit,
    pub(crate) control_detail: Option<Detail>,
    pub(crate) gallery_category: Option<&'static str>,
    pub(crate) gallery_scroll: f32,
    pub(crate) card_presses: HashMap<String, Press>,
    pub(crate) connectivity: ConnectivityStatus,
    pub(crate) connectivity_request: Option<Receiver<ConnectivityStatus>>,
    pub(crate) connectivity_action: Option<Receiver<Result<ActionOutcome, ConnectivityError>>>,
    last_connectivity: Instant,
    pub(crate) screenshot_result: Option<Receiver<Result<PathBuf, String>>>,
    windows: WindowSnapshot,
    window_request: Option<Receiver<WindowSnapshot>>,
    system_request: Option<Receiver<SystemStatus>>,
    system_action: Option<Receiver<Result<SystemStatus, String>>>,
    notification_monitor: Option<NotificationMonitor>,
    attention_badges: HashMap<String, usize>,
    attention_bounces: HashMap<String, Instant>,
    demanding_windows: HashSet<u32>,
    last_demand_rebounce: Instant,
    last_windows: Instant,
    last_system: Instant,
    pub(crate) transition: Transition,
    open_menu: Option<ActiveMenu>,
    hosted: bool,
    panel_raised: bool,
    query: String,
    selected: usize,
    spot_category: Option<AppCategory>,
    spot_scroll: f32,
    spot_motion: spotlight_layout::LayoutMotion,
    spot_initial_layout: bool,
    magnify: bool,
    mag_amount: f32,
    pointer: Option<[f32; 2]>,
    last_dock_x: f32,
    dock_hover_zone: Option<[f32; 4]>,
    was_over_dock: bool,
    last_clock: String,
    pub(crate) reduced: bool,
    last_frame: Instant,
    started: Instant,
    bounce: Option<(String, Instant)>,
    pub(crate) volume_draft: Option<f32>,
    pub(crate) dragging_slider: Option<DragSlider>,
    status: Option<(String, Instant)>,
    quit_after: Option<Duration>,
    logged_gpu: bool,
    gpu_summary: String,
}

impl WacOSShell {
    pub fn new(
        opts: LaunchOptions,
        shared: SharedSettings,
        init_err: Option<String>,
        font_family: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = shared.snapshot();
        let last_settings_rev = shared.revision();
        let theme = settings.theme();
        let icon_theme = catalog::icon_theme();
        let images = ImageCache::new(theme, icon_theme, settings.dark);

        let mut apps = catalog::discover();
        if crate::hosted() {
            apps.retain(|app| !matches!(app.id.as_str(), "aios-preview.desktop" | "aios-nsh.desktop"));
        }
        apps.push(Application::settings());
        apps.push(Application::finder());
        apps.sort_by_key(|a| a.name.to_lowercase());

        let magnify = settings.enabled("ampliacao", true);
        let reduced = settings.enabled("reduzir_movimento", false);
        let control_edit = ControlEdit::new(settings.control_layout.as_deref());
        let focus = cx.focus_handle();
        focus.focus(window, cx);

        let now = Instant::now();
        let identities: Vec<_> = apps.iter().map(app_identity).collect();
        let system_request = Some(SystemStatus::request());
        let window_request = Some(WindowSnapshot::request(identities));
        let connectivity_request = Some(ConnectivityStatus::request());
        let notification_monitor = NotificationMonitor::spawn();

        let hosted = crate::hosted();
        if hosted {
            Self::listen_to_host(cx);
        }

        // Background 2 Hz tick keeps clock, system status, notifications, connectivity,
        // and window state fresh, repainting only when visible state actually changes.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let keep_going = this
                    .update(cx, |shell, cx| {
                        if shell.poll_background(cx) {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        let (initial_clock, _) = format_clock(&settings);

        Self {
            focus,
            font_family,
            images,
            apps,
            shared,
            last_settings_rev,
            settings,
            system: SystemStatus::default(),
            control_services: ControlServices::new(),
            control_edit,
            control_detail: None,
            gallery_category: None,
            gallery_scroll: 0.0,
            card_presses: HashMap::new(),
            connectivity: ConnectivityStatus::default(),
            connectivity_request,
            connectivity_action: None,
            last_connectivity: now,
            screenshot_result: None,
            windows: WindowSnapshot::default(),
            window_request,
            system_request,
            system_action: None,
            notification_monitor,
            attention_badges: HashMap::new(),
            attention_bounces: HashMap::new(),
            demanding_windows: HashSet::new(),
            last_demand_rebounce: now,
            last_windows: now,
            last_system: now,
            transition: Transition::new(opts.panel),
            open_menu: None,
            hosted,
            panel_raised: false,
            query: String::new(),
            selected: 0,
            spot_category: None,
            spot_scroll: 0.0,
            spot_motion: spotlight_layout::LayoutMotion::new(spotlight_layout::FIELD_HEIGHT),
            spot_initial_layout: true,
            magnify,
            mag_amount: 0.0,
            pointer: None,
            last_dock_x: 0.0,
            dock_hover_zone: None,
            was_over_dock: false,
            last_clock: initial_clock,
            reduced,
            last_frame: now,
            started: now,
            bounce: None,
            volume_draft: None,
            dragging_slider: None,
            status: init_err.map(|e| (e, now)),
            quit_after: opts.quit_after,
            logged_gpu: false,
            gpu_summary: String::new(),
        }
    }

    // Route compositor shortcuts into this instance, keeping the desktop's
    // real controls, Finder and app grid in the same session and theme.
    fn listen_to_host(cx: &mut Context<Self>) {
        let Some(dir) = std::env::var_os("AIOS_DESKTOP") else { return };
        let path = PathBuf::from(dir).join("desktop.sock");
        let socket = match std::os::unix::net::UnixDatagram::bind(path) {
            Ok(socket) => socket,
            Err(err) => {
                eprintln!("Unable to bind desktop actions: {err}");
                return;
            }
        };
        if socket.set_nonblocking(true).is_err() { return; }
        cx.spawn(async move |this, cx| {
            let mut buf = [0u8; 64];
            loop {
                cx.background_executor().timer(Duration::from_millis(70)).await;
                let Ok(n) = socket.recv(&mut buf) else { continue };
                if this.update(cx, |shell, cx| {
                    match &buf[..n] {
                        b"dismiss" => shell.dismiss_host_menu(),
                        b"launcher" => shell.toggle_panel(Panel::Apps),
                        b"search" => shell.toggle_panel(Panel::Spotlight),
                        b"settings" => shell.toggle_panel(Panel::Controls),
                        b"preferences" => shell.open_settings(PageId::Appearance, cx),
                        b"files" => {
                            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
                            shell.open_finder(uri_for_path(&home), cx);
                        }
                        _ => return,
                    }
                    cx.notify();
                }).is_err() { break; }
            }
        }).detach();
    }

    pub(crate) fn set_status(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    pub(crate) fn mutate_settings(&mut self, f: impl FnOnce(&mut Settings)) {
        match self.shared.update(|s| {
            f(s);
            s.dark = s.effective_dark(local_hour());
        }) {
            Ok(()) => {
                self.settings = self.shared.snapshot();
                self.last_settings_rev = self.shared.revision();
                self.magnify = self.settings.enabled("ampliacao", true);
                self.reduced = self.settings.enabled("reduzir_movimento", false);
            }
            Err(err) => {
                self.set_status(format!("保存配置失败：{err}"));
            }
        }
    }

    fn sync_shared_settings(&mut self) -> bool {
        let rev = self.shared.revision();
        if rev == self.last_settings_rev {
            return false;
        }
        self.settings = self.shared.snapshot();
        self.last_settings_rev = rev;
        self.magnify = self.settings.enabled("ampliacao", true);
        self.reduced = self.settings.enabled("reduzir_movimento", false);
        if !self.control_edit.editing() {
            self.control_edit = ControlEdit::new(self.settings.control_layout.as_deref());
        }
        let _ = self.images.wallpaper(self.settings.dark);
        true
    }

    fn dismiss_host_menu(&mut self) {
        if self.hosted {
            self.open_menu = None;
            self.control_detail = None;
            self.control_edit.close();
            self.transition.set_visible(false, self.reduced);
        }
    }

    pub(crate) fn open_settings(&mut self, page: PageId, cx: &mut Context<Self>) {
        self.dismiss_host_menu();
        settings_view::open_settings_window(self.shared.clone(), self.font_family, page, cx);
    }

    pub(crate) fn open_finder(&mut self, location: String, cx: &mut Context<Self>) {
        self.dismiss_host_menu();
        finder_view::open_finder_window(self.shared.clone(), self.font_family, location, cx);
    }

    pub(crate) fn launch_matching_app(&mut self, pattern: &str, label: &str) {
        if let Some(app) = self
            .apps
            .iter()
            .find(|a| a.id.to_lowercase().contains(pattern) || a.name.to_lowercase().contains(pattern))
            .cloned()
        {
            if let Err(err) = app.launch() {
                self.set_status(format!("启动 {label} 失败：{err}"));
            } else {
                self.set_status(format!("正在启动 {}", app.name));
            }
        } else {
            self.set_status(format!("未找到已安装的 {label} 应用"));
        }
    }

    pub(crate) fn toggle_panel(&mut self, panel: Panel) {
        self.open_menu = None;
        if self.transition.panel == panel && self.transition.animation.is_visible() {
            self.transition.set_visible(false, self.reduced);
            if panel == Panel::Controls {
                self.control_detail = None;
                self.control_edit.close();
            }
            return;
        }
        if panel == Panel::Controls {
            self.control_detail = None;
            if self.connectivity_request.is_none() {
                self.connectivity_request = Some(ConnectivityStatus::request());
            }
        }
        if panel == Panel::Apps || panel == Panel::Spotlight {
            self.query.clear();
            self.selected = 0;
            self.spot_category = None;
            self.spot_scroll = 0.0;
            self.spot_initial_layout = true;
        }
        self.transition = Transition::new(panel);
    }

    pub(crate) fn set_dark(&mut self, dark: bool) {
        self.mutate_settings(|s| {
            s.dark = dark;
            s.set_appearance_mode(if dark {
                AppearanceMode::Dark
            } else {
                AppearanceMode::Light
            });
        });
        let _ = self.images.wallpaper(dark);
    }

    fn trigger_attention(&mut self, app_id: &str, event: Option<&NotificationEvent>) {
        let count = self.attention_badges.entry(app_id.to_owned()).or_insert(0);
        *count = count.saturating_add(1);
        self.attention_bounces
            .insert(app_id.to_owned(), Instant::now());
        if let Some(ev) = event {
            let title = if ev.app_name.is_empty() {
                self.apps
                    .iter()
                    .find(|a| a.id == app_id)
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| "通知".into())
            } else {
                ev.app_name.clone()
            };
            if ev.summary.is_empty() {
                self.set_status(format!("收到 {title} 通知"));
            } else {
                self.set_status(format!("通知 · {title}：{}", short_name(&ev.summary, 28)));
            }
        }
    }

    fn test_notification_bounce(&mut self) {
        // Pick a visible Dock app (prefer Chrome/Firefox/Terminal, fallback to Finder)
        let entries = self.dock_entries();
        let target = entries
            .iter()
            .filter_map(|e| match e {
                DockEntry::App { app, .. } if app.id != catalog::FINDER_ID => Some(app.clone()),
                _ => None,
            })
            .next()
            .unwrap_or_else(Application::finder);
        let ev = NotificationEvent {
            app_name: target.name.clone(),
            desktop_entry: Some(target.id.clone()),
            summary: "收到一条新消息（macOS 跳动提醒测试）".into(),
        };
        self.trigger_attention(&target.id, Some(&ev));
    }

    fn poll_background(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(limit) = self.quit_after
            && self.started.elapsed() >= limit
        {
            cx.quit();
            return false;
        }

        let mut dirty = self.sync_shared_settings();
        let controls_visible =
            self.transition.panel == Panel::Controls && self.transition.animation.is_visible();

        let (clock, _) = format_clock(&self.settings);
        if clock != self.last_clock {
            self.last_clock = clock;
            dirty = true;
        }

        // 1. Drain desktop notifications (D-Bus org.freedesktop.Notifications.Notify)
        if let Some(monitor) = &self.notification_monitor {
            let events = monitor.drain();
            if !events.is_empty() {
                dirty = true;
            }
            for ev in events {
                let matched = match_notification_to_app(&ev, &self.apps)
                    .unwrap_or_else(|| catalog::FINDER_ID.to_owned());
                self.trigger_attention(&matched, Some(&ev));
            }
        }

        // 2. Connectivity inventory & explicit actions
        if let Some(rx) = &self.connectivity_request {
            match rx.try_recv() {
                Ok(status) => {
                    self.connectivity = status;
                    self.connectivity_request = None;
                    self.last_connectivity = Instant::now();
                    if controls_visible {
                        dirty = true;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.connectivity_request = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.connectivity_action {
            match rx.try_recv() {
                Ok(Ok(outcome)) => {
                    let msg = match outcome {
                        ActionOutcome::Confirmed => "连接状态已更新",
                        ActionOutcome::Requested => "已发送切换请求，正在刷新状态",
                    };
                    self.set_status(msg);
                    self.connectivity_action = None;
                    self.connectivity_request = Some(ConnectivityStatus::request());
                    self.system_request = Some(SystemStatus::request());
                    dirty = true;
                }
                Ok(Err(err)) => {
                    self.set_status(format!("操作失败：{err}"));
                    self.connectivity_action = None;
                    dirty = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.connectivity_action = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.screenshot_result {
            match rx.try_recv() {
                Ok(Ok(path)) => {
                    self.set_status(format!("截屏已保存：{}", path.display()));
                    self.screenshot_result = None;
                    dirty = true;
                }
                Ok(Err(err)) => {
                    self.set_status(err);
                    self.screenshot_result = None;
                    dirty = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.screenshot_result = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.system_request {
            match rx.try_recv() {
                Ok(status) => {
                    let changed = system_status_changed(&self.system, &status);
                    self.system = status;
                    self.system_request = None;
                    self.last_system = Instant::now();
                    if changed {
                        dirty = true;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.system_request = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.system_action {
            match rx.try_recv() {
                Ok(Ok(status)) => {
                    self.system = status;
                    self.system_action = None;
                    self.volume_draft = None;
                    self.last_system = Instant::now();
                    dirty = true;
                }
                Ok(Err(err)) => {
                    self.set_status(err);
                    self.system_action = None;
                    self.volume_draft = None;
                    dirty = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.system_action = None;
                    self.volume_draft = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.window_request {
            match rx.try_recv() {
                Ok(snapshot) => {
                    // Detect X11 _NET_WM_STATE_DEMANDS_ATTENTION windows and trigger Dock bounce.
                    let mut current_demanding = HashSet::new();
                    let rebounce = self.last_demand_rebounce.elapsed() >= Duration::from_secs(4);
                    let mut any_rebounced = false;
                    for win in &snapshot.windows {
                        if win.demands_attention {
                            current_demanding.insert(win.id);
                            let is_new = !self.demanding_windows.contains(&win.id);
                            if (is_new || rebounce)
                                && let Some(app_id) = &win.app_id
                            {
                                self.attention_bounces
                                    .insert(app_id.clone(), Instant::now());
                                let badge = self.attention_badges.entry(app_id.clone()).or_insert(0);
                                if *badge == 0 {
                                    *badge = 1;
                                }
                                any_rebounced = true;
                            }
                        }
                    }
                    if any_rebounced {
                        self.last_demand_rebounce = Instant::now();
                    }
                    let windows_changed = snapshot.windows != self.windows.windows
                        || snapshot.active_window != self.windows.active_window
                        || any_rebounced;
                    self.demanding_windows = current_demanding;
                    self.windows = snapshot;
                    self.window_request = None;
                    self.last_windows = Instant::now();
                    if windows_changed {
                        dirty = true;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.window_request = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let prev_controls_state = controls_visible.then(|| {
            (
                format!("{:?}", self.control_services.media),
                format!("{:?}", self.control_services.brightness),
            )
        });
        let _ = self
            .control_services
            .poll(controls_visible, self.system_action.is_some());
        if let Some((prev_media, prev_brightness)) = prev_controls_state
            && (format!("{:?}", self.control_services.media) != prev_media
                || format!("{:?}", self.control_services.brightness) != prev_brightness)
        {
            dirty = true;
        }

        if controls_visible
            && self.connectivity_request.is_none()
            && self.connectivity_action.is_none()
            && self.last_connectivity.elapsed()
                >= Duration::from_secs(if self.control_detail.is_some() { 4 } else { 12 })
        {
            self.connectivity_request = Some(ConnectivityStatus::request());
        }
        if self.system_request.is_none()
            && self.system_action.is_none()
            && self.last_system.elapsed() >= Duration::from_secs(if controls_visible { 2 } else { 8 })
        {
            self.system_request = Some(SystemStatus::request());
        }
        if self.window_request.is_none()
            && self.last_windows.elapsed()
                >= Duration::from_millis(if self.hosted { 350 } else { 2000 })
        {
            let identities: Vec<_> = self.apps.iter().map(app_identity).collect();
            self.window_request = Some(WindowSnapshot::request(identities));
        }
        if let Some((_, at)) = &self.status
            && at.elapsed() >= Duration::from_secs(4)
        {
            self.status = None;
            dirty = true;
        }
        dirty
    }

    pub(crate) fn spawn_system_action(
        &mut self,
        f: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        if self.system_action.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.system_action = Some(rx);
        std::thread::spawn(move || {
            let result = f().map(|()| SystemStatus::read());
            let _ = tx.send(result);
        });
    }

    fn dock_entries(&self) -> Vec<DockEntry> {
        let mut entries = Vec::new();
        let mut seen = HashSet::new();

        // 1. Finder (always first and shown as running, matching macOS/Tahoe)
        let finder = Application::finder();
        seen.insert(finder.id.clone());
        entries.push(DockEntry::App {
            app: finder,
            running: true,
        });

        // 2. Applications / Launchpad launcher
        entries.push(DockEntry::Apps);

        // 3. Pinned apps from shared settings (or sensible defaults when empty)
        let pinned_ids: Vec<String> =
            if let Some(pins) = self.settings.pins.as_ref().filter(|p| !p.is_empty()) {
                pins.clone()
            } else {
            let wanted = [
                "scale-browser",
                "firefox",
                "google-chrome",
                "terminal",
                "editor",
                "calculator",
                catalog::SETTINGS_ID,
            ];
            let mut defaults = Vec::new();
            for pattern in wanted {
                if let Some(app) = self
                    .apps
                    .iter()
                    .find(|a| a.id.to_lowercase().contains(pattern) && !defaults.contains(&a.id))
                {
                    defaults.push(app.id.clone());
                }
            }
            defaults
        };

        for id in pinned_ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(app) = self.apps.iter().find(|a| a.id == id) {
                let running =
                    app.id == catalog::FINDER_ID || self.windows.for_app(&app.id).next().is_some();
                entries.push(DockEntry::App {
                    app: app.clone(),
                    running,
                });
            }
        }

        // 4. Running unpinned applications discovered via X11 EWMH
        let mut running_extra = Vec::new();
        for app in &self.apps {
            if seen.contains(&app.id) {
                continue;
            }
            if self.windows.for_app(&app.id).next().is_some() {
                seen.insert(app.id.clone());
                running_extra.push(DockEntry::App {
                    app: app.clone(),
                    running: true,
                });
            }
        }
        if !running_extra.is_empty() {
            entries.push(DockEntry::Separator);
            entries.extend(running_extra);
        }

        // 5. Utilities divider + Downloads + Trash
        entries.push(DockEntry::Separator);
        entries.push(DockEntry::Downloads);
        entries.push(DockEntry::Trash);
        entries
    }

    fn compute_dock_layout(&mut self, viewport: [f32; 2], entries: &[DockEntry], dt: f32) -> (DockLayout, Option<usize>) {
        let prefs = DockPreferences::read(&self.settings);
        let items: Vec<DockItem> = entries.iter().map(|e| DockItem::new(e.kind())).collect();
        let mut opts = DockOptions {
            magnify: self.magnify && !self.reduced,
            mag_amount: self.mag_amount,
            reveal: 1.0,
            ..prefs.geometry
        };
        let probe = dock_layout::layout(viewport[0], viewport[1], &items, opts);
        let over_dock = self.pointer.is_some_and(|p| {
            let plate = probe.plate;
            p[0] >= plate.x - 16.0
                && p[0] <= plate.x + plate.width + 16.0
                && p[1] >= plate.y - 42.0
                && p[1] <= viewport[1]
        });

        let target_mag = if over_dock && opts.magnify { 1.0 } else { 0.0 };
        let alpha = (dt * 14.0).clamp(0.0, 1.0);
        self.mag_amount += (target_mag - self.mag_amount) * alpha;
        if (self.mag_amount - target_mag).abs() < 0.002 {
            self.mag_amount = target_mag;
        }
        if let Some(p) = self.pointer
            && over_dock
        {
            self.last_dock_x = p[0];
        }
        opts.mag_amount = self.mag_amount;
        opts.pointer_x = over_dock.then_some(self.last_dock_x);
        opts.last_pointer_x = Some(self.last_dock_x);

        let layout = dock_layout::layout(viewport[0], viewport[1], &items, opts);
        let hovered = if over_dock {
            self.pointer.and_then(|p| {
                entries
                    .iter()
                    .zip(&layout.items)
                    .enumerate()
                    .find(|(_, (entry, geom))| {
                        entry.kind() != ItemKind::Separator
                            && (p[0] - geom.center_x).abs() <= geom.slot_width * 0.5
                            && p[1] >= geom.baseline - geom.draw_size - 8.0
                            && p[1] <= layout.plate.y + layout.plate.height
                    })
                    .map(|(i, _)| i)
            })
        } else {
            None
        };
        (layout, hovered)
    }

    fn activate_dock_entry(&mut self, entry: &DockEntry, cx: &mut Context<Self>) {
        self.open_menu = None;
        let key = entry.key();
        self.attention_badges.remove(&key);
        self.attention_bounces.remove(&key);

        match entry {
            DockEntry::Apps => {
                self.toggle_panel(Panel::Apps);
            }
            DockEntry::App { app, .. } => {
                self.bounce = Some((app.id.clone(), Instant::now()));
                self.dismiss_host_menu();
                if self.hosted {
                    if let Some(win) = self.windows.for_app(&app.id).next() {
                        let _ = window_manager::request_action(WindowAction::Activate(win.id));
                        return;
                    }
                }
                if app.id == catalog::FINDER_ID {
                    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()));
                    self.open_finder(uri_for_path(&home), cx);
                    self.set_status("已打开访达 (GPUI)");
                } else if app.id == catalog::SETTINGS_ID {
                    self.open_settings(PageId::Appearance, cx);
                    self.set_status("已打开系统设置 (GPUI)");
                } else {
                    let existing_win = self.windows.for_app(&app.id).next().map(|w| w.id);
                    if let Some(win_id) = existing_win {
                        let _ = window_manager::request_action(WindowAction::Activate(win_id));
                        self.set_status(format!("已激活 {}", app.name));
                    } else if let Err(err) = app.launch() {
                        self.set_status(format!("启动 {} 失败：{err}", app.name));
                    } else {
                        self.set_status(format!("正在启动 {}", app.name));
                    }
                }
            }
            DockEntry::Downloads => {
                let dir = PathBuf::from(format!(
                    "{}/Downloads",
                    std::env::var("HOME").unwrap_or_else(|_| "/".into())
                ));
                self.open_finder(uri_for_path(&dir), cx);
                self.set_status("已打开下载文件夹");
            }
            DockEntry::Trash => {
                self.open_finder("trash:///".into(), cx);
                self.set_status("已打开废纸篓");
            }
            DockEntry::Separator => {}
        }
    }

    fn filtered_apps(&self) -> Vec<Application> {
        let apps_mode = self.transition.panel == Panel::Apps;
        let browse_mode = apps_mode && self.query.is_empty();
        let mut results: Vec<_> = self
            .apps
            .iter()
            .filter(|a| {
                a.matches(&self.query)
                    && (!apps_mode || a.matches_category(self.spot_category))
                    && (!browse_mode || !self.settings.hidden_apps.contains(&a.id))
            })
            .cloned()
            .collect();
        if browse_mode {
            let rank: HashMap<_, _> = self
                .settings
                .app_order
                .iter()
                .enumerate()
                .map(|(i, id)| (id, i))
                .collect();
            results.sort_by_cached_key(|a| {
                (
                    rank.get(&a.id).copied().unwrap_or(usize::MAX),
                    a.name.to_lowercase(),
                )
            });
        } else if !self.query.is_empty() {
            let q = self.query.to_lowercase();
            results.sort_by_key(|a| {
                let low = a.name.to_lowercase();
                if low == q {
                    0
                } else if low.starts_with(&q) {
                    1
                } else {
                    2
                }
            });
        }
        results
    }

    fn launch_app(&mut self, app: &Application, cx: &mut Context<Self>) {
        self.transition.set_visible(false, self.reduced);
        self.activate_dock_entry(
            &DockEntry::App {
                app: app.clone(),
                running: false,
            },
            cx,
        );
    }

    pub(crate) fn control_panel_origin(&self, viewport: [f32; 2]) -> [f32; 2] {
        [viewport[0] - 324.0, menubar_height(&self.settings) + 4.0]
    }

    pub(crate) fn update_slider_from_pointer(
        &mut self,
        slider: DragSlider,
        px_x: f32,
        bar_left: f32,
        bar_w: f32,
    ) {
        let v = ((px_x - bar_left) / bar_w.max(1.0)).clamp(0.0, 1.0);
        match slider {
            DragSlider::Volume => self.volume_draft = Some(v),
            DragSlider::Brightness => self.control_services.brightness_draft = Some(v),
        }
    }

    fn commit_slider(&mut self, slider: DragSlider) {
        match slider {
            DragSlider::Volume => {
                if let Some(val) = self.volume_draft {
                    self.spawn_system_action(move || {
                        system_status::set_volume(val).map_err(|e| format!("音量调节失败：{e}"))
                    });
                }
            }
            DragSlider::Brightness => {
                if let (Some(val), Some(device)) = (
                    self.control_services.brightness_draft,
                    self.control_services.brightness.device.clone(),
                ) {
                    self.control_services
                        .begin_action(ControlOperation::Brightness);
                    self.spawn_system_action(move || brightness::set_brightness(&device, val));
                }
            }
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control;

        if ctrl {
            match key {
                "space" => {
                    self.toggle_panel(Panel::Spotlight);
                    cx.notify();
                    return;
                }
                "1" => {
                    self.toggle_panel(Panel::Apps);
                    cx.notify();
                    return;
                }
                "m" => {
                    let next = !self.magnify;
                    self.mutate_settings(|s| {
                        s.set_value("ampliacao", if next { "1" } else { "0" }.into());
                    });
                    self.set_status(if self.magnify {
                        "已启用 Dock 放大"
                    } else {
                        "已关闭 Dock 放大"
                    });
                    cx.notify();
                    return;
                }
                "q" => {
                    cx.quit();
                    return;
                }
                _ => {}
            }
        }

        match key {
            "escape" => {
                if self.open_menu.is_some() {
                    self.open_menu = None;
                } else if self.control_detail.is_some() {
                    self.control_detail = None;
                } else if self.control_edit.editing() {
                    self.control_edit.end_edit();
                } else if !self.query.is_empty() {
                    self.query.clear();
                    self.selected = 0;
                    self.spot_scroll = 0.0;
                } else if self.transition.animation.is_visible() {
                    self.transition.set_visible(false, self.reduced);
                }
                cx.notify();
            }
            "backspace" if matches!(self.transition.panel, Panel::Spotlight | Panel::Apps) => {
                self.query.pop();
                self.selected = 0;
                self.spot_scroll = 0.0;
                cx.notify();
            }
            "enter" if matches!(self.transition.panel, Panel::Spotlight | Panel::Apps) => {
                let list = self.filtered_apps();
                if let Some(app) = list.get(self.selected) {
                    self.launch_app(app, cx);
                }
                cx.notify();
            }
            "down" if matches!(self.transition.panel, Panel::Spotlight | Panel::Apps) => {
                let count = self.filtered_apps().len();
                if count > 0 {
                    let step = if self.transition.panel == Panel::Apps && self.query.is_empty() {
                        spotlight_layout::COLUMNS
                    } else {
                        1
                    };
                    self.selected = (self.selected + step).min(count - 1);
                }
                cx.notify();
            }
            "up" if matches!(self.transition.panel, Panel::Spotlight | Panel::Apps) => {
                let step = if self.transition.panel == Panel::Apps && self.query.is_empty() {
                    spotlight_layout::COLUMNS
                } else {
                    1
                };
                self.selected = self.selected.saturating_sub(step);
                cx.notify();
            }
            "right" if self.transition.panel == Panel::Apps && self.query.is_empty() => {
                let count = self.filtered_apps().len();
                if count > 0 {
                    self.selected = (self.selected + 1).min(count - 1);
                }
                cx.notify();
            }
            "left" if self.transition.panel == Panel::Apps && self.query.is_empty() => {
                self.selected = self.selected.saturating_sub(1);
                cx.notify();
            }
            _ => {
                if !ctrl
                    && !event.keystroke.modifiers.alt
                    && matches!(self.transition.panel, Panel::Spotlight | Panel::Apps)
                    && self.transition.animation.is_visible()
                    && let Some(ch) = &event.keystroke.key_char
                    && !ch.chars().any(|c| c.is_control())
                {
                    self.query.push_str(ch);
                    self.selected = 0;
                    self.spot_scroll = 0.0;
                    cx.notify();
                }
            }
        }
    }

    fn build_menubar(
        &mut self,
        viewport: [f32; 2],
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<Bounds<Pixels>>) {
        let height = menubar_height(&self.settings);
        let dark = self.settings.dark;
        let (clock, _) = format_clock(&self.settings);
        let wifi_icon = self.images.symbol("wifi", 0xffffff, 28);
        let search_icon = self.images.symbol("magnifyingglass", 0xffffff, 26);

        let wacos_open = self.open_menu == Some(ActiveMenu::Wacos);
        let file_open = self.open_menu == Some(ActiveMenu::File);
        let display_open = self.open_menu == Some(ActiveMenu::Display);
        let controls_open =
            self.transition.panel == Panel::Controls && self.transition.animation.is_visible();

        let dropdown_bounds = if wacos_open {
            Some(rect(12.0, height + 6.0, 234.0, 224.0))
        } else if file_open {
            Some(rect(108.0, height + 6.0, 200.0, 118.0))
        } else if display_open {
            Some(rect(206.0, height + 6.0, 224.0, 152.0))
        } else {
            None
        };

        let hover_bg = rgba(if dark { 0xffffff3a } else { 0xffffff66 });
        let active_bg = rgba(if dark { 0xffffff4a } else { 0xffffff78 });

        let bar = div()
            // A menu-button press must not also reach the empty-desktop dismiss handler.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .absolute()
            .top_0()
            .left_0()
            .w(px(viewport[0]))
            .h(px(height))
            .px(px(10.0))
            .flex()
            .items_center()
            .justify_between()
            .text_color(rgb(0xffffff))
            .text_size(px(13.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    // WacOS 2x2 tile logo
                    .child(
                        div()
                            .id("menubar-logo")
                            .px(px(8.0))
                            .h(px(height - 4.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .when(wacos_open, |s| s.bg(active_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.open_menu = if this.open_menu == Some(ActiveMenu::Wacos) {
                                        None
                                    } else {
                                        Some(ActiveMenu::Wacos)
                                    };
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(2.0))
                                            .child(div().w(px(5.0)).h(px(5.0)).rounded(px(1.0)).bg(rgb(0xffffff)))
                                            .child(div().w(px(5.0)).h(px(5.0)).rounded(px(1.0)).bg(rgb(0xffffff))),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(2.0))
                                            .child(div().w(px(5.0)).h(px(5.0)).rounded(px(1.0)).bg(rgb(0xffffff)))
                                            .child(div().w(px(5.0)).h(px(5.0)).rounded(px(1.0)).bg(rgb(0xffffff))),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("menu-wacos")
                            .px(px(10.0))
                            .h(px(height - 4.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .when(wacos_open, |s| s.bg(active_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.open_menu = if this.open_menu == Some(ActiveMenu::Wacos) {
                                        None
                                    } else {
                                        Some(ActiveMenu::Wacos)
                                    };
                                    cx.notify();
                                }),
                            )
                            .child(if self.hosted { "AIOS" } else { "WacOS" }),
                    )
                    .child(
                        div()
                            .id("menu-file")
                            .px(px(10.0))
                            .h(px(height - 4.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .when(file_open, |s| s.bg(active_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.open_menu = if this.open_menu == Some(ActiveMenu::File) {
                                        None
                                    } else {
                                        Some(ActiveMenu::File)
                                    };
                                    cx.notify();
                                }),
                            )
                            .child("文件"),
                    )
                    .child(menu_label("编辑", hover_bg))
                    .child(
                        div()
                            .id("menu-display")
                            .px(px(10.0))
                            .h(px(height - 4.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .when(display_open, |s| s.bg(active_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.open_menu = if this.open_menu == Some(ActiveMenu::Display) {
                                        None
                                    } else {
                                        Some(ActiveMenu::Display)
                                    };
                                    cx.notify();
                                }),
                            )
                            .child("显示"),
                    )
                    .child(menu_label("窗口", hover_bg))
                    .child(menu_label("帮助", hover_bg)),
            )
            // Draggable empty menu bar strip (borderless window move + double-click maximize)
            .child(
                div()
                    .id("menubar-drag-area")
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if crate::hosted() { return; }
                        if ev.click_count >= 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    // Renderer badge so user immediately sees Skia active
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(8.0))
                            .bg(rgba(0xffffff22))
                            .text_size(px(11.0))
                            .text_color(rgba(0xffffffd8))
                            .id("session-badge")
                            .when(self.hosted, |el| el.cursor_pointer()
                                .hover(|s| s.bg(rgba(0xffffff44)))
                                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.open_menu = None;
                                    this.transition.set_visible(false, this.reduced);
                                    if let Some(dir) = std::env::var_os("AIOS_DESKTOP")
                                        && let Ok(sock) = std::os::unix::net::UnixDatagram::unbound() {
                                        let _ = sock.send_to(b"ask", PathBuf::from(dir).join("panel.sock"));
                                    }
                                    cx.notify();
                                })))
                            .child(if self.hosted { "✦  问 AI" } else { "GPUI · Skia" }),
                    )
                    // Wi-Fi status
                    .child(
                        div()
                            .id("mb-wifi")
                            .w(px(26.0))
                            .h(px(height - 4.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_panel(Panel::Controls);
                                    cx.notify();
                                }),
                            )
                            .children(wifi_icon.map(|icon| img(icon).w(px(15.0)).h(px(15.0)))),
                    )
                    // Spotlight button
                    .child(
                        div()
                            .id("mb-search")
                            .w(px(28.0))
                            .h(px(height - 4.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_panel(Panel::Spotlight);
                                    cx.notify();
                                }),
                            )
                            .children(search_icon.map(|icon| img(icon).w(px(14.0)).h(px(14.0)))),
                    )
                    // Control Center dual-switch icon
                    .child(
                        div()
                            .id("mb-controls")
                            .w(px(32.0))
                            .h(px(height - 4.0))
                            .rounded(px(8.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(2.5))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .when(controls_open, |s| s.bg(active_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_panel(Panel::Controls);
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w(px(18.0))
                                    .h(px(5.0))
                                    .rounded(px(3.0))
                                    .border_1()
                                    .border_color(rgb(0xffffff))
                                    .flex()
                                    .items_center()
                                    .pl(px(1.0))
                                    .child(div().w(px(3.5)).h(px(3.5)).rounded(px(2.0)).bg(rgb(0xffffff))),
                            )
                            .child(
                                div()
                                    .w(px(18.0))
                                    .h(px(5.0))
                                    .rounded(px(3.0))
                                    .border_1()
                                    .border_color(rgb(0xffffff))
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .pr(px(1.0))
                                    .child(div().w(px(3.5)).h(px(3.5)).rounded(px(2.0)).bg(rgb(0xffffff))),
                            ),
                    )
                    // Clock
                    .child(
                        div()
                            .pr(px(4.0))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(clock),
                    ),
            );

        let mut container = div().absolute().inset_0().child(bar);

        if let Some(dd) = dropdown_bounds {
            let x = f32::from(dd.origin.x);
            let y = f32::from(dd.origin.y);
            let w = f32::from(dd.size.width);
            let mut popup = div()
                .id("menubar-dropdown")
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .p(px(6.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .text_color(if dark { rgb(0xffffff) } else { rgb(0x1d1d1f) })
                .text_size(px(13.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

            if wacos_open {
                let gpu_label = if self.gpu_summary.is_empty() {
                    "渲染器：GPUI + Skia".to_owned()
                } else {
                    short_name(&self.gpu_summary, 28)
                };
                popup = popup
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(5.0))
                            .text_size(px(11.5))
                            .text_color(if dark { rgba(0xffffffaa) } else { rgba(0x1d1d1faa) })
                            .child(gpu_label),
                    )
                    .child(dropdown_item(
                        "dd-settings",
                        "系统设置…",
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.open_menu = None;
                            this.open_settings(PageId::Appearance, cx);
                            cx.notify();
                        }),
                    ))
                    .child(dropdown_item(
                        "dd-test-notify",
                        "测试通知图标跳动",
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.open_menu = None;
                            this.test_notification_bounce();
                            cx.notify();
                        }),
                    ))
                    .child(dropdown_item(
                        "dd-toggle-theme",
                        if dark { "切换为浅色外观" } else { "切换为暗色外观" },
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.set_dark(!this.settings.dark);
                            this.open_menu = None;
                            cx.notify();
                        }),
                    ))
                    .child(dropdown_item(
                        "dd-toggle-mag",
                        if self.magnify { "关闭 Dock 放大 (Ctrl+M)" } else { "启用 Dock 放大 (Ctrl+M)" },
                        dark,
                        cx.listener(|this, _, _, cx| {
                            let next = !this.magnify;
                            this.mutate_settings(|s| {
                                s.set_value("ampliacao", if next { "1" } else { "0" }.into());
                            });
                            this.open_menu = None;
                            cx.notify();
                        }),
                    ))
                    .child(dropdown_item(
                        "dd-quit",
                        if self.hosted { "退出 AIOS (Ctrl+Q)" } else { "退出 WacOS (Ctrl+Q)" },
                        dark,
                        cx.listener(|_, _, _, cx| cx.quit()),
                    ));
            } else if file_open {
                popup = popup
                    .child(dropdown_item(
                        "dd-new-finder",
                        "新建访达窗口",
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.open_menu = None;
                            let home = PathBuf::from(
                                std::env::var("HOME").unwrap_or_else(|_| "/".into()),
                            );
                            this.open_finder(uri_for_path(&home), cx);
                            cx.notify();
                        }),
                    ))
                    .child(dropdown_item(
                        "dd-open-downloads",
                        "打开下载文件夹",
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.open_menu = None;
                            let dir = PathBuf::from(format!(
                                "{}/Downloads",
                                std::env::var("HOME").unwrap_or_else(|_| "/".into())
                            ));
                            this.open_finder(uri_for_path(&dir), cx);
                            cx.notify();
                        }),
                    ))
                    .child(dropdown_item(
                        "dd-open-trash",
                        "打开废纸篓",
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.open_menu = None;
                            this.open_finder("trash:///".into(), cx);
                            cx.notify();
                        }),
                    ));
            } else if display_open {
                popup = popup
                    .child(dropdown_item(
                        "dd-dark",
                        if dark { "✓ 暗色外观 (Tahoe Dark)" } else { "  暗色外观 (Tahoe Dark)" },
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.set_dark(true);
                            this.open_menu = None;
                            cx.notify();
                        }),
                    ))
                    .child(dropdown_item(
                        "dd-light",
                        if !dark { "✓ 浅色外观 (Tahoe Light)" } else { "  浅色外观 (Tahoe Light)" },
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.set_dark(false);
                            this.open_menu = None;
                            cx.notify();
                        }),
                    ))
                    .child(dropdown_item(
                        "dd-reduce-motion",
                        if self.reduced { "✓ 减少动态效果" } else { "  减少动态效果" },
                        dark,
                        cx.listener(|this, _, _, cx| {
                            let next = !this.reduced;
                            this.mutate_settings(|s| {
                                s.set_value(
                                    "reduzir_movimento",
                                    if next { "1" } else { "0" }.into(),
                                );
                            });
                            this.open_menu = None;
                            cx.notify();
                        }),
                    ))
                    .child(dropdown_item(
                        "dd-apps",
                        "打开应用程序网格 (Ctrl+1)",
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.toggle_panel(Panel::Apps);
                            cx.notify();
                        }),
                    ));
            }
            container = container.child(popup);
        }

        (container.into_any_element(), dropdown_bounds)
    }

    fn build_spotlight(
        &mut self,
        viewport: [f32; 2],
        panel_state: motion::Panel,
        dt: f32,
        cx: &mut Context<Self>,
    ) -> (Option<(Bounds<Pixels>, f32, f32)>, Option<AnyElement>) {
        if panel_state.fade <= 0.01 {
            return (None, None);
        }
        let apps_mode = self.transition.panel == Panel::Apps;
        let browse_mode = apps_mode && self.query.is_empty();
        let results = self.filtered_apps();
        let count = results.len();
        self.selected = self.selected.min(count.saturating_sub(1));

        let width = (if apps_mode {
            spotlight_layout::APP_WIDTH
        } else {
            spotlight_layout::SEARCH_WIDTH
        })
        .min(viewport[0] - 40.0);

        let grid = GridLayout::new(width, count);
        let best = results.first().is_some_and(|a| {
            !self.query.is_empty()
                && a.name
                    .to_lowercase()
                    .starts_with(&self.query.to_lowercase())
        });
        let search = SearchLayout::apps(width, count, best, false, apps_mode);
        let list_top = if browse_mode {
            spotlight_layout::LIST_TOP
        } else {
            search.list_top
        };
        let empty = !apps_mode && self.query.is_empty();
        let content_height = if browse_mode {
            grid.content_height()
        } else {
            search.content_height
        };
        let target_height = if empty {
            spotlight_layout::FIELD_HEIGHT
        } else if count == 0 {
            list_top + 56.0
        } else if browse_mode {
            grid.panel_height()
        } else {
            search.panel_height()
        }
        .min(viewport[1] - 132.0);
        let list_height = (target_height - list_top).max(0.0);
        self.spot_scroll = self
            .spot_scroll
            .clamp(0.0, (content_height - list_height).max(0.0));

        if self.spot_initial_layout {
            self.spot_motion.height = if apps_mode {
                target_height
            } else {
                spotlight_layout::FIELD_HEIGHT
            };
            self.spot_motion.scroll = 0.0;
            self.spot_initial_layout = false;
        }
        let _ = self
            .spot_motion
            .step(target_height, self.spot_scroll, dt, self.reduced);

        let h = self.spot_motion.height;
        let bx = (viewport[0] - width) * 0.5;
        let by = (viewport[1] * 0.24)
            .min(viewport[1] - target_height - 96.0)
            .max(46.0);
        let scale = panel_state.scale;
        let fade = panel_state.fade;
        let ax = bx + width * 0.5;
        let ay = by + spotlight_layout::FIELD_HEIGHT * 0.5;
        let px_x = ax + (bx - ax) * scale;
        let px_y = ay + (by - ay) * scale;
        let pw = width * scale;
        let ph = h * scale;
        let panel_bounds = rect(px_x, px_y, pw, ph);

        let dark = self.settings.dark;
        let fg = if dark {
            rgba(color_with_alpha(0xffffff, fade * 0.96))
        } else {
            rgba(color_with_alpha(0x1d1d1f, fade * 0.96))
        };
        let muted = if dark {
            rgba(color_with_alpha(0xffffff, fade * 0.56))
        } else {
            rgba(color_with_alpha(0x1d1d1f, fade * 0.56))
        };
        let search_icon =
            self.images
                .symbol("magnifyingglass", if dark { 0xffffff } else { 0x1d1d1f }, 36);

        let mut panel_div = div()
            .id("spotlight-panel")
            .absolute()
            .left(px(px_x))
            .top(px(px_y))
            .w(px(pw))
            .h(px(ph))
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let dy = match ev.delta {
                    ScrollDelta::Pixels(p) => f32::from(p.y),
                    ScrollDelta::Lines(l) => l.y * 36.0,
                };
                this.spot_scroll = (this.spot_scroll - dy).max(0.0);
                cx.notify();
            }))
            // Search field row
            .child(
                div()
                    .w_full()
                    .h(px(spotlight_layout::FIELD_HEIGHT * scale))
                    .px(px(18.0 * scale))
                    .flex()
                    .items_center()
                    .gap(px(12.0 * scale))
                    .children(
                        search_icon.map(|ic| img(ic).w(px(20.0 * scale)).h(px(20.0 * scale))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(20.0 * scale))
                            .text_color(if self.query.is_empty() { muted } else { fg })
                            .child(if self.query.is_empty() {
                                if apps_mode {
                                    "搜索应用程序…".to_owned()
                                } else {
                                    "Spotlight 搜索（直接输入关键字）".to_owned()
                                }
                            } else {
                                format!("{}|", self.query)
                            }),
                    )
                    .when(!self.query.is_empty(), |el| {
                        el.child(
                            div()
                                .id("spot-clear")
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(10.0))
                                .bg(rgba(if dark { 0xffffff22 } else { 0x00000014 }))
                                .text_size(px(12.0))
                                .text_color(muted)
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.query.clear();
                                        this.selected = 0;
                                        this.spot_scroll = 0.0;
                                        cx.notify();
                                    }),
                                )
                                .child("清除"),
                        )
                    }),
            );

        // Category pills bar in Applications browse mode
        if apps_mode {
            let mut cats = div()
                .w_full()
                .h(px(spotlight_layout::CATEGORY_HEIGHT * scale))
                .px(px(14.0 * scale))
                .border_t_1()
                .border_color(rgba(if dark { 0xffffff18 } else { 0x00000012 }))
                .flex()
                .items_center()
                .gap(px(6.0 * scale))
                .child(category_pill(
                    "cat-all",
                    "全部",
                    self.spot_category.is_none(),
                    dark,
                    scale,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.spot_category = None;
                        this.selected = 0;
                        this.spot_scroll = 0.0;
                        cx.notify();
                    }),
                ));
            for cat in AppCategory::ALL {
                let selected = self.spot_category == Some(cat);
                cats = cats.child(category_pill(
                    SharedString::from(format!("cat-{}", cat.index())),
                    cat.label(),
                    selected,
                    dark,
                    scale,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.spot_category = Some(cat);
                        this.selected = 0;
                        this.spot_scroll = 0.0;
                        cx.notify();
                    }),
                ));
            }
            panel_div = panel_div.child(cats);
        }

        // Content list or 7-column Applications grid
        if !empty {
            let mut body = div()
                .relative()
                .w_full()
                .flex_1()
                .overflow_hidden()
                .border_t_1()
                .border_color(rgba(if dark { 0xffffff18 } else { 0x00000012 }));

            if count == 0 {
                body = body.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(14.0 * scale))
                        .text_color(muted)
                        .child("未找到匹配的应用程序"),
                );
            } else if browse_mode {
                let scroll = self.spot_motion.scroll;
                for (index, app) in results.iter().enumerate() {
                    let cell = grid.cell(index);
                    let cy = cell.y - scroll;
                    if cy + cell.height < -8.0 || cy > list_height + 8.0 {
                        continue;
                    }
                    let icon = self.images.app_icon(app);
                    let is_selected = index == self.selected;
                    let app_clone = app.clone();
                    let label = short_name(&app.name, 9);
                    body = body.child(
                        div()
                            .id(SharedString::from(format!("app-cell-{index}")))
                            .absolute()
                            .left(px(cell.x * scale))
                            .top(px(cy * scale))
                            .w(px(cell.width * scale))
                            .h(px(cell.height * scale))
                            .rounded(px(12.0 * scale))
                            .when(is_selected, |el| {
                                el.bg(rgba(if dark { 0xffffff24 } else { 0x0a85ff26 }))
                            })
                            .hover(move |s| {
                                s.bg(rgba(if dark { 0xffffff18 } else { 0x00000010 }))
                            })
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0 * scale))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.launch_app(&app_clone, cx);
                                    cx.notify();
                                }),
                            )
                            .child(match icon {
                                Some(ic) => img(ic)
                                    .w(px(54.0 * scale))
                                    .h(px(54.0 * scale))
                                    .into_any_element(),
                                None => fallback_badge(&app.name, 52.0 * scale),
                            })
                            .child(
                                div()
                                    .text_size(px(11.5 * scale))
                                    .text_color(fg)
                                    .child(label),
                            ),
                    );
                }
            } else {
                let scroll = self.spot_motion.scroll;
                for (index, app) in results.iter().take(24).enumerate() {
                    let row_y = 8.0 + index as f32 * 44.0 - scroll;
                    if row_y + 44.0 < 0.0 || row_y > list_height + 4.0 {
                        continue;
                    }
                    let icon = self.images.app_icon(app);
                    let is_selected = index == self.selected;
                    let app_clone = app.clone();
                    let name = app.name.clone();
                    let desc = short_name(&app.description, 44);
                    body = body.child(
                        div()
                            .id(SharedString::from(format!("spot-row-{index}")))
                            .absolute()
                            .left(px(10.0 * scale))
                            .top(px(row_y * scale))
                            .w(px((width - 20.0) * scale))
                            .h(px(40.0 * scale))
                            .px(px(10.0 * scale))
                            .rounded(px(10.0 * scale))
                            .when(is_selected, |el| el.bg(rgba(0x0a85ffcc)))
                            .hover(move |s| {
                                s.bg(rgba(if dark { 0xffffff18 } else { 0x00000010 }))
                            })
                            .flex()
                            .items_center()
                            .gap(px(10.0 * scale))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.launch_app(&app_clone, cx);
                                    cx.notify();
                                }),
                            )
                            .child(match icon {
                                Some(ic) => img(ic)
                                    .w(px(26.0 * scale))
                                    .h(px(26.0 * scale))
                                    .into_any_element(),
                                None => fallback_badge(&app.name, 26.0 * scale),
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(13.5 * scale))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if is_selected { rgb(0xffffff).into() } else { fg })
                                            .child(name),
                                    )
                                    .when(!desc.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .text_size(px(11.0 * scale))
                                                .text_color(if is_selected {
                                                    rgba(0xffffffcc)
                                                } else {
                                                    muted
                                                })
                                                .child(desc),
                                        )
                                    }),
                            ),
                    );
                }
            }
            panel_div = panel_div.child(body);
        }

        (
            Some((panel_bounds, 22.0 * scale, fade)),
            Some(panel_div.into_any_element()),
        )
    }
}

impl Render for WacOSShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.logged_gpu {
            let specs = window.gpu_specs();
            let comp = cx.compositor_name();
            eprintln!("WacOS GPUI started: compositor={comp} gpu={specs:?}");
            if let Some(s) = &specs {
                self.gpu_summary = format!("{} · {}", s.driver_name, s.device_name);
            }
            self.logged_gpu = true;
        }
        if let Some(limit) = self.quit_after
            && self.started.elapsed() >= limit
        {
            cx.quit();
        }

        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().clamp(0.0, 0.05);
        self.last_frame = now;
        self.sync_shared_settings();
        self.images.set_theme(self.settings.theme());

        let vp = window.viewport_size();
        let viewport = [f32::from(vp.width).max(320.0), f32::from(vp.height).max(240.0)];

        let entries = self.dock_entries();
        let (dock_layout, hovered_dock) = self.compute_dock_layout(viewport, &entries, dt);
        self.dock_hover_zone = Some([
            dock_layout.plate.x - 16.0,
            dock_layout.plate.x + dock_layout.plate.width + 16.0,
            dock_layout.plate.y - 42.0,
            viewport[1],
        ]);

        // Request animation frames only while an animation is actively in flight.
        let panel_state = self.transition.sample(self.reduced);
        if self.hosted {
            let raised = self.open_menu.is_some() || self.transition.animation.is_visible();
            if raised != self.panel_raised {
                self.panel_raised = raised;
                window.set_window_title(if raised { "AIOS · Menu" } else { "AIOS" });
            }
        }
        let bounce_active = self.bounce.as_ref().is_some_and(|(_, at)| {
            at.elapsed().as_secs_f64() * 1000.0 < 620.0 && !self.reduced
        });
        if !bounce_active {
            self.bounce = None;
        }
        self.attention_bounces
            .retain(|_, at| !self.reduced && at.elapsed().as_secs_f64() * 1000.0 < 1860.0);
        let attention_active = !self.attention_bounces.is_empty();
        let press_active = !self.reduced
            && self
                .card_presses
                .values()
                .any(|p| p.down || p.at.elapsed().as_secs_f32() < 0.6);

        let animating = (self.mag_amount > 0.001 && self.mag_amount < 0.999)
            || !panel_state.done
            || bounce_active
            || attention_active
            || press_active;
        if animating {
            window.request_animation_frame();
        }

        // Build Dock icon paint descriptors (reusing wacos_core::dock_layout geometry).
        let mut dock_icons = Vec::with_capacity(entries.len());
        let mut dock_badges = Vec::new();
        let mut dock_separator = None;
        for (idx, (entry, geom)) in entries.iter().zip(&dock_layout.items).enumerate() {
            if let Some(sep) = dock_layout.separator(idx) {
                dock_separator = Some(rect(sep.x, sep.y, sep.width, sep.height));
                continue;
            }
            let key = entry.key();
            let bounce_y = if let Some(at) = self.attention_bounces.get(&key) {
                motion::dock_bounce(
                    at.elapsed().as_secs_f64() * 1000.0,
                    dock_layout.tile,
                    Bounce::Attention,
                    self.reduced,
                )
            } else {
                self.bounce
                    .as_ref()
                    .filter(|(k, _)| *k == key)
                    .map(|(_, at)| {
                        motion::dock_bounce(
                            at.elapsed().as_secs_f64() * 1000.0,
                            dock_layout.tile,
                            Bounce::Nudge,
                            self.reduced,
                        )
                    })
                    .unwrap_or(0.0)
            };
            let art = geom.art_bounds(true, bounce_y);
            if let Some(&count) = self.attention_badges.get(&key)
                && count > 0
            {
                dock_badges.push(DockBadgeOverlay {
                    right_x: art.x + art.width,
                    top_y: art.y,
                    count,
                });
            }
            let image = match entry {
                DockEntry::App { app, .. } => self.images.app_icon(app),
                DockEntry::Apps => self.images.special_icon("Launchpad"),
                DockEntry::Downloads => self.images.special_icon("folder downloads"),
                DockEntry::Trash => self.images.special_icon("trashempty@2x"),
                DockEntry::Separator => None,
            };
            let is_running = matches!(entry, DockEntry::App { running: true, .. });
            let indicator = if is_running {
                dock_layout
                    .indicator(idx, false)
                    .map(|ind| (ind.x, ind.y, ind.radius))
            } else {
                None
            };
            dock_icons.push(PaintedDockIcon {
                bounds: rect(art.x, art.y, art.width, art.height),
                image,
                indicator,
            });
        }

        let dock_tooltip = hovered_dock.and_then(|idx| {
            let entry = entries.get(idx)?;
            let label = entry.label();
            if label.is_empty() {
                return None;
            }
            let geom = dock_layout.items.get(idx)?;
            let tw = (label.chars().count() as f32 * 10.5 + 24.0).clamp(58.0, 220.0);
            let th = 26.0;
            let tx = (geom.center_x - tw * 0.5).clamp(8.0, viewport[0] - tw - 8.0);
            let ty = (geom.baseline - geom.draw_size - th - 12.0).max(38.0);
            Some((rect(tx, ty, tw, th), label))
        });

        let (menubar_el, menu_dropdown) = self.build_menubar(viewport, cx);
        let (control_cards, controls_el) = if self.transition.panel == Panel::Controls {
            self.build_controls(viewport, panel_state, cx)
        } else {
            (Vec::new(), None)
        };
        let (spotlight_panel, spotlight_el) =
            if matches!(self.transition.panel, Panel::Spotlight | Panel::Apps) {
                self.build_spotlight(viewport, panel_state, dt, cx)
            } else {
                (None, None)
            };

        let wallpaper = self.images.wallpaper(self.settings.dark);
        let dark = self.settings.dark;
        let canvas_data = PaintedCanvasData {
            dark,
            wallpaper,
            wallpaper_size: self.images.wallpaper_size,
            menubar_h: menubar_height(&self.settings),
            dock_plate: Some((
                rect(
                    dock_layout.plate.x,
                    dock_layout.plate.y,
                    dock_layout.plate.width,
                    dock_layout.plate.height,
                ),
                dock_layout.radius,
            )),
            dock_separator,
            dock_icons,
            dock_tooltip: dock_tooltip.clone(),
            control_cards,
            spotlight_panel,
            menu_dropdown,
        };

        let entries_click = entries;
        let dock_layout_click = dock_layout;
        let control_origin = self.control_panel_origin(viewport);
        let status_msg = self.status.as_ref().map(|(s, _)| s.clone());

        let mut root = div()
            .id("wacos-gpui-root")
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(self.font_family)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let p = [f32::from(ev.position.x), f32::from(ev.position.y)];
                this.pointer = Some(p);
                let mut needs_repaint = false;
                if let Some(slider) = this.dragging_slider {
                    let track_left = control_origin[0] + 44.0;
                    let track_w = PANEL_WIDTH - 88.0;
                    this.update_slider_from_pointer(
                        slider,
                        p[0],
                        track_left,
                        track_w,
                    );
                    needs_repaint = true;
                }
                let over_dock = this.dock_hover_zone.is_some_and(|z| {
                    p[0] >= z[0] && p[0] <= z[1] && p[1] >= z[2] && p[1] <= z[3]
                });
                if over_dock || this.was_over_dock || this.mag_amount > 0.001 {
                    this.was_over_dock = over_dock;
                    needs_repaint = true;
                }
                if needs_repaint {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.release_all_presses();
                    if let Some(slider) = this.dragging_slider.take() {
                        this.commit_slider(slider);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let p = [f32::from(ev.position.x), f32::from(ev.position.y)];
                    // Hit-test Dock items first
                    let plate = dock_layout_click.plate;
                    if p[0] >= plate.x - 8.0
                        && p[0] <= plate.x + plate.width + 8.0
                        && p[1] >= plate.y - 40.0
                    {
                        if let Some((entry, _)) = entries_click
                            .iter()
                            .zip(&dock_layout_click.items)
                            .find(|(e, g)| {
                                e.kind() != ItemKind::Separator
                                    && (p[0] - g.center_x).abs() <= g.slot_width * 0.5
                                    && p[1] >= g.baseline - g.draw_size - 8.0
                            })
                        {
                            this.activate_dock_entry(entry, cx);
                            cx.notify();
                            return;
                        }
                    }
                    // Clicking empty desktop dismisses open menus / panels
                    this.open_menu = None;
                    this.control_detail = None;
                    this.control_edit.close();
                    if this.transition.animation.is_visible() {
                        this.transition.set_visible(false, this.reduced);
                    }
                    cx.notify();
                }),
            )
            // Layer 1: Skia Canvas (wallpaper + real Liquid Glass surfaces + Dock icons)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        paint_scene(bounds, &canvas_data, window);
                    },
                )
                .absolute()
                .size_full(),
            );

        // Layer 2: Dock unread notification badges (#ff3b30) + Controls / Spotlight / Menubar
        for badge in dock_badges {
            let label = if badge.count > 99 {
                "99+".to_owned()
            } else {
                badge.count.to_string()
            };
            let bw = if label.len() <= 1 {
                20.0
            } else if label.len() == 2 {
                24.0
            } else {
                30.0
            };
            root = root.child(
                div()
                    .absolute()
                    .left(px(badge.right_x - bw * 0.72))
                    .top(px(badge.top_y - 4.0))
                    .w(px(bw))
                    .h(px(20.0))
                    .rounded(px(10.0))
                    .bg(rgb(0xff3b30))
                    .border_1()
                    .border_color(rgba(0xffffff66))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0xffffff))
                    .child(label),
            );
        }
        if let Some(el) = controls_el {
            root = root.child(el);
        }
        if let Some(el) = spotlight_el {
            root = root.child(el);
        }
        if let Some((tb, label)) = dock_tooltip {
            root = root.child(
                div()
                    .absolute()
                    .left(tb.origin.x)
                    .top(tb.origin.y)
                    .w(tb.size.width)
                    .h(tb.size.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(if dark { rgb(0xffffff) } else { rgb(0x1d1d1f) })
                    .child(label),
            );
        }
        root = root.child(menubar_el);

        if let Some(msg) = status_msg {
            root = root.child(
                div()
                    .absolute()
                    .left(px(16.0))
                    .top(px(menubar_height(&self.settings) + 12.0))
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded(px(10.0))
                    .bg(rgba(0x141824cc))
                    .border_1()
                    .border_color(rgba(0xffffff2e))
                    .text_size(px(12.0))
                    .text_color(rgb(0xffffff))
                    .child(msg),
            );
        }

        root
    }
}

fn paint_scene(bounds: Bounds<Pixels>, data: &PaintedCanvasData, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);

    // 1. Cover-fitted Tahoe wallpaper (or fallback gradient)
    if let Some(wp) = &data.wallpaper {
        let [iw, ih] = data.wallpaper_size;
        let scale = (w / iw.max(1.0)).max(h / ih.max(1.0));
        let dw = iw * scale;
        let dh = ih * scale;
        let img_bounds = rect((w - dw) * 0.5, (h - dh) * 0.5, dw, dh);
        let _ = window.paint_image(bounds, img_bounds, px(0.0).into(), wp.clone(), 0, false);
    } else {
        window.paint_quad(fill(
            bounds,
            if data.dark { rgb(0x121b42) } else { rgb(0x6ea8e5) },
        ));
    }

    // 2. Subtle top menu bar scrim
    window.paint_quad(fill(
        rect(0.0, 0.0, w, data.menubar_h),
        rgba(if data.dark { 0x00000028 } else { 0xffffff22 }),
    ));

    // 3. Liquid Glass Dock plate, separator, icons, running dots, and hover tooltip
    if let Some((plate, radius)) = data.dock_plate {
        paint_glass_surface(window, plate, radius, 1.0, data.dark, GlassPreset::Dock);
    }
    if let Some(sep) = data.dock_separator {
        window.paint_quad(fill(
            sep,
            rgba(if data.dark { 0xffffff3c } else { 0x00000030 }),
        ));
    }
    for icon in &data.dock_icons {
        if let Some(img_data) = &icon.image {
            let _ = window.paint_image(
                icon.bounds,
                icon.bounds,
                px(0.0).into(),
                img_data.clone(),
                0,
                false,
            );
        } else {
            let r = f32::from(icon.bounds.size.width) * 0.24;
            window.paint_quad(quad(
                icon.bounds,
                px(r),
                rgb(0x5e72d2),
                px(1.0),
                rgba(0xffffff44),
                BorderStyle::Solid,
            ));
        }
        if let Some((ix, iy, ir)) = icon.indicator {
            let d = (ir * 2.2).max(4.0);
            window.paint_quad(
                fill(
                    rect(ix - d * 0.5, iy - d * 0.5, d, d),
                    rgba(if data.dark { 0xffffffdc } else { 0x1d1d1fcc }),
                )
                .corner_radii(px(d * 0.5)),
            );
        }
    }
    if let Some((tb, _)) = &data.dock_tooltip {
        paint_glass_surface(window, *tb, 8.0, 1.0, data.dark, GlassPreset::Tooltip);
    }

    // 4. Control Center Liquid Glass capsules
    for &(card, radius, opacity) in &data.control_cards {
        paint_glass_surface(window, card, radius, opacity, data.dark, GlassPreset::Controls);
    }

    // 5. Spotlight / Applications Liquid Glass panel
    if let Some((panel, radius, opacity)) = data.spotlight_panel {
        paint_glass_surface(
            window,
            panel,
            radius,
            opacity,
            data.dark,
            GlassPreset::Spotlight,
        );
    }

    // 6. Top menu dropdown glass surface
    if let Some(dd) = data.menu_dropdown {
        paint_glass_surface(window, dd, 12.0, 1.0, data.dark, GlassPreset::Tooltip);
    }
}

fn menu_label(title: &'static str, hover_bg: gpui::Rgba) -> impl IntoElement {
    div()
        .px(px(10.0))
        .h(px(26.0))
        .rounded(px(8.0))
        .flex()
        .items_center()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(title)
}

fn dropdown_item(
    id: &'static str,
    label: &'static str,
    dark: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .cursor_pointer()
        .hover(move |s| s.bg(rgba(if dark { 0x0a85ffd8 } else { 0x0a85ffc8 })).text_color(rgb(0xffffff)))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label)
}

pub(crate) fn media_btn(
    id: &'static str,
    icon: Option<Arc<RenderImage>>,
    scale: f32,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(30.0 * scale))
        .h(px(30.0 * scale))
        .rounded(px(15.0 * scale))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0xffffff24)))
        .on_mouse_down(MouseButton::Left, on_click)
        .children(icon.map(|ic| img(ic).w(px(15.0 * scale)).h(px(15.0 * scale))))
}

fn category_pill(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    selected: bool,
    dark: bool,
    scale: f32,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(10.0 * scale))
        .py(px(4.0 * scale))
        .rounded(px(12.0 * scale))
        .bg(rgba(if selected {
            0x0a85ffe6
        } else if dark {
            0xffffff18
        } else {
            0x00000010
        }))
        .text_size(px(11.5 * scale))
        .text_color(if selected || dark {
            rgb(0xffffff)
        } else {
            rgb(0x1d1d1f)
        })
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label)
}

fn fallback_badge(name: &str, sz: f32) -> AnyElement {
    let ch = name.chars().next().unwrap_or('?').to_string();
    div()
        .w(px(sz))
        .h(px(sz))
        .rounded(px(sz * 0.24))
        .bg(rgb(0x5e72d2))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(sz * 0.45))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xffffff))
        .child(ch)
        .into_any_element()
}

pub(crate) fn color_with_alpha(rgb_hex: u32, alpha: f32) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    (rgb_hex << 8) | a
}

fn system_status_changed(old: &SystemStatus, new: &SystemStatus) -> bool {
    old.wifi != new.wifi
        || old.wifi_name != new.wifi_name
        || old.bluetooth != new.bluetooth
        || old.muted != new.muted
        || old.unavailable != new.unavailable
        || match (old.volume, new.volume) {
            (Some(a), Some(b)) => (a - b).abs() > 0.005,
            (None, None) => false,
            _ => true,
        }
}
