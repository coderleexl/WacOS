//! Native-window Genie coordinator. Captures the actual owning framebuffer,
//! prepares the source texture levels off-thread, then presents an independent
//! transparent viewport before asking the WM to minimize the real window.
#[cfg(test)]
#[path = "window_effects_tests.rs"]
mod tests;

use super::{genie_gl::GenieRenderer, *};
use eframe::egui_glow;
use std::collections::VecDeque;
use wacos_linux_preview::genie::{
    self, GenieDirection, GenieEvent, GenieGeometry, GenieLifecycle, GeniePlan, GenieTextureLevel,
    RectPx,
};

/// Opt-in diagnostics only. UTC associates these records with external capture
/// anchors; trace_us is a separate monotonic clock, never the animation clock.
/// CPU-side spans include driver blocking and trace overhead, not GPU execution
/// time. In particular, a successful paint/ACK is not a presentation fence.
fn genie_trace_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("WACOS_GENIE_TRACE").is_ok_and(|v| v == "1"))
}

fn trace_utc_us() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros()
}

fn genie_trace(token: u64, event: &str, fields: impl FnOnce() -> serde_json::Value) {
    if !genie_trace_enabled() {
        return;
    }
    static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let trace_us = ORIGIN.get_or_init(Instant::now).elapsed().as_micros();
    let utc_us = trace_utc_us();
    let mut fields = fields();
    fields["utc_us"] = serde_json::json!(utc_us);
    fields["trace_us"] = serde_json::json!(trace_us);
    fields["token"] = serde_json::json!(token);
    fields["event"] = serde_json::json!(event);
    eprintln!("GENIE_TRACE {fields}");
}

/// Inclusive UI callback span, reported once on return (including early returns).
/// Immediate child rendering can nest inside ROOT; do not add these durations.
pub(super) struct UiTraceSpan {
    stage: &'static str,
    viewport: egui::ViewportId,
    viewport_minimized: Option<bool>,
    started_utc_us: u128,
    started: Instant,
}

pub(super) fn ui_trace_span(stage: &'static str, ctx: &egui::Context) -> Option<UiTraceSpan> {
    if !genie_trace_enabled() {
        return None;
    }
    Some(UiTraceSpan {
        stage,
        viewport: ctx.viewport_id(),
        viewport_minimized: ctx.input(|i| i.viewport().minimized),
        started_utc_us: trace_utc_us(),
        started: Instant::now(),
    })
}

impl Drop for UiTraceSpan {
    fn drop(&mut self) {
        let cpu_side_us = self.started.elapsed().as_micros();
        genie_trace(0, "ui_span", || {
            serde_json::json!({ "stage": self.stage, "viewport": format!("{:?}", self.viewport),
                "viewport_minimized": self.viewport_minimized,
                "started_utc_us": self.started_utc_us, "cpu_side_us": cpu_side_us })
        });
    }
}

struct GenieTraceSpan {
    token: u64,
    end_event: &'static str,
    elapsed_ms: f64,
    started: Instant,
}

impl GenieTraceSpan {
    fn begin(
        token: u64,
        begin_event: &'static str,
        end_event: &'static str,
        elapsed_ms: f64,
    ) -> Option<Self> {
        if !genie_trace_enabled() {
            return None;
        }
        genie_trace(
            token,
            begin_event,
            || serde_json::json!({ "elapsed_ms": elapsed_ms }),
        );
        Some(Self {
            token,
            end_event,
            elapsed_ms,
            started: Instant::now(),
        })
    }
}

