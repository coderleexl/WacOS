//! Pure geometry and hover timing for the original Settings green-button menu.
//!
//! Geometry: shell/src/verde.rs::executar (494–570). Hover: Settings
//! WM_MOUSEMOVE/WM_MOUSELEAVE and comum/src/ampliacao.rs::verde/verde_tick.
//! This module neither discovers nor moves windows. Native capabilities,
//! candidate filtering, frame compensation and result readback belong to the
//! platform backend.

use std::time::{Duration, Instant};

/// Physical screen rectangle, with exclusive right/bottom edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Saturating only for malformed external coordinates; valid rectangles
    /// always have exactly representable positive i32 extents.
    pub const fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub const fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    pub const fn valid(self) -> bool {
        self.right > self.left
            && self.bottom > self.top
            && self.right.checked_sub(self.left).is_some()
            && self.bottom.checked_sub(self.top).is_some()
    }
}

/// Original ShellMenuVerde action IDs. There is deliberately no action 35.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum LayoutAction {
    Fill = 1,
    Center = 2,
    Left = 10,
    Right = 11,
    Top = 12,
    Bottom = 13,
    TopLeft = 20,
    TopRight = 21,
    BottomLeft = 22,
    BottomRight = 23,
    TwoLeft = 30,
    ThreeLeft = 31,
    Four = 32,
    TwoRight = 33,
    ThreeRight = 34,
    Maximize = 40,
    ScreenLeft = 41,
    ScreenRight = 42,
}

impl LayoutAction {
    pub const fn id(self) -> i32 {
        self as i32
    }

    pub const fn from_id(id: i32) -> Option<Self> {
        Some(match id {
            1 => Self::Fill,
            2 => Self::Center,
            10 => Self::Left,
            11 => Self::Right,
            12 => Self::Top,
            13 => Self::Bottom,
            20 => Self::TopLeft,
            21 => Self::TopRight,
            22 => Self::BottomLeft,
            23 => Self::BottomRight,
            30 => Self::TwoLeft,
            31 => Self::ThreeLeft,
            32 => Self::Four,
            33 => Self::TwoRight,
            34 => Self::ThreeRight,
            40 => Self::Maximize,
            41 => Self::ScreenLeft,
            42 => Self::ScreenRight,
            _ => return None,
        })
    }
}

/// Source layout order: target first, then other eligible windows in z-order.
/// A backend with fewer candidates uses the corresponding prefix only.
///
/// Maximize returns no rectangles: action 40 is a native maximize command.
/// Fill returns the workarea; the original MacJanela animation dispatch is a
/// separate backend concern. Invalid required input produces no placements.
/// Degenerate subrectangles of a tiny but valid workarea are retained in their
/// source slot, rather than silently promoting a different candidate to target.
pub fn placement_rects(
    action: LayoutAction,
    monitor: RectI,
    workarea: RectI,
    current: RectI,
) -> Vec<RectI> {
    use LayoutAction::*;
    if action == Maximize || !workarea.valid() {
        return Vec::new();
    }
    let a = workarea;
    // Preserve (left + right) / 2 with truncation toward zero, including
    // negative/odd coordinates. Widen the sum to avoid external i32 overflow.
    let cx = ((i64::from(a.left) + i64::from(a.right)) / 2) as i32;
    let cy = ((i64::from(a.top) + i64::from(a.bottom)) / 2) as i32;
    let left = RectI::new(a.left, a.top, cx, a.bottom);
    let right = RectI::new(cx, a.top, a.right, a.bottom);
    let tl = RectI::new(a.left, a.top, cx, cy);
    let tr = RectI::new(cx, a.top, a.right, cy);
    let bl = RectI::new(a.left, cy, cx, a.bottom);
    let br = RectI::new(cx, cy, a.right, a.bottom);
    match action {
        Fill => vec![a],
        Center => {
            if !current.valid() {
                return Vec::new();
            }
            let width = current.width().min(a.width());
            let height = current.height().min(a.height());
            let x = i64::from(cx) - i64::from(width / 2);
            let y = i64::from(cy) - i64::from(height / 2);
            let coordinates = [x, y, x + i64::from(width), y + i64::from(height)];
            let [Ok(l), Ok(t), Ok(r), Ok(b)] = coordinates.map(i32::try_from) else {
                return Vec::new();
            };
            vec![RectI::new(l, t, r, b)]
        }
        Left => vec![left],
        Right => vec![right],
        Top => vec![RectI::new(a.left, a.top, a.right, cy)],
        Bottom => vec![RectI::new(a.left, cy, a.right, a.bottom)],
        TopLeft => vec![tl],
        TopRight => vec![tr],
        BottomLeft => vec![bl],
        BottomRight => vec![br],
        TwoLeft => vec![left, right],
        ThreeLeft => vec![left, tr, br],
        Four => vec![tl, tr, bl, br],
        TwoRight => vec![right, left],
        ThreeRight => vec![right, tl, bl],
        ScreenLeft if monitor.valid() => vec![RectI::new(monitor.left, a.top, cx, a.bottom)],
        ScreenRight if monitor.valid() => vec![RectI::new(cx, a.top, monitor.right, a.bottom)],
        Maximize | ScreenLeft | ScreenRight => Vec::new(),
    }
}

