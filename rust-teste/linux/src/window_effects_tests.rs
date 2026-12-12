//! Headless coordinator regressions. No native window, DISPLAY, GL context,
//! compositor, or hardware command is created by these tests.
use super::*;
use crate::window_effects_x11::{test_opacity_lease, TestOpacityProbe};

fn key() -> WindowKey {
    WindowKey::Viewport(egui::ViewportId::ROOT)
}

fn window_rect() -> Rect {
    Rect::from_min_size(pos2(100.0, 80.0), vec2(400.0, 300.0))
}

fn slot_rect() -> Rect {
    Rect::from_min_size(pos2(600.0, 700.0), vec2(48.0, 48.0))
}

fn effects(minimized: bool) -> WindowEffects {
    let ctx = egui::Context::default();
    let image = Arc::new(egui::ColorImage::filled([4, 4], egui::Color32::WHITE));
    let texture = ctx.load_texture(
        "coordinator-test",
        image.as_ref().clone(),
        egui::TextureOptions::LINEAR,
    );
    let record = WindowRecord {
        key: key(),
        app_id: "test-owned-window".into(),
        title: "Fixture — Finder".into(),
        rect: window_rect(),
        minimized,
        requested_minimized: None,
        image: Some(image),
        texture: Some(texture),
    };
    WindowEffects {
        ctx,
        renderer: None,
        state: Arc::new(Mutex::new(State {
            records: HashMap::from([(key(), record)]),
            minimized_order: if minimized { vec![key()] } else { Vec::new() },
            targets: DockTargets {
                fallback: Some(slot_rect()),
                ..Default::default()
            },
            pending: None,
            active: None,
            lifecycle: GenieLifecycle::default(),
            token: 0,
            enabled: true,
            into_icon: false,
            dock_stacking_required: false,
            cleanup: false,
            overlay_created: false,
            errors: VecDeque::new(),
        })),
    }
}

fn request(direction: GenieDirection, token: u64) -> Request {
    Request {
        token,
        key: key(),
        title: "Fixture — Finder".into(),
        direction,
        animate: true,
        window: window_rect(),
        slot: slot_rect(),
        started: Instant::now(),
    }
}

fn upload(direction: GenieDirection) -> Upload {
    let plan = GeniePlan::new(
        GenieGeometry {
            window: source_rect(window_rect()),
            dock_slot: source_rect(slot_rect()),
            overlay_origin: [98.0, 78.0],
            capture_size: [4, 4],
        },
        direction,
    )
    .unwrap();
    // This value tests upload ownership, not GPU preparation. No renderer ever
    // consumes its empty texture list in this headless suite.
    Upload {
        plan,
        levels: Vec::new(),
    }
}

fn active(direction: GenieDirection, token: u64, started: bool) -> (Active, TestOpacityProbe) {
    let (mut lease, probe) = test_opacity_lease(token as u32);
    if started {
        lease.hide().unwrap();
    }
    let (acknowledge, ready) = mpsc::sync_channel(1);
    (
        Active {
            request: request(direction, token),
            bounds: overlay_bounds(window_rect(), slot_rect()),
            upload: Arc::new(Mutex::new(Some(upload(direction)))),
            ready,
            acknowledge,
            started: started.then_some(0.0),
            dock_ready: true,
            level_requested: false,
            lease,
        },
        probe,
    )
}

fn install_active(
    effects: &WindowEffects,
    direction: GenieDirection,
    token: u64,
) -> TestOpacityProbe {
    let (active, probe) = active(direction, token, true);
    let mut state = effects.state.lock().unwrap();
    state.active = Some(active);
    assert!(state
        .lifecycle
        .start(token, direction, 0.0)
        .unwrap()
        .is_empty());
    probe
}

fn observe(effects: &WindowEffects, minimized: bool) {
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), window_rect().size())),
        ..Default::default()
    };
    let info = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    info.inner_rect = Some(window_rect());
    info.native_pixels_per_point = Some(1.0);
    info.minimized = Some(minimized);
    let _ = effects.ctx.run(input, |ctx| {
        effects.observe(ctx, "test-owned-window", "Fixture — Finder".into())
    });
}