impl Drop for GenieTraceSpan {
    fn drop(&mut self) {
        let cpu_side_us = self.started.elapsed().as_micros();
        genie_trace(
            self.token,
            self.end_event,
            || serde_json::json!({ "elapsed_ms": self.elapsed_ms, "cpu_side_us": cpu_side_us }),
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum WindowKey {
    Viewport(egui::ViewportId),
}

#[derive(Clone)]
pub(super) struct MinimizedWindow {
    pub key: WindowKey,
    pub app_id: String,
    pub title: String,
    pub texture: egui::TextureHandle,
    pub size: [u32; 2],
}

#[derive(Default)]
pub(super) struct DockTargets {
    pub apps: HashMap<String, Rect>,
    pub minimized: HashMap<WindowKey, Rect>,
    pub fallback: Option<Rect>,
}

/// egui viewport positions and UI coordinates are points; source Genie geometry
/// and capture texels are physical pixels. Never invent a missing screen origin.
pub(super) fn physical_rect(ctx: &egui::Context, local: Rect) -> Option<Rect> {
    let origin = ctx.input(|i| i.viewport().inner_rect)?.min;
    let ppp = ctx.pixels_per_point();
    let rect = Rect::from_min_max(
        (origin + local.min.to_vec2()) * ppp,
        (origin + local.max.to_vec2()) * ppp,
    );
    (rect.is_finite() && rect.is_positive()).then_some(rect)
}

fn overlay_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("wacos-native-genie")
}
fn native_action(ctx: &egui::Context, key: WindowKey, minimized: bool) {
    match key {
        WindowKey::Viewport(id) => {
            ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Minimized(minimized));
            if !minimized {
                ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
                ctx.request_repaint_of(id);
            }
        }
    }
}
fn source_rect(rect: Rect) -> RectPx {
    RectPx {
        left: rect.left(),
        top: rect.top(),
        right: rect.right(),
        bottom: rect.bottom(),
    }
}
fn overlay_bounds(window: Rect, slot: Rect) -> Rect {
    let bounds = window.union(slot).expand(2.0);
    Rect::from_min_max(bounds.min.floor(), bounds.max.ceil())
}

struct WindowRecord {
    key: WindowKey,
    app_id: String,
    title: String,
    rect: Rect,
    minimized: bool,
    requested_minimized: Option<(bool, Instant)>,
    image: Option<Arc<egui::ColorImage>>,
    texture: Option<egui::TextureHandle>,
}
struct Request {
    token: u64,
    key: WindowKey,
    title: String,
    direction: GenieDirection,
    animate: bool,
    window: Rect,
    slot: Rect,
    started: Instant,
}
struct Upload {
    plan: GeniePlan,
    levels: Vec<GenieTextureLevel>,
}
struct Prepared {
    upload: Upload,
    lease: super::window_effects_x11::OpacityLease,
}
enum Pending {
    Capture(Request, Receiver<Result<egui::ColorImage, String>>),
    Prepare(Request, Receiver<Result<Prepared, String>>),
}
struct Active {
    request: Request,
    bounds: Rect,
    upload: Arc<Mutex<Option<Upload>>>,
    ready: Receiver<Result<(), String>>,
    acknowledge: mpsc::SyncSender<Result<(), String>>,
    started: Option<f64>,
    dock_ready: bool,
    level_requested: bool,
    lease: super::window_effects_x11::OpacityLease,
}
struct State {
    records: HashMap<WindowKey, WindowRecord>,
    minimized_order: Vec<WindowKey>,
    targets: DockTargets,
    pending: Option<Pending>,
    active: Option<Active>,
    lifecycle: GenieLifecycle,
    token: u64,
    enabled: bool,
    into_icon: bool,
    dock_stacking_required: bool,
    cleanup: bool,
    overlay_created: bool,
    errors: VecDeque<String>,
}

#[derive(Clone)]
pub(super) struct WindowEffects {
    ctx: egui::Context,
    renderer: Option<Arc<Mutex<GenieRenderer>>>,
    state: Arc<Mutex<State>>,
}
impl WindowEffects {
    /// Creation and destruction are called with the owning eframe GL context.
    pub fn new(ctx: egui::Context, gl: Arc<eframe::glow::Context>) -> Self {
        let mut errors = VecDeque::new();
        let renderer = match GenieRenderer::new(gl) {
            Ok(renderer) => Some(Arc::new(Mutex::new(renderer))),
            Err(error) => {
                errors.push_back(error);
                None
            }
        };
        Self {
            ctx,
            renderer,
            state: Arc::new(Mutex::new(State {
                records: HashMap::new(),
                minimized_order: Vec::new(),
                targets: DockTargets::default(),
                pending: None,
                active: None,
                lifecycle: GenieLifecycle::default(),
                token: 0,
                enabled: true,
                into_icon: false,
                dock_stacking_required: false,
                cleanup: false,
                overlay_created: false,
                errors,
            })),
        }
    }

    pub fn options(&self, settings: &Settings) {
        let mut state = self.state.lock().unwrap();
        let enabled = settings.enabled("genio", true) && self.renderer.is_some();
        state.into_icon = settings.enabled("dock_minimizar_no_icone", false);
        if state.enabled && !enabled {
            self.finish_locked(&mut state);
        }
        state.enabled = enabled;
    }

