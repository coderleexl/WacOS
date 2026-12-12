//! Permanent native Dock surface. Layout, actions and drawing still have one
//! owner (`Shell::dock_view`); X11 shape/stacking work stays off the UI thread.
use super::dock_x11::{DockBackend, DockStatus, DockUpdate, WindowSpec};
use super::*;
use wacos_linux_preview::dock_surface_geometry::{InputRegionBuilder, SurfaceGeometry};

pub(super) const TITLE: &str = "WacOS Dock";
pub(super) fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("wacos-native-dock")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StackToken {
    Genie(u64),
    Zoom(u64),
}

#[derive(Clone)]
struct Request {
    update: DockUpdate,
    effect_token: Option<StackToken>,
    needs_confirmation: bool,
    visible: bool,
    menu_open: bool,
    restore_focus: bool,
}
impl PartialEq for Request {
    fn eq(&self, other: &Self) -> bool {
        self.update.rect == other.update.rect
            && self.update.input_regions == other.update.input_regions
            && self.update.root == other.update.root
            && self.update.genie == other.update.genie
            && self.effect_token == other.effect_token
            && self.needs_confirmation == other.needs_confirmation
            && self.visible == other.visible
            && self.menu_open == other.menu_open
            && self.restore_focus == other.restore_focus
    }
}

enum Command {
    Retarget([i32; 4]),
    Update(Request),
    Menu { open: bool, restore_previous: bool },
    Pointer,
    Stop,
}
enum Reply {
    Connected,
    Applied(DockStatus, Option<StackToken>),
    Pointer(Option<[i32; 2]>),
    Failed(String),
    Retry(String),
}

fn publish_reply(
    sender: &mpsc::Sender<Reply>,
    reply: Reply,
    needs_confirmation: bool,
    wake_root: impl FnOnce(),
) {
    // Keep every readback available to the existing consumer. An already-ready
    // shape update has no new UI state to deliver, so it must not feed another
    // ROOT redraw back into the Dock's own animation repaint loop. This is only
    // a wake policy, not a new token/confirmation-generation protocol.
    let wake = !matches!(reply, Reply::Applied(..)) || needs_confirmation;
    let _ = sender.send(reply);
    if wake {
        wake_root();
    }
}
struct Worker {
    commands: mpsc::Sender<Command>,
    replies: Receiver<Reply>,
    thread: Option<std::thread::JoinHandle<()>>,
    discovery_rect: [i32; 4],
}

struct InitialCommands {
    rect: [i32; 4],
    pending: std::collections::VecDeque<Command>,
}
impl InitialCommands {
    fn accept(&mut self, command: Command) -> bool {
        match command {
            Command::Stop => return false,
            Command::Retarget(rect) => self.rect = rect,
            other => self.pending.push_back(other),
        }
        true
    }
}

fn discard_closed_menu_open(commands: &mut std::collections::VecDeque<(bool, bool)>) {
    // A hidden/closing UI no longer needs its not-yet-acquired focus. Keep every
    // close (especially restore_previous=false) and any newer reopening intact.
    // This also lets a queued close retry backend cleanup after an open failed.
    if commands.front().is_some_and(|(open, _)| *open)
        && commands.iter().skip(1).any(|(open, _)| !open)
    {
        commands.pop_front();
    }
}

