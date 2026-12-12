//! Apps editing from shell/src/spotlight.rs: 550 ms hold, 6 pt drag threshold,
//! 2 degree / 3.4 Hz wobble, 70 ms cell easing and 14 pt edge scroll per move.
//! Original WacOS repository LICENSE applies.

use std::collections::HashMap;
use wacos_linux_preview::spotlight_layout::{self as layout, Bounds, GridLayout};

struct Pressed {
    id: String,
    origin: [f32; 2],
    at_ms: f64,
    was_selected: bool,
}

#[derive(Default)]
pub(super) struct EditState {
    pub active: bool,
    pub list_mode: bool,
    pub dragged: Option<String>,
    started_ms: f64,
    pressed: Option<Pressed>,
    positions: HashMap<String, [f32; 2]>,
    reordered: bool,
    save_pending: bool,
}

impl EditState {
    pub fn begin(&mut self, now_ms: f64) {
        if !self.active {
            self.started_ms = now_ms;
            self.active = true;
        }
    }

    pub fn end(&mut self) {
        self.active = false;
        self.release();
    }

    /// close() clears editing/drag/cell state but retains the grid/list choice.
    pub fn reset_interaction(&mut self) {
        self.end();
        self.positions.clear();
    }

    /// Call before clearing the query or closing Apps in the root Esc handler.
    pub fn escape(&mut self) -> bool {
        if self.active {
            self.end();
            true
        } else {
            false
        }
    }

    pub fn press(&mut self, id: &str, point: [f32; 2], selected: bool, now_ms: f64) {
        self.pressed = Some(Pressed {
            id: id.into(),
            origin: point,
            at_ms: now_ms,
            was_selected: selected,
        });
    }

    pub fn was_selected(&self, id: &str) -> bool {
        self.pressed
            .as_ref()
            .is_some_and(|pressed| pressed.id == id && pressed.was_selected)
    }

    pub fn is_pressed(&self) -> bool {
        self.pressed.is_some()
    }

    /// Pointer coordinates are unscaled panel coordinates, independent of
    /// content scrolling. A drag can enter editing before the hold expires.
    pub fn update_pointer(&mut self, point: [f32; 2], held: bool, now_ms: f64) -> bool {
        if !held {
            return false;
        }
        let Some(pressed) = &self.pressed else {
            return false;
        };
        let moved = (point[0] - pressed.origin[0]).hypot(point[1] - pressed.origin[1]) >= 6.0;
        let hold = now_ms - pressed.at_ms >= layout::EDIT_HOLD_MS;
        if moved && self.dragged.is_none() {
            self.dragged = Some(pressed.id.clone());
            self.begin(now_ms);
            return true;
        }
        if hold && !self.active {
            self.begin(now_ms);
            return true;
        }
        false
    }

    pub fn mark_reordered(&mut self) {
        self.reordered = true;
    }

    pub fn release(&mut self) {
        if self.dragged.take().is_some() && self.reordered {
            self.save_pending = true;
        }
        self.reordered = false;
        self.pressed = None;
    }

    pub fn take_save_pending(&mut self) -> bool {
        std::mem::take(&mut self.save_pending)
    }

    pub fn angle(&self, index: usize, now_ms: f64, reduced: bool) -> f32 {
        if !self.active || reduced {
            return 0.0;
        }
        let t = ((now_ms - self.started_ms) / 1000.0) as f32;
        // Keep upstream's literal 6.2832 rather than changing its phase.
        #[allow(clippy::approx_constant)]
        let angle = 2.0 * (t * 6.2832 * 3.4 + index as f32 * 1.7).sin();
        angle.to_radians()
    }

    pub fn cell(&mut self, id: &str, target: Bounds, dt: f32, reduced: bool) -> (Bounds, bool) {
        if !self.active && self.positions.is_empty() {
            return (target, false);
        }
        let point = self
            .positions
            .entry(id.into())
            .or_insert([target.x, target.y]);
        let moving = if reduced {
            *point = [target.x, target.y];
            false
        } else {
            let x = layout::approach(&mut point[0], target.x, dt, layout::REORDER_TAU);
            let y = layout::approach(&mut point[1], target.y, dt, layout::REORDER_TAU);
            x || y
        };
        (
            Bounds {
                x: point[0],
                y: point[1],
                ..target
            },
            moving,
        )
    }