    /// A visible native Dock must be verified above the mapped transparent
    /// overlay before that overlay presents its first snapshot. Disabled or
    /// unavailable native Dock surfaces retain the original presentation path.
    pub fn set_dock_stacking_required(&self, required: bool) {
        let mut state = self.state.lock().unwrap();
        if state.dock_stacking_required == required {
            return;
        }
        state.dock_stacking_required = required;
        if let Some(active) = state
            .active
            .as_mut()
            .filter(|active| active.started.is_none())
        {
            active.dock_ready = !required;
            if required {
                // A frame queued before a newly enabled native Dock cannot
                // acknowledge this stricter first-frame condition. Preserve a
                // real rendering error so the ordinary failure path still runs.
                if let Ok(result) = active.ready.try_recv() {
                    if result.is_err() {
                        let _ = active.acknowledge.try_send(result);
                    }
                }
            }
        }
        drop(state);
        self.ctx.request_repaint_of(overlay_id());
    }

    /// Called only after the native worker read back the actual sibling order.
    /// Confirmation unlocks painting, never opacity or the animation clock.
    pub fn confirm_dock_stacking(&self, token: u64) {
        let mut state = self.state.lock().unwrap();
        let Some(active) = state
            .active
            .as_mut()
            .filter(|active| active.request.token == token)
        else {
            return;
        };
        if active.dock_ready {
            return;
        }
        active.dock_ready = true;
        genie_trace(token, "stack_ack_accepted", || serde_json::json!({}));
        drop(state);
        self.ctx.request_repaint_of(overlay_id());
    }

