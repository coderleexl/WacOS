//! Platform-neutral motion curves from WacOS's original Rust shell.
//!
//! Sources: `../../shell/src/anim.rs`, `launchpad.rs::{comp_animate,page_now}`,
//! `ui.rs::comp_curve`, and `dock.rs::{bounce_offset,WM_DOCKFRAME}`.
//! Original WacOS copyright and license remain applicable (repository LICENSE).
//!
//! Curve inputs are elapsed milliseconds; `PanelTransition` takes monotonic
//! millisecond timestamps from `now`. `spring` and the Dock step helpers accept
//! seconds. Sample by time, not by adding a fixed amount per rendered frame.

use std::sync::OnceLock;
use std::time::Instant;

/// Platform settings are explicit, so independent windows/tests do not share
/// mutable global theme or accessibility state.
#[derive(Clone, Copy, Debug, Default)]
pub struct MotionOptions {
    pub liquid: bool,
    pub reduce_motion: bool,
}

pub const PANEL_OUT_MS: f64 = 150.0;
pub const LAUNCHPAD_FADE_MS: f64 = 220.0;
pub const LAUNCHPAD_SPRING_MS: f64 = 650.0;
pub const LAUNCHPAD_PAGE_MS: f64 = 700.0;
pub const DOCK_BOUNCE_PERIOD_MS: f64 = 620.0;

/// Monotonic process-local clock replacing QueryPerformanceCounter. All Linux
/// animation start stamps must use this clock; it is not a wall/boot timestamp.
pub fn now() -> f64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// cubic-bezier (0,0)-(x1,y1)-(x2,y2)-(1,1): acha o parâmetro pelo x (Newton + bisseção) e devolve o y
pub fn bezier(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let bx = |u: f32| {
        let v = 1.0 - u;
        3.0 * v * v * u * x1 + 3.0 * v * u * u * x2 + u * u * u
    };
    let by = |u: f32| {
        let v = 1.0 - u;
        3.0 * v * v * u * y1 + 3.0 * v * u * u * y2 + u * u * u
    };
    let dx = |u: f32| {
        let v = 1.0 - u;
        3.0 * v * v * x1 + 6.0 * v * u * (x2 - x1) + 3.0 * u * u * (1.0 - x2)
    };
    let mut u = t;
    for _ in 0..6 {
        let (e, d) = (bx(u) - t, dx(u));
        if e.abs() < 1e-4 || d.abs() < 1e-6 {
            break;
        }
        u -= e / d;
    }
    if !(0.0..=1.0).contains(&u) || (bx(u) - t).abs() > 1e-3 {
        // garantia: bisseção
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        u = t;
        for _ in 0..30 {
            let x = bx(u);
            if (x - t).abs() < 1e-5 {
                break;
            }
            if x < t {
                lo = u;
            } else {
                hi = u;
            }
            u = (lo + hi) / 2.0;
        }
    }
    by(u)
}
/// curva padrão do sistema
pub fn ease(t: f32) -> f32 {
    bezier(t, 0.25, 0.1, 0.25, 1.0)
}
/// entra e sai devagar
pub fn ease_in_out(t: f32) -> f32 {
    bezier(t, 0.42, 0.0, 0.58, 1.0)
}
/// começa rápido
pub fn ease_out(t: f32) -> f32 {
    bezier(t, 0.0, 0.0, 0.58, 1.0)
}
/// Mola partindo de 0 e indo a 1. response: período sem amortecimento (s); damping: 1 = sem quique, < 1 = quica.
pub fn spring(t_sec: f32, response: f32, damping: f32) -> f32 {
    if t_sec <= 0.0 {
        return 0.0;
    }
    let w = 2.0 * std::f32::consts::PI / response;
    if damping >= 1.0 {
        return 1.0 - (1.0 + w * t_sec) * (-w * t_sec).exp(); // crítica: sem passar do ponto
    }
    let wd = w * (1.0 - damping * damping).sqrt();
    1.0 - (-damping * w * t_sec).exp()
        * ((wd * t_sec).cos() + damping * w / wd * (wd * t_sec).sin())
}
pub fn spring_default(t_sec: f32) -> f32 {
    spring(t_sec, 0.55, 0.825)
}
fn out_expo(t: f32) -> f32 {
    if t >= 1.0 {
        1.0
    } else {
        1.0 - 2f32.powf(-10.0 * t)
    }
}
/// A mola dos painéis do Shell: abrindo, aparece em 180 ms e cresce de 96% a 100%; fechando, 150 ms acelerando.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    pub fade: f32,
    pub scale: f32,
    pub done: bool,
}
impl Default for Panel {
    fn default() -> Self {
        Panel {
            fade: 1.0,
            scale: 1.0,
            done: true,
        }
    }
}

