//! Coordinates an ordinary Settings maximize/restore using a temporary snapshot.
//! Native transactions and snapshot preparation run off the rendering thread.

use super::{window_effects::physical_rect, window_zoom_x11, zoom_gl::ZoomRenderer, *};
use eframe::egui_glow;
use wacos_linux_preview::{
    genie::RectPx,
    zoom::{
        self, ReadyTracker, WindowSignature, ZoomFrame, ZoomGeometry, ZoomImage, ZoomMode, ZoomPlan,
    },
};

pub(super) const TITLE: &str = "WacOS Zoom";
const SETTINGS_TITLE: &str = "系统设置 — WacOS";
// X11 can take several event turns to map and verify a cold GL surface.
const PREPARE_LIMIT: Duration = Duration::from_millis(1500);
const VISIBLE_LIMIT: Duration = Duration::from_millis(1500);
const OBSERVE_INTERVAL: Duration = Duration::from_millis(15);

fn id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of(TITLE)
}

fn px([x, y, w, h]: [i32; 4]) -> RectPx {
    RectPx {
        left: x as f32,
        top: y as f32,
        right: (x + w) as f32,
        bottom: (y + h) as f32,
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn trace(event: &str, operation: u64, data: impl std::fmt::Display) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ENABLED.get_or_init(|| std::env::var_os("WACOS_ZOOM_TRACE").is_some_and(|v| v == "1")) {
        eprintln!("ZOOM {operation} {event} {data}");
    }
}

struct Request {
    operation: u64,
    target: bool,
    source: [i32; 4],
    dpi: f32,
    created: Instant,
}

struct Visual {
    image: Arc<ZoomImage>,
    revision: u8,
    cover: ZoomFrame,
    plan: Option<ZoomPlan>,
    started: Option<Instant>,
    fade: Option<Instant>,
    painted: bool,
    moving_sampled: bool,
    stack_ready: bool,
    error: Option<String>,
}

struct Renderer {
    renderer: ZoomRenderer,
    loaded: Option<(u64, u8)>,
}

enum Work {
    VerifyCover,
    ReadTarget,
}

enum Reply {
    Prepared {
        bounds: [i32; 4],
        lease: Box<window_effects_x11::OpacityLease>,
        image: Arc<ZoomImage>,
        cover: ZoomFrame,
    },
    CoverReady,
    TargetReady {
        rect: [i32; 4],
        plan: Box<ZoomPlan>,
        extended: Option<ZoomImage>,
    },
    Pending,
}

struct Worker {
    send: mpsc::Sender<Work>,
    recv: Receiver<Result<Reply, String>>,
    waiting: bool,
}

impl Worker {
    fn start(req: &Request, image: egui::ColorImage, ctx: egui::Context) -> Self {
        let (send, tasks) = mpsc::channel();
        let (results, recv) = mpsc::channel();
        let (source, target, dpi, operation) = (req.source, req.target, req.dpi, req.operation);
        std::thread::spawn(move || {
            let publish = |result| {
                let sent = results.send(result).is_ok();
                ctx.request_repaint_of(egui::ViewportId::ROOT);
                sent
            };
            let run = || -> Result<(), String> {
                let size = image.size.map(|v| v as u32);
                if size != [source[2] as u32, source[3] as u32] {
                    return Err("Settings resized during capture".into());
                }
                let native = window_zoom_x11::prepare(SETTINGS_TITLE, source)?;
                let root = native.observer.root_rect()?;
                let work = native.context.target_workarea;
                let workarea = px([work.left, work.top, work.width(), work.height()]);
                // Use the actual WM workarea. A managed tool window spanning
                // a reserved panel can be shifted by KWin on its initial map.
                let left = work.left.min(source[0]).max(root[0]);
                let top = work.top.min(source[1]).max(root[1]);
                let right = work.right.max(source[0] + source[2]).min(root[0] + root[2]);
                let bottom = work
                    .bottom
                    .max(source[1] + source[3])
                    .min(root[1] + root[3]);
                let bounds = [left, top, right - left, bottom - top];
                let initial = px(source);
                let geometry = ZoomGeometry {
                    from: initial,
                    to: initial,
                    workarea,
                    capture_size: size,
                    dpi,
                };
                let cover = ZoomPlan::new(geometry, ZoomMode::Clip)
                    .and_then(|plan| plan.sample(0.0))
                    .map_err(|e| e.to_string())?;
                let raw = Arc::new(ZoomImage {
                    size,
                    pixels: image.as_raw().to_vec(),
                });
                if !publish(Ok(Reply::Prepared {
                    bounds,
                    lease: Box::new(native.lease),
                    image: raw.clone(),
                    cover,
                })) {
                    return Ok(());
                }
                let mut previous = None;
                while let Ok(task) = tasks.recv() {
                    let result = match task {
                        Work::VerifyCover => {
                            trace("readback_started", operation, "");
                            if native
                                .observer
                                .first_snapshot_ready(bounds, source, &image)?
                            {
                                trace("readback_matched", operation, "");
                                Reply::CoverReady
                            } else {
                                Reply::Pending
                            }
                        }
                        Work::ReadTarget => {
                            let sample = native.observer.read_target()?;
                            if sample.mapped
                                && sample.maximized_axes == [target; 2]
                                && sample.rect != source
                                && previous == Some(sample)
                            {
                                let to = px(sample.rect);
                                let to = if target {
                                    RectPx {
                                        left: to.left.max(workarea.left),
                                        top: to.top.max(workarea.top),
                                        right: to.right.min(workarea.right),
                                        bottom: to.bottom.min(workarea.bottom),
                                    }
                                } else {
                                    to
                                };
                                let geometry = ZoomGeometry { to, ..geometry };
                                let extended = zoom::grow_rgba(
                                    &raw.pixels,
                                    size,
                                    [to.width() as u32, to.height() as u32],
                                    13.0 * dpi / 96.0,
                                )
                                .ok();
                                let mode = if extended.is_some() {
                                    ZoomMode::Clip
                                } else {
                                    ZoomMode::ScaleFallback
                                };
                                let plan =
                                    ZoomPlan::new(geometry, mode).map_err(|e| e.to_string())?;
                                Reply::TargetReady {
                                    rect: sample.rect,
                                    plan: Box::new(plan),
                                    extended,
                                }
                            } else {
                                previous = Some(sample);
                                Reply::Pending
                            }
                        }
                    };
                    if !publish(Ok(result)) {
                        break;
                    }
                }
                Ok(())
            };
            if let Err(error) = run() {
                publish(Err(error));
            }
        });
        Self {
            send,
            recv,
            waiting: true,
        }
    }

    fn request(&mut self, task: Work) -> Result<(), String> {
        if !self.waiting {
            self.send
                .send(task)
                .map_err(|_| "Zoom observation worker stopped".to_owned())?;
            self.waiting = true;
        }
        Ok(())
    }

    fn reply(&mut self) -> Result<Option<Reply>, String> {
        if !self.waiting {
            return Ok(None);
        }
        match self.recv.try_recv() {
            Ok(value) => {
                self.waiting = false;
                value.map(Some)
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err("Zoom observation worker stopped".into()),
        }
    }
}

type Capture = Receiver<Result<egui::ColorImage, String>>;

enum Phase {
    Capture(Option<Capture>),
    Prepare,
    Cover,
    Resize(Instant),
    Motion {
        target_rect: [i32; 4],
        ready: Option<Box<ReadyTracker>>,
    },
    Fade(Instant),
}

struct Active {
    request: Request,
    phase: Phase,
    worker: Option<Worker>,
    visual: Option<Arc<Mutex<Visual>>>,
    bounds: [i32; 4],
    lease: Option<Box<window_effects_x11::OpacityLease>>,
    stack_generation: u64,
    stack_ready: bool,
    committed: Option<Instant>,
}

pub(super) struct WindowZoom {
    renderer: Option<Arc<Mutex<Renderer>>>,
    active: Option<Active>,
    generation: u64,
    dock_required: bool,
    cleanup: Vec<u64>,
    signature: Option<Capture>,
    next_signature: Option<Instant>,
    intent: Option<(bool, Instant)>,
}

impl WindowZoom {
    pub fn new(gl: Arc<eframe::glow::Context>) -> Self {
        let renderer = ZoomRenderer::new(gl)
            .map_err(|error| eprintln!("Zoom: {error}"))
            .ok();
        Self {
            renderer: renderer.map(|renderer| {
                Arc::new(Mutex::new(Renderer {
                    renderer,
                    loaded: None,
                }))
            }),
            active: None,
            generation: 0,
            dock_required: false,
            cleanup: Vec::new(),
            signature: None,
            next_signature: None,
            intent: None,
        }
    }

    fn next_generation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    fn native_action(ctx: &egui::Context, target: bool) {
        let view = settings_window::viewport_id();
        ctx.send_viewport_cmd_to(view, egui::ViewportCommand::Maximized(target));
        ctx.request_repaint_of(view);
    }

    pub fn toggle(&mut self, ctx: &egui::Context, animate: bool) {
        let observed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let pending = self
            .intent
            .filter(|(target, since)| *target != observed && since.elapsed() < VISIBLE_LIMIT);
        let target = !self
            .active
            .as_ref()
            .map(|a| a.request.target)
            .or(pending.map(|(target, _)| target))
            .unwrap_or(observed);
        let in_transition =
            self.active.as_ref().is_some_and(|a| a.committed.is_some()) || pending.is_some();
        self.cancel(ctx);
        self.intent = Some((target, Instant::now()));
        if target == observed && !in_transition {
            return;
        }
        let source = physical_rect(ctx, ctx.content_rect()).map(|r| {
            [
                r.left().round() as i32,
                r.top().round() as i32,
                r.width().round() as i32,
                r.height().round() as i32,
            ]
        });
        let Some(source) = source.filter(|_| animate && !in_transition && self.renderer.is_some())
        else {
            Self::native_action(ctx, target);
            return;
        };
        let operation = self.next_generation();
        trace("requested", operation, target);
        self.active = Some(Active {
            request: Request {
                operation,
                target,
                source,
                dpi: ctx.pixels_per_point() * 96.0,
                created: Instant::now(),
            },
            phase: Phase::Capture(None),
            worker: None,
            visual: None,
            bounds: [0, 0, 1, 1],
            lease: None,
            stack_generation: operation,
            stack_ready: !self.dock_required,
            committed: None,
        });
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    fn capture(ctx: &egui::Context, name: &str) -> Capture {
        let (send, recv) = mpsc::sync_channel(1);
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new(name),
        ))
        .add(GlassRenderer::capture(ctx.content_rect(), send));
        recv
    }

    /// Runs after the Settings viewport's complete contents have been queued.
    pub fn settings_frame(&mut self, ctx: &egui::Context) {
        if self
            .intent
            .is_some_and(|(target, _)| ctx.input(|i| i.viewport().maximized) == Some(target))
        {
            self.intent = None;
        }
        let Some(active) = &mut self.active else {
            return;
        };
        match &mut active.phase {
            Phase::Capture(slot) if slot.is_none() => {
                *slot = Some(Self::capture(ctx, "zoom-source"));
            }
            Phase::Motion {
                target_rect,
                ready: Some(_),
            } if self.signature.is_none()
                && self
                    .next_signature
                    .is_none_or(|when| Instant::now() >= when) =>
            {
                let [_, _, w, h] = *target_rect;
                let physical_size = ctx.content_rect().size() * ctx.pixels_per_point();
                if (physical_size.x - w as f32).abs() <= 1.0
                    && (physical_size.y - h as f32).abs() <= 1.0
                {
                    self.signature = Some(Self::capture(ctx, "zoom-ready"));
                    self.next_signature = Some(Instant::now() + OBSERVE_INTERVAL);
                }
            }
            _ => {}
        }
    }

    /// A committed snapshot owns the visual until the resize completes. Avoid
    /// rendering the new, often much larger, Settings surface before motion.
    pub fn holds_settings_content(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.committed.is_some() && active.lease.is_some())
    }

    pub fn set_dock_required(&mut self, required: bool) {
        if self.dock_required == required {
            return;
        }
        self.dock_required = required;
        let generation = self.next_generation();
        if let Some(active) = &mut self.active {
            active.stack_generation = generation;
            active.stack_ready = !required;
            if let Some(visual) = &active.visual {
                visual.lock().unwrap().stack_ready = !required;
            }
        }
    }

    pub fn stacking(&self) -> Option<(u64, [i32; 4], bool)> {
        self.active
            .as_ref()
            .filter(|a| a.visual.is_some())
            .map(|a| {
                (
                    a.stack_generation,
                    a.bounds,
                    self.dock_required && !a.stack_ready,
                )
            })
    }

    pub fn confirm_stack(&mut self, ctx: &egui::Context, generation: u64) {
        if let Some(active) = self
            .active
            .as_mut()
            .filter(|a| a.stack_generation == generation)
        {
            if !active.stack_ready {
                trace("dock_order_ready", active.request.operation, "");
                ctx.request_repaint_of(id());
            }
            active.stack_ready = true;
            if let Some(visual) = &active.visual {
                visual.lock().unwrap().stack_ready = true;
            }
        }
    }

    pub fn cancel(&mut self, ctx: &egui::Context) {
        if let Some(active) = self.active.take() {
            self.retire(ctx, active);
        }
        self.intent = None;
    }

    pub fn finish(&mut self, ctx: &egui::Context) {
        if let Some(active) = self.active.take() {
            if active.committed.is_none() {
                Self::native_action(ctx, active.request.target);
            }
            self.retire(ctx, active);
        }
    }

    fn retire(&mut self, ctx: &egui::Context, mut active: Active) {
        if let Some(mut lease) = active.lease.take() {
            if let Err(error) = lease.restore() {
                eprintln!("Zoom: {error}");
            }
        }
        if active.visual.is_some() {
            ctx.send_viewport_cmd_to(id(), egui::ViewportCommand::Visible(false));
            self.cleanup.push(active.request.operation);
        }
        self.signature = None;
        self.next_signature = None;
        trace("retired", active.request.operation, "");
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    pub fn update(&mut self, ctx: &egui::Context, settings_open: bool) {
        if let Some(mut active) = self.active.take() {
            match self.advance(ctx, &mut active) {
                Ok(true) => self.active = Some(active),
                Ok(false) => self.retire(ctx, active),
                Err(error) => {
                    eprintln!("Zoom: {error}");
                    trace("fallback", active.request.operation, &error);
                    if active.committed.is_none() {
                        Self::native_action(ctx, active.request.target);
                    }
                    self.retire(ctx, active);
                }
            }
        }
        if let Some(renderer) = &self.renderer {
            if !self.cleanup.is_empty() {
                let ops = std::mem::take(&mut self.cleanup);
                let renderer = Arc::clone(renderer);
                ctx.layer_painter(egui::LayerId::background())
                    .add(egui::PaintCallback {
                        rect: ctx.content_rect(),
                        callback: Arc::new(egui_glow::CallbackFn::new(move |_, _| {
                            let mut r = renderer.lock().unwrap();
                            if r.loaded.is_some_and(|(op, _)| ops.contains(&op)) {
                                r.renderer.clear();
                                r.loaded = None;
                            }
                        })),
                    });
            }
        }
        if let Some(active) = &self.active {
            let interval = if matches!(active.phase, Phase::Cover) {
                Duration::from_millis(40)
            } else {
                OBSERVE_INTERVAL
            };
            ctx.request_repaint_after(interval);
            if active.visual.is_some() {
                self.show(ctx, active);
                return;
            }
        }
        if settings_open && self.renderer.is_some() {
            ctx.show_viewport_deferred(id(), overlay_builder().with_visible(false), |_, _| {});
        }
    }

    fn advance(&mut self, ctx: &egui::Context, active: &mut Active) -> Result<bool, String> {
        let op = active.request.operation;
        if active.committed.is_none() && active.request.created.elapsed() >= PREPARE_LIMIT {
            let phase = match active.phase {
                Phase::Capture(_) => "framebuffer capture",
                Phase::Prepare => "native preparation",
                Phase::Cover if !active.stack_ready => "Dock order",
                Phase::Cover => "first snapshot readback",
                _ => "unexpected pre-commit state",
            };
            return Err(format!(
                "{phase} did not complete before the first-frame deadline"
            ));
        }
        if active.lease.is_some()
            && active
                .committed
                .is_some_and(|at| at.elapsed() >= VISIBLE_LIMIT)
        {
            let phase = if matches!(active.phase, Phase::Motion { .. }) {
                "snapshot motion/reveal"
            } else {
                "native resize"
            };
            return Err(format!("{phase} exceeded the visibility deadline"));
        }
        if let Some(visual) = &active.visual {
            if let Some(error) = visual.lock().unwrap().error.take() {
                return Err(error);
            }
        }
        match &mut active.phase {
            Phase::Capture(Some(capture)) => match capture.try_recv() {
                Ok(result) => {
                    active.worker = Some(Worker::start(&active.request, result?, ctx.clone()));
                    active.phase = Phase::Prepare;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(_) => return Err("Settings capture stopped before painting".into()),
            },
            Phase::Prepare => {
                let worker = active.worker.as_mut().expect("prepare worker");
                if let Some(Reply::Prepared {
                    bounds,
                    lease,
                    image,
                    cover,
                }) = worker.reply()?
                {
                    trace("prepared_overlay", op, format_args!("{bounds:?}"));
                    active.bounds = bounds;
                    active.lease = Some(lease);
                    active.visual = Some(Arc::new(Mutex::new(Visual {
                        image,
                        revision: 0,
                        cover,
                        plan: None,
                        started: None,
                        fade: None,
                        painted: false,
                        moving_sampled: false,
                        stack_ready: active.stack_ready,
                        error: None,
                    })));
                    active.phase = Phase::Cover;
                }
            }
            Phase::Cover => {
                let worker = active.worker.as_mut().expect("cover worker");
                if let Some(Reply::CoverReady) = worker.reply()? {
                    if !active.stack_ready {
                        return Ok(true);
                    }
                    trace("first_snapshot_ready", op, "");
                    active.lease.as_mut().expect("prepared lease").hide()?;
                    Self::native_action(ctx, active.request.target);
                    let now = Instant::now();
                    active.committed = Some(now);
                    active.phase = Phase::Resize(now);
                    trace("native_requested", op, active.request.target);
                } else if active.stack_ready
                    && active.visual.as_ref().unwrap().lock().unwrap().painted
                {
                    worker.request(Work::VerifyCover)?;
                }
            }
            Phase::Resize(at) if at.elapsed() >= Duration::from_millis(40) => {
                let worker = active.worker.as_mut().expect("resize worker");
                if let Some(Reply::TargetReady {
                    rect,
                    plan,
                    extended,
                }) = worker.reply()?
                {
                    let mut visual = active.visual.as_ref().unwrap().lock().unwrap();
                    if let Some(image) = extended {
                        visual.image = Arc::new(image);
                        visual.revision = 1;
                    }
                    trace("resize_elapsed_ms", op, ms(at.elapsed()));
                    trace("planned_ms", op, plan.duration_ms());
                    visual.plan = Some(*plan);
                    ctx.request_repaint_of(id());
                    active.phase = Phase::Motion {
                        target_rect: rect,
                        ready: None,
                    };
                    active.worker = None;
                } else {
                    worker.request(Work::ReadTarget)?;
                }
            }
            Phase::Motion { ready, .. } => {
                let mut visual = active.visual.as_ref().unwrap().lock().unwrap();
                if let (Some(started), Some(plan)) = (visual.started, &visual.plan) {
                    let elapsed = ms(started.elapsed());
                    if ready.is_none() && elapsed >= plan.native_show_delay_ms() {
                        let mut lease = active.lease.take().expect("active opacity lease");
                        lease.restore()?;
                        *ready = Some(Box::new(
                            ReadyTracker::new(elapsed, plan.duration_ms(), false)
                                .map_err(|e| e.to_string())?,
                        ));
                        trace("native_shown_ms", op, elapsed);
                    }
                    if let Some(ready) = ready {
                        ctx.request_repaint_of(settings_window::viewport_id());
                        let signature = self.read_signature();
                        if ready
                            .observe(elapsed, signature.as_ref())
                            .map_err(|e| e.to_string())?
                        {
                            let now = Instant::now();
                            visual.fade = Some(now);
                            ctx.request_repaint_of(id());
                            active.phase = Phase::Fade(now);
                            trace("fade_ms", op, elapsed);
                        }
                    }
                }
            }
            Phase::Fade(at)
                if ms(at.elapsed()) >= zoom::ZOOM_FADE_MS + zoom::ZOOM_FADE_CLEANUP_MS =>
            {
                return Ok(false)
            }
            _ => {}
        }
        Ok(true)
    }

    fn read_signature(&mut self) -> Option<WindowSignature> {
        let result = self.signature.as_ref()?.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return None;
        }
        self.signature = None;
        let image = result.ok()?.ok()?;
        zoom::signature_rgba(image.as_raw(), image.size.map(|n| n as u32)).ok()
    }

    fn show(&self, ctx: &egui::Context, active: &Active) {
        let [x, y, w, h] = active.bounds.map(|n| n as f32);
        let bounds = Rect::from_min_size(pos2(x, y), vec2(w, h));
        let ppp = ctx.pixels_per_point();
        let visual = Arc::downgrade(active.visual.as_ref().unwrap());
        let renderer = Arc::downgrade(self.renderer.as_ref().unwrap());
        let op = active.request.operation;
        let repaint_needed = {
            let state = active.visual.as_ref().unwrap().lock().unwrap();
            (state.stack_ready && !state.painted)
                || (state.plan.is_some() && state.started.is_none())
                || state
                    .fade
                    .is_some_and(|at| ms(at.elapsed()) < zoom::ZOOM_FADE_MS)
        };
        ctx.show_viewport_deferred(
            id(),
            overlay_builder()
                .with_position(bounds.min / ppp)
                .with_inner_size(bounds.size() / ppp)
                .with_visible(true),
            move |ctx, class| {
                let (Some(visual), Some(renderer)) = (visual.upgrade(), renderer.upgrade()) else {
                    return;
                };
                if class == egui::ViewportClass::Embedded {
                    return;
                }
                let level = egui::Id::new("zoom-level-operation");
                let needs_level = ctx.data_mut(|data| {
                    let key = level.with("sent");
                    let needs = data.get_temp::<u64>(key) != Some(op);
                    if needs {
                        data.insert_temp(key, op);
                    }
                    needs
                });
                if needs_level {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                        egui::WindowLevel::AlwaysOnTop,
                    ));
                }
                let actual = physical_rect(ctx, ctx.content_rect());
                if actual.is_none_or(|r| {
                    r.min.distance(bounds.min) > 1.0 || (r.size() - bounds.size()).length() > 1.0
                }) {
                    let ppp = ctx.pixels_per_point();
                    let key = level.with("geometry");
                    let changed = ctx.data_mut(|data| {
                        let rect = data.get_temp::<Option<Rect>>(key);
                        if rect == Some(actual) {
                            return false;
                        }
                        data.insert_temp(key, actual);
                        true
                    });
                    if changed {
                        trace(
                            "geometry_pending",
                            op,
                            format_args!("{actual:?} expected {bounds:?}"),
                        );
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(bounds.min / ppp));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(bounds.size() / ppp));
                } else if visual.lock().unwrap().stack_ready {
                    let repaint = ctx.clone();
                    let visual = Arc::downgrade(&visual);
                    ctx.layer_painter(egui::LayerId::background())
                        .add(egui::PaintCallback {
                            rect: ctx.content_rect(),
                            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                                let Some(visual) = visual.upgrade() else {
                                    return;
                                };
                                let mut visual = visual.lock().unwrap();
                                if !visual.stack_ready {
                                    return;
                                }
                                let mut renderer = renderer.lock().unwrap();
                                let was_painted = visual.painted;
                                let was_started = visual.started.is_some();
                                let result = paint(
                                    &mut visual,
                                    &mut renderer,
                                    op,
                                    bounds.min,
                                    &info,
                                    painter.intermediate_fbo(),
                                );
                                if let Err(error) = result {
                                    visual.error = Some(error);
                                    repaint.request_repaint_of(egui::ViewportId::ROOT);
                                } else if !was_painted || was_started != visual.started.is_some() {
                                    repaint.request_repaint_of(egui::ViewportId::ROOT);
                                }
                            })),
                        });
                }
                let state = visual.lock().unwrap();
                if state.plan.as_ref().is_some_and(|plan| {
                    state
                        .started
                        .is_none_or(|at| ms(at.elapsed()) < plan.duration_ms())
                        || state
                            .fade
                            .is_some_and(|f| ms(f.elapsed()) < zoom::ZOOM_FADE_MS)
                }) {
                    ctx.request_repaint();
                } else if !state.painted && state.stack_ready {
                    ctx.request_repaint_after(OBSERVE_INTERVAL);
                }
            },
        );
        if repaint_needed {
            ctx.request_repaint_of(id());
        }
    }

    pub fn destroy(&mut self) {
        self.active = None;
        if let Some(renderer) = &self.renderer {
            renderer.lock().unwrap().renderer.destroy();
        }
    }
}