    pub fn observe(&self, ctx: &egui::Context, app_id: &str, title: String) {
        let Some(rect) = physical_rect(ctx, ctx.content_rect()) else {
            return;
        };
        let key = WindowKey::Viewport(ctx.viewport_id());
        let observed_minimized = ctx.input(|i| i.viewport().minimized);
        let mut state = self.state.lock().unwrap();
        let trace_token = state.token;
        let busy = state.active.as_ref().is_some_and(|a| a.request.key == key)
            || state
                .pending
                .as_ref()
                .is_some_and(|p| pending_request(p).key == key);
        let record = state.records.entry(key).or_insert_with(|| WindowRecord {
            key,
            app_id: app_id.into(),
            title: title.clone(),
            rect,
            minimized: false,
            requested_minimized: None,
            image: None,
            texture: None,
        });
        let mut changed = record.title != title;
        record.title = title;
        if !record.minimized && !busy {
            record.rect = rect;
        }
        if !busy {
            if let Some(minimized) = observed_minimized {
                let waiting = record.requested_minimized.is_some_and(|(requested, at)| {
                    requested != minimized && at.elapsed() < Duration::from_secs(2)
                });
                if !waiting {
                    if record.requested_minimized.is_some() || record.minimized != minimized {
                        genie_trace(
                            trace_token,
                            "native_observed",
                            || serde_json::json!({ "key": format!("{key:?}"), "minimized": minimized }),
                        );
                    }
                    record.requested_minimized = None;
                    changed |= record.minimized != minimized;
                    record.minimized = minimized;
                    if !minimized {
                        record.image = None;
                        record.texture = None;
                    }
                }
            }
        }
        let minimized = record.minimized;
        if !minimized {
            state.minimized_order.retain(|value| *value != key);
        }
        if changed {
            self.ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    pub fn forget(&self, key: WindowKey) {
        let mut state = self.state.lock().unwrap();
        let busy = state.active.as_ref().is_some_and(|a| a.request.key == key)
            || state
                .pending
                .as_ref()
                .is_some_and(|p| pending_request(p).key == key);
        let removed = state.records.remove(&key).is_some();
        state.minimized_order.retain(|value| *value != key);
        if busy {
            self.finish_locked(&mut state);
        }
        if removed || busy {
            self.ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    pub fn set_dock_targets(&self, targets: DockTargets) {
        self.state.lock().unwrap().targets = targets;
    }
    pub fn minimized_windows(&self) -> Vec<MinimizedWindow> {
        let state = self.state.lock().unwrap();
        state
            .minimized_order
            .iter()
            .filter_map(|key| {
                let record = state.records.get(key)?;
                if !record.minimized
                    || state.active.as_ref().is_some_and(|a| {
                        a.request.key == *key && a.request.direction == GenieDirection::Restore
                    })
                {
                    return None;
                }
                let image = record.image.as_ref()?;
                Some(MinimizedWindow {
                    key: record.key,
                    app_id: record.app_id.clone(),
                    title: record.title.clone(),
                    texture: record.texture.clone()?,
                    size: image.size.map(|v| v as u32),
                })
            })
            .collect()
    }
    pub fn is_animating(&self, key: WindowKey) -> bool {
        let state = self.state.lock().unwrap();
        state.active.as_ref().is_some_and(|a| a.request.key == key)
            || state
                .pending
                .as_ref()
                .is_some_and(|p| pending_request(p).key == key)
    }

    pub fn overlay_for_stacking(&self) -> Option<(u64, Rect, bool)> {
        let state = self.state.lock().unwrap();
        state.active.as_ref().map(|active| {
            (
                active.request.token,
                active.bounds,
                state.dock_stacking_required && !active.dock_ready,
            )
        })
    }

    /// Called on the owning native viewport after its controls are painted.
    /// Returns false only when the caller must issue ordinary minimization.
    pub fn minimize(&self, ctx: &egui::Context) -> bool {
        let key = WindowKey::Viewport(ctx.viewport_id());
        let mut state = self.state.lock().unwrap();
        if state.active.as_ref().is_some_and(|a| {
            a.request.key == key && a.request.direction == GenieDirection::Minimize
        }) || state.pending.as_ref().is_some_and(|p| {
            let request = pending_request(p);
            request.key == key && request.direction == GenieDirection::Minimize
        }) {
            return true;
        }
        let Some(record) = state.records.get(&key) else {
            return false;
        };
        let window = record.rect;
        let title = record.title.clone();
        let slot = (state
            .into_icon
            .then(|| state.targets.apps.get(&record.app_id))
            .flatten()
            .copied())
        .or(state.targets.fallback);
        let animate = state.enabled && slot.is_some();
        self.finish_locked(&mut state);
        state.token = state.token.wrapping_add(1);
        let request = Request {
            token: state.token,
            key,
            title,
            direction: GenieDirection::Minimize,
            animate,
            window,
            // This rectangle is never rendered when there is no Dock target.
            slot: slot.unwrap_or(window),
            started: Instant::now(),
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        state.pending = Some(Pending::Capture(request, receiver));
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new("genie-capture"),
        ))
        .add(GlassRenderer::capture(ctx.content_rect(), sender));
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
        true
    }

    pub fn restore_app(&self, app_id: &str) -> bool {
        let key = {
            let state = self.state.lock().unwrap();
            if state
                .records
                .values()
                .any(|r| r.app_id == app_id && !r.minimized)
            {
                return false;
            }
            state
                .minimized_order
                .iter()
                .rev()
                .find(|key| {
                    state
                        .records
                        .get(key)
                        .is_some_and(|r| r.app_id == app_id && r.minimized)
                })
                .copied()
        };
        key.is_some_and(|key| self.restore(key, None))
    }
    pub fn restore(&self, key: WindowKey, from: Option<Rect>) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(record) = state.records.get(&key) else {
            return false;
        };
        if !record.minimized {
            return false;
        }
        let window = record.rect;
        let title = record.title.clone();
        let image = record.image.clone();
        let slot = from
            .or_else(|| state.targets.minimized.get(&key).copied())
            .or_else(|| state.targets.apps.get(&record.app_id).copied())
            .or(state.targets.fallback);
        self.finish_locked(&mut state);
        if !state.enabled || image.is_none() || slot.is_none() {
            self.apply_native(&mut state, key, false);
            release_restored_snapshot(&mut state, key);
            return true;
        }
        state.token = state.token.wrapping_add(1);
        let request = Request {
            token: state.token,
            key,
            title,
            direction: GenieDirection::Restore,
            animate: true,
            window,
            slot: slot.unwrap(),
            started: Instant::now(),
        };
        state.pending = Some(prepare(request, image.unwrap(), self.ctx.clone()));
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
        true
    }

    fn apply_native(&self, state: &mut State, key: WindowKey, minimized: bool) {
        let Some(record) = state.records.get_mut(&key) else {
            return;
        };
        genie_trace(
            state.token,
            "native_command",
            || serde_json::json!({ "key": format!("{key:?}"), "minimized": minimized }),
        );
        native_action(&self.ctx, key, minimized);
        record.minimized = minimized;
        record.requested_minimized = Some((minimized, Instant::now()));
        if minimized {
            if !state.minimized_order.contains(&key) {
                state.minimized_order.push(key);
            }
        } else {
            state.minimized_order.retain(|value| *value != key);
        }
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    fn events_locked(&self, state: &mut State, events: Vec<GenieEvent>) {
        // Source cancellation releases the visuals before restoring the native
        // window. Keep this batch's target after taking `state.active` so that
        // the following RestoreWindow still reaches the same native window.
        let target = state
            .active
            .as_ref()
            .map(|a| (a.request.token, a.request.key));
        let mut released = None;
        for event in events {
            match event {
                GenieEvent::RestoreWindow { window_id } => {
                    let Some((_, key)) = target.filter(|(token, _)| *token == window_id) else {
                        continue;
                    };
                    genie_trace(window_id, "restore_window", || serde_json::json!({}));
                    if let Some(active) = state.active.as_mut() {
                        let _span = GenieTraceSpan::begin(
                            window_id,
                            "opacity_restore_begin",
                            "opacity_restore_end",
                            if genie_trace_enabled() {
                                active.started.map_or(0.0, |start| motion::now() - start)
                            } else {
                                0.0
                            },
                        );
                        if let Err(error) = active.lease.restore() {
                            eprintln!("Genie opacity restore: {error}");
                        }
                    }
                    self.apply_native(state, key, false);
                }
                GenieEvent::ReleaseSnapshot { window_id, .. } => {
                    if target.is_none_or(|(token, _)| token != window_id) {
                        continue;
                    }
                    genie_trace(window_id, "release_snapshot", || serde_json::json!({}));
                    if let Some(active) = state.active.take() {
                        released = Some(active.request.key);
                        drop(active);
                    }
                    state.cleanup = true;
                }
                GenieEvent::RefreshDock => self.ctx.request_repaint_of(egui::ViewportId::ROOT),
            }
        }
        if let Some(key) = released {
            release_restored_snapshot(state, key);
        }
    }
    fn finish_locked(&self, state: &mut State) {
        if let Some(pending) = state.pending.take() {
            let request = pending_request(&pending);
            genie_trace(request.token, "finish_pending", || serde_json::json!({}));
            self.apply_native(
                state,
                request.key,
                request.direction == GenieDirection::Minimize,
            );
            release_restored_snapshot(state, request.key);
        }
        let events = state.lifecycle.cancel();
        self.events_locked(state, events);
        if let Some(active) = state.active.take() {
            genie_trace(active.request.token, "finish_active", || {
                serde_json::json!({})
            });
            let key = active.request.key;
            let minimized = active.request.direction == GenieDirection::Minimize;
            drop(active);
            self.apply_native(state, key, minimized);
            release_restored_snapshot(state, key);
            state.cleanup = true;
        }
    }

    /// ROOT registers a persistent non-activating overlay. Only the overlay
    /// repaints during motion; root timers service preparation and WM handoff.
    pub fn update(&self, ctx: &egui::Context) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        if let Some(pending) = state.pending.take() {
            match pending {
                Pending::Capture(request, receiver) => match receiver.try_recv() {
                    Ok(Ok(image)) => {
                        let image = Arc::new(image);
                        if let Some(record) = state.records.get_mut(&request.key) {
                            record.texture = Some(ctx.load_texture(
                                format!("window-thumbnail-{}", request.token),
                                image.as_ref().clone(),
                                egui::TextureOptions::LINEAR,
                            ));
                            record.image = Some(Arc::clone(&image));
                            if request.animate {
                                state.pending = Some(prepare(request, image, ctx.clone()));
                            } else {
                                self.apply_native(&mut state, request.key, true);
                            }
                        }
                    }
                    Ok(Err(error)) => self.fail_request(&mut state, request, error),
                    Err(mpsc::TryRecvError::Empty)
                        if request.started.elapsed() < Duration::from_millis(1500) =>
                    {
                        state.pending = Some(Pending::Capture(request, receiver))
                    }
                    Err(_) => self.fail_request(
                        &mut state,
                        request,
                        "Window capture did not complete".into(),
                    ),
                },
                Pending::Prepare(request, receiver) => match receiver.try_recv() {
                    Ok(Ok(prepared)) => {
                        debug_assert_ne!(prepared.lease.window_id(), 0);
                        let bounds = overlay_bounds(request.window, request.slot);
                        let (sender, receiver) = mpsc::sync_channel(1);
                        genie_trace(request.token, "active_prepared", || {
                            serde_json::json!({ "direction": format!("{:?}", request.direction),
                                "dock_stacking_required": state.dock_stacking_required })
                        });
                        state.active = Some(Active {
                            request,
                            bounds,
                            upload: Arc::new(Mutex::new(Some(prepared.upload))),
                            ready: receiver,
                            acknowledge: sender,
                            started: None,
                            dock_ready: !state.dock_stacking_required,
                            level_requested: false,
                            lease: prepared.lease,
                        });
                    }
                    Ok(Err(error)) => self.fail_request(&mut state, request, error),
                    Err(mpsc::TryRecvError::Empty)
                        if request.started.elapsed() < Duration::from_secs(3) =>
                    {
                        state.pending = Some(Pending::Prepare(request, receiver))
                    }
                    Err(_) => self.fail_request(
                        &mut state,
                        request,
                        "Window animation preparation did not complete".into(),
                    ),
                },
            }
        }
        let ready = state.active.as_ref().and_then(|active| {
            let result = active.ready.try_recv().ok()?;
            // Never treat an early/stale success as a presented snapshot.
            // The GL callback also checks this gate immediately before draw.
            (result.is_err() || overlay_can_paint(&state, active.request.token)).then_some(result)
        });
        if let Some(ready) = ready {
            match ready {
                Ok(()) => {
                    if let Some(active) = state.active.as_ref().filter(|a| a.started.is_none()) {
                        genie_trace(active.request.token, "ready_accepted", || {
                            serde_json::json!({})
                        });
                    }
                    let hide_error = state
                        .active
                        .as_mut()
                        .filter(|a| a.started.is_none())
                        .and_then(|active| {
                            let _span = GenieTraceSpan::begin(
                                active.request.token,
                                "opacity_hide_begin",
                                "opacity_hide_end",
                                0.0,
                            );
                            active.lease.hide().err()
                        });
                    if let Some(error) = hide_error {
                        if let Some(active) = state.active.take() {
                            self.fail_request(&mut state, active.request, error);
                        }
                        state.cleanup = true;
                    }
                    if let Some(active) = state.active.as_mut().filter(|a| a.started.is_none()) {
                        let now = motion::now();
                        active.started = Some(now);
                        genie_trace(
                            active.request.token,
                            "started_assigned",
                            || serde_json::json!({ "motion_ms": now, "elapsed_ms": 0.0 }),
                        );
                        let (key, direction, token) = (
                            active.request.key,
                            active.request.direction,
                            active.request.token,
                        );
                        if direction == GenieDirection::Minimize {
                            self.apply_native(&mut state, key, true);
                        }
                        let events = state
                            .lifecycle
                            .start(token, direction, now)
                            .unwrap_or_default();
                        self.events_locked(&mut state, events);
                        ctx.request_repaint_of(overlay_id());
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                    }
                }
                Err(error) => {
                    if let Some(active) = state.active.take() {
                        self.fail_request(&mut state, active.request, error);
                    }
                    state.lifecycle.cancel();
                    state.cleanup = true;
                }
            }
        }
        let events = state.lifecycle.update(motion::now());
        self.events_locked(&mut state, events);
        if state.active.as_ref().is_some_and(|a| {
            a.started.is_none() && a.request.started.elapsed() > Duration::from_secs(4)
        }) {
            if let Some(active) = state.active.take() {
                self.fail_request(
                    &mut state,
                    active.request,
                    "Window animation overlay did not present".into(),
                );
            }
            state.cleanup = true;
        }
        if state.cleanup {
            state.cleanup = false;
            if let Some(renderer) = &self.renderer {
                let renderer = Arc::clone(renderer);
                let token = state.token;
                let state = Arc::clone(&self.state);
                ctx.layer_painter(egui::LayerId::background())
                    .add(egui::PaintCallback {
                        rect: ctx.content_rect(),
                        callback: Arc::new(egui_glow::CallbackFn::new(move |_, _| {
                            // An older root callback may be painted after a new
                            // overlay uploaded. Never clear that new animation.
                            let state = state.lock().unwrap();
                            if cleanup_may_clear(&state) {
                                if let Ok(mut renderer) = renderer.lock() {
                                    renderer.clear();
                                    genie_trace(token, "gl_snapshot_cleared", || {
                                        serde_json::json!({})
                                    });
                                }
                            }
                        })),
                    });
            }
        }
        let visible = state.active.is_some();
        // Upstream genio::create/comp_init creates its hidden 1×1 tool window
        // when the effect is enabled, before any first animation. Keep that
        // native surface alive across disabling and later restores as well.
        // Registering it here must not map it or start the animation clock.
        state.overlay_created |= state.enabled;
        let overlay_created = state.overlay_created;
        let bounds = state
            .active
            .as_ref()
            .map_or(Rect::from_min_size(pos2(0.0, 0.0), vec2(1.0, 1.0)), |a| {
                a.bounds
            });
        if state.pending.is_some() || state.active.as_ref().is_some_and(|a| a.started.is_none()) {
            ctx.request_repaint_after(Duration::from_millis(10));
        } else if let Some(active) = &state.active {
            let elapsed = motion::now() - active.started.unwrap_or_default();
            let remaining = if elapsed < 600.0 {
                600.0 - elapsed
            } else {
                16.0
            };
            ctx.request_repaint_after(Duration::from_secs_f64(remaining.max(1.0) / 1000.0));
        }
        let error = state.errors.pop_front();
        drop(state);
        if !overlay_created {
            return error;
        }
        let weak_state = Arc::downgrade(&self.state);
        let weak_renderer = self.renderer.as_ref().map(Arc::downgrade);
        let ppp = ctx.pixels_per_point();
        ctx.show_viewport_deferred(
            overlay_id(),
            egui::ViewportBuilder::default()
                .with_title("WacOS Genie")
                .with_position(bounds.min / ppp)
                .with_inner_size(bounds.size() / ppp)
                .with_min_inner_size([1.0, 1.0])
                .with_decorations(false)
                .with_transparent(true)
                .with_active(false)
                .with_taskbar(false)
                .with_mouse_passthrough(true)
                // A managed tool window shares the topmost layer with Dock.
                // Tooltip has a higher popup layer in KWin and cannot be
                // restacked below Dock, unlike the original WS_EX_TOOLWINDOW.
                .with_window_type(egui::X11WindowType::Utility)
                .with_window_level(egui::WindowLevel::AlwaysOnTop)
                .with_visible(visible),
            move |ctx, class| {
                // Context owns deferred callbacks; holding a strong Context in
                // its own callback would keep the effects and textures alive.
                if let Some(state) = weak_state.upgrade() {
                    let effects = Self {
                        ctx: ctx.clone(),
                        renderer: weak_renderer.as_ref().and_then(std::sync::Weak::upgrade),
                        state,
                    };
                    effects.overlay(ctx, class);
                }
            },
        );
        error
    }

    fn fail_request(&self, state: &mut State, request: Request, error: String) {
        genie_trace(
            request.token,
            "request_failed",
            || serde_json::json!({ "error": error }),
        );
        eprintln!("Genie: {error}");
        self.apply_native(
            state,
            request.key,
            request.direction == GenieDirection::Minimize,
        );
        release_restored_snapshot(state, request.key);
        state
            .errors
            .push_back("窗口动效暂不可用，已完成窗口操作".into());
    }
    fn overlay(&self, ctx: &egui::Context, class: egui::ViewportClass) {
        if class == egui::ViewportClass::Embedded {
            return;
        }
        let mut state = self.state.lock().unwrap();
        let Some(active) = state.active.as_mut() else {
            return;
        };
        if !active.level_requested {
            // Withdrawing a managed X11 tool window clears its WM state. The
            // unchanged viewport builder does not replay the level on restore.
            // Map before resending it, for every operation using this surface.
            genie_trace(
                active.request.token,
                "layer_command",
                || serde_json::json!({ "visible": true, "level": "AlwaysOnTop" }),
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::AlwaysOnTop,
            ));
            active.level_requested = true;
            ctx.request_repaint_after(Duration::from_millis(10));
            return;
        }
        let active = state.active.as_ref().unwrap();
        let elapsed = active
            .started
            .map_or(0.0, |started| motion::now() - started);
        let sampled_at = genie_trace_enabled().then(Instant::now);
        genie_trace(
            active.request.token,
            "overlay_sample",
            || serde_json::json!({ "elapsed_ms": elapsed, "waiting": active.started.is_none() }),
        );
        let expected = active.bounds;
        let Some(actual) = physical_rect(ctx, ctx.content_rect()) else {
            ctx.request_repaint_after(Duration::from_millis(10));
            return;
        };
        if actual.min.distance(expected.min) > 1.0
            || (actual.size() - expected.size()).length() > 1.0
        {
            // Constant requested geometry; never feed observations back as a
            // moving target. Wait for native placement before the first frame.
            let ppp = ctx.pixels_per_point();
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(expected.min / ppp));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(expected.size() / ppp));
            ctx.request_repaint_after(Duration::from_millis(10));
            return;
        }
        let token = active.request.token;
        if !overlay_can_paint(&state, token) {
            // eframe clears this native viewport to transparent even with no
            // shapes. Mapping that empty surface allows native stack readback;
            // the source stays visible and no snapshot success is acknowledged.
            ctx.request_repaint_after(Duration::from_millis(10));
            return;
        }
        let Some(renderer) = self.renderer.as_ref().cloned() else {
            return;
        };
        let upload = Arc::clone(&active.upload);
        let acknowledge = active.acknowledge.clone();
        let waiting = active.started.is_none();
        let parent = self.ctx.clone();
        let current_state = Arc::clone(&self.state);
        drop(state);
        ctx.layer_painter(egui::LayerId::background())
            .add(egui::PaintCallback {
                rect: ctx.content_rect(),
                callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                    let _callback_span = GenieTraceSpan::begin(
                        token,
                        "gl_callback_enter",
                        "gl_callback_exit",
                        elapsed,
                    );
                    genie_trace(token, "gl_callback_sample", || {
                        serde_json::json!({ "elapsed_ms": elapsed,
                            "sample_age_us": sampled_at.map(|at| at.elapsed().as_micros()) })
                    });
                    // A retained paint callback may outlive cancellation or a
                    // replacement. Do not upload or paint its previous snapshot
                    // into the new generation's overlay.
                    if !overlay_can_paint(&current_state.lock().unwrap(), token) {
                        genie_trace(token, "gl_callback_skipped", || serde_json::json!({}));
                        return;
                    }
                    let result = (|| {
                        let mut renderer =
                            renderer.lock().map_err(|_| "Genie renderer lock failed")?;
                        if let Some(upload) = upload
                            .lock()
                            .map_err(|_| "Genie upload lock failed")?
                            .take()
                        {
                            let _prepare_span = GenieTraceSpan::begin(
                                token,
                                "gl_prepare_begin",
                                "gl_prepare_end",
                                elapsed,
                            );
                            let mut geometry = upload.plan.geometry();
                            geometry.overlay_origin = [actual.min.x, actual.min.y];
                            let positioned = GeniePlan::new(geometry, upload.plan.direction())
                                .map_err(|e| e.to_string())?;
                            renderer.prepare(upload.plan, &upload.levels)?;
                            renderer.set_plan(positioned)?;
                        }
                        let _paint_span =
                            GenieTraceSpan::begin(token, "gl_paint_begin", "gl_paint_end", elapsed);
                        renderer.paint(&info, painter.intermediate_fbo(), elapsed)
                    })();
                    genie_trace(token, "gl_result", || {
                        serde_json::json!({ "elapsed_ms": elapsed, "ok": result.is_ok(),
                            "error": result.as_ref().err() })
                    });
                    if waiting || result.is_err() {
                        let sent = acknowledge.try_send(result);
                        genie_trace(token, "ready_sent", || {
                            serde_json::json!({ "accepted_by_channel": sent.is_ok(),
                                "elapsed_ms": elapsed })
                        });
                        parent.request_repaint_of(egui::ViewportId::ROOT);
                    }
                })),
            });
        ctx.request_repaint();
    }
    pub fn destroy(&self) {
        let mut state = self.state.lock().unwrap();
        self.finish_locked(&mut state);
        state.records.clear();
        state.minimized_order.clear();
        drop(state);
        if let Some(renderer) = &self.renderer {
            if let Ok(mut renderer) = renderer.lock() {
                renderer.destroy();
            }
        }
    }
}

