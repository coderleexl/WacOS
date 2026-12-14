#![deny(unsafe_code)]

mod control_details;
mod control_gallery;
mod control_services;
mod controls;
mod desktop_backdrop;
mod dock;
mod dock_surface;
mod dock_x11;
mod finder_content;
mod finder_context_menu;
mod finder_navigation_ui;
mod finder_preview;
mod finder_window;
#[allow(unsafe_code)]
mod genie_gl;
#[allow(unsafe_code)]
mod glass;
mod green_menu;
mod green_menu_backdrop;
mod green_menu_content;
mod green_menu_surface;
mod green_menu_x11;
#[allow(unsafe_code)]
mod menu_layer;
mod menubar;
mod native_capture;
mod native_surface;
mod pointer_click;
#[allow(unsafe_code)]
mod scroll_glass;
mod settings_content;
mod settings_window;
mod spotlight;
mod spotlight_edit;
mod window_effects;
mod window_effects_x11;
mod window_zoom;
mod window_zoom_x11;
#[allow(unsafe_code)]
mod zoom_gl;

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke};
use glass::{GlassRenderer, GlassStyle};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use wacos_linux_preview::{
    catalog::{self, Application},
    control_edit, motion,
    settings::{self, Settings},
    system_status::{self, SystemStatus},
    window_manager::{self, ApplicationIdentity, WindowAction, WindowError, WindowSnapshot},
};

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    None,
    Spotlight,
    Apps,
    Controls,
}
struct Transition {
    panel: Panel,
    animation: motion::PanelTransition,
    epoch: Instant,
}
impl Transition {
    fn new(panel: Panel) -> Self {
        let kind = if panel == Panel::Controls {
            motion::PanelKind::ControlCenter
        } else {
            motion::PanelKind::Panel
        };
        Self {
            panel,
            animation: if panel == Panel::None {
                motion::PanelTransition::settled(kind, false)
            } else {
                motion::PanelTransition::new(kind, true, 0.0)
            },
            epoch: Instant::now(),
        }
    }
    fn options(reduced: bool) -> motion::MotionOptions {
        motion::MotionOptions {
            liquid: true,
            reduce_motion: reduced,
        }
    }
    fn sample(&self, reduced: bool) -> motion::Panel {
        self.animation.sample(
            self.epoch.elapsed().as_secs_f64() * 1000.0,
            Self::options(reduced),
        )
    }
    fn set_visible(&mut self, visible: bool, reduced: bool) {
        self.animation.set_visible(
            visible,
            self.epoch.elapsed().as_secs_f64() * 1000.0,
            Self::options(reduced),
        );
    }
}
#[derive(Clone, Copy)]
enum Material {
    Controls,
    Spotlight,
    Clear,
}
struct Press {
    down: bool,
    from: f32,
    at: Instant,
}
impl Press {
    fn new() -> Self {
        Self {
            down: false,
            from: 0.0,
            at: Instant::now(),
        }
    }
    fn value(&self) -> f32 {
        let target = if self.down { 1.0 } else { 0.0 };
        let t = self.at.elapsed().as_secs_f32();
        if t >= 0.6 {
            target
        } else {
            self.from + (target - self.from) * motion::spring(t, 0.5, 0.85)
        }
    }
    fn update(&mut self, down: bool, reduced: bool) -> f32 {
        if self.down != down {
            self.from = self.value();
            self.at = Instant::now();
            self.down = down;
        }
        if reduced {
            0.0
        } else {
            self.value()
        }
    }
}
struct LaunchOptions {
    panel: Panel,
    screenshot: Option<PathBuf>,
    quit_after: Option<Duration>,
    appearance: Option<bool>,
    animate_background: bool,
    capture_dir: Option<PathBuf>,
    live_backdrop: bool,
    settings_page: Option<wacos_linux_preview::settings_model::PageId>,
    finder_location: Option<String>,
}
struct Shell {
    renderer: Arc<Mutex<GlassRenderer>>,
    window_effects: window_effects::WindowEffects,
    window_zoom: window_zoom::WindowZoom,
    apps: Vec<Application>,
    settings: Settings,
    settings_window: Option<settings_window::SettingsWindow>,
    green_menu: green_menu::GreenMenu,
    finder: Option<finder_window::FinderManager>,
    applied_dark: bool,
    applied_theme: wacos_linux_preview::theme::Theme,
    config_path: Option<PathBuf>,
    icons: HashMap<String, Option<String>>,
    icon_theme: String,
    symbols: HashMap<String, egui::ImageSource<'static>>,
    system: SystemStatus,
    control_services: control_services::ControlServices,
    control_edit: control_edit::ControlEdit,
    control_details: control_details::DetailServices,
    control_gallery_query: String,
    control_gallery_category: Option<String>,
    control_gallery_scroll: f32,
    live_backdrop: Option<desktop_backdrop::LiveBackdrop>,
    windows: WindowSnapshot,
    window_request: Option<Receiver<WindowSnapshot>>,
    window_action: Option<Receiver<Result<(), WindowError>>>,
    last_windows: Instant,
    system_request: Option<Receiver<SystemStatus>>,
    system_action: Option<Receiver<Result<SystemStatus, String>>>,
    last_system: Instant,
    volume_draft: Option<f32>,
    presses: Vec<Press>,
    animate_background: bool,
    transition: Transition,
    query: String,
    selected: usize,
    spot_category: Option<catalog::AppCategory>,
    spot_more: bool,
    spot_edit: spotlight_edit::EditState,
    spot_initial_layout: bool,
    spot_motion: wacos_linux_preview::spotlight_layout::LayoutMotion,
    spot_scroll: f32,
    spot_list_enter: Instant,
    panel_bounds: Option<Rect>,
    focus_search: bool,
    status: String,
    magnify: bool,
    dock_state: dock::DockState,
    dock_surface: dock_surface::DockSurface,
    mag_amount: f32,
    last_mouse: f32,
    reduced: bool,
    last_frame: Instant,
    started: Instant,
    bounce: Option<(String, Instant)>,
    screenshot: Option<PathBuf>,
    screenshot_requested: bool,
    capture_dir: Option<PathBuf>,
    capture_sequence: usize,
    pending_capture: Option<PathBuf>,
    quit_after: Option<Duration>,
}
fn app_identity(app: &Application) -> ApplicationIdentity {
    ApplicationIdentity {
        desktop_id: app.id.clone(),
        startup_wm_class: app.startup_wm_class(),
        executable: app.executable.clone(),
    }
}
fn asset(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}
fn wallpaper(dark: bool) -> Result<image::RgbaImage, String> {
    let path = if dark {
        "icones/bloqueio/tahoe-escuro.jpg"
    } else {
        "icones/bloqueio/tahoe-claro.jpg"
    };
    image::open(asset(path))
        .map(|image| image.to_rgba8())
        .map_err(|e| e.to_string())
}
fn font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(data) = std::fs::read("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc") {
        fonts
            .font_data
            .insert("cjk".into(), egui::FontData::from_owned(data).into());
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("cjk".into());
    }
    if let Some(path) = std::env::var_os("WACOS_FONT") {
        if let Ok(data) = std::fs::read(path) {
            fonts
                .font_data
                .insert("preferred".into(), egui::FontData::from_owned(data).into());
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "preferred".into());
        }
    }
    let mut bold_family = Vec::new();
    for (name, path) in [
        (
            "finder-bold-latin",
            std::env::var_os("WACOS_FONT_BOLD")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf")
                }),
        ),
        (
            "finder-bold-cjk",
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc"),
        ),
    ] {
        if let Ok(data) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.into(), egui::FontData::from_owned(data).into());
            bold_family.push(name.to_owned());
        }
    }
    bold_family.extend(fonts.families[&egui::FontFamily::Proportional].clone());
    fonts.families.insert(
        egui::FontFamily::Name("finder-bold".into()),
        bold_family.clone(),
    );
    fonts.families.insert(
        egui::FontFamily::Name("finder-semibold".into()),
        bold_family,
    );
    ctx.set_fonts(fonts);
}
impl Shell {
    fn new(cc: &eframe::CreationContext<'_>, options: LaunchOptions) -> Result<Self, String> {
        let LaunchOptions {
            panel,
            screenshot,
            quit_after,
            appearance,
            animate_background,
            capture_dir,
            live_backdrop,
            settings_page,
            finder_location,
        } = options;
        egui_extras::install_image_loaders(&cc.egui_ctx);
        font(&cc.egui_ctx);
        let mut config_path = settings::path();
        let loaded = config_path
            .as_ref()
            .map(|p| Settings::load(p))
            .unwrap_or(Ok(Settings::default()));
        let (mut settings, status) = match loaded {
            Ok(s) => (s, String::new()),
            Err(e) => {
                config_path = None;
                (Settings::default(), e)
            }
        };
        if let Some(dark) = appearance {
            settings.set_appearance_mode(if dark {
                settings::AppearanceMode::Dark
            } else {
                settings::AppearanceMode::Light
            });
        }
        settings.dark = settings.effective_dark(local_hour());
        let pixels = wallpaper(settings.dark)?;
        let gl = cc.gl.clone().ok_or("OpenGL renderer unavailable")?;
        let renderer = Arc::new(Mutex::new(GlassRenderer::new(gl.clone(), &pixels)?));
        let window_effects = window_effects::WindowEffects::new(cc.egui_ctx.clone(), gl.clone());
        let settings_window = settings_window::SettingsWindow::new(
            cc,
            gl.clone(),
            &settings,
            &pixels,
            settings_page,
        )?;
        let finder = finder_window::FinderManager::new(
            gl.clone(),
            Arc::new(pixels.clone()),
            cc.egui_ctx.clone(),
            &settings,
            window_effects.clone(),
        );
        let live_backdrop = if live_backdrop {
            Some(desktop_backdrop::LiveBackdrop::new(pixels)?)
        } else {
            None
        };
        let mut apps = catalog::discover();
        apps.push(Application::settings());
        apps.push(Application::finder());
        if settings.pins.is_none() {
            settings.pins = Some(catalog::initial_pins(&apps));
        }
        let identities = apps.iter().map(app_identity).collect();
        let magnify = settings.magnify;
        let reduced = settings.reduce_motion;
        let control_edit = control_edit::ControlEdit::new(settings.control_layout.as_deref());
        let mut shell = Self {
            renderer,
            window_effects,
            window_zoom: window_zoom::WindowZoom::new(gl.clone()),
            apps,
            applied_dark: settings.dark,
            applied_theme: settings.theme(),
            settings,
            settings_window: Some(settings_window),
            green_menu: green_menu::GreenMenu::new(gl),
            finder: Some(finder),
            config_path,
            icons: HashMap::new(),
            icon_theme: catalog::icon_theme(),
            symbols: HashMap::new(),
            system: SystemStatus::default(),
            control_services: control_services::ControlServices::new(),
            control_edit,
            control_details: control_details::DetailServices::new(),
            control_gallery_query: String::new(),
            control_gallery_category: None,
            control_gallery_scroll: 0.0,
            live_backdrop,
            windows: WindowSnapshot::default(),
            window_request: Some(WindowSnapshot::request(identities)),
            window_action: None,
            last_windows: Instant::now(),
            system_request: Some(SystemStatus::request()),
            system_action: None,
            last_system: Instant::now(),
            volume_draft: None,
            presses: (0..28).map(|_| Press::new()).collect(),
            animate_background,
            transition: Transition::new(panel),
            query: String::new(),
            selected: 0,
            spot_category: None,
            spot_more: false,
            spot_edit: spotlight_edit::EditState::default(),
            spot_initial_layout: true,
            spot_motion: wacos_linux_preview::spotlight_layout::LayoutMotion::new(56.0),
            spot_scroll: 0.0,
            spot_list_enter: Instant::now(),
            panel_bounds: None,
            focus_search: true,
            status,
            magnify,
            dock_state: dock::DockState::default(),
            dock_surface: dock_surface::DockSurface::default(),
            mag_amount: 0.0,
            last_mouse: 0.0,
            reduced,
            last_frame: Instant::now(),
            started: Instant::now(),
            bounce: None,
            screenshot,
            screenshot_requested: false,
            capture_dir,
            capture_sequence: 0,
            pending_capture: None,
            quit_after,
        };
        if let Some(location) = finder_location {
            shell.open_finder(Some(&location), true);
        }
        Ok(shell)
    }
    fn toggle(&mut self, panel: Panel) {
        if self.transition.panel == Panel::Controls && panel != Panel::Controls {
            self.control_edit.close();
        }
        if self.transition.panel == panel {
            let visible = !self.transition.animation.is_visible();
            if visible && self.transition.sample(self.reduced).done {
                self.spot_initial_layout = true;
            }
            self.transition.set_visible(visible, self.reduced);
            self.focus_search = visible;
        } else {
            self.transition = Transition::new(panel);
            self.spot_initial_layout = true;
            self.focus_search = true;
            self.spot_scroll = 0.0;
            self.spot_motion.scroll = 0.0;
            self.spot_list_enter = Instant::now();
        }
        if panel == Panel::Controls && self.system_action.is_none() && self.system_request.is_none()
        {
            self.system_request = Some(SystemStatus::request());
        }
    }
    fn poll_system(&mut self, ctx: &egui::Context) {
        if let Some(receiver) = &self.window_request {
            match receiver.try_recv() {
                Ok(snapshot) => {
                    self.windows = snapshot;
                    self.window_request = None;
                    self.last_windows = Instant::now();
                    if self
                        .bounce
                        .as_ref()
                        .is_some_and(|(id, _)| self.windows.for_app(id).next().is_some())
                    {
                        self.bounce = None;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.window_request = None;
                    self.last_windows = Instant::now();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(receiver) = &self.window_action {
            match receiver.try_recv() {
                Ok(result) => {
                    if let Err(error) = result {
                        self.status = error.to_string();
                    }
                    self.window_action = None;
                    self.window_request = Some(WindowSnapshot::request(
                        self.apps.iter().map(app_identity).collect(),
                    ));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.window_action = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.window_request.is_some() || self.window_action.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if self.last_windows.elapsed() >= Duration::from_secs(2) {
            self.window_request = Some(WindowSnapshot::request(
                self.apps.iter().map(app_identity).collect(),
            ));
        }
        ctx.request_repaint_after(Duration::from_secs(2));
        if let Some(receiver) = &self.system_request {
            match receiver.try_recv() {
                Ok(state) => {
                    self.system = state;
                    self.system_request = None;
                    self.last_system = Instant::now();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.system_request = None;
                    self.last_system = Instant::now();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(receiver) = &self.system_action {
            match receiver.try_recv() {
                Ok(result) => {
                    match result {
                        Ok(state) => self.system = state,
                        Err(error) => self.status = error,
                    }
                    self.system_action = None;
                    self.volume_draft = None;
                    self.last_system = Instant::now();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.system_action = None;
                    self.volume_draft = None;
                    self.status = "系统操作未返回结果".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.system_action.is_some() || self.system_request.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if self.transition.panel == Panel::Controls
            || !self.settings.enabled("barra_desligada", false)
        {
            if self.last_system.elapsed() >= Duration::from_secs(5) {
                self.system_request = Some(SystemStatus::request());
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
    fn system_action(
        &mut self,
        action: impl FnOnce() -> Result<(), system_status::CommandError> + Send + 'static,
    ) {
        if self.system_action.is_some() {
            return;
        }
        // Discard an earlier read so it cannot overwrite the post-action state.
        self.system_request = None;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = action()
                .map(|_| SystemStatus::read())
                .map_err(|e| e.to_string());
            let _ = sender.send(result);
        });
        self.system_action = Some(receiver);
    }
    fn toggle_appearance(&mut self) {
        let dark = !self.settings.dark;
        self.settings.set_appearance_mode(if dark {
            settings::AppearanceMode::Dark
        } else {
            settings::AppearanceMode::Light
        });
        self.apply_settings();
        self.save();
    }
    fn symbol(&mut self, ui: &egui::Ui, name: &str, rect: Rect, color: Color32) {
        paint_symbol(&mut self.symbols, ui, name, rect, color);
    }
    fn save(&mut self) {
        self.settings.magnify = self.magnify;
        if self.settings.enabled("ampliacao", false) != self.magnify {
            self.settings
                .set_value("ampliacao", if self.magnify { "1" } else { "0" }.into());
        }
        self.settings.reduce_motion = self.reduced;
        if let Some(path) = &self.config_path {
            if let Err(e) = self.settings.save(path) {
                self.status = e;
            }
        }
    }
    fn launch(&mut self, id: &str) {
        if id == catalog::FINDER_ID {
            self.open_finder(None, false);
            return;
        }
        if id == catalog::SETTINGS_ID {
            self.open_settings(None);
            return;
        }
        if let Some(window) = self.windows.for_app(id).last() {
            if self.window_action.is_none() {
                self.window_action = Some(window_manager::request_action(WindowAction::Activate(
                    window.id,
                )));
            }
            return;
        }
        if let Some(app) = self.apps.iter().find(|a| a.id == id) {
            match app.launch() {
                Ok(()) => {
                    self.status.clear();
                    self.bounce = Some((id.into(), Instant::now()));
                }
                Err(e) => self.status = e,
            }
        }
    }
    fn glass(&self, ui: &egui::Ui, r: Rect, canvas: Rect, radius: f32, opacity: f32) {
        self.material(
            ui,
            r,
            canvas,
            GlassStyle {
                radius,
                opacity,
                ..Default::default()
            },
            Material::Clear,
        );
    }
    fn material(
        &self,
        ui: &egui::Ui,
        r: Rect,
        canvas: Rect,
        mut style: GlassStyle,
        material: Material,
    ) {
        style.dark = self.settings.dark;
        style.tint = match (material, self.settings.dark) {
            (Material::Controls, true) => [0.29, 0.29, 0.30, 0.31],
            (Material::Controls, false) => [0.27, 0.27, 0.28, 0.33],
            (Material::Spotlight, true) => [0.148, 0.148, 0.155, 0.81],
            (Material::Spotlight, false) => [0.986, 0.986, 0.99, 0.74],
            (Material::Clear, _) => style.tint,
        };
        style.min_frost = match material {
            Material::Spotlight => 10.0,
            Material::Controls => 4.5,
            _ => 0.0,
        };
        style.refraction = self.settings.number("liquid_refracao", 0.6).clamp(0.0, 1.0);
        style.tint_strength = self.settings.number("vidro_tinta", 0.5).clamp(0.0, 1.0);
        style.tinted = self.settings.value("liquid_estilo", "nitido") == "tingido";
        if self.settings.enabled("reduzir_transparencia", false) {
            ui.painter().rect_filled(
                r,
                style.radius,
                Color32::from_rgba_unmultiplied(
                    (style.tint[0] * 255.0) as u8,
                    (style.tint[1] * 255.0) as u8,
                    (style.tint[2] * 255.0) as u8,
                    (style.opacity * 255.0) as u8,
                ),
            );
            return;
        }
        if let Some(p) = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| r.contains(*p))
        {
            style.pointer = [(p.x - r.left()) / r.width(), (p.y - r.top()) / r.height()];
        }
        ui.painter()
            .add(GlassRenderer::glass(&self.renderer, r, canvas, style));
    }
    fn icon(&mut self, ui: &egui::Ui, app: &Application, r: Rect, opacity: f32) {
        self.icon_rotated(ui, app, r, opacity, 0.0);
    }
    fn icon_rotated(
        &mut self,
        ui: &egui::Ui,
        app: &Application,
        r: Rect,
        opacity: f32,
        angle: f32,
    ) {
        let theme = self.settings.theme();
        let path = self.icons.entry(app.id.clone()).or_insert_with(|| {
            let name = app.id.to_lowercase();
            let original = if name == catalog::FINDER_ID {
                Some("Finder")
            } else if name.contains("terminal") || name.contains("konsole") {
                Some("Terminal")
            } else if name.contains("control-center")
                || name.contains("systemsettings")
                || name == catalog::SETTINGS_ID
            {
                Some("Settings")
            } else if name.contains("calculator") {
                Some("Calculator")
            } else if name.contains("google-chrome") {
                Some("Google Chrome")
            } else if name.contains("firefox") {
                Some("Firefox")
            } else if name.contains("scale-browser") {
                Some("Safari")
            } else if name.contains("editor") {
                Some("TextEdit")
            } else {
                None
            };
            original
                .map(|n| {
                    let packs: &[&str] = match theme {
                        wacos_linux_preview::theme::Theme::Tahoe
                        | wacos_linux_preview::theme::Theme::GoldenGate => &["tahoe", "sequoia"],
                        wacos_linux_preview::theme::Theme::Sequoia => &["sequoia"],
                        wacos_linux_preview::theme::Theme::Leopard => {
                            &["leopard", "extra", "sequoia"]
                        }
                    };
                    packs
                        .iter()
                        .map(|pack| asset(&format!("icones/{pack}/{n}.png")))
                        .find(|p| p.exists())
                        .unwrap_or_else(|| asset(&format!("icones/sequoia/{n}.png")))
                })
                .filter(|p| p.exists())
                .or_else(|| app.icon_path(&self.icon_theme))
                .map(|p| format!("file://{}", p.display()))
        });
        if let Some(path) = path {
            egui::Image::from_uri(path.clone())
                .texture_options(
                    egui::TextureOptions::LINEAR
                        .with_mipmap_mode(Some(egui::TextureFilter::Nearest)),
                )
                .rotate(angle, vec2(0.5, 0.5))
                .tint(Color32::WHITE.gamma_multiply(opacity))
                .paint_at(ui, r);
        } else {
            ui.painter().rect_filled(
                r,
                12,
                Color32::from_rgb(94, 114, 210).gamma_multiply(opacity),
            );
            text(
                ui,
                r.center(),
                Align2::CENTER_CENTER,
                &app.name.chars().next().unwrap_or('?').to_string(),
                24.0,
                opacity,
            );
        }
    }
}
impl eframe::App for Shell {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let _trace = window_effects::ui_trace_span("root_update", ctx);
        self.green_menu.poll(ctx);
        if let Some(error) =
            self.dock_surface
                .poll(ctx, &self.window_effects, &mut self.window_zoom)
        {
            self.status = error;
        }
        self.window_effects.options(&self.settings);
        let dock_required = self.dock_surface.native()
            && wacos_linux_preview::dock_layout::DockPreferences::read(&self.settings).hide
                != wacos_linux_preview::dock_layout::HideMode::Disabled
            && !ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.window_effects
            .set_dock_stacking_required(dock_required);
        self.window_zoom.set_dock_required(dock_required);
        self.receive_finder_clipboard(ctx);
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        self.apply_settings();
        ctx.set_visuals(if self.settings.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        });
        let accent = settings_window::settings_accent(&self.settings, self.settings.dark);
        ctx.style_mut(|style| {
            let highlight = match self.settings.value("realce_texto", "0") {
                "1" => "azul",
                "2" => "roxo",
                "3" => "rosa",
                "4" => "vermelho",
                "5" => "laranja",
                "6" => "amarelo",
                "7" => "verde",
                "8" => "grafite",
                _ => self.settings.value("destaque", "azul"),
            };
            let color = wacos_linux_preview::dock_layout::accent(highlight, self.settings.dark);
            style.visuals.selection.bg_fill = Color32::from_rgb(
                (color[0] * 255.0) as u8,
                (color[1] * 255.0) as u8,
                (color[2] * 255.0) as u8,
            );
            style.visuals.widgets.active.bg_fill = Color32::from_rgb(
                (accent[0] * 255.0) as u8,
                (accent[1] * 255.0) as u8,
                (accent[2] * 255.0) as u8,
            );
        });
        self.poll_system(ctx);
        self.poll_control_details(ctx);
        self.control_services.poll(
            ctx,
            self.transition.panel == Panel::Controls,
            self.system_action.is_some(),
        );
        if let Some(backdrop) = &mut self.live_backdrop {
            if let Some(error) = backdrop.poll(ctx, &self.renderer) {
                if !error.is_empty()
                    || self.status.starts_with("实时桌面背景")
                    || self.status.starts_with("等待预览窗口")
                {
                    self.status = error;
                }
            }
        }
        if self.animate_background {
            if let Ok(mut renderer) = self.renderer.lock() {
                renderer.pan = [
                    (self.started.elapsed().as_secs_f32() * 0.5).sin() * 0.035,
                    0.0,
                ];
            }
            ctx.request_repaint();
        }
        if shortcut(ctx, egui::Key::Q) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if (self.transition.panel == Panel::Controls && self.control_edit.escape())
                || (matches!(self.transition.panel, Panel::Apps | Panel::Spotlight)
                    && self.spot_edit.escape())
            {
                ctx.request_repaint();
            } else if !self.query.is_empty()
                && matches!(self.transition.panel, Panel::Spotlight | Panel::Apps)
            {
                self.query.clear();
                self.selected = 0;
                self.spot_scroll = 0.0;
            } else if self.transition.panel == Panel::Apps {
                self.transition.panel = Panel::Spotlight;
                self.spot_category = None;
                self.focus_search = true;
            } else {
                self.transition.set_visible(false, self.reduced);
            }
        }
        if shortcut(ctx, egui::Key::Space) {
            self.toggle(Panel::Spotlight);
        }
        if shortcut(ctx, egui::Key::Num1) {
            self.toggle(Panel::Apps);
        }
        if shortcut(ctx, egui::Key::M) {
            self.magnify = !self.magnify;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F12)) {
            if let Some(dir) = &self.capture_dir {
                self.capture_sequence += 1;
                self.pending_capture =
                    Some(dir.join(format!("capture-{:03}.png", self.capture_sequence)));
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
        }
        let state = self.transition.sample(self.reduced);
        if !state.done {
            ctx.request_repaint();
        } else if !self.transition.animation.is_visible() {
            if self.transition.panel == Panel::Controls {
                self.control_edit.close();
            }
            self.transition.panel = Panel::None;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let canvas = ui.max_rect();
                ui.painter()
                    .add(GlassRenderer::background(&self.renderer, canvas));
                let desktop =
                    ui.interact(canvas, egui::Id::new("desktop-background"), Sense::click());
                self.menus(ui, canvas);
                match self.transition.panel {
                    Panel::Spotlight | Panel::Apps => self.spotlight(ui, canvas, state, dt),
                    Panel::Controls => self.controls(ui, canvas, state),
                    Panel::None => {}
                }
                if !self.dock_surface.native() {
                    self.dock_view(ui, canvas, dt, None);
                }
                if desktop.clicked() {
                    self.transition.set_visible(false, self.reduced);
                }
                if !self.status.is_empty() {
                    let r = Rect::from_center_size(canvas.center(), vec2(520.0, 44.0));
                    self.glass(ui, r, canvas, 14.0, 1.0);
                    text(
                        ui,
                        r.center(),
                        Align2::CENTER_CENTER,
                        &self.status,
                        12.0,
                        1.0,
                    );
                    if ui
                        .interact(r, egui::Id::new("dismiss-status"), Sense::click())
                        .clicked()
                    {
                        self.status.clear();
                    }
                }
            });
        self.show_settings_window(ctx);
        self.show_finder_windows(ctx);
        if let Some(error) = self.green_menu.update(ctx) {
            self.status = error;
        }
        if let Some(error) = self.window_effects.update(ctx) {
            self.status = error;
        }
        if self.reduced || self.window_effects.overlay_for_stacking().is_some() {
            self.window_zoom.finish(ctx);
        }
        self.window_zoom.update(
            ctx,
            self.settings_window
                .as_ref()
                .is_some_and(|window| window.open)
                && !self.reduced,
        );
        // Service capture/first-paint acknowledgements before publishing the
        // Dock's Genie stacking reference in this same native event-loop pass.
        self.show_dock_window(ctx);
        if self.settings.magnify != self.magnify || self.settings.reduce_motion != self.reduced {
            self.save();
        }
        if let Some(layout) = self.control_edit.take_saved_layout() {
            self.settings.control_layout = Some(layout);
            self.save();
        }
        if self.screenshot.is_some()
            && !self.screenshot_requested
            && self.started.elapsed() > Duration::from_secs(2)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            self.screenshot_requested = true;
        }
        for event in ctx.input(|i| i.events.clone()) {
            if let egui::Event::Screenshot { image, .. } = event {
                let exit_after = self.pending_capture.is_none();
                if let Some(path) = self
                    .pending_capture
                    .take()
                    .or_else(|| self.screenshot.take())
                {
                    let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                    if let Err(e) = image::save_buffer(
                        &path,
                        &bytes,
                        image.width() as u32,
                        image.height() as u32,
                        image::ColorType::Rgba8,
                    ) {
                        eprintln!("screenshot: {e}");
                    }
                    if exit_after {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }
        if self.screenshot.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if let Some(limit) = self.quit_after {
            if self.started.elapsed() >= limit {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(limit.saturating_sub(self.started.elapsed()));
            }
        }
        ctx.request_repaint_after(Duration::from_secs(30));
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.green_menu.destroy();
        self.dock_surface.destroy();
        self.window_zoom.destroy();
        self.window_effects.destroy();
        if let Some(finder) = &mut self.finder {
            finder.destroy_all();
        }
        if let Ok(mut r) = self.renderer.lock() {
            r.destroy();
        }
        if let Some(window) = &mut self.settings_window {
            if let Ok(mut renderer) = window.renderer.lock() {
                renderer.destroy();
            }
            if let Some(renderer) = &window.scroll_renderer {
                if let Ok(mut renderer) = renderer.lock() {
                    renderer.destroy();
                }
            }
        }
    }
}
fn shortcut(ctx: &egui::Context, key: egui::Key) -> bool {
    // Match modifiers attached to the key event. The current modifier state can
    // already be released when a quick chord arrives within a single frame.
    ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, key))
}
fn local_hour() -> u8 {
    gio::glib::DateTime::now_local()
        .map(|time| time.hour() as u8)
        .unwrap_or(12)
}
fn text(ui: &egui::Ui, position: egui::Pos2, align: Align2, value: &str, size: f32, opacity: f32) {
    ui.painter().text(
        position,
        align,
        value,
        FontId::proportional(size),
        Color32::WHITE.gamma_multiply(opacity),
    );
}
fn search_glyph(ui: &egui::Ui, c: egui::Pos2, r: f32, color: Color32) {
    ui.painter()
        .circle_stroke(c - vec2(2.0, 2.0), r, Stroke::new(1.5, color));
    ui.painter().line_segment(
        [c + vec2(r * 0.55, r * 0.55), c + vec2(r * 1.2, r * 1.2)],
        Stroke::new(1.5, color),
    );
}
fn short_name(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}
fn main() -> eframe::Result {
    let mut panel = Panel::None;
    let mut screenshot = None;
    let mut quit_after = None;
    let mut fullscreen = false;
    let mut appearance = None;
    let mut animate_background = false;
    let mut capture_dir = None;
    let mut live_backdrop = false;
    let mut settings_page = None;
    let mut finder_location = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--finder" => {
                finder_location = args.next();
                if finder_location.is_none() {
                    eprintln!("--finder needs a path or URI");
                    std::process::exit(2);
                }
            }
            "--settings" => {
                settings_page = Some(wacos_linux_preview::settings_model::PageId::Appearance)
            }
            "--settings-page" => {
                let page = args
                    .next()
                    .as_deref()
                    .and_then(wacos_linux_preview::settings_model::PageId::from_id);
                if page.is_none() {
                    eprintln!("--settings-page needs aparencia, dock, personalizar_dock, central or transparencia");
                    std::process::exit(2);
                }
                settings_page = page;
            }
            "--scene" => {
                panel = match args.next().as_deref() {
                    Some("controls") => Panel::Controls,
                    Some("apps") => Panel::Apps,
                    Some("spotlight") => Panel::Spotlight,
                    _ => Panel::None,
                }
            }
            "--screenshot" => screenshot = args.next().map(PathBuf::from),
            "--capture-dir" => capture_dir = args.next().map(PathBuf::from),
            "--quit-after-ms" => {
                quit_after = args
                    .next()
                    .and_then(|s| s.parse().ok())
                    .map(Duration::from_millis)
            }
            "--fullscreen" => fullscreen = true,
            "--animate-background" => animate_background = true,
            "--live-backdrop" => live_backdrop = true,
            "--appearance" => {
                appearance = match args.next().as_deref() {
                    Some("dark") => Some(true),
                    Some("light") => Some(false),
                    _ => {
                        eprintln!("--appearance needs dark or light");
                        std::process::exit(2)
                    }
                };
            }
            "--list-apps" => {
                let apps: Vec<_> = catalog::discover()
                    .into_iter()
                    .chain(std::iter::once(Application::settings()))
                    .chain(std::iter::once(Application::finder()))
                    .map(|a| serde_json::json!({"id":a.id,"name":a.name}))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&apps).expect("JSON"));
                return Ok(());
            }
            "--help" => {
                println!("WacOS Linux\n--scene desktop|controls|apps|spotlight\n--appearance dark|light\n--settings (open built-in Settings)\n--finder PATH_OR_URI (open built-in Finder)\n--settings-page aparencia|dock|personalizar_dock|central|transparencia\n--fullscreen\n--live-backdrop (experimental X11 window sampling)\n--animate-background (wallpaper sampling diagnostic)\n--screenshot PATH (capture desktop once and exit)\n--capture-dir DIR (F12 saves the focused viewport without closing)\n--quit-after-ms N\n--list-apps\nCtrl+Space: Spotlight; Ctrl+1: Apps; Ctrl+M: Dock magnification; Ctrl+Q: quit\nIn Settings: Ctrl+W / Ctrl+Q close only Settings");
                return Ok(());
            }
            _ => {
                eprintln!("Unknown argument {arg}");
                std::process::exit(2);
            }
        }
    }
    if live_backdrop && animate_background {
        eprintln!("--live-backdrop and --animate-background cannot be combined");
        std::process::exit(2);
    }
    eframe::run_native(
        "WacOS Linux",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("WacOS Linux")
                // Glow selects one shared GL config from ROOT. Child windows
                // also need its alpha visual for their transparent corners and
                // Genie overlay, even though the desktop paints an opaque fill.
                .with_transparent(true)
                .with_inner_size([1280.0, 800.0])
                .with_min_inner_size([850.0, 600.0])
                .with_fullscreen(fullscreen),
            renderer: eframe::Renderer::Glow,
            centered: true,
            ..Default::default()
        },
        Box::new(move |cc| {
            Shell::new(
                cc,
                LaunchOptions {
                    panel,
                    screenshot,
                    quit_after,
                    appearance,
                    animate_background,
                    capture_dir,
                    live_backdrop,
                    settings_page,
                    finder_location,
                },
            )
            .map(|s| Box::new(s) as Box<dyn eframe::App>)
            .map_err(|e| e.into())
        }),
    )
}

fn paint_symbol(
    symbols: &mut HashMap<String, egui::ImageSource<'static>>,
    ui: &egui::Ui,
    name: &str,
    rect: Rect,
    color: Color32,
) {
    let source = symbols.entry(name.into()).or_insert_with(|| {
        let path = if name == "bluetooth" {
            "icones/menubar/bluetooth.svg".to_string()
        } else {
            format!("icones/simbolos/{name}.svg")
        };
        let svg = std::fs::read_to_string(asset(&path))
            .unwrap_or_default()
            .replace("'black'", "'white'")
            .replace("\"black\"", "\"white\"")
            .replace("#000000", "#ffffff");
        egui::ImageSource::Bytes {
            uri: format!("bytes://wacos/{name}.svg").into(),
            bytes: svg.into_bytes().into(),
        }
    });
    egui::Image::new(source.clone())
        .tint(color)
        .paint_at(ui, rect);
}

#[cfg(test)]
mod input_tests {
    use super::*;
    #[test]
    fn a_shortcut_survives_modifier_release_in_the_same_frame() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            modifiers: egui::Modifiers::NONE,
            events: vec![
                egui::Event::Key {
                    key: egui::Key::Q,
                    physical_key: Some(egui::Key::Q),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::CTRL,
                },
                egui::Event::Key {
                    key: egui::Key::Q,
                    physical_key: Some(egui::Key::Q),
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::CTRL,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            assert!(!ctx.input(|i| i.modifiers.ctrl));
            assert!(shortcut(ctx, egui::Key::Q));
            assert!(!shortcut(ctx, egui::Key::Q));
        });
    }
}