/// One-shot equivalent of MacVerdeEspera + its 650ms native timer.
///
/// Feed actual pointer-move/leave events to `pointer_moved`; a repaint is not a
/// new move event. Call `button_down` when the green-button action is pressed
/// (the source alternar() cancels the pending timer). Poll uses the real current
/// pointer and left-button state at timer delivery, not cached entry state.
#[derive(Clone, Debug, Default)]
pub struct HoverTrigger {
    deadline: Option<Instant>,
}

impl HoverTrigger {
    pub const DELAY: Duration = Duration::from_millis(650);

    /// Original Settings entry test is y < 40, without a lower y bound.
    /// Its timer's independent validation below does require y >= 0.
    pub fn in_entry_region(pointer: [f32; 2]) -> bool {
        let [x, y] = pointer;
        x.is_finite() && y.is_finite() && (58.0..81.0).contains(&x) && y < 40.0
    }

    pub fn in_expiry_region(pointer: [f32; 2]) -> bool {
        let [x, y] = pointer;
        x.is_finite() && y.is_finite() && (54.0..=84.0).contains(&x) && (0.0..=52.0).contains(&y)
    }

    pub fn pointer_moved(&mut self, now: Instant, pointer: Option<[f32; 2]>) {
        if pointer.is_some_and(Self::in_entry_region) {
            if self.deadline.is_none() {
                self.deadline = now.checked_add(Self::DELAY);
            }
        } else {
            self.cancel();
        }
    }

    pub fn button_down(&mut self) {
        self.cancel();
    }