fn overlay_can_paint(state: &State, token: u64) -> bool {
    state.active.as_ref().is_some_and(|active| {
        active.request.token == token && (!state.dock_stacking_required || active.dock_ready)
    })
}

fn pending_request(pending: &Pending) -> &Request {
    match pending {
        Pending::Capture(request, _) | Pending::Prepare(request, _) => request,
    }
}
fn release_restored_snapshot(state: &mut State, key: WindowKey) {
    if let Some(record) = state
        .records
        .get_mut(&key)
        .filter(|record| !record.minimized)
    {
        if record.image.is_some() || record.texture.is_some() {
            genie_trace(
                state.token,
                "thumbnail_released",
                || serde_json::json!({ "key": format!("{key:?}") }),
            );
        }
        record.image = None;
        record.texture = None;
    }
}
fn cleanup_may_clear(state: &State) -> bool {
    state
        .active
        .as_ref()
        .is_none_or(|a| a.upload.lock().unwrap().is_some())
}
fn prepare(request: Request, image: Arc<egui::ColorImage>, ctx: egui::Context) -> Pending {
    let origin = overlay_bounds(request.window, request.slot).min;
    let geometry = GenieGeometry {
        window: source_rect(request.window),
        dock_slot: source_rect(request.slot),
        overlay_origin: [origin.x, origin.y],
        capture_size: image.size.map(|v| v as u32),
    };
    let direction = request.direction;
    let title = request.title.clone();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let result = (|| {
            let plan = GeniePlan::new(geometry, direction).map_err(|e| e.to_string())?;
            let pixels = super::genie_gl::premultiplied_pixels(&image);
            let levels = genie::prepare_genie_levels(&plan, &pixels).map_err(|e| e.to_string())?;
            let lease = super::window_effects_x11::prepare_owned(
                &title,
                [
                    geometry.window.left.round() as i32,
                    geometry.window.top.round() as i32,
                    geometry.window.width().round() as i32,
                    geometry.window.height().round() as i32,
                ],
            )?;
            Ok(Prepared {
                upload: Upload { plan, levels },
                lease,
            })
        })();
        let _ = sender.send(result);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    });
    Pending::Prepare(request, receiver)
}