fn overlay_builder() -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_position([0.0, 0.0])
        .with_inner_size([1.0, 1.0])
        .with_clamp_size_to_monitor_size(false)
        .with_decorations(false)
        .with_transparent(true)
        .with_active(false)
        .with_taskbar(false)
        .with_mouse_passthrough(true)
        .with_window_type(egui::X11WindowType::Utility)
        .with_window_level(egui::WindowLevel::AlwaysOnTop)
}

fn paint(
    state: &mut Visual,
    renderer: &mut Renderer,
    operation: u64,
    origin: egui::Pos2,
    info: &egui::PaintCallbackInfo,
    parent: Option<eframe::glow::Framebuffer>,
) -> Result<(), String> {
    let binding = (operation, state.revision);
    if renderer.loaded != Some(binding) {
        renderer.loaded = None;
        renderer.renderer.prepare(&state.image)?;
        renderer.loaded = Some(binding);
    }
    let elapsed = state.started.map_or(0.0, |at| ms(at.elapsed()));
    let mut frame = if let Some(plan) = &state.plan {
        plan.sample(elapsed).map_err(|e| e.to_string())?
    } else {
        state.cover
    };
    if let Some(fade) = state.fade {
        frame.opacity = zoom::fade_opacity(ms(fade.elapsed())).map_err(|e| e.to_string())?;
    }
    frame.position[0] -= origin.x;
    frame.position[1] -= origin.y;
    renderer.renderer.paint(info, parent, &frame)?;
    if state.started.is_some() && !frame.done && !state.moving_sampled {
        trace("motion_sample_ms", operation, elapsed);
        state.moving_sampled = true;
    }
    if !state.painted {
        trace("cover_drawn", operation, "");
    }
    state.painted = true;
    if state.plan.is_some() && state.started.is_none() {
        state.started = Some(Instant::now());
        trace("motion_started", operation, "");
    }
    Ok(())
}
