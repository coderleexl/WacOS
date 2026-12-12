//! Settings' native green-button menu. The main icon panel has no transition;
//! plain/fullscreen menus reuse the original context menu blink/fade engine.
use super::{
    finder_context_menu::{
        ContextAction, ContextOutcome, FinderContextMenu, MenuPaintPass, MenuStyle,
    },
    glass::{GlassStyle, MenuMaterial},
    green_menu_backdrop::{Backdrop, Request, BLUR_MARGIN, MAIN_TITLE, SUB_TITLE},
    green_menu_content,
    green_menu_surface::Surface,
};
use eframe::{
    egui::{self, pos2, vec2, Color32, Rect, Vec2},
    glow,
};
use std::{
    sync::{
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use wacos_linux_preview::{
    theme::Theme,
    window_layout::{LayoutAction, RectI},
    window_layout_x11::{self as native, LayoutContext, LayoutOutcome, TargetHint},
};

const SHADOW: f32 = 24.0;
fn trace_phase(key: u8, phase: &str) {
    if std::env::var("WACOS_LAYOUT_TRACE").is_ok_and(|value| value == "1") {
        eprintln!(
            "LAYOUT_EVENT {}",
            serde_json::json!({"key":key,"phase":phase,"utc_us":super::green_menu_backdrop::utc_us()})
        );
    }
}
const FULLSCREEN: &[Option<(LayoutAction, &str)>] = &[
    Some((LayoutAction::Maximize, "整个屏幕")),
    Some((LayoutAction::ScreenLeft, "屏幕左侧")),
    Some((LayoutAction::ScreenRight, "屏幕右侧")),
];
const PLAIN: &[Option<(LayoutAction, &str)>] = &[
    Some((LayoutAction::Fill, "填充")),
    Some((LayoutAction::Center, "居中")),
    None,
    Some((LayoutAction::Left, "左侧")),
    Some((LayoutAction::Right, "右侧")),
    Some((LayoutAction::Top, "顶部")),
    Some((LayoutAction::Bottom, "底部")),
    None,
    Some((LayoutAction::TopLeft, "左上角")),
    Some((LayoutAction::TopRight, "右上角")),
    Some((LayoutAction::BottomLeft, "左下角")),
    Some((LayoutAction::BottomRight, "右下角")),
];
fn viewport(key: u8) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("wacos-layout-menu", key))
}
fn hide(ctx: &egui::Context, key: u8) {
    ctx.send_viewport_cmd_to(viewport(key), egui::ViewportCommand::Visible(false));
    ctx.send_viewport_cmd_to(viewport(key), egui::ViewportCommand::Close);
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}
fn physical_size(size: Vec2, ppp: f32) -> [i32; 2] {
    [(size.x * ppp).round() as i32, (size.y * ppp).round() as i32]
}
fn shadow_points(ppp: f32) -> f32 {
    // Quantize once in native physical pixels. Independently rounding the
    // combined DIP width disagrees at scales such as 1.1 and never passes the
    // server's exact input-shape preparation/readback check.
    (SHADOW * ppp).round() / ppp
}

/// The source's 4px workarea inset is physical, independent of UI scale.
fn main_position(pointer: [i32; 2], size: [i32; 2], ppp: f32, work: RectI) -> [i32; 2] {
    let x = pointer[0] - (40.0 * ppp).round() as i32;
    let y = pointer[1] + 14 + (8.0 * ppp).round() as i32;
    [
        x.clamp(work.left + 4, (work.right - size[0] - 4).max(work.left + 4)),
        y.clamp(work.top + 4, (work.bottom - size[1] - 4).max(work.top + 4)),
    ]
}
/// Root ctxmenu placement (anchor+1 DIP, flip on overflow, then clamp).
fn plain_position(anchor: [i32; 2], size: [i32; 2], ppp: f32, work: RectI) -> [i32; 2] {
    let offset = ppp.round() as i32;
    let mut x = anchor[0] + offset;
    let mut y = anchor[1] + offset;
    if x + size[0] > work.right {
        x = anchor[0] - size[0];
    }
    if y + size[1] > work.bottom {
        y = anchor[1] - size[1];
    }
    [x.max(work.left), y.max(work.top)]
}

