//! Finder's four content views. Geometry is from apps/finder/src/base.rs and cover.rs.
//! File enumeration lives in finder_model; opening and renaming are parent actions.
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};
use wacos_linux_preview::finder_model::{Browser, Entry, SelectionMode, SortKey, ViewMode};

pub(super) struct ContentStyle {
    pub dark: bool,
    pub active: bool,
    pub accent: Color32,
    pub icon_size: f32,
    pub list_large: bool,
    /// Finder colors().content after theme/wallpaper tint; the fixed list
    /// header is filled with this same color (cover.rs::draw_list_header).
    pub background: Option<Color32>,
}
impl Default for ContentStyle {
    fn default() -> Self {
        Self {
            dark: false,
            active: true,
            accent: Color32::from_rgb(0, 122, 255),
            icon_size: 64.0,
            list_large: true,
            background: None,
        }
    }
}
#[derive(Default)]
pub(super) struct ContentResult {
    pub actions: Vec<ContentAction>,
    pub context: Option<ContextRequest>,
    context_hit: Option<(Pos2, Option<usize>, String)>,
}
/// Snapshot after source right-click selection rules have been applied. A
/// column request always names the now-active browser location, so mutations
/// cannot accidentally use the previously active column's directory.
#[derive(Clone, Debug)]
pub(super) struct ContextRequest {
    pub position: Pos2,
    pub location: String,
    pub selection: Vec<Entry>,
}
pub(super) enum ContentAction {
    Activate(String),
    OpenTab(String),
    Preview(String),
    Rename(String),
}

struct Palette {
    text: Color32,
    secondary: Color32,
    line: Color32,
    inactive: Color32,
    icon_selection: Color32,
    stripe: Color32,
    background: Color32,
}
impl Palette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                text: Color32::from_rgb(245, 245, 247),
                secondary: Color32::from_white_alpha(128),
                line: Color32::from_white_alpha(26),
                inactive: Color32::from_white_alpha(56),
                icon_selection: Color32::from_white_alpha(31),
                stripe: Color32::from_white_alpha(9),
                background: Color32::from_rgb(30, 30, 32),
            }
        } else {
            Self {
                text: Color32::from_rgb(28, 28, 31),
                secondary: Color32::from_black_alpha(128),
                line: Color32::from_black_alpha(23),
                inactive: Color32::from_black_alpha(36),
                icon_selection: Color32::from_black_alpha(23),
                stripe: Color32::from_black_alpha(8),
                background: Color32::WHITE,
            }
        }
    }
}
#[derive(Default)]
struct Scroll {
    value: f32,
    target: f32,
}
impl Scroll {
    fn clamp(&mut self, max: f32) {
        self.target = self.target.clamp(0.0, max.max(0.0));
        self.value = self.value.clamp(0.0, max.max(0.0));
    }
    fn advance(&mut self, dt: f32) -> bool {
        let delta = self.target - self.value;
        if delta.abs() < 0.5 {
            self.value = self.target;
            false
        } else {
            self.value += delta * (1.0 - 0.72_f32.powf(dt.clamp(0.0, 0.05) * 64.0));
            true
        }
    }
}
struct Band {
    origin: Pos2,
    base: BTreeSet<String>,
    toggle: bool,
    extend: bool,
}
struct Hit {
    index: usize,
    regions: Vec<Rect>,
}
enum Intent {
    Select(usize, SelectionMode),
    Column(usize, usize, SelectionMode),
    ActivateColumn(usize),
    Sort(SortKey, bool),
}

/// egui counts double/triple clicks globally, even across unrelated widgets.
/// Finder pairs consecutive primary clicks on the same file and screen point.
struct PrimaryClick {
    uri: String,
    location: String,
    tab_id: u64,
    position: Pos2,
    time: f64,
}