/// Each surface keeps its own upstream opacity and scale curves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKind {
    Panel,
    ControlCenter,
    Launchpad,
}

impl PanelKind {
    fn curve(self, elapsed_ms: f64, visible: bool, options: MotionOptions) -> Panel {
        match (self, visible) {
            (Self::Panel, true) => panel_in(elapsed_ms, options),
            (Self::Panel, false) => panel_out(elapsed_ms, options),
            (Self::ControlCenter, true) => cc_in(elapsed_ms, options),
            (Self::ControlCenter, false) => cc_out(elapsed_ms, options),
            (Self::Launchpad, _) => launchpad_compositor(elapsed_ms, !visible, options),
        }
    }

    fn settled(self, visible: bool, options: MotionOptions) -> Panel {
        if visible {
            Panel::default()
        } else {
            // All close curves reach their exact endpoint well before 1 s.
            self.curve(1000.0, false, options)
        }
    }
}

/// Reversible panel animation, sampled using monotonic timestamps in ms.
///
/// Uninterrupted transitions evaluate the original curves unchanged. Reversing
/// an unfinished transition starts each property at its current value and uses
/// the original curve's remaining fraction to approach its new endpoint. This
/// preserves opacity/scale continuity and the original durations, including
/// independent Control Center fade/scale timing and spring overshoot. It does
/// not claim velocity continuity across a direction change.
#[derive(Clone, Copy, Debug)]
pub struct PanelTransition {
    kind: PanelKind,
    visible: bool,
    started_at: Option<f64>,
    interrupted_at: Option<Panel>,
}

impl PanelTransition {
    /// Start an uninterrupted original opening or closing animation.
    pub fn new(kind: PanelKind, visible: bool, time_ms: f64) -> Self {
        Self {
            kind,
            visible,
            started_at: Some(time_ms),
            interrupted_at: None,
        }
    }

    /// Initial state for a panel that is already open or completely hidden.
    pub fn settled(kind: PanelKind, visible: bool) -> Self {
        Self {
            kind,
            visible,
            started_at: None,
            interrupted_at: None,
        }
    }

    /// Target visibility, which changes immediately even while animating.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Change direction without jumping to the new curve's default start.
    /// Repeating the current target is a no-op and does not restart its timer.
    /// Returns whether the target changed.
    pub fn set_visible(&mut self, visible: bool, time_ms: f64, options: MotionOptions) -> bool {
        if self.visible == visible {
            return false;
        }
        let current = self.sample(time_ms, options);
        self.interrupted_at = (!current.done).then_some(current);
        self.visible = visible;
        self.started_at = Some(time_ms);
        true
    }

    pub fn sample(&self, time_ms: f64, options: MotionOptions) -> Panel {
        let Some(started_at) = self.started_at else {
            return self.kind.settled(self.visible, options);
        };
        let elapsed_ms = (time_ms - started_at).max(0.0);
        let original = self.kind.curve(elapsed_ms, self.visible, options);
        let Some(interrupted) = self.interrupted_at else {
            return original;
        };
        let endpoint = self.kind.settled(self.visible, options);
        if original.done {
            return endpoint;
        }
        if elapsed_ms == 0.0 {
            return Panel {
                done: false,
                ..interrupted
            };
        }
        let start = self.kind.curve(0.0, self.visible, options);
        let remap = |value: f32, from: f32, to: f32, current: f32| {
            if from == to {
                // Accessibility settings suppress all scale displacement.
                to
            } else {
                to + (current - to) * ((value - to) / (from - to))
            }
        };
        Panel {
            fade: remap(original.fade, start.fade, endpoint.fade, interrupted.fade),
            scale: remap(
                original.scale,
                start.scale,
                endpoint.scale,
                interrupted.scale,
            ),
            done: false,
        }
    }
}