struct Pending {
    result: Receiver<Result<LayoutContext, String>>,
    pointer: [i32; 2],
    ppp: f32,
    theme: Theme,
    dark: bool,
}
enum Content {
    Grid,
    Plain(Box<FinderContextMenu>),
}
#[derive(Default)]
struct AltState {
    input: Option<bool>,
    value: bool,
    changed: Option<Instant>,
}
impl AltState {
    fn update(&mut self, now: Instant, input: bool, native: Option<(bool, Instant)>) -> bool {
        if self.input.is_some_and(|previous| previous != input) {
            self.value = input;
            self.changed = Some(now);
        } else if self.input.is_none() {
            self.value = input;
        }
        self.input = Some(input);
        // A stale asynchronous sample must not undo a newer native key event.
        if let Some((pressed, sampled)) = native {
            if self.changed.is_none_or(|changed| sampled >= changed) {
                self.value = pressed;
            }
        }
        self.value
    }
}
struct Panel {
    key: u8,
    body: RectI,
    content: Content,
    seen_focus: bool,
    focus_requested: bool,
    alt: AltState,
    prepared: bool,
    shown: bool,
    created: Instant,
    focus_started: Option<Instant>,
    input_error: Option<String>,
}
impl Panel {
    fn new(
        key: u8,
        position: [i32; 2],
        size: [i32; 2],
        ppp: f32,
        entries: Option<&[Option<(LayoutAction, &str)>]>,
    ) -> Self {
        Self {
            key,
            body: RectI::new(
                position[0],
                position[1],
                position[0] + size[0],
                position[1] + size[1],
            ),
            content: entries.map_or(Content::Grid, |entries| {
                Content::Plain(Box::new(FinderContextMenu::layout_menu(
                    pos2(shadow_points(ppp) - 1.0, shadow_points(ppp) - 1.0),
                    entries,
                )))
            }),
            seen_focus: false,
            focus_requested: true,
            alt: AltState::default(),
            prepared: false,
            shown: false,
            created: Instant::now(),
            focus_started: None,
            input_error: None,
        }
    }
    fn request(&self, ppp: f32) -> Request {
        let shadow = (SHADOW * ppp).round() as i32;
        Request {
            key: self.key,
            inset: shadow,
            region: [
                self.body.left - shadow - BLUR_MARGIN,
                self.body.top - shadow - BLUR_MARGIN,
                self.body.width() + 2 * (shadow + BLUR_MARGIN),
                self.body.height() + 2 * (shadow + BLUR_MARGIN),
            ],
        }
    }
}
struct Open {
    context: LayoutContext,
    ppp: f32,
    theme: Theme,
    dark: bool,
    token: u64,
    main: Option<Panel>,
    sub: Option<Panel>,
    backdrop: Option<Backdrop>,
}
pub(super) struct GreenMenu {
    surfaces: [Arc<Mutex<Surface>>; 2],
    pending: Option<Pending>,
    open: Option<Open>,
    operation: Option<Receiver<Result<LayoutOutcome, String>>>,
    sequence: u64,
    error: Option<String>,
}
impl GreenMenu {
    pub fn new(gl: Arc<glow::Context>) -> Self {
        Self {
            surfaces: [Surface::new(Arc::clone(&gl), 0), Surface::new(gl, 1)],
            pending: None,
            open: None,
            operation: None,
            sequence: 0,
            error: None,
        }
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.open.is_some() || self.operation.is_some()
    }
    pub fn waiting_to_show(&self) -> bool {
        self.pending.is_some()
            || self
                .open
                .as_ref()
                .and_then(|open| open.main.as_ref())
                .is_some_and(|main| !main.shown)
    }
    pub fn request(
        &mut self,
        ctx: &egui::Context,
        hint: TargetHint,
        pointer: [i32; 2],
        ppp: f32,
        theme: Theme,
        dark: bool,
    ) {
        if self.busy() || !ppp.is_finite() || ppp <= 0.0 {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        trace_phase(0, "context_requested");
        match std::thread::Builder::new()
            .name("wacos-layout-context".into())
            .spawn(move || {
                let result = native::context(&hint, [pointer[0], pointer[1] + 14]);
                trace_phase(0, "context_worker_done");
                let _ = tx.send(result);
                wake.request_repaint_of(egui::ViewportId::ROOT);
            }) {
            Ok(_) => {
                self.pending = Some(Pending {
                    result: rx,
                    pointer,
                    ppp,
                    theme,
                    dark,
                })
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }
    pub fn cancel(&mut self, ctx: &egui::Context) {
        self.pending = None;
        if self.open.take().is_some() {
            for key in 0..2 {
                hide(ctx, key);
            }
        }
    }
    fn execute(
        &mut self,
        ctx: &egui::Context,
        target: native::WindowIdentity,
        action: LayoutAction,
    ) {
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        match std::thread::Builder::new()
            .name("wacos-layout-execute".into())
            .spawn(move || {
                let result = native::execute(&target, action);
                let _ = tx.send(result);
                wake.request_repaint_of(egui::ViewportId::ROOT);
            }) {
            Ok(_) => self.operation = Some(rx),
            Err(error) => self.error = Some(error.to_string()),
        }
    }
    /// Consume worker results before the expensive immediate Settings paint.
    /// Native menu rendering/visibility stays after owner input processing.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(pending) = self.pending.take() {
            match pending.result.try_recv() {
                Ok(Ok(context)) => {
                    trace_phase(0, "context_ready");
                    let grid = matches!(pending.theme, Theme::Tahoe | Theme::GoldenGate);
                    let size = physical_size(
                        if grid {
                            green_menu_content::SIZE
                        } else {
                            FinderContextMenu::layout_size(ctx, pending.theme, PLAIN)
                        },
                        pending.ppp,
                    );
                    let position = if grid {
                        main_position(pending.pointer, size, pending.ppp, context.menu_workarea)
                    } else {
                        plain_position(
                            [pending.pointer[0], pending.pointer[1] + 14],
                            size,
                            pending.ppp,
                            context.menu_workarea,
                        )
                    };
                    let main = Panel::new(0, position, size, pending.ppp, (!grid).then_some(PLAIN));
                    self.sequence = self.sequence.wrapping_add(1);
                    for surface in &self.surfaces {
                        if let Ok(mut surface) = surface.lock() {
                            surface.reset(self.sequence);
                        }
                    }
                    let backdrop = Backdrop::spawn(ctx.clone(), vec![main.request(pending.ppp)])
                        .map_err(|e| eprintln!("Layout backdrop: {e}"))
                        .ok();
                    self.open = Some(Open {
                        context,
                        ppp: pending.ppp,
                        theme: pending.theme,
                        dark: pending.dark,
                        token: self.sequence,
                        main: Some(main),
                        sub: None,
                        backdrop,
                    });
                }
                Ok(Err(error)) => self.error = Some(error),
                Err(mpsc::TryRecvError::Empty) => self.pending = Some(pending),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("读取窗口排列信息未完成".into())
                }
            }
        }
        if let Some(rx) = self.operation.take() {
            match rx.try_recv() {
                Ok(Ok(outcome)) => {
                    if !outcome.succeeded() {
                        let mut errors: Vec<_> = outcome
                            .placements
                            .iter()
                            .filter_map(|p| p.error.clone())
                            .collect();
                        errors.extend(outcome.activation_error);
                        self.error = Some(format!("窗口排列未完全完成：{}", errors.join("；")));
                    }
                }
                Ok(Err(error)) => self.error = Some(error),
                Err(mpsc::TryRecvError::Empty) => self.operation = Some(rx),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("窗口排列结果未返回".into())
                }
            }
        }
        if let Some(open) = &mut self.open {
            if let Some(backdrop) = &open.backdrop {
                for ack in backdrop.take_input() {
                    let panel = if ack.request.key == 0 {
                        &mut open.main
                    } else {
                        &mut open.sub
                    };
                    if let Some(panel) = panel
                        .as_mut()
                        .filter(|p| p.request(open.ppp) == ack.request)
                    {
                        if !panel.prepared && ack.result.is_ok() {
                            trace_phase(panel.key, "input_ready");
                        }
                        panel.prepared = ack.result.is_ok();
                        panel.input_error = ack.result.err();
                    }
                }
                if let Some(frames) = backdrop.take() {
                    for frame in frames {
                        let panel = if frame.request.key == 0 {
                            &mut open.main
                        } else {
                            &mut open.sub
                        };
                        if panel
                            .as_ref()
                            .is_some_and(|p| p.request(open.ppp) == frame.request)
                        {
                            if let Ok(mut surface) =
                                self.surfaces[frame.request.key as usize].lock()
                            {
                                match frame.result {
                                    Ok(pixels) => surface.background(pixels, frame.sampled),
                                    Err(error) => surface.capture_failed(error, frame.unavailable),
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    pub fn update(&mut self, ctx: &egui::Context) -> Option<String> {
        self.poll(ctx);
        if let Some(mut open) = self.open.take() {
            let mut action = None;
            if let Some(main) = &mut open.main {
                let response = show_panel(
                    ctx,
                    main,
                    &self.surfaces[0],
                    open.ppp,
                    open.theme,
                    open.dark,
                    open.token,
                    open.sub.is_some(),
                    open.backdrop.as_ref().and_then(Backdrop::alt),
                );
                if let Some(error) = response.error {
                    self.error = Some(error);
                }
                if response.fullscreen && open.sub.is_none() {
                    let size = physical_size(
                        FinderContextMenu::layout_size(ctx, open.theme, FULLSCREEN),
                        open.ppp,
                    );
                    let anchor = [
                        main.body.right - (6.0 * open.ppp).round() as i32,
                        main.body.top + (177.0 * open.ppp).round() as i32,
                    ];
                    let position =
                        plain_position(anchor, size, open.ppp, open.context.menu_workarea);
                    open.sub = Some(Panel::new(1, position, size, open.ppp, Some(FULLSCREEN)));
                    trace_phase(1, "created");
                }
                if let Some(now) = response.dismiss_child {
                    dismiss_child(ctx, &mut open.main, &mut open.sub, now);
                }
                action = response.action;
                if response.closed {
                    open.main = None;
                    hide(ctx, 0);
                }
            }
            if let Some(sub) = &mut open.sub {
                let response = show_panel(
                    ctx,
                    sub,
                    &self.surfaces[1],
                    open.ppp,
                    open.theme,
                    open.dark,
                    open.token,
                    false,
                    None,
                );
                if let Some(error) = response.error {
                    self.error = Some(error);
                }
                if response.action.is_some() || response.cancelled || response.closed {
                    open.main = None;
                    hide(ctx, 0);
                }
                action = action.or(response.action);
                if response.closed {
                    open.sub = None;
                    hide(ctx, 1);
                }
            }
            if let Some(action) = action {
                self.execute(ctx, open.context.target.clone(), action);
            }
            if open.main.is_some() || open.sub.is_some() {
                if let Some(backdrop) = &open.backdrop {
                    backdrop.request(
                        open.main
                            .iter()
                            .chain(open.sub.iter())
                            .map(|p| p.request(open.ppp))
                            .collect(),
                    );
                }
                self.open = Some(open);
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        self.error.take()
    }
    pub fn destroy(&mut self) {
        self.open = None;
        self.pending = None;
        for surface in &self.surfaces {
            if let Ok(mut surface) = surface.lock() {
                surface.destroy();
            }
        }
    }
}

fn dismiss_child(ctx: &egui::Context, main: &mut Option<Panel>, sub: &mut Option<Panel>, now: f64) {
    if sub.as_ref().is_some_and(|panel| !panel.shown) {
        // Hidden preparation has never started ctxmenu's input/fade clock.
        // Retaining a dismissed child would let a later capture completion
        // map and focus it before show_layout could finish that old fade.
        // Remove both requests now; update() consequently drops the worker.
        *sub = None;
        *main = None;
        hide(ctx, 1);
        hide(ctx, 0);
    } else if let Some(Panel {
        content: Content::Plain(menu),
        ..
    }) = sub
    {
        menu.dismiss(now);
    }
}

#[derive(Default)]
struct Response {
    action: Option<LayoutAction>,
    fullscreen: bool,
    cancelled: bool,
    closed: bool,
    dismiss_child: Option<f64>,
    error: Option<String>,
}
impl Response {
    fn content(&mut self, result: green_menu_content::MenuResponse) {
        // eframe may discard and repeat this viewport's egui pass. Content
        // intentionally emits an input action once, so preserve the first pass.
        self.fullscreen |= result.fullscreen_requested;
        self.action = self.action.or(result.action);
        self.closed |= result.action.is_some();
    }
}
#[allow(clippy::too_many_arguments)]
fn show_panel(
    ctx: &egui::Context,
    panel: &mut Panel,
    surface: &Arc<Mutex<Surface>>,
    ppp: f32,
    theme: Theme,
    dark: bool,
    token: u64,
    child_open: bool,
    native_alt: Option<(bool, Instant)>,
) -> Response {
    let shadow = shadow_points(ppp);
    let body = Rect::from_min_size(
        pos2(shadow, shadow),
        vec2(
            panel.body.width() as f32 / ppp,
            panel.body.height() as f32 / ppp,
        ),
    );
    let position = pos2(
        (panel.body.left - (SHADOW * ppp).round() as i32) as f32 / ppp,
        (panel.body.top - (SHADOW * ppp).round() as i32) as f32 / ppp,
    );
    let size = body.size() + vec2(2.0 * shadow, 2.0 * shadow);
    let can_show = panel.prepared && surface.lock().is_ok_and(|s| s.first_frame_ready());
    let mut response = Response::default();
    let builder = egui::ViewportBuilder::default()
        .with_title(if panel.key == 0 {
            MAIN_TITLE
        } else {
            SUB_TITLE
        })
        .with_position(position)
        .with_inner_size(size)
        .with_min_inner_size(size)
        .with_max_inner_size(size)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_taskbar(false)
        .with_active(true)
        .with_visible(panel.shown || can_show)
        .with_window_type(egui::X11WindowType::PopupMenu)
        .with_window_level(egui::WindowLevel::AlwaysOnTop);
    ctx.show_viewport_immediate(viewport(panel.key), builder, |ctx, class| {
        if class == egui::ViewportClass::Embedded { response.closed = true; return; }
        if !panel.shown && !can_show {
            // Shape preparation, capture and hidden drawing are independent.
            // Waiting is not an unavailable-material fallback: stay hidden.
            if panel.created.elapsed() >= Duration::from_secs(4) {
                response.closed = true;
                response.error = Some(panel.input_error.clone().or_else(|| surface.lock().ok().and_then(|s| s.preparation_error().map(str::to_owned))).unwrap_or_else(|| "窗口排列菜单首画尚未就绪".into()));
                return;
            }
        }
        if can_show && panel.focus_requested {
            trace_phase(panel.key, "visible_requested");
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            // The acknowledged X11 body input region already resets a prior
            // fade. MousePassthrough(false) would expand it over the shadow.
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            panel.focus_requested = false;
            panel.focus_started = Some(Instant::now());
            panel.shown = true;
        }
        let focused = panel.shown && ctx.input(|i| i.viewport().focused.unwrap_or(false));
        let lost = !focused && panel.seen_focus && !child_open;
        if focused && !panel.seen_focus {
            trace_phase(panel.key, "focus_received");
        }
        panel.seen_focus |= focused;
        // Mapping and requesting activation are asynchronous on X11. The
        // layout content waits for its first real focus before routing input;
        // a window manager that refuses it must not leave a stuck popup.
        if !panel.seen_focus && panel.focus_started.is_some_and(|at| at.elapsed() >= Duration::from_secs(4)) {
            response.closed = true;
            response.error = Some("窗口排列菜单未能获得输入焦点".into());
            return;
        }
        let close = panel.shown && (lost || ctx.input(|i| i.viewport().close_requested()));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let canvas = ui.max_rect();
            let backdrop_canvas = canvas.expand(BLUR_MARGIN as f32 / ppp);
            let Ok(mut state) = surface.lock() else { response.closed = true; return; };
            let paint_frame = state.frame();
            let fallback = state.fallback();
            drop(state);
            match &mut panel.content {
                Content::Grid => {
                    if panel.shown && child_open && ui.input(|i| i.key_pressed(egui::Key::Escape) || i.events.iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. }))) {
                        response.dismiss_child = Some(ui.input(|i| i.time));
                    }
                    if panel.shown && !child_open && (close || ui.input(|i| i.key_pressed(egui::Key::Escape) || i.events.iter().any(|e| matches!(e, egui::Event::PointerButton { pos, pressed:true, .. } if !body.contains(*pos))))) {
                        response.closed = true; return;
                    }
                    if surface.lock().is_ok_and(|s| s.available()) {
                        ui.painter().add(Surface::begin(surface, backdrop_canvas, body, GlassStyle {
                            radius: 12.0, dark, menu: Some(MenuMaterial { face: if dark { [0.17,0.165,0.165,0.90] } else { [0.95,0.945,0.94,0.86] },
                                blur_physical: 24.0, shadow_sigma: if dark { 7.5 } else { 6.5 }, shadow_offset: [0.0, if dark {4.0} else {2.0}], shadow_alpha: if dark {0.29} else {0.39}, rim: true }), ..Default::default()
                        }, paint_frame, false));
                    } else { ui.painter().rect_filled(body, 12.0, if dark { Color32::from_rgba_unmultiplied(43,43,46,242) } else { Color32::from_rgba_unmultiplied(245,245,246,242) }); }
                    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("layout-content", token)).max_rect(body));
                    if child_open || !panel.shown || !focused { green_menu_content::disable_input(&mut child); }
                    // Immediate modifier events win; poll covers Alt held while
                    // focus enters the newly created native popup.
                    let alt = panel.alt.update(Instant::now(), child.input(|i| i.modifiers.alt), native_alt);
                    let result = green_menu_content::show(&mut child, dark, alt, child_open);
                    response.content(result);
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
                Content::Plain(menu) => {
                    if close { menu.dismiss(ui.input(|i| i.time)); }
                    let style = MenuStyle { theme, dark, reduced_motion: false, work_rect: canvas };
                    let mut background = |ui: &egui::Ui, rect, paint: super::finder_context_menu::MenuPaint| {
                        if matches!(paint.pass, MenuPaintPass::End) { ui.painter().add(Surface::end(surface, canvas, rect, paint.opacity)); return true; }
                        if !surface.lock().is_ok_and(|s| s.available()) { return false; }
                        ui.painter().add(Surface::begin(surface, backdrop_canvas, rect, GlassStyle { radius: paint.radius, dark, opacity: paint.opacity,
                            menu: Some(MenuMaterial { face: paint.tint, blur_physical:16.0, shadow_sigma:paint.shadow_sigma, shadow_offset:[paint.shadow_offset.x,paint.shadow_offset.y], shadow_alpha:paint.shadow_alpha, rim:matches!(theme,Theme::Tahoe|Theme::GoldenGate) }), ..Default::default() }, paint_frame, true)); true
                    };
                    let outcome = if panel.shown {
                        menu.show_layout(ui, style, &mut background)
                    } else {
                        menu.preview_layout(ui, style, &mut background);
                        ContextOutcome::None
                    };
                    if let ContextOutcome::Action(ContextAction::WindowLayout(action)) = outcome { response.action = Some(action); }
                    response.cancelled = !menu.is_interactive() && !menu.action_committed();
                    response.closed = !menu.is_alive();
                    if !menu.is_interactive() {
                        // ctxmenu::fade_out_async marks the fading native menu
                        // transparent to input while its selected action runs.
                        ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(true));
                    }
                }
            }
            // An Area uses Foreground; this final layer follows both its text
            // and the complete fade composite, as well as the grid's content.
            ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::new(("layout-first-frame", token, panel.key))))
                .add(Surface::finish(surface, canvas, paint_frame, fallback, ctx.clone()));
        });
    });
    if panel.shown {
        if let Ok(mut surface) = surface.lock() {
            surface.shown();
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dismiss_hidden_child_removes_both_panels_without_mapping_or_starting_fade() {
        for prepared in [false, true] {
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            let mut main = Some(Panel::new(0, [100, 100], [264, 218], 1.0, None));
            main.as_mut().unwrap().shown = true;
            let mut sub = Some(Panel::new(1, [358, 277], [190, 82], 1.0, Some(FULLSCREEN)));
            sub.as_mut().unwrap().prepared = prepared;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                // Register test-owned viewports so egui retains their command
                // output. No backend or GL callback is installed or executed.
                for key in [0, 1] {
                    ctx.show_viewport_deferred(
                        viewport(key),
                        egui::ViewportBuilder::default(),
                        |_, _| {},
                    );
                }
                dismiss_child(ctx, &mut main, &mut sub, 1.0);
            });
            assert!(main.is_none() && sub.is_none());
            // This is the same request iterator used by update(): no late
            // capture or input ACK may retain a panel to map on the next turn.
            assert_eq!(main.iter().chain(sub.iter()).count(), 0);
            for key in [0, 1] {
                let commands = &output.viewport_output[&viewport(key)].commands;
                assert!(commands.contains(&egui::ViewportCommand::Visible(false)));
                assert!(commands.contains(&egui::ViewportCommand::Close));
                assert!(!commands.contains(&egui::ViewportCommand::Visible(true)));
                assert!(!commands.contains(&egui::ViewportCommand::Focus));
            }
        }
    }
    #[test]
    fn dismiss_shown_child_keeps_the_original_160ms_fade() {
        let ctx = egui::Context::default();
        let mut main = Some(Panel::new(0, [100, 100], [264, 218], 1.0, None));
        let mut sub = Some(Panel::new(1, [358, 277], [190, 82], 1.0, Some(FULLSCREEN)));
        sub.as_mut().unwrap().shown = true;
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            dismiss_child(ctx, &mut main, &mut sub, 1.0);
        });
        assert!(main.is_some());
        assert!(output
            .viewport_output
            .values()
            .all(|v| v.commands.is_empty()));
        let Content::Plain(menu) = &mut sub.as_mut().unwrap().content else {
            panic!("fullscreen child must use the shared context menu");
        };
        assert!(menu.is_alive());
        assert!(!menu.is_interactive());
        assert!(matches!(menu.advance(1.05, false), ContextOutcome::None));
        assert!(menu.is_alive());
        assert!(matches!(menu.advance(1.17, false), ContextOutcome::Closed));
        assert!(!menu.is_alive());
    }
    #[test]
    fn fractional_native_size_and_input_region_share_one_physical_geometry() {
        for ppp in [1.0, 1.1, 1.25, 1.3, 1.5, 1.75, 2.0] {
            let size = physical_size(green_menu_content::SIZE, ppp);
            let panel = Panel::new(0, [-31, 45], size, ppp, None);
            let request = panel.request(ppp);
            let logical_size = vec2(size[0] as f32 / ppp, size[1] as f32 / ppp)
                + Vec2::splat(2.0 * shadow_points(ppp));
            assert_eq!(
                physical_size(logical_size, ppp),
                [
                    request.region[2] - 2 * BLUR_MARGIN,
                    request.region[3] - 2 * BLUR_MARGIN
                ]
            );
            assert_eq!((shadow_points(ppp) * ppp).round() as i32, request.inset);
        }
    }
    #[test]
    fn native_callback_keeps_first_action_across_real_egui_discard_passes() {
        for (point, action, fullscreen) in [
            (pos2(64.0, 78.0), Some(LayoutAction::Left), false),
            (pos2(64.0, 218.0), None, true),
        ] {
            let ctx = egui::Context::default();
            let mut response = Response::default();
            let mut passes = 0;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(312.0, 266.0))),
                    events: vec![egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    passes += 1;
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            let mut body =
                                ui.new_child(egui::UiBuilder::new().id_salt("body").max_rect(
                                    Rect::from_min_size(pos2(24.0, 24.0), green_menu_content::SIZE),
                                ));
                            response
                                .content(green_menu_content::show(&mut body, false, false, false));
                        });
                    if passes == 1 {
                        ctx.request_discard("exercise native callback multipass");
                    }
                },
            );
            assert_eq!(passes, 2);
            assert_eq!(response.action, action);
            assert_eq!(response.closed, action.is_some());
            assert_eq!(response.fullscreen, fullscreen);
        }
    }
    #[test]
    fn stale_alt_poll_cannot_undo_newer_modifier_events() {
        let at = Instant::now();
        let mut alt = AltState::default();
        // A held Alt may predate this newly focused viewport's first input.
        assert!(alt.update(at, false, Some((true, at))));
        assert!(alt.update(at + Duration::from_millis(1), true, Some((false, at))));
        let released = at + Duration::from_millis(2);
        assert!(!alt.update(released, false, Some((true, at))));
        assert!(!alt.update(released + Duration::from_millis(1), false, Some((true, at))));
        assert!(alt.update(
            released + Duration::from_millis(3),
            false,
            Some((true, released + Duration::from_millis(2)))
        ));
    }
    #[test]
    fn physical_hover_offset_and_workarea_inset_do_not_scale_together() {
        let work = RectI::new(-1600, 40, 0, 900);
        assert_eq!(
            main_position([-700, 100], [528, 436], 2.0, work),
            [-780, 130]
        );
        assert_eq!(
            main_position([-1590, 0], [528, 436], 2.0, work),
            [-1596, 44]
        );
        assert_eq!(
            main_position([-20, 890], [528, 436], 2.0, work),
            [-532, 460]
        );
    }
    #[test]
    fn root_submenu_flips_at_workarea_edge() {
        assert_eq!(
            plain_position([990, 780], [190, 82], 1.0, RectI::new(0, 30, 1000, 800)),
            [800, 698]
        );
        assert_eq!(
            plain_position([20, 60], [190, 82], 1.0, RectI::new(0, 30, 1000, 800)),
            [21, 61]
        );
    }
}