#[test]
fn cancel_restore_keeps_target_after_snapshot_release_and_restores_once() {
    let effects = effects(true);
    let probe = install_active(&effects, GenieDirection::Restore, 10);
    let mut state = effects.state.lock().unwrap();
    effects.finish_locked(&mut state);
    let record = &state.records[&key()];
    assert!(!record.minimized);
    assert_eq!(record.requested_minimized.map(|p| p.0), Some(false));
    assert!(record.image.is_none() && record.texture.is_none());
    assert!(state.active.is_none() && state.lifecycle.active().is_none());
    assert!(state.minimized_order.is_empty() && state.cleanup);
    assert_eq!(probe.events(), ["hide", "restore", "release"]);
    effects.finish_locked(&mut state);
    assert_eq!(probe.events(), ["hide", "restore", "release"]);
}

#[test]
fn cancel_minimize_keeps_thumbnail_for_real_minimized_window() {
    let effects = effects(true);
    let probe = install_active(&effects, GenieDirection::Minimize, 11);
    let mut state = effects.state.lock().unwrap();
    effects.finish_locked(&mut state);
    let record = &state.records[&key()];
    assert!(record.minimized && record.image.is_some() && record.texture.is_some());
    assert_eq!(state.minimized_order, [key()]);
    assert!(state.active.is_none() && state.cleanup);
    assert_eq!(probe.events(), ["hide", "restore", "release"]);
}

#[test]
fn interrupted_pending_capture_completes_the_requested_minimize() {
    let effects = effects(false);
    let (_sender, receiver) = mpsc::channel();
    let mut state = effects.state.lock().unwrap();
    state.pending = Some(Pending::Capture(
        request(GenieDirection::Minimize, 12),
        receiver,
    ));
    effects.finish_locked(&mut state);
    assert!(state.pending.is_none());
    assert!(state.records[&key()].minimized);
    assert_eq!(
        state.records[&key()].requested_minimized.map(|p| p.0),
        Some(true)
    );
    assert_eq!(state.minimized_order, [key()]);
}

#[test]
fn stale_preparation_result_drops_lease_after_receiver_is_cancelled() {
    let effects = effects(true);
    let (sender, receiver) = mpsc::channel();
    {
        let mut state = effects.state.lock().unwrap();
        state.pending = Some(Pending::Prepare(
            request(GenieDirection::Restore, 13),
            receiver,
        ));
        effects.finish_locked(&mut state);
        assert!(!state.records[&key()].minimized);
        assert!(state.records[&key()].image.is_none());
    }
    let (lease, probe) = test_opacity_lease(13);
    assert!(sender
        .send(Ok(Prepared {
            upload: upload(GenieDirection::Restore),
            lease
        }))
        .is_err());
    assert_eq!(probe.events(), ["release"]);
    let state = effects.state.lock().unwrap();
    assert!(state.active.is_none() && state.pending.is_none());
    assert!(!state.records[&key()].minimized);
}

#[test]
fn old_wm_observations_cannot_undo_minimize_or_restore_requests() {
    let effects = effects(false);
    {
        let mut state = effects.state.lock().unwrap();
        effects.apply_native(&mut state, key(), true);
    }
    observe(&effects, false);
    {
        let state = effects.state.lock().unwrap();
        assert!(state.records[&key()].minimized);
        assert!(state.records[&key()].image.is_some());
        assert_eq!(
            state.records[&key()].requested_minimized.map(|p| p.0),
            Some(true)
        );
    }
    observe(&effects, true);
    {
        let mut state = effects.state.lock().unwrap();
        assert!(state.records[&key()].requested_minimized.is_none());
        effects.apply_native(&mut state, key(), false);
    }
    observe(&effects, true);
    {
        let state = effects.state.lock().unwrap();
        assert!(!state.records[&key()].minimized);
        assert_eq!(
            state.records[&key()].requested_minimized.map(|p| p.0),
            Some(false)
        );
    }
    observe(&effects, false);
    let state = effects.state.lock().unwrap();
    assert!(!state.records[&key()].minimized);
    assert!(state.records[&key()].requested_minimized.is_none());
    assert!(state.records[&key()].image.is_none());
}