/// Tahoe (gravado no macOS 26): fade de ~80 ms e cresce de 98 % a 100 % numa curva out-expo até ~300 ms
pub fn panel_in(ms: f64, options: MotionOptions) -> Panel {
    let t = (ms / 1000.0) as f32;
    let mut p = Panel::default();
    if options.reduce_motion {
        return p; // aparece na hora (o Spotlight do Mac também)
    }
    if options.liquid {
        p.fade = ease_out((t / 0.08).min(1.0));
        p.scale = 0.98 + 0.02 * out_expo((t / 0.30).min(1.0));
        p.done = ms >= 300.0;
        return p;
    }
    p.fade = ease((t / 0.18).min(1.0));
    p.scale = 0.96 + 0.04 * spring(t, 0.30, 0.78);
    p.done = ms >= 520.0;
    p
}
pub fn panel_out(ms: f64, options: MotionOptions) -> Panel {
    if options.reduce_motion {
        // fade curto, sem encolher
        let u = (ms / 120.0).min(1.0) as f32;
        return Panel {
            fade: 1.0 - u,
            scale: 1.0,
            done: ms >= 120.0,
        };
    }
    if options.liquid {
        let u = (ms / 100.0).min(1.0) as f32;
        return Panel {
            fade: 1.0 - out_expo(u),
            scale: 0.98 + 0.02 * (1.0 - u),
            done: ms >= 100.0,
        };
    }
    let t = 1.0 - (ms / PANEL_OUT_MS).min(1.0) as f32;
    let fade = t * t;
    Panel {
        fade,
        scale: 0.96 + 0.04 * fade,
        done: ms >= PANEL_OUT_MS,
    }
}
/// Central de Controle do Tahoe: nasce com ~95 % da largura e cresce em ~100 ms; módulos com fade de ~250 ms
pub fn cc_in(ms: f64, options: MotionOptions) -> Panel {
    let t = (ms / 1000.0) as f32;
    Panel {
        fade: ease_out((t / 0.25).min(1.0)),
        scale: if options.reduce_motion {
            1.0
        } else {
            0.95 + 0.05 * bezier((t / 0.10).min(1.0), 0.2, 0.9, 0.3, 1.0)
        },
        done: ms >= 260.0,
    }
}
/// fechando: fade linear de ~220 ms, encolhendo para ~88 %
pub fn cc_out(ms: f64, options: MotionOptions) -> Panel {
    let d = if options.reduce_motion { 270.0 } else { 220.0 };
    let u = (ms / d).min(1.0) as f32;
    Panel {
        fade: 1.0 - u,
        scale: if options.reduce_motion {
            1.0
        } else {
            1.0 - 0.12 * ease_in_out(u)
        },
        done: ms >= d,
    }
}
/// quanto tempo a mola leva para assentar (|1 - x| < 0,1%)
pub fn spring_duration(response: f32, damping: f32) -> f32 {
    let mut t = 0.05f32;
    while t < 4.0 {
        let mut settled = true;
        let mut u = t;
        while u < t + 0.3 {
            if (1.0 - spring(u, response, damping)).abs() > 0.001 {
                settled = false;
                break;
            }
            u += 0.02;
        }
        if settled {
            return t;
        }
        t += 0.01;
    }
    4.0
}

/// Analytic Launchpad path from `launchpad.rs::paint_on`. The compositor path
/// normally used upstream is exposed separately below. Reducing motion is a
/// Linux accessibility override: upstream Launchpad itself has no such branch;
/// it uses the upstream generic panel's instant-open/120 ms fade-out policy.
pub fn launchpad_in(ms: f64, options: MotionOptions) -> Panel {
    if options.reduce_motion {
        return Panel::default();
    }
    let ms = ms.max(0.0);
    let t = (ms / 1000.0) as f32;
    Panel {
        fade: ease((ms / LAUNCHPAD_FADE_MS).min(1.0) as f32),
        scale: 1.10 - 0.10 * spring(t, 0.42, 0.86),
        done: ms >= LAUNCHPAD_SPRING_MS,
    }
}

pub fn launchpad_out(ms: f64, options: MotionOptions) -> Panel {
    let ms = ms.max(0.0);
    if options.reduce_motion {
        return panel_out(ms, options);
    }
    let opacity = 1.0 - ease_in_out((ms / LAUNCHPAD_FADE_MS).min(1.0) as f32);
    Panel {
        fade: opacity,
        scale: 1.10 - 0.10 * opacity,
        done: ms >= LAUNCHPAD_FADE_MS,
    }
}

