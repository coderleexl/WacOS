//! Native Finder windows. Geometry follows the Rust Finder's pasta/base/desenho
//! modules; file I/O is exclusively delegated to finder_model workers.
use super::finder_content::{ContentAction, ContentStyle, FinderContent};
use super::finder_context_menu::{
    ContextAction, ContextActionKind as ContextKind, ContextCapabilities, ContextOutcome,
    FinderContextMenu, MenuPaint, MenuPaintPass, MenuStyle,
};
use super::finder_navigation_ui::{GoToOutcome, GoToSheet};
use super::native_capture::NativeCapture;
use super::native_surface::NativeSurface;
use super::scroll_glass::{RoundedClip, SceneStyle};
use super::settings_window::average_color;
use super::*;
use gio::prelude::*;
use std::sync::Weak;
use wacos_linux_preview::finder_model::{
    self as model, Browser, FileAction, Operation, SortKey, ViewMode,
};
use wacos_linux_preview::finder_undo::UndoHistory;
use wacos_linux_preview::theme::{self, Theme};

#[derive(Default, Clone, PartialEq, Eq)]
struct Clipboard {
    sources: Vec<String>,
    cut: bool,
}
struct PendingPaste {
    window: u64,
    requested: Instant,
    clipboard: Clipboard,
    destination: String,
}
impl PendingPaste {
    fn validate(&self, location: &str, clipboard: &Clipboard) -> Result<(), &'static str> {
        if location != self.destination {
            Err("目标文件夹已更改，请重新粘贴")
        } else if *clipboard != self.clipboard {
            Err("剪贴板已更改，请重新粘贴")
        } else {
            Ok(())
        }
    }
}
struct SideItem {
    label: String,
    symbol: &'static str,
    uri: Option<String>,
    header: bool,
}
struct EditSheet {
    uri: String,
    directory: bool,
    text: String,
    focus: bool,
    rect: Option<Rect>,
}
struct AfterReload {
    tab: u64,
    location: String,
    uris: Vec<String>,
    rename: bool,
}
struct FadingMenu {
    menu: FinderContextMenu,
    caps: ContextCapabilities,
    style: MenuStyle,
}
struct FinderWindow {
    id: u64,
    open: bool,
    focus: bool,
    clear_input_focus: bool,
    position: Option<egui::Pos2>,
    size: egui::Vec2,
    browser: Browser,
    content: FinderContent,
    surface: Arc<Mutex<NativeSurface>>,
    dark: bool,
    average: [f32; 3],
    sidebar: Vec<SideItem>,
    side_width: f32,
    side_scroll: f32,
    mounts: Option<Receiver<Vec<SideItem>>>,
    side_manual: bool,
    search_open: bool,
    search_focus: bool,
    pathbar: bool,
    icon_size: f32,
    list_large: bool,
    sheet: Option<EditSheet>,
    go_to: Option<GoToSheet>,
    context_menu: Option<FinderContextMenu>,
    context_fades: Vec<FadingMenu>,
    preview: Option<super::finder_preview::QuickLook>,
    operation: Option<Operation>,
    moving_sources: Option<Vec<String>>,
    paste_requested: bool,
    select_after: Option<AfterReload>,
    operation_origin: Option<(u64, String)>,
    pending_action: Option<FileAction>,
    undo: UndoHistory,
    creating_folder: bool,
    rename_after: Option<String>,
    message: String,
    launch: Option<Receiver<Result<(), String>>>,
    capture: NativeCapture,
}
/// Deferred callbacks own this shared state; the root only registers native
/// windows and handles shared application effects. No GL calls occur on workers.
pub(super) struct FinderManager {
    state: Arc<Mutex<FinderState>>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct FinderAppearance {
    theme: Theme,
    dark: bool,
    wallpaper_dark: bool,
    accent: Color32,
    tint_windows: bool,
    reduce_transparency: bool,
    reduce_motion: bool,
    text_highlight: u8,
}
impl FinderAppearance {
    fn read(settings: &Settings) -> Self {
        let theme = settings.theme();
        let dark = settings.dark && theme.supports_dark();
        Self {
            theme,
            dark,
            wallpaper_dark: settings.dark,
            accent: rgba(super::settings_window::settings_accent(settings, dark)),
            tint_windows: settings.enabled("tingir_janelas", true),
            reduce_transparency: settings.enabled("reduzir_transparencia", false),
            reduce_motion: settings.enabled("reduzir_movimento", false),
            text_highlight: settings.value("realce_texto", "0").parse().unwrap_or(0),
        }
    }
}
struct FinderPainter {
    appearance: FinderAppearance,
    symbols: HashMap<String, egui::ImageSource<'static>>,
    window_effects: super::window_effects::WindowEffects,
}
struct FinderState {
    ctx: egui::Context,
    painter: FinderPainter,
    capture_dir: Option<PathBuf>,
    status: Option<String>,
    gl: Arc<eframe::glow::Context>,
    image: Arc<image::RgbaImage>,
    windows: Vec<FinderWindow>,
    resources: Vec<Weak<Mutex<NativeSurface>>>,
    next_id: u64,
    clipboard: Clipboard,
    pending_paste: Option<PendingPaste>,
}
impl FinderManager {
    pub(super) fn new(
        gl: Arc<eframe::glow::Context>,
        image: Arc<image::RgbaImage>,
        ctx: egui::Context,
        settings: &Settings,
        window_effects: super::window_effects::WindowEffects,
    ) -> Self {
        Self {
            state: Arc::new(Mutex::new(FinderState {
                ctx,
                painter: FinderPainter {
                    appearance: FinderAppearance::read(settings),
                    symbols: HashMap::new(),
                    window_effects,
                },
                capture_dir: None,
                status: None,
                gl,
                image,
                windows: Vec::new(),
                resources: Vec::new(),
                next_id: 1,
                clipboard: Clipboard::default(),
                pending_paste: None,
            })),
        }
    }
    /// Called only by eframe with the GL context current.
    pub(super) fn destroy_all(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.destroy_all();
        }
    }
}
fn finder_viewport(id: u64) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("wacos-finder", id))
}
impl FinderState {
    fn open(&mut self, location: Option<&str>, new_window: bool, dark: bool) {
        if !new_window {
            if let Some(window) = self.windows.iter_mut().rev().find(|w| w.open) {
                if let Some(location) = location {
                    // Requests from the root Dock can reach this child even
                    // while its own GoTo/rename UI holds modal input. Discard
                    // that old location's transient editors before reuse.
                    window.sheet = None;
                    window.go_to = None;
                    window.context_menu = None;
                    window.context_fades.clear();
                    window.preview = None;
                    window.rename_after = None;
                    window.select_after = None;
                    window.search_open = false;
                    window.search_focus = false;
                    window.clear_input_focus = true;
                    window.browser.navigate(location);
                }
                window.focus = true;
                self.ctx.request_repaint_of(finder_viewport(window.id));
                return;
            }
        }
        let uri = location
            .map(model::normalize_uri)
            .unwrap_or_else(|| model::uri_for_path(gio::glib::home_dir()));
        let surface = NativeSurface::new(Arc::clone(&self.gl), Arc::clone(&self.image));
        self.resources.push(Arc::downgrade(&surface));
        self.windows.push(FinderWindow {
            id: self.next_id,
            open: true,
            focus: true,
            clear_input_focus: false,
            position: None,
            size: vec2(1060.0, 680.0),
            browser: Browser::new(uri),
            content: FinderContent::default(),
            surface,
            dark,
            average: average_color(&self.image),
            sidebar: sidebar_items(),
            side_width: 210.0,
            side_scroll: 0.0,
            side_manual: false,
            search_open: false,
            search_focus: false,
            mounts: Some(load_mounts()),
            pathbar: false,
            icon_size: 64.0,
            list_large: true,
            sheet: None,
            go_to: None,
            context_menu: None,
            context_fades: Vec::new(),
            preview: None,
            operation: None,
            moving_sources: None,
            paste_requested: false,
            select_after: None,
            operation_origin: None,
            pending_action: None,
            undo: UndoHistory::default(),
            creating_folder: false,
            rename_after: None,
            message: String::new(),
            launch: None,
            capture: NativeCapture::default(),
        });
        self.next_id += 1;
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
    /// Called only by eframe with the context current.
    pub(super) fn destroy_all(&mut self) {
        for resource in &self.resources {
            if let Some(surface) = resource.upgrade() {
                if let Ok(mut surface) = surface.lock() {
                    surface.destroy();
                }
            }
        }
        self.windows.clear();
        self.resources.clear();
    }
}
impl FinderWindow {
    fn title(&self) -> String {
        display_location(&self.browser.current().location)
    }
    fn edit_rename(&mut self, uri: String) {
        if self.operation.is_some() {
            return;
        }
        let Some(entry) = self.browser.current().entries.iter().find(|e| e.uri == uri) else {
            return;
        };
        if self.content.rename_rect(&uri).is_none() {
            self.content.reveal(&uri);
            self.rename_after = Some(uri);
            return;
        }
        self.sheet = Some(EditSheet {
            text: entry.name.clone(),
            directory: entry.is_dir,
            rect: self.content.rename_rect(&uri),
            uri,
            focus: true,
        });
    }
    fn open_go_to(&mut self) {
        if self.operation.is_some() {
            self.message = "正在处理上一项操作".into();
            return;
        }
        self.go_to = Some(GoToSheet::new(&self.browser.current().location));
    }
    fn has_modal(&self) -> bool {
        self.sheet.is_some()
            || self.go_to.is_some()
            || self
                .context_menu
                .as_ref()
                .is_some_and(FinderContextMenu::is_interactive)
            || self.preview.is_some()
            || self.creating_folder
            || self.rename_after.is_some()
            || self.select_after.as_ref().is_some_and(|after| after.rename)
    }
    fn new_folder(&mut self) {
        if self.operation.is_some() {
            return;
        }
        self.creating_folder = self.operation(FileAction::CreateUniqueDirectory {
            parent_uri: self.browser.current().location.clone(),
            base_name: "新建文件夹".into(),
        });
    }
    fn operation(&mut self, action: FileAction) -> bool {
        if self.operation.is_some() {
            self.message = "正在处理上一项操作".into();
            return false;
        }
        match model::request_action(action.clone()) {
            Ok(operation) => {
                self.pending_action = Some(action);
                self.operation = Some(operation);
                self.operation_origin = Some((
                    self.browser.current().id,
                    self.browser.current().location.clone(),
                ));
                self.message = "正在处理…".into();
                true
            }
            Err(error) => {
                self.moving_sources = None;
                self.message = error;
                false
            }
        }
    }
    fn poll(&mut self, ctx: &egui::Context, clipboard: &mut Clipboard) {
        if std::mem::take(&mut self.clear_input_focus) {
            ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
        }
        let repaint = ctx.clone();
        let viewport = ctx.viewport_id();
        self.browser
            .set_waker(move || repaint.request_repaint_of(viewport));
        if let Some(receiver) = &self.mounts {
            match receiver.try_recv() {
                Ok(mounts) => {
                    self.mounts = None;
                    let index = self
                        .sidebar
                        .iter()
                        .position(|item| item.uri.as_deref() == Some("trash:///"))
                        .unwrap_or(self.sidebar.len());
                    self.sidebar.splice(index..index, mounts);
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Disconnected) => self.mounts = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let changed = self.browser.poll();
        if changed && !self.browser.current().loading {
            if let Some(after) = self.select_after.take() {
                let tab = self.browser.current();
                if tab.id == after.tab && tab.location == after.location {
                    let first = after.uris.first().cloned();
                    self.browser.set_selection(after.uris);
                    if let Some(uri) = first {
                        self.content.reveal(&uri);
                        if after.rename {
                            self.rename_after = Some(uri);
                        }
                    }
                }
            }
        }
        if let Some(result) = self.operation.as_mut().and_then(Operation::poll) {
            self.operation = None;
            let action = self.pending_action.take();
            // Source Trash Undo only selects a restored item for a one-item
            // history entry. Multi-item Undo refreshes while keeping selection.
            let select_completed = !matches!(
                &action,
                Some(FileAction::UndoTrash { originals }) if originals.len() != 1
            );
            if let Some(action) = &action {
                self.undo.record(action, &result);
            }
            let moved = self.moving_sources.take();
            let creating = std::mem::take(&mut self.creating_folder);
            let origin = self.operation_origin.take();
            let succeeded = result.error.is_none();
            if let Some(error) = result.error {
                if let Some(sheet) = &mut self.sheet {
                    sheet.focus = true;
                }
                self.message = if result.completed.is_empty() {
                    error
                } else {
                    format!("已完成 {} 项；其余未完成：{error}", result.completed.len())
                };
            } else {
                self.message = format!("已完成 {} 项", result.completed.len());
                self.sheet = None;
                ctx.memory_mut(|memory| {
                    memory.surrender_focus(egui::Id::new("finder-sheet-input"))
                });
                if moved.as_ref() == Some(&clipboard.sources) && clipboard.cut {
                    *clipboard = Clipboard::default();
                }
            }
            if let Some((tab, location)) = origin {
                if self.browser.current().id == tab && self.browser.current().location == location {
                    if creating && succeeded {
                        self.browser.set_query("");
                        self.search_open = false;
                    }
                    let current_directory = gio::File::for_uri(&location);
                    let completed_here: Vec<_> = result
                        .completed
                        .into_iter()
                        .filter(|uri| {
                            select_completed
                                && gio::File::for_uri(uri)
                                    .parent()
                                    .is_some_and(|parent| parent.equal(&current_directory))
                        })
                        .collect();
                    self.select_after = (!completed_here.is_empty()).then_some(AfterReload {
                        tab,
                        location,
                        uris: completed_here,
                        rename: creating && succeeded,
                    });
                    self.browser.reload();
                }
            }
        }
        if let Some(request) = &self.launch {
            match request.try_recv() {
                Ok(result) => {
                    self.launch = None;
                    if let Err(error) = result {
                        self.message = error;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.launch = None;
                    self.message = "打开文件未完成".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if changed {
            ctx.request_repaint();
        }
        if self.browser.is_busy()
            || self.operation.is_some()
            || self.launch.is_some()
            || self.mounts.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
    fn activate(&mut self, uri: String) {
        if let Some(index) = self
            .browser
            .current()
            .entries
            .iter()
            .position(|entry| entry.uri == uri && entry.is_dir)
        {
            if self.browser.current().view == ViewMode::Columns {
                self.browser
                    .navigate_column(self.browser.current().columns.len(), index);
            } else {
                self.browser.navigate(&uri);
            }
        } else {
            self.launch_files(vec![uri]);
        }
    }
    fn launch_files(&mut self, uris: Vec<String>) {
        let (sender, receiver) = mpsc::channel();
        self.launch = Some(receiver);
        std::thread::spawn(move || {
            let mut errors = Vec::new();
            for uri in uris {
                if let Err(error) =
                    gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>)
                {
                    errors.push(format!("{}：{error}", display_location(&uri)));
                }
            }
            let _ = sender.send(if errors.is_empty() {
                Ok(())
            } else {
                Err(errors.join("；"))
            });
        });
    }
    fn open_terminal(&mut self, directory_uri: String) {
        let (sender, receiver) = mpsc::channel();
        self.launch = Some(receiver);
        std::thread::spawn(move || {
            let result = launch_terminal(&directory_uri);
            let _ = sender.send(result);
        });
    }
    fn undo(&mut self) {
        if self.operation.is_some() {
            return;
        }
        if let Some(action) = self.undo.action() {
            if self.operation(action) {
                self.undo.submitted();
            }
        } else if let Some(reason) = self.undo.unavailable_reason() {
            self.message = reason.into();
        }
    }
    fn close_tab(&mut self) {
        if self.browser.tabs().len() == 1 {
            self.open = false;
        } else {
            self.browser.close_tab(self.browser.active_tab());
        }
    }
    fn selected(&self) -> Vec<String> {
        self.browser.current().selection.iter().cloned().collect()
    }
    fn trash(&mut self) {
        let uris = self.selected();
        if !uris.is_empty() && !self.browser.current().location.starts_with("trash:") {
            self.operation(FileAction::Trash { uris });
        }
    }
}
impl Shell {
    /// Keep the real native clipboard bridge in the root. Its destination and
    /// internal clipboard snapshot belong to the requesting child, not focus.
    pub(super) fn receive_finder_clipboard(&mut self, ctx: &egui::Context) {
        let Some(manager) = &self.finder else { return };
        let Ok(mut state) = manager.state.lock() else {
            return;
        };
        state.receive_clipboard(ctx);
    }
    pub(super) fn finder_is_open(&self) -> bool {
        self.finder.as_ref().is_some_and(|manager| {
            manager
                .state
                .lock()
                .is_ok_and(|state| state.windows.iter().any(|w| w.open))
        })
    }
    pub(super) fn open_finder(&mut self, location: Option<&str>, new_window: bool) {
        if let Some(manager) = &self.finder {
            if let Ok(mut state) = manager.state.lock() {
                if new_window || !state.windows.iter().any(|window| window.open) {
                    if let Ok(image) = wallpaper(self.settings.dark) {
                        state.image = Arc::new(image);
                    }
                }
                state.open(location, new_window, self.settings.dark);
            }
        }
        self.status.clear();
    }
    pub(super) fn show_finder_windows(&mut self, ctx: &egui::Context) {
        let Some(manager) = &self.finder else { return };
        let shared = Arc::clone(&manager.state);
        let registrations = {
            let Ok(mut state) = shared.lock() else { return };
            let appearance = FinderAppearance::read(&self.settings);
            let changed = state.painter.appearance != appearance;
            let wallpaper_changed =
                state.painter.appearance.wallpaper_dark != appearance.wallpaper_dark;
            state.painter.appearance = appearance;
            state.capture_dir.clone_from(&self.capture_dir);
            if let Some(message) = state.status.take() {
                self.status = message;
            }
            if wallpaper_changed {
                if let Ok(image) = wallpaper(appearance.wallpaper_dark) {
                    state.image = Arc::new(image);
                }
            }
            let image = Arc::clone(&state.image);
            let monitor = ctx
                .input(|i| i.viewport().monitor_size)
                .unwrap_or(vec2(1280.0, 800.0));
            let mut registrations = Vec::new();
            for (index, window) in state.windows.iter_mut().enumerate() {
                if !window.open {
                    continue;
                }
                if window.position.is_none() {
                    window.size = window
                        .size
                        .min(vec2(monitor.x.max(640.0), (monitor.y - 60.0).max(420.0)));
                    window.position = Some(pos2(
                        ((monitor.x - window.size.x) / 2.0 + index as f32 * 22.0)
                            .clamp(0.0, (monitor.x - window.size.x).max(0.0)),
                        ((monitor.y - window.size.y) / 2.0 - 20.0 + index as f32 * 22.0)
                            .clamp(0.0, (monitor.y - window.size.y).max(0.0)),
                    ));
                }
                if window.dark != appearance.wallpaper_dark {
                    window.average = average_color(&image);
                    if let Ok(mut surface) = window.surface.lock() {
                        surface.background(Arc::clone(&image));
                    }
                    window.dark = appearance.wallpaper_dark;
                }
                if changed {
                    ctx.request_repaint_of(finder_viewport(window.id));
                }
                registrations.push((window.id, window.builder()));
            }
            let retired: Vec<_> = state
                .windows
                .iter()
                .filter(|w| !w.open)
                .map(|w| Arc::clone(&w.surface))
                .collect();
            state.windows.retain(|w| w.open);
            state.resources.retain(|w| w.strong_count() > 0);
            if !retired.is_empty() {
                ctx.layer_painter(egui::LayerId::background())
                    .add(NativeSurface::dispose(ctx.content_rect(), retired));
            }
            registrations
        };
        // Always register live children on each ROOT pass. A clean child keeps
        // its window, but its UI callback and GPU work do not run with the root.
        // Release the state lock before registration (embedded fallback may run).
        for (id, builder) in registrations {
            // Context stores callbacks. A weak capture avoids a cycle through
            // FinderState.ctx, so closing the application releases its state.
            register_finder_window(ctx, id, builder, Arc::downgrade(&shared));
        }
    }
}
fn register_finder_window(
    ctx: &egui::Context,
    id: u64,
    builder: egui::ViewportBuilder,
    shared: Weak<Mutex<FinderState>>,
) {
    ctx.show_viewport_deferred(finder_viewport(id), builder, move |ctx, class| {
        if let Some(shared) = shared.upgrade() {
            if let Ok(mut state) = shared.lock() {
                state.show_child(ctx, class, id);
            }
        }
    });
}
impl FinderWindow {
    fn builder(&self) -> egui::ViewportBuilder {
        egui::ViewportBuilder::default()
            .with_title(format!("{} — Finder", self.title()))
            .with_inner_size(self.size)
            .with_min_inner_size([640.0, 420.0])
            .with_position(self.position.unwrap_or_default())
            .with_decorations(false)
            .with_transparent(true)
    }
}
impl FinderState {
    fn receive_clipboard(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending_paste else {
            return;
        };
        let text = ctx.input_mut(|input| {
            let index = input
                .events
                .iter()
                .position(|event| matches!(event, egui::Event::Paste(_)))?;
            match input.events.remove(index) {
                egui::Event::Paste(text) => Some(text),
                _ => None,
            }
        });
        let expired = pending.requested.elapsed() >= Duration::from_secs(2);
        if text.is_some() || expired {
            let pending = self.pending_paste.take().unwrap();
            if let Some(window) = self
                .windows
                .iter_mut()
                .find(|w| w.id == pending.window && w.open)
            {
                if let Some(text) = text {
                    match pending.validate(&window.browser.current().location, &self.clipboard) {
                        Ok(()) => paste_text(window, &self.clipboard, &text),
                        Err(error) => window.message = error.into(),
                    }
                } else {
                    window.message = "剪贴板为空或暂时无法读取".into();
                }
                ctx.request_repaint_of(finder_viewport(window.id));
            }
        } else {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
    fn show_child(&mut self, ctx: &egui::Context, class: egui::ViewportClass, id: u64) {
        let Self {
            windows,
            painter,
            clipboard,
            capture_dir,
            pending_paste,
            ..
        } = self;
        let Some(window) = windows.iter_mut().find(|w| w.id == id && w.open) else {
            return;
        };
        if class == egui::ViewportClass::Embedded {
            window.open = false;
            self.status = Some("当前窗口后端不支持独立 Finder 窗口".into());
            ctx.request_repaint_of(egui::ViewportId::ROOT);
            return;
        }
        let _trace = window_effects::ui_trace_span("finder_native_ui", ctx);
        let before = (window.title(), window.position, window.size);
        painter.window_effects.observe(
            ctx,
            catalog::FINDER_ID,
            format!("{} — Finder", window.title()),
        );
        let clipboard_before = clipboard.clone();
        if ctx.input(|i| i.viewport().close_requested()) {
            window.open = false;
        }
        if window.focus {
            if !painter.window_effects.restore(
                super::window_effects::WindowKey::Viewport(ctx.viewport_id()),
                None,
            ) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            window.focus = false;
        }
        if let Some(rect) = ctx.input(|i| i.viewport().inner_rect) {
            window.position = Some(rect.min);
            window.size = rect.size();
        }
        window.poll(ctx, clipboard);
        let appearance = painter.appearance;
        advance_context_before_keys(
            ctx,
            window,
            clipboard,
            MenuStyle {
                theme: appearance.theme,
                dark: appearance.dark,
                reduced_motion: false,
                work_rect: ctx.content_rect(),
            },
        );
        let mut new_windows = Vec::new();
        finder_keys(ctx, window, clipboard, &mut new_windows);
        // Only the WM's confirmed Iconic state suppresses the visual tree.
        // Keep polling, shortcuts, capture/clipboard events and restore handling
        // on their ordinary paths; an unknown state must still draw normally.
        // Explicit F12 capture still renders the requested application image.
        if ctx.input(|i| {
            i.viewport().minimized != Some(true)
                || (capture_dir.is_some() && i.key_pressed(egui::Key::F12))
        }) {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    painter.paint_finder(ui, window, clipboard, &mut new_windows)
                });
        }
        window.capture.update(
            ctx,
            capture_dir.as_ref(),
            &format!("finder-{}", window.id),
            &mut window.message,
        );
        if window.paste_requested {
            window.paste_requested = false;
            *pending_paste = Some(PendingPaste {
                window: id,
                requested: Instant::now(),
                clipboard: clipboard.clone(),
                destination: window.browser.current().location.clone(),
            });
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::RequestPaste);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        // New operations may start after poll; retain the existing bounded busy
        // timer on THIS child rather than depending on incidental root frames.
        if window.browser.is_busy()
            || window.operation.is_some()
            || window.launch.is_some()
            || window.mounts.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        if !window.open {
            painter
                .window_effects
                .forget(super::window_effects::WindowKey::Viewport(
                    ctx.viewport_id(),
                ));
        }
        if !window.open || before != (window.title(), window.position, window.size) {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        // Clipboard capabilities are shared, unlike pointer/animation state.
        // Wake siblings only after a real mutation (copy/cut/consumed cut).
        if *clipboard != clipboard_before {
            for sibling in windows.iter().filter(|w| w.open && w.id != id) {
                ctx.request_repaint_of(finder_viewport(sibling.id));
            }
        }
        for uri in new_windows {
            self.open(Some(&uri), true, appearance.wallpaper_dark);
        }
    }
}
impl FinderPainter {
    fn control_symbol(&mut self, ui: &egui::Ui, name: &str, rect: Rect, color: Color32) {
        super::control_gallery::paint_control_symbol(&mut self.symbols, ui, name, rect, color);
    }
    fn paint_finder(
        &mut self,
        ui: &mut egui::Ui,
        window: &mut FinderWindow,
        clipboard: &mut Clipboard,
        new_windows: &mut Vec<String>,
    ) {
        let canvas = ui.max_rect();
        if let Some(error) = window
            .surface
            .lock()
            .ok()
            .and_then(|surface| surface.error.clone())
        {
            window.message = format!("玻璃效果不可用：{error}");
        }
        let theme = self.appearance.theme;
        let dark = self.appearance.dark;
        let focused = ui.input(|i| i.viewport().focused.unwrap_or(true));
        let accent = self.appearance.accent;
        let ink = if dark {
            Color32::from_rgb(245, 245, 247)
        } else {
            Color32::from_rgb(28, 28, 31)
        };
        let mut background = if dark {
            [0.118, 0.118, 0.125, 1.0]
        } else {
            [1.0; 4]
        };
        if theme == Theme::Tahoe && self.appearance.tint_windows {
            background = theme::wallpaper_tinted(background, window.average, dark);
        }
        let radius = if ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
            0.0
        } else if theme == Theme::Tahoe {
            26.0
        } else {
            16.0
        };
        let toolbar = if theme == Theme::Sequoia { 53.0 } else { 52.0 };
        if !window.side_manual {
            let widest = window
                .sidebar
                .iter()
                .map(|item| {
                    ui.painter()
                        .layout_no_wrap(item.label.clone(), FontId::proportional(13.0), ink)
                        .size()
                        .x
                        + 56.0
                })
                .fold(142.0, f32::max);
            window.side_width = widest
                .max(if matches!(theme, Theme::Tahoe | Theme::GoldenGate) {
                    210.0
                } else {
                    142.0
                })
                .clamp(142.0, 220.0);
        }
        let side = window.side_width.min(canvas.width() - 320.0);
        let alt = ui.input(|i| {
            i.modifiers.alt
                && !i.modifiers.ctrl
                && !i.modifiers.shift
                && !i.modifiers.command
                && focused
        });
        let pathbar = window.pathbar || alt;
        let footer = 26.0 + if pathbar { 26.0 } else { 0.0 };
        let tabs = if window.browser.tabs().len() > 1 {
            30.0
        } else {
            0.0
        };
        let scope = if window.browser.current().query.is_empty() {
            0.0
        } else {
            30.0
        };
        let trash = if window.browser.current().location.starts_with("trash:") {
            38.0
        } else {
            0.0
        };
        let top = toolbar + tabs + scope + trash;
        let menu_style = MenuStyle {
            theme,
            dark,
            reduced_motion: false,
            work_rect: canvas,
        };
        // Right-click outside an existing popup can open a new context menu
        // even when press/release arrive in one frame. Retire the old visual
        // before disabling content, while all other modal guards still apply.
        if window
            .context_menu
            .as_ref()
            .is_some_and(|menu| menu.outside_secondary_click(ui.ctx()))
        {
            let mut menu = window.context_menu.take().unwrap();
            menu.dismiss(ui.input(|input| input.time));
            let tab = window.browser.current();
            window.context_fades.push(FadingMenu {
                menu,
                // The menu already froze its rows when first displayed.
                caps: ContextCapabilities::new(tab.view, tab.sort, tab.ascending, tab.show_hidden),
                style: menu_style,
            });
        }
        let modal = window.has_modal();
        ui.painter().rect_filled(canvas, radius, rgba(background));
        let mut base = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("finder-base")
                .max_rect(canvas),
        );
        if modal {
            base.disable();
            base.set_opacity(1.0);
        }
        let drag = base.interact(
            Rect::from_min_size(canvas.min, vec2(canvas.width(), toolbar)),
            egui::Id::new("finder-drag"),
            Sense::click_and_drag(),
        );
        if drag.drag_started() {
            base.ctx()
                .send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if super::pointer_click::title_double_clicked(&base, &drag) {
            maximize(base.ctx());
        }
        self.finder_sidebar(
            &mut base, window, side, canvas, radius, theme, dark, accent, ink,
        );
        let content_area = Rect::from_min_max(
            pos2(side, 0.0),
            pos2(canvas.right(), canvas.bottom() - footer),
        );
        let scene = if matches!(theme, Theme::Tahoe | Theme::GoldenGate) {
            NativeSurface::scene(
                &window.surface,
                canvas,
                0,
                content_area,
                SceneStyle {
                    area: content_area,
                    band: toolbar + 10.0,
                    fade: [background[0], background[1], background[2], 0.9],
                    clip: Some(RoundedClip {
                        rect: canvas,
                        radius,
                    }),
                },
            )
        } else {
            None
        };
        let result = window.content.show(
            &mut base,
            Rect::from_min_max(pos2(side, top), content_area.max),
            &mut window.browser,
            ContentStyle {
                dark,
                active: focused,
                accent,
                icon_size: window.icon_size,
                list_large: window.list_large,
                background: Some(rgba(background)),
            },
            scene,
        );
        if let Some(request) = result.context {
            window.context_menu = Some(FinderContextMenu::new(request));
        }
        if let Some(uri) = window.rename_after.take() {
            if window
                .browser
                .current()
                .entries
                .iter()
                .any(|entry| entry.uri == uri)
            {
                window.edit_rename(uri);
            }
        }
        for action in result.actions {
            match action {
                ContentAction::Activate(uri) => window.activate(uri),
                ContentAction::OpenTab(uri) => window.browser.new_tab(&uri),
                ContentAction::Rename(uri) => window.edit_rename(uri),
                ContentAction::Preview(uri) => {
                    if let Some(preview) = window
                        .preview
                        .as_mut()
                        .filter(|preview| preview.uri() == uri)
                    {
                        preview.close();
                    } else {
                        let mut preview = super::finder_preview::QuickLook::new(&uri);
                        if let Some(rect) = window.content.source_rect(&uri) {
                            preview.set_source_rect(rect);
                        }
                        window.preview = Some(preview);
                    }
                }
            }
        }
        self.finder_toolbar(
            &mut base,
            window,
            side,
            canvas,
            dark,
            ink,
            clipboard,
            new_windows,
        );
        self.finder_lights(&base, window, dark, focused);
        finder_tabs(&mut base, window, side, toolbar, ink, dark);
        if scope > 0.0 {
            let r = Rect::from_min_max(
                pos2(side, toolbar + tabs),
                pos2(canvas.right(), toolbar + tabs + scope),
            );
            base.painter().rect_filled(r, 0, rgba(background));
            text(
                &base,
                r.shrink2(vec2(14.0, 0.0)),
                &format!("搜索范围：{}", window.title()),
                12.0,
                ink,
            );
        }
        if trash > 0.0 {
            let r = Rect::from_min_max(pos2(side, top - trash), pos2(canvas.right(), top));
            base.painter().rect_filled(r, 0, rgba(background));
            text(&base, r.shrink2(vec2(14.0, 0.0)), "废纸篓", 12.0, ink);
        }
        finder_footer(&mut base, window, side, canvas, pathbar, ink, dark);
        for y in [toolbar, canvas.bottom() - footer] {
            let ppp = base.ctx().pixels_per_point();
            let y = (y * ppp).round() / ppp - 1.0 / ppp;
            base.painter().line_segment(
                [pos2(side, y), pos2(canvas.right(), y)],
                Stroke::new(
                    1.0 / ppp,
                    if dark {
                        Color32::from_white_alpha(33)
                    } else {
                        Color32::from_black_alpha(31)
                    },
                ),
            );
        }
        let resize = base
            .interact(
                Rect::from_min_max(
                    pos2(side - 3.0, toolbar),
                    pos2(side + 3.0, canvas.bottom() - footer),
                ),
                egui::Id::new("finder-side-resize"),
                Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if resize.dragged() {
            window.side_manual = true;
            window.side_width =
                (side + resize.drag_delta().x).clamp(120.0, 360.0_f32.min(canvas.width() - 320.0));
        }
        super::settings_window::settings_resize(&base, canvas);
        drop(base);
        finder_sheet(ui, window, dark, ink);
        if let Some(go_to) = &mut window.go_to {
            match go_to.show(ui, dark, accent) {
                GoToOutcome::None => {}
                GoToOutcome::Cancel => window.go_to = None,
                GoToOutcome::Navigate(target) => {
                    window.go_to = None;
                    window.message.clear();
                    window.browser.navigate(&target.directory_uri);
                    if let Some(uri) = target.select_uri {
                        // Hidden files typed explicitly must be visible and selected.
                        if gio::File::for_uri(&uri)
                            .basename()
                            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
                        {
                            window.browser.set_show_hidden(true);
                        }
                        window.select_after = Some(AfterReload {
                            tab: window.browser.current().id,
                            location: window.browser.current().location.clone(),
                            uris: vec![uri],
                            rename: false,
                        });
                    }
                }
                GoToOutcome::Terminal { directory_uri } => {
                    window.go_to = None;
                    window.open_terminal(directory_uri);
                }
            }
        }
        finder_context(ui, window, clipboard, menu_style);
        if let Some(preview) = &mut window.preview {
            let alive = preview.show(ui, dark, self.appearance.reduce_motion);
            let request = preview.take_open_request();
            if !alive {
                window.preview = None;
            }
            if let Some(uri) = request {
                window.activate(uri);
            }
        }
    }
    #[allow(clippy::too_many_arguments)] // Source layout and palette are kept explicit at the draw boundary.
    fn finder_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        window: &mut FinderWindow,
        side: f32,
        canvas: Rect,
        radius: f32,
        theme: Theme,
        dark: bool,
        accent: Color32,
        ink: Color32,
    ) {
        let floating = theme == Theme::Tahoe;
        let panel = if floating {
            Rect::from_min_max(
                pos2(8.0, 8.0),
                pos2(side.floor() - 1.0, canvas.bottom() - 8.0),
            )
        } else {
            Rect::from_min_max(canvas.min, pos2(side.floor(), canvas.bottom()))
        };
        let glass_available = window
            .surface
            .lock()
            .is_ok_and(|surface| surface.error.is_none());
        if floating && glass_available {
            let face_alpha = if self.appearance.reduce_transparency {
                0.97
            } else if dark {
                0.74
            } else {
                0.71
            };
            ui.painter().add(NativeSurface::glass(
                &window.surface,
                canvas,
                panel,
                GlassStyle {
                    radius: 19.0,
                    dark,
                    native_frost: true,
                    native_face: if dark {
                        [0.176, 0.176, 0.185, face_alpha]
                    } else {
                        [0.95, 0.95, 0.955, face_alpha]
                    },
                    tint: if dark {
                        [0.0, 0.0, 0.0, 0.10]
                    } else {
                        [1.0, 1.0, 1.0, 0.18]
                    },
                    ..Default::default()
                },
            ));
        } else {
            ui.painter().rect_filled(
                panel,
                if floating { 19.0 } else { 0.0 },
                if dark {
                    Color32::from_rgb(43, 41, 40)
                } else {
                    Color32::from_rgb(237, 237, 236)
                },
            );
        }
        let row_height = if matches!(theme, Theme::Tahoe | Theme::GoldenGate) {
            32.0
        } else {
            28.7
        };
        let header_height = if matches!(theme, Theme::Tahoe | Theme::GoldenGate) {
            19.0
        } else {
            23.5
        };
        let mut y = 47.0;
        let mut rows = Vec::new();
        for (index, item) in window.sidebar.iter().enumerate() {
            if item.header && index > 0 {
                y += 12.0;
            }
            let h = if item.header {
                header_height
            } else {
                row_height
            };
            rows.push(Rect::from_min_max(
                pos2(13.5, y + 1.2),
                pos2(side - 7.5, y + h - 1.2),
            ));
            y += h;
        }
        let max_scroll = (y + 12.0 - panel.bottom()).max(0.0);
        if ui.is_enabled() && ui.rect_contains_pointer(panel) {
            let delta = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::MouseWheel {
                            unit,
                            delta,
                            modifiers,
                        } if !modifiers.ctrl && !modifiers.command => Some(
                            delta.y
                                * match unit {
                                    egui::MouseWheelUnit::Line => 52.0,
                                    egui::MouseWheelUnit::Point => 1.0,
                                    egui::MouseWheelUnit::Page => panel.height() - 40.0,
                                },
                        ),
                        _ => None,
                    })
                    .sum::<f32>()
            });
            window.side_scroll = (window.side_scroll - delta).clamp(0.0, max_scroll);
        }
        window.side_scroll = window.side_scroll.clamp(0.0, max_scroll);
        let hit_clip = Rect::from_min_max(pos2(panel.left(), 47.0), panel.max);
        let scene = matches!(theme, Theme::Tahoe | Theme::GoldenGate)
            .then(|| {
                NativeSurface::scene(
                    &window.surface,
                    canvas,
                    1,
                    panel,
                    SceneStyle {
                        area: panel,
                        band: 51.0 - panel.top(),
                        fade: [0.0; 4],
                        clip: Some(RoundedClip {
                            rect: canvas,
                            radius,
                        }),
                    },
                )
            })
            .flatten();
        let paint_clip = scene.as_ref().map_or(hit_clip, |s| s.paint_rect);
        if let Some(scene) = &scene {
            ui.painter().add(scene.begin.clone());
        }
        let mut list = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("finder-side")
                .max_rect(paint_clip),
        );
        list.set_clip_rect(paint_clip);
        let mut navigate = None;
        for (index, (item, rect)) in window.sidebar.iter().zip(rows).enumerate() {
            let row = rect.translate(vec2(0.0, -window.side_scroll));
            if !row.intersects(paint_clip) {
                continue;
            }
            if item.header {
                text(
                    &list,
                    row.shrink2(vec2(9.0, 0.0)),
                    &item.label,
                    11.0,
                    ink.gamma_multiply(0.5),
                );
                continue;
            }
            let selected = item.uri.as_ref() == Some(&window.browser.current().location);
            if selected {
                list.painter().rect_filled(
                    row,
                    8.0,
                    if dark {
                        Color32::from_white_alpha(23)
                    } else {
                        Color32::from_black_alpha(18)
                    },
                );
            }
            let enabled = item.uri.is_some();
            let mut color = accent;
            if !enabled {
                color = color.gamma_multiply(0.35);
            }
            self.finder_side_icon(
                &list,
                item.symbol,
                Rect::from_center_size(pos2(row.left() + 17.0, row.center().y), vec2(17.0, 17.0)),
                color,
            );
            text(
                &list,
                Rect::from_min_max(pos2(row.left() + 36.0, row.top()), row.max),
                &item.label,
                13.0,
                if selected {
                    accent
                } else {
                    ink.gamma_multiply(if enabled { 1.0 } else { 0.4 })
                },
            );
            let response = list.interact(
                row.intersect(hit_clip),
                egui::Id::new(("finder-side-row", index)),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            if response.clicked() {
                navigate = item.uri.clone();
            }
            if !enabled {
                response.on_hover_text("此入口暂不可用");
            }
        }
        if let Some(scene) = scene {
            ui.painter().add(scene.end);
        }
        if let Some(uri) = navigate {
            window.browser.navigate(&uri);
        }
    }
    fn finder_side_icon(&mut self, ui: &egui::Ui, symbol: &str, rect: Rect, ink: Color32) {
        let center = rect.center();
        let stroke = Stroke::new(1.25, ink);
        let p = ui.painter();
        let line = |a, b| {
            p.line_segment([center + a, center + b], stroke);
        };
        match symbol {
            "clock" => {
                p.circle_stroke(center, 6.5, stroke);
                line(vec2(0.0, -4.0), vec2(0.0, 0.0));
                line(vec2(0.0, 0.0), vec2(3.5, 1.5));
            }
            "doc" => {
                p.add(egui::Shape::closed_line(
                    vec![
                        center + vec2(-5.0, -7.0),
                        center + vec2(1.5, -7.0),
                        center + vec2(5.0, -3.5),
                        center + vec2(5.0, 7.0),
                        center + vec2(-5.0, 7.0),
                    ],
                    stroke,
                ));
                line(vec2(1.5, -7.0), vec2(1.5, -3.5));
                line(vec2(1.5, -3.5), vec2(5.0, -3.5));
                for y in [0.0, 3.0] {
                    line(vec2(-2.5, y), vec2(2.5, y));
                }
            }
            "arrow.down.circle" => {
                p.circle_stroke(center, 6.5, stroke);
                line(vec2(0.0, -4.0), vec2(0.0, 3.5));
                line(vec2(-3.0, 0.5), vec2(0.0, 3.5));
                line(vec2(0.0, 3.5), vec2(3.0, 0.5));
            }
            "house" => {
                p.add(egui::Shape::line(
                    vec![
                        center + vec2(-7.0, -0.5),
                        center + vec2(0.0, -6.5),
                        center + vec2(7.0, -0.5),
                    ],
                    stroke,
                ));
                p.add(egui::Shape::line(
                    vec![
                        center + vec2(-5.0, -2.0),
                        center + vec2(-5.0, 6.5),
                        center + vec2(-1.5, 6.5),
                        center + vec2(-1.5, 2.0),
                        center + vec2(1.5, 2.0),
                        center + vec2(1.5, 6.5),
                        center + vec2(5.0, 6.5),
                        center + vec2(5.0, -2.0),
                    ],
                    stroke,
                ));
            }
            "film" => {
                p.rect_stroke(
                    Rect::from_center_size(center, vec2(13.0, 12.0)),
                    1.0,
                    stroke,
                    egui::StrokeKind::Middle,
                );
                for x in [-3.5, 3.5] {
                    line(vec2(x, -6.0), vec2(x, 6.0));
                }
                for x in [-5.0, 5.0] {
                    for y in [-3.5, 0.0, 3.5] {
                        p.circle_filled(center + vec2(x, y), 0.6, ink);
                    }
                }
            }
            "circle.fill" => {
                p.circle_filled(center, 5.0, ink);
            }
            "photo" => self.control_symbol(ui, "photo.fill", rect, ink),
            "externaldrive" => self.control_symbol(ui, "externaldrive.fill", rect, ink),
            _ => self.control_symbol(ui, symbol, rect, ink),
        }
    }
    fn finder_lights(&self, ui: &egui::Ui, window: &mut FinderWindow, dark: bool, focused: bool) {
        // pasta.rs::over_lights_area drives all three glyphs, including gaps.
        let hover_group = wacos_linux_preview::traffic_lights::Group::Finder {
            center_y: 26.3,
            last_center_x: 72.0,
        }
        .hovered(ui);
        let colors = [
            Color32::from_rgb(255, 95, 87),
            Color32::from_rgb(255, 189, 46),
            Color32::from_rgb(40, 201, 64),
        ];
        for (index, fill) in colors.into_iter().enumerate() {
            let center = pos2(26.0 + 23.0 * index as f32, 26.3);
            let response = ui.interact(
                Rect::from_center_size(center, vec2(16.0, 16.0)),
                egui::Id::new(("finder-light", index)),
                Sense::click(),
            );
            let fill = if focused || hover_group {
                fill
            } else if dark {
                Color32::from_gray(83)
            } else {
                Color32::from_gray(199)
            };
            ui.painter().circle_filled(center, 7.0, fill);
            ui.painter().circle_stroke(
                center,
                6.75,
                Stroke::new(0.5, Color32::from_black_alpha(35)),
            );
            if hover_group {
                let stroke = Stroke::new(1.0, Color32::from_black_alpha(150));
                match index {
                    0 => {
                        for sign in [-1.0, 1.0] {
                            ui.painter().line_segment(
                                [
                                    center + vec2(-3.0, sign * -3.0),
                                    center + vec2(3.0, sign * 3.0),
                                ],
                                stroke,
                            );
                        }
                    }
                    1 => {
                        ui.painter().line_segment(
                            [center - vec2(3.5, 0.0), center + vec2(3.5, 0.0)],
                            stroke,
                        );
                    }
                    _ => {
                        for sign in [-1.0, 1.0] {
                            ui.painter().add(egui::Shape::convex_polygon(
                                vec![
                                    center + vec2(sign * 3.5, sign * 3.5),
                                    center + vec2(-sign * 1.5, sign * 3.5),
                                    center + vec2(sign * 3.5, -sign * 1.5),
                                ],
                                Color32::from_black_alpha(150),
                                Stroke::NONE,
                            ));
                        }
                    }
                }
            }
            if response.clicked() {
                match index {
                    0 => window.open = false,
                    1 => {
                        if !self.window_effects.minimize(ui.ctx()) {
                            ui.ctx()
                                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    }
                    _ => maximize(ui.ctx()),
                }
            }
        }
    }
    #[allow(clippy::too_many_arguments)] // Source toolbar geometry plus shared window/clipboard actions.
    fn finder_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        window: &mut FinderWindow,
        side: f32,
        canvas: Rect,
        dark: bool,
        ink: Color32,
        clipboard: &mut Clipboard,
        new_windows: &mut Vec<String>,
    ) {
        let cy = 26.3;
        let nav = Rect::from_center_size(pos2(side + 44.0, cy), vec2(72.0, 36.0));
        capsule(ui, nav, dark);
        ui.painter().line_segment(
            [pos2(side + 44.0, cy - 8.0), pos2(side + 44.0, cy + 8.0)],
            Stroke::new(1.0, ink.gamma_multiply(0.1)),
        );
        for (forward, enabled, x) in [
            (
                false,
                window.browser.current().can_back() || !window.browser.current().query.is_empty(),
                side + 26.0,
            ),
            (true, window.browser.current().can_forward(), side + 62.0),
        ] {
            let r = Rect::from_center_size(pos2(x, cy), vec2(36.0, 36.0));
            tool_icon(
                ui,
                r,
                if forward { 1 } else { 0 },
                ink.gamma_multiply(if enabled { 0.78 } else { 0.18 }),
            );
            let response = ui.interact(
                r,
                egui::Id::new(("finder-nav", forward)),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            if response.clicked() {
                if forward {
                    window.browser.forward();
                } else if !window.browser.current().query.is_empty() {
                    window.browser.set_query("");
                } else {
                    window.browser.back();
                }
            }
        }
        let expanded = window.search_open || !window.browser.current().query.is_empty();
        let search_width = if expanded {
            ((canvas.width() - side) * 0.35).clamp(160.0, 307.0)
        } else {
            39.0
        };
        let search = Rect::from_min_max(
            pos2(
                canvas.right() - 10.0 - search_width,
                cy - if expanded { 18.0 } else { 19.0 },
            ),
            pos2(
                canvas.right() - 10.0,
                cy + if expanded { 18.0 } else { 19.0 },
            ),
        );
        capsule(ui, search, dark);
        self.control_symbol(
            ui,
            "magnifyingglass",
            Rect::from_center_size(pos2(search.left() + 19.0, cy), vec2(16.0, 16.0)),
            ink.gamma_multiply(0.68),
        );
        if expanded {
            let mut query = window.browser.current().query.clone();
            let field = Rect::from_min_max(
                pos2(search.left() + 33.0, search.top()),
                pos2(search.right() - 10.0, search.bottom()),
            );
            let response = ui.put(
                field,
                egui::TextEdit::singleline(&mut query)
                    .id(egui::Id::new("finder-search"))
                    .font(FontId::proportional(13.0))
                    .frame(false)
                    .margin(egui::Margin::ZERO)
                    .vertical_align(egui::Align::Center)
                    .hint_text("搜索")
                    .text_color(ink),
            );
            if window.search_focus {
                response.request_focus();
                window.search_focus = false;
            }
            if response.changed() {
                window.browser.set_query(&query);
            }
            if response.lost_focus() && query.is_empty() {
                window.search_open = false;
            }
        } else if ui
            .interact(search, egui::Id::new("finder-search-open"), Sense::click())
            .clicked()
        {
            window.search_open = true;
            window.search_focus = true;
        }
        let action = Rect::from_center_size(pos2(search.left() - 28.0, cy), vec2(40.0, 36.0));
        let tag = action.translate(vec2(-37.0, 0.0)).shrink2(vec2(3.0, 0.0));
        let share = tag.translate(vec2(-34.0, 0.0));
        capsule(ui, Rect::from_min_max(share.min, action.max), dark);
        tool_icon(ui, action, 10, ink.gamma_multiply(0.78));
        tool_icon(ui, tag, 9, ink.gamma_multiply(0.18));
        tool_icon(ui, share, 7, ink.gamma_multiply(0.18));
        ui.interact(tag, egui::Id::new("finder-tag"), Sense::hover())
            .on_hover_text("文件标签暂不可用");
        ui.interact(share, egui::Id::new("finder-share"), Sense::hover())
            .on_hover_text("分享暂不可用");
        let response = ui.interact(action, egui::Id::new("finder-actions"), Sense::click());
        egui::Popup::menu(&response).show(|ui| finder_menu(ui, window, clipboard, new_windows));
        let group = Rect::from_center_size(pos2(share.left() - 26.0, cy), vec2(36.0, 36.0));
        capsule(ui, group, dark);
        tool_icon(ui, group, 6, ink.gamma_multiply(0.78));
        let response = ui.interact(group, egui::Id::new("finder-sort"), Sense::click());
        egui::Popup::menu(&response).show(|ui| {
            ui.label("排序方式");
            for (key, label) in [
                (SortKey::Name, "名称"),
                (SortKey::Modified, "修改日期"),
                (SortKey::Size, "大小"),
                (SortKey::Kind, "种类"),
            ] {
                if ui
                    .selectable_label(window.browser.current().sort == key, label)
                    .clicked()
                {
                    window
                        .browser
                        .set_sort(key, window.browser.current().ascending);
                    ui.close();
                }
            }
            ui.separator();
            let mut ascending = window.browser.current().ascending;
            if ui.checkbox(&mut ascending, "升序").changed() {
                window
                    .browser
                    .set_sort(window.browser.current().sort, ascending);
            }
            ui.add_enabled(false, egui::Button::new("分组"))
                .on_hover_text("文件分组暂不可用");
        });
        let view = Rect::from_center_size(pos2(group.left() - 26.0, cy), vec2(36.0, 36.0));
        capsule(ui, view, dark);
        tool_icon(
            ui,
            view,
            view_icon(window.browser.current().view),
            ink.gamma_multiply(0.78),
        );
        let response = ui.interact(view, egui::Id::new("finder-views"), Sense::click());
        egui::Popup::menu(&response).show(|ui| {
            for (value, label) in [
                (ViewMode::Icons, "图标"),
                (ViewMode::List, "列表"),
                (ViewMode::Columns, "分栏"),
                (ViewMode::Gallery, "画廊"),
            ] {
                if ui
                    .selectable_label(window.browser.current().view == value, label)
                    .clicked()
                {
                    window.browser.set_view(value);
                    ui.close();
                }
            }
        });
        let title = Rect::from_min_max(
            pos2(nav.right() + 12.0, 0.0),
            pos2((view.left() - 12.0).max(nav.right() + 12.0), 52.0),
        );
        text(ui, title, &window.title(), 15.0, ink);
        let response = ui.interact(title, egui::Id::new("finder-path-title"), Sense::click());
        egui::Popup::menu(&response).show(|ui| {
            for (uri, name) in ancestors(&window.browser.current().location) {
                if ui.button(name).clicked() {
                    window.browser.navigate(&uri);
                    ui.close();
                }
            }
        });
    }
}

fn finder_keys(
    ctx: &egui::Context,
    window: &mut FinderWindow,
    clipboard: &mut Clipboard,
    new_windows: &mut Vec<String>,
) {
    let ctrl = egui::Modifiers::CTRL;
    let shift = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
    if window.has_modal() {
        return;
    }
    if key(ctx, ctrl, egui::Key::W) {
        window.close_tab();
        return;
    }
    if key(ctx, shift, egui::Key::N) {
        window.new_folder();
        return;
    }
    if key(ctx, ctrl, egui::Key::N) {
        new_windows.push(window.browser.current().location.clone());
    }
    if key(ctx, ctrl, egui::Key::T) {
        window
            .browser
            .new_tab(&window.browser.current().location.clone());
    }
    for (mods, forward) in [(shift, false), (ctrl, true)] {
        if key(ctx, mods, egui::Key::Tab) {
            let count = window.browser.tabs().len();
            let current = window.browser.active_tab();
            window.browser.activate_tab(if forward {
                (current + 1) % count
            } else {
                (current + count - 1) % count
            });
        }
    }
    if key(ctx, ctrl, egui::Key::L) || key(ctx, shift, egui::Key::G) {
        window.open_go_to();
        return;
    }
    if key(ctx, ctrl, egui::Key::F) {
        window.search_open = true;
        window.search_focus = true;
    }
    for (k, view) in [
        (egui::Key::Num1, ViewMode::Icons),
        (egui::Key::Num2, ViewMode::List),
        (egui::Key::Num3, ViewMode::Columns),
        (egui::Key::Num4, ViewMode::Gallery),
    ] {
        if key(ctx, ctrl, k) {
            window.browser.set_view(view);
        }
    }
    if key(ctx, ctrl | egui::Modifiers::ALT, egui::Key::P) {
        window.pathbar = !window.pathbar;
    }
    if key(ctx, shift, egui::Key::Period) {
        window
            .browser
            .set_show_hidden(!window.browser.current().show_hidden);
    }
    if ctx.wants_keyboard_input() {
        return;
    }
    if key(ctx, ctrl, egui::Key::Z) {
        window.undo();
        return;
    }
    if key(ctx, egui::Modifiers::NONE, egui::Key::Escape) {
        window.search_open = false;
        window.browser.set_query("");
        window.browser.clear_selection();
    }
    if key(ctx, ctrl, egui::Key::ArrowUp) || key(ctx, egui::Modifiers::ALT, egui::Key::ArrowUp) {
        window.browser.up();
    }
    if key(ctx, egui::Modifiers::ALT, egui::Key::ArrowLeft)
        || key(ctx, ctrl, egui::Key::OpenBracket)
        || key(ctx, egui::Modifiers::NONE, egui::Key::Backspace)
    {
        window.browser.back();
    }
    if key(ctx, egui::Modifiers::ALT, egui::Key::ArrowRight)
        || key(ctx, ctrl, egui::Key::CloseBracket)
    {
        window.browser.forward();
    }
    if key(ctx, egui::Modifiers::NONE, egui::Key::F5) {
        window.browser.reload();
    }
    if key(ctx, egui::Modifiers::NONE, egui::Key::F2) {
        if let Some(uri) = window.browser.current().focus.clone() {
            window.edit_rename(uri);
        }
    }
    if key(ctx, egui::Modifiers::NONE, egui::Key::Delete) || key(ctx, ctrl, egui::Key::Backspace) {
        window.trash();
    }
    if key(ctx, ctrl | egui::Modifiers::ALT, egui::Key::C) {
        copy_paths(ctx, window, clipboard);
        return;
    }
    let copy = key(ctx, ctrl, egui::Key::C)
        || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
    let cut = key(ctx, ctrl, egui::Key::X)
        || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Cut)));
    if copy || cut {
        copy_selection(ctx, window, clipboard, cut);
    }
    if key(ctx, ctrl, egui::Key::V) {
        window.paste_requested = true;
    }
    if let Some(text) = ctx.input(|i| {
        i.events.iter().find_map(|event| match event {
            egui::Event::Paste(text) => Some(text.clone()),
            _ => None,
        })
    }) {
        paste_text(window, clipboard, &text);
    }
}
fn copy_paths(ctx: &egui::Context, window: &mut FinderWindow, clipboard: &mut Clipboard) {
    let mut uris = window.selected();
    if uris.is_empty() {
        uris.push(window.browser.current().location.clone());
    }
    copy_path_uris(ctx, window, clipboard, uris);
}
fn copy_path_uris(
    ctx: &egui::Context,
    window: &mut FinderWindow,
    clipboard: &mut Clipboard,
    uris: Vec<String>,
) {
    let paths = uris
        .iter()
        .map(|uri| {
            gio::File::for_uri(uri)
                .path()
                .and_then(|path| path.to_str().map(str::to_owned))
                .unwrap_or_else(|| uri.clone())
        })
        .collect::<Vec<_>>();
    ctx.copy_text(paths.join("\n"));
    *clipboard = Clipboard::default();
    window.message = format!("已复制 {} 个路径", paths.len());
}

fn paint_menu_background(
    ui: &egui::Ui,
    surface: &Arc<Mutex<NativeSurface>>,
    canvas: Rect,
    rect: Rect,
    paint: MenuPaint,
    style: MenuStyle,
) -> bool {
    if matches!(paint.pass, MenuPaintPass::End) {
        // Always pair an accepted Begin, even if a GPU error was recorded
        // meanwhile: End restores the owning native framebuffer on all paths.
        ui.painter().add(NativeSurface::menu_end(
            surface,
            canvas,
            rect,
            paint.opacity,
        ));
        return true;
    }
    if !surface.lock().is_ok_and(|surface| surface.error.is_none()) {
        return false;
    }
    ui.painter().add(NativeSurface::menu_begin(
        surface,
        canvas,
        rect,
        GlassStyle {
            radius: paint.radius,
            dark: style.dark,
            opacity: paint.opacity,
            menu: Some(super::glass::MenuMaterial {
                face: paint.tint,
                // Windows supplies an opaque HostBackdropBrush implementation;
                // this explicit physical-pixel Gaussian is the Linux adapter.
                blur_physical: 16.0,
                shadow_sigma: paint.shadow_sigma,
                shadow_offset: [paint.shadow_offset.x, paint.shadow_offset.y],
                shadow_alpha: paint.shadow_alpha,
                rim: matches!(style.theme, Theme::Tahoe | Theme::GoldenGate),
            }),
            ..Default::default()
        },
    ));
    true
}

fn finder_context(
    ui: &mut egui::Ui,
    window: &mut FinderWindow,
    clipboard: &mut Clipboard,
    style: MenuStyle,
) {
    let surface = Arc::clone(&window.surface);
    window.context_fades.retain_mut(|fade| {
        let mut background = |ui: &egui::Ui, rect, paint| {
            paint_menu_background(ui, &surface, style.work_rect, rect, paint, fade.style)
        };
        let _ = fade
            .menu
            .show_styled(ui, &fade.caps, fade.style, &mut background);
        fade.menu.is_alive()
    });
    let Some(mut menu) = window.context_menu.take() else {
        return;
    };
    if menu.request.location != window.browser.current().location {
        return;
    }
    let tab = window.browser.current();
    let mut caps = ContextCapabilities::new(tab.view, tab.sort, tab.ascending, tab.show_hidden);
    let selected = &menu.request.selection;
    let trash = tab.location.starts_with("trash:");
    if clipboard.sources.is_empty() {
        caps.deny(ContextKind::Paste, "没有由 Finder 复制或剪切的文件");
    }
    caps.allow(ContextKind::CopyPaths);
    if !selected.is_empty() {
        caps.allow(ContextKind::Copy);
        caps.allow(ContextKind::QuickLook);
        if !trash {
            caps.allow(ContextKind::Open);
            if selected.iter().all(|entry| entry.is_dir) {
                caps.allow(ContextKind::NewTab);
            }
        }
    }
    if window.operation.is_none() && !trash {
        if selected.is_empty() {
            caps.allow(ContextKind::NewFolder);
            if !clipboard.sources.is_empty() {
                caps.allow(ContextKind::Paste);
            }
        } else {
            caps.allow(ContextKind::Trash);
            if selected.len() == 1 {
                caps.allow(ContextKind::Rename);
            }
        }
    }
    if trash && !selected.is_empty() {
        let trash_root = gio::File::for_uri("trash:///");
        if selected.iter().all(|entry| {
            gio::File::for_uri(&entry.uri)
                .parent()
                .is_some_and(|parent| parent.equal(&trash_root))
        }) {
            caps.allow(ContextKind::RestoreFromTrash);
        } else {
            caps.deny(
                ContextKind::RestoreFromTrash,
                "请从废纸篓顶层选择要恢复的项目",
            );
        }
    }
    if gio::File::for_uri(&tab.location).path().is_some() {
        caps.allow(ContextKind::Terminal);
    } else {
        caps.deny(ContextKind::Terminal, "此位置不能作为本地终端工作目录");
    }
    if window.operation.is_some() {
        for kind in [
            ContextKind::Rename,
            ContextKind::Trash,
            ContextKind::RestoreFromTrash,
            ContextKind::NewFolder,
            ContextKind::Paste,
        ] {
            caps.deny(kind, "正在处理上一项操作");
        }
    }
    let mut background = |ui: &egui::Ui, rect, paint| {
        paint_menu_background(ui, &surface, style.work_rect, rect, paint, style)
    };
    let outcome = menu.show_styled(ui, &caps, style, &mut background);
    finish_context_outcome(
        ui.ctx(),
        window,
        clipboard,
        FadingMenu { menu, caps, style },
        outcome,
    );
}

fn advance_context_before_keys(
    ctx: &egui::Context,
    window: &mut FinderWindow,
    clipboard: &mut Clipboard,
    style: MenuStyle,
) {
    let Some(mut menu) = window.context_menu.take() else {
        return;
    };
    if menu.request.location != window.browser.current().location {
        return;
    }
    let outcome = menu.advance(ctx.input(|input| input.time), style.reduced_motion);
    let tab = window.browser.current();
    // Rows and enabled state were frozen on the first paint; the lifecycle
    // advance neither rebuilds the menu nor changes its captured action target.
    let caps = ContextCapabilities::new(tab.view, tab.sort, tab.ascending, tab.show_hidden);
    finish_context_outcome(
        ctx,
        window,
        clipboard,
        FadingMenu { menu, caps, style },
        outcome,
    );
}

fn finish_context_outcome(
    ctx: &egui::Context,
    window: &mut FinderWindow,
    clipboard: &mut Clipboard,
    entry: FadingMenu,
    outcome: ContextOutcome,
) {
    match outcome {
        ContextOutcome::None => {
            if entry.menu.is_interactive() {
                window.context_menu = Some(entry.menu);
            } else if entry.menu.is_alive() {
                window.context_fades.push(entry);
            }
        }
        ContextOutcome::Closed => {}
        ContextOutcome::Action(action) => {
            let selection = entry.menu.request.selection.clone();
            let location = entry.menu.request.location.clone();
            if entry.menu.is_alive() {
                window.context_fades.push(entry);
            }
            perform_context_action(ctx, window, clipboard, selection, location, action);
        }
    }
}

fn perform_context_action(
    ctx: &egui::Context,
    window: &mut FinderWindow,
    clipboard: &mut Clipboard,
    selection: Vec<model::Entry>,
    location: String,
    action: ContextAction,
) {
    match action {
        ContextAction::Open => {
            if let Some(directory) = selection.iter().find(|entry| entry.is_dir) {
                if window
                    .browser
                    .current()
                    .entries
                    .iter()
                    .any(|entry| entry.uri == directory.uri)
                {
                    window.activate(directory.uri.clone());
                } else {
                    window.browser.navigate(&directory.uri);
                }
            } else {
                window.launch_files(selection.iter().map(|entry| entry.uri.clone()).collect());
            }
        }
        ContextAction::NewTab => {
            for entry in selection {
                window.browser.new_tab(&entry.uri);
            }
        }
        ContextAction::Rename => {
            if let Some(entry) = selection.first() {
                window.edit_rename(entry.uri.clone());
            }
        }
        ContextAction::QuickLook => {
            if let Some(entry) = selection
                .iter()
                .find(|entry| window.browser.current().focus.as_ref() == Some(&entry.uri))
                .or_else(|| selection.first())
            {
                let mut preview = super::finder_preview::QuickLook::new(&entry.uri);
                if let Some(rect) = window.content.source_rect(&entry.uri) {
                    preview.set_source_rect(rect);
                }
                window.preview = Some(preview);
            }
        }
        ContextAction::Copy => copy_uris(
            ctx,
            window,
            clipboard,
            selection.iter().map(|entry| entry.uri.clone()).collect(),
            false,
        ),
        ContextAction::CopyPaths => {
            let uris = if selection.is_empty() {
                vec![location.clone()]
            } else {
                selection.iter().map(|entry| entry.uri.clone()).collect()
            };
            copy_path_uris(ctx, window, clipboard, uris);
        }
        ContextAction::Trash => {
            window.operation(FileAction::Trash {
                uris: selection.iter().map(|entry| entry.uri.clone()).collect(),
            });
        }
        ContextAction::RestoreFromTrash => {
            window.operation(FileAction::RestoreFromTrash {
                uris: selection.iter().map(|entry| entry.uri.clone()).collect(),
            });
        }
        ContextAction::NewFolder => window.new_folder(),
        ContextAction::Paste => window.paste_requested = true,
        ContextAction::Sort(key) => {
            let ascending = if key == window.browser.current().sort {
                !window.browser.current().ascending
            } else {
                !matches!(key, SortKey::Modified | SortKey::Size)
            };
            window.browser.set_sort(key, ascending);
        }
        ContextAction::ToggleHidden => window
            .browser
            .set_show_hidden(!window.browser.current().show_hidden),
        ContextAction::Terminal => window.open_terminal(location),
        // Only the independent green-menu owner creates/executes these items.
        // A layout action must never become a Finder file operation.
        ContextAction::WindowLayout(_) => {}
    }
}

fn paste_text(window: &mut FinderWindow, clipboard: &Clipboard, text: &str) {
    if !clipboard.sources.is_empty() && text == clipboard.sources.join("\n") {
        paste(window, clipboard);
    } else {
        window.message = "剪贴板中没有由 Finder 复制的文件".into();
    }
}
fn copy_selection(
    ctx: &egui::Context,
    window: &mut FinderWindow,
    clipboard: &mut Clipboard,
    cut: bool,
) {
    copy_uris(ctx, window, clipboard, window.selected(), cut);
}
fn copy_uris(
    ctx: &egui::Context,
    window: &mut FinderWindow,
    clipboard: &mut Clipboard,
    sources: Vec<String>,
    cut: bool,
) {
    if sources.is_empty() {
        return;
    }
    window.message = format!(
        "已{} {} 项，可在 Finder 中粘贴",
        if cut { "剪切" } else { "复制" },
        sources.len()
    );
    // egui-winit consumes Ctrl+V and only sends Event::Paste when the native
    // clipboard contains text. Publish actual URIs, then match the read-back
    // payload before using our file clipboard, so external copies cannot paste
    // a stale internal file selection. Native file MIME interop is separate.
    ctx.copy_text(sources.join("\n"));
    *clipboard = Clipboard { sources, cut };
}
fn paste(window: &mut FinderWindow, clipboard: &Clipboard) {
    if clipboard.sources.is_empty() || window.operation.is_some() {
        return;
    }
    let sources = clipboard.sources.clone();
    window.moving_sources = clipboard.cut.then(|| sources.clone());
    let destination = window.browser.current().location.clone();
    window.operation(if clipboard.cut {
        FileAction::Move {
            sources,
            destination,
        }
    } else {
        FileAction::Copy {
            sources,
            destination,
        }
    });
}
fn finder_menu(
    ui: &mut egui::Ui,
    window: &mut FinderWindow,
    clipboard: &mut Clipboard,
    new_windows: &mut Vec<String>,
) {
    if ui.button("新建窗口").clicked() {
        new_windows.push(window.browser.current().location.clone());
        ui.close();
    }
    if ui.button("新建标签页").clicked() {
        window
            .browser
            .new_tab(&window.browser.current().location.clone());
        ui.close();
    }
    if ui
        .add_enabled(window.operation.is_none(), egui::Button::new("新建文件夹"))
        .clicked()
    {
        window.new_folder();
        ui.close();
    }
    ui.separator();
    let selected = window.selected();
    if ui
        .add_enabled(selected.len() == 1, egui::Button::new("重命名"))
        .clicked()
    {
        window.edit_rename(selected[0].clone());
        ui.close();
    }
    if ui
        .add_enabled(!selected.is_empty(), egui::Button::new("复制"))
        .clicked()
    {
        copy_selection(ui.ctx(), window, clipboard, false);
        ui.close();
    }
    if ui
        .add_enabled(!selected.is_empty(), egui::Button::new("剪切"))
        .clicked()
    {
        copy_selection(ui.ctx(), window, clipboard, true);
        ui.close();
    }
    if ui
        .add_enabled(!clipboard.sources.is_empty(), egui::Button::new("粘贴"))
        .clicked()
    {
        window.paste_requested = true;
        ui.close();
    }
    if ui
        .add_enabled(
            !selected.is_empty() && !window.browser.current().location.starts_with("trash:"),
            egui::Button::new("移到废纸篓"),
        )
        .clicked()
    {
        window.trash();
        ui.close();
    }
    ui.separator();
    if ui.button("前往文件夹…").clicked() {
        window.open_go_to();
        ui.close();
    }
    let mut hidden = window.browser.current().show_hidden;
    if ui.checkbox(&mut hidden, "显示隐藏文件").changed() {
        window.browser.set_show_hidden(hidden);
    }
    ui.checkbox(&mut window.pathbar, "显示路径栏");
    ui.checkbox(&mut window.list_large, "使用大列表行");
    let undo = ui.add_enabled(
        window.undo.available() && window.operation.is_none(),
        egui::Button::new(window.undo.label()),
    );
    let undo = if let Some(reason) = window.undo.unavailable_reason() {
        undo.on_disabled_hover_text(reason)
    } else {
        undo
    };
    if undo.clicked() {
        window.undo();
        ui.close();
    }
    ui.separator();
    if ui.button("刷新").clicked() {
        window.browser.reload();
        ui.close();
    }
}
fn finder_tabs(
    ui: &mut egui::Ui,
    window: &mut FinderWindow,
    side: f32,
    top: f32,
    ink: Color32,
    dark: bool,
) {
    let count = window.browser.tabs().len();
    if count < 2 {
        return;
    }
    let width = (ui.max_rect().width() - side - 34.0) / count as f32;
    let mut activate = None;
    let mut close = None;
    for (index, tab) in window.browser.tabs().iter().enumerate() {
        let rect = Rect::from_min_size(pos2(side + index as f32 * width, top), vec2(width, 30.0));
        ui.painter().rect_filled(
            rect,
            0,
            if index == window.browser.active_tab() {
                if dark {
                    Color32::from_gray(55)
                } else {
                    Color32::from_gray(249)
                }
            } else if dark {
                Color32::from_gray(38)
            } else {
                Color32::from_gray(231)
            },
        );
        let response = ui.interact(rect, egui::Id::new(("finder-tab", tab.id)), Sense::click());
        if response.clicked() {
            activate = Some(index);
        }
        text(
            ui,
            Rect::from_min_max(rect.min + vec2(29.0, 0.0), rect.max - vec2(8.0, 0.0)),
            &display_location(&tab.location),
            12.0,
            ink,
        );
        let x = Rect::from_min_size(rect.min + vec2(8.0, 7.0), vec2(16.0, 16.0));
        let r = ui.interact(
            x,
            egui::Id::new(("finder-tab-close", tab.id)),
            Sense::click(),
        );
        if r.hovered() || index == window.browser.active_tab() {
            for sign in [-1.0, 1.0] {
                ui.painter().line_segment(
                    [
                        x.center() + vec2(-3.0, -3.0 * sign),
                        x.center() + vec2(3.0, 3.0 * sign),
                    ],
                    Stroke::new(1.0, ink.gamma_multiply(0.6)),
                );
            }
        }
        if r.clicked() {
            close = Some(index);
        }
    }
    if let Some(index) = activate {
        window.browser.activate_tab(index);
    }
    if let Some(index) = close {
        window.browser.close_tab(index);
    }
    let rect = Rect::from_min_size(pos2(ui.max_rect().right() - 34.0, top), vec2(34.0, 30.0));
    text(ui, rect.shrink2(vec2(10.0, 0.0)), "+", 17.0, ink);
    if ui
        .interact(rect, egui::Id::new("finder-add-tab"), Sense::click())
        .clicked()
    {
        window
            .browser
            .new_tab(&window.browser.current().location.clone());
    }
}
fn finder_footer(
    ui: &mut egui::Ui,
    window: &mut FinderWindow,
    side: f32,
    canvas: Rect,
    pathbar: bool,
    ink: Color32,
    dark: bool,
) {
    let status = Rect::from_min_max(pos2(side, canvas.bottom() - 26.0), canvas.max);
    let tab = window.browser.current();
    let value = if !window.message.is_empty() {
        window.message.clone()
    } else if tab.loading {
        format!("正在读取… {} 个项目", tab.entries.len())
    } else if let Some(error) = &tab.error {
        error.clone()
    } else if let Some(warning) = &tab.warning {
        warning.clone()
    } else if let Some(error) = &tab.watch_error {
        format!("自动刷新不可用，可按 F5 刷新：{error}")
    } else if tab.selection.is_empty() {
        format!("{} 个项目", tab.entries.len())
    } else {
        format!(
            "已选中 {} 项，共 {} 个项目",
            tab.selection.len(),
            tab.entries.len()
        )
    };
    let right = if tab.view == ViewMode::Icons {
        100.0
    } else {
        12.0
    };
    let label = Rect::from_min_max(status.min + vec2(14.0, 0.0), status.max - vec2(right, 0.0));
    text(ui, label, &value, 11.0, ink.gamma_multiply(0.65));
    ui.interact(label, egui::Id::new("finder-status"), Sense::hover())
        .on_hover_text(value);
    if tab.view == ViewMode::Icons {
        ui.put(
            Rect::from_min_size(
                pos2(canvas.right() - 84.0, canvas.bottom() - 23.0),
                vec2(70.0, 20.0),
            ),
            egui::Slider::new(&mut window.icon_size, 32.0..=160.0).show_value(false),
        );
    }
    if pathbar {
        let bar = Rect::from_min_max(
            pos2(side, canvas.bottom() - 52.0),
            pos2(canvas.right(), canvas.bottom() - 26.0),
        );
        ui.painter().line_segment(
            [bar.left_top(), bar.right_top()],
            Stroke::new(
                1.0,
                if dark {
                    Color32::from_white_alpha(20)
                } else {
                    Color32::from_black_alpha(20)
                },
            ),
        );
        let mut parts = ancestors(&window.browser.current().location);
        parts.reverse();
        while parts.len() > 2
            && parts
                .iter()
                .map(|(_, s)| {
                    ui.painter()
                        .layout_no_wrap(s.clone(), FontId::proportional(11.5), ink)
                        .size()
                        .x
                        + 26.0
                })
                .sum::<f32>()
                > bar.width() - 20.0
        {
            parts.remove(1);
        }
        let mut x = bar.left() + 14.0;
        for (index, (uri, name)) in parts.iter().enumerate() {
            if index > 0 {
                text(
                    ui,
                    Rect::from_min_size(pos2(x, bar.top()), vec2(16.0, 26.0)),
                    "›",
                    14.0,
                    ink.gamma_multiply(0.5),
                );
                x += 16.0;
            }
            let width = ui
                .painter()
                .layout_no_wrap(name.clone(), FontId::proportional(11.5), ink)
                .size()
                .x
                + 8.0;
            let rect = Rect::from_min_size(pos2(x, bar.top()), vec2(width, 26.0));
            text(ui, rect, name, 11.5, ink.gamma_multiply(0.75));
            if ui
                .interact(rect, egui::Id::new(("finder-path", index)), Sense::click())
                .clicked()
            {
                window.browser.navigate(uri);
            }
            x += width;
        }
    }
}
fn finder_sheet(ui: &mut egui::Ui, window: &mut FinderWindow, dark: bool, ink: Color32) {
    let Some(mut sheet) = window.sheet.take() else {
        return;
    };
    let Some(panel) = sheet.rect else {
        return;
    };
    ui.painter().rect_filled(
        panel,
        3.0,
        if dark {
            Color32::from_rgb(47, 47, 50)
        } else {
            Color32::from_rgb(248, 248, 250)
        },
    );
    ui.painter().rect_stroke(
        panel,
        3.0,
        Stroke::new(
            1.0,
            if dark {
                Color32::from_white_alpha(45)
            } else {
                Color32::from_black_alpha(35)
            },
        ),
        egui::StrokeKind::Inside,
    );
    let id = egui::Id::new("finder-sheet-input");
    let just_opened = sheet.focus;
    let pending = window.operation.is_some();
    let response = ui.put(
        panel.shrink2(vec2(3.0, 0.0)),
        egui::TextEdit::singleline(&mut sheet.text)
            .id(id)
            .font(FontId::proportional(12.0))
            .frame(false)
            .interactive(!pending)
            .margin(egui::Margin::ZERO)
            .vertical_align(egui::Align::Center)
            .text_color(ink),
    );
    if just_opened {
        response.request_focus();
        sheet.focus = false;
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
            let length = if sheet.directory {
                sheet.text.chars().count()
            } else {
                sheet
                    .text
                    .rfind('.')
                    .filter(|index| *index > 0)
                    .map_or(sheet.text.chars().count(), |index| {
                        sheet.text[..index].chars().count()
                    })
            };
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(length),
                )));
            state.store(ui.ctx(), id);
        }
    }
    if !just_opened && !pending {
        if key(ui.ctx(), egui::Modifiers::NONE, egui::Key::Escape) {
            ui.ctx().memory_mut(|memory| memory.surrender_focus(id));
            return;
        }
        let accept = key(ui.ctx(), egui::Modifiers::NONE, egui::Key::Enter)
            || key(ui.ctx(), egui::Modifiers::NONE, egui::Key::Tab)
            || ui.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| !panel.contains(p))
            });
        if accept {
            if window
                .browser
                .current()
                .entries
                .iter()
                .any(|entry| entry.uri == sheet.uri && entry.name == sheet.text)
            {
                ui.ctx().memory_mut(|memory| memory.surrender_focus(id));
                return;
            }
            window.operation(FileAction::Rename {
                uri: sheet.uri.clone(),
                name: sheet.text.clone(),
            });
        }
    }
    window.sheet = Some(sheet);
}

