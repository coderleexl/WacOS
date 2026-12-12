//! Tahoe Spotlight and Applications, using the original Rust layout/timings.
use super::*;
use wacos_linux_preview::spotlight_layout::{
    self as layout, Bounds, Direction, GridLayout, ResultKind, ResultRow, SearchLayout,
};

impl Shell {
    pub(super) fn spotlight(
        &mut self,
        ui: &mut egui::Ui,
        canvas: Rect,
        state: motion::Panel,
        dt: f32,
    ) {
        if self.spot_initial_layout || !self.transition.animation.is_visible() {
            self.spot_edit.reset_interaction();
        }
        if self.spot_edit.take_save_pending() {
            self.save();
        }
        let apps_mode = self.transition.panel == Panel::Apps;
        let browse_mode = apps_mode && self.query.is_empty();
        let grid_mode = browse_mode && !self.spot_edit.list_mode;
        let can_arrange = grid_mode && self.spot_category.is_none();
        let width = (if apps_mode {
            layout::APP_WIDTH
        } else {
            layout::SEARCH_WIDTH
        })
        .min(canvas.width() - 40.0);
        let mut results: Vec<_> = self
            .apps
            .iter()
            .filter(|a| {
                a.matches(&self.query)
                    && (!apps_mode || a.matches_category(self.spot_category))
                    && (!browse_mode || !self.settings.hidden_apps.contains(&a.id))
            })
            .cloned()
            .collect();
        if browse_mode {
            let rank: HashMap<_, _> = self
                .settings
                .app_order
                .iter()
                .enumerate()
                .map(|(index, id)| (id, index))
                .collect();
            results.sort_by_cached_key(|app| {
                (
                    rank.get(&app.id).copied().unwrap_or(usize::MAX),
                    app.name.to_lowercase(),
                )
            });
        }
        // Exact name/prefix results precede executable/description matches.
        if !self.query.is_empty() {
            let q = self.query.to_lowercase();
            results.sort_by_key(|a| {
                if a.name.to_lowercase() == q {
                    0
                } else if a.name.to_lowercase().starts_with(&q) {
                    1
                } else {
                    2
                }
            });
        }
        let count = results.len();
        self.selected = self.selected.min(count.saturating_sub(1));
        let grid = GridLayout::new(width, count);
        let best = results.first().is_some_and(|a| {
            a.name
                .to_lowercase()
                .starts_with(&self.query.to_lowercase())
        });
        let search = if browse_mode && self.spot_edit.list_mode {
            SearchLayout {
                rows: (0..count)
                    .map(|index| ResultRow {
                        kind: ResultKind::Row,
                        index: Some(index),
                        bounds: Bounds {
                            x: layout::PAD,
                            y: 8.0 + index as f32 * layout::ROW_HEIGHT,
                            width: width - 2.0 * layout::PAD,
                            height: layout::ROW_HEIGHT,
                        },
                    })
                    .collect(),
                list_top: layout::LIST_TOP,
                content_height: 14.0 + count as f32 * layout::ROW_HEIGHT,
                has_more: false,
            }
        } else {
            SearchLayout::apps(width, count, best, self.spot_more, apps_mode)
        };
        let list_top = if grid_mode {
            layout::LIST_TOP
        } else {
            search.list_top
        };
        let empty = !apps_mode && self.query.is_empty();
        let content_height = if grid_mode {
            grid.content_height()
        } else {
            search.content_height
        };
        let target_height = if empty {
            layout::FIELD_HEIGHT
        } else if count == 0 {
            list_top + 52.0
        } else if grid_mode {
            grid.panel_height()
        } else {
            search.panel_height()
        };
        let target_height = target_height.min(canvas.height() - 128.0);
        let list_height = (target_height - list_top).max(0.0);
        self.spot_scroll = self
            .spot_scroll
            .clamp(0.0, (content_height - list_height).max(0.0));
        if self.spot_initial_layout {
            // open_with(mode >= 1) opens Apps at its final panel height. Only
            // subsequent query/category changes animate the content height.
            self.spot_motion.height = if apps_mode {
                target_height
            } else {
                layout::FIELD_HEIGHT
            };
            self.spot_motion.scroll = 0.0;
            self.spot_initial_layout = false;
        }
        if self
            .spot_motion
            .step(target_height, self.spot_scroll, dt, self.reduced)
        {
            ui.ctx().request_repaint();
        }
        let height = self.spot_motion.height;
        let base = Rect::from_min_size(
            pos2(
                canvas.center().x - width / 2.0,
                (canvas.top() + canvas.height() * 0.30)
                    .min(canvas.bottom() - target_height - 88.0)
                    .max(44.0),
            ),
            vec2(width, height),
        );
        // Upstream scales around the search field center, not the center of
        // the expanded results panel (paint_on/backdrop::fade).
        let anchor = base.min + vec2(width * 0.5, layout::FIELD_HEIGHT * 0.5);
        let r = Rect::from_min_max(
            anchor + (base.min - anchor) * state.scale,
            anchor + (base.max - anchor) * state.scale,
        );
        self.panel_bounds = Some(r);
        let pos = |x: f32, y: f32| r.min + vec2(x, y) * state.scale;
        let rect = |x: f32, y: f32, w: f32, h: f32| {
            Rect::from_min_size(pos(x, y), vec2(w, h) * state.scale)
        };
        self.material(
            ui,
            r,
            canvas,
            GlassStyle {
                radius: if empty { 28.0 } else { 26.0 } * state.scale,
                opacity: state.fade,
                ..Default::default()
            },
            Material::Spotlight,
        );
        let fg = if self.settings.dark {
            Color32::from_white_alpha(235)
        } else {
            Color32::from_black_alpha(219)
        };
        let secondary = if self.settings.dark {
            Color32::from_white_alpha(140)
        } else {
            Color32::from_black_alpha(122)
        };
        let color = fg.gamma_multiply(state.fade);
        let secondary = secondary.gamma_multiply(state.fade);
        search_glyph(ui, pos(26.0, 28.0), 8.0 * state.scale, color);
        let field = rect(
            48.0,
            9.0,
            width - if apps_mode { 112.0 } else { 64.0 },
            38.0,
        );
        let response = ui.put(
            field,
            egui::TextEdit::singleline(&mut self.query)
                .frame(false)
                .font(FontId::proportional(22.0 * state.scale))
                .text_color(color)
                .hint_text(
                    egui::RichText::new(if apps_mode {
                        "应用程序"
                    } else {
                        "Spotlight 搜索"
                    })
                    .color(secondary),
                ),
        );
        if self.focus_search {
            response.request_focus();
            self.focus_search = false;
        }
        if response.changed() {
            self.spot_edit.release();
            self.selected = 0;
            self.spot_scroll = 0.0;
            self.spot_more = false;
            self.spot_list_enter = Instant::now();
            ui.ctx().request_repaint();
            // Results and geometry above belong to the previous query. A
            // text/paste event and Enter may share one input frame, so never
            // activate those stale results; rebuild them on the next frame.
            return;
        }
        if browse_mode {
            let more = rect(width - 50.0, 13.0, 30.0, 30.0);
            self.symbol(ui, "ellipsis.circle", more.shrink(4.0), secondary);
            if ui
                .interact(more, egui::Id::new("apps-more"), Sense::click())
                .clicked()
            {
                self.spot_edit.list_mode = !self.spot_edit.list_mode;
                self.spot_edit.release();
                self.spot_scroll = 0.0;
                self.selected = 0;
                self.spot_list_enter = Instant::now();
                ui.ctx().request_repaint();
                return;
            }
        }
        let now_ms = motion::now();
        let (pointer, held, pressed, released, pointer_moves) = ui.input(|input| {
            (
                input.pointer.interact_pos(),
                input.pointer.primary_down(),
                input.pointer.primary_pressed(),
                input.pointer.primary_released(),
                input
                    .events
                    .iter()
                    .filter(|event| matches!(event, egui::Event::PointerMoved(_)))
                    .count(),
            )
        });
        let local_pointer = pointer.map(|point| {
            let point = (point - r.min) / state.scale;
            [point.x, point.y]
        });
        if can_arrange {
            if let Some(point) = local_pointer {
                if self.spot_edit.update_pointer(point, held, now_ms) {
                    ui.ctx().request_repaint();
                }
                if let Some(dragged) = self
                    .spot_edit
                    .dragged
                    .clone()
                    .filter(|_| held && pointer_moves > 0)
                {
                    self.spot_scroll = spotlight_edit::drag_scroll(
                        self.spot_scroll,
                        point[1],
                        list_top,
                        list_height,
                        content_height,
                        pointer_moves,
                    );
                    if let Some(target) = spotlight_edit::nearest_cell(
                        grid,
                        [point[0], point[1] - list_top + self.spot_scroll],
                    ) {
                        let ids: Vec<_> = results.iter().map(|app| app.id.clone()).collect();
                        if let Some(order) = spotlight_edit::reorder(&ids, &dragged, target) {
                            self.settings.app_order = order;
                            self.spot_edit.mark_reordered();
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
        }
        let editing = self.spot_edit.active && can_arrange;
        if editing || (self.spot_edit.is_pressed() && held) {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        let keys = [
            (egui::Key::ArrowDown, Direction::Down),
            (egui::Key::ArrowUp, Direction::Up),
            (egui::Key::ArrowLeft, Direction::Left),
            (egui::Key::ArrowRight, Direction::Right),
        ];
        let mut navigated = false;
        for (key, direction) in keys {
            if !editing
                && ui.input(|i| i.key_pressed(key))
                && (grid_mode || matches!(direction, Direction::Up | Direction::Down))
            {
                self.selected = if grid_mode {
                    layout::navigate_grid(self.selected, count, direction).unwrap_or(0)
                } else {
                    let max = search
                        .rows
                        .iter()
                        .filter_map(|r| r.index)
                        .max()
                        .unwrap_or(0);
                    if direction == Direction::Down {
                        (self.selected + 1).min(max)
                    } else {
                        self.selected.saturating_sub(1)
                    }
                };
                navigated = true;
            }
        }
        if navigated {
            let cell = if grid_mode {
                grid.cell(self.selected)
            } else {
                search
                    .rows
                    .iter()
                    .find(|r| r.index == Some(self.selected))
                    .map(|r| r.bounds)
                    .unwrap_or_default()
            };
            self.spot_scroll =
                layout::reveal_selected(self.spot_scroll, cell, list_height, content_height);
        }
        if !editing && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if let Some(app) = results.get(self.selected) {
                self.launch(&app.id);
                self.transition.set_visible(false, self.reduced);
            }
        }
        if empty {
            return;
        }
        ui.painter().line_segment(
            [pos(20.0, 56.5), pos(width - 20.0, 56.5)],
            Stroke::new(state.scale, fg.gamma_multiply(state.fade * 0.1)),
        );
        if apps_mode {
            let mut x = 16.0;
            for category in catalog::AppCategory::ALL {
                let title = category.label();
                let font = FontId::proportional(12.0 * state.scale);
                let galley = ui.painter().layout_no_wrap(title.into(), font, secondary);
                let w = galley.size().x / state.scale + 26.0;
                if x + w > width - 12.0 {
                    break;
                }
                let chip = rect(x, 66.0, w, 24.0);
                let active = self.spot_category == Some(category);
                ui.painter().rect_filled(
                    chip,
                    12,
                    if active {
                        Color32::from_rgba_unmultiplied(10, 115, 237, (217.0 * state.fade) as u8)
                    } else if self.settings.dark {
                        Color32::from_white_alpha((18.0 * state.fade) as u8)
                    } else {
                        Color32::from_white_alpha((97.0 * state.fade) as u8)
                    },
                );
                colored_text(
                    ui,
                    chip.center(),
                    Align2::CENTER_CENTER,
                    title,
                    12.0 * state.scale,
                    if active {
                        Color32::WHITE.gamma_multiply(state.fade)
                    } else {
                        secondary
                    },
                );
                if ui
                    .interact(
                        chip,
                        egui::Id::new(("category", category.index())),
                        Sense::click(),
                    )
                    .clicked()
                {
                    self.spot_category = if active { None } else { Some(category) };
                    self.selected = 0;
                    self.spot_scroll = 0.0;
                    self.spot_list_enter = Instant::now();
                }
                x += w + 8.0;
            }
        }
        let clip = Rect::from_min_max(pos(1.0, list_top), pos(width - 1.0, height - 1.0));
        if clip.height() <= 0.0 {
            return;
        }
        if ui.input(|i| i.pointer.hover_pos().is_some_and(|p| clip.contains(p))) {
            let wheel = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| {
                        if let egui::Event::MouseWheel { unit, delta, .. } = e {
                            Some(match unit {
                                egui::MouseWheelUnit::Line => delta.y * 72.0,
                                egui::MouseWheelUnit::Point => delta.y,
                                egui::MouseWheelUnit::Page => delta.y * list_height,
                            })
                        } else {
                            None
                        }
                    })
                    .sum::<f32>()
            });
            if wheel != 0.0 {
                self.spot_scroll =
                    (self.spot_scroll - wheel).clamp(0.0, (content_height - list_height).max(0.0));
                ui.ctx().request_repaint();
            }
        }
        let list_in = if self.reduced {
            1.0
        } else {
            motion::ease((self.spot_list_enter.elapsed().as_secs_f32() / 0.240).min(1.0))
        };
        if list_in < 0.999 {
            ui.ctx().request_repaint();
        }
        let scroll_now = self.spot_motion.scroll;
        let content_pos = |bounds: Bounds| {
            rect(
                bounds.x,
                list_top + bounds.y - scroll_now + (1.0 - list_in) * 10.0,
                bounds.width,
                bounds.height,
            )
        };
        let alpha = state.fade * list_in;
        let mut cells_moving = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(clip), |ui| {
            ui.set_clip_rect(clip.intersect(ui.clip_rect()));
            if browse_mode {
                let background =
                    ui.interact(clip, egui::Id::new("apps-background"), Sense::click());
                if background.clicked() || (pressed && background.is_pointer_button_down_on()) {
                    self.spot_edit.end();
                }
                background.context_menu(|ui| self.apps_edit_menu(ui, can_arrange));
            }
            if count == 0 {
                colored_text(
                    ui,
                    clip.center(),
                    Align2::CENTER_CENTER,
                    "没有找到应用程序",
                    14.0 * state.scale,
                    secondary,
                );
                return;
            }
            if grid_mode {
                for (i, app) in results.iter().enumerate() {
                    let target = grid.cell(i);
                    let (animated, moving) = self.spot_edit.cell(&app.id, target, dt, self.reduced);
                    cells_moving |= moving;
                    let cell = content_pos(animated);
                    if !cell.intersects(clip) {
                        continue;
                    }
                    let displaced = |mut bounds: Bounds| {
                        bounds.x += animated.x - target.x;
                        bounds.y += animated.y - target.y;
                        content_pos(bounds)
                    };
                    let icon = displaced(grid.icon(i));
                    let dragged = self.spot_edit.dragged.as_deref() == Some(app.id.as_str());
                    let edit = self.spot_edit.active && can_arrange;
                    let angle = if edit {
                        self.spot_edit.angle(i, now_ms, self.reduced)
                    } else {
                        0.0
                    };
                    if i == self.selected && !edit {
                        ui.painter().rect_filled(
                            cell.shrink2(vec2(6.0, 4.0) * state.scale),
                            16,
                            fg.gamma_multiply(0.10 * alpha),
                        );
                    }
                    if !dragged {
                        self.icon_rotated(ui, app, icon, alpha, angle);
                        let label = displaced(grid.label(i));
                        let galley = ui.painter().layout_no_wrap(
                            short_name(&app.name, 12),
                            FontId::proportional(12.5 * state.scale),
                            fg.gamma_multiply(alpha),
                        );
                        let label_pos = label.center() - galley.size() * 0.5;
                        ui.painter().add(
                            egui::epaint::TextShape::new(
                                rotate_about(label_pos, icon.center(), angle),
                                galley,
                                fg.gamma_multiply(alpha),
                            )
                            .with_angle(angle),
                        );
                    }
                    let response = ui.interact(
                        cell,
                        egui::Id::new(("app", &app.id)),
                        if can_arrange {
                            Sense::click_and_drag()
                        } else {
                            Sense::click()
                        },
                    );
                    if can_arrange && app_pressed(&response, pressed) {
                        if let Some(point) = local_pointer {
                            self.spot_edit
                                .press(&app.id, point, self.selected == i, now_ms);
                            if !edit {
                                self.selected = i;
                            }
                            ui.ctx().request_repaint_after(Duration::from_millis(16));
                        }
                    }
                    let was_selected = if can_arrange {
                        self.spot_edit.was_selected(&app.id)
                    } else {
                        self.selected == i
                    };
                    match app_click(&response, was_selected, edit) {
                        AppClick::Open => {
                            self.launch(&app.id);
                            self.transition.set_visible(false, self.reduced);
                        }
                        AppClick::Select => {
                            self.selected = i;
                            self.spot_scroll = layout::reveal_selected(
                                self.spot_scroll,
                                grid.cell(i),
                                list_height,
                                content_height,
                            );
                        }
                        AppClick::None => {}
                    }
                    if edit && !dragged {
                        let center = rotate_about(
                            icon.left_top() + vec2(7.0, 7.0) * state.scale,
                            icon.center(),
                            angle,
                        );
                        ui.painter().circle_filled(
                            center,
                            10.0 * state.scale,
                            Color32::from_rgba_unmultiplied(77, 77, 82, (242.0 * alpha) as u8),
                        );
                        ui.painter().circle_stroke(
                            center,
                            10.0 * state.scale,
                            Stroke::new(
                                1.2 * state.scale,
                                Color32::WHITE.gamma_multiply(0.95 * alpha),
                            ),
                        );
                        let rotation = egui::emath::Rot2::from_angle(angle);
                        for diagonal in [-1.0, 1.0] {
                            let delta = rotation * vec2(4.0, 4.0 * diagonal) * state.scale;
                            ui.painter().line_segment(
                                [center - delta, center + delta],
                                Stroke::new(
                                    1.8 * state.scale,
                                    Color32::WHITE.gamma_multiply(0.95 * alpha),
                                ),
                            );
                        }
                        let hide = ui.interact(
                            Rect::from_center_size(center, vec2(28.0, 28.0) * state.scale),
                            egui::Id::new(("hide-app", &app.id)),
                            Sense::click(),
                        );
                        if hide.clicked() {
                            self.hide_spot_app(&app.id);
                        }
                    }
                    self.app_context(response, app);
                }
                if let Some(app) = self
                    .spot_edit
                    .dragged
                    .as_ref()
                    .and_then(|id| results.iter().find(|app| &app.id == id))
                {
                    if let Some(pointer) = pointer {
                        let size = layout::ICON_SIZE * 1.12 * state.scale;
                        self.icon(
                            ui,
                            app,
                            Rect::from_center_size(pointer, vec2(size, size)),
                            alpha,
                        );
                    }
                }
            } else {
                for row in &search.rows {
                    let r = content_pos(row.bounds);
                    if !r.intersects(clip) {
                        continue;
                    }
                    if row.kind == ResultKind::Header {
                        colored_text(
                            ui,
                            r.left_center() + vec2(10.0, 0.0),
                            Align2::LEFT_CENTER,
                            "应用程序",
                            12.0 * state.scale,
                            secondary,
                        );
                        if search.has_more {
                            let more = Rect::from_min_max(
                                r.right_top() - vec2(76.0 * state.scale, 0.0),
                                r.right_bottom(),
                            );
                            colored_text(
                                ui,
                                more.center(),
                                Align2::CENTER_CENTER,
                                "显示更多",
                                11.0 * state.scale,
                                secondary,
                            );
                            if ui
                                .interact(more, egui::Id::new("show-more-results"), Sense::click())
                                .clicked()
                            {
                                self.spot_more = true;
                            }
                        }
                        continue;
                    }
                    let Some(index) = row.index else {
                        continue;
                    };
                    let app = &results[index];
                    let selected = index == self.selected;
                    if selected {
                        ui.painter().rect_filled(
                            r,
                            if row.kind == ResultKind::Card { 16 } else { 9 },
                            if self.settings.dark {
                                Color32::from_white_alpha((31.0 * alpha) as u8)
                            } else {
                                Color32::from_black_alpha((23.0 * alpha) as u8)
                            },
                        );
                    }
                    let size = if row.kind == ResultKind::Card {
                        40.0
                    } else {
                        26.0
                    } * state.scale;
                    let icon = Rect::from_center_size(
                        r.left_center() + vec2((size / 2.0) + 10.0 * state.scale, 0.0),
                        vec2(size, size),
                    );
                    self.icon(ui, app, icon, alpha);
                    colored_text(
                        ui,
                        r.left_center() + vec2(size + 22.0 * state.scale, 0.0),
                        Align2::LEFT_CENTER,
                        &app.name,
                        14.0 * state.scale,
                        fg.gamma_multiply(alpha),
                    );
                    let response =
                        ui.interact(r, egui::Id::new(("search-result", &app.id)), Sense::click());
                    match app_click(&response, self.selected == index, false) {
                        AppClick::Open => {
                            self.launch(&app.id);
                            self.transition.set_visible(false, self.reduced);
                        }
                        AppClick::Select => {
                            self.selected = index;
                            self.spot_scroll = layout::reveal_selected(
                                self.spot_scroll,
                                row.bounds,
                                list_height,
                                content_height,
                            );
                        }
                        AppClick::None => {}
                    }
                    self.app_context(response, app);
                }
            }
        });
        self.spot_edit.finish_frame(cells_moving);
        if cells_moving {
            ui.ctx().request_repaint();
        }
        if released || (!held && self.spot_edit.is_pressed()) {
            self.spot_edit.release();
        }
        if self.spot_edit.take_save_pending() {
            self.save();
        }
    }
    fn hide_spot_app(&mut self, id: &str) {
        if !self.settings.hidden_apps.iter().any(|hidden| hidden == id) {
            self.settings.hidden_apps.push(id.into());
            self.save();
        }
    }