/// Evaluate the original compositor's 24 samples and Catmull–Rom Hermite
/// interpolation. This preserves its small difference from the analytic
/// drawing path and its exact forced final open value of (opacity=1, scale=1).
pub fn launchpad_compositor(ms: f64, closing: bool, options: MotionOptions) -> Panel {
    if options.reduce_motion {
        return if closing {
            panel_out(ms.max(0.0), options)
        } else {
            Panel::default()
        };
    }
    const COUNT: usize = 24;
    static OPEN: OnceLock<([f32; COUNT], [f32; COUNT])> = OnceLock::new();
    static CLOSE: OnceLock<([f32; COUNT], [f32; COUNT])> = OnceLock::new();
    let duration_ms = if closing {
        LAUNCHPAD_FADE_MS
    } else {
        LAUNCHPAD_SPRING_MS
    };
    let samples = if closing { &CLOSE } else { &OPEN }.get_or_init(|| {
        let mut opacity = [0.0; COUNT];
        let mut zoom = [0.0; COUNT];
        // Same f32 arithmetic order as launchpad.rs::comp_animate.
        let duration = (duration_ms / 1000.0) as f32;
        for k in 0..COUNT {
            let t = duration * k as f32 / (COUNT - 1) as f32;
            let (ease, zoom_k) = if closing {
                let e = 1.0 - ease_in_out((t * 1000.0 / LAUNCHPAD_FADE_MS as f32).min(1.0));
                (e, e)
            } else {
                (
                    ease((t * 1000.0 / LAUNCHPAD_FADE_MS as f32).min(1.0)),
                    spring(t, 0.42, 0.86),
                )
            };
            opacity[k] = ease;
            zoom[k] = 1.10 - 0.10 * zoom_k;
        }
        if !closing {
            opacity[COUNT - 1] = 1.0;
            zoom[COUNT - 1] = 1.0;
        }
        (opacity, zoom)
    });
    Panel {
        fade: compositor_curve(&samples.0, duration_ms, ms),
        scale: compositor_curve(&samples.1, duration_ms, ms),
        done: ms >= duration_ms,
    }
}

/// Evaluate `ui.rs::comp_curve`'s AddCubic coefficients in seconds. Keeping the
/// coefficients identical also allows renderer implementations to upload them
/// to a compositor instead of sampling once per frame.
pub fn compositor_curve(values: &[f32], duration_ms: f64, elapsed_ms: f64) -> f32 {
    let Some(&first) = values.first() else {
        return 0.0;
    };
    if values.len() == 1 || elapsed_ms <= 0.0 {
        return first;
    }
    let last = values.len() - 1;
    if duration_ms <= 0.0 || elapsed_ms >= duration_ms {
        return values[last];
    }
    let dt = (duration_ms / 1000.0) as f32 / last as f32;
    let t = (elapsed_ms / 1000.0) as f32;
    let segment = ((t / dt).floor() as usize).min(last - 1);
    let slope = |k: usize| {
        if k == 0 {
            (values[1] - values[0]) / dt
        } else if k == last {
            (values[last] - values[last - 1]) / dt
        } else {
            (values[k + 1] - values[k - 1]) / (2.0 * dt)
        }
    };
    let (p0, p1, m0, m1) = (
        values[segment],
        values[segment + 1],
        slope(segment),
        slope(segment + 1),
    );
    let d = (p1 - p0) / dt;
    let c2 = (3.0 * d - 2.0 * m0 - m1) / dt;
    let c3 = (m0 + m1 - 2.0 * d) / (dt * dt);
    let local = t - segment as f32 * dt;
    p0 + m0 * local + c2 * local * local + c3 * local * local * local
}

/// Launchpad page position from `launchpad.rs::page_now`. To reverse a page
/// transition, pass the currently sampled position as `from` and restart time.
pub fn launchpad_page(ms: f64, from: f32, to: f32, reduce_motion: bool) -> f32 {
    if reduce_motion || ms > LAUNCHPAD_PAGE_MS {
        return to;
    }
    from + (to - from) * spring((ms.max(0.0) / 1000.0) as f32, 0.32, 0.9)
}