#[test]
fn expired_wm_request_accepts_observed_failure_instead_of_hiding_it_forever() {
    let effects = effects(true);
    effects
        .state
        .lock()
        .unwrap()
        .records
        .get_mut(&key())
        .unwrap()
        .requested_minimized = Some((true, Instant::now() - Duration::from_secs(3)));
    observe(&effects, false);
    let state = effects.state.lock().unwrap();
    assert!(!state.records[&key()].minimized);
    assert!(state.records[&key()].requested_minimized.is_none());
    assert!(state.records[&key()].image.is_none() && state.minimized_order.is_empty());
}

#[test]
fn cleanup_from_old_request_must_not_clear_new_uploaded_plan() {
    let effects = effects(true);
    let mut state = effects.state.lock().unwrap();
    assert!(cleanup_may_clear(&state));
    let (next, _probe) = active(GenieDirection::Restore, 20, false);
    state.active = Some(next);
    assert!(cleanup_may_clear(&state)); // new upload has not reached GL yet
    let old_upload = state.active.as_ref().unwrap().upload.lock().unwrap().take();
    assert!(old_upload.is_some());
    assert!(!cleanup_may_clear(&state)); // new plan now owns GPU resources
    state.active = None;
    assert!(cleanup_may_clear(&state));
}

#[test]
fn closing_active_target_cancels_without_recreating_its_record() {
    let effects = effects(true);
    let probe = install_active(&effects, GenieDirection::Restore, 21);
    effects.forget(key());
    let state = effects.state.lock().unwrap();
    assert!(!state.records.contains_key(&key()));
    assert!(state.active.is_none() && state.lifecycle.active().is_none());
    assert!(state.minimized_order.is_empty());
    assert_eq!(probe.events(), ["hide", "restore", "release"]);
}

#[test]
fn restore_keeps_capture_until_actual_600_plus_320_settle_finishes() {
    let effects = effects(true);
    let probe = install_active(&effects, GenieDirection::Restore, 22);
    let mut state = effects.state.lock().unwrap();
    let events = state.lifecycle.update(580.0);
    effects.events_locked(&mut state, events);
    assert!(state.records[&key()].minimized);
    assert_eq!(probe.events(), ["hide"]);
    let events = state.lifecycle.update(600.0);
    effects.events_locked(&mut state, events);
    assert!(!state.records[&key()].minimized);
    assert!(state.records[&key()].image.is_some() && state.active.is_some());
    assert_eq!(probe.events(), ["hide", "restore", "release"]);
    let events = state.lifecycle.update(919.0);
    effects.events_locked(&mut state, events);
    assert!(state.active.is_some());
    let events = state.lifecycle.update(920.0);
    effects.events_locked(&mut state, events);
    assert!(state.active.is_none() && state.records[&key()].image.is_none());
    assert!(state.records[&key()].texture.is_none());
    assert_eq!(probe.events(), ["hide", "restore", "release"]);
}

#[test]
fn prepared_overlay_does_not_hide_before_first_frame_acknowledgement() {
    let effects = effects(false);
    let (next, probe) = active(GenieDirection::Minimize, 23, false);
    effects.state.lock().unwrap().active = Some(next);
    let _ = effects.ctx.run(egui::RawInput::default(), |ctx| {
        effects.update(ctx);
    });
    assert!(probe.events().is_empty());
    assert!(!effects.state.lock().unwrap().records[&key()].minimized);
    {
        let state = effects.state.lock().unwrap();
        state
            .active
            .as_ref()
            .unwrap()
            .acknowledge
            .try_send(Ok(()))
            .unwrap();
    }
    let _ = effects.ctx.run(egui::RawInput::default(), |ctx| {
        effects.update(ctx);
    });
    assert_eq!(probe.events(), ["hide"]);
    let mut state = effects.state.lock().unwrap();
    assert!(state.records[&key()].minimized);
    assert!(state.active.as_ref().unwrap().started.is_some());
    assert!(state.lifecycle.active().is_some());
    effects.finish_locked(&mut state);
}