    pub fn cancel(&mut self) {
        self.deadline = None;
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Consume an expired timer even when its final native checks reject it.
    /// No repeated opening occurs without a subsequent real move event.
    pub fn poll(&mut self, now: Instant, pointer: Option<[f32; 2]>, primary_down: bool) -> bool {
        let Some(deadline) = self.deadline else {
            return false;
        };
        if now < deadline {
            return false;
        }
        self.deadline = None;
        !primary_down && pointer.is_some_and(Self::in_expiry_region)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: RectI = RectI::new(0, 0, 1200, 1000);
    const WORK: RectI = RectI::new(10, 20, 1011, 821);
    const CURRENT: RectI = RectI::new(40, 50, 441, 351);

    #[test]
    fn only_original_action_ids_roundtrip_including_no_35() {
        let source_ids = [
            1, 2, 10, 11, 12, 13, 20, 21, 22, 23, 30, 31, 32, 33, 34, 40, 41, 42,
        ];
        for id in -1..=45 {
            assert_eq!(
                LayoutAction::from_id(id).is_some(),
                source_ids.contains(&id)
            );
            if let Some(action) = LayoutAction::from_id(id) {
                assert_eq!(action.id(), id);
            }
        }
    }

    #[test]
    fn single_window_actions_keep_workarea_offsets_and_odd_remainders() {
        use LayoutAction::*;
        let cases = [
            (Fill, WORK),
            (Center, RectI::new(310, 270, 711, 571)),
            (Left, RectI::new(10, 20, 510, 821)),
            (Right, RectI::new(510, 20, 1011, 821)),
            (Top, RectI::new(10, 20, 1011, 420)),
            (Bottom, RectI::new(10, 420, 1011, 821)),
            (TopLeft, RectI::new(10, 20, 510, 420)),
            (TopRight, RectI::new(510, 20, 1011, 420)),
            (BottomLeft, RectI::new(10, 420, 510, 821)),
            (BottomRight, RectI::new(510, 420, 1011, 821)),
        ];
        for (action, expected) in cases {
            assert_eq!(placement_rects(action, MONITOR, WORK, CURRENT), [expected]);
        }
    }

    #[test]
    fn multi_window_source_order_partitions_workarea_without_losing_a_pixel() {
        use LayoutAction::*;
        let left = RectI::new(10, 20, 510, 821);
        let right = RectI::new(510, 20, 1011, 821);
        let tl = RectI::new(10, 20, 510, 420);
        let tr = RectI::new(510, 20, 1011, 420);
        let bl = RectI::new(10, 420, 510, 821);
        let br = RectI::new(510, 420, 1011, 821);
        for (action, expected) in [
            (TwoLeft, vec![left, right]),
            (TwoRight, vec![right, left]),
            (ThreeLeft, vec![left, tr, br]),
            (ThreeRight, vec![right, tl, bl]),
            (Four, vec![tl, tr, bl, br]),
        ] {
            let rects = placement_rects(action, MONITOR, WORK, CURRENT);
            assert_eq!(rects, expected, "target must stay first for {action:?}");
            let area: i64 = rects
                .iter()
                .map(|r| i64::from(r.width()) * i64::from(r.height()))
                .sum();
            assert_eq!(area, i64::from(WORK.width()) * i64::from(WORK.height()));
            for (index, first) in rects.iter().enumerate() {
                assert!(first.valid());
                for second in &rects[index + 1..] {
                    let overlaps = first.left.max(second.left) < first.right.min(second.right)
                        && first.top.max(second.top) < first.bottom.min(second.bottom);
                    assert!(!overlaps, "layout windows overlap for {action:?}");
                }
            }
            // Candidate shortage truncates the source ordering; no alternate
            // layout should move the target into a different slot.
            assert_eq!(
                rects.iter().take(1).copied().collect::<Vec<_>>(),
                [expected[0]]
            );
        }
    }

    #[test]
    fn negative_odd_coordinates_use_signed_midpoint_and_original_center_bias() {
        let work = RectI::new(-1001, -801, 0, 0);
        let monitor = RectI::new(-1200, -900, 0, 0);
        let small = RectI::new(0, 0, 101, 51);
        assert_eq!(
            placement_rects(LayoutAction::Four, monitor, work, small),
            [
                RectI::new(-1001, -801, -500, -400),
                RectI::new(-500, -801, 0, -400),
                RectI::new(-1001, -400, -500, 0),
                RectI::new(-500, -400, 0, 0),
            ]
        );
        assert_eq!(
            placement_rects(LayoutAction::Center, monitor, work, small),
            [RectI::new(-550, -425, -449, -374)]
        );
        // The source clamps SIZE before centering, not the resulting bounds.
        // With negative odd endpoints its two integer divisions place the
        // clamped window one pixel beyond the workarea's right/bottom edges.
        assert_eq!(
            placement_rects(
                LayoutAction::Center,
                monitor,
                work,
                RectI::new(0, 0, 1800, 1400),
            ),
            [RectI::new(-1000, -800, 1, 1)]
        );
    }

    #[test]
    fn screen_sides_use_monitor_outer_x_but_workarea_center_and_vertical_bounds() {
        let monitor = RectI::new(-1920, -120, 0, 1080);
        let work = RectI::new(-1872, -80, -35, 1030);
        assert_eq!(
            placement_rects(LayoutAction::ScreenLeft, monitor, work, CURRENT),
            [RectI::new(-1920, -80, -953, 1030)]
        );
        assert_eq!(
            placement_rects(LayoutAction::ScreenRight, monitor, work, CURRENT),
            [RectI::new(-953, -80, 0, 1030)]
        );
        assert!(placement_rects(LayoutAction::Maximize, monitor, work, CURRENT).is_empty());
    }

    #[test]
    fn native_input_validation_does_not_overflow_or_reassign_degenerate_slots() {
        let wide = RectI::new(i32::MIN, 0, i32::MAX, 10);
        assert!(!wide.valid());
        assert!(placement_rects(LayoutAction::Fill, MONITOR, wide, CURRENT).is_empty());
        assert!(placement_rects(LayoutAction::Center, MONITOR, WORK, RectI::default()).is_empty());
        let far = RectI::new(i32::MAX - 1000, 0, i32::MAX, 10);
        let halves = placement_rects(LayoutAction::TwoLeft, far, far, CURRENT);
        assert_eq!(halves[0].right, i32::MAX - 500);
        assert_eq!(halves[0].right, halves[1].left);
        let tiny = RectI::new(0, 0, 1, 1);
        let quarters = placement_rects(LayoutAction::Four, tiny, tiny, CURRENT);
        assert_eq!(quarters.len(), 4);
        assert!(!quarters[0].valid());
        assert_eq!(quarters[3], tiny);
    }

    #[test]
    fn hover_fires_at_650ms_once_and_in_region_motion_does_not_restart_it() {
        let start = Instant::now();
        let point = Some([69.0, 22.0]);
        let mut trigger = HoverTrigger::default();
        trigger.pointer_moved(start, point);
        trigger.pointer_moved(start + Duration::from_millis(500), Some([70.0, 23.0]));
        assert_eq!(trigger.deadline(), Some(start + HoverTrigger::DELAY));
        assert!(!trigger.poll(start + Duration::from_micros(649_999), point, false));
        assert!(trigger.poll(start + HoverTrigger::DELAY, point, false));
        assert!(trigger.deadline().is_none());
        assert!(!trigger.poll(start + Duration::from_secs(2), point, false));
    }

    #[test]
    fn hover_start_and_timer_regions_have_different_exact_source_edges() {
        assert!(HoverTrigger::in_entry_region([58.0, 0.0]));
        assert!(HoverTrigger::in_entry_region([80.999, 39.999]));
        assert!(!HoverTrigger::in_entry_region([81.0, 20.0]));
        assert!(!HoverTrigger::in_entry_region([69.0, 40.0]));
        assert!(HoverTrigger::in_entry_region([69.0, -1.0]));
        assert!(!HoverTrigger::in_expiry_region([69.0, -1.0]));
        for point in [[54.0, 0.0], [84.0, 52.0]] {
            let start = Instant::now();
            let mut trigger = HoverTrigger::default();
            trigger.pointer_moved(start, Some([69.0, 22.0]));
            // The timer queries the current pointer independently. No move
            // event to that expanded point has cancelled the pending timer.
            assert!(trigger.poll(start + HoverTrigger::DELAY, Some(point), false));
        }
        for point in [[53.999, 20.0], [84.001, 20.0], [69.0, 52.001]] {
            assert!(!HoverTrigger::in_expiry_region(point));
        }
    }

    #[test]
    fn leaving_and_green_press_cancel_and_held_button_consumes_expiry() {
        let start = Instant::now();
        let point = Some([69.0, 22.0]);
        let mut trigger = HoverTrigger::default();
        trigger.pointer_moved(start, point);
        trigger.pointer_moved(start + Duration::from_millis(600), None);
        assert!(!trigger.poll(start + Duration::from_secs(1), point, false));
        trigger.pointer_moved(start + Duration::from_secs(1), point);
        assert!(!trigger.poll(start + Duration::from_millis(1649), point, false));
        trigger.button_down();
        assert!(!trigger.poll(start + Duration::from_secs(2), point, false));
        trigger.pointer_moved(start + Duration::from_secs(2), point);
        assert!(!trigger.poll(start + Duration::from_millis(2650), point, true));
        assert!(!trigger.poll(start + Duration::from_secs(3), point, false));
        // Like verde(true), a new real motion can arm again after rejection.
        trigger.pointer_moved(start + Duration::from_secs(3), point);
        assert!(trigger.poll(start + Duration::from_millis(3650), point, false));
    }

    #[test]
    fn expanded_region_move_is_still_leave_and_bad_expiry_does_not_retry() {
        let start = Instant::now();
        let mut trigger = HoverTrigger::default();
        trigger.pointer_moved(start, Some([69.0, 22.0]));
        trigger.pointer_moved(start + Duration::from_millis(400), Some([82.0, 22.0]));
        assert!(trigger.deadline().is_none());
        trigger.pointer_moved(start + Duration::from_secs(1), Some([69.0, 22.0]));
        assert!(!trigger.poll(start + Duration::from_millis(1650), None, false));
        assert!(!trigger.poll(start + Duration::from_secs(2), Some([69.0, 22.0]), false));
        trigger.pointer_moved(start + Duration::from_secs(3), Some([f32::NAN, 20.0]));
        assert!(trigger.deadline().is_none());
    }
}