/// One original `WM_DOCKFRAME` magnification step, including dt clamp and snap.
/// First frame should receive 0.016 seconds as in upstream. `active` means the
/// pointer is over the Dock and no drag operation is in progress.
pub fn dock_magnification_step(current: f32, active: bool, dt_seconds: f32) -> f32 {
    let dt = dt_seconds.clamp(0.0, 0.05);
    let target = if active { 1.0 } else { 0.0 };
    let next = current + (target - current) * (1.0 - (-dt / 0.05).exp());
    if (target - next).abs() < 0.002 {
        target
    } else {
        next
    }
}

/// Original Dock reveal accumulator. The caller converts this to displacement
/// through `dock_hidden_fraction`; its travel distance depends on Dock layout.
pub fn dock_reveal_step(current: f32, hidden: bool, dt_seconds: f32) -> f32 {
    let dt = dt_seconds.clamp(0.0, 0.05);
    (current + if hidden { -dt } else { dt } / 0.32).clamp(0.0, 1.0)
}

pub fn dock_hidden_fraction(reveal: f32) -> f32 {
    1.0 - ease_in_out(reveal)
}

/// Bounce classes map to the original launch, attention, and click-nudge paths.
#[derive(Clone, Copy, Debug)]
pub enum Bounce {
    Launch,
    Attention,
    Nudge,
}

