//! Native built-in Settings window. Only this viewport's traffic lights close,
//! minimize or maximize it; the desktop preview stays alive.
use super::scroll_glass::{RoundedClip, SceneStyle, ScrollRenderer};
use super::settings_content::{ContentScene, SettingsContent};
use super::*;
use wacos_linux_preview::{
    settings_model::{self as model, Action, PageId},
    theme::{self, Theme},
};

pub(super) fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("wacos-settings-window")
}

/// Native geometry is observational state. Repeating it as a new viewport
/// request feeds asynchronous ConfigureNotify results back into move/resize
/// commands (notably the temporary first-frame origin at 0,0 on X11).
/// Keep one creation request for each open lifetime; reopen from the latest
/// observation, and persist observed size rather than the creation request.
struct SettingsGeometry {
    position: Option<egui::Pos2>,
    size: egui::Vec2,
    requested: Option<Rect>,
}
impl SettingsGeometry {
    fn new(size: egui::Vec2) -> Self {
        Self {
            position: None,
            size,
            requested: None,
        }
    }
    fn builder(&mut self, monitor: egui::Vec2) -> egui::ViewportBuilder {
        if self.position.is_none() {
            self.size = self
                .size
                .min(vec2(monitor.x.max(680.0), (monitor.y - 60.0).max(420.0)));
            self.position = Some(pos2(
                ((monitor.x - self.size.x) / 2.0).max(0.0),
                ((monitor.y - self.size.y) / 2.0 - 20.0).max(0.0),
            ));
        }
        let requested = *self
            .requested
            .get_or_insert_with(|| Rect::from_min_size(self.position.unwrap(), self.size));
        egui::ViewportBuilder::default()
            .with_title("系统设置 — WacOS")
            .with_inner_size(requested.size())
            .with_min_inner_size([680.0, 420.0])
            .with_position(requested.min)
            .with_decorations(false)
            .with_transparent(true)
    }
    /// Return whether the actual client size needs persistence. The builder
    /// position is an OUTER position; use that observation when available.
    fn observe(&mut self, inner: Rect, outer: Option<Rect>) -> bool {
        let resized = self.size != inner.size();
        self.size = inner.size();
        self.position = Some(outer.map_or(inner.min, |rect| rect.min));
        resized
    }
    fn closed(&mut self) {
        self.requested = None;
    }
}