    fn apps_edit_menu(&mut self, ui: &mut egui::Ui, can_arrange: bool) {
        let active = self.spot_edit.active;
        if ui
            .add_enabled(
                active || can_arrange,
                egui::Button::new(if active {
                    "完成编辑"
                } else {
                    "编辑应用程序"
                }),
            )
            .clicked()
        {
            if active {
                self.spot_edit.end();
            } else {
                self.spot_edit.begin(motion::now());
            }
            ui.close();
        }
        if ui
            .add_enabled(
                !self.settings.app_order.is_empty(),
                egui::Button::new("按名称排序"),
            )
            .clicked()
        {
            self.settings.app_order.clear();
            self.save();
            ui.close();
        }
        if !self.settings.hidden_apps.is_empty() {
            ui.menu_button("恢复显示", |ui| {
                let hidden: Vec<_> = self
                    .settings
                    .hidden_apps
                    .iter()
                    .filter_map(|id| self.apps.iter().find(|app| &app.id == id))
                    .take(40)
                    .map(|app| (app.id.clone(), app.name.clone()))
                    .collect();
                for (id, name) in hidden {
                    if ui.button(name).clicked() {
                        self.settings.hidden_apps.retain(|hidden| hidden != &id);
                        self.save();
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("全部恢复").clicked() {
                    self.settings.hidden_apps.clear();
                    self.save();
                    ui.close();
                }
            });
        }
    }
    fn app_context(&mut self, response: egui::Response, app: &Application) {
        response.context_menu(|ui| {
            if ui.button("打开").clicked() {
                self.launch(&app.id);
                self.transition.set_visible(false, self.reduced);
                ui.close();
            }
            if ui.button("固定到 Dock").clicked() {
                let pins = self.settings.pins.get_or_insert_with(Vec::new);
                if !pins.contains(&app.id) {
                    pins.push(app.id.clone());
                }
                self.save();
                ui.close();
            }
            if self.transition.panel == Panel::Apps && ui.button("从应用程序列表隐藏").clicked()
            {
                self.hide_spot_app(&app.id);
                ui.close();
            }
        });
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppClick {
    None,
    Select,
    Open,
}
// Native event loops may deliver a complete click in one frame. In that case
// the button is already up, but the accepted click still identifies its target.
fn app_pressed(response: &egui::Response, pressed: bool) -> bool {
    pressed && (response.is_pointer_button_down_on() || response.clicked())
}
/// shell/src/spotlight.rs:3988–4019,4098: the first click selects;
/// clicking that selection again opens it, even beyond the double-click time.
/// Grid presses retain the selection from before pointer-down for long-press
/// editing. egui's global double-click count must not open a different item.
fn app_click(response: &egui::Response, was_selected: bool, editing: bool) -> AppClick {
    if editing || !response.clicked() {
        return AppClick::None;
    }
    let mut selected = was_selected;
    let mut action = if selected {
        AppClick::Open
    } else {
        AppClick::Select
    };
    // Native rendering may batch several complete clicks into one frame. Keep
    // selection changes in event order instead of consulting egui's global
    // double/triple count: A→B selects B, while B→B opens it.
    response.ctx.input(|input| {
        for event in &input.events {
            if let egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            } = event
            {
                if response.interact_rect.contains(*pos) {
                    action = if selected {
                        AppClick::Open
                    } else {
                        AppClick::Select
                    };
                    selected = true;
                } else {
                    selected = false;
                    action = AppClick::None;
                }
            }
        }
    });
    action
}
fn rotate_about(point: egui::Pos2, center: egui::Pos2, angle: f32) -> egui::Pos2 {
    center + egui::emath::Rot2::from_angle(angle) * (point - center)
}
fn colored_text(
    ui: &egui::Ui,
    position: egui::Pos2,
    align: Align2,
    value: &str,
    size: f32,
    color: Color32,
) {
    ui.painter()
        .text(position, align, value, FontId::proportional(size), color);
}

#[cfg(test)]
mod click_tests {
    use super::*;

    struct Harness {
        ctx: egui::Context,
        selected: usize,
        edit: spotlight_edit::EditState,
        opened: Vec<usize>,
        grid: bool,
        global_double: bool,
        global_triple: bool,
        repeat_layout: bool,
    }
    impl Harness {
        fn new(grid: bool) -> Self {
            let mut h = Self {
                ctx: egui::Context::default(),
                selected: 0,
                edit: spotlight_edit::EditState::default(),
                opened: Vec::new(),
                grid,
                global_double: false,
                global_triple: false,
                repeat_layout: false,
            };
            h.frame(0.0, vec![]);
            h
        }
        fn frame(&mut self, time: f64, events: Vec<egui::Event>) {
            let input = egui::RawInput {
                time: Some(time),
                events,
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 200.0))),
                ..Default::default()
            };
            let _ = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for index in 0..3 {
                        let id = format!("app-{index}");
                        let response = ui.interact(
                            Rect::from_min_size(
                                pos2(10.0 + index as f32 * 120.0, 20.0),
                                vec2(100.0, 100.0),
                            ),
                            egui::Id::new(&id),
                            if self.grid {
                                Sense::click_and_drag()
                            } else {
                                Sense::click()
                            },
                        );
                        if self.grid
                            && app_pressed(&response, ui.input(|i| i.pointer.primary_pressed()))
                        {
                            let point = ui.input(|i| i.pointer.interact_pos().unwrap());
                            self.edit.press(
                                &id,
                                [point.x, point.y],
                                self.selected == index,
                                time * 1000.0,
                            );
                            if !self.edit.active {
                                self.selected = index;
                            }
                        }
                        let was_selected = if self.grid {
                            self.edit.was_selected(&id)
                        } else {
                            self.selected == index
                        };
                        self.global_double |= response.double_clicked();
                        self.global_triple |= response.triple_clicked();
                        match app_click(&response, was_selected, self.edit.active) {
                            AppClick::Open => self.opened.push(index),
                            AppClick::Select => self.selected = index,
                            AppClick::None => {}
                        }
                    }
                    if ui.input(|i| i.pointer.primary_released()) {
                        self.edit.release();
                    }
                    if self.repeat_layout && ctx.current_pass_index() == 0 {
                        ctx.request_discard("exercise repeated app layout");
                    }
                });
            });
        }
        fn click(&mut self, time: f64, index: usize) {
            let point = pos2(60.0 + index as f32 * 120.0, 60.0);
            for (offset, pressed) in [(0.0, true), (0.01, false)] {
                self.frame(
                    time + offset,
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        }
    }

    #[test]
    fn grid_and_list_cross_item_fast_clicks_select_then_same_item_opens() {
        for grid in [false, true] {
            let mut h = Harness::new(grid);
            h.click(1.0, 1);
            h.click(1.1, 2);
            assert!(
                h.global_double,
                "fixture reproduces old double-click bypass"
            );
            assert_eq!(h.selected, 2);
            assert!(h.opened.is_empty());
            h.click(1.2, 2);
            assert!(h.global_triple);
            assert_eq!(h.opened, [2]);
        }
    }
    #[test]
    fn selected_app_opens_after_delay_but_edit_mode_never_opens() {
        for grid in [false, true] {
            let mut h = Harness::new(grid);
            h.click(1.0, 1);
            h.click(4.0, 1);
            assert_eq!(h.opened, [1]);
            h.edit.begin(5000.0);
            h.click(5.0, 1);
            h.click(5.1, 2);
            h.click(5.2, 2);
            assert_eq!(h.opened, [1]);
        }
    }

    #[test]
    fn repeated_layout_does_not_turn_first_click_into_open_or_duplicate_open() {
        for grid in [false, true] {
            let mut h = Harness::new(grid);
            h.repeat_layout = true;
            h.click(1.0, 1);
            assert!(
                h.opened.is_empty(),
                "first click only selects in repeated layout"
            );
            h.click(2.0, 1);
            assert_eq!(h.opened, [1]);
        }
    }
    #[test]
    fn same_frame_press_release_selects_then_opens_grid_item() {
        let mut h = Harness::new(true);
        let point = pos2(180.0, 60.0);
        for time in [1.0, 2.0] {
            h.frame(
                time,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert_eq!(h.opened, [1]);
    }
    #[test]
    fn batched_app_double_opens_but_cross_item_clicks_only_select() {
        for grid in [false, true] {
            for (indices, opened) in [
                (vec![1, 1], vec![1]),
                (vec![1, 2], vec![]),
                (vec![1, 2, 1], vec![]),
            ] {
                let mut h = Harness::new(grid);
                let mut events = Vec::new();
                for index in indices {
                    let point = pos2(60.0 + index as f32 * 120.0, 60.0);
                    events.push(egui::Event::PointerMoved(point));
                    for pressed in [true, false] {
                        events.push(egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        });
                    }
                }
                h.frame(1.0, events);
                assert_eq!(h.opened, opened, "grid={grid}");
            }
        }
    }
}