/// Feed a real coordinator Prepare result, with only the OS opacity access
/// replaced by its existing CPU test lease. Production creates Active and its
/// first-frame gate; the test does not duplicate that initialization logic.
fn prepare_for_stack(effects: &WindowEffects, token: u64) -> TestOpacityProbe {
    let (lease, probe) = test_opacity_lease(token as u32);
    let (sender, receiver) = mpsc::channel();
    sender
        .send(Ok(Prepared {
            upload: upload(GenieDirection::Minimize),
            lease,
        }))
        .unwrap();
    effects.state.lock().unwrap().pending = Some(Pending::Prepare(
        request(GenieDirection::Minimize, token),
        receiver,
    ));
    tick(effects);
    probe
}

fn tick(effects: &WindowEffects) {
    let _ = effects.ctx.run(egui::RawInput::default(), |ctx| {
        effects.update(ctx);
    });
}

fn acknowledge_content(effects: &WindowEffects) {
    effects
        .state
        .lock()
        .unwrap()
        .active
        .as_ref()
        .unwrap()
        .acknowledge
        .try_send(Ok(()))
        .unwrap();
}

#[test]
fn dock_stack_confirmation_precedes_content_ack_and_never_hides_source_itself() {
    let effects = effects(false);
    effects.set_dock_stacking_required(true);
    let probe = prepare_for_stack(&effects, 40);
    assert_eq!(
        effects.overlay_for_stacking(),
        Some((40, overlay_bounds(window_rect(), slot_rect()), true))
    );
    {
        let state = effects.state.lock().unwrap();
        assert!(!state.active.as_ref().unwrap().dock_ready);
        assert!(!overlay_can_paint(&state, 40));
        assert!(state.lifecycle.active().is_none());
    }
    // Even a premature success cannot start native minimization while gated.
    acknowledge_content(&effects);
    tick(&effects);
    assert!(probe.events().is_empty());
    assert!(!effects.state.lock().unwrap().records[&key()].minimized);
    effects.confirm_dock_stacking(39);
    assert!(!overlay_can_paint(&effects.state.lock().unwrap(), 40));
    effects.confirm_dock_stacking(40);
    assert_eq!(
        effects.overlay_for_stacking(),
        Some((40, overlay_bounds(window_rect(), slot_rect()), false))
    );
    tick(&effects);
    {
        let state = effects.state.lock().unwrap();
        assert!(overlay_can_paint(&state, 40));
        assert!(state.active.as_ref().unwrap().started.is_none());
        assert!(state.lifecycle.active().is_none());
    }
    assert!(
        probe.events().is_empty(),
        "Stack readback is not content presentation"
    );
    acknowledge_content(&effects);
    tick(&effects);
    assert_eq!(probe.events(), ["hide"]);
    let mut state = effects.state.lock().unwrap();
    assert!(state.records[&key()].minimized);
    assert!(state.active.as_ref().unwrap().started.is_some());
    assert!(state.lifecycle.active().is_some());
    effects.finish_locked(&mut state);
}

#[test]
fn cancelled_or_late_stack_ack_cannot_unlock_replacement_generation() {
    let effects = effects(false);
    effects.set_dock_stacking_required(true);
    let first = prepare_for_stack(&effects, 41);
    effects.finish_locked(&mut effects.state.lock().unwrap());
    assert_eq!(first.events(), ["release"]);
    assert!(effects.overlay_for_stacking().is_none());
    effects.confirm_dock_stacking(41);
    assert!(effects.overlay_for_stacking().is_none());
    let second = prepare_for_stack(&effects, 42);
    effects.confirm_dock_stacking(41);
    assert_eq!(
        effects.overlay_for_stacking(),
        Some((42, overlay_bounds(window_rect(), slot_rect()), true))
    );
    {
        let state = effects.state.lock().unwrap();
        assert!(!overlay_can_paint(&state, 41));
        assert!(!overlay_can_paint(&state, 42));
    }
    effects.confirm_dock_stacking(42);
    assert!(overlay_can_paint(&effects.state.lock().unwrap(), 42));
    assert!(second.events().is_empty());
}

