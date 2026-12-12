//! Platform-neutral Tahoe Spotlight layout and interaction geometry.
//!
//! Ported from `../../shell/src/spotlight.rs::{metricas,layout,panel_h,step}`
//! and its keyboard/wheel handlers. Original repository LICENSE applies.
//! Coordinates are logical pixels. Apps are seven columns in a vertically
//! scrolling list; only the older Sequoia Launchpad uses discrete pages.

pub const APP_WIDTH: f32 = 764.0;
pub const SEARCH_WIDTH: f32 = 640.0;
pub const FIELD_HEIGHT: f32 = 56.0;
pub const CATEGORY_HEIGHT: f32 = 42.0;
pub const LIST_TOP: f32 = FIELD_HEIGHT + 1.0 + CATEGORY_HEIGHT;
pub const MAX_LIST_HEIGHT: f32 = 470.0;
pub const MAX_APPS_LIST_HEIGHT: f32 = MAX_LIST_HEIGHT - CATEGORY_HEIGHT;
pub const PAD: f32 = 12.0;
pub const COLUMNS: usize = 7;
pub const CELL_HEIGHT: f32 = 92.0;
pub const ICON_SIZE: f32 = 77.0;
pub const ROW_HEIGHT: f32 = 36.0;
pub const HEADER_HEIGHT: f32 = 28.0;
pub const CARD_HEIGHT: f32 = 57.0;
pub const EDIT_HOLD_MS: f64 = 550.0;
pub const LIST_ENTER_MS: f64 = 240.0;
pub const HEIGHT_TAU: f32 = 0.045;
pub const SCROLL_TAU: f32 = 0.06;
pub const SELECTION_TAU: f32 = 0.05;
pub const REORDER_TAU: f32 = 0.07;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Bounds {
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GridLayout {
    pub width: f32,
    pub count: usize,
}

impl GridLayout {
    pub fn new(width: f32, count: usize) -> Self {
        Self { width, count }
    }

    /// Cell bounds in scrollable content coordinates (not panel coordinates).
    pub fn cell(&self, index: usize) -> Bounds {
        let width = (self.width - PAD * 2.0) / COLUMNS as f32;
        Bounds {
            x: PAD + (index % COLUMNS) as f32 * width,
            y: 8.0 + (index / COLUMNS) as f32 * CELL_HEIGHT,
            width,
            height: CELL_HEIGHT,
        }
    }

    pub fn icon(&self, index: usize) -> Bounds {
        let cell = self.cell(index);
        Bounds {
            x: cell.x + (cell.width - ICON_SIZE) * 0.5,
            y: cell.y + 1.0,
            width: ICON_SIZE,
            height: ICON_SIZE,
        }
    }

    pub fn label(&self, index: usize) -> Bounds {
        let cell = self.cell(index);
        Bounds {
            x: cell.x + 2.0,
            y: cell.y + 76.0,
            width: cell.width - 4.0,
            height: 18.0,
        }
    }

    pub fn content_height(&self) -> f32 {
        8.0 + self.count.div_ceil(COLUMNS) as f32 * CELL_HEIGHT + 6.0
    }

    pub fn list_height(&self) -> f32 {
        self.content_height().min(MAX_APPS_LIST_HEIGHT)
    }

    pub fn panel_height(&self) -> f32 {
        LIST_TOP + self.list_height()
    }

    pub fn max_scroll(&self) -> f32 {
        (self.content_height() - self.list_height()).max(0.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The original leaves selection unchanged when the destination is missing;
/// e.g. Down from column seven does not jump into a short last row.
pub fn navigate_grid(index: usize, count: usize, direction: Direction) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let index = index.min(count - 1);
    let offset = match direction {
        Direction::Left => -1,
        Direction::Right => 1,
        Direction::Up => -(COLUMNS as isize),
        Direction::Down => COLUMNS as isize,
    };
    Some(
        index
            .checked_add_signed(offset)
            .filter(|&i| i < count)
            .unwrap_or(index),
    )
}

/// Positive notches scroll upward, matching WM_MOUSEWHEEL's sign convention.
pub fn wheel_scroll(scroll: f32, notches: f32, content_height: f32, list_height: f32) -> f32 {
    (scroll - notches * ROW_HEIGHT * 2.0).clamp(0.0, (content_height - list_height).max(0.0))
}

/// Call only when selection changes; calling each frame would fight the wheel.
pub fn reveal_selected(
    mut scroll: f32,
    cell: Bounds,
    list_height: f32,
    content_height: f32,
) -> f32 {
    if cell.bottom() - scroll > list_height - 6.0 {
        scroll = cell.bottom() - list_height + 6.0;
    }
    if cell.y - scroll < 4.0 {
        scroll = (cell.y - 4.0).max(0.0);
    }
    scroll.clamp(0.0, (content_height - list_height).max(0.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultKind {
    Header,
    Card,
    Row,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResultRow {
    pub kind: ResultKind,
    /// Index into the caller's ranked results; headers have no application.
    pub index: Option<usize>,
    pub bounds: Bounds,
}

/// Nonempty Apps searches use a best-match card followed by an Apps heading
/// and up to five ordinary rows (200 after Show More). There is no grid here.
#[derive(Clone, Debug)]
pub struct SearchLayout {
    pub rows: Vec<ResultRow>,
    pub list_top: f32,
    pub content_height: f32,
    pub has_more: bool,
}

impl SearchLayout {
    /// `best_match` means the first ranked result meets upstream's score >= 50
    /// threshold. Apps searches retain category chips; normal searches do not.
    pub fn apps(
        width: f32,
        count: usize,
        best_match: bool,
        expanded: bool,
        has_categories: bool,
    ) -> Self {
        let mut rows = Vec::new();
        let mut y = 8.0;
        let mut push = |kind, index, height| {
            rows.push(ResultRow {
                kind,
                index,
                bounds: Bounds {
                    x: PAD,
                    y,
                    width: width - PAD * 2.0,
                    height,
                },
            });
            y += height + if kind == ResultKind::Card { 4.0 } else { 0.0 };
        };
        let start = usize::from(best_match && count > 0);
        if start != 0 {
            push(ResultKind::Card, Some(0), CARD_HEIGHT);
        }
        let shown = (count - start).min(if expanded { 200 } else { 5 });
        if shown > 0 {
            push(ResultKind::Header, None, HEADER_HEIGHT);
            for index in start..start + shown {
                push(ResultKind::Row, Some(index), ROW_HEIGHT);
            }
        }
        Self {
            rows,
            list_top: FIELD_HEIGHT + 1.0 + if has_categories { CATEGORY_HEIGHT } else { 0.0 },
            content_height: y + 6.0,
            has_more: count - start > shown,
        }
    }

    pub fn list_height(&self) -> f32 {
        self.content_height
            .min(MAX_LIST_HEIGHT - (self.list_top - FIELD_HEIGHT - 1.0))
    }

    pub fn panel_height(&self) -> f32 {
        if self.rows.is_empty() && self.list_top < LIST_TOP {
            FIELD_HEIGHT
        } else {
            self.list_top + self.list_height()
        }
    }
}

/// Exact exponential step and 0.25 pt snap from upstream `step`. Seconds, with
/// the original 50 ms stall clamp. Returns whether another frame is required.
pub fn approach(value: &mut f32, target: f32, dt_seconds: f32, tau: f32) -> bool {
    let difference = target - *value;
    if difference.abs() < 0.25 {
        *value = target;
        false
    } else {
        *value += difference * (1.0 - (-dt_seconds.clamp(0.0, 0.05) / tau).exp());
        true
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LayoutMotion {
    pub height: f32,
    pub scroll: f32,
}

impl LayoutMotion {
    pub fn new(height: f32) -> Self {
        Self {
            height,
            scroll: 0.0,
        }
    }

    pub fn step(
        &mut self,
        target_height: f32,
        target_scroll: f32,
        dt_seconds: f32,
        reduce_motion: bool,
    ) -> bool {
        if reduce_motion {
            self.height = target_height;
            self.scroll = target_scroll;
            return false;
        }
        let height = approach(&mut self.height, target_height, dt_seconds, HEIGHT_TAU);
        let scroll = approach(&mut self.scroll, target_scroll, dt_seconds, SCROLL_TAU);
        height || scroll
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.0001, "{a} != {b}");
    }

    #[test]
    fn original_grid_measures_and_scroll_viewport() {
        let grid = GridLayout::new(APP_WIDTH, 35);
        near(grid.cell(0).x, 12.0);
        near(grid.cell(6).x + grid.cell(6).width, 752.0);
        near(grid.cell(7).y, 100.0);
        near(grid.icon(0).width, 77.0);
        near(grid.icon(0).y, 9.0);
        near(grid.label(0).y, 84.0);
        near(grid.content_height(), 474.0);
        near(grid.list_height(), 428.0);
        near(grid.panel_height(), 527.0);
        near(grid.max_scroll(), 46.0);
        near(GridLayout::new(APP_WIDTH, 7).panel_height(), 205.0);
    }

    #[test]
    fn grid_navigation_keeps_column_and_stops_at_incomplete_row() {
        assert_eq!(navigate_grid(0, 0, Direction::Down), None);
        assert_eq!(navigate_grid(2, 10, Direction::Down), Some(9));
        assert_eq!(navigate_grid(3, 10, Direction::Down), Some(3));
        assert_eq!(navigate_grid(9, 10, Direction::Up), Some(2));
        assert_eq!(navigate_grid(0, 10, Direction::Left), Some(0));
        assert_eq!(navigate_grid(6, 10, Direction::Right), Some(7));
    }

    #[test]
    fn wheel_and_keyboard_reveal_reach_final_row_without_pagination() {
        let grid = GridLayout::new(APP_WIDTH, 70);
        near(
            wheel_scroll(0.0, -1.0, grid.content_height(), grid.list_height()),
            72.0,
        );
        let bottom = reveal_selected(
            0.0,
            grid.cell(69),
            grid.list_height(),
            grid.content_height(),
        );
        near(bottom, grid.max_scroll());
        near(
            reveal_selected(
                bottom,
                grid.cell(0),
                grid.list_height(),
                grid.content_height(),
            ),
            4.0,
        );
        near(
            wheel_scroll(bottom, -100.0, grid.content_height(), grid.list_height()),
            bottom,
        );
    }

    #[test]
    fn nonempty_search_uses_card_heading_and_rows_with_original_limits() {
        let search = SearchLayout::apps(APP_WIDTH, 10, true, false, true);
        assert_eq!(search.rows.len(), 7); // card, heading, five rows
        assert_eq!(search.rows[0].kind, ResultKind::Card);
        near(search.rows[0].bounds.y, 8.0);
        near(search.rows[1].bounds.y, 69.0); // 57 card + 4 gap
        near(search.rows[2].bounds.y, 97.0);
        near(search.content_height, 283.0);
        near(search.panel_height(), 382.0);
        assert!(search.has_more);
        let expanded = SearchLayout::apps(APP_WIDTH, 10, true, true, true);
        assert_eq!(expanded.rows.last().unwrap().index, Some(9));
        assert!(!expanded.has_more);
        near(
            SearchLayout::apps(SEARCH_WIDTH, 0, false, false, false).panel_height(),
            FIELD_HEIGHT,
        );
    }

    #[test]
    fn layout_animation_matches_elapsed_time_and_reverses_without_a_reset() {
        for hz in [30, 60, 144] {
            let mut motion = LayoutMotion::new(FIELD_HEIGHT);
            for _ in 0..hz / 6 {
                motion.step(527.0, 400.0, 1.0 / hz as f32, false);
            }
            near(
                motion.height,
                527.0 - (527.0 - FIELD_HEIGHT) * (-1.0f32 / 6.0 / HEIGHT_TAU).exp(),
            );
            near(
                motion.scroll,
                400.0 * (1.0 - (-1.0f32 / 6.0 / SCROLL_TAU).exp()),
            );
            let before = motion.height;
            motion.step(FIELD_HEIGHT, 0.0, 0.001, false);
            assert!(motion.height < before && motion.height > FIELD_HEIGHT);
            for _ in 0..hz {
                motion.step(FIELD_HEIGHT, 0.0, 1.0 / hz as f32, false);
            }
            near(motion.height, FIELD_HEIGHT);
            near(motion.scroll, 0.0);
        }
    }
}