    pub fn finish_frame(&mut self, moving: bool) {
        if !self.active && !moving {
            self.positions.clear();
        }
    }
}

/// Original edge auto-scroll is driven by pointer-move messages, not by fps.
pub(super) fn drag_scroll(
    scroll: f32,
    pointer_y: f32,
    list_top: f32,
    list_height: f32,
    content_height: f32,
    pointer_moves: usize,
) -> f32 {
    let amount = if pointer_y < list_top + 24.0 {
        -14.0
    } else if pointer_y > list_top + list_height - 24.0 {
        14.0
    } else {
        0.0
    };
    (scroll + amount * pointer_moves as f32).clamp(0.0, (content_height - list_height).max(0.0))
}

pub(super) fn nearest_cell(grid: GridLayout, point: [f32; 2]) -> Option<usize> {
    (0..grid.count).min_by(|&a, &b| {
        let distance = |index| {
            let cell = grid.cell(index);
            (point[0] - cell.x - cell.width / 2.0).powi(2)
                + (point[1] - cell.y - cell.height / 2.0).powi(2)
        };
        distance(a).total_cmp(&distance(b))
    })
}

pub(super) fn reorder(ids: &[String], dragged: &str, to: usize) -> Option<Vec<String>> {
    let from = ids.iter().position(|id| id == dragged)?;
    let to = to.min(ids.len().saturating_sub(1));
    if from == to {
        return None;
    }
    let mut result = ids.to_vec();
    let app = result.remove(from);
    result.insert(to, app);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_and_drag_thresholds_do_not_open_an_app() {
        let mut state = EditState::default();
        state.press("app", [10.0, 20.0], false, 100.0);
        assert!(!state.update_pointer([10.0, 20.0], true, 649.0));
        assert!(state.update_pointer([10.0, 20.0], true, 650.0));
        assert!(state.active);
        assert!(state.dragged.is_none());
        state.release();
        assert!(!state.take_save_pending());
        assert!(state.escape());
        assert!(!state.escape());
        state.press("app", [10.0, 20.0], true, 1000.0);
        assert!(!state.update_pointer([15.9, 20.0], true, 1001.0));
        assert!(state.update_pointer([16.0, 20.0], true, 1002.0));
        assert_eq!(state.dragged.as_deref(), Some("app"));
        assert!(state.was_selected("app"));
        state.mark_reordered();
        state.release();
        assert!(state.take_save_pending());
        assert!(!state.take_save_pending());
    }

    #[test]
    fn grid_reorder_and_edge_scrolling_match_pointer_events() {
        let grid = GridLayout::new(764.0, 70);
        let cell = grid.cell(31);
        assert_eq!(
            nearest_cell(grid, [cell.x + cell.width / 2.0, cell.y + 46.0]),
            Some(31)
        );
        assert_eq!(
            drag_scroll(100.0, 110.0, 99.0, 428.0, grid.content_height(), 1),
            86.0
        );
        assert_eq!(
            drag_scroll(100.0, 520.0, 99.0, 428.0, grid.content_height(), 2),
            128.0
        );
        assert_eq!(
            drag_scroll(100.0, 520.0, 99.0, 428.0, grid.content_height(), 0),
            100.0
        );
        let ids = ["a", "b", "c"].map(str::to_owned);
        assert_eq!(reorder(&ids, "a", 2).unwrap(), ["b", "c", "a"]);
        assert!(reorder(&ids, "a", 0).is_none());
    }

    #[test]
    fn editing_wobble_and_reorder_settle_without_changing_frame_rate() {
        let mut state = EditState::default();
        state.begin(100.0);
        assert_eq!(state.angle(0, 100.0, false), 0.0);
        assert_eq!(state.angle(1, 200.0, true), 0.0);
        assert!(state.angle(1, 200.0, false).abs() <= 2f32.to_radians());
        let initial = Bounds {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 92.0,
        };
        let target = Bounds {
            x: 200.0,
            ..initial
        };
        for hz in [30, 60, 144] {
            let mut state = EditState::default();
            state.begin(0.0);
            state.cell("app", initial, 0.0, false);
            let mut actual = initial;
            for _ in 0..hz / 6 {
                actual = state.cell("app", target, 1.0 / hz as f32, false).0;
            }
            let expected = 200.0 * (1.0 - (-1.0f32 / 6.0 / 0.07).exp());
            assert!((actual.x - expected).abs() < 0.0001);
        }
    }
}