pub(super) struct SettingsWindow {
    pub(super) open: bool,
    pub(super) renderer: Arc<Mutex<GlassRenderer>>,
    pub(super) scroll_renderer: Option<Arc<Mutex<ScrollRenderer>>>,
    content: SettingsContent,
    page: PageId,
    history: Vec<PageId>,
    history_index: usize,
    query: String,
    side_scroll: f32,
    focus_requested: bool,
    geometry: SettingsGeometry,
    preview_dark: bool,
    average: [f32; 3],
    live: Option<desktop_backdrop::LiveBackdrop>,
    save_pending: bool,
    pointer_down: bool,
    last_save: Instant,
    capture_sequence: usize,
    pending_capture: Option<PathBuf>,
    capture_request: Option<Receiver<Result<egui::ColorImage, String>>>,
    message: String,
    green_hover: wacos_linux_preview::window_layout::HoverTrigger,
    green_input_frame: Option<u64>,
}
impl SettingsWindow {
    pub(super) fn new(
        cc: &eframe::CreationContext<'_>,
        gl: Arc<eframe::glow::Context>,
        settings: &Settings,
        pixels: &image::RgbaImage,
        start: Option<PageId>,
    ) -> Result<Self, String> {
        let page = start
            .or_else(|| PageId::from_id(settings.value("ajustes_pagina", "aparencia")))
            .unwrap_or(PageId::Appearance);
        let metrics = settings.theme().metrics();
        let mut content = SettingsContent::default();
        content.set_preview_texture(preview_texture(&cc.egui_ctx, pixels));
        let renderer = Arc::new(Mutex::new(GlassRenderer::new(Arc::clone(&gl), pixels)?));
        let (scroll_renderer, message) = match ScrollRenderer::new(gl) {
            Ok(renderer) => (Some(Arc::new(Mutex::new(renderer))), String::new()),
            Err(error) => {
                eprintln!("Settings scroll renderer: {error}");
                (None, "滚动模糊暂不可用".into())
            }
        };
        Ok(Self {
            open: start.is_some(),
            renderer,
            scroll_renderer,
            content,
            page,
            history: vec![page],
            history_index: 0,
            query: String::new(),
            side_scroll: 0.0,
            focus_requested: start.is_some(),
            geometry: SettingsGeometry::new(vec2(
                settings
                    .number("settings_window_width", metrics.initial_size[0])
                    .clamp(680.0, 2000.0),
                settings
                    .number("settings_window_height", metrics.initial_size[1])
                    .clamp(420.0, 1600.0),
            )),
            preview_dark: settings.dark,
            average: average_color(pixels),
            live: None,
            save_pending: false,
            pointer_down: false,
            last_save: Instant::now(),
            capture_sequence: 0,
            pending_capture: None,
            capture_request: None,
            message,
            green_hover: Default::default(),
            green_input_frame: None,
        })
    }
    fn scene(
        &self,
        canvas: Rect,
        slot: usize,
        paint_rect: Rect,
        style: SceneStyle,
    ) -> Option<ContentScene> {
        let renderer = self.scroll_renderer.as_ref()?;
        if renderer.lock().ok()?.last_error.is_some() {
            return None;
        }
        Some(ContentScene {
            paint_rect,
            begin: ScrollRenderer::begin(renderer, canvas, slot),
            end: ScrollRenderer::end(renderer, canvas, slot, style),
        })
    }
    fn navigate(&mut self, page: PageId) {
        if self.page == page {
            return;
        }
        self.history.truncate(self.history_index + 1);
        self.history.push(page);
        self.history_index += 1;
        self.page = page;
        self.content.reset_scroll();
        self.save_pending = true;
    }
    fn history(&mut self, forward: bool) {
        if forward && self.history_index + 1 < self.history.len() {
            self.history_index += 1;
        } else if !forward && self.history_index > 0 {
            self.history_index -= 1;
        } else {
            return;
        }
        self.page = self.history[self.history_index];
        self.content.reset_scroll();
        self.save_pending = true;
    }
}
impl Shell {
    pub(super) fn settings_is_open(&self) -> bool {
        self.settings_window
            .as_ref()
            .is_some_and(|window| window.open)
    }
    pub(super) fn open_settings(&mut self, page: Option<PageId>) {
        if let Some(window) = &mut self.settings_window {
            if let Some(page) = page {
                window.navigate(page);
            }
            if !window.open {
                window.geometry.closed();
            }
            window.open = true;
            window.focus_requested = true;
        }
        self.status.clear();
    }
    pub(super) fn apply_settings(&mut self) {
        let dark = self.settings.effective_dark(local_hour());
        self.settings.dark = dark;
        self.magnify = self.settings.enabled("ampliacao", self.settings.magnify);
        self.settings.magnify = self.magnify;
        if self.applied_dark != dark {
            match wallpaper(dark) {
                Ok(image) => {
                    if self.live_backdrop.is_none() {
                        if let Ok(mut renderer) = self.renderer.lock() {
                            renderer.update_background(&image);
                        }
                    }
                    self.applied_dark = dark;
                }
                Err(error) => self.status = error,
            }
        }
        let theme = self.settings.theme();
        if theme != self.applied_theme {
            self.icons.clear();
            self.applied_theme = theme;
        }
    }
    pub(super) fn show_settings_window(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.settings_window.take() else {
            return;
        };
        if !window.open {
            window.green_hover.cancel();
            self.green_menu.cancel(ctx);
            self.window_zoom.cancel(ctx);
            self.window_effects
                .forget(super::window_effects::WindowKey::Viewport(viewport_id()));
            window.live = None;
            window.geometry.closed();
            self.settings_window = Some(window);
            return;
        }
        if window.preview_dark != self.settings.dark {
            if let Ok(pixels) = wallpaper(self.settings.dark) {
                window
                    .content
                    .set_preview_texture(preview_texture(ctx, &pixels));
                window.average = average_color(&pixels);
                if window.live.is_none() {
                    if let Ok(mut renderer) = window.renderer.lock() {
                        renderer.update_background(&pixels);
                    }
                }
                window.preview_dark = self.settings.dark;
            }
        }
        if self.live_backdrop.is_some() && window.live.is_none() {
            window.live = wallpaper(self.settings.dark)
                .ok()
                .and_then(|pixels| desktop_backdrop::LiveBackdrop::new(pixels).ok());
        }
        window.content.capabilities = settings_capabilities();
        let monitor = ctx
            .input(|i| i.viewport().monitor_size)
            .unwrap_or(vec2(1280.0, 800.0));
        let builder = window.geometry.builder(monitor);
        ctx.show_viewport_immediate(viewport_id(), builder, |ctx, class| {
            if class == egui::ViewportClass::Embedded {
                window.message = "当前窗口后端不支持独立设置窗口".into();
                window.open = false;
                return;
            }
            let _trace = window_effects::ui_trace_span("settings_native_ui", ctx);
            self.window_effects
                .observe(ctx, catalog::SETTINGS_ID, "系统设置 — WacOS".into());
            if ctx.input(|i| i.viewport().close_requested()) {
                window.open = false;
            }
            if shortcut(ctx, egui::Key::W) || shortcut(ctx, egui::Key::Q) {
                window.open = false;
            }
            if window.focus_requested {
                if !self.window_effects.restore(
                    super::window_effects::WindowKey::Viewport(viewport_id()),
                    None,
                ) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                window.focus_requested = false;
            }
            if let Some(live) = &mut window.live {
                if let Some(error) = live.poll(ctx, &window.renderer) {
                    window.message = error;
                }
            }
            let (inner, outer) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().outer_rect));
            if let Some(inner) = inner {
                window.save_pending |= window.geometry.observe(inner, outer);
            }
            self.settings_green_hover(ctx, &mut window);
            // The screenshot owns the visuals during zoom preparation. Keep
            // input responsive, including a second click before the animation
            // has released the real window.
            let paint = ctx.input(|i| {
                let interaction = i.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::PointerButton { .. } | egui::Event::Key { .. }
                    )
                });
                (i.viewport().minimized != Some(true)
                    && (!self.window_zoom.holds_settings_content() || interaction))
                    || (self.capture_dir.is_some() && i.key_pressed(egui::Key::F12))
            });
            if paint {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| self.paint_settings_window(ui, &mut window));
            }
            window.pointer_down = ctx.input(|i| i.pointer.any_down());
            self.settings_capture(ctx, &mut window);
            if window.open {
                self.window_zoom.settings_frame(ctx);
            }
        });
        if window.save_pending
            && (!window.pointer_down || window.last_save.elapsed() >= Duration::from_millis(120))
        {
            self.settings
                .set_value("ajustes_pagina", window.page.id().into());
            self.settings.set_value(
                "settings_window_width",
                format!("{:.0}", window.geometry.size.x),
            );
            self.settings.set_value(
                "settings_window_height",
                format!("{:.0}", window.geometry.size.y),
            );
            self.apply_settings();
            self.save();
            window.last_save = Instant::now();
            window.save_pending = false;
            ctx.request_repaint();
        }
        if !window.open {
            window.green_hover.cancel();
            self.green_menu.cancel(ctx);
            self.window_zoom.cancel(ctx);
            self.window_effects
                .forget(super::window_effects::WindowKey::Viewport(viewport_id()));
            window.live = None;
            window.geometry.closed();
        }
        self.settings_window = Some(window);
    }
    fn paint_settings_window(&mut self, ui: &mut egui::Ui, window: &mut SettingsWindow) {
        let canvas = ui.max_rect();
        if window.scroll_renderer.as_ref().is_some_and(|renderer| {
            renderer
                .lock()
                .is_ok_and(|renderer| renderer.last_error.is_some())
        }) {
            window.message = "滚动模糊暂不可用，正在使用普通滚动显示".into();
        }
        let theme = self.settings.theme();
        let metrics = theme.metrics();
        let dark = self.settings.dark && theme.supports_dark();
        let focused = ui.input(|i| i.viewport().focused.unwrap_or(true));
        let accent = settings_accent(&self.settings, dark);
        let palette = theme
            .modern_palette(dark, focused, accent)
            .unwrap_or_else(|| {
                Theme::Sequoia
                    .modern_palette(false, focused, accent)
                    .unwrap()
            });
        let mut content_color = palette.content;
        if theme == Theme::Tahoe && self.settings.enabled("tingir_janelas", true) {
            content_color = theme::wallpaper_tinted(content_color, window.average, dark);
        }
        let radius = if ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
            0.0
        } else {
            metrics.window_radius.unwrap_or(8.0)
        };
        ui.painter()
            .rect_filled(canvas, radius, color(content_color));
        let side = if theme == Theme::Leopard {
            215.0
        } else {
            metrics.sidebar_width
        };
        if settings_title_input(ui, canvas, theme, side) {
            window.green_hover.cancel();
            self.window_zoom.toggle(ui.ctx(), !self.reduced);
        }
        if theme == Theme::Tahoe {
            let sidebar = Rect::from_min_max(
                canvas.min + vec2(7.0, 7.0),
                pos2(
                    canvas.left() + side - 1.0,
                    canvas.top() + (canvas.height() - 7.0).floor(),
                ),
            );
            // ajustes uses comum::tahoe's native backdrop, face, application
            // overlay and panel rim, including the nearly opaque reduce mode.
            // Shell liquid-glass tint/refraction preferences do not drive it.
            let face_alpha = if self.settings.enabled("reduzir_transparencia", false) {
                0.97
            } else if dark {
                0.74
            } else {
                0.71
            };
            ui.painter().add(GlassRenderer::glass(
                &window.renderer,
                sidebar,
                canvas,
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
                Rect::from_min_size(canvas.min, vec2(side, canvas.height())),
                egui::CornerRadius {
                    nw: radius as u8,
                    sw: radius as u8,
                    ne: 0,
                    se: 0,
                },
                color(palette.sidebar),
            );
            ui.painter().line_segment(
                [pos2(side, 0.0), pos2(side, canvas.bottom())],
                Stroke::new(1.0, color(palette.divider)),
            );
        }
        let mut y = if window.query.is_empty() {
            metrics.account_y + 60.0
        } else {
            metrics.search_y + 42.0
        };
        let hit_clip = Rect::from_min_max(
            pos2(0.0, metrics.search_y + 28.0 + 6.0),
            pos2(side, canvas.bottom()),
        );
        let scroll_effects = matches!(theme, Theme::Tahoe | Theme::GoldenGate);
        let panel = if theme == Theme::GoldenGate {
            Rect::from_min_max(canvas.min, pos2(side - 0.5, canvas.bottom()))
        } else {
            Rect::from_min_max(pos2(7.0, 7.0), pos2(side - 1.0, canvas.bottom() - 7.0))
        };
        let sidebar_scene = scroll_effects
            .then(|| {
                window.scene(
                    canvas,
                    1,
                    Rect::from_min_max(
                        pos2(0.0, panel.top()),
                        pos2(
                            side,
                            canvas.bottom() - if theme == Theme::Tahoe { 9.0 } else { 0.0 },
                        ),
                    ),
                    SceneStyle {
                        area: panel,
                        band: metrics.search_y + 28.0 + 12.0 - panel.top(),
                        fade: [0.0; 4],
                        clip: Some(RoundedClip {
                            rect: canvas,
                            radius,
                        }),
                    },
                )
            })
            .flatten();
        let clip = sidebar_scene
            .as_ref()
            .map_or(hit_clip, |scene| scene.paint_rect);
        let mut rows = Vec::new();
        let mut previous = None;
        let query = window.query.to_lowercase();
        for item in model::sidebar_items() {
            if !query.is_empty()
                && !sidebar_matches(
                    &item,
                    &query,
                    &self.settings,
                    theme,
                    &window.content.capabilities,
                )
            {
                continue;
            }
            if query.is_empty() && previous.is_some_and(|group| group != item.group) {
                y += 12.0;
            }
            let row = Rect::from_min_max(
                pos2(if theme == Theme::Tahoe { 13.0 } else { 10.0 }, y),
                pos2(
                    side - if theme == Theme::Tahoe { 8.0 } else { 10.0 },
                    y + metrics.sidebar_row_height.max(28.0),
                ),
            );
            y += row.height();
            previous = Some(item.group);
            rows.push((item, row));
        }
        let max_scroll = (y + 12.0 - canvas.bottom()).max(0.0);
        // Source wheel routing includes the account/search region. Unlike the
        // content panel, the original sidebar scroll has no smoothing spring.
        if ui.input(|i| {
            i.pointer
                .hover_pos()
                .is_some_and(|p| p.x < side && canvas.contains(p))
        }) {
            let delta = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::MouseWheel {
                            unit,
                            delta,
                            modifiers,
                        } if !modifiers.ctrl && !modifiers.command => Some(match unit {
                            egui::MouseWheelUnit::Line => delta.y * 48.0,
                            egui::MouseWheelUnit::Point => delta.y,
                            egui::MouseWheelUnit::Page => delta.y * (canvas.height() - 40.0),
                        }),
                        _ => None,
                    })
                    .sum::<f32>()
            });
            window.side_scroll -= delta;
        }
        window.side_scroll = window.side_scroll.clamp(0.0, max_scroll);
        if let Some(scene) = &sidebar_scene {
            ui.painter().add(scene.begin.clone());
        }
        let mut list = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("settings-sidebar")
                .max_rect(clip),
        );
        list.set_clip_rect(clip);
        if window.query.is_empty() {
            let center = pos2(30.0, (metrics.account_y - window.side_scroll) + 25.0);
            list.painter()
                .circle_filled(center, 17.0, color(palette.control));
            self.symbol(
                &list,
                "person.fill",
                Rect::from_center_size(center, vec2(24.0, 24.0)),
                color(palette.secondary_text),
            );
            let user = gio::glib::user_name().to_string_lossy().to_string();
            label(
                &list,
                Rect::from_min_size(
                    pos2(54.0, (metrics.account_y - window.side_scroll) + 8.0),
                    vec2(side - 64.0, 18.0),
                ),
                &user,
                13.0,
                color(palette.text),
            );
            label(
                &list,
                Rect::from_min_size(
                    pos2(54.0, (metrics.account_y - window.side_scroll) + 25.0),
                    vec2(side - 64.0, 16.0),
                ),
                "Linux 账户",
                11.0,
                color(palette.secondary_text),
            );
        }
        for (item, row) in rows {
            let row = row.translate(vec2(0.0, -window.side_scroll));
            if !row.intersects(clip) {
                continue;
            }
            let selected = item.page
                == Some(match window.page {
                    PageId::CustomizeDock => PageId::DesktopDock,
                    PageId::Transparency => PageId::Appearance,
                    page => page,
                });
            if selected {
                list.painter().rect_filled(
                    row,
                    if theme == Theme::Sequoia { 6.0 } else { 9.0 },
                    color(palette.selection),
                );
            }
            let icon = Rect::from_min_size(pos2(14.0, row.center().y - 10.0), vec2(20.0, 20.0));
            list.painter().rect_filled(
                icon,
                5.0,
                Color32::from_rgb(
                    (item.color >> 16) as u8,
                    (item.color >> 8) as u8,
                    item.color as u8,
                ),
            );
            self.control_symbol(
                &list,
                item.symbol,
                icon.shrink(3.0),
                Color32::WHITE.gamma_multiply(if item.page.is_some() { 1.0 } else { 0.55 }),
            );
            label(
                &list,
                Rect::from_min_max(pos2(42.0, row.top()), pos2(side - 14.0, row.bottom())),
                item.label,
                13.0,
                color(if selected {
                    palette.selection_text
                } else {
                    palette.text
                })
                .gamma_multiply(if item.page.is_some() { 1.0 } else { 0.5 }),
            );
            let response = list.interact(
                row.intersect(hit_clip),
                egui::Id::new(("settings-sidebar-item", item.id)),
                if item.page.is_some() {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            if response.clicked() {
                if let Some(page) = item.page {
                    window.navigate(page);
                }
            }
            if let Some(reason) = item.disabled_reason {
                response.on_hover_text(reason);
            }
        }
        if let Some(scene) = sidebar_scene {
            ui.painter().add(scene.end);
        }
        let content_area = Rect::from_min_max(pos2(side + 0.5, 0.0), canvas.max);
        let content_scene = scroll_effects
            .then(|| {
                window.scene(
                    canvas,
                    0,
                    content_area,
                    SceneStyle {
                        area: content_area,
                        band: metrics.toolbar_height + 10.0,
                        fade: [
                            palette.content[0],
                            palette.content[1],
                            palette.content[2],
                            0.9,
                        ],
                        clip: Some(RoundedClip {
                            rect: canvas,
                            radius,
                        }),
                    },
                )
            })
            .flatten();
        let content_has_scene = content_scene.is_some();
        let result = window.content.show(
            ui,
            Rect::from_min_max(pos2(side, metrics.toolbar_height), canvas.max),
            &mut self.settings,
            window.page,
            theme,
            dark,
            content_scene,
        );
        if result.changed {
            window.save_pending = true;
        }
        if let Some(page) = result.navigate {
            window.navigate(page);
        }
        if let Some(action) = result.action {
            match action {
                Action::RestoreDockDefaults => {
                    model::restore_dock_defaults(&mut self.settings);
                    window.save_pending = true;
                }
                _ => window.message = "此操作尚未接入当前桌面".into(),
            }
        }
        if !content_has_scene && window.content.scroll_offset() > 1.0 {
            ui.painter().rect_filled(
                Rect::from_min_max(
                    pos2(side, metrics.toolbar_height - 1.0),
                    pos2(canvas.right(), metrics.toolbar_height),
                ),
                0,
                Color32::from_black_alpha(if dark { 128 } else { 26 }),
            );
        }
        self.settings_lights(ui, window, theme, focused);
        let nav = Rect::from_min_size(pos2(side + 10.0, 8.0), vec2(72.0, 34.0));
        if matches!(theme, Theme::Tahoe | Theme::GoldenGate) {
            ui.painter().rect_filled(
                nav,
                17.0,
                Color32::from_white_alpha(if dark { 18 } else { 80 }),
            );
            ui.painter().line_segment(
                [pos2(side + 46.0, 17.0), pos2(side + 46.0, 33.0)],
                Stroke::new(1.0, color(palette.line)),
            );
        }
        for (forward, x, enabled) in [
            (false, side + 28.0, window.history_index > 0),
            (
                true,
                side + 64.0,
                window.history_index + 1 < window.history.len(),
            ),
        ] {
            let hit = Rect::from_center_size(pos2(x, 25.0), vec2(30.0, 30.0));
            chevron(
                ui,
                pos2(x, 25.0),
                forward,
                color(palette.text).gamma_multiply(if enabled { 0.9 } else { 0.28 }),
            );
            if ui
                .interact(
                    hit,
                    egui::Id::new(("settings-history", forward)),
                    if enabled {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                )
                .clicked()
            {
                window.history(forward);
            }
        }
        label(
            ui,
            Rect::from_min_max(
                pos2(
                    side + if theme == Theme::Sequoia { 88.0 } else { 94.0 },
                    0.0,
                ),
                pos2(canvas.right() - 20.0, 50.0),
            ),
            window.page.title(),
            15.0,
            color(palette.text),
        );
        let search = if theme == Theme::Tahoe {
            Rect::from_min_max(pos2(15.0, 50.0), pos2(side - 9.0, 82.0))
        } else if theme == Theme::GoldenGate {
            Rect::from_min_max(
                pos2(10.0, metrics.search_y - 1.0),
                pos2(side - 10.0, metrics.search_y + 28.0),
            )
        } else {
            Rect::from_min_max(
                pos2(10.0, metrics.search_y),
                pos2(side - 10.0, metrics.search_y + 28.0),
            )
        };
        let search_radius = if scroll_effects {
            search.height() / 2.0
        } else {
            6.0
        };
        if scroll_effects {
            // Original floating search capsule: three slight shadows, gray
            // translucent fill and a one-point inner highlight over the scene.
            for k in (1..=3).rev() {
                let k = k as f32;
                ui.painter().rect_filled(
                    Rect::from_min_max(
                        search.min + vec2(-k * 0.5, k * 0.5),
                        search.max + vec2(k * 0.5, k),
                    ),
                    search_radius + k * 0.5,
                    color([0.0, 0.0, 0.0, if dark { 0.05 } else { 0.025 }]),
                );
            }
            ui.painter().rect_filled(
                search,
                search_radius,
                color(if dark {
                    [0.3, 0.3, 0.32, 0.55]
                } else {
                    [0.9, 0.9, 0.92, 0.62]
                }),
            );
            ui.painter().rect_stroke(
                search.shrink(0.5),
                search_radius - 0.5,
                Stroke::new(1.0, color([1.0, 1.0, 1.0, if dark { 0.12 } else { 0.75 }])),
                egui::StrokeKind::Middle,
            );
        } else {
            ui.painter().rect_filled(
                search,
                search_radius,
                color(if dark {
                    [1.0, 1.0, 1.0, 0.07]
                } else {
                    [0.0, 0.0, 0.0, 0.055]
                }),
            );
        }
        self.control_symbol(
            ui,
            "magnifyingglass",
            Rect::from_min_max(
                search.min + vec2(8.0, 8.0),
                pos2(search.left() + 20.0, search.bottom() - 8.0),
            ),
            color(palette.secondary_text),
        );
        let response = ui.put(
            Rect::from_min_max(search.min + vec2(26.0, 0.0), search.max - vec2(8.0, 0.0)),
            egui::TextEdit::singleline(&mut window.query)
                .id(egui::Id::new("settings-search"))
                .font(FontId::proportional(13.0))
                .hint_text("搜索")
                .frame(false)
                .margin(egui::Margin::ZERO)
                .vertical_align(egui::Align::Center)
                .text_color(color(palette.text)),
        );
        if response.changed() {
            window.side_scroll = 0.0;
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                search.expand(1.5),
                search_radius + 1.5,
                Stroke::new(3.0, color(accent).gamma_multiply(0.55)),
                egui::StrokeKind::Middle,
            );
        }
        if !window.message.is_empty() {
            label(
                ui,
                Rect::from_min_size(
                    pos2(side + 20.0, canvas.bottom() - 25.0),
                    vec2(canvas.width() - side - 40.0, 20.0),
                ),
                &window.message,
                11.0,
                Color32::from_rgb(218, 117, 68),
            );
        }
        settings_resize(ui, canvas);
    }
    fn settings_lights(
        &mut self,
        ui: &egui::Ui,
        window: &mut SettingsWindow,
        theme: Theme,
        active: bool,
    ) {
        // ajustes/main.rs:2971 uses one region for colors and all three glyphs.
        let hover_group = wacos_linux_preview::traffic_lights::Group::Settings.hovered(ui);
        for (index, center) in theme::MODERN_TRAFFIC_LIGHT_CENTERS.iter().enumerate() {
            let center = pos2(center[0], center[1]);
            let hit = Rect::from_center_size(center, vec2(18.0, 18.0));
            ui.interact(
                hit,
                egui::Id::new(("settings-light", index)),
                Sense::click(),
            );
            let fill = if !active && !hover_group {
                if self.settings.dark {
                    [1.0, 1.0, 1.0, 0.18]
                } else {
                    [0.0, 0.0, 0.0, 0.16]
                }
            } else if self.settings.value("destaque", "azul") == "grafite" {
                theme::TRAFFIC_LIGHT_GRAPHITE
            } else {
                theme::TRAFFIC_LIGHT_COLORS[index]
            };
            ui.painter().circle_filled(center, 7.0, color(fill));
            if matches!(theme, Theme::GoldenGate | Theme::Leopard) {
                ui.painter().circle_filled(
                    center - vec2(0.0, 2.0),
                    4.4,
                    Color32::from_white_alpha(80),
                );
            }
            if hover_group {
                let stroke = Stroke::new(1.1, Color32::from_black_alpha(150));
                ui.painter().line_segment(
                    [
                        center - vec2(3.0, if index == 0 { 3.0 } else { 0.0 }),
                        center + vec2(3.0, if index == 0 { 3.0 } else { 0.0 }),
                    ],
                    stroke,
                );
                if index != 1 {
                    ui.painter().line_segment(
                        [
                            center + vec2(if index == 0 { 3.0 } else { 0.0 }, -3.0),
                            center + vec2(if index == 0 { -3.0 } else { 0.0 }, 3.0),
                        ],
                        stroke,
                    );
                }
            }
        }
        for command in settings_light_commands(ui) {
            window.green_hover.cancel();
            match command {
                egui::ViewportCommand::Close => window.open = false,
                egui::ViewportCommand::Minimized(true) => {
                    self.window_zoom.cancel(ui.ctx());
                    if !self.window_effects.minimize(ui.ctx()) {
                        ui.ctx().send_viewport_cmd(command);
                    }
                }
                egui::ViewportCommand::Maximized(_) => {
                    self.window_zoom.toggle(ui.ctx(), !self.reduced)
                }
                _ => ui.ctx().send_viewport_cmd(command),
            }
        }
    }
    fn settings_green_hover(&mut self, ctx: &egui::Context, window: &mut SettingsWindow) {
        match settings_green_input(
            ctx,
            &mut window.green_hover,
            &mut window.green_input_frame,
            window.open,
            self.green_menu.waiting_to_show(),
            self.green_menu.busy(),
            Instant::now(),
        ) {
            SettingsGreenAction::CancelMenu => {
                self.green_menu.cancel(ctx);
            }
            SettingsGreenAction::Request => {
                let (pointer, inner) =
                    ctx.input(|i| (i.pointer.hover_pos(), i.viewport().inner_rect));
                if let (Some(pointer), Some(inner)) = (pointer, inner) {
                    let ppp = ctx.pixels_per_point();
                    let to_px =
                        |p: egui::Pos2| [(p.x * ppp).round() as i32, (p.y * ppp).round() as i32];
                    let min = to_px(inner.min);
                    let max = to_px(inner.max);
                    self.green_menu.request(
                        ctx,
                        wacos_linux_preview::window_layout_x11::TargetHint {
                            pid: std::process::id(),
                            title: "系统设置 — WacOS".into(),
                            client: wacos_linux_preview::window_layout::RectI::new(
                                min[0], min[1], max[0], max[1],
                            ),
                        },
                        to_px(inner.min + pointer.to_vec2()),
                        ppp,
                        self.settings.theme(),
                        self.settings.dark,
                    );
                }
            }
            SettingsGreenAction::None => {}
        }
    }
    fn settings_capture(&mut self, ctx: &egui::Context, window: &mut SettingsWindow) {
        if let Some(receiver) = &window.capture_request {
            match receiver.try_recv() {
                Ok(result) => {
                    window.capture_request = None;
                    if let Some(path) = window.pending_capture.take() {
                        match result {
                            Ok(image) => {
                                let bytes: Vec<_> =
                                    image.pixels.iter().flat_map(|p| p.to_array()).collect();
                                if let Err(error) = image::save_buffer(
                                    path,
                                    &bytes,
                                    image.width() as u32,
                                    image.height() as u32,
                                    image::ColorType::Rgba8,
                                ) {
                                    window.message = error.to_string();
                                }
                            }
                            Err(error) => window.message = error,
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    window.capture_request = None;
                    window.pending_capture = None;
                    window.message = "截图读取未完成".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if window.capture_request.is_none() && ctx.input(|i| i.key_pressed(egui::Key::F12)) {
            if let Some(dir) = &self.capture_dir {
                window.capture_sequence += 1;
                window.pending_capture =
                    Some(dir.join(format!("settings-{:03}.png", window.capture_sequence)));
                let (sender, receiver) = mpsc::sync_channel(1);
                window.capture_request = Some(receiver);
                ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::new("settings-native-capture"),
                ))
                .add(GlassRenderer::capture(ctx.content_rect(), sender));
            }
        }
        if window.capture_request.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
}
fn settings_capabilities() -> model::Capabilities {
    let mut caps = model::Capabilities::default();
    for key in [
        "appearance_source",
        "liquid_estilo",
        "vidro_tinta",
        "liquid_refracao",
        "reduzir_transparencia",
        "tingir_janelas",
        "destaque",
        "realce_texto",
        "tamanho",
        "ampliacao",
        "ampliacao_tamanho",
        "dock_posicao",
        "ocultar",
        "dock_barra_oculto",
        "animar_abertura",
        "genio",
        "dock_minimizar_no_icone",
        "indicadores",
        "dock_downloads",
        "dock_espaco",
        "dock_margem",
        "dock_raio",
        "dock_cor",
        "dock_opacidade",
        "dock_finder",
        "dock_launchpad",
        "dock_separador",
        "dock_separar_abertos",
        "dock_rotulos",
        "dock_indicador",
        "dock_indicador_tamanho",
        "barra_wifi",
        "barra_bluetooth",
        "barra_som",
        "barra_spotlight",
        "relogio_curto",
        "relogio_formato",
        "relogio_segundos",
        "barra_desligada",
        "barra_altura",
    ] {
        caps.allow(key);
    }
    caps.actions.insert(Action::RestoreDockDefaults);
    caps
}
fn sidebar_matches(
    item: &model::SidebarItem,
    query: &str,
    settings: &Settings,
    theme: Theme,
    caps: &model::Capabilities,
) -> bool {
    if model::matches_query(query, &[item.label, item.original_label, item.keywords]) {
        return true;
    }
    item.page.is_some_and(|id| {
        model::search(query, settings, theme, caps)
            .iter()
            .any(|hit| {
                let parent = match hit.page {
                    PageId::CustomizeDock => PageId::DesktopDock,
                    PageId::Transparency => PageId::Appearance,
                    page => page,
                };
                parent == id
            })
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsGreenAction {
    None,
    CancelMenu,
    Request,
}

/// Owner input must be handled before a pending native menu may map. Keeping
/// this decision separate from GL resources also lets real egui batches test
/// cancellation and multipass behavior directly.
fn settings_green_input(
    ctx: &egui::Context,
    hover: &mut wacos_linux_preview::window_layout::HoverTrigger,
    input_frame: &mut Option<u64>,
    open: bool,
    waiting: bool,
    busy: bool,
    now: Instant,
) -> SettingsGreenAction {
    use wacos_linux_preview::window_layout::HoverTrigger;
    let frame = ctx.cumulative_frame_nr();
    let minimized = ctx.input(|input| input.viewport().minimized == Some(true));
    if waiting
        && (!open
            || minimized
            || ctx.input(|input| {
                !input.focused
                    || input.pointer.primary_down()
                    || input.key_pressed(egui::Key::Escape)
                    || !input
                        .pointer
                        .hover_pos()
                        .is_some_and(|p| HoverTrigger::in_expiry_region([p.x, p.y]))
                    || input.events.iter().any(|event| {
                        matches!(
                            event,
                            egui::Event::PointerButton {
                                button: egui::PointerButton::Primary,
                                pressed: true,
                                ..
                            } | egui::Event::PointerGone
                        )
                    })
            }))
    {
        hover.cancel();
        // A discard/repass may see waiting=false after the owner cancels the
        // manager. Do not replay a same-batch move and restart its 650ms timer.
        *input_frame = Some(frame);
        return SettingsGreenAction::CancelMenu;
    }
    if !open || minimized || busy {
        hover.cancel();
        return SettingsGreenAction::None;
    }
    if *input_frame != Some(frame) {
        *input_frame = Some(frame);
        ctx.input(|input| {
            for event in &input.events {
                match event {
                    egui::Event::PointerMoved(point) => {
                        hover.pointer_moved(now, Some([point.x, point.y]))
                    }
                    egui::Event::PointerGone => hover.pointer_moved(now, None),
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } => hover.button_down(),
                    _ => {}
                }
            }
        });
    }
    let (pointer, primary_down) =
        ctx.input(|input| (input.pointer.hover_pos(), input.pointer.primary_down()));
    if hover.poll(now, pointer.map(|p| [p.x, p.y]), primary_down) {
        return SettingsGreenAction::Request;
    }
    if let Some(deadline) = hover.deadline() {
        ctx.request_repaint_after(deadline.saturating_duration_since(now));
    }
    SettingsGreenAction::None
}

/// ajustes/main.rs:2993 calls click() on WM_LBUTTONDOWN; H::Light at 2550
/// executes immediately. Retain every DOWN in native event order, including
/// multiple complete clicks coalesced into one frame. A release is not an
/// activation and a second layout pass must not replay an earlier command.
fn settings_light_commands(ui: &egui::Ui) -> Vec<egui::ViewportCommand> {
    let ctx = ui.ctx();
    let key = egui::Id::new(("settings-light-down-frame", ctx.viewport_id()));
    let frame = ctx.cumulative_frame_nr();
    let consumed = ctx.data_mut(|data| {
        let previous = data.get_temp::<u64>(key);
        data.insert_temp(key, frame);
        previous == Some(frame)
    });
    if consumed || !ui.is_enabled() {
        return Vec::new();
    }
    let (positions, mut maximized) = ui.input(|input| {
        let positions: Vec<_> = input
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    pos,
                    ..
                } => Some(*pos),
                _ => None,
            })
            .collect();
        (positions, input.viewport().maximized.unwrap_or(false))
    });
    let mut commands = Vec::new();
    for point in positions {
        // Raw events preserve coalesced presses, but must still respect egui's
        // popup/modal layer and the receiving UI's clipping/disabled state.
        if !ui.clip_rect().contains(point) || ctx.layer_id_at(point) != Some(ui.layer_id()) {
            continue;
        }
        let hit = theme::MODERN_TRAFFIC_LIGHT_CENTERS
            .iter()
            .position(|center| {
                point.x >= center[0] - 9.0
                    && point.x < center[0] + 9.0
                    && point.y >= center[1] - 9.0
                    && point.y < center[1] + 9.0
            });
        match hit {
            Some(0) => commands.push(egui::ViewportCommand::Close),
            Some(1) => commands.push(egui::ViewportCommand::Minimized(true)),
            Some(2) => {
                maximized = !maximized;
                commands.push(egui::ViewportCommand::Maximized(maximized));
            }
            _ => {}
        }
    }
    commands
}

/// Native hit_test_nc in ajustes/main.rs:2647 excludes the whole modern
/// lights/arrows bands from HTCAPTION, even when the pointer subsequently
/// leaves the button. egui's broad title drag response alone cannot do this:
/// it may claim a drag after a click-sensing button exceeds its click distance.
fn settings_caption_point(point: egui::Pos2, canvas: Rect, theme: Theme, side: f32) -> bool {
    let point = point - canvas.min.to_vec2();
    let metrics = theme.metrics();
    if point.x < 0.0 || point.x >= canvas.width() || point.y < 0.0 {
        return false;
    }
    if theme == Theme::Leopard {
        // The current Leopard adapter shares these controls. As in the source
        // a().hits exclusion, none of their actual hit rectangles starts drag.
        let light = theme::MODERN_TRAFFIC_LIGHT_CENTERS.iter().any(|center| {
            point.x >= center[0] - 9.0
                && point.x < center[0] + 9.0
                && point.y >= center[1] - 9.0
                && point.y < center[1] + 9.0
        });
        let arrows = [side + 28.0, side + 64.0].into_iter().any(|center| {
            (center - 15.0..center + 15.0).contains(&point.x) && (10.0..40.0).contains(&point.y)
        });
        let search = (10.0..side - 10.0).contains(&point.x)
            && (metrics.search_y..metrics.search_y + 28.0).contains(&point.y);
        return point.y < metrics.toolbar_height && !light && !arrows && !search;
    }
    let lights = (10.0..76.0).contains(&point.x) && point.y < 40.0;
    let arrows = (side + 10.0..side + 84.0).contains(&point.x) && point.y < metrics.toolbar_height;
    !lights
        && !arrows
        && point.y < metrics.toolbar_height - 4.0
        && (point.x >= side || point.y < metrics.search_y - 4.0)
}

fn settings_title_input(ui: &egui::Ui, canvas: Rect, theme: Theme, side: f32) -> bool {
    let toolbar = Rect::from_min_size(
        canvas.min,
        vec2(canvas.width(), theme.metrics().toolbar_height),
    );
    let drag = ui.interact(
        toolbar,
        egui::Id::new("settings-title-drag"),
        Sense::click_and_drag(),
    );
    let origin = ui.input(|input| input.pointer.press_origin());
    if drag.drag_started()
        && ui.is_enabled()
        && origin.is_some_and(|point| {
            settings_caption_point(point, canvas, theme, side)
                && ui.ctx().layer_id_at(point) == Some(ui.layer_id())
        })
    {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    super::pointer_click::title_double_clicked(ui, &drag)
}

#[cfg(test)]
fn toggle_maximize(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(
        !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
    ));
}
fn label(ui: &egui::Ui, rect: Rect, value: &str, size: f32, ink: Color32) {
    super::controls::control_label(ui, rect, value, size, ink);
}
fn color(rgba: [f32; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (rgba[0] * 255.0) as u8,
        (rgba[1] * 255.0) as u8,
        (rgba[2] * 255.0) as u8,
        (rgba[3] * 255.0) as u8,
    )
}
fn chevron(ui: &egui::Ui, center: egui::Pos2, forward: bool, ink: Color32) {
    let direction = if forward { 1.0 } else { -1.0 };
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(-2.5 * direction, -6.0),
            center + vec2(2.5 * direction, 0.0),
            center + vec2(-2.5 * direction, 6.0),
        ],
        Stroke::new(1.7, ink),
    ));
}
fn preview_texture(ctx: &egui::Context, pixels: &image::RgbaImage) -> egui::TextureHandle {
    ctx.load_texture(
        "settings-wallpaper-preview",
        egui::ColorImage::from_rgba_unmultiplied(
            [pixels.width() as usize, pixels.height() as usize],
            pixels.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    )
}
pub(super) fn average_color(pixels: &image::RgbaImage) -> [f32; 3] {
    let small = image::imageops::resize(pixels, 24, 24, image::imageops::FilterType::Triangle);
    let mut sum = [0.0; 3];
    for pixel in small.pixels() {
        for i in 0..3 {
            sum[i] += f32::from(pixel[i]) / (576.0 * 255.0);
        }
    }
    sum
}
pub(super) fn settings_accent(settings: &Settings, dark: bool) -> [f32; 4] {
    if settings.value("destaque", "azul") == "multicor" {
        if dark {
            [10.0 / 255.0, 132.0 / 255.0, 1.0, 1.0]
        } else {
            [0.0, 122.0 / 255.0, 1.0, 1.0]
        }
    } else {
        wacos_linux_preview::dock_layout::accent(settings.value("destaque", "azul"), dark)
    }
}
pub(super) fn settings_resize(ui: &egui::Ui, canvas: Rect) {
    use egui::{CursorIcon as C, ResizeDirection as D};
    for (index, (rect, direction, cursor)) in [
        (
            Rect::from_min_size(canvas.min, vec2(7.0, 7.0)),
            D::NorthWest,
            C::ResizeNwSe,
        ),
        (
            Rect::from_min_size(pos2(canvas.right() - 7.0, canvas.top()), vec2(7.0, 7.0)),
            D::NorthEast,
            C::ResizeNeSw,
        ),
        (
            Rect::from_min_size(pos2(canvas.left(), canvas.bottom() - 7.0), vec2(7.0, 7.0)),
            D::SouthWest,
            C::ResizeNeSw,
        ),
        (
            Rect::from_min_size(canvas.max - vec2(7.0, 7.0), vec2(7.0, 7.0)),
            D::SouthEast,
            C::ResizeNwSe,
        ),
        (
            Rect::from_min_size(
                canvas.min + vec2(7.0, 0.0),
                vec2(canvas.width() - 14.0, 4.0),
            ),
            D::North,
            C::ResizeVertical,
        ),
        (
            Rect::from_min_size(
                pos2(canvas.left() + 7.0, canvas.bottom() - 4.0),
                vec2(canvas.width() - 14.0, 4.0),
            ),
            D::South,
            C::ResizeVertical,
        ),
        (
            Rect::from_min_size(
                canvas.min + vec2(0.0, 7.0),
                vec2(4.0, canvas.height() - 14.0),
            ),
            D::West,
            C::ResizeHorizontal,
        ),
        (
            Rect::from_min_size(
                pos2(canvas.right() - 4.0, canvas.top() + 7.0),
                vec2(4.0, canvas.height() - 14.0),
            ),
            D::East,
            C::ResizeHorizontal,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let response = ui
            .interact(
                rect,
                egui::Id::new(("settings-resize", index)),
                Sense::drag(),
            )
            .on_hover_cursor(cursor);
        if response.drag_started() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
        }
    }
}

#[cfg(test)]
mod pending_green_tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput};
    use wacos_linux_preview::window_layout::HoverTrigger;

    struct Harness {
        ctx: egui::Context,
        base: Instant,
        hover: HoverTrigger,
        input_frame: Option<u64>,
        waiting: bool,
        busy: bool,
        open: bool,
        focused: bool,
        minimized: Option<bool>,
    }
    impl Harness {
        fn new() -> Self {
            Self {
                ctx: Default::default(),
                base: Instant::now(),
                hover: Default::default(),
                input_frame: None,
                waiting: true,
                busy: true,
                open: true,
                focused: true,
                minimized: None,
            }
        }
        fn frame(
            &mut self,
            seconds: f64,
            events: Vec<Event>,
            repass: bool,
        ) -> Vec<SettingsGreenAction> {
            let mut input = RawInput {
                time: Some(seconds),
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800., 600.))),
                focused: self.focused,
                events,
                ..Default::default()
            };
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.focused = Some(self.focused);
            viewport.minimized = self.minimized;
            let mut actions = Vec::new();
            let output = self.ctx.run(input, |ctx| {
                let before = ctx.input(|i| i.events.clone());
                let action = settings_green_input(
                    ctx,
                    &mut self.hover,
                    &mut self.input_frame,
                    self.open,
                    self.waiting,
                    self.busy,
                    self.base + Duration::from_secs_f64(seconds),
                );
                assert_eq!(
                    ctx.input(|i| i.events.clone()),
                    before,
                    "owner input must remain available"
                );
                if action == SettingsGreenAction::CancelMenu {
                    // The production caller immediately drops pending/open.
                    self.waiting = false;
                    self.busy = false;
                }
                actions.push(action);
                if repass && actions.len() == 1 {
                    ctx.request_discard("pending menu cancellation must survive a real repass");
                }
            });
            assert!(
                output
                    .viewport_output
                    .values()
                    .all(|v| v.commands.is_empty()),
                "owner pending checks must not request focus or map windows"
            );
            actions
        }
    }
    fn key(key: egui::Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }
    fn button(pressed: bool) -> Event {
        Event::PointerButton {
            pos: pos2(69., 25.),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn move_plus_escape_cancels_pending_once_and_cannot_rearm_on_repass() {
        let mut h = Harness::new();
        h.hover.pointer_moved(h.base, Some([69., 25.]));
        assert_eq!(
            h.frame(
                1.,
                vec![Event::PointerMoved(pos2(69., 25.)), key(egui::Key::Escape)],
                true
            ),
            [SettingsGreenAction::CancelMenu, SettingsGreenAction::None]
        );
        assert!(h.hover.deadline().is_none());
        assert_eq!(h.frame(2., vec![], false), [SettingsGreenAction::None]);
        // Cancellation is not a permanent ban: a genuinely later move may
        // start the original 650ms delay and produce exactly one request.
        assert_eq!(
            h.frame(3., vec![Event::PointerMoved(pos2(70., 25.))], false),
            [SettingsGreenAction::None]
        );
        assert_eq!(h.frame(3.649, vec![], false), [SettingsGreenAction::None]);
        assert_eq!(h.frame(3.65, vec![], false), [SettingsGreenAction::Request]);
        assert_eq!(h.frame(3.8, vec![], false), [SettingsGreenAction::None]);
    }

    #[test]
    fn pending_leave_down_and_coalesced_down_up_cancel_without_consuming_the_light_press() {
        for events in [
            vec![Event::PointerMoved(pos2(69., 25.)), Event::PointerGone],
            vec![Event::PointerMoved(pos2(69., 25.)), button(true)],
            vec![
                Event::PointerMoved(pos2(69., 25.)),
                button(true),
                button(false),
            ],
            vec![Event::PointerMoved(pos2(85., 25.))],
        ] {
            let mut h = Harness::new();
            assert_eq!(
                h.frame(1., events, false),
                [SettingsGreenAction::CancelMenu]
            );
            assert!(h.hover.deadline().is_none());
        }
    }

    #[test]
    fn waiting_uses_the_original_inclusive_expiry_region() {
        for point in [pos2(54., 0.), pos2(84., 52.), pos2(69., 25.)] {
            let mut h = Harness::new();
            assert_eq!(
                h.frame(1., vec![Event::PointerMoved(point)], false),
                [SettingsGreenAction::None]
            );
            assert!(
                h.waiting,
                "valid expiry boundary must not discard pending capture"
            );
        }
        for point in [pos2(53.99, 25.), pos2(84.01, 25.), pos2(69., 52.01)] {
            let mut h = Harness::new();
            assert_eq!(
                h.frame(1., vec![Event::PointerMoved(point)], false),
                [SettingsGreenAction::CancelMenu]
            );
        }
    }

    #[test]
    fn closed_minimized_and_unfocused_owner_cancel_both_pending_stages() {
        // waiting_to_show is the common production contract for pending
        // context and an already-created but hidden capture/GL preparation.
        for (open, minimized, focused) in [
            (false, None, true),
            (true, Some(true), true),
            (true, None, false),
        ] {
            let mut h = Harness::new();
            h.open = open;
            h.minimized = minimized;
            h.focused = focused;
            assert_eq!(
                h.frame(1., vec![Event::PointerMoved(pos2(69., 25.))], false),
                [SettingsGreenAction::CancelMenu]
            );
        }
        for minimized in [None, Some(false)] {
            let mut h = Harness::new();
            h.minimized = minimized;
            assert_eq!(
                h.frame(1., vec![Event::PointerMoved(pos2(69., 25.))], false),
                [SettingsGreenAction::None]
            );
        }
    }

    #[test]
    fn shown_menu_keeps_its_own_focus_and_escape_lifecycle() {
        let mut h = Harness::new();
        h.waiting = false;
        h.busy = true;
        h.focused = false;
        assert_eq!(
            h.frame(1., vec![Event::PointerGone, key(egui::Key::Escape)], false),
            [SettingsGreenAction::None]
        );
        assert!(
            h.busy,
            "owner focus loss must not dismiss its already shown child popup"
        );
    }
}

#[cfg(test)]
mod chrome_input_tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput, ViewportCommand as Command};

    fn button(position: egui::Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    struct Harness {
        ctx: egui::Context,
        time: f64,
        maximized: bool,
        popup: bool,
        disabled: bool,
        discard: bool,
    }
    impl Harness {
        fn new() -> Self {
            let mut harness = Self {
                ctx: Default::default(),
                time: 0.0,
                maximized: false,
                popup: false,
                disabled: false,
                discard: false,
            };
            harness.frame(vec![]);
            harness
        }
        fn frame(&mut self, events: Vec<Event>) -> Vec<Command> {
            self.time += 0.05;
            let mut input = RawInput {
                time: Some(self.time),
                events,
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                ..Default::default()
            };
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.focused = Some(true);
            viewport.maximized = Some(self.maximized);
            let mut passes = 0;
            let output = self.ctx.run(input, |ctx| {
                passes += 1;
                if self.popup {
                    egui::Area::new(egui::Id::new("test-popup"))
                        .fixed_pos(pos2(0.0, 0.0))
                        .order(egui::Order::Foreground)
                        .show(ctx, |ui| {
                            ui.allocate_exact_size(vec2(100.0, 60.0), Sense::click());
                        });
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        if self.disabled {
                            ui.disable();
                        }
                        if settings_title_input(ui, ui.max_rect(), Theme::Tahoe, 247.0) {
                            toggle_maximize(ctx);
                        }
                        for (index, center) in
                            theme::MODERN_TRAFFIC_LIGHT_CENTERS.iter().enumerate()
                        {
                            ui.interact(
                                Rect::from_center_size(
                                    pos2(center[0], center[1]),
                                    vec2(18.0, 18.0),
                                ),
                                egui::Id::new(("settings-light", index)),
                                Sense::click(),
                            );
                        }
                        for command in settings_light_commands(ui) {
                            ctx.send_viewport_cmd(command);
                        }
                        assert!(
                            settings_light_commands(ui).is_empty(),
                            "same pass cannot replay DOWN"
                        );
                    });
                if self.discard && passes == 1 {
                    ctx.request_discard("exercise a real second layout pass");
                }
            });
            if self.discard {
                assert_eq!(passes, 2);
            }
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .clone()
        }
        fn down(&mut self, point: egui::Pos2) -> Vec<Command> {
            self.frame(vec![Event::PointerMoved(point), button(point, true)])
        }
    }

    #[test]
    fn lights_execute_on_down_before_release_and_never_again_on_up() {
        for (point, expected) in [
            (pos2(23.0, 25.0), Command::Close),
            (pos2(46.0, 25.0), Command::Minimized(true)),
            (pos2(69.0, 25.0), Command::Maximized(true)),
        ] {
            let mut h = Harness::new();
            assert_eq!(h.down(point), [expected]);
            assert!(h.frame(vec![button(point, false)]).is_empty());
        }
    }

    #[test]
    fn coalesced_light_downs_preserve_order_and_toggle_current_max_state() {
        for initially_maximized in [false, true] {
            let mut h = Harness::new();
            h.maximized = initially_maximized;
            let mut events = Vec::new();
            for point in [
                pos2(69.0, 25.0),
                pos2(46.0, 25.0),
                pos2(69.0, 25.0),
                pos2(23.0, 25.0),
            ] {
                events.extend([
                    Event::PointerMoved(point),
                    button(point, true),
                    button(point, false),
                ]);
            }
            assert_eq!(
                h.frame(events),
                [
                    Command::Maximized(!initially_maximized),
                    Command::Minimized(true),
                    Command::Maximized(initially_maximized),
                    Command::Close
                ]
            );
        }
    }

    #[test]
    fn layout_repass_does_not_duplicate_a_light_press() {
        let mut h = Harness::new();
        h.discard = true;
        assert_eq!(h.down(pos2(69.0, 25.0)), [Command::Maximized(true)]);
    }

    #[test]
    fn source_half_open_light_edges_and_popup_layer_are_respected() {
        for point in [pos2(78.0, 25.0), pos2(69.0, 34.0), pos2(59.99, 25.0)] {
            let mut h = Harness::new();
            assert!(h.down(point).is_empty());
        }
        let mut h = Harness::new();
        assert_eq!(h.down(pos2(60.0, 16.0)), [Command::Maximized(true)]);
        let mut h = Harness::new();
        h.popup = true;
        h.frame(vec![]);
        h.frame(vec![]);
        assert!(
            h.down(pos2(69.0, 25.0)).is_empty(),
            "a real foreground Area blocks underlying raw DOWN"
        );
        let mut h = Harness::new();
        h.disabled = true;
        assert!(h.down(pos2(69.0, 25.0)).is_empty());
    }

    #[test]
    fn leaving_light_or_navigation_press_never_starts_native_drag() {
        for point in [
            pos2(69.0, 25.0),
            pos2(35.0, 12.0),
            pos2(275.0, 25.0),
            pos2(320.0, 25.0),
        ] {
            let mut h = Harness::new();
            let _ = h.down(point);
            let moved = pos2(150.0, 100.0);
            assert!(!h
                .frame(vec![Event::PointerMoved(moved)])
                .contains(&Command::StartDrag));
            assert!(h.frame(vec![button(moved, false)]).is_empty());
        }
        let mut h = Harness::new();
        h.down(pos2(120.0, 22.0));
        assert!(
            h.frame(vec![Event::PointerMoved(pos2(200.0, 100.0))])
                .contains(&Command::StartDrag),
            "genuine source caption dragging still works"
        );
    }

    #[test]
    fn genuine_title_double_click_and_content_boundary_remain_intact() {
        let mut h = Harness::new();
        let point = pos2(120.0, 22.0);
        h.down(pos2(300.0, 300.0));
        h.frame(vec![button(pos2(300.0, 300.0), false)]);
        h.down(point);
        assert!(h.frame(vec![button(point, false)]).is_empty());
        h.down(point);
        assert_eq!(
            h.frame(vec![button(point, false)]),
            [Command::Maximized(true)]
        );
    }
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    fn geometry_commands(commands: &[egui::ViewportCommand]) -> usize {
        commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    egui::ViewportCommand::OuterPosition(_) | egui::ViewportCommand::InnerSize(_)
                )
            })
            .count()
    }

    #[test]
    fn creation_rounding_and_transient_origin_never_become_move_commands() {
        let monitor = vec2(1280.0, 800.0);
        let size = vec2(801.0, 625.0);
        let mut geometry = SettingsGeometry::new(size);
        let initial = geometry.builder(monitor);
        assert_eq!(initial.position, Some(pos2(239.5, 67.5)));
        let mut applied = initial.clone();
        // Real failure: first poll reports 0,0; the WM then reports the rounded
        // creation position. Forwarding either observation creates a request.
        let mut old_applied = initial;
        for position in [
            pos2(0.0, 0.0),
            pos2(240.0, 68.0),
            pos2(0.0, 0.0),
            pos2(240.0, 68.0),
        ] {
            let (old_commands, _) = old_applied.patch(
                egui::ViewportBuilder::default()
                    .with_position(position)
                    .with_inner_size(size),
            );
            assert!(
                geometry_commands(&old_commands) > 0,
                "old feedback must reproduce the move"
            );
            assert!(!geometry.observe(Rect::from_min_size(position, size), None));
            let (commands, recreate) = applied.patch(geometry.builder(monitor));
            assert_eq!(geometry_commands(&commands), 0);
            assert!(!recreate);
        }
        assert_eq!(geometry.position, Some(pos2(240.0, 68.0)));
    }

    #[test]
    fn user_move_resize_and_maximize_remain_observations_until_reopen() {
        let monitor = vec2(1280.0, 800.0);
        let mut geometry = SettingsGeometry::new(vec2(801.0, 625.0));
        let mut applied = geometry.builder(monitor);
        for (position, size) in [
            (pos2(86.0, 120.0), vec2(940.0, 710.0)),
            (pos2(0.0, 0.0), monitor),
            (pos2(86.0, 120.0), vec2(940.0, 710.0)),
        ] {
            assert!(geometry.observe(Rect::from_min_size(position, size), None));
            assert_eq!(
                geometry.size, size,
                "persistence must read current native size"
            );
            let (commands, recreate) = applied.patch(geometry.builder(monitor));
            assert_eq!(geometry_commands(&commands), 0);
            assert!(!recreate);
        }
        geometry.closed();
        let reopened = geometry.builder(monitor);
        assert_eq!(reopened.position, Some(pos2(86.0, 120.0)));
        assert_eq!(reopened.inner_size, Some(vec2(940.0, 710.0)));
        // The recreated native window establishes its own builder baseline.
        let mut recreated_native = reopened;
        geometry.observe(
            Rect::from_min_size(pos2(0.0, 0.0), vec2(940.0, 710.0)),
            None,
        );
        let (commands, _) = recreated_native.patch(geometry.builder(monitor));
        assert_eq!(geometry_commands(&commands), 0);
    }

    #[test]
    fn outer_position_is_used_for_recreation_without_persisting_frame_size() {
        let mut geometry = SettingsGeometry::new(vec2(801.0, 625.0));
        let monitor = vec2(1280.0, 800.0);
        geometry.builder(monitor);
        let inner = Rect::from_min_size(pos2(106.0, 137.0), vec2(900.0, 700.0));
        let outer = Rect::from_min_size(pos2(100.0, 110.0), vec2(912.0, 733.0));
        assert!(geometry.observe(inner, Some(outer)));
        assert_eq!(geometry.size, inner.size());
        assert_eq!(geometry.position, Some(outer.min));
        geometry.closed();
        let reopened = geometry.builder(monitor);
        assert_eq!(reopened.position, Some(outer.min));
        assert_eq!(reopened.inner_size, Some(inner.size()));
    }
}
