//! Control Center interaction state extracted from `shell/src/central.rs`.
//! This module only edits persisted catalog IDs and samples original geometry;
//! it never invokes a system action or pretends an unavailable backend exists.

use crate::control_layout::{
    self as layout, Bounds, ControlLayout, Detail, DetailCounts, DETAIL_ANIMATION_MS,
    DETAIL_DAMPING, DETAIL_RESPONSE, DRAG_THRESHOLD,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragSource {
    Panel,
    Gallery,
}

#[derive(Clone, Debug)]
struct Drag {
    id: String,
    origin: [f32; 2],
    point: [f32; 2],
    source: DragSource,
    active: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct DetailTransition {
    pub kind: Detail,
    pub source: Bounds,
    pub started_ms: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct DetailFrame {
    pub kind: Detail,
    /// Animated glass and clip rectangle. Text stays laid out in full_bounds.
    pub bounds: Bounds,
    pub full_bounds: Bounds,
    pub progress: f32,
    pub content_opacity: f32,
    pub moving: bool,
}

impl DetailTransition {
    pub fn sample(self, time_ms: f64, counts: DetailCounts, reduced: bool) -> DetailFrame {
        let elapsed_ms = (time_ms - self.started_ms).max(0.0);
        let progress = if reduced {
            1.0
        } else {
            crate::motion::spring(
                (elapsed_ms / 1000.0) as f32,
                DETAIL_RESPONSE,
                DETAIL_DAMPING,
            )
            .min(1.0)
        };
        let full_bounds = layout::detail_bounds(self.kind, counts);
        DetailFrame {
            kind: self.kind,
            bounds: self.source.lerp_edges(full_bounds, progress),
            full_bounds,
            progress,
            content_opacity: ((progress - 0.35) / 0.65).clamp(0.0, 1.0),
            moving: !reduced && elapsed_ms < DETAIL_ANIMATION_MS,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ControlEdit {
    saved: Vec<String>,
    preview: Option<Vec<String>>,
    drag: Option<Drag>,
    pub editing: bool,
    pub detail: Option<DetailTransition>,
    save_pending: bool,
}

impl Default for ControlEdit {
    fn default() -> Self {
        Self::new(None)
    }
}

impl ControlEdit {
    pub fn new(saved: Option<&[String]>) -> Self {
        Self {
            saved: layout::saved_ids(saved),
            preview: None,
            drag: None,
            editing: false,
            detail: None,
            save_pending: false,
        }
    }

    /// IDs used for rendering, including an uncommitted insertion preview.
    pub fn ids(&self) -> &[String] {
        self.preview.as_deref().unwrap_or(&self.saved)
    }
    pub fn saved_ids(&self) -> &[String] {
        &self.saved
    }
    pub fn editing(&self) -> bool {
        self.editing
    }
    pub fn layout(&self) -> ControlLayout {
        layout::layout_cc_for(self.ids())
    }

    pub fn start_edit(&mut self) {
        self.cancel_drag();
        self.detail = None;
        self.editing = true;
    }
    pub fn end_edit(&mut self) {
        self.cancel_drag();
        self.editing = false;
    }
    /// Reset transient state when the entire Control Center closes.
    pub fn close(&mut self) {
        self.end_edit();
        self.detail = None;
    }

    pub fn add(&mut self, id: &str) -> bool {
        if layout::find_control(id).is_none() || self.saved.iter().any(|item| item == id) {
            return false;
        }
        self.cancel_drag();
        self.saved.push(id.to_owned());
        self.save_pending = true;
        true
    }
    pub fn remove(&mut self, id: &str) -> bool {
        let Some(index) = self.saved.iter().position(|item| item == id) else {
            return false;
        };
        self.cancel_drag();
        self.saved.remove(index);
        self.save_pending = true;
        true
    }
    /// Gallery click adds an absent control or removes an already checked one.
    pub fn toggle(&mut self, id: &str) -> bool {
        if self.saved.iter().any(|item| item == id) {
            self.remove(id)
        } else {
            self.add(id)
        }
    }
    pub fn restore_defaults(&mut self) -> bool {
        self.cancel_drag();
        self.replace_saved(layout::default_ids())
    }
    fn replace_saved(&mut self, ids: Vec<String>) -> bool {
        if ids == self.saved {
            return false;
        }
        self.saved = ids;
        self.save_pending = true;
        true
    }

    /// Consume after a committed mutation, then store as Settings.control_layout
    /// = Some(ids). Some(empty) deliberately differs from the first-run None.
    pub fn take_saved_layout(&mut self) -> Option<Vec<String>> {
        std::mem::take(&mut self.save_pending).then(|| self.saved.clone())
    }

    /// All pointer coordinates, including gallery-origin presses, are relative
    /// to the panel. The caller captures pointer events until release.
    pub fn press(&mut self, id: &str, point: [f32; 2], source: DragSource) -> bool {
        if !self.editing
            || layout::find_control(id).is_none()
            || (source == DragSource::Panel && !self.saved.iter().any(|item| item == id))
        {
            return false;
        }
        self.cancel_drag();
        self.drag = Some(Drag {
            id: id.to_owned(),
            origin: point,
            point,
            source,
            active: false,
        });
        true
    }

    pub fn is_pressed(&self) -> bool {
        self.drag.is_some()
    }
    pub fn is_dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.active)
    }
    pub fn drag_source(&self) -> Option<DragSource> {
        self.drag.as_ref().map(|drag| drag.source)
    }

    /// Returns true when a dragged piece is currently visible in the panel.
    /// Gallery drags outside the panel clear the preview and can re-enter.
    /// A panel-origin drag remains active even outside, matching WM_CAPTURE.
    pub fn update_drag(&mut self, point: [f32; 2], inside_panel: bool) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        drag.point = point;
        if !drag.active
            && (point[0] - drag.origin[0]).hypot(point[1] - drag.origin[1]) < DRAG_THRESHOLD
        {
            return false;
        }
        drag.active = true;
        if drag.source == DragSource::Gallery && !inside_panel {
            self.preview = None;
            return false;
        }
        self.preview = layout::drag_insertion(&self.saved, &drag.id, point);
        self.preview.is_some()
    }

    pub fn dragged_id(&self) -> Option<&str> {
        self.preview.as_ref()?;
        self.drag
            .as_ref()
            .filter(|drag| drag.active)
            .map(|drag| drag.id.as_str())
    }

    /// The original centers the dragged module on the pointer with no easing;
    /// all other modules immediately take their newly packed slot rectangles.
    pub fn dragged_bounds(&self) -> Option<Bounds> {
        let id = self.dragged_id()?;
        let drag = self.drag.as_ref()?;
        self.layout()
            .slots
            .into_iter()
            .find(|slot| slot.control.id == id)
            .map(|slot| slot.bounds.centered_at(drag.point))
    }

    /// Return whether persisted IDs changed. Gallery clicks toggle; gallery
    /// drags commit only inside. Panel drags commit even when released outside.
    pub fn release(&mut self, inside_panel: bool) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        let preview = self.preview.take();
        if drag.active {
            if drag.source == DragSource::Panel || inside_panel {
                return preview.is_some_and(|ids| self.replace_saved(ids));
            }
            false
        } else if drag.source == DragSource::Gallery {
            self.toggle(&drag.id)
        } else {
            false
        }
    }

    pub fn cancel_drag(&mut self) {
        self.drag = None;
        self.preview = None;
    }

    pub fn open_detail(&mut self, kind: Detail, source: Bounds, time_ms: f64) {
        self.end_edit();
        self.detail = Some(DetailTransition {
            kind,
            source,
            started_ms: time_ms,
        });
    }
    /// Original close_detail is immediate; there is no reverse detail spring.
    pub fn close_detail(&mut self) -> bool {
        self.detail.take().is_some()
    }
    pub fn detail_frame(
        &self,
        time_ms: f64,
        counts: DetailCounts,
        reduced: bool,
    ) -> Option<DetailFrame> {
        self.detail
            .map(|detail| detail.sample(time_ms, counts, reduced))
    }

    /// Consume Esc to exit editing first, then detail. False lets the shell
    /// close the parent panel. Editing/detail are mutually exclusive in the UI.
    pub fn escape(&mut self) -> bool {
        if self.editing {
            self.end_edit();
            true
        } else {
            self.close_detail()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_restoring_and_persisting_empty_never_resurrects_defaults() {
        let mut state = ControlEdit::default();
        for id in layout::default_ids() {
            assert!(state.remove(&id));
        }
        assert!(state.ids().is_empty());
        assert_eq!(state.take_saved_layout(), Some(vec![]));
        assert!(state.take_saved_layout().is_none());
        let mut reloaded = ControlEdit::new(Some(&[]));
        assert!(reloaded.ids().is_empty());
        assert!(reloaded.add("wifi"));
        assert!(!reloaded.add("wifi"));
        assert!(!reloaded.add("not-a-control"));
        assert!(reloaded.restore_defaults());
        assert_eq!(reloaded.ids(), layout::default_ids());
        assert_eq!(reloaded.take_saved_layout(), Some(layout::default_ids()));
    }

    #[test]
    fn reorder_uses_packed_slot_geometry_and_only_persists_on_release() {
        let saved = ["wifi", "bluetooth", "airdrop"].map(str::to_owned);
        let mut state = ControlEdit::new(Some(&saved));
        state.start_edit();
        assert!(state.press("wifi", [78.0, 40.0], DragSource::Panel));
        assert!(!state.update_drag([83.9, 40.0], true));
        assert!(!state.is_dragging());
        assert!(state.update_drag([78.0, 116.0], true));
        assert_eq!(state.ids(), ["bluetooth", "airdrop", "wifi"]);
        assert_eq!(state.saved_ids(), saved);
        assert!(state.take_saved_layout().is_none());
        assert_eq!(state.dragged_bounds().unwrap().center(), [78.0, 116.0]);
        assert!(state.release(false)); // original panel capture commits outside, too
        assert_eq!(
            state.take_saved_layout().unwrap(),
            ["bluetooth", "airdrop", "wifi"]
        );
    }

    #[test]
    fn gallery_drag_can_leave_reenter_cancel_and_click_toggle() {
        let mut state = ControlEdit::new(Some(&[]));
        state.start_edit();
        assert!(state.press("wifi", [-400.0, 80.0], DragSource::Gallery));
        assert!(!state.update_drag([-300.0, 80.0], false));
        assert!(state.update_drag([78.0, 40.0], true));
        assert_eq!(state.ids(), ["wifi"]);
        assert!(!state.update_drag([-10.0, 40.0], false));
        assert!(state.ids().is_empty());
        assert!(!state.release(false));
        assert!(state.saved_ids().is_empty());
        assert!(state.press("wifi", [-400.0, 80.0], DragSource::Gallery));
        assert!(state.update_drag([78.0, 40.0], true));
        assert!(state.release(true));
        assert_eq!(state.saved_ids(), ["wifi"]);
        assert!(state.press("wifi", [-400.0, 80.0], DragSource::Gallery));
        assert!(state.release(false)); // a click toggles the checked gallery item
        assert!(state.saved_ids().is_empty());
    }

    #[test]
    fn detail_matches_original_spring_content_fade_and_escape_priority() {
        let mut state = ControlEdit::default();
        let source = state.layout().slots[2].bounds;
        state.open_detail(Detail::Bluetooth, source, 100.0);
        let first = state
            .detail_frame(100.0, DetailCounts::default(), false)
            .unwrap();
        assert_eq!(first.bounds, source);
        assert_eq!(first.content_opacity, 0.0);
        let half = state
            .detail_frame(200.0, DetailCounts::default(), false)
            .unwrap();
        assert_eq!(
            half.progress,
            crate::motion::spring(0.1, 0.22, 0.92).min(1.0)
        );
        let last = state
            .detail_frame(550.0, DetailCounts::default(), false)
            .unwrap();
        assert_eq!(last.bounds, last.full_bounds);
        assert_eq!(last.content_opacity, 1.0);
        assert!(!last.moving);
        let reduced = state
            .detail_frame(100.0, DetailCounts::default(), true)
            .unwrap();
        assert_eq!(reduced.bounds, reduced.full_bounds);
        assert!(!reduced.moving);
        assert!(state.escape());
        assert!(!state.escape());
        state.start_edit();
        state.press("wifi", [78.0, 40.0], DragSource::Panel);
        state.update_drag([78.0, 200.0], true);
        assert!(state.escape());
        assert!(!state.editing && !state.is_dragging());
        assert_eq!(state.ids(), layout::default_ids());
        assert!(!state.escape());
    }
}