pub(super) struct FinderContent {
    location: String,
    tab_id: u64,
    view: Option<ViewMode>,
    scroll: Scroll,
    columns_scroll: HashMap<String, Scroll>,
    column_width: f32,
    gallery_x: f32,
    previous_time: f64,
    focused: bool,
    band: Option<Band>,
    typed: String,
    typed_at: f64,
    thumbnails: Thumbnails,
    rename_rects: HashMap<String, Rect>,
    source_rects: HashMap<String, Rect>,
    input_rect: Rect,
    reveal: Option<String>,
    context_columns: Vec<(usize, Rect)>,
    primary_click: Option<PrimaryClick>,
    primary_frame: Option<u64>,
}
impl Default for FinderContent {
    fn default() -> Self {
        Self {
            location: String::new(),
            tab_id: 0,
            view: None,
            scroll: Scroll::default(),
            columns_scroll: HashMap::new(),
            column_width: 230.0,
            gallery_x: 0.0,
            previous_time: 0.0,
            focused: false,
            band: None,
            typed: String::new(),
            typed_at: 0.0,
            thumbnails: Thumbnails::new(),
            rename_rects: HashMap::new(),
            source_rects: HashMap::new(),
            input_rect: Rect::NOTHING,
            reveal: None,
            context_columns: Vec::new(),
            primary_click: None,
            primary_frame: None,
        }
    }
}
impl FinderContent {
    pub(super) fn rename_rect(&self, uri: &str) -> Option<Rect> {
        self.rename_rects
            .get(uri)
            .copied()
            .filter(|rect| self.input_rect.contains_rect(*rect))
    }
    /// Reveal an externally selected file or a just-created folder before
    /// placing the original inline rename editor over its actual label.
    pub(super) fn reveal(&mut self, uri: &str) {
        self.reveal = Some(uri.to_owned());
        self.focused = true;
    }
    pub(super) fn source_rect(&self, uri: &str) -> Option<Rect> {
        self.source_rects
            .get(uri)
            .copied()
            .filter(|rect| rect.intersects(self.input_rect))
            .map(|rect| rect.intersect(self.input_rect))
    }
    /// `rect` includes the fixed list header (28 DIP). Paint can extend under
    /// chrome for the original scene blur, but input remains inside the body.
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        browser: &mut Browser,
        style: ContentStyle,
        scene: Option<super::settings_content::ContentScene>,
    ) -> ContentResult {
        let mut result = ContentResult::default();
        self.rename_rects.clear();
        self.source_rects.clear();
        self.context_columns.clear();
        self.thumbnails.poll(ui.ctx());
        let tab = browser.current();
        if !ui.is_enabled()
            || ui.input(|i| {
                !i.focused
                    || i.pointer.secondary_pressed()
                    || i.pointer.button_pressed(egui::PointerButton::Middle)
                    || i.events
                        .iter()
                        .any(|event| matches!(event, egui::Event::Key { pressed: true, .. }))
            })
        {
            self.primary_click = None;
        }
        if self.location != tab.location || self.tab_id != tab.id || self.view != Some(tab.view) {
            // Selecting a child/ancestor column makes that clicked column
            // current. Preserve only this intentional scope transition.
            if self.tab_id != tab.id
                || self.view != Some(tab.view)
                || self
                    .primary_click
                    .as_ref()
                    .is_none_or(|click| click.location != tab.location)
            {
                self.primary_click = None;
            }
            // A view change in this tab resets the offset; returning to another
            // tab must restore that tab's scroll even when its view differs.
            let changed_view = self.tab_id == tab.id && self.view != Some(tab.view);
            self.location = tab.location.clone();
            self.tab_id = tab.id;
            self.view = Some(tab.view);
            let offset = if changed_view { 0.0 } else { tab.scroll };
            self.scroll = Scroll {
                value: offset,
                target: offset,
            };
            self.gallery_x = 0.0;
            self.band = None;
        }
        let now = ui.input(|i| i.time);
        let dt = (now - self.previous_time) as f32;
        self.previous_time = now;
        let mut palette = Palette::new(style.dark);
        if let Some(background) = style.background {
            palette.background = background;
        }
        let body = if tab.view == ViewMode::List {
            Rect::from_min_max(rect.min + vec2(0.0, 28.0), rect.max)
        } else {
            rect
        };
        let old_clip = ui.clip_rect();
        let paint_clip = scene
            .as_ref()
            .map_or(body, |s| s.paint_rect)
            .intersect(old_clip);
        let input_clip = body.intersect(old_clip);
        self.input_rect = input_clip;
        let icon_size = style.icon_size.clamp(32.0, 160.0);
        let pitch = (icon_size + 38.0).max(96.0);
        let grid_columns = ((body.width() - 31.0) / pitch).floor().max(1.0) as usize;
        let row_height = if style.list_large { 36.0 } else { 24.0 };
        let doc_height = match tab.view {
            ViewMode::Icons => {
                tab.entries.len().div_ceil(grid_columns) as f32 * (icon_size + 56.5) + 40.0
            }
            ViewMode::List => tab.entries.len() as f32 * row_height,
            ViewMode::Columns => tab.entries.len() as f32 * 24.0 + 8.0,
            ViewMode::Gallery => body.height(),
        };
        let max_scroll = (doc_height - body.height()).max(0.0);
        if let Some(uri) = self.reveal.take() {
            if let Some(index) = tab.entries.iter().position(|entry| entry.uri == uri) {
                self.reveal_index(
                    tab.view,
                    &tab.location,
                    index,
                    grid_columns,
                    icon_size,
                    row_height,
                    body,
                );
            }
        }
        let mut intents = Vec::new();
        if ui.is_enabled() && ui.rect_contains_pointer(input_clip) {
            let (wheel, notched) = wheel(
                ui,
                if tab.view == ViewMode::Gallery {
                    80.0
                } else {
                    90.0
                },
                body.height(),
            );
            match tab.view {
                ViewMode::Gallery => {
                    self.gallery_x = (self.gallery_x - wheel).clamp(
                        0.0,
                        (tab.entries.len() as f32 * 78.0 + 32.0 - body.width()).max(0.0),
                    );
                }
                ViewMode::Columns => {}
                _ => {
                    self.scroll.target = (self.scroll.target - wheel).clamp(0.0, max_scroll);
                    if !notched {
                        self.scroll.value = self.scroll.target;
                    }
                }
            }
        }
        if ui.is_enabled() && self.band.is_some() && ui.input(|i| i.pointer.primary_down()) {
            if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
                let edge = if pointer.y < body.top() {
                    pointer.y - body.top()
                } else if pointer.y > body.bottom() {
                    pointer.y - body.bottom()
                } else {
                    0.0
                };
                if edge != 0.0 {
                    self.scroll.target += edge.clamp(-80.0, 80.0) * dt.clamp(0.0, 0.05) * 8.0;
                    ui.ctx().request_repaint();
                }
            }
        }
        self.scroll.clamp(max_scroll);
        if self.scroll.advance(dt) {
            ui.ctx().request_repaint();
        }
        if let Some(s) = scene.as_ref() {
            ui.painter().add(s.begin.clone());
        }
        ui.set_clip_rect(paint_clip);
        let mut hits = Vec::new();
        match tab.view {
            ViewMode::Icons => {
                for (index, entry) in tab.entries.iter().enumerate() {
                    let x = body.left() + 15.5 + (index % grid_columns) as f32 * pitch;
                    let y = body.top() + 20.0 + (index / grid_columns) as f32 * (icon_size + 56.5)
                        - self.scroll.value;
                    let icon = Rect::from_min_size(
                        pos2(x + (pitch - icon_size) * 0.5, y + 4.0),
                        vec2(icon_size, icon_size),
                    );
                    let label = Rect::from_center_size(
                        pos2(x + pitch * 0.5, y + 4.0 + icon_size + 6.0 + 16.0),
                        vec2((icon_size + 34.0).max(98.0), 32.0),
                    );
                    self.rename_rects.insert(
                        entry.uri.clone(),
                        Rect::from_min_size(
                            pos2(
                                label.center().x - (pitch + 30.0).min(220.0) * 0.5,
                                label.top() - 2.0,
                            ),
                            vec2((pitch + 30.0).min(220.0), 20.0),
                        ),
                    );
                    let selected = tab.selection.contains(&entry.uri);
                    let text_color = if selected && style.active {
                        Color32::WHITE
                    } else {
                        palette.text
                    };
                    let galley = label_galley(
                        ui,
                        &entry.display_name,
                        12.0,
                        text_color,
                        label.width(),
                        2,
                        Align::Center,
                    );
                    let text_rect = Rect::from_min_size(
                        pos2(label.center().x - galley.size().x * 0.5, label.top()),
                        galley.size(),
                    );
                    let regions = vec![icon.expand(4.0), text_rect.expand2(vec2(4.0, 1.0))];
                    hits.push(Hit {
                        index,
                        regions: regions.clone(),
                    });
                    if icon.union(label).intersects(paint_clip) {
                        if selected {
                            ui.painter()
                                .rect_filled(icon.expand(5.0), 7.0, palette.icon_selection);
                            ui.painter().rect_filled(
                                text_rect.expand2(vec2(4.0, 1.0)),
                                4.0,
                                if style.active {
                                    style.accent
                                } else {
                                    palette.inactive
                                },
                            );
                        }
                        self.source_rects.insert(entry.uri.clone(), icon);
                        self.icon(ui, entry, icon, true);
                        ui.painter().galley(
                            pos2(label.center().x, label.top()),
                            galley,
                            text_color,
                        );
                        self.item_input(
                            ui,
                            input_clip,
                            entry,
                            &tab.location,
                            index,
                            &regions,
                            None,
                            &mut intents,
                            &mut result,
                        );
                    }
                }
            }
            ViewMode::List => {
                let layout = ListColumns::new(body);
                // Alternating stripes continue to the bottom, including empty rows.
                let first = ((paint_clip.top() - body.top() + self.scroll.value) / row_height)
                    .floor()
                    .max(0.0) as usize;
                let last = ((paint_clip.bottom() - body.top() + self.scroll.value) / row_height)
                    .ceil()
                    .max(0.0) as usize;
                for index in first..last {
                    let row = Rect::from_min_size(
                        pos2(
                            body.left(),
                            body.top() + index as f32 * row_height - self.scroll.value,
                        ),
                        vec2(body.width(), row_height),
                    );
                    if index % 2 == 1 {
                        ui.painter().rect_filled(row, 0.0, palette.stripe);
                    }
                    if let Some(entry) = tab.entries.get(index) {
                        let selected = tab.selection.contains(&entry.uri);
                        let color = if selected && style.active {
                            Color32::WHITE
                        } else {
                            palette.text
                        };
                        if selected {
                            ui.painter().rect_filled(
                                row.shrink2(vec2(8.0, 0.0)),
                                5.0,
                                if style.active {
                                    style.accent
                                } else {
                                    palette.inactive
                                },
                            );
                        }
                        let size = if style.list_large { 32.0 } else { 16.0 };
                        let icon = Rect::from_min_size(
                            pos2(layout.name.0, row.center().y - size * 0.5),
                            vec2(size, size),
                        );
                        self.source_rects.insert(entry.uri.clone(), icon);
                        self.icon(ui, entry, icon, false);
                        let label_left = icon.right() + 8.0;
                        self.rename_rects.insert(
                            entry.uri.clone(),
                            Rect::from_min_max(
                                pos2(label_left - 4.0, row.top() + 3.0),
                                pos2(layout.name.1.min(label_left + 320.0), row.bottom() - 3.0),
                            ),
                        );
                        text(
                            ui,
                            Rect::from_min_max(
                                pos2(icon.right() + 8.0, row.top()),
                                pos2(layout.name.1, row.bottom()),
                            ),
                            &entry.display_name,
                            13.0,
                            color,
                            Align2::LEFT_CENTER,
                            1,
                        );
                        let secondary = if selected && style.active {
                            Color32::WHITE
                        } else {
                            palette.secondary
                        };
                        if let Some((l, r)) = layout.size {
                            text(
                                ui,
                                Rect::from_min_max(pos2(l, row.top()), pos2(r, row.bottom())),
                                &entry_size(entry),
                                13.0,
                                secondary,
                                Align2::RIGHT_CENTER,
                                1,
                            );
                        }
                        if let Some((l, r)) = layout.kind {
                            text(
                                ui,
                                Rect::from_min_max(pos2(l, row.top()), pos2(r - 8.0, row.bottom())),
                                &entry_kind(entry),
                                13.0,
                                secondary,
                                Align2::LEFT_CENTER,
                                1,
                            );
                        }
                        if let Some((l, r)) = layout.modified {
                            text(
                                ui,
                                Rect::from_min_max(pos2(l, row.top()), pos2(r - 8.0, row.bottom())),
                                &modified(entry),
                                13.0,
                                secondary,
                                Align2::LEFT_CENTER,
                                1,
                            );
                        }
                        self.item_input(
                            ui,
                            input_clip,
                            entry,
                            &tab.location,
                            index,
                            &[row],
                            None,
                            &mut intents,
                            &mut result,
                        );
                    }
                }
                hits.extend(tab.entries.iter().enumerate().map(|(index, _)| Hit {
                    index,
                    regions: vec![Rect::from_min_size(
                        pos2(
                            body.left(),
                            body.top() + index as f32 * row_height - self.scroll.value,
                        ),
                        vec2(body.width(), row_height),
                    )],
                }));
            }
            ViewMode::Columns => {
                let selected = tab.entries.iter().find(|e| tab.selection.contains(&e.uri));
                let extra = if tab.selection.len() == 1 {
                    if selected.is_some_and(|e| e.is_dir) {
                        self.column_width
                    } else {
                        280.0
                    }
                } else {
                    0.0
                };
                let offset = (((tab.columns.len() + 1) as f32 * self.column_width + extra)
                    - body.width())
                .max(0.0);
                for (column_index, column) in tab.columns.iter().enumerate() {
                    let column_rect = Rect::from_min_size(
                        pos2(
                            body.left() + column_index as f32 * self.column_width - offset,
                            body.top(),
                        ),
                        vec2(self.column_width, body.height()),
                    );
                    self.column(
                        ui,
                        column_rect,
                        input_clip,
                        paint_clip,
                        &column.location,
                        &column.entries,
                        &column.selected.iter().cloned().collect(),
                        false,
                        column_index,
                        &style,
                        &palette,
                        dt,
                        &mut intents,
                        &mut result,
                    );
                }
                let current = Rect::from_min_size(
                    pos2(
                        body.left() + tab.columns.len() as f32 * self.column_width - offset,
                        body.top(),
                    ),
                    vec2(self.column_width, body.height()),
                );
                self.column(
                    ui,
                    current,
                    input_clip,
                    paint_clip,
                    &tab.location,
                    &tab.entries,
                    &tab.selection,
                    true,
                    tab.columns.len(),
                    &style,
                    &palette,
                    dt,
                    &mut intents,
                    &mut result,
                );
                let right = Rect::from_min_size(
                    pos2(current.right(), body.top()),
                    vec2(extra, body.height()),
                );
                if tab.selection.len() == 1 {
                    if let Some(entry) = selected {
                        if entry.is_dir {
                            if let Some(child) = tab.child.as_ref() {
                                if ui.is_enabled()
                                    && !child.loading
                                    && !child.entries.is_empty()
                                    && ui.rect_contains_pointer(right.intersect(input_clip))
                                    && wheel(ui, 90.0, right.height()).0 != 0.0
                                {
                                    intents.push(Intent::ActivateColumn(tab.columns.len() + 1));
                                }
                                self.column(
                                    ui,
                                    right,
                                    input_clip,
                                    paint_clip,
                                    &child.location,
                                    &child.entries,
                                    &BTreeSet::new(),
                                    false,
                                    tab.columns.len() + 1,
                                    &style,
                                    &palette,
                                    dt,
                                    &mut intents,
                                    &mut result,
                                );
                                if let Some(error) = child.error.as_ref() {
                                    text(
                                        ui,
                                        right.shrink(16.0),
                                        error,
                                        12.0,
                                        palette.secondary,
                                        Align2::CENTER_CENTER,
                                        5,
                                    );
                                } else if child.loading {
                                    text(
                                        ui,
                                        right.shrink(16.0),
                                        "正在读取…",
                                        12.0,
                                        palette.secondary,
                                        Align2::CENTER_CENTER,
                                        1,
                                    );
                                }
                            }
                        } else {
                            self.preview(ui, entry, right, &palette, false);
                        }
                    }
                }
                ui.set_clip_rect(paint_clip);
            }
            ViewMode::Gallery => {
                let selected = tab
                    .focus
                    .as_ref()
                    .and_then(|uri| tab.entries.iter().find(|e| &e.uri == uri))
                    .or_else(|| tab.entries.first());
                let strip = Rect::from_min_max(pos2(body.left(), body.bottom() - 108.0), body.max);
                if let Some(entry) = selected {
                    self.rename_rects.insert(
                        entry.uri.clone(),
                        Rect::from_center_size(
                            pos2(
                                body.center().x,
                                (strip.top() - 64.0).max(body.top() + 60.0) + 20.0,
                            ),
                            vec2(320.0, 20.0),
                        ),
                    );
                    self.preview(
                        ui,
                        entry,
                        Rect::from_min_max(body.min, pos2(body.right(), strip.top())),
                        &palette,
                        true,
                    );
                }
                for (index, entry) in tab.entries.iter().enumerate() {
                    let cell = Rect::from_min_size(
                        pos2(
                            body.left() + 16.0 + index as f32 * 78.0 - self.gallery_x,
                            strip.top() + 12.0,
                        ),
                        vec2(78.0, 76.0),
                    );
                    let icon = Rect::from_min_size(cell.min + vec2(7.0, 6.0), vec2(64.0, 64.0));
                    if !cell.intersects(paint_clip) {
                        continue;
                    }
                    if tab.selection.contains(&entry.uri) {
                        ui.painter().rect_stroke(
                            icon.expand(4.0),
                            7.0,
                            Stroke::new(
                                2.5,
                                if style.active {
                                    style.accent
                                } else {
                                    palette.inactive
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                    }
                    self.source_rects.insert(entry.uri.clone(), icon);
                    self.icon(ui, entry, icon, false);
                    self.item_input(
                        ui,
                        input_clip,
                        entry,
                        &tab.location,
                        index,
                        &[cell],
                        None,
                        &mut intents,
                        &mut result,
                    );
                }
            }
        }
        ui.set_clip_rect(old_clip);
        if let Some(s) = scene {
            ui.painter().add(s.end);
        }
        if tab.view == ViewMode::List {
            self.list_header(ui, rect, &palette, tab.sort, tab.ascending, &mut intents);
        }
        if matches!(tab.view, ViewMode::Icons | ViewMode::List) {
            self.scrollbar(ui, body, doc_height, &palette);
            if let Some(selection) =
                self.selection_band(ui, input_clip, &hits, &tab.selection, &tab.entries)
            {
                browser.set_selection(selection);
            }
        }
        // Immutable model borrow ends before selection/navigation requests.
        for intent in intents {
            match intent {
                Intent::Select(i, mode) => browser.select(i, mode),
                Intent::Column(c, i, mode) => {
                    browser.select_column(c, i, mode);
                }
                Intent::Sort(key, ascending) => browser.set_sort(key, ascending),
                Intent::ActivateColumn(column) => {
                    browser.activate_column(column);
                }
            }
        }
        self.context_input(ui, input_clip, browser, &mut result);
        if result.context.is_some()
            || (ui.input(|i| i.pointer.primary_released())
                && self.primary_frame != Some(ui.ctx().cumulative_frame_nr()))
        {
            // Blank clicks, drags, toolbar clicks, and context menus break
            // the pair; revisiting the same URI must not revive an old click.
            self.primary_click = None;
        }
        if ui.is_enabled() && ui.input(|i| i.pointer.any_pressed()) {
            self.focused = ui.input(|i| {
                i.pointer
                    .interact_pos()
                    .is_some_and(|p| input_clip.contains(p))
            });
        }
        if result.context.is_none() {
            self.keyboard(
                ui,
                body,
                browser,
                grid_columns,
                icon_size,
                row_height,
                &mut result,
            );
        }
        let tab = browser.current();
        if tab.entries.is_empty() {
            let message = if tab.loading {
                "正在读取…".to_owned()
            } else if let Some(error) = tab.error.as_ref() {
                error.clone()
            } else if !tab.query.is_empty() {
                "没有符合条件的项目".into()
            } else {
                "此文件夹为空".into()
            };
            text(
                ui,
                body.shrink(20.0),
                &message,
                13.0,
                palette.secondary,
                Align2::CENTER_CENTER,
                5,
            );
        }
        if matches!(browser.current().view, ViewMode::Icons | ViewMode::List) {
            browser.set_scroll(self.scroll.value);
        }
        result
    }

    fn context_input(
        &mut self,
        ui: &egui::Ui,
        input: Rect,
        browser: &mut Browser,
        result: &mut ContentResult,
    ) {
        if !ui.is_enabled() {
            result.context_hit = None;
            return;
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let pointer_request =
            ui.rect_contains_pointer(input) && ui.input(|i| i.pointer.secondary_clicked());
        let keyboard = !ui.ctx().wants_keyboard_input()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
        if !pointer_request && !keyboard {
            return;
        }
        let position;
        if pointer_request {
            let Some(point) = pointer.filter(|point| input.contains(*point)) else {
                return;
            };
            position = point;
            if let Some((_, hit_column, uri)) = result.context_hit.take() {
                let column = hit_column.or_else(|| {
                    self.context_columns
                        .iter()
                        .find(|(_, rect)| rect.contains(point))
                        .map(|(index, _)| *index)
                });
                if let Some(index) = column {
                    if !browser.activate_column(index) {
                        return;
                    }
                }
                let Some(index) = browser
                    .current()
                    .entries
                    .iter()
                    .position(|entry| entry.uri == uri)
                else {
                    return;
                };
                if browser.current().selection.contains(&uri) {
                    browser.focus_selected(index);
                } else {
                    browser.select(index, SelectionMode::Replace);
                }
            } else {
                let column = self
                    .context_columns
                    .iter()
                    .find(|(_, rect)| rect.contains(point))
                    .map(|(index, _)| *index);
                if let Some(index) = column {
                    if !browser.activate_column(index) {
                        return;
                    }
                }
                browser.clear_selection();
            }
        } else {
            position = browser
                .current()
                .focus
                .as_ref()
                .and_then(|uri| self.source_rect(uri))
                .map_or(input.min + vec2(40.0, 20.0), |rect| {
                    pos2(rect.right(), rect.top() + 20.0)
                });
        }
        self.focused = true;
        self.band = None;
        result.context = Some(ContextRequest {
            position,
            location: browser.current().location.clone(),
            selection: browser.current().selected_entries().cloned().collect(),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn item_input(
        &mut self,
        ui: &mut egui::Ui,
        input: Rect,
        entry: &Entry,
        location: &str,
        index: usize,
        regions: &[Rect],
        column: Option<usize>,
        intents: &mut Vec<Intent>,
        result: &mut ContentResult,
    ) {
        let hit = regions
            .iter()
            .copied()
            .reduce(Rect::union)
            .unwrap_or(Rect::NOTHING)
            .intersect(input);
        if !hit.is_positive() {
            return;
        }
        let old = ui.clip_rect();
        ui.set_clip_rect(input);
        let response = ui.interact(
            hit,
            ui.id().with(("finder-entry", column, &entry.uri)),
            Sense::click(),
        );
        ui.set_clip_rect(old);
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let in_shape =
            pointer.is_some_and(|p| input.contains(p) && regions.iter().any(|r| r.contains(p)));
        // A context menu can be dismissed and the content re-enabled in this
        // very frame. egui's previous disabled widget cannot own that release;
        // native Finder hit-tests the current clipped file geometry instead.
        // context_input still enforces the active UI layer before opening it.
        if ui.is_enabled() && in_shape && ui.input(|input| input.pointer.secondary_clicked()) {
            result.context_hit = pointer.map(|point| (point, column, entry.uri.clone()));
        }
        let frame = ui.ctx().cumulative_frame_nr();
        if ui.is_enabled() && in_shape && response.clicked() && self.primary_frame != Some(frame) {
            self.primary_frame = Some(frame);
            self.focused = true;
            let (now, modifiers) = ui.input(|i| (i.time, i.modifiers));
            let (delay, distance) = ui.ctx().options(|o| {
                (
                    o.input_options.max_double_click_delay,
                    o.input_options.max_click_dist,
                )
            });
            let position = pointer.unwrap();
            let paired = self.primary_click.as_ref().is_some_and(|click| {
                click.tab_id == self.tab_id
                    && click.location == location
                    && click.uri == entry.uri
                    && (0.0..=delay).contains(&(now - click.time))
                    && click.position.distance(position) <= distance
            });
            self.primary_click = if paired {
                None
            } else {
                Some(PrimaryClick {
                    uri: entry.uri.clone(),
                    location: location.to_owned(),
                    tab_id: self.tab_id,
                    position,
                    time: now,
                })
            };
            let ctrl = modifiers.ctrl || modifiers.command;
            // WM_LBUTTONDBLCLK replaces the second ordinary down. Do not
            // toggle selection twice. Shift-only retains range selection.
            if paired && (!modifiers.shift || ctrl) {
                result.actions.push(if ctrl && entry.is_dir {
                    ContentAction::OpenTab(entry.uri.clone())
                } else {
                    ContentAction::Activate(entry.uri.clone())
                });
                return;
            }
            let mode = if ctrl {
                SelectionMode::Toggle
            } else if modifiers.shift {
                SelectionMode::Extend
            } else {
                SelectionMode::Replace
            };
            if let Some(c) = column {
                intents.push(Intent::Column(c, index, mode));
            } else {
                intents.push(Intent::Select(index, mode));
            }
        }
        if response.hovered() {
            response.on_hover_text(&entry.display_name);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn column(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        input: Rect,
        paint: Rect,
        location: &str,
        entries: &[Entry],
        selected: &BTreeSet<String>,
        active: bool,
        column: usize,
        style: &ContentStyle,
        palette: &Palette,
        dt: f32,
        intents: &mut Vec<Intent>,
        result: &mut ContentResult,
    ) {
        let clip = rect.intersect(paint);
        if !clip.is_positive() {
            return;
        }
        self.context_columns.push((column, rect.intersect(input)));
        let max = (entries.len() as f32 * 24.0 + 8.0 - rect.height()).max(0.0);
        let scroll = self.columns_scroll.entry(location.into()).or_default();
        if ui.is_enabled() && ui.rect_contains_pointer(rect.intersect(input)) {
            let (delta, notched) = wheel(ui, if active { 90.0 } else { 72.0 }, rect.height());
            scroll.target = (scroll.target - delta).clamp(0.0, max);
            if !notched || !active {
                scroll.value = scroll.target;
            }
        }
        scroll.clamp(max);
        if scroll.advance(dt) {
            ui.ctx().request_repaint();
        }
        let offset = scroll.value;
        ui.set_clip_rect(clip);
        for (index, entry) in entries.iter().enumerate() {
            let row = Rect::from_min_size(
                pos2(rect.left(), rect.top() + 4.0 + index as f32 * 24.0 - offset),
                vec2(rect.width(), 24.0),
            );
            if !row.intersects(clip) {
                continue;
            }
            if active {
                self.rename_rects.insert(
                    entry.uri.clone(),
                    Rect::from_min_max(
                        pos2(row.left() + 31.0, row.top() + 3.0),
                        pos2(
                            (row.right() - 22.0).min(row.left() + 355.0),
                            row.bottom() - 3.0,
                        ),
                    ),
                );
            }
            let chosen = selected.contains(&entry.uri);
            let color = if chosen && active && style.active {
                Color32::WHITE
            } else {
                palette.text
            };
            if chosen {
                ui.painter().rect_filled(
                    row.shrink2(vec2(6.0, 0.0)),
                    5.0,
                    if active && style.active {
                        style.accent
                    } else {
                        palette.inactive
                    },
                );
            }
            let icon =
                Rect::from_min_size(pos2(row.left() + 12.0, row.top() + 4.0), vec2(16.0, 16.0));
            self.source_rects.insert(entry.uri.clone(), icon);
            self.icon(ui, entry, icon, false);
            text(
                ui,
                Rect::from_min_max(
                    pos2(row.left() + 35.0, row.top()),
                    pos2(row.right() - 22.0, row.bottom()),
                ),
                &entry.display_name,
                13.0,
                color,
                Align2::LEFT_CENTER,
                1,
            );
            if entry.is_dir {
                chevron(ui, pos2(row.right() - 15.0, row.center().y), color, 3.0);
            }
            self.item_input(
                ui,
                input.intersect(rect),
                entry,
                location,
                index,
                &[row],
                if active { None } else { Some(column) },
                intents,
                result,
            );
        }
        ui.painter().line_segment(
            [
                pos2(rect.right() - 0.5, paint.top()),
                pos2(rect.right() - 0.5, rect.bottom()),
            ],
            Stroke::new(1.0, palette.line),
        );
        ui.set_clip_rect(input);
        let divider = Rect::from_min_max(
            pos2(rect.right() - 4.0, rect.top()),
            pos2(rect.right() + 4.0, rect.bottom()),
        )
        .intersect(input);
        if divider.is_positive() {
            let response = ui.interact(
                divider,
                ui.id().with(("finder-column-resize", column)),
                Sense::drag(),
            );
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if response.dragged() {
                self.column_width =
                    (self.column_width + ui.input(|i| i.pointer.delta().x)).clamp(140.0, 600.0);
            }
        }
        ui.set_clip_rect(paint);
    }

    fn preview(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        rect: Rect,
        palette: &Palette,
        gallery: bool,
    ) {
        if !rect.intersects(ui.clip_rect()) || rect.width() < 1.0 {
            return;
        }
        let image = if gallery {
            let available = Rect::from_min_max(
                rect.min + vec2(24.0, 20.0),
                pos2(
                    rect.right() - 24.0,
                    (rect.bottom() - 64.0).max(rect.top() + 60.0),
                ),
            );
            let size = available.width().min(available.height()).max(1.0);
            Rect::from_center_size(available.center(), vec2(size, size))
        } else {
            let size = (rect.width() - 70.0).clamp(1.0, 170.0);
            Rect::from_min_size(
                pos2(rect.center().x - size * 0.5, rect.top() + 30.0),
                vec2(size, size),
            )
        };
        self.icon(ui, entry, image, false);
        let y = if gallery {
            (rect.bottom() - 64.0).max(rect.top() + 60.0) + 10.0
        } else {
            image.bottom() + 16.0
        };
        text(
            ui,
            Rect::from_min_max(
                pos2(rect.left() + 12.0, y),
                pos2(rect.right() - 12.0, y + 24.0),
            ),
            &entry.display_name,
            14.0,
            palette.text,
            Align2::CENTER_TOP,
            2,
        );
        text(
            ui,
            Rect::from_min_max(
                pos2(rect.left() + 12.0, y + 26.0),
                pos2(rect.right() - 12.0, y + 44.0),
            ),
            &format!("{} · {}", entry_kind(entry), entry_size(entry)),
            11.5,
            palette.secondary,
            Align2::CENTER_CENTER,
            1,
        );
        if !gallery {
            text(
                ui,
                Rect::from_min_max(
                    pos2(rect.left() + 12.0, y + 44.0),
                    pos2(rect.right() - 12.0, y + 62.0),
                ),
                &modified(entry),
                11.5,
                palette.secondary,
                Align2::CENTER_CENTER,
                1,
            );
        }
    }

    fn icon(&mut self, ui: &mut egui::Ui, entry: &Entry, rect: Rect, bottom: bool) {
        if entry.is_dir {
            let (name, bytes) = folder_asset(entry);
            egui::Image::from_bytes(format!("bytes://finder-{name}"), bytes)
                .fit_to_exact_size(rect.size())
                .paint_at(ui, rect);
        } else if let Some((texture, alpha)) = self.thumbnails.get(ui.ctx(), entry) {
            let size = texture.size_vec2();
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            let dest_size = size * scale;
            let dest = Rect::from_min_size(
                pos2(
                    rect.center().x - dest_size.x * 0.5,
                    if bottom {
                        rect.bottom() - dest_size.y
                    } else {
                        rect.center().y - dest_size.y * 0.5
                    },
                ),
                dest_size,
            );
            ui.painter().image(
                texture.id(),
                dest,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE.gamma_multiply(alpha),
            );
        } else {
            document(ui, rect, &entry.name);
        }
        if entry.is_symlink {
            let size = (rect.width() * 0.22).clamp(7.0, 15.0);
            text(
                ui,
                Rect::from_min_size(rect.left_bottom() - vec2(0.0, size), vec2(size, size)),
                "↗",
                size,
                Color32::from_rgb(44, 55, 70),
                Align2::CENTER_CENTER,
                1,
            );
        }
    }

    fn list_header(
        &self,
        ui: &mut egui::Ui,
        rect: Rect,
        palette: &Palette,
        sort: SortKey,
        ascending: bool,
        intents: &mut Vec<Intent>,
    ) {
        let header = Rect::from_min_size(rect.min, vec2(rect.width(), 28.0));
        ui.painter().rect_filled(header, 0.0, palette.background);
        ui.painter().line_segment(
            [header.left_bottom(), header.right_bottom()],
            Stroke::new(1.0, palette.line),
        );
        let layout = ListColumns::new(rect);
        let mut columns = vec![(
            SortKey::Name,
            "名称",
            layout.name.0 + 20.0,
            layout.name.1,
            false,
        )];
        if let Some((l, r)) = layout.size {
            columns.push((SortKey::Size, "大小", l, r, true));
        }
        if let Some((l, r)) = layout.kind {
            columns.push((SortKey::Kind, "种类", l, r, false));
        }
        if let Some((l, r)) = layout.modified {
            columns.push((SortKey::Modified, "修改日期", l, r, false));
        }
        for (key, title, l, r, right) in columns {
            let area = Rect::from_min_max(pos2(l, header.top()), pos2(r, header.bottom()));
            if key != SortKey::Name {
                ui.painter().line_segment(
                    [
                        pos2(l - 7.0, header.top() + 7.0),
                        pos2(l - 7.0, header.bottom() - 7.0),
                    ],
                    Stroke::new(1.0, palette.line),
                );
            }
            let text_rect = if sort == key {
                Rect::from_min_max(area.min, area.max - vec2(16.0, 0.0))
            } else {
                area
            };
            text(
                ui,
                text_rect,
                title,
                11.5,
                if key == SortKey::Name {
                    palette.text
                } else {
                    palette.secondary
                },
                if right {
                    Align2::RIGHT_CENTER
                } else {
                    Align2::LEFT_CENTER
                },
                1,
            );
            if sort == key {
                let x = area.right() - 8.0;
                let y = area.center().y;
                let d = if ascending { 1.0 } else { -1.0 };
                ui.painter().line_segment(
                    [pos2(x - 2.5, y + d * 1.5), pos2(x, y - d * 1.5)],
                    Stroke::new(1.0, palette.secondary),
                );
                ui.painter().line_segment(
                    [pos2(x, y - d * 1.5), pos2(x + 2.5, y + d * 1.5)],
                    Stroke::new(1.0, palette.secondary),
                );
            }
            if ui
                .interact(area, ui.id().with(("finder-sort", title)), Sense::click())
                .clicked()
            {
                intents.push(Intent::Sort(
                    key,
                    if key == sort {
                        !ascending
                    } else {
                        matches!(key, SortKey::Name | SortKey::Kind)
                    },
                ));
            }
        }
    }

    fn scrollbar(&mut self, ui: &mut egui::Ui, body: Rect, doc: f32, palette: &Palette) {
        if doc <= body.height() {
            return;
        }
        let track = Rect::from_min_max(
            pos2(body.right() - 10.0, body.top() + 3.0),
            pos2(body.right() - 3.0, body.bottom() - 3.0),
        );
        let h = (track.height() * body.height() / doc)
            .max(24.0)
            .min(track.height());
        let y = track.top() + (track.height() - h) * self.scroll.value / (doc - body.height());
        let thumb = Rect::from_min_size(pos2(track.left(), y), vec2(7.0, h));
        ui.painter()
            .rect_filled(thumb, 3.5, palette.secondary.gamma_multiply(0.5));
        let response = ui.interact(
            track,
            ui.id().with("finder-scrollbar"),
            Sense::click_and_drag(),
        );
        if response.dragged() {
            self.scroll.value = (self.scroll.value
                + ui.input(|i| i.pointer.delta().y) * (doc - body.height())
                    / (track.height() - h).max(1.0))
            .clamp(0.0, doc - body.height());
            self.scroll.target = self.scroll.value;
        } else if response.clicked() {
            if let Some(p) = response.interact_pointer_pos() {
                self.scroll.target = ((p.y - track.top() - h * 0.5)
                    / (track.height() - h).max(1.0)
                    * (doc - body.height()))
                .clamp(0.0, doc - body.height());
            }
        }
    }

    fn selection_band(
        &mut self,
        ui: &mut egui::Ui,
        body: Rect,
        hits: &[Hit],
        selected: &BTreeSet<String>,
        entries: &[Entry],
    ) -> Option<BTreeSet<String>> {
        if !ui.is_enabled() {
            self.band = None;
            return None;
        }
        let (pointer, pressed, down, released, modifiers) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.modifiers,
            )
        });
        let pointer = pointer?;
        if pressed
            && body.contains(pointer)
            && pointer.x < body.right() - 12.0
            && !hits
                .iter()
                .any(|h| h.regions.iter().any(|r| r.contains(pointer)))
        {
            self.band = Some(Band {
                origin: pointer + vec2(0.0, self.scroll.value),
                base: selected.clone(),
                toggle: modifiers.ctrl || modifiers.command,
                extend: modifiers.shift,
            });
        }
        let band = self.band.as_ref()?;
        if !down && !released {
            self.band = None;
            return None;
        }
        let bounds =
            Rect::from_two_pos(band.origin - vec2(0.0, self.scroll.value), pointer).intersect(body);
        let color = if ui.visuals().dark_mode {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        if bounds.width() > 2.0 || bounds.height() > 2.0 {
            ui.painter().rect(
                bounds,
                0.0,
                color.gamma_multiply(0.1),
                Stroke::new(1.0, color.gamma_multiply(0.35)),
                egui::StrokeKind::Inside,
            );
        }
        let mut selection = if band.extend || band.toggle {
            band.base.clone()
        } else {
            BTreeSet::new()
        };
        for hit in hits
            .iter()
            .filter(|h| h.regions.iter().any(|r| r.intersects(bounds)))
        {
            if let Some(entry) = entries.get(hit.index) {
                if band.toggle && band.base.contains(&entry.uri) {
                    selection.remove(&entry.uri);
                } else {
                    selection.insert(entry.uri.clone());
                }
            }
        }
        if released {
            self.band = None;
        }
        Some(selection)
    }

    #[allow(clippy::too_many_arguments)]
    fn keyboard(
        &mut self,
        ui: &egui::Ui,
        body: Rect,
        browser: &mut Browser,
        columns: usize,
        icon: f32,
        row: f32,
        result: &mut ContentResult,
    ) {
        if !ui.is_enabled() || !self.focused || ui.ctx().wants_keyboard_input() {
            return;
        }
        let input = ui.input(|i| i.clone());
        // RawInput.modifiers is the state at the end of the batch. A modifier
        // can already be released even though an earlier Key press used it.
        // Apply each press in event order using its own captured modifiers.
        for event in &input.events {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            let tab = browser.current();
            let view = tab.view;
            let focus = tab
                .focus
                .as_ref()
                .and_then(|uri| tab.entries.iter().position(|e| &e.uri == uri));
            let selected = focus
                .and_then(|i| tab.entries.get(i))
                .filter(|e| tab.selection.contains(&e.uri))
                .or_else(|| tab.entries.iter().find(|e| tab.selection.contains(&e.uri)))
                .map(|e| (e.uri.clone(), e.is_dir));
            if modifiers.ctrl || modifiers.command {
                match key {
                    egui::Key::A => browser.select_all(),
                    egui::Key::O | egui::Key::ArrowDown => {
                        if let Some((uri, _)) = selected {
                            result.actions.push(ContentAction::Activate(uri));
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match key {
                egui::Key::Space => {
                    if let Some((uri, _)) = selected {
                        result.actions.push(ContentAction::Preview(uri));
                    }
                    continue;
                }
                egui::Key::Enter | egui::Key::F2 => {
                    if let Some((uri, _)) = selected {
                        result.actions.push(ContentAction::Rename(uri));
                    }
                    continue;
                }
                egui::Key::Escape => {
                    browser.clear_selection();
                    self.band = None;
                    continue;
                }
                egui::Key::F5 => {
                    browser.reload();
                    continue;
                }
                _ => {}
            }
            if modifiers.alt {
                continue;
            }
            if view == ViewMode::Columns && *key == egui::Key::ArrowRight {
                if let Some((uri, true)) = selected {
                    result.actions.push(ContentAction::Activate(uri));
                }
                continue;
            }
            if view == ViewMode::Columns && *key == egui::Key::ArrowLeft {
                let count = browser.current().columns.len();
                if count > 0 {
                    browser.activate_column(count - 1);
                } else {
                    browser.up();
                }
                continue;
            }
            let n = browser.current().entries.len();
            if n == 0 {
                continue;
            }
            let cols = if view == ViewMode::Icons { columns } else { 1 };
            let page = (body.height()
                / if view == ViewMode::List {
                    row
                } else {
                    icon + 56.5
                })
            .floor()
            .max(1.0) as usize
                * cols;
            let f = focus.unwrap_or(0);
            let target = match key {
                egui::Key::Home => Some(0),
                egui::Key::End => Some(n - 1),
                egui::Key::ArrowLeft
                | egui::Key::ArrowRight
                | egui::Key::ArrowUp
                | egui::Key::ArrowDown
                | egui::Key::PageUp
                | egui::Key::PageDown => {
                    let delta = match key {
                        egui::Key::ArrowLeft => -1,
                        egui::Key::ArrowRight => 1,
                        egui::Key::ArrowUp => -(cols as isize),
                        egui::Key::ArrowDown => cols as isize,
                        egui::Key::PageUp => -(page as isize),
                        _ => page as isize,
                    };
                    Some(if focus.is_none() {
                        0
                    } else if (*key == egui::Key::ArrowUp && f < cols)
                        || (*key == egui::Key::ArrowDown && f / cols == (n - 1) / cols)
                    {
                        f
                    } else {
                        (f as isize + delta).clamp(0, (n - 1) as isize) as usize
                    })
                }
                _ => None,
            };
            if let Some(index) = target {
                browser.select(
                    index,
                    if modifiers.shift {
                        SelectionMode::Extend
                    } else {
                        SelectionMode::Replace
                    },
                );
                self.reveal_index(
                    view,
                    &browser.current().location,
                    index,
                    cols,
                    icon,
                    row,
                    body,
                );
            }
        }
        // Text events have no modifiers; retain the existing type-ahead rules.
        if input.modifiers.ctrl || input.modifiers.command || input.modifiers.alt {
            return;
        }
        let mut target = None;
        for event in &input.events {
            if let egui::Event::Text(value) = event {
                if value.chars().all(|c| !c.is_control()) && value != " " {
                    if input.time - self.typed_at > 0.9 {
                        self.typed.clear();
                    }
                    self.typed_at = input.time;
                    self.typed.push_str(&value.to_lowercase());
                    if let Some(index) = browser.current().entries.iter().position(|entry| {
                        entry.display_name.to_lowercase().starts_with(&self.typed)
                    }) {
                        target = Some(index);
                    }
                }
            }
        }
        if let Some(index) = target {
            browser.select(
                index,
                if input.modifiers.shift {
                    SelectionMode::Extend
                } else {
                    SelectionMode::Replace
                },
            );
            let view = browser.current().view;
            let cols = if view == ViewMode::Icons { columns } else { 1 };
            self.reveal_index(
                view,
                &browser.current().location,
                index,
                cols,
                icon,
                row,
                body,
            );
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn reveal_index(
        &mut self,
        view: ViewMode,
        location: &str,
        index: usize,
        cols: usize,
        icon: f32,
        row: f32,
        body: Rect,
    ) {
        if view == ViewMode::Gallery {
            let left = 16.0 + index as f32 * 78.0;
            if left < self.gallery_x {
                self.gallery_x = left.max(0.0);
            }
            if left + 78.0 > self.gallery_x + body.width() {
                self.gallery_x = (left + 78.0 - body.width()).max(0.0);
            }
        } else if view == ViewMode::Columns {
            let scroll = self.columns_scroll.entry(location.to_owned()).or_default();
            ensure_visible(scroll, index as f32 * 24.0 + 4.0, 24.0, body.height());
        } else {
            let (top, height) = if view == ViewMode::List {
                (index as f32 * row, row)
            } else {
                (20.0 + (index / cols) as f32 * (icon + 56.5), icon + 56.5)
            };
            ensure_visible(&mut self.scroll, top, height, body.height());
        }
    }
}

fn ensure_visible(scroll: &mut Scroll, top: f32, height: f32, viewport: f32) {
    if top < scroll.target {
        scroll.target = top;
    } else if top + height > scroll.target + viewport {
        scroll.target = top + height - viewport;
    }
    scroll.value = scroll.target.max(0.0);
}
fn wheel(ui: &egui::Ui, notch: f32, page: f32) -> (f32, bool) {
    ui.input(|i| {
        let mut y = 0.0;
        let mut notched = false;
        for event in &i.events {
            if let egui::Event::MouseWheel {
                unit,
                delta,
                modifiers,
            } = event
            {
                if !modifiers.ctrl && !modifiers.command {
                    y += match unit {
                        egui::MouseWheelUnit::Line => {
                            notched = true;
                            delta.y * notch
                        }
                        egui::MouseWheelUnit::Point => delta.y,
                        egui::MouseWheelUnit::Page => delta.y * page,
                    };
                }
            }
        }
        (y, notched)
    })
}
struct ListColumns {
    name: (f32, f32),
    size: Option<(f32, f32)>,
    kind: Option<(f32, f32)>,
    modified: Option<(f32, f32)>,
}
impl ListColumns {
    fn new(rect: Rect) -> Self {
        let available = rect.width() - 42.0;
        let mut size = true;
        let mut kind = true;
        let mut date = true;
        if available - 102.0 - 160.0 - 190.0 < 300.0 {
            kind = false;
        }
        if available - 102.0 - if kind { 160.0 } else { 0.0 } - 190.0 < 300.0 {
            date = false;
        }
        if available - 102.0 - if kind { 160.0 } else { 0.0 } - if date { 190.0 } else { 0.0 }
            < 300.0
        {
            size = false;
        }
        let mut x = rect.right() - 16.0;
        let modified = if date {
            let r = x;
            x -= 190.0;
            Some((x, r))
        } else {
            None
        };
        let kind = if kind {
            let r = x;
            x -= 160.0;
            Some((x, r))
        } else {
            None
        };
        let size = if size {
            let r = x - 12.0;
            x -= 102.0;
            Some((x, r))
        } else {
            None
        };
        Self {
            name: (rect.left() + 26.0, (x - 12.0).max(rect.left() + 30.0)),
            size,
            kind,
            modified,
        }
    }
}
fn label_galley(
    ui: &egui::Ui,
    value: &str,
    size: f32,
    color: Color32,
    width: f32,
    rows: usize,
    align: Align,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(
        value.into(),
        FontId::proportional(size),
        color,
        width.max(1.0),
    );
    job.halign = align;
    job.wrap.max_rows = rows;
    ui.painter().layout_job(job)
}
fn text(
    ui: &egui::Ui,
    rect: Rect,
    value: &str,
    size: f32,
    color: Color32,
    align: Align2,
    rows: usize,
) {
    if !rect.is_positive() {
        return;
    }
    let galley = label_galley(ui, value, size, color, rect.width(), rows, align.x());
    let x = match align.x() {
        Align::Min => rect.left(),
        Align::Center => rect.center().x,
        Align::Max => rect.right(),
    };
    let y = match align.y() {
        Align::Min => rect.top(),
        Align::Center => rect.center().y - galley.size().y * 0.5,
        Align::Max => rect.bottom() - galley.size().y,
    };
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(pos2(x, y), galley, color);
}
fn chevron(ui: &egui::Ui, center: Pos2, color: Color32, size: f32) {
    ui.painter().line_segment(
        [
            center + vec2(-size * 0.5, -size),
            center + vec2(size * 0.5, 0.0),
        ],
        Stroke::new(1.2, color),
    );
    ui.painter().line_segment(
        [
            center + vec2(size * 0.5, 0.0),
            center + vec2(-size * 0.5, size),
        ],
        Stroke::new(1.2, color),
    );
}
fn entry_size(entry: &Entry) -> String {
    if entry.is_dir {
        return "—".into();
    }
    let value = entry.size as f64;
    if value < 1000.0 {
        format!("{} 字节", entry.size)
    } else if value < 1_000_000.0 {
        format!("{:.0} KB", value / 1000.0)
    } else if value < 1_000_000_000.0 {
        format!("{:.1} MB", value / 1_000_000.0)
    } else {
        format!("{:.2} GB", value / 1_000_000_000.0)
    }
}
fn entry_kind(entry: &Entry) -> String {
    if entry.is_dir {
        "文件夹".into()
    } else if entry.content_type.is_empty() {
        "文件".into()
    } else {
        gio::content_type_get_description(&entry.content_type).to_string()
    }
}
fn modified(entry: &Entry) -> String {
    entry
        .modified
        .and_then(|seconds| gio::glib::DateTime::from_unix_local(seconds).ok())
        .and_then(|date| date.format("%Y/%m/%d %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "—".into())
}
fn folder_asset(entry: &Entry) -> (&'static str, &'static [u8]) {
    match entry
        .icon_names
        .iter()
        .find_map(|name| match name.as_str() {
            "user-home" => Some("home"),
            "user-desktop" => Some("desktop"),
            "folder-documents" => Some("docs"),
            "folder-download" => Some("downloads"),
            "folder-pictures" => Some("pictures"),
            "folder-music" => Some("music"),
            "folder-videos" => Some("videos"),
            _ => None,
        }) {
        Some("home") => (
            "home",
            include_bytes!("../../../icones/tahoe/folder home.png"),
        ),
        Some("desktop") => (
            "desktop",
            include_bytes!("../../../icones/tahoe/folder desktop.png"),
        ),
        Some("docs") => (
            "docs",
            include_bytes!("../../../icones/tahoe/folder docs.png"),
        ),
        Some("downloads") => (
            "downloads",
            include_bytes!("../../../icones/tahoe/folder downloads.png"),
        ),
        Some("pictures") => (
            "pictures",
            include_bytes!("../../../icones/tahoe/folder pictures.png"),
        ),
        Some("music") => (
            "music",
            include_bytes!("../../../icones/tahoe/folder music.png"),
        ),
        Some("videos") => (
            "videos",
            include_bytes!("../../../icones/tahoe/folder videos.png"),
        ),
        _ => (
            "default",
            include_bytes!("../../../icones/tahoe/folder default.png"),
        ),
    }
}
pub(super) fn document(ui: &egui::Ui, rect: Rect, name: &str) {
    let size = rect.width().min(rect.height());
    let width = size * 0.74;
    let height = size * 0.94;
    let fold = width * 0.24;
    let page = Rect::from_min_size(
        pos2(rect.center().x - width * 0.5, rect.bottom() - height),
        vec2(width, height),
    );
    let points = vec![
        page.left_top(),
        pos2(page.right() - fold, page.top()),
        pos2(page.right(), page.top() + fold),
        page.right_bottom(),
        page.left_bottom(),
    ];
    ui.painter().add(egui::Shape::convex_polygon(
        points,
        Color32::from_gray(251),
        Stroke::new(0.8, Color32::from_black_alpha(46)),
    ));
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            pos2(page.right() - fold, page.top()),
            pos2(page.right() - fold, page.top() + fold),
            pos2(page.right(), page.top() + fold),
        ],
        Color32::from_rgb(219, 219, 222),
        Stroke::new(0.8, Color32::from_black_alpha(46)),
    ));
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if matches!(
        ext.as_str(),
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso"
    ) {
        let step = (size * 0.05).max(2.0);
        let mut y = page.top() + step * 0.5;
        let mut left = true;
        while y < page.top() + height * 0.55 {
            let x = if left {
                page.center().x - width * 0.08
            } else {
                page.center().x
            };
            ui.painter().rect_filled(
                Rect::from_min_size(pos2(x, y), vec2(width * 0.08, step * 0.55)),
                0.0,
                Color32::from_gray(140),
            );
            left = !left;
            y += step;
        }
        ui.painter().rect_stroke(
            Rect::from_center_size(
                pos2(page.center().x, page.top() + height * 0.64),
                vec2(width * 0.16, height * 0.16),
            ),
            1.0,
            Stroke::new((size * 0.04).max(1.0), Color32::from_gray(140)),
            egui::StrokeKind::Inside,
        );
    } else {
        let mut y = page.top() + height * 0.3;
        let mut n = 0;
        while y < page.bottom() - height * 0.12 {
            let w = width * 0.68 * if n % 4 == 3 { 0.55 } else { 1.0 };
            ui.painter().rect_filled(
                Rect::from_min_size(
                    pos2(page.left() + width * 0.16, y),
                    vec2(w, (size * 0.018).max(0.8)),
                ),
                0.0,
                Color32::from_rgb(158, 158, 163),
            );
            y += (size * 0.065).max(1.5);
            n += 1;
        }
    }
}

struct ThumbRequest {
    key: String,
    path: PathBuf,
}
struct ThumbResult {
    key: String,
    image: Option<image::RgbaImage>,
}
struct Thumbnails {
    sender: mpsc::SyncSender<ThumbRequest>,
    receiver: mpsc::Receiver<ThumbResult>,
    pending: HashSet<String>,
    cache: HashMap<String, Option<(egui::TextureHandle, f64)>>,
    order: Vec<String>,
}
impl Thumbnails {
    fn new() -> Self {
        let (tx, requests) = mpsc::sync_channel::<ThumbRequest>(8);
        let (results, rx) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("finder-thumbnails".into())
            .spawn(move || {
                while let Ok(request) = requests.recv() {
                    let image = decode_thumbnail(&request.path).ok();
                    if results
                        .send(ThumbResult {
                            key: request.key,
                            image,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        Self {
            sender: tx,
            receiver: rx,
            pending: HashSet::new(),
            cache: HashMap::new(),
            order: Vec::new(),
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(result) = self.receiver.try_recv() {
            self.pending.remove(&result.key);
            let texture = result.image.map(|image| {
                let size = [image.width() as usize, image.height() as usize];
                ctx.load_texture(
                    format!("finder-preview:{}", result.key),
                    egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                    egui::TextureOptions::LINEAR,
                )
            });
            self.order.push(result.key.clone());
            self.cache.insert(
                result.key,
                texture.map(|texture| (texture, ctx.input(|i| i.time))),
            );
            while self.order.len() > 64 {
                let oldest = self.order.remove(0);
                self.cache.remove(&oldest);
            }
        }
        if !self.pending.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
    fn get(&mut self, ctx: &egui::Context, entry: &Entry) -> Option<(egui::TextureHandle, f32)> {
        let path = entry.path.as_ref()?;
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "ico") {
            return None;
        }
        let key = format!("{}:{}:{:?}", entry.uri, entry.size, entry.modified);
        if let Some(value) = self.cache.get(&key) {
            return value.as_ref().map(|(texture, born)| {
                let t = ((ctx.input(|i| i.time) - born) / 0.150).clamp(0.0, 1.0) as f32;
                if t < 1.0 {
                    ctx.request_repaint();
                }
                (texture.clone(), t * (2.0 - t))
            });
        }
        if !self.pending.contains(&key)
            && self
                .sender
                .try_send(ThumbRequest {
                    key: key.clone(),
                    path: path.clone(),
                })
                .is_ok()
        {
            self.pending.insert(key);
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        None
    }
}
fn decode_thumbnail(path: &Path) -> Result<image::RgbaImage, String> {
    let metadata = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > 32 * 1024 * 1024 {
        return Err("image exceeds 32 MiB input limit".into());
    }
    let mut reader = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|e| e.to_string())?;
    let image = if image.width() > 768 || image.height() > 768 {
        image.thumbnail(768, 768)
    } else {
        image
    };
    Ok(image.to_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct ContextHarness {
        context: egui::Context,
        time: f64,
    }
    impl ContextHarness {
        fn new() -> Self {
            Self {
                context: egui::Context::default(),
                time: 0.0,
            }
        }
        fn frame(
            &mut self,
            content: &mut FinderContent,
            browser: &mut Browser,
            enabled: bool,
            events: Vec<egui::Event>,
        ) -> ContentResult {
            let modifiers = events
                .iter()
                .find_map(|event| match event {
                    egui::Event::Key { modifiers, .. }
                    | egui::Event::PointerButton { modifiers, .. } => Some(*modifiers),
                    _ => None,
                })
                .unwrap_or_default();
            self.frame_with_modifiers(content, browser, enabled, events, modifiers)
        }
        fn frame_with_modifiers(
            &mut self,
            content: &mut FinderContent,
            browser: &mut Browser,
            enabled: bool,
            events: Vec<egui::Event>,
            modifiers: egui::Modifiers,
        ) -> ContentResult {
            self.time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1060.0, 680.0))),
                time: Some(self.time),
                events,
                modifiers,
                ..Default::default()
            };
            let mut result = ContentResult::default();
            let _ = self.context.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        if !enabled {
                            ui.disable();
                        }
                        result = content.show(
                            ui,
                            Rect::from_min_max(pos2(210.0, 52.0), pos2(1060.0, 654.0)),
                            browser,
                            ContentStyle::default(),
                            None,
                        );
                    });
            });
            result
        }
        fn primary_click(
            &mut self,
            content: &mut FinderContent,
            browser: &mut Browser,
            point: Pos2,
            modifiers: egui::Modifiers,
        ) -> ContentResult {
            let pointer = |pressed| {
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ]
            };
            self.frame(content, browser, true, pointer(true));
            self.frame(content, browser, true, pointer(false))
        }
        fn right_click(
            &mut self,
            content: &mut FinderContent,
            browser: &mut Browser,
            enabled: bool,
            point: Pos2,
        ) -> ContentResult {
            let pointer = |pressed| {
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            self.frame(content, browser, enabled, pointer(true));
            self.frame(content, browser, enabled, pointer(false))
        }
    }
    fn settled_browser(path: &Path) -> Browser {
        let mut browser = Browser::new(wacos_linux_preview::finder_model::uri_for_path(path));
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while browser.is_busy() {
            browser.poll();
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        browser
    }
    fn batched_key(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        vec![
            egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            },
            egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }
    #[test]
    fn batched_shift_navigation_uses_pressed_event_modifiers() {
        let directory = tempfile::tempdir().unwrap();
        for index in 0..6 {
            std::fs::write(directory.path().join(format!("item{index}")), b"owned").unwrap();
        }
        let mut browser = settled_browser(directory.path());
        browser.set_view(ViewMode::List);
        browser.select(0, SelectionMode::Replace);
        let mut content = FinderContent {
            focused: true,
            ..Default::default()
        };
        let mut harness = ContextHarness::new();
        harness.frame(&mut content, &mut browser, true, vec![]);
        for (key, count, focus) in [
            (egui::Key::ArrowDown, 2, 1),
            (egui::Key::ArrowDown, 3, 2),
            (egui::Key::ArrowUp, 2, 1),
        ] {
            harness.frame_with_modifiers(
                &mut content,
                &mut browser,
                true,
                batched_key(key, egui::Modifiers::SHIFT),
                egui::Modifiers::NONE,
            );
            assert_eq!(
                browser.current().selection.len(),
                count,
                "{key:?} must retain the pressed event's Shift"
            );
            assert_eq!(
                browser.current().focus.as_ref(),
                Some(&browser.current().entries[focus].uri)
            );
        }
        // Conversely, a modifier pressed later in the batch must not change
        // an earlier plain arrow into range selection.
        harness.frame_with_modifiers(
            &mut content,
            &mut browser,
            true,
            batched_key(egui::Key::ArrowDown, egui::Modifiers::NONE),
            egui::Modifiers::SHIFT,
        );
        assert_eq!(browser.current().selection.len(), 1);
        assert!(browser
            .current()
            .selection
            .contains(&browser.current().entries[2].uri));
        browser.select(0, SelectionMode::Replace);
        let mut sequence = batched_key(egui::Key::ArrowDown, egui::Modifiers::SHIFT);
        sequence.extend(batched_key(egui::Key::ArrowDown, egui::Modifiers::SHIFT));
        sequence.extend(batched_key(egui::Key::ArrowUp, egui::Modifiers::NONE));
        harness.frame_with_modifiers(
            &mut content,
            &mut browser,
            true,
            sequence,
            egui::Modifiers::NONE,
        );
        assert_eq!(browser.current().selection.len(), 1);
        assert_eq!(
            browser.current().focus.as_ref(),
            Some(&browser.current().entries[1].uri)
        );
    }
    #[test]
    fn batched_ctrl_select_all_and_open_use_pressed_event_modifiers() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(directory.path().join(name), b"owned").unwrap();
        }
        let mut browser = settled_browser(directory.path());
        browser.select(0, SelectionMode::Replace);
        let uri = browser.current().entries[0].uri.clone();
        let mut content = FinderContent {
            focused: true,
            ..Default::default()
        };
        let mut harness = ContextHarness::new();
        harness.frame(&mut content, &mut browser, true, vec![]);
        harness.frame_with_modifiers(
            &mut content,
            &mut browser,
            true,
            batched_key(egui::Key::A, egui::Modifiers::CTRL),
            egui::Modifiers::NONE,
        );
        assert_eq!(browser.current().selection.len(), 3);
        for key in [egui::Key::O, egui::Key::ArrowDown] {
            let result = harness.frame_with_modifiers(
                &mut content,
                &mut browser,
                true,
                batched_key(key, egui::Modifiers::CTRL),
                egui::Modifiers::NONE,
            );
            assert!(
                matches!(result.actions.as_slice(), [ContentAction::Activate(actual)] if actual == &uri)
            );
        }
        let result = harness.frame_with_modifiers(
            &mut content,
            &mut browser,
            true,
            batched_key(egui::Key::O, egui::Modifiers::NONE),
            egui::Modifiers::CTRL,
        );
        assert!(result.actions.is_empty());
    }
    #[test]
    fn batched_keyboard_keeps_disabled_unfocused_and_text_input_gates() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(directory.path().join(name), b"owned").unwrap();
        }
        let mut browser = settled_browser(directory.path());
        browser.set_view(ViewMode::List);
        browser.select(0, SelectionMode::Replace);
        let expected = browser.current().selection.clone();
        let events = || {
            let mut keys = batched_key(egui::Key::ArrowDown, egui::Modifiers::SHIFT);
            keys.extend(batched_key(egui::Key::A, egui::Modifiers::CTRL));
            keys.extend(batched_key(egui::Key::O, egui::Modifiers::CTRL));
            keys
        };
        let mut content = FinderContent {
            focused: true,
            ..Default::default()
        };
        let mut harness = ContextHarness::new();
        let result = harness.frame_with_modifiers(
            &mut content,
            &mut browser,
            false,
            events(),
            egui::Modifiers::NONE,
        );
        assert_eq!(browser.current().selection, expected);
        assert!(result.actions.is_empty());
        content.focused = false;
        let result = harness.frame_with_modifiers(
            &mut content,
            &mut browser,
            true,
            events(),
            egui::Modifiers::NONE,
        );
        assert_eq!(browser.current().selection, expected);
        assert!(result.actions.is_empty());

        content.focused = true;
        let context = egui::Context::default();
        let mut text = String::from("real editable field");
        for input_events in [vec![], events()] {
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1060.0, 680.0))),
                    events: input_events,
                    modifiers: egui::Modifiers::NONE,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut text)
                                .id(egui::Id::new("keyboard-gate")),
                        )
                        .request_focus();
                        assert!(ctx.wants_keyboard_input());
                        let mut result = ContentResult::default();
                        content.keyboard(
                            ui,
                            Rect::from_min_max(pos2(210.0, 52.0), pos2(1060.0, 654.0)),
                            &mut browser,
                            6,
                            64.0,
                            36.0,
                            &mut result,
                        );
                        assert!(result.actions.is_empty());
                    });
                },
            );
        }
        assert_eq!(browser.current().selection, expected);
    }
    #[test]
    fn right_click_on_reenabled_content_hits_the_file_in_one_input_frame() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("clicked.txt"), "owned fixture").unwrap();
        let mut browser = settled_browser(directory.path());
        let mut content = FinderContent::default();
        let mut harness = ContextHarness::new();
        harness.frame(&mut content, &mut browser, false, vec![]);
        let uri = browser.current().entries[0].uri.clone();
        let position = content.source_rect(&uri).unwrap().center();
        let result = harness.frame(
            &mut content,
            &mut browser,
            true,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Secondary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let request = result.context.expect("right-click must open a menu");
        assert_eq!(
            request
                .selection
                .iter()
                .map(|entry| &entry.uri)
                .collect::<Vec<_>>(),
            vec![&uri],
            "replacing a modal menu must hit the clicked file, not the blank background"
        );
    }
    #[test]
    fn rapid_distinct_item_clicks_do_not_launch_and_next_same_item_pair_does() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(directory.path().join(name), name).unwrap();
        }
        for modifiers in [egui::Modifiers::NONE, egui::Modifiers::CTRL] {
            let mut browser = settled_browser(directory.path());
            let mut content = FinderContent::default();
            let mut harness = ContextHarness::new();
            harness.frame(&mut content, &mut browser, true, vec![]);
            let a = browser.current().entries[0].uri.clone();
            let b = browser.current().entries[1].uri.clone();
            let a_pos = content.source_rect(&a).unwrap().center();
            let b_pos = content.source_rect(&b).unwrap().center();
            assert!(harness
                .primary_click(&mut content, &mut browser, a_pos, egui::Modifiers::NONE)
                .actions
                .is_empty());
            let second = harness.primary_click(&mut content, &mut browser, b_pos, modifiers);
            assert!(
                second.actions.is_empty(),
                "fast clicks on distinct files must not launch the second file"
            );
            assert_eq!(
                browser.current().selection.len(),
                if modifiers.ctrl { 2 } else { 1 }
            );
            let third = harness.primary_click(&mut content, &mut browser, b_pos, modifiers);
            assert!(
                matches!(third.actions.as_slice(), [ContentAction::Activate(uri)] if uri == &b),
                "a→b→b must still activate b despite egui's global triple-click count"
            );
            assert_eq!(
                browser.current().selection.len(),
                if modifiers.ctrl { 2 } else { 1 },
                "second click in a real pair must not toggle selection again"
            );
        }
    }
    #[test]
    fn same_folder_pairs_preserve_source_modifiers_and_context_breaks_the_pair() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir(directory.path().join("folder")).unwrap();
        for view in [
            ViewMode::Icons,
            ViewMode::List,
            ViewMode::Columns,
            ViewMode::Gallery,
        ] {
            for modifiers in [
                egui::Modifiers::NONE,
                egui::Modifiers::CTRL,
                egui::Modifiers::SHIFT,
                egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                egui::Modifiers::ALT,
            ] {
                let mut browser = settled_browser(directory.path());
                browser.set_view(view);
                browser.clear_selection();
                let uri = browser.current().entries[0].uri.clone();
                let mut content = FinderContent::default();
                let mut harness = ContextHarness::new();
                harness.frame(&mut content, &mut browser, true, vec![]);
                let point = content.source_rect(&uri).unwrap().center();
                assert!(harness
                    .primary_click(&mut content, &mut browser, point, modifiers)
                    .actions
                    .is_empty());
                let selection = browser.current().selection.clone();
                let second = harness.primary_click(&mut content, &mut browser, point, modifiers);
                if modifiers.ctrl {
                    assert!(
                        matches!(second.actions.as_slice(), [ContentAction::OpenTab(target)] if target == &uri)
                    );
                } else if modifiers.shift {
                    assert!(second.actions.is_empty());
                } else {
                    assert!(
                        matches!(second.actions.as_slice(), [ContentAction::Activate(target)] if target == &uri)
                    );
                }
                assert_eq!(browser.current().selection, selection);
                // A third click starts a new pair instead of opening twice.
                assert!(harness
                    .primary_click(&mut content, &mut browser, point, egui::Modifiers::NONE)
                    .actions
                    .is_empty());
                harness.right_click(&mut content, &mut browser, true, point);
                assert!(harness
                    .primary_click(&mut content, &mut browser, point, egui::Modifiers::NONE)
                    .actions
                    .is_empty());
            }
        }
    }
    #[test]
    fn context_click_preserves_multiselect_replaces_unselected_and_clears_blank_in_four_views() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(directory.path().join(name), name).unwrap();
        }
        for view in [
            ViewMode::Icons,
            ViewMode::List,
            ViewMode::Columns,
            ViewMode::Gallery,
        ] {
            let mut browser = settled_browser(directory.path());
            browser.set_view(view);
            browser.select(0, SelectionMode::Replace);
            browser.select(1, SelectionMode::Toggle);
            let selected = browser.current().selection.clone();
            let b = browser.current().entries[1].uri.clone();
            let c = browser.current().entries[2].uri.clone();
            let mut content = FinderContent::default();
            let mut harness = ContextHarness::new();
            harness.frame(&mut content, &mut browser, true, vec![]);
            let point = content.source_rect(&b).unwrap().center();
            let result = harness.right_click(&mut content, &mut browser, true, point);
            assert!(
                result.actions.is_empty(),
                "right-click must not activate or rename"
            );
            assert_eq!(result.context.as_ref().unwrap().selection.len(), 2);
            assert_eq!(browser.current().selection, selected);
            assert_eq!(browser.current().focus.as_ref(), Some(&b));
            let point = content.source_rect(&c).unwrap().center();
            let result = harness.right_click(&mut content, &mut browser, true, point);
            assert_eq!(result.context.as_ref().unwrap().selection[0].uri, c);
            assert_eq!(browser.current().selection.len(), 1);
            let result = harness.right_click(&mut content, &mut browser, true, pos2(1040.0, 400.0));
            assert!(result.context.unwrap().selection.is_empty());
            assert!(browser.current().selection.is_empty());
        }
    }
    #[test]
    fn disabled_content_does_not_open_context_or_change_selection_and_shift_f10_uses_focus() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(directory.path().join(name), name).unwrap();
        }
        let mut browser = settled_browser(directory.path());
        browser.select(0, SelectionMode::Replace);
        let original = browser.current().selection.clone();
        let second = browser.current().entries[1].uri.clone();
        let mut content = FinderContent::default();
        let mut harness = ContextHarness::new();
        harness.frame(&mut content, &mut browser, true, vec![]);
        let point = content.source_rect(&second).unwrap().center();
        assert!(harness
            .right_click(&mut content, &mut browser, false, point)
            .context
            .is_none());
        assert_eq!(browser.current().selection, original);
        let event = egui::Event::Key {
            key: egui::Key::F10,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        };
        assert!(harness
            .frame(&mut content, &mut browser, false, vec![event.clone()])
            .context
            .is_none());
        let result = harness.frame(&mut content, &mut browser, true, vec![event]);
        let request = result.context.unwrap();
        assert_eq!(request.selection[0].uri, *original.first().unwrap());
        assert_eq!(request.location, browser.current().location);
        assert!(!harness
            .context
            .input(|input| input.key_pressed(egui::Key::F10)));
    }
    #[test]
    fn context_on_ancestor_and_prefetched_child_uses_clicked_directory_scope() {
        let directory = tempfile::tempdir().unwrap();
        let child = directory.path().join("child");
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("inside.txt"), "inside").unwrap();
        let mut browser = settled_browser(directory.path());
        browser.set_view(ViewMode::Columns);
        assert!(browser.navigate_column(0, 0));
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while browser.is_busy() {
            browser.poll();
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut content = FinderContent::default();
        let mut harness = ContextHarness::new();
        harness.frame(&mut content, &mut browser, true, vec![]);
        let result = harness.right_click(&mut content, &mut browser, true, pos2(260.0, 68.0));
        let request = result.context.unwrap();
        assert_eq!(
            request.location,
            wacos_linux_preview::finder_model::uri_for_path(directory.path())
        );
        assert_eq!(request.location, browser.current().location);
        assert!(request.selection[0].is_dir);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while browser.is_busy() {
            browser.poll();
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        harness.frame(&mut content, &mut browser, true, vec![]);
        let result = harness.right_click(&mut content, &mut browser, true, pos2(490.0, 68.0));
        let request = result.context.unwrap();
        assert_eq!(
            request.location,
            wacos_linux_preview::finder_model::uri_for_path(&child)
        );
        assert_eq!(request.location, browser.current().location);
        assert_eq!(request.selection[0].name, "inside.txt");
        assert!(result.actions.is_empty());
    }
    #[test]
    fn disabled_overlay_blocks_raw_wheel_and_keyboard_but_normal_selection_works() {
        let directory = tempfile::tempdir().unwrap();
        for index in 0..40 {
            std::fs::write(
                directory.path().join(format!("file-{index:02}.txt")),
                "actual",
            )
            .unwrap();
        }
        let mut browser = settled_browser(directory.path());
        browser.set_view(ViewMode::List);
        let mut content = FinderContent {
            focused: true,
            ..Default::default()
        };
        let context = egui::Context::default();
        let frame = |content: &mut FinderContent,
                     browser: &mut Browser,
                     enabled: bool,
                     time: f64,
                     events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1060.0, 680.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if !enabled {
                        ui.disable();
                    }
                    content.show(
                        ui,
                        Rect::from_min_max(pos2(210.0, 52.0), pos2(1060.0, 654.0)),
                        browser,
                        ContentStyle::default(),
                        None,
                    );
                });
            });
        };
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        };
        frame(&mut content, &mut browser, true, 0.0, vec![]);
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        frame(
            &mut content,
            &mut browser,
            false,
            0.1,
            vec![
                egui::Event::PointerMoved(pos2(600.0, 400.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: vec2(0.0, -1.0),
                    modifiers: egui::Modifiers::NONE,
                },
                key(egui::Key::A, ctrl),
            ],
        );
        assert!(browser.current().selection.is_empty());
        assert_eq!(content.scroll.target, 0.0);
        // egui's RawInput modifiers describe the currently held modifier keys.
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1060.0, 680.0))),
            time: Some(0.2),
            modifiers: ctrl,
            events: vec![key(egui::Key::A, ctrl)],
            ..Default::default()
        };
        let _ = context.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                content.show(
                    ui,
                    Rect::from_min_max(pos2(210.0, 52.0), pos2(1060.0, 654.0)),
                    &mut browser,
                    ContentStyle::default(),
                    None,
                );
            });
        });
        assert_eq!(browser.current().selection.len(), 40);
        browser.select(0, SelectionMode::Replace);
        frame(
            &mut content,
            &mut browser,
            true,
            0.3,
            vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
        );
        assert!(browser
            .current()
            .selection
            .contains(&browser.current().entries[1].uri));
        browser.set_scroll(180.0);
        content.scroll = Scroll {
            value: 180.0,
            target: 180.0,
        };
        browser.new_tab(&wacos_linux_preview::finder_model::uri_for_path(
            directory.path(),
        ));
        browser.set_view(ViewMode::Icons);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while browser.is_busy() {
            browser.poll();
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        frame(&mut content, &mut browser, true, 0.4, vec![]);
        assert_eq!(content.scroll.value, 0.0);
        browser.activate_tab(0);
        while browser.is_busy() {
            browser.poll();
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        frame(&mut content, &mut browser, true, 0.5, vec![]);
        assert_eq!(browser.current().view, ViewMode::List);
        assert_eq!(
            content.scroll.value, 180.0,
            "different-view tab must restore its own saved scroll"
        );
    }
    #[test]
    fn external_selection_reveals_inline_editor_in_every_view() {
        let directory = tempfile::tempdir().unwrap();
        for index in 0..120 {
            std::fs::write(
                directory.path().join(format!("item-{index:03}.txt")),
                "actual",
            )
            .unwrap();
        }
        let mut browser = settled_browser(directory.path());
        let uri = browser.current().entries.last().unwrap().uri.clone();
        let context = egui::Context::default();
        for view in [
            ViewMode::Icons,
            ViewMode::List,
            ViewMode::Columns,
            ViewMode::Gallery,
        ] {
            browser.set_view(view);
            browser.set_selection([uri.clone()]);
            let mut content = FinderContent::default();
            content.reveal(&uri);
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1060.0, 680.0))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            content.show(
                                ui,
                                Rect::from_min_max(pos2(210.0, 52.0), pos2(1060.0, 654.0)),
                                &mut browser,
                                ContentStyle::default(),
                                None,
                            );
                        });
                },
            );
            assert!(
                content.rename_rect(&uri).is_some(),
                "{view:?} must reveal the full editable label"
            );
            assert!(
                content.source_rect(&uri).is_some(),
                "{view:?} must expose the selected icon"
            );
        }
    }
    #[test]
    fn list_columns_keep_original_fixed_widths_and_drop_order() {
        let wide = ListColumns::new(Rect::from_min_size(pos2(210.0, 52.0), vec2(850.0, 576.0)));
        assert_eq!(wide.name.0, 236.0);
        let size = wide.size.unwrap();
        assert_eq!(size.1 - size.0, 90.0);
        let kind = wide.kind.unwrap();
        assert_eq!(kind.1 - kind.0, 160.0);
        let date = wide.modified.unwrap();
        assert_eq!(date.1 - date.0, 190.0);
        let narrow = ListColumns::new(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0)));
        assert!(narrow.kind.is_none());
        assert!(narrow.modified.is_none());
        assert!(narrow.size.is_some());
        let tiny = ListColumns::new(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0)));
        assert!(tiny.size.is_none());
        assert!(tiny.name.1 > tiny.name.0);
    }
    #[test]
    fn decoded_thumbnail_is_bounded_and_rejects_large_dimensions() {
        let directory = tempfile::tempdir().unwrap();
        let ordinary = directory.path().join("ordinary.png");
        image::RgbaImage::from_pixel(1500, 600, image::Rgba([20, 40, 60, 255]))
            .save(&ordinary)
            .unwrap();
        let thumb = decode_thumbnail(&ordinary).unwrap();
        assert_eq!(thumb.width(), 768);
        assert_eq!(thumb.height(), 307);
        let too_wide = directory.path().join("too-wide.png");
        image::RgbaImage::new(8193, 1).save(&too_wide).unwrap();
        assert!(decode_thumbnail(&too_wide).is_err());
        let text_file = directory.path().join("not-image.png");
        std::fs::write(&text_file, "plain text").unwrap();
        assert!(decode_thumbnail(&text_file).is_err());
    }
    #[test]
    fn scroll_response_and_focus_keep_original_limits() {
        let mut scroll = Scroll {
            value: 0.0,
            target: 100.0,
        };
        assert!(scroll.advance(1.0 / 64.0));
        assert!((scroll.value - 28.0).abs() < 0.001);
        scroll.target = 500.0;
        scroll.clamp(80.0);
        assert_eq!(scroll.target, 80.0);
        ensure_visible(&mut scroll, 200.0, 36.0, 100.0);
        assert_eq!(scroll.value, 136.0);
        ensure_visible(&mut scroll, 20.0, 36.0, 100.0);
        assert_eq!(scroll.value, 20.0);
    }
}