#[test]
fn same_token_stack_requirement_rearms_before_first_content_ack() {
    let effects = effects(false);
    effects.set_dock_stacking_required(true);
    let probe = prepare_for_stack(&effects, 45);
    effects.confirm_dock_stacking(45);
    acknowledge_content(&effects);
    assert!(!effects.overlay_for_stacking().unwrap().2);

    // A geometry/suspension transition can turn the requirement off and on
    // before the ready image has started this operation. It is not a new token.
    effects.set_dock_stacking_required(false);
    assert!(!effects.overlay_for_stacking().unwrap().2);
    effects.set_dock_stacking_required(true);
    assert_eq!(
        effects.overlay_for_stacking(),
        Some((45, overlay_bounds(window_rect(), slot_rect()), true))
    );
    tick(&effects);
    assert!(!overlay_can_paint(&effects.state.lock().unwrap(), 45));
    assert!(probe.events().is_empty());
    effects.confirm_dock_stacking(45);
    tick(&effects);
    assert!(
        probe.events().is_empty(),
        "a new content ACK is still required"
    );
    assert!(!effects.overlay_for_stacking().unwrap().2);
    acknowledge_content(&effects);
    tick(&effects);
    assert_eq!(probe.events(), ["hide"]);
    effects.finish_locked(&mut effects.state.lock().unwrap());
}

#[test]
fn missing_or_disabled_native_dock_bypasses_only_stack_not_content_ack() {
    let effects = effects(false);
    let probe = prepare_for_stack(&effects, 43);
    assert!(overlay_can_paint(&effects.state.lock().unwrap(), 43));
    acknowledge_content(&effects);
    // A newly required Dock invalidates a success queued before its stack gate.
    effects.set_dock_stacking_required(true);
    tick(&effects);
    assert!(!overlay_can_paint(&effects.state.lock().unwrap(), 43));
    assert!(probe.events().is_empty());
    effects.set_dock_stacking_required(false);
    tick(&effects);
    assert!(overlay_can_paint(&effects.state.lock().unwrap(), 43));
    assert!(probe.events().is_empty());
    acknowledge_content(&effects);
    tick(&effects);
    assert_eq!(probe.events(), ["hide"]);
    effects.finish_locked(&mut effects.state.lock().unwrap());
}

#[test]
fn unconfirmed_stack_uses_existing_timeout_without_hiding_snapshot_source() {
    let effects = effects(false);
    effects.set_dock_stacking_required(true);
    let probe = prepare_for_stack(&effects, 44);
    effects
        .state
        .lock()
        .unwrap()
        .active
        .as_mut()
        .unwrap()
        .request
        .started = Instant::now() - Duration::from_secs(5);
    tick(&effects);
    assert_eq!(probe.events(), ["release"]);
    assert!(effects.overlay_for_stacking().is_none());
    let state = effects.state.lock().unwrap();
    assert!(
        state.records[&key()].minimized,
        "Timeout completes the requested native operation"
    );
    assert!(state.lifecycle.active().is_none());
}

#[test]
fn enabling_registers_an_inactive_hidden_surface_before_the_first_animation() {
    let effects = effects(false);
    effects.ctx.set_embed_viewports(false);
    effects.state.lock().unwrap().enabled = false;
    let disabled = effects.ctx.run(egui::RawInput::default(), |ctx| {
        effects.update(ctx);
    });
    assert!(!disabled.viewport_output.contains_key(&overlay_id()));

    // The same viewport stays registered after enable/disable/enable without
    // ever requesting a visible frame, a source opacity lease or an animation.
    for enabled in [true, false, true] {
        effects.state.lock().unwrap().enabled = enabled;
        let output = effects.ctx.run(egui::RawInput::default(), |ctx| {
            effects.update(ctx);
        });
        let overlay = &output.viewport_output[&overlay_id()];
        assert_eq!(overlay.builder.visible, Some(false));
        assert_eq!(overlay.builder.active, Some(false));
        assert_eq!(overlay.builder.inner_size, Some(vec2(1.0, 1.0)));
        assert_eq!(overlay.builder.mouse_passthrough, Some(true));
        assert!(overlay.commands.is_empty());
        let state = effects.state.lock().unwrap();
        assert!(state.active.is_none() && state.pending.is_none());
        assert!(state.lifecycle.active().is_none());
        assert!(state.records[&key()].requested_minimized.is_none());
    }
}