/// Original 620 ms parabolic bounce. Stop a Launch bounce when the application's
/// actual window becomes available, as the Windows app tracker does upstream.
pub fn dock_bounce(ms: f64, tile_size: f32, kind: Bounce, reduce_motion: bool) -> f32 {
    if reduce_motion || ms < 0.0 {
        return 0.0;
    }
    let (limit, height) = match kind {
        Bounce::Launch => (8000.0, 0.5),
        Bounce::Attention => (1860.0, 0.65),
        Bounce::Nudge => (620.0, 0.45),
    };
    if ms >= limit {
        return 0.0;
    }
    let u = (ms / DOCK_BOUNCE_PERIOD_MS).rem_euclid(1.0) as f32;
    -4.0 * u * (1.0 - u) * tile_size * height
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASSIC: MotionOptions = MotionOptions {
        liquid: false,
        reduce_motion: false,
    };
    const LIQUID: MotionOptions = MotionOptions {
        liquid: true,
        reduce_motion: false,
    };
    const REDUCED: MotionOptions = MotionOptions {
        liquid: true,
        reduce_motion: true,
    };

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.00001, "{a} != {b}");
    }

    #[test]
    fn uninterrupted_transitions_preserve_every_original_sample() {
        for options in [CLASSIC, LIQUID, REDUCED] {
            for kind in [
                PanelKind::Panel,
                PanelKind::ControlCenter,
                PanelKind::Launchpad,
            ] {
                for visible in [false, true] {
                    let transition = PanelTransition::new(kind, visible, 1250.0);
                    for half_ms in 0..=2000 {
                        let elapsed = half_ms as f64 * 0.5;
                        assert_eq!(
                            transition.sample(1250.0 + elapsed, options),
                            kind.curve(elapsed, visible, options),
                            "{kind:?}, visible={visible}, elapsed={elapsed}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn reversing_panels_preserves_values_then_reaches_both_endpoints() {
        for options in [CLASSIC, LIQUID] {
            for kind in [
                PanelKind::Panel,
                PanelKind::ControlCenter,
                PanelKind::Launchpad,
            ] {
                for interrupt_ms in [5.0, 40.0, 75.0] {
                    let mut transition = PanelTransition::new(kind, true, 100.0);
                    let reverse_at = 100.0 + interrupt_ms;
                    let before = transition.sample(reverse_at, options);
                    assert!(!before.done);
                    assert!(transition.set_visible(false, reverse_at, options));
                    assert!(!transition.is_visible());
                    assert_eq!(transition.sample(reverse_at, options), before);
                    let closed = transition.sample(reverse_at + 1000.0, options);
                    assert!(closed.done);
                    assert_eq!(closed.fade, 0.0);
                    assert_eq!(closed.scale, kind.settled(false, options).scale);

                    // Reopen while that closing animation is still in flight.
                    let reopen_at = reverse_at + 40.0;
                    let before = transition.sample(reopen_at, options);
                    assert!(!before.done);
                    assert!(transition.set_visible(true, reopen_at, options));
                    assert!(transition.is_visible());
                    assert_eq!(transition.sample(reopen_at, options), before);
                    assert_eq!(
                        transition.sample(reopen_at + 1000.0, options),
                        Panel::default()
                    );
                }
            }
        }
    }

    #[test]
    fn repeated_clicks_reverse_continuously_without_restarting_same_target() {
        let mut transition = PanelTransition::settled(PanelKind::ControlCenter, false);
        let hidden = transition.sample(0.0, LIQUID);
        assert_eq!(hidden.fade, 0.0);
        assert!(hidden.done);
        transition.set_visible(true, 100.0, LIQUID);
        let opening = transition.sample(117.0, LIQUID);
        assert!(!transition.set_visible(true, 117.0, LIQUID));
        assert_eq!(transition.sample(117.0, LIQUID), opening);
        for n in 1..=15 {
            let at = 100.0 + n as f64 * 17.0;
            let before = transition.sample(at, LIQUID);
            transition.set_visible(!transition.is_visible(), at, LIQUID);
            assert_eq!(transition.sample(at, LIQUID), before);
            // The next sample must also approach the reversal value; checking
            // only the exact timestamp could miss a one-frame discontinuity.
            let after = transition.sample(at + 0.001, LIQUID);
            near(after.fade, before.fade);
            near(after.scale, before.scale);
        }
        let final_state = transition.sample(2000.0, LIQUID);
        assert_eq!(final_state.fade, 0.0);
        assert!(final_state.done);
    }

    #[test]
    fn reduced_transition_keeps_original_accessibility_policy_when_reversed() {
        let mut cc = PanelTransition::new(PanelKind::ControlCenter, true, 0.0);
        let current = cc.sample(80.0, REDUCED);
        cc.set_visible(false, 80.0, REDUCED);
        assert_eq!(cc.sample(80.0, REDUCED), current);
        near(cc.sample(215.0, REDUCED).fade, current.fade * 0.5);
        assert_eq!(cc.sample(215.0, REDUCED).scale, 1.0);
        assert!(!cc.sample(349.0, REDUCED).done);
        assert!(cc.sample(350.0, REDUCED).done);

        for kind in [PanelKind::Panel, PanelKind::Launchpad] {
            let mut panel = PanelTransition::new(kind, false, 0.0);
            panel.set_visible(true, 60.0, REDUCED);
            // Reduced-motion opening is intentionally instant upstream.
            assert_eq!(panel.sample(60.0, REDUCED), Panel::default());
        }
    }

    #[test]
    fn panel_timings_and_endpoints_match_original() {
        near(panel_in(0.0, CLASSIC).scale, 0.96);
        near(panel_in(180.0, CLASSIC).fade, 1.0);
        assert!(!panel_in(519.0, CLASSIC).done);
        assert!(panel_in(520.0, CLASSIC).done);
        near(panel_in(0.0, LIQUID).scale, 0.98);
        near(panel_in(80.0, LIQUID).fade, 1.0);
        assert!(!panel_in(299.0, LIQUID).done);
        assert_eq!(panel_in(300.0, LIQUID), Panel::default());
        near(panel_out(75.0, CLASSIC).fade, 0.25);
        near(panel_out(150.0, CLASSIC).scale, 0.96);
        near(panel_out(100.0, LIQUID).scale, 0.98);
        near(panel_out(100.0, LIQUID).fade, 0.0);
    }

    #[test]
    fn reduced_motion_removes_scale_and_retains_original_fade_durations() {
        assert_eq!(panel_in(0.0, REDUCED), Panel::default());
        near(panel_out(60.0, REDUCED).fade, 0.5);
        near(panel_out(60.0, REDUCED).scale, 1.0);
        assert!(panel_out(120.0, REDUCED).done);
        near(cc_in(50.0, REDUCED).scale, 1.0);
        near(cc_out(135.0, REDUCED).fade, 0.5);
        near(cc_out(135.0, REDUCED).scale, 1.0);
        assert!(!cc_out(269.0, REDUCED).done);
        assert!(cc_out(270.0, REDUCED).done);
    }

    #[test]
    fn control_center_preserves_independent_alpha_and_scale() {
        near(cc_in(0.0, LIQUID).scale, 0.95);
        near(cc_in(100.0, LIQUID).scale, 1.0);
        assert!(cc_in(100.0, LIQUID).fade < 1.0);
        near(cc_in(250.0, LIQUID).fade, 1.0);
        assert!(cc_in(260.0, LIQUID).done);
        near(cc_out(220.0, LIQUID).scale, 0.88);
        near(cc_out(220.0, LIQUID).fade, 0.0);
    }

    #[test]
    fn launchpad_compositor_has_exact_endpoints_and_original_overshoot() {
        near(launchpad_compositor(0.0, false, LIQUID).scale, 1.10);
        near(launchpad_compositor(0.0, false, LIQUID).fade, 0.0);
        assert_eq!(launchpad_compositor(650.0, false, LIQUID), Panel::default());
        assert!(launchpad_compositor(450.0, false, LIQUID).scale < 1.0);
        let closed = launchpad_compositor(220.0, true, LIQUID);
        near(closed.scale, 1.10);
        near(closed.fade, 0.0);
        assert!(closed.done);
        assert_eq!(launchpad_compositor(0.0, false, REDUCED), Panel::default());
    }

    #[test]
    fn compositor_hermite_matches_knots_and_linear_trajectories() {
        let values = [0.0, 0.25, 0.5, 0.75, 1.0];
        for i in 0..=100 {
            near(
                compositor_curve(&values, 1000.0, i as f64 * 10.0),
                i as f32 / 100.0,
            );
        }
        let curved = [0.0, 0.7, 0.4, 0.9, 1.0];
        for (i, value) in curved.iter().enumerate() {
            near(compositor_curve(&curved, 1000.0, i as f64 * 250.0), *value);
        }
    }

    #[test]
    fn sampling_frequency_does_not_change_motion_at_equal_elapsed_times() {
        // Compare actual animation sequences at common sample times, not an
        // integration with a frame-dependent constant step.
        for hz in [30, 60, 144] {
            let frames: Vec<_> = (0..=hz)
                .map(|frame| {
                    let ms = frame as f64 * 1000.0 / hz as f64;
                    (
                        launchpad_compositor(ms, false, LIQUID),
                        cc_in(ms, LIQUID),
                        launchpad_page(ms, 0.0, 1.0, false),
                    )
                })
                .collect();
            for (idx, elapsed) in [(0, 0.0), (hz / 2, 500.0), (hz, 1000.0)] {
                let (lp, cc, page) = frames[idx];
                assert_eq!(lp, launchpad_compositor(elapsed, false, LIQUID));
                assert_eq!(cc, cc_in(elapsed, LIQUID));
                near(page, launchpad_page(elapsed, 0.0, 1.0, false));
            }
        }
        // The Dock exponential recurrence must also agree at equal duration.
        for hz in [30, 60, 144] {
            let mut mag = 0.0;
            for _ in 0..hz / 6 {
                mag = dock_magnification_step(mag, true, 1.0 / hz as f32);
            }
            near(mag, 1.0 - (-1.0f32 / 6.0 / 0.05).exp());
        }
    }

    #[test]
    fn dock_reveal_bounce_and_reverse_are_continuous() {
        near(dock_reveal_step(0.5, true, 0.032), 0.4);
        near(dock_reveal_step(0.4, false, 0.032), 0.5);
        near(dock_hidden_fraction(0.0), 1.0);
        near(dock_hidden_fraction(1.0), 0.0);
        near(dock_bounce(310.0, 64.0, Bounce::Launch, false), -32.0);
        near(dock_bounce(310.0, 64.0, Bounce::Attention, false), -41.6);
        near(dock_bounce(310.0, 64.0, Bounce::Nudge, false), -28.8);
        near(dock_bounce(620.0, 64.0, Bounce::Nudge, false), 0.0);
        near(dock_bounce(8000.0, 64.0, Bounce::Launch, false), 0.0);
        near(dock_bounce(310.0, 64.0, Bounce::Launch, true), 0.0);
        let reversal_position = launchpad_page(60.0, 0.0, 1.0, false);
        near(
            launchpad_page(0.0, reversal_position, 0.0, false),
            reversal_position,
        );
        near(launchpad_page(701.0, reversal_position, 0.0, false), 0.0);
    }
}