/// Explicit GoTo terminal aliases open a terminal in the current folder. User
/// text is never interpreted as a command; each directory is a separate argv.
fn launch_terminal(uri: &str) -> Result<(), String> {
    let directory = gio::File::for_uri(uri)
        .path()
        .ok_or("此位置不能作为终端工作目录")?;
    if !directory.is_dir() {
        return Err("终端工作目录不存在或无法访问".into());
    }
    for (name, flag) in [
        ("deepin-terminal", Some("--work-directory")),
        ("gnome-terminal", Some("--working-directory")),
        ("konsole", Some("--workdir")),
        ("xfce4-terminal", Some("--working-directory")),
        ("kgx", Some("--working-directory")),
        ("x-terminal-emulator", None),
        ("xterm", None),
    ] {
        if let Some(program) = gio::glib::find_program_in_path(name) {
            let mut command = std::process::Command::new(program);
            command
                .current_dir(&directory)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            if let Some(flag) = flag {
                command.arg(flag).arg(&directory);
            }
            let mut child = command
                .spawn()
                .map_err(|error| format!("无法启动终端：{error}"))?;
            // Reap in this worker; the UI receives launch success immediately.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(());
        }
    }
    Err("未找到可用的终端程序".into())
}

fn sidebar_items() -> Vec<SideItem> {
    let mut items = Vec::new();
    let header = |label: &str| SideItem {
        label: label.into(),
        symbol: "",
        uri: None,
        header: true,
    };
    let entry = |label: &str, symbol, uri| SideItem {
        label: label.into(),
        symbol,
        uri,
        header: false,
    };
    items.push(header("个人收藏"));
    items.push(entry("最近使用", "clock", None));
    items.push(entry(
        "应用程序",
        "square.grid.2x2",
        Some(model::uri_for_path("/usr/share/applications")),
    ));
    for (dir, label, symbol) in [
        (gio::glib::UserDirectory::Desktop, "桌面", "desktopcomputer"),
        (gio::glib::UserDirectory::Documents, "文稿", "doc"),
        (
            gio::glib::UserDirectory::Downloads,
            "下载",
            "arrow.down.circle",
        ),
        (gio::glib::UserDirectory::Pictures, "图片", "photo"),
        (gio::glib::UserDirectory::Music, "音乐", "music.note"),
        (gio::glib::UserDirectory::Videos, "影片", "film"),
    ] {
        if let Some(path) = gio::glib::user_special_dir(dir) {
            items.push(entry(label, symbol, Some(model::uri_for_path(path))));
        }
    }
    let home = gio::glib::home_dir();
    items.push(entry(
        &gio::glib::user_name().to_string_lossy(),
        "house",
        Some(model::uri_for_path(home)),
    ));
    items.push(header("位置"));
    items.push(entry(
        "计算机",
        "desktopcomputer",
        Some(model::uri_for_path("/")),
    ));
    items.push(entry("废纸篓", "trash", Some("trash:///".into())));
    items.push(header("标签"));
    for label in ["红色", "橙色", "黄色", "绿色", "蓝色", "紫色", "灰色"] {
        items.push(entry(label, "circle.fill", None));
    }
    items
}
fn load_mounts() -> Receiver<Vec<SideItem>> {
    let (sender, receiver) = mpsc::channel();
    // D-Bus activation and remote volume providers can take seconds. They must
    // never delay creation of a native Finder window or block its input loop.
    std::thread::spawn(move || {
        let items = gio::VolumeMonitor::get()
            .mounts()
            .into_iter()
            .filter_map(|mount| {
                let uri = mount.root().uri().to_string();
                (uri != "file:///").then(|| SideItem {
                    label: mount.name().to_string(),
                    symbol: "externaldrive",
                    uri: Some(uri),
                    header: false,
                })
            })
            .collect();
        let _ = sender.send(items);
    });
    receiver
}
fn display_location(uri: &str) -> String {
    if uri.starts_with("trash:") {
        return "废纸篓".into();
    }
    if uri == "file:///" {
        return "计算机".into();
    }
    gio::File::for_uri(uri)
        .basename()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| uri.to_owned())
}
fn ancestors(uri: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    let mut current = Some(gio::File::for_uri(uri));
    while let Some(file) = current {
        let uri = file.uri().to_string();
        result.push((uri.clone(), display_location(&uri)));
        current = file.parent();
        if result.len() >= 128 {
            break;
        }
    }
    result
}
fn key(ctx: &egui::Context, mods: egui::Modifiers, key: egui::Key) -> bool {
    ctx.input_mut(|i| i.consume_key(mods, key))
}
fn maximize(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(
        !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
    ));
}
fn text(ui: &egui::Ui, rect: Rect, value: &str, size: f32, ink: Color32) {
    super::controls::control_label(ui, rect, value, size, ink);
}
fn rgba(value: [f32; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (value[0] * 255.0) as u8,
        (value[1] * 255.0) as u8,
        (value[2] * 255.0) as u8,
        (value[3] * 255.0) as u8,
    )
}
fn capsule(ui: &egui::Ui, rect: Rect, dark: bool) {
    ui.painter().rect_filled(
        rect.translate(vec2(0.0, 1.5)),
        rect.height() / 2.0,
        Color32::from_black_alpha(if dark { 56 } else { 11 }),
    );
    ui.painter().rect_filled(
        rect,
        rect.height() / 2.0,
        if dark {
            Color32::from_white_alpha(41)
        } else {
            Color32::from_rgba_unmultiplied(245, 246, 248, 240)
        },
    );
    ui.painter().rect_stroke(
        rect.shrink(0.5),
        rect.height() / 2.0 - 0.5,
        Stroke::new(
            1.0,
            if dark {
                Color32::from_white_alpha(26)
            } else {
                Color32::from_black_alpha(15)
            },
        ),
        egui::StrokeKind::Middle,
    );
}
fn view_icon(view: ViewMode) -> usize {
    match view {
        ViewMode::Icons => 2,
        ViewMode::List => 3,
        ViewMode::Columns => 4,
        ViewMode::Gallery => 5,
    }
}
fn tool_icon(ui: &egui::Ui, rect: Rect, kind: usize, ink: Color32) {
    let c = rect.center();
    let p = ui.painter();
    let stroke = Stroke::new(1.3, ink);
    let line = |a: egui::Vec2, b: egui::Vec2, w: f32| {
        p.line_segment([c + a, c + b], Stroke::new(w, ink));
    };
    match kind {
        0 | 1 => {
            let sign = if kind == 0 { 1.0 } else { -1.0 };
            line(vec2(3.0 * sign, -6.0), vec2(-3.0 * sign, 0.0), 1.9);
            line(vec2(-3.0 * sign, 0.0), vec2(3.0 * sign, 6.0), 1.9);
        }
        2 => {
            for i in 0..4 {
                p.rect_stroke(
                    Rect::from_min_size(
                        c + vec2(-7.0 + (i % 2) as f32 * 8.0, -7.0 + (i / 2) as f32 * 8.0),
                        vec2(6.0, 6.0),
                    ),
                    1.5,
                    stroke,
                    egui::StrokeKind::Middle,
                );
            }
        }
        3 => {
            for i in -1..=1 {
                let y = i as f32 * 5.0;
                p.circle_filled(c + vec2(-6.5, y), 1.2, ink);
                line(vec2(-2.5, y), vec2(7.5, y), 1.4);
            }
        }
        4 => {
            p.rect_stroke(
                Rect::from_center_size(c, vec2(17.0, 13.0)),
                2.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            for x in [-2.8, 2.8] {
                line(vec2(x, -6.0), vec2(x, 6.0), 1.2);
            }
        }
        5 => {
            p.rect_stroke(
                Rect::from_min_max(c + vec2(-8.5, -7.0), c + vec2(8.5, 2.5)),
                2.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            for i in 0..4 {
                p.rect_filled(
                    Rect::from_min_size(c + vec2(-8.5 + i as f32 * 4.6, 5.0), vec2(3.2, 2.2)),
                    0,
                    ink,
                );
            }
        }
        6 => {
            for i in 0..3 {
                let x = -11.5 + i as f32 * 6.6;
                line(vec2(x, -7.0), vec2(x + 5.4, -7.0), 1.1);
            }
            for i in 0..6 {
                p.rect_stroke(
                    Rect::from_min_size(
                        c + vec2(-11.5 + (i % 3) as f32 * 6.6, -3.0 + (i / 3) as f32 * 5.6),
                        vec2(5.4, 4.2),
                    ),
                    1.0,
                    Stroke::new(1.1, ink),
                    egui::StrokeKind::Middle,
                );
            }
        }
        7 => {
            p.add(egui::Shape::line(
                vec![
                    c + vec2(-2.6, -2.5),
                    c + vec2(-6.0, -2.5),
                    c + vec2(-6.0, 7.5),
                    c + vec2(6.0, 7.5),
                    c + vec2(6.0, -2.5),
                    c + vec2(2.6, -2.5),
                ],
                Stroke::new(1.4, ink),
            ));
            line(vec2(0.0, 2.5), vec2(0.0, -8.5), 1.4);
            line(vec2(-3.3, -5.2), vec2(0.0, -8.5), 1.4);
            line(vec2(0.0, -8.5), vec2(3.3, -5.2), 1.4);
        }
        9 => {
            let point = |x: f32, y: f32| {
                c + vec2(
                    (x - y) * std::f32::consts::FRAC_1_SQRT_2,
                    (x + y) * std::f32::consts::FRAC_1_SQRT_2,
                )
            };
            p.add(egui::Shape::closed_line(
                vec![
                    point(-8.0, 0.0),
                    point(-3.0, -5.0),
                    point(7.0, -5.0),
                    point(7.0, 5.0),
                    point(-3.0, 5.0),
                ],
                Stroke::new(1.4, ink),
            ));
            p.circle_stroke(point(-2.5, 0.0), 1.3, Stroke::new(1.2, ink));
        }
        _ => {
            p.circle_stroke(c, 8.0, stroke);
            for x in [-3.8, 0.0, 3.8] {
                p.circle_filled(c + vec2(x, 0.0), 1.0, ink);
            }
        }
    }
}

#[cfg(test)]
mod deferred_tests {
    use super::*;

    #[test]
    fn deferred_registration_keeps_idle_siblings_and_retires_only_closed_child() {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let first = finder_viewport(1);
        let second = finder_viewport(2);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            for id in [1, 2] {
                register_finder_window(ctx, id, egui::ViewportBuilder::default(), Weak::new());
            }
        });
        for id in [first, second] {
            assert!(output.viewport_output[&id].class == egui::ViewportClass::Deferred);
            assert!(output.viewport_output[&id].viewport_ui_cb.is_some());
        }
        let callback = output.viewport_output[&first]
            .viewport_ui_cb
            .clone()
            .unwrap();
        let mut child_input = egui::RawInput {
            viewport_id: first,
            ..Default::default()
        };
        for id in [first, second] {
            child_input.viewports.insert(
                id,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
        }
        // Running one child (even a callback whose manager has gone away)
        // must not unregister the sleeping root's other child.
        let output = ctx.run(child_input, |ctx| callback(ctx));
        assert!(output.viewport_output.contains_key(&first));
        assert!(output.viewport_output.contains_key(&second));
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            register_finder_window(ctx, 2, egui::ViewportBuilder::default(), Weak::new());
        });
        assert!(!output.viewport_output.contains_key(&first));
        assert!(output.viewport_output.contains_key(&second));
        assert!(output.viewport_output.contains_key(&egui::ViewportId::ROOT));
    }

    #[test]
    fn deferred_state_is_send_without_unsafe_adapters() {
        fn send<T: Send>() {}
        fn send_sync<T: Send + Sync>() {}
        send::<FinderState>();
        send_sync::<FinderManager>();
    }

    #[test]
    fn appearance_invalidation_tracks_visible_settings_only() {
        let mut settings = Settings::default();
        let initial = FinderAppearance::read(&settings);
        settings.pins = Some(vec!["example.desktop".into()]);
        settings.preferences.insert("barra_wifi".into(), "0".into());
        assert_eq!(initial, FinderAppearance::read(&settings));
        for (key, value) in [
            ("destaque", "vermelho"),
            ("tingir_janelas", "0"),
            ("reduzir_transparencia", "1"),
            ("reduzir_movimento", "1"),
            ("realce_texto", "3"),
        ] {
            let mut changed = settings.clone();
            changed.preferences.insert(key.into(), value.into());
            assert_ne!(initial, FinderAppearance::read(&changed), "{key}");
        }
        settings.dark = true;
        assert_ne!(initial, FinderAppearance::read(&settings));
    }

    #[test]
    fn clipboard_readback_preserves_destination_and_cut_snapshot() {
        let clipboard = Clipboard {
            sources: vec!["file:///tmp/source.txt".into()],
            cut: true,
        };
        let pending = PendingPaste {
            window: 7,
            requested: Instant::now(),
            clipboard: clipboard.clone(),
            destination: "file:///tmp/target".into(),
        };
        assert!(pending.validate("file:///tmp/target", &clipboard).is_ok());
        assert!(pending.validate("file:///tmp/other", &clipboard).is_err());
        assert!(pending
            .validate("file:///tmp/target", &Clipboard::default())
            .is_err());
        let mut replaced = clipboard.clone();
        replaced.cut = false;
        assert!(pending.validate("file:///tmp/target", &replaced).is_err());
        replaced = clipboard.clone();
        replaced.sources = vec!["file:///tmp/different.txt".into()];
        assert!(pending.validate("file:///tmp/target", &replaced).is_err());
    }
}