impl Worker {
    fn start(ctx: egui::Context, rect: [i32; 4]) -> Self {
        let (commands, receive) = mpsc::channel();
        let (send, replies) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let publish = |reply, needs_confirmation| {
                publish_reply(&send, reply, needs_confirmation, || {
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                });
            };
            let mut started = Instant::now();
            let mut initial = InitialCommands {
                rect,
                pending: Default::default(),
            };
            let mut last_error = None;
            let mut attempted_rect = None;
            let mut backend = loop {
                let previous = initial.rect;
                for command in receive.try_iter() {
                    if !initial.accept(command) {
                        return;
                    }
                }
                if initial.rect != previous {
                    started = Instant::now();
                }
                if attempted_rect == Some(initial.rect)
                    && started.elapsed() >= Duration::from_secs(3)
                {
                    publish(
                        Reply::Failed(
                            last_error.unwrap_or_else(|| "Dock connection failed".into()),
                        ),
                        false,
                    );
                    return;
                }
                attempted_rect = Some(initial.rect);
                match DockBackend::connect(TITLE, initial.rect) {
                    Ok(backend) => break backend,
                    Err(error) => last_error = Some(error),
                }
                let previous = initial.rect;
                match receive.recv_timeout(Duration::from_millis(50)) {
                    Ok(command) => {
                        if !initial.accept(command) {
                            return;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                if initial.rect != previous {
                    started = Instant::now();
                }
            };
            publish(Reply::Connected, false);
            let mut latest: Option<Request> = None;
            let mut retry = false;
            let mut reported_error = None;
            let mut last_pointer = None;
            let mut menu_commands = std::collections::VecDeque::new();
            loop {
                let first = match receive.recv_timeout(Duration::from_millis(40)) {
                    Ok(command) => Some(command),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                };
                let mut update = false;
                let mut pointer = false;
                for command in initial
                    .pending
                    .drain(..)
                    .chain(first)
                    .chain(receive.try_iter())
                {
                    match command {
                        Command::Stop => return,
                        // Once leased, ordinary Update performs the checked
                        // native resize handshake; no new discovery is needed.
                        Command::Retarget(_) => {}
                        Command::Pointer => pointer = true,
                        Command::Menu {
                            open,
                            restore_previous,
                        } => {
                            menu_commands.push_back((open, restore_previous));
                        }
                        Command::Update(request) => {
                            latest = Some(request);
                            update = true;
                        }
                    }
                }
                // Geometry can be coalesced; menu lifetime transitions cannot.
                // In particular an activation's "do not restore old focus"
                // close command must survive the following ordinary frame.
                loop {
                    discard_closed_menu_open(&mut menu_commands);
                    let Some(&(open, restore_previous)) = menu_commands.front() else {
                        break;
                    };
                    match backend.set_menu_focus(open, restore_previous) {
                        Ok(()) => {
                            menu_commands.pop_front();
                        }
                        Err(error) => {
                            if reported_error.as_ref() != Some(&error) {
                                publish(Reply::Retry(error.clone()), false);
                                reported_error = Some(error);
                            }
                            break;
                        }
                    }
                }
                if pointer {
                    if let Ok(position) = backend.pointer_position() {
                        if last_pointer != position {
                            last_pointer = position;
                            publish(Reply::Pointer(position), false);
                        }
                    }
                }
                let Some(request) = &latest else { continue };
                // While Genie is mapped the WM may reorder its own frame after
                // our first request. Keep verifying the real relative order.
                if !update && !retry && request.update.genie.is_none() {
                    continue;
                }
                let result = if request.visible {
                    backend.update(&request.update).map(Some)
                } else {
                    Ok(None)
                };
                match result {
                    Ok(status) => {
                        if update || retry {
                            if let Some(status) = status {
                                publish(
                                    Reply::Applied(status, request.effect_token),
                                    request.needs_confirmation,
                                );
                            }
                        }
                        retry = false;
                        reported_error = None;
                    }
                    Err(error) => {
                        if reported_error.as_ref() != Some(&error) {
                            publish(Reply::Retry(error.clone()), false);
                            reported_error = Some(error);
                        }
                        retry = true;
                    }
                }
            }
        });
        Self {
            commands,
            replies,
            thread: Some(thread),
            discovery_rect: rect,
        }
    }

    fn retarget(&mut self, rect: [i32; 4]) {
        if self.discovery_rect != rect && self.commands.send(Command::Retarget(rect)).is_ok() {
            self.discovery_rect = rect;
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(super) struct DockSurface {
    worker: Option<Worker>,
    connected: bool,
    connected_pending: bool,
    unavailable: bool,
    last_request: Option<Request>,
    geometry: Option<SurfaceGeometry>,
    pointer: Option<[i32; 2]>,
    last_pointer_poll: Instant,
    last_frame: Instant,
    menu_had_focus: bool,
    last_menu_open: bool,
    trace: bool,
}
impl Default for DockSurface {
    fn default() -> Self {
        Self {
            worker: None,
            connected: false,
            connected_pending: false,
            unavailable: false,
            last_request: None,
            geometry: None,
            pointer: None,
            last_pointer_poll: Instant::now(),
            last_frame: Instant::now(),
            menu_had_focus: false,
            last_menu_open: false,
            trace: std::env::var_os("WACOS_DOCK_TRACE").is_some(),
        }
    }
}
impl DockSurface {
    pub fn native(&self) -> bool {
        self.connected && !self.unavailable
    }
    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        effects: &window_effects::WindowEffects,
        zoom: &mut window_zoom::WindowZoom,
    ) -> Option<String> {
        let mut error = None;
        if let Some(worker) = &self.worker {
            for reply in worker.replies.try_iter() {
                match reply {
                    Reply::Connected => self.connected_pending = true,
                    Reply::Pointer(position) => self.pointer = position,
                    Reply::Applied(status, token) => {
                        match token {
                            Some(StackToken::Genie(token)) => effects.confirm_dock_stacking(token),
                            Some(StackToken::Zoom(token)) => zoom.confirm_stack(ctx, token),
                            None => {}
                        }
                        if self.trace {
                            eprintln!(
                                "Dock X11 verified: window={} regions={} above={:?}",
                                status.window,
                                status.input_rectangles.len(),
                                status.above
                            );
                        }
                    }
                    Reply::Failed(message) => {
                        eprintln!("Dock native initialization: {message}");
                        self.unavailable = true;
                        self.connected = false;
                        error = Some("独立 Dock 窗口暂不可用，已保留桌面内 Dock".into());
                    }
                    Reply::Retry(message) => {
                        if self.trace {
                            eprintln!("Dock native pending: {message}");
                        }
                    }
                }
            }
        }
        // Do not migrate an in-progress fallback click/drag or popup between
        // native input owners. The new surface remains hidden and input-empty.
        if self.connected_pending
            && !ctx.input(|i| i.pointer.any_down())
            && !egui::Popup::is_any_open(ctx)
        {
            self.connected_pending = false;
            self.connected = true;
        }
        if self.worker.is_some() && !self.connected && !self.unavailable {
            ctx.request_repaint_after(Duration::from_millis(20));
        }
        error
    }
    // A minimized root intentionally has no inner_rect in egui-winit. Keep
    // registering the last valid child viewport, hidden, instead of letting
    // egui GC it while the X11 worker still holds its nonce/XID lease.
    fn frame_geometry(
        &mut self,
        root: Option<Rect>,
        ppp: f32,
        minimized: bool,
    ) -> Option<(SurfaceGeometry, bool)> {
        let observed = root.and_then(|rect| SurfaceGeometry::from_root(bounds(rect), ppp).ok());
        if let Some(geometry) = observed {
            self.geometry = Some(geometry);
        }
        self.geometry
            .map(|geometry| (geometry, observed.is_some() && !minimized))
    }

    fn suspend(&mut self, geometry: SurfaceGeometry) {
        self.menu_had_focus = false;
        let rect = geometry.physical_rect().xywh();
        self.submit(Request {
            update: DockUpdate {
                rect,
                input_regions: Vec::new(),
                root: WindowSpec {
                    title: "WacOS Linux".into(),
                    rect,
                },
                genie: None,
            },
            effect_token: None,
            needs_confirmation: false,
            visible: false,
            menu_open: false,
            // Suspension is a WM/geometry transition, not an Esc cancellation.
            // Reactivating the previous root could undo its minimization.
            restore_focus: false,
        });
    }

    fn submit(&mut self, request: Request) {
        let menu_open = request.visible && request.menu_open;
        if menu_open != self.last_menu_open {
            if let Some(worker) = &self.worker {
                let _ = worker.commands.send(Command::Menu {
                    open: menu_open,
                    restore_previous: request.restore_focus,
                });
                self.last_menu_open = menu_open;
            }
        }
        if self.last_request.as_ref() != Some(&request) {
            if let Some(worker) = &self.worker {
                let _ = worker.commands.send(Command::Update(request.clone()));
                self.last_request = Some(request);
            }
        }
    }
    pub fn destroy(&mut self) {
        self.worker = None;
        self.connected = false;
        self.connected_pending = false;
        self.last_request = None;
        self.last_menu_open = false;
        self.menu_had_focus = false;
        self.pointer = None;
    }
}

fn bounds(rect: Rect) -> [f32; 4] {
    [rect.left(), rect.top(), rect.right(), rect.bottom()]
}

impl Shell {
    pub(super) fn show_dock_window(&mut self, ctx: &egui::Context) {
        let _trace = window_effects::ui_trace_span("show_dock_window", ctx);
        let (root_rect, root_minimized) = ctx.input(|i| {
            (
                i.viewport().inner_rect,
                i.viewport().minimized.unwrap_or(false),
            )
        });
        let mut surface = std::mem::take(&mut self.dock_surface);
        let Some((geometry, root_ready)) =
            surface.frame_geometry(root_rect, ctx.pixels_per_point(), root_minimized)
        else {
            self.dock_surface = surface;
            return;
        };
        if surface.unavailable {
            self.dock_surface = surface;
            return;
        }
        if let Some(worker) = &mut surface.worker {
            worker.retarget(geometry.physical_rect().xywh());
        }
        let native = surface.native();
        let preferences = wacos_linux_preview::dock_layout::DockPreferences::read(&self.settings);
        let visible = native
            && root_ready
            && preferences.hide != wacos_linux_preview::dock_layout::HideMode::Disabled;
        if !root_ready || preferences.hide == wacos_linux_preview::dock_layout::HideMode::Disabled {
            self.window_effects
                .set_dock_targets(window_effects::DockTargets::default());
            self.window_effects.set_dock_stacking_required(false);
        }
        let effect = if let Some((token, rect, needed)) = self.window_effects.overlay_for_stacking()
        {
            Some((
                StackToken::Genie(token),
                WindowSpec {
                    title: "WacOS Genie".into(),
                    rect: [
                        rect.left().round() as i32,
                        rect.top().round() as i32,
                        rect.width().round() as i32,
                        rect.height().round() as i32,
                    ],
                },
                needed,
            ))
        } else {
            self.window_zoom.stacking().map(|(token, rect, needed)| {
                (
                    StackToken::Zoom(token),
                    WindowSpec {
                        title: window_zoom::TITLE.into(),
                        rect,
                    },
                    needed,
                )
            })
        };
        let mut geometry_ready = false;
        ctx.show_viewport_immediate(
            viewport_id(),
            egui::ViewportBuilder::default()
                .with_title(TITLE)
                .with_position(geometry.position_points())
                .with_inner_size(geometry.size_points())
                .with_min_inner_size([1.0, 1.0])
                .with_clamp_size_to_monitor_size(false)
                .with_decorations(false)
                .with_transparent(true)
                .with_active(false)
                .with_taskbar(false)
                .with_window_type(egui::X11WindowType::Dock)
                .with_window_level(egui::WindowLevel::AlwaysOnTop)
                // Set once on creation. The X11 lease subsequently owns ShapeInput.
                .with_mouse_passthrough(true)
                .with_visible(visible),
            |dock_ctx, class| {
                if class == egui::ViewportClass::Embedded {
                    surface.unavailable = true;
                    return;
                }
                let _trace = window_effects::ui_trace_span("dock_native_ui", dock_ctx);
                if dock_ctx.input(|i| i.viewport().close_requested()) {
                    dock_ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    egui::Popup::close_all(dock_ctx);
                }
                if !root_ready {
                    dock_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    egui::Popup::close_all(dock_ctx);
                    surface.suspend(geometry);
                    return;
                }
                geometry_ready = geometry.matches_observed(
                    dock_ctx.input(|i| i.viewport().inner_rect).map(bounds),
                    dock_ctx.pixels_per_point(),
                    1.0,
                );
                if !geometry_ready {
                    egui::Popup::close_all(dock_ctx);
                    surface.suspend(geometry);
                    if native {
                        self.window_effects
                            .set_dock_targets(window_effects::DockTargets::default());
                        self.window_effects.set_dock_stacking_required(false);
                    }
                    let ppp = dock_ctx.pixels_per_point();
                    let rect = geometry.physical_rect();
                    dock_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    dock_ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos2(
                        rect.x as f32 / ppp,
                        rect.y as f32 / ppp,
                    )));
                    dock_ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(
                        rect.width as f32 / ppp,
                        rect.height as f32 / ppp,
                    )));
                    dock_ctx.request_repaint_after(Duration::from_millis(10));
                    return;
                }
                dock_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(visible));
                if !visible {
                    egui::Popup::close_all(dock_ctx);
                    surface.suspend(geometry);
                    if !native {
                        return;
                    }
                    // A disabled Dock still runs dock_view's existing state and
                    // interrupted-drag cleanup; it returns before any painting.
                }
                let focused = dock_ctx.input(|i| i.focused);
                if surface.menu_had_focus && !focused {
                    egui::Popup::close_all(dock_ctx);
                }
                let now = Instant::now();
                let dt = now.duration_since(surface.last_frame).as_secs_f32();
                surface.last_frame = now;
                // Native motion delivered to this surface is newer than a
                // worker poll. Only fill the missing geometry outside ShapeInput.
                let pointer = (preferences.hide
                    == wacos_linux_preview::dock_layout::HideMode::Automatic
                    && dock_ctx.input(|i| i.pointer.hover_pos().is_none()))
                .then_some(surface.pointer)
                .flatten()
                .and_then(|point| geometry.screen_to_local(point.map(|v| v as f32)))
                .map(egui::Pos2::from);
                let mut input = dock::DockInput::default();
                if root_ready {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(dock_ctx, |ui| {
                            input = self.dock_view(ui, ui.max_rect(), dt, pointer);
                        });
                }
                surface.menu_had_focus = input.popup_open && (surface.menu_had_focus || focused);
                let pixel = geometry.physical_rect();
                let mut shape = InputRegionBuilder::new(
                    [pixel.width, pixel.height],
                    geometry.pixels_per_point(),
                )
                .expect("Validated Dock geometry");
                if input.popup_open {
                    // Source context menus consume the first outside click.
                    shape.rect(bounds(dock_ctx.content_rect()));
                } else {
                    for rect in input.regions {
                        shape.rect(bounds(rect));
                    }
                }
                surface.submit(Request {
                    effect_token: effect.as_ref().map(|(token, _, _)| *token),
                    needs_confirmation: effect.as_ref().is_some_and(|(_, _, needed)| *needed),
                    update: DockUpdate {
                        rect: pixel.xywh(),
                        input_regions: shape.finish().into_iter().map(|r| r.xywh()).collect(),
                        root: WindowSpec {
                            title: "WacOS Linux".into(),
                            rect: pixel.xywh(),
                        },
                        genie: effect.as_ref().map(|(_, spec, _)| spec.clone()),
                    },
                    visible,
                    menu_open: input.popup_open,
                    restore_focus: !input.activates_window,
                });
                if preferences.hide == wacos_linux_preview::dock_layout::HideMode::Automatic {
                    if surface.last_pointer_poll.elapsed() >= Duration::from_millis(40) {
                        if let Some(worker) = &surface.worker {
                            let _ = worker.commands.send(Command::Pointer);
                        }
                        surface.last_pointer_poll = Instant::now();
                    }
                    dock_ctx.request_repaint_after(Duration::from_millis(40));
                }
            },
        );
        if geometry_ready && surface.worker.is_none() && !surface.unavailable {
            surface.worker = Some(Worker::start(ctx.clone(), geometry.physical_rect().xywh()));
            ctx.request_repaint_after(Duration::from_millis(20));
        }
        self.dock_surface = surface;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(menu_open: bool, restore_focus: bool) -> Request {
        Request {
            update: DockUpdate {
                rect: [0, 0, 1280, 800],
                input_regions: vec![[500, 735, 280, 65]],
                root: WindowSpec {
                    title: "WacOS Linux".into(),
                    rect: [0, 0, 1280, 800],
                },
                genie: None,
            },
            effect_token: None,
            needs_confirmation: false,
            visible: true,
            menu_open,
            restore_focus,
        }
    }

    fn channel_surface() -> (DockSurface, Receiver<Command>) {
        let (commands, receive) = mpsc::channel();
        let (_send, replies) = mpsc::channel();
        let surface = DockSurface {
            worker: Some(Worker {
                commands,
                replies,
                thread: None,
                discovery_rect: [0, 0, 1280, 800],
            }),
            ..Default::default()
        };
        (surface, receive)
    }

    #[test]
    fn applied_shape_updates_preserve_replies_and_rearm_confirmation_wakes() {
        let (mut surface, commands) = channel_surface();
        let (sender, replies) = mpsc::channel();
        let mut pending = request(false, true);
        pending.effect_token = Some(StackToken::Genie(45));
        pending.update.genie = Some(WindowSpec {
            title: "WacOS Genie".into(),
            rect: [100, 80, 700, 600],
        });
        let mut wakes = 0;
        // The same token first waits for a readback, then animates its shape,
        // then requires confirmation again without changing native geometry.
        for (needed, width, expected_wakes) in [
            (true, 280, 1),
            (false, 281, 1),
            (false, 282, 1),
            (true, 282, 2),
            (true, 283, 3),
        ] {
            pending.needs_confirmation = needed;
            pending.update.input_regions[0][2] = width;
            surface.submit(pending.clone());
            let Command::Update(applied) = commands.try_recv().unwrap() else {
                panic!("confirmation or shape change must submit an update")
            };
            surface.submit(pending.clone());
            assert!(
                commands.try_recv().is_err(),
                "unchanged request is coalesced"
            );
            publish_reply(
                &sender,
                Reply::Applied(
                    DockStatus {
                        window: 9,
                        input_rectangles: applied.update.input_regions.clone(),
                        above: vec![7, 8],
                    },
                    applied.effect_token,
                ),
                applied.needs_confirmation,
                || wakes += 1,
            );
            let Reply::Applied(status, token) = replies.try_recv().unwrap() else {
                panic!("successful readback must remain available to poll")
            };
            assert_eq!(token, Some(StackToken::Genie(45)));
            assert_eq!(status.input_rectangles, pending.update.input_regions);
            assert_eq!(status.above, [7, 8]);
            assert_eq!(wakes, expected_wakes);
        }
    }

    #[test]
    fn non_genie_success_is_silent_but_retry_success_and_other_replies_wake() {
        let (sender, replies) = mpsc::channel();
        let status = DockStatus {
            window: 9,
            input_rectangles: vec![[1, 2, 30, 40]],
            above: vec![7],
        };
        let mut wakes = 0;
        publish_reply(&sender, Reply::Applied(status.clone(), None), false, || {
            wakes += 1;
        });
        assert_eq!(wakes, 0);
        assert!(matches!(replies.try_recv(), Ok(Reply::Applied(_, None))));

        publish_reply(
            &sender,
            Reply::Retry("mapping pending".into()),
            false,
            || {
                wakes += 1;
            },
        );
        assert_eq!(wakes, 1);
        assert!(matches!(replies.try_recv(), Ok(Reply::Retry(_))));
        publish_reply(
            &sender,
            Reply::Applied(status, Some(StackToken::Genie(45))),
            true,
            || {
                wakes += 1;
            },
        );
        assert_eq!(wakes, 2);
        assert!(matches!(
            replies.try_recv(),
            Ok(Reply::Applied(_, Some(StackToken::Genie(45))))
        ));

        for reply in [
            Reply::Connected,
            Reply::Pointer(Some([400, 720])),
            Reply::Failed("connection unavailable".into()),
        ] {
            publish_reply(&sender, reply, false, || wakes += 1);
        }
        assert_eq!(wakes, 5);
        assert!(matches!(replies.try_recv(), Ok(Reply::Connected)));
        assert!(matches!(
            replies.try_recv(),
            Ok(Reply::Pointer(Some([400, 720])))
        ));
        assert!(matches!(replies.try_recv(), Ok(Reply::Failed(_))));
    }

    #[test]
    fn minimized_missing_root_geometry_keeps_same_surface_and_closes_menu() {
        let (mut surface, receive) = channel_surface();
        surface.connected = true;
        let root = Rect::from_min_size(pos2(40.0, 30.0), vec2(1000.0, 700.0));
        let (before, ready) = surface.frame_geometry(Some(root), 1.0, false).unwrap();
        assert!(ready);
        surface.submit(request(true, true));
        let _ = receive.try_iter().collect::<Vec<_>>();

        // egui-winit intentionally supplies exactly this pair when root is iconic.
        let (hidden, ready) = surface.frame_geometry(None, 1.0, true).unwrap();
        assert!(!ready);
        assert_eq!(hidden, before);
        surface.suspend(hidden);
        assert!(surface.native());
        assert!(surface.worker.is_some());
        let commands: Vec<_> = receive.try_iter().collect();
        assert!(matches!(
            commands[0],
            Command::Menu {
                open: false,
                restore_previous: false
            }
        ));
        let Command::Update(request) = &commands[1] else {
            panic!("hidden update missing")
        };
        assert!(!request.visible);
        assert!(!request.menu_open);
        assert!(request.update.input_regions.is_empty());
        assert!(request.update.genie.is_none());
        assert_eq!(request.update.rect, before.physical_rect().xywh());
        let (restored, ready) = surface.frame_geometry(Some(root), 1.0, false).unwrap();
        assert!(ready);
        assert_eq!(restored, before);
        assert!(surface.native());
        surface.suspend(restored);
        assert!(
            receive.try_recv().is_err(),
            "identical hidden frame should not replay focus transitions"
        );
    }

    #[test]
    fn unavailable_geometry_keeps_cached_canvas_hidden_without_inventing_origin() {
        let mut surface = DockSurface::default();
        assert!(surface.frame_geometry(None, 1.0, true).is_none());
        let root = Rect::from_min_size(pos2(-200.0, 20.0), vec2(800.0, 600.0));
        let (old, _) = surface.frame_geometry(Some(root), 1.25, false).unwrap();
        let (missing, ready) = surface.frame_geometry(None, 1.25, false).unwrap();
        assert_eq!(missing, old);
        assert!(!ready);
        let (invalid, ready) = surface.frame_geometry(Some(root), f32::NAN, false).unwrap();
        assert_eq!(invalid, old);
        assert!(!ready);
        let moved = root.translate(vec2(120.0, 80.0));
        let (new, ready) = surface.frame_geometry(Some(moved), 1.25, false).unwrap();
        assert!(ready);
        assert_eq!(new.physical_rect().xywh(), [-100, 125, 1000, 750]);
    }

    #[test]
    fn moving_root_retargets_pending_discovery_and_preserves_menu_fifo() {
        let (mut surface, receive) = channel_surface();
        let moved = [110, 80, 900, 700];
        surface.worker.as_mut().unwrap().retarget(moved);
        surface.worker.as_mut().unwrap().retarget(moved);
        let mut initial = InitialCommands {
            rect: [0, 0, 1280, 800],
            pending: Default::default(),
        };
        assert!(initial.accept(receive.try_recv().unwrap()));
        assert_eq!(initial.rect, moved);
        assert!(receive.try_recv().is_err());
        assert!(initial.accept(Command::Menu {
            open: true,
            restore_previous: true
        }));
        assert!(initial.accept(Command::Retarget([120, 90, 800, 600])));
        assert!(initial.accept(Command::Menu {
            open: false,
            restore_previous: false
        }));
        assert_eq!(initial.rect, [120, 90, 800, 600]);
        let policy: Vec<_> = initial
            .pending
            .into_iter()
            .map(|command| {
                let Command::Menu {
                    open,
                    restore_previous,
                } = command
                else {
                    panic!("initial commands were not preserved")
                };
                (open, restore_previous)
            })
            .collect();
        assert_eq!(policy, [(true, true), (false, false)]);
    }

    #[test]
    fn destroyed_worker_does_not_leave_cached_commands_suppressing_reinitialization() {
        let (mut surface, receive) = channel_surface();
        surface.submit(request(true, true));
        surface.connected = true;
        surface.connected_pending = true;
        surface.destroy();
        assert!(!surface.connected);
        assert!(!surface.connected_pending);
        assert!(!surface.last_menu_open);
        assert!(surface.last_request.is_none());
        assert!(receive
            .try_iter()
            .any(|command| matches!(command, Command::Stop)));
    }

    #[test]
    fn closing_hidden_menu_unblocks_failed_open_without_losing_activation_policy() {
        let mut pending =
            std::collections::VecDeque::from([(true, true), (false, false), (true, true)]);
        discard_closed_menu_open(&mut pending);
        assert_eq!(pending.pop_front(), Some((false, false)));
        discard_closed_menu_open(&mut pending);
        assert_eq!(pending.pop_front(), Some((true, true)));
        assert!(pending.is_empty());
        let mut ordinary = std::collections::VecDeque::from([(true, true)]);
        discard_closed_menu_open(&mut ordinary);
        assert_eq!(ordinary.front(), Some(&(true, true)));
    }

    #[test]
    fn activation_close_survives_a_following_coalescible_geometry_update() {
        let (mut surface, receive) = channel_surface();
        surface.submit(request(true, true));
        surface.submit(request(false, false)); // menu selected a real window action
        surface.submit(request(false, true)); // next idle/repaint frame
        let policy: Vec<_> = receive
            .try_iter()
            .filter_map(|command| match command {
                Command::Menu {
                    open,
                    restore_previous,
                } => Some((open, restore_previous)),
                _ => None,
            })
            .collect();
        assert_eq!(policy, [(true, true), (false, false)]);
    }

    #[test]
    fn hiding_surface_closes_menu_even_when_its_last_ui_popup_was_open() {
        let (mut surface, receive) = channel_surface();
        surface.submit(request(true, true));
        let mut hidden = request(true, true);
        hidden.visible = false;
        surface.submit(hidden);
        let policy: Vec<_> = receive
            .try_iter()
            .filter_map(|command| match command {
                Command::Menu {
                    open,
                    restore_previous,
                } => Some((open, restore_previous)),
                _ => None,
            })
            .collect();
        assert_eq!(policy, [(true, true), (false, true)]);
    }
}
