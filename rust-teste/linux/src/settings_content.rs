//! Actual Settings content, laid out from apps/ajustes/src/main.rs and paginas*.rs.
//! The model owns capabilities and original keys; the parent window owns saving and platform actions.
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke};
use std::collections::HashMap;
use wacos_linux_preview::{
    motion,
    settings::Settings,
    settings_model::{self, Action, Capabilities, CustomRow, Kind, PageId, Row},
    theme::{SettingsPalette, Theme},
};

#[derive(Default)]
pub(super) struct ContentResult {
    pub changed: bool,
    pub navigate: Option<PageId>,
    pub action: Option<Action>,
}

/// The two callbacks delimit the source's transparent offscreen scene. Widgets
/// keep their normal input viewport while their pixels can scroll under chrome.
pub(super) struct ContentScene {
    pub paint_rect: Rect,
    pub begin: egui::PaintCallback,
    pub end: egui::PaintCallback,
}

#[derive(Default)]
pub(super) struct SettingsContent {
    pub capabilities: Capabilities,
    page: Option<PageId>,
    scroll: f32,
    target: f32,
    content_height: f32,
    previous_time: f64,
    scrollbar_until: f64,
    toggles: HashMap<String, (f64, bool)>,
    popup: Option<(Row, Rect)>,
    preview: Option<egui::TextureHandle>,
    symbols: HashMap<String, egui::ImageSource<'static>>,
    input_rect: Option<Rect>,
}

impl SettingsContent {
    pub(super) fn set_preview_texture(&mut self, image: egui::TextureHandle) {
        self.preview = Some(image);
    }
    pub(super) fn reset_scroll(&mut self) {
        self.scroll = 0.0;
        self.target = 0.0;
        self.popup = None;
    }
    pub(super) fn scroll_offset(&self) -> f32 {
        self.scroll
    }

    /// rect is the content viewport after the toolbar, before horizontal padding.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        settings: &mut Settings,
        page: PageId,
        theme: Theme,
        dark: bool,
        scene: Option<ContentScene>,
    ) -> ContentResult {
        self.input_rect = Some(rect);
        let paint_rect = scene.as_ref().map_or(rect, |scene| scene.paint_rect);
        if self.page != Some(page) {
            self.page = Some(page);
            self.reset_scroll();
        }
        let mut result = ContentResult::default();
        let now = ui.input(|i| i.time);
        let dt = ((now - self.previous_time) * 1000.0).clamp(1.0, 60.0) as f32;
        self.previous_time = now;
        let max_scroll = (self.content_height - rect.height()).max(0.0);
        if self.popup.is_none() && ui.rect_contains_pointer(rect) {
            let delta = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::MouseWheel {
                            unit,
                            delta,
                            modifiers,
                        } if !modifiers.ctrl && !modifiers.command => Some(match unit {
                            egui::MouseWheelUnit::Line => delta.y * 48.0,
                            egui::MouseWheelUnit::Point => delta.y,
                            egui::MouseWheelUnit::Page => delta.y * (rect.height() - 40.0),
                        }),
                        _ => None,
                    })
                    .sum::<f32>()
            });
            if delta != 0.0 {
                self.target = (self.target - delta).clamp(0.0, max_scroll);
                self.scrollbar_until = now + 0.9;
            }
        }
        if (self.target - self.scroll).abs() < 0.5 {
            self.scroll = self.target;
        } else {
            self.scroll += (self.target - self.scroll) * (1.0 - 0.55_f32.powf(dt / 15.0));
            ui.ctx().request_repaint();
        }
        let accent = accent(settings, dark);
        let palette = theme
            .modern_palette(dark, true, rgba_array(accent))
            .unwrap_or_else(|| {
                Theme::Sequoia
                    .modern_palette(false, true, rgba_array(accent))
                    .unwrap()
            });
        let pal = Paint::new(palette, accent, dark);
        let model = settings_model::page(page, settings, theme, &self.capabilities);
        let golden = theme == Theme::GoldenGate;
        let leopard = theme == Theme::Leopard;
        let x0 = rect.left() + if golden { 21.0 } else { 20.0 };
        let x1 = rect.right() - if golden { 20.5 } else { 20.0 };
        let top = rect.top()
            + if golden {
                12.5
            } else if leopard {
                18.0
            } else {
                6.0
            };
        let density = ui.ctx().pixels_per_point();
        let mut y = top - (self.scroll * density).round() / density;
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("settings-content", page))
                .max_rect(rect),
        );
        body.set_clip_rect(paint_rect.intersect(ui.clip_rect()));
        if let Some(scene) = &scene {
            ui.painter().add(scene.begin.clone());
        }
        for (gi, group) in model.groups.iter().enumerate() {
            if leopard {
                if gi > 0 {
                    y += 8.0;
                    body.painter().line_segment(
                        [pos2(x0, y), pos2(x1, y)],
                        Stroke::new(1.0, Color32::from_black_alpha(36)),
                    );
                    body.painter().line_segment(
                        [pos2(x0, y + 1.0), pos2(x1, y + 1.0)],
                        Stroke::new(1.0, Color32::from_white_alpha(178)),
                    );
                    y += 12.0;
                }
            } else if golden && !group.title.is_empty() && group.subtitle.is_empty() {
                if gi > 0 {
                    draw_text(
                        &body,
                        Rect::from_min_max(pos2(x0 + 10.0, y + 30.5), pos2(x1 - 10.0, y + 48.5)),
                        group.title,
                        13.0,
                        pal.text,
                        Align2::LEFT_CENTER,
                        false,
                    );
                    y += 57.5;
                } else {
                    draw_text(
                        &body,
                        Rect::from_min_size(pos2(x0 + 10.0, y), vec2(x1 - x0 - 20.0, 18.0)),
                        group.title,
                        13.0,
                        pal.text,
                        Align2::LEFT_CENTER,
                        false,
                    );
                    y += 25.0;
                }
            } else {
                if gi > 0 {
                    y += if golden { 10.5 } else { 11.0 };
                }
                if (!group.title.is_empty() || !group.subtitle.is_empty()) && gi > 0 {
                    y += 10.0;
                }
            }
            if !(golden && !group.title.is_empty() && group.subtitle.is_empty()) {
                if !group.title.is_empty() {
                    draw_text(
                        &body,
                        Rect::from_min_size(
                            pos2(x0 + if leopard { 0.0 } else { 10.0 }, y),
                            vec2(x1 - x0 - 20.0, 18.0),
                        ),
                        group.title,
                        13.0,
                        pal.text,
                        Align2::LEFT_CENTER,
                        false,
                    );
                    y += if leopard { 22.0 } else { 18.0 };
                }
                if !group.subtitle.is_empty() {
                    let h = text_height(&body, group.subtitle, 11.0, x1 - x0 - 20.0);
                    draw_text(
                        &body,
                        Rect::from_min_size(pos2(x0 + 10.0, y), vec2(x1 - x0 - 20.0, h + 2.0)),
                        group.subtitle,
                        11.0,
                        pal.secondary,
                        Align2::LEFT_TOP,
                        true,
                    );
                    y += h + 2.0;
                }
                if !leopard && (!group.title.is_empty() || !group.subtitle.is_empty()) {
                    y += 7.0;
                }
            }
            let heights: Vec<f32> = group
                .rows
                .iter()
                .map(|row| row_height(&body, row, x1 - x0, theme))
                .collect();
            let height: f32 = heights.iter().sum();
            let bounds = Rect::from_min_size(pos2(x0, y), vec2(x1 - x0, height));
            if group.boxed && !leopard && bounds.intersects(paint_rect) {
                body.painter()
                    .rect_filled(bounds, theme.metrics().group_radius, pal.group);
                if theme == Theme::Sequoia {
                    body.painter().rect_stroke(
                        bounds.shrink(0.5),
                        8.0,
                        Stroke::new(1.0, pal.group_line),
                        egui::StrokeKind::Middle,
                    );
                }
            }
            for (ri, (row, height)) in group.rows.iter().zip(heights).enumerate() {
                let rr = Rect::from_min_size(pos2(x0, y), vec2(x1 - x0, height));
                if rr.intersects(paint_rect) {
                    if ri > 0 && group.boxed && !row.no_line && !leopard {
                        body.painter().line_segment(
                            [pos2(x0 + 10.0, y), pos2(x1 - 10.0, y)],
                            Stroke::new(1.0, pal.line),
                        );
                    }
                    self.row(&mut body, rr, row, settings, theme, &pal, now, &mut result);
                }
                y += height;
            }
        }
        self.content_height = y + self.scroll - top + 20.0 + (top - rect.top());
        let max_scroll = (self.content_height - rect.height()).max(0.0);
        self.target = self.target.clamp(0.0, max_scroll);
        self.scroll = self.scroll.clamp(0.0, max_scroll);
        if let Some(scene) = scene {
            ui.painter().add(scene.end);
        }
        // Scrollbar and popup are chrome, not part of the blurred row scene.
        body.set_clip_rect(rect.intersect(ui.clip_rect()));
        if max_scroll > 0.0 {
            let hover = ui.input(|i| {
                i.pointer
                    .hover_pos()
                    .is_some_and(|p| p.x > rect.right() - 14.0 && rect.contains(p))
            });
            let track = Rect::from_min_max(
                pos2(rect.right() - 13.0, rect.top() + 4.0),
                pos2(rect.right() - 2.0, rect.bottom() - 4.0),
            );
            let thumb_h = (track.height() * rect.height() / self.content_height).max(28.0);
            let thumb_y = track.top() + self.scroll / max_scroll * (track.height() - thumb_h);
            let thumb = Rect::from_min_size(
                pos2(rect.right() - if hover { 11.0 } else { 9.0 }, thumb_y),
                vec2(if hover { 7.0 } else { 5.0 }, thumb_h),
            );
            let response = body.interact(
                track,
                egui::Id::new("settings-scrollbar"),
                Sense::click_and_drag(),
            );
            if response.dragged() || response.clicked() {
                if let Some(p) = response.interact_pointer_pos() {
                    self.target = ((p.y - track.top() - thumb_h / 2.0)
                        / (track.height() - thumb_h)
                        * max_scroll)
                        .clamp(0.0, max_scroll);
                    self.scroll = self.target;
                    self.scrollbar_until = now + 0.9;
                }
            }
            if hover
                || response.dragged()
                || now < self.scrollbar_until
                || settings.value("scrollbars", "scrolling") == "always"
            {
                if hover {
                    body.painter().rect_filled(
                        track,
                        5.5,
                        if dark {
                            Color32::from_white_alpha(20)
                        } else {
                            Color32::from_black_alpha(13)
                        },
                    );
                }
                body.painter().rect_filled(
                    thumb,
                    thumb.width() / 2.0,
                    if dark {
                        Color32::from_white_alpha(if hover { 128 } else { 97 })
                    } else {
                        Color32::from_black_alpha(if hover { 115 } else { 89 })
                    },
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(950));
            }
        }
        self.popup(ui, settings, theme, &pal, &mut result);
        result
    }

    fn hit_rect(&self, rect: Rect) -> Rect {
        rect.intersect(self.input_rect.unwrap_or(Rect::EVERYTHING))
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        row: &Row,
        settings: &mut Settings,
        theme: Theme,
        pal: &Paint,
        now: f64,
        result: &mut ContentResult,
    ) {
        if row.kind == Kind::Value && row.key.is_none() {
            draw_text(
                ui,
                Rect::from_min_max(rect.min + vec2(10.0, 9.0), rect.max - vec2(10.0, 0.0)),
                row.label,
                11.0,
                pal.secondary,
                Align2::LEFT_TOP,
                true,
            );
            return;
        }
        if row.kind == Kind::Custom {
            self.custom(ui, rect, row, settings, theme, pal, result);
            return;
        }
        let enabled = row.enabled;
        let ink = pal.text.gamma_multiply(if enabled { 1.0 } else { 0.45 });
        let left = rect.left() + 10.0 + if row.icon != 0 { 32.0 } else { 0.0 };
        let mut label_right = rect.right() - 10.0;
        let id = egui::Id::new(("settings-row", self.page, row.id));
        let key = row.key.unwrap_or(row.id);
        if row.icon != 0 {
            self.row_icon(
                ui,
                Rect::from_center_size(
                    pos2(
                        rect.left() + 21.0,
                        if row.detail.is_empty() {
                            rect.center().y
                        } else {
                            rect.top() + 21.0
                        },
                    ),
                    vec2(22.0, 22.0),
                ),
                row,
                enabled,
            );
        }
        let mut clickable = None;
        match row.kind {
            Kind::Toggle => {
                let on = settings.enabled(key, row.fallback == "1");
                let response = ui.interact(self.hit_rect(rect), id, Sense::click());
                if enabled && response.clicked() {
                    set(settings, key, if on { "0" } else { "1" }, result);
                    self.toggles.insert(key.into(), (now, !on));
                }
                let on = settings.enabled(key, row.fallback == "1");
                let t = if let Some(&(start, _)) = self.toggles.get(key) {
                    let ms = ((now - start) * 1000.0) as f32;
                    if ms < 450.0 {
                        ui.ctx().request_repaint();
                    }
                    if matches!(theme, Theme::Tahoe | Theme::GoldenGate) {
                        if ms >= 450.0 {
                            1.0
                        } else {
                            motion::spring(ms / 1000.0, 0.44, 0.74)
                        }
                    } else {
                        1.0 - (1.0 - (ms / 150.0).min(1.0)).powi(2)
                    }
                } else {
                    1.0
                };
                toggle(ui, rect, on, t, theme, pal, enabled);
                label_right -= if matches!(theme, Theme::Tahoe | Theme::GoldenGate) {
                    50.0
                } else {
                    40.0
                };
                clickable = Some(response);
            }
            Kind::Slider => {
                let track = slider_track(ui, row, rect, theme);
                label_right = track.left() - 30.0;
                let response = ui.interact(
                    self.hit_rect(track.expand2(vec2(10.0, rect.height() / 2.0))),
                    id,
                    if enabled {
                        Sense::click_and_drag()
                    } else {
                        Sense::hover()
                    },
                );
                let mut v = settings.number(key, row.default).clamp(row.min, row.max);
                if enabled && (response.dragged() || response.clicked() || response.drag_stopped())
                {
                    if let Some(p) = response.interact_pointer_pos() {
                        let inset = if row.gg { 10.0 } else { 0.0 };
                        let mut fraction = ((p.x - track.left() - inset)
                            / (track.width() - 2.0 * inset))
                            .clamp(0.0, 1.0);
                        let def = (row.default - row.min) / (row.max - row.min);
                        if row.has_default && (fraction - def).abs() * track.width() <= 6.0 {
                            fraction = def;
                        }
                        v = row.min + fraction * (row.max - row.min);
                        let value = if row.max <= 1.0 {
                            format!("{v:.2}")
                        } else {
                            format!("{:.0}", v)
                        };
                        set(settings, key, &value, result);
                    }
                }
                slider(
                    ui,
                    row,
                    rect,
                    track,
                    v,
                    response.is_pointer_button_down_on(),
                    theme,
                    pal,
                    enabled,
                );
                clickable = Some(response);
            }
            Kind::Popup => {
                let current = row_value(settings, row);
                let value = row
                    .options
                    .iter()
                    .find(|c| c.value == current.as_str())
                    .map(|c| c.label)
                    .unwrap_or(&current);
                let text_w = text_width(ui, value, 13.0).min(rect.width() * 0.62);
                let badge = Rect::from_center_size(
                    pos2(
                        rect.right() - if row.gg { 23.25 } else { 14.0 },
                        rect.center().y,
                    ),
                    vec2(19.5, 19.5),
                );
                if matches!(theme, Theme::Tahoe | Theme::GoldenGate) || row.gg {
                    ui.painter().circle_filled(
                        badge.center(),
                        badge.width() / 2.0,
                        if pal.dark {
                            Color32::from_white_alpha(26)
                        } else {
                            Color32::from_black_alpha(if row.gg { 19 } else { 15 })
                        },
                    );
                }
                chevrons(ui, badge.center(), ink);
                let right = badge.left() - if row.gg { 13.0 } else { 6.0 };
                draw_text(
                    ui,
                    Rect::from_min_max(
                        pos2(right - text_w, rect.top()),
                        pos2(right, rect.bottom()),
                    ),
                    value,
                    13.0,
                    ink,
                    Align2::RIGHT_CENTER,
                    false,
                );
                label_right = right - text_w - 12.0;
                if row.id == "cor_pastas" || row.id == "realce_texto" {
                    let center = pos2(right - text_w - 16.5, rect.center().y);
                    let index = settings
                        .number(key, if row.id == "cor_pastas" { -1.0 } else { 0.0 })
                        as i32;
                    let cols = if row.id == "cor_pastas" {
                        &[
                            0xFF453A, 0xFF9F0A, 0xFFD60A, 0x30D158, 0x64D2FF, 0x0A84FF, 0xBF5AF2,
                            0xFF375F, 0x8E8E93,
                        ][..]
                    } else {
                        &[
                            0, 0x007AFF, 0x953D96, 0xF74F9E, 0xE0383E, 0xF7821B, 0xFFC726,
                            0x62BA46, 0x989898,
                        ][..]
                    };
                    if row.id == "realce_texto" && index == 0 {
                        color_wheel(ui.painter(), center, 8.0);
                    } else {
                        ui.painter().circle_filled(
                            center,
                            8.0,
                            if index < 0 {
                                pal.accent
                            } else {
                                hex(cols[index.clamp(0, 8) as usize])
                            }
                            .gamma_multiply(if enabled {
                                1.0
                            } else {
                                0.45
                            }),
                        );
                    }
                    label_right -= 25.0;
                }
                let popup_hit = Rect::from_min_max(
                    pos2(
                        if row.gg {
                            right - text_w - 26.5
                        } else {
                            rect.right() - 40.0 - text_w
                        },
                        rect.top(),
                    ),
                    pos2(rect.right() - if row.gg { 8.0 } else { 4.0 }, rect.bottom()),
                );
                let response = ui.interact(self.hit_rect(popup_hit), id, Sense::click());
                if enabled && response.clicked() {
                    self.popup = Some((row.clone(), rect));
                }
                clickable = Some(response);
            }
            Kind::Link => {
                chevron_right(ui, pos2(rect.right() - 13.0, rect.center().y), ink);
                let response = ui.interact(self.hit_rect(rect), id, Sense::click());
                if enabled && response.clicked() {
                    result.navigate = row.target;
                    result.action = row.action;
                }
                clickable = Some(response);
                label_right -= 24.0;
            }
            Kind::Button => {
                let capsule = matches!(theme, Theme::Tahoe | Theme::GoldenGate);
                let w = (text_width(ui, row.button, 13.0) + if capsule { 28.0 } else { 22.0 })
                    .max(60.0);
                let button = Rect::from_center_size(
                    pos2(rect.right() - 10.0 - w / 2.0, rect.center().y),
                    vec2(w, if capsule { 24.0 } else { 22.0 }),
                );
                ui.painter().rect_filled(
                    button,
                    if capsule { 12.0 } else { 5.5 },
                    if capsule {
                        if pal.dark {
                            Color32::from_white_alpha(31)
                        } else {
                            Color32::from_black_alpha(18)
                        }
                    } else {
                        pal.control.gamma_multiply(if enabled { 1.0 } else { 0.5 })
                    },
                );
                draw_text(
                    ui,
                    button,
                    row.button,
                    13.0,
                    ink,
                    Align2::CENTER_CENTER,
                    false,
                );
                let response = ui.interact(self.hit_rect(button), id, Sense::click());
                if enabled && response.clicked() {
                    result.action = row.action;
                }
                clickable = Some(response);
                label_right = button.left() - 10.0;
            }
            Kind::Value => {
                let value = settings.value(key, row.fallback);
                let width = text_width(ui, value, 13.0).min(rect.width() * 0.62);
                draw_text(
                    ui,
                    Rect::from_min_max(
                        pos2(rect.right() - 11.0 - width, rect.top()),
                        pos2(rect.right() - 10.0, rect.bottom()),
                    ),
                    value,
                    13.0,
                    pal.secondary,
                    Align2::RIGHT_CENTER,
                    false,
                );
                label_right = rect.right() - 22.0 - width;
            }
            Kind::Custom => {}
        }
        let label = if row.detail.is_empty() {
            let bottom = if row.kind == Kind::Slider && row.has_default {
                rect.top() + theme.metrics().normal_row_height
            } else {
                rect.bottom()
            };
            Rect::from_min_max(
                pos2(left, rect.top()),
                pos2(label_right.max(left + 40.0), bottom),
            )
        } else {
            Rect::from_min_max(
                pos2(left, rect.top() + 10.0),
                pos2(label_right, rect.top() + 28.0),
            )
        };
        draw_text(ui, label, row.label, 13.0, ink, Align2::LEFT_CENTER, false);
        if !row.detail.is_empty() {
            draw_text(
                ui,
                Rect::from_min_max(
                    pos2(left, rect.top() + 29.0),
                    pos2(label_right.max(left + 100.0), rect.bottom() - 8.0),
                ),
                row.detail,
                11.0,
                pal.secondary
                    .gamma_multiply(if enabled { 1.0 } else { 0.45 }),
                Align2::LEFT_TOP,
                true,
            );
        }
        if let Some(reason) = row.disabled_reason {
            if let Some(response) = clickable {
                response.on_hover_text(reason);
            }
        }
    }

    fn popup(
        &mut self,
        ui: &egui::Ui,
        settings: &mut Settings,
        theme: Theme,
        pal: &Paint,
        result: &mut ContentResult,
    ) {
        let Some((row, anchor)) = self.popup.clone() else {
            return;
        };
        let key = row.key.unwrap_or(row.id);
        let w = row
            .options
            .iter()
            .map(|c| text_width(ui, c.label, 13.0) + 48.0)
            .fold(130.0_f32, f32::max)
            .min(360.0);
        let viewport = ui.ctx().content_rect();
        let height = row.options.len() as f32 * 26.0 + 8.0;
        let origin = pos2(
            (anchor.right() - w).clamp(
                viewport.left() + 4.0,
                (viewport.right() - w - 4.0).max(viewport.left() + 4.0),
            ),
            anchor
                .bottom()
                .min((viewport.bottom() - height - 4.0).max(viewport.top() + 4.0)),
        );
        let mut close = false;
        egui::Area::new(egui::Id::new("settings-choice-popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(origin)
            .show(ui.ctx(), |ui| {
                let rect = Rect::from_min_size(origin, vec2(w, height));
                ui.set_min_size(rect.size());
                ui.painter().rect_filled(
                    rect,
                    if theme == Theme::Leopard { 5.0 } else { 10.0 },
                    if pal.dark {
                        Color32::from_rgb(43, 43, 45)
                    } else {
                        Color32::from_rgb(248, 248, 248)
                    },
                );
                ui.painter().rect_stroke(
                    rect,
                    10.0,
                    Stroke::new(0.8, pal.line),
                    egui::StrokeKind::Inside,
                );
                for (index, option) in row.options.iter().enumerate() {
                    let r = Rect::from_min_size(
                        origin + vec2(4.0, 4.0 + index as f32 * 26.0),
                        vec2(w - 8.0, 26.0),
                    );
                    let response = ui.interact(
                        r,
                        egui::Id::new(("settings-option", row.id, index)),
                        Sense::click(),
                    );
                    if response.hovered() && option.enabled {
                        ui.painter().rect_filled(r, 5.0, pal.accent);
                    }
                    let color = if response.hovered() && option.enabled {
                        Color32::WHITE
                    } else {
                        pal.text
                            .gamma_multiply(if option.enabled { 1.0 } else { 0.4 })
                    };
                    if row_value(settings, &row) == option.value {
                        draw_text(
                            ui,
                            Rect::from_min_size(r.min, vec2(23.0, 26.0)),
                            "✓",
                            13.0,
                            color,
                            Align2::CENTER_CENTER,
                            false,
                        );
                    }
                    draw_text(
                        ui,
                        r.shrink2(vec2(24.0, 0.0)),
                        option.label,
                        13.0,
                        color,
                        Align2::LEFT_CENTER,
                        false,
                    );
                    if option.enabled && response.clicked() {
                        if row.custom == Some(CustomRow::Theme) {
                            let selected = match option.value {
                                "golden" => Theme::GoldenGate,
                                "sequoia" => Theme::Sequoia,
                                "leopard" => Theme::Leopard,
                                _ => Theme::Tahoe,
                            };
                            if settings.theme() != selected {
                                settings.set_theme(selected);
                                result.changed = true;
                            }
                        } else {
                            set(settings, key, option.value, result);
                        }
                        close = true;
                    }
                    if let Some(reason) = option.disabled_reason {
                        response.on_hover_text(reason);
                    }
                }
                if ui.input(|i| {
                    i.pointer.primary_pressed()
                        && i.pointer
                            .interact_pos()
                            .is_some_and(|p| !rect.contains(p) && !anchor.contains(p))
                        || i.key_pressed(egui::Key::Escape)
                }) {
                    close = true;
                }
            });
        if close {
            self.popup = None;
        }
    }

    fn row_icon(&mut self, ui: &egui::Ui, rect: Rect, row: &Row, enabled: bool) {
        ui.painter().rect_filled(
            rect,
            5.0,
            hex(row.icon_color).gamma_multiply(if enabled { 1.0 } else { 0.45 }),
        );
        let symbol = match row.key.unwrap_or(row.id) {
            "barra_wifi" => "wifi",
            "barra_bluetooth" => "bluetooth",
            "barra_som" => "speaker.wave.3.fill",
            "barra_spotlight" => "magnifyingglass",
            "barra_siri" => "apple.intelligence",
            "tray_mode" => "square.grid.2x2.fill",
            "relogio_curto" => "clock.arrow.trianglehead.counterclockwise.rotate.90",
            "relogio_formato" | "relogio_segundos" => "source.clock",
            "temperatura" => "source.thermometer",
            "barra_desligada" | "barra_ocultar" | "barra_altura" | "barra_vidro" => {
                "source.menubar"
            }
            "barra_tela_cheia" => "source.fullscreen",
            "logo_barra" => "source.windows",
            "barra_embaixo" => "dock.rectangle",
            "barra_todos_monitores" | "barra_gpu" => "source.displays",
            "barra_icone_estilo" => "source.color",
            "barra_icone_cinza" => "circle.lefthalf.filled",
            "transparencia" => "sparkles",
            "barra_cpu" => "cpu",
            "barra_memoria" => "memorychip",
            "barra_disco" => "externaldrive.fill",
            "barra_clima" => "cloud.sun.fill",
            "barra_privacidade" => "microphone.fill",
            _ => "slider.horizontal.3",
        };
        self.symbol(
            ui,
            symbol,
            rect.shrink(4.0),
            Color32::WHITE.gamma_multiply(if enabled { 1.0 } else { 0.45 }),
        );
    }
    fn symbol(&mut self, ui: &egui::Ui, name: &str, rect: Rect, color: Color32) {
        // Linux cannot depend on the source's Segoe private-use glyph fallback.
        // Draw the missing status glyphs as vectors; use source SVGs whenever available.
        let center = rect.center();
        let unit = rect.width().min(rect.height());
        let point = |x: f32, y: f32| center + vec2(x, y) * unit;
        let stroke = Stroke::new(unit * 0.08, color);
        // Source symbol_for() has no SVG for these rows and falls back to its
        // Segoe MDL2 private-use glyph. Preserve the glyph's meaning with a
        // dedicated vector instead of displaying a generic Settings icon.
        if name == "source.clock" {
            ui.painter().circle_stroke(center, unit * 0.40, stroke);
            ui.painter()
                .line_segment([point(0.0, -0.25), center], stroke);
            ui.painter()
                .line_segment([center, point(0.22, 0.12)], stroke);
            return;
        }
        if name == "source.thermometer" {
            ui.painter().rect_stroke(
                Rect::from_min_max(point(-0.12, -0.42), point(0.12, 0.22)),
                unit * 0.12,
                stroke,
                egui::StrokeKind::Inside,
            );
            ui.painter()
                .circle_filled(point(0.0, 0.25), unit * 0.19, color);
            ui.painter()
                .line_segment([point(0.0, -0.16), point(0.0, 0.2)], stroke);
            for y in [-0.25, -0.06, 0.13] {
                ui.painter()
                    .line_segment([point(0.22, y), point(0.37, y)], stroke);
            }
            return;
        }
        if name == "source.windows" || name == "source.color" {
            for x in [-0.40, 0.05] {
                for y in [-0.40, 0.05] {
                    ui.painter().rect_filled(
                        Rect::from_min_size(point(x, y), vec2(0.35, 0.35) * unit),
                        if name == "source.color" {
                            unit * 0.1
                        } else {
                            0.0
                        },
                        color,
                    );
                }
            }
            return;
        }
        if name == "source.menubar" {
            let r = Rect::from_min_max(point(-0.44, -0.32), point(0.44, 0.32));
            ui.painter()
                .rect_stroke(r, unit * 0.05, stroke, egui::StrokeKind::Inside);
            ui.painter()
                .line_segment([point(-0.40, -0.12), point(0.40, -0.12)], stroke);
            for x in [-0.27, -0.08, 0.25] {
                ui.painter()
                    .circle_filled(point(x, -0.22), unit * 0.035, color);
            }
            return;
        }
        if name == "source.displays" {
            for (offset, size) in [
                (vec2(-0.20, -0.18), vec2(0.60, 0.40)),
                (vec2(0.15, 0.12), vec2(0.66, 0.43)),
            ] {
                let r = Rect::from_center_size(center + offset * unit, size * unit);
                ui.painter()
                    .rect_stroke(r, unit * 0.03, stroke, egui::StrokeKind::Inside);
                ui.painter().line_segment(
                    [
                        r.center_bottom(),
                        r.center_bottom() + vec2(0.0, unit * 0.12),
                    ],
                    stroke,
                );
                ui.painter().line_segment(
                    [
                        r.center_bottom() + vec2(-unit * 0.13, unit * 0.12),
                        r.center_bottom() + vec2(unit * 0.13, unit * 0.12),
                    ],
                    stroke,
                );
            }
            return;
        }
        if name == "source.fullscreen" {
            for sx in [-1.0, 1.0] {
                for sy in [-1.0, 1.0] {
                    ui.painter().add(egui::Shape::line(
                        vec![
                            point(sx * 0.15, sy * 0.40),
                            point(sx * 0.40, sy * 0.40),
                            point(sx * 0.40, sy * 0.15),
                        ],
                        stroke,
                    ));
                }
            }
            return;
        }
        if name == "cpu" || name == "memorychip" {
            let body = if name == "cpu" {
                Rect::from_center_size(center, vec2(0.55, 0.55) * unit)
            } else {
                Rect::from_center_size(center, vec2(0.80, 0.42) * unit)
            };
            ui.painter()
                .rect_stroke(body, unit * 0.04, stroke, egui::StrokeKind::Inside);
            for i in [-0.2, 0.0, 0.2] {
                ui.painter().line_segment(
                    [
                        pos2(center.x + i * unit, body.top() - unit * 0.10),
                        pos2(center.x + i * unit, body.top()),
                    ],
                    stroke,
                );
                ui.painter().line_segment(
                    [
                        pos2(center.x + i * unit, body.bottom()),
                        pos2(center.x + i * unit, body.bottom() + unit * 0.10),
                    ],
                    stroke,
                );
                if name == "cpu" {
                    ui.painter().line_segment(
                        [
                            pos2(body.left() - unit * 0.1, center.y + i * unit),
                            pos2(body.left(), center.y + i * unit),
                        ],
                        stroke,
                    );
                    ui.painter().line_segment(
                        [
                            pos2(body.right(), center.y + i * unit),
                            pos2(body.right() + unit * 0.1, center.y + i * unit),
                        ],
                        stroke,
                    );
                }
            }
            return;
        }
        if name == "cloud.sun.fill" {
            ui.painter()
                .circle_filled(point(0.19, -0.18), unit * 0.20, color);
            ui.painter()
                .circle_filled(point(-0.15, 0.12), unit * 0.24, color);
            ui.painter()
                .circle_filled(point(0.05, 0.02), unit * 0.24, color);
            ui.painter().rect_filled(
                Rect::from_min_max(point(-0.36, 0.10), point(0.36, 0.32)),
                unit * 0.1,
                color,
            );
            return;
        }
        let source = self.symbols.entry(name.into()).or_insert_with(|| {
            let relative = if name == "bluetooth" {
                "icones/menubar/bluetooth.svg".into()
            } else {
                format!("icones/simbolos/{name}.svg")
            };
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(relative);
            let svg = std::fs::read_to_string(path)
                .unwrap_or_default()
                .replace("'black'", "'white'")
                .replace("\"black\"", "\"white\"")
                .replace("#000000", "#ffffff");
            egui::ImageSource::Bytes {
                uri: format!("bytes://settings/{name}.svg").into(),
                bytes: svg.into_bytes().into(),
            }
        });
        egui::Image::new(source.clone())
            .tint(color)
            .paint_at(ui, rect);
    }
}

struct Paint {
    text: Color32,
    secondary: Color32,
    line: Color32,
    group: Color32,
    group_line: Color32,
    control: Color32,
    accent: Color32,
    dark: bool,
}
impl Paint {
    fn new(p: SettingsPalette, accent: Color32, dark: bool) -> Self {
        Self {
            text: color(p.text),
            secondary: color(p.secondary_text),
            line: color(p.line),
            group: color(p.group),
            group_line: color(p.group_line),
            control: color(p.control),
            accent,
            dark,
        }
    }
}
fn color(c: [f32; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c[0] * 255.0) as u8,
        (c[1] * 255.0) as u8,
        (c[2] * 255.0) as u8,
        (c[3] * 255.0) as u8,
    )
}
fn rgba_array(c: Color32) -> [f32; 4] {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    [
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    ]
}
fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}
fn accent(settings: &Settings, dark: bool) -> Color32 {
    hex(match settings.value("destaque", "azul") {
        "azul" => 0x007AFF,
        "roxo" => 0x953D96,
        "rosa" => 0xF74F9E,
        "vermelho" => 0xE0383E,
        "laranja" => 0xF7821B,
        "amarelo" => 0xFCB827,
        "verde" => 0x62BA46,
        "grafite" => 0x8C8C8C,
        "lavanda" => 0x98A8D9,
        _ => {
            if dark {
                0x0A84FF
            } else {
                0x007AFF
            }
        }
    })
}
fn set(settings: &mut Settings, key: &str, value: &str, result: &mut ContentResult) {
    if settings.value(key, "") != value {
        settings.set_value(key, value.into());
        result.changed = true;
    }
}
fn text_width(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(text.into(), FontId::proportional(size), Color32::WHITE)
        .size()
        .x
}
fn text_height(ui: &egui::Ui, text: &str, size: f32, width: f32) -> f32 {
    ui.painter()
        .layout(
            text.into(),
            FontId::proportional(size),
            Color32::WHITE,
            width.max(1.0),
        )
        .size()
        .y
}
#[allow(clippy::too_many_arguments)]
fn draw_text(
    ui: &egui::Ui,
    rect: Rect,
    text: &str,
    size: f32,
    color: Color32,
    align: Align2,
    wrap: bool,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let mut job =
        egui::text::LayoutJob::simple(text.into(), FontId::proportional(size), color, rect.width());
    job.halign = align.x();
    job.wrap.max_rows = if wrap { usize::MAX } else { 1 };
    job.wrap.overflow_character = None;
    let galley = ui.painter().layout_job(job);
    let x = match align.x() {
        egui::Align::Min => rect.left(),
        egui::Align::Center => rect.center().x,
        egui::Align::Max => rect.right(),
    };
    let y = match align.y() {
        egui::Align::Min => rect.top(),
        egui::Align::Center => rect.center().y - galley.size().y / 2.0,
        egui::Align::Max => rect.bottom() - galley.size().y,
    };
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(pos2(x, y), galley, color);
}
fn row_height(ui: &egui::Ui, row: &Row, width: f32, theme: Theme) -> f32 {
    if row.height > 0.0 {
        return row.height;
    }
    if row.kind == Kind::Value && row.key.is_none() {
        return 38.0;
    }
    if row.kind == Kind::Custom {
        return if theme == Theme::Leopard {
            30.0
        } else {
            theme.metrics().normal_row_height
        };
    }
    let mut h = if theme == Theme::Leopard {
        if row.kind == Kind::Toggle {
            24.0
        } else {
            30.0
        }
    } else if row.icon != 0 {
        theme.metrics().icon_row_height
    } else {
        theme.metrics().normal_row_height
    };
    if row.kind == Kind::Slider && row.has_default {
        h += 14.0;
    }
    if !row.detail.is_empty() {
        let width = width
            - 20.0
            - if row.icon != 0 { 34.0 } else { 0.0 }
            - match row.kind {
                Kind::Toggle => 50.0,
                Kind::Button => 120.0,
                _ => 0.0,
            };
        h = h.max(12.0 + 17.0 + text_height(ui, row.detail, 11.0, width) + 9.0);
    }
    h
}
#[allow(clippy::too_many_arguments)]
fn toggle(ui: &egui::Ui, rect: Rect, on: bool, t: f32, theme: Theme, pal: &Paint, enabled: bool) {
    let alpha = if enabled { 1.0 } else { 0.5 };
    if theme == Theme::Leopard {
        let r =
            Rect::from_center_size(pos2(rect.right() - 17.0, rect.center().y), vec2(14.0, 14.0));
        ui.painter().rect_filled(
            r,
            3.0,
            if on {
                pal.accent
            } else {
                Color32::from_gray(248)
            }
            .gamma_multiply(alpha),
        );
        ui.painter().rect_stroke(
            r,
            3.0,
            Stroke::new(0.8, Color32::from_black_alpha(100)),
            egui::StrokeKind::Inside,
        );
        if on {
            draw_text(
                ui,
                r,
                "✓",
                13.0,
                Color32::WHITE,
                Align2::CENTER_CENTER,
                false,
            );
        }
        return;
    }
    let modern = matches!(theme, Theme::Tahoe | Theme::GoldenGate);
    let (w, h) = if modern { (36.0, 16.0) } else { (26.0, 15.0) };
    let r = Rect::from_center_size(
        pos2(rect.right() - 10.0 - w / 2.0, rect.center().y),
        vec2(w, h),
    );
    let pos = if on { t } else { 1.0 - t };
    let off = if pal.dark {
        Color32::from_white_alpha(if modern { 46 } else { 41 })
    } else {
        Color32::from_black_alpha(if modern { 26 } else { 23 })
    };
    ui.painter().rect_filled(
        r,
        h / 2.0,
        blend(off, pal.accent, pos.clamp(0.0, 1.0)).gamma_multiply(alpha),
    );
    let knob = if modern {
        Rect::from_min_size(
            pos2(r.left() + 2.0 + pos * 12.0, r.top() + 2.0),
            vec2(20.0, 12.0),
        )
    } else {
        Rect::from_center_size(
            pos2(r.left() + 7.5 + pos * 11.0, r.center().y),
            vec2(13.0, 13.0),
        )
    };
    ui.painter().rect_filled(
        knob.translate(vec2(0.0, 0.6)),
        knob.height() / 2.0,
        Color32::from_black_alpha(41),
    );
    ui.painter().rect_filled(
        knob,
        knob.height() / 2.0,
        Color32::WHITE.gamma_multiply(if enabled { 1.0 } else { 0.7 }),
    );
}
fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let a = rgba_array(a);
    let b = rgba_array(b);
    color(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t))
}
fn chevrons(ui: &egui::Ui, c: egui::Pos2, color: Color32) {
    for sign in [-1.0, 1.0] {
        ui.painter().add(egui::Shape::line(
            vec![
                c + vec2(-3.0, 1.8 * sign),
                c + vec2(0.0, 4.6 * sign),
                c + vec2(3.0, 1.8 * sign),
            ],
            Stroke::new(1.25, color),
        ));
    }
}
fn chevron_right(ui: &egui::Ui, c: egui::Pos2, color: Color32) {
    ui.painter().add(egui::Shape::line(
        vec![
            c + vec2(-2.0, -4.5),
            c + vec2(2.5, 0.0),
            c + vec2(-2.0, 4.5),
        ],
        Stroke::new(1.5, color),
    ));
}
fn slider_track(ui: &egui::Ui, row: &Row, rect: Rect, theme: Theme) -> Rect {
    if row.gg {
        return Rect::from_min_max(
            pos2(rect.left() + 213.0, rect.top() + 12.875),
            pos2(rect.right() - 33.5, rect.top() + 18.625),
        );
    }
    let endpoint = |label: &str| {
        if label.is_empty() {
            0.0
        } else {
            text_width(ui, label, 11.0) + 10.0
        }
    };
    let (min_w, max_w) = (endpoint(row.min_label), endpoint(row.max_label));
    let right = rect.right() - 12.0 - max_w;
    let mut left = right - 240.0_f32.min(rect.width() * 0.5);
    let label_end = rect.left() + 10.0 + text_width(ui, row.label, 13.0) + 16.0;
    if left - min_w < label_end {
        left = label_end + min_w;
    }
    let cy = if row.has_default {
        rect.top() + theme.metrics().normal_row_height / 2.0
    } else {
        rect.center().y
    };
    Rect::from_min_max(
        pos2(left.min(right - 28.0), cy - 2.0),
        pos2(right, cy + 2.0),
    )
}
#[allow(clippy::too_many_arguments)]
fn slider(
    ui: &egui::Ui,
    row: &Row,
    rect: Rect,
    track: Rect,
    value: f32,
    pressed: bool,
    _theme: Theme,
    pal: &Paint,
    enabled: bool,
) {
    let a = if enabled { 1.0 } else { 0.45 };
    let fraction = ((value - row.min) / (row.max - row.min).max(0.0001)).clamp(0.0, 1.0);
    let inset = if row.gg { 10.0 } else { 0.0 };
    let kx = track.left() + inset + fraction * (track.width() - 2.0 * inset);
    let off = if pal.dark {
        Color32::from_white_alpha(36)
    } else {
        Color32::from_black_alpha(26)
    };
    ui.painter()
        .rect_filled(track, track.height() / 2.0, off.gamma_multiply(a));
    ui.painter().rect_filled(
        Rect::from_min_max(track.min, pos2(kx, track.bottom())),
        track.height() / 2.0,
        pal.accent.gamma_multiply(a),
    );
    if row.has_default {
        let x = (track.left() + (row.default - row.min) / (row.max - row.min) * track.width())
            .round()
            + 0.5;
        ui.painter().line_segment(
            [
                pos2(x, track.bottom() + 5.0),
                pos2(x, track.bottom() + 10.0),
            ],
            Stroke::new(1.0, pal.secondary.gamma_multiply(0.5)),
        );
        draw_text(
            ui,
            Rect::from_min_size(pos2(x - 40.0, track.bottom() + 10.0), vec2(80.0, 16.0)),
            "默认",
            11.0,
            pal.secondary,
            Align2::CENTER_CENTER,
            false,
        );
    }
    let size = if row.gg {
        vec2(20.0, 16.0) * if pressed { 1.25 } else { 1.0 }
    } else {
        vec2(18.0, 18.0)
    };
    let knob = Rect::from_center_size(pos2(kx, track.center().y), size);
    ui.painter().rect_filled(
        knob.translate(vec2(0.0, 0.6)),
        size.y / 2.0,
        Color32::from_black_alpha(if pal.dark { 115 } else { 46 }),
    );
    ui.painter().rect_filled(
        knob,
        size.y / 2.0,
        if row.gg && pressed {
            Color32::from_white_alpha(if pal.dark { 26 } else { 71 })
        } else {
            Color32::WHITE
        }
        .gamma_multiply(a),
    );
    if row.gg && pressed {
        let lens = ui.painter().with_clip_rect(knob.intersect(ui.clip_rect()));
        let expanded = Rect::from_center_size(
            track.center(),
            vec2(track.width() * 1.18, track.height() * 1.9),
        );
        lens.rect_filled(expanded, expanded.height() / 2.0, off);
        lens.rect_filled(
            Rect::from_min_max(expanded.min, pos2(kx, expanded.bottom())),
            expanded.height() / 2.0,
            pal.accent,
        );
        lens.rect_stroke(
            knob,
            knob.height() / 2.0,
            Stroke::new(1.2, Color32::from_white_alpha(190)),
            egui::StrokeKind::Inside,
        );
    }
    if !row.gg {
        let min_w = text_width(ui, row.min_label, 11.0) + 10.0;
        let max_w = text_width(ui, row.max_label, 11.0) + 10.0;
        draw_text(
            ui,
            Rect::from_min_max(
                pos2(track.left() - min_w - 2.0, track.center().y - 19.0),
                pos2(track.left() - 6.0, track.center().y + 19.0),
            ),
            row.min_label,
            11.0,
            pal.secondary.gamma_multiply(a),
            Align2::RIGHT_CENTER,
            false,
        );
        draw_text(
            ui,
            Rect::from_min_max(
                pos2(track.right() + 8.0, track.center().y - 19.0),
                pos2(track.right() + max_w + 2.0, track.center().y + 19.0),
            ),
            row.max_label,
            11.0,
            pal.secondary.gamma_multiply(a),
            Align2::LEFT_CENTER,
            false,
        );
    }
    if row.gg {
        for x in [track.left() + 9.5, track.right() - 9.5] {
            ui.painter()
                .circle_filled(pos2(x, track.center().y + 8.0), 1.1, pal.secondary);
        }
        for (x, fill) in [(rect.left() + 199.0, false), (rect.right() - 20.0, true)] {
            let cy = track.center().y;
            let back = Rect::from_min_max(pos2(x - 7.5, cy - 6.0), pos2(x + 3.0, cy + 2.0));
            let front = Rect::from_min_max(pos2(x - 4.5, cy - 3.0), pos2(x + 7.5, cy + 6.0));
            let background = Color32::from_gray(if pal.dark { 48 } else { 247 });
            if fill {
                ui.painter().rect_filled(back, 2.5, pal.secondary);
                ui.painter().rect_stroke(
                    front,
                    4.0,
                    Stroke::new(1.4, background),
                    egui::StrokeKind::Middle,
                );
                ui.painter().rect_filled(front, 4.0, pal.secondary);
            } else {
                ui.painter().rect_stroke(
                    back,
                    2.5,
                    Stroke::new(1.1, pal.secondary),
                    egui::StrokeKind::Middle,
                );
                ui.painter().rect_filled(front, 4.0, background);
                ui.painter().rect_stroke(
                    front,
                    4.0,
                    Stroke::new(1.1, pal.secondary),
                    egui::StrokeKind::Middle,
                );
            }
        }
    }
}

impl SettingsContent {
    #[allow(clippy::too_many_arguments)]
    fn custom(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        row: &Row,
        settings: &mut Settings,
        theme: Theme,
        pal: &Paint,
        result: &mut ContentResult,
    ) {
        let Some(kind) = row.custom else { return };
        let ink = pal
            .text
            .gamma_multiply(if row.enabled { 1.0 } else { 0.45 });
        let input_rect = self.input_rect.unwrap_or(Rect::EVERYTHING);
        let active = |ui: &egui::Ui, r: Rect, tag: usize| {
            ui.interact(
                r.intersect(input_rect),
                egui::Id::new(("settings-custom", row.id, tag)),
                if row.enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            )
            .clicked()
        };
        match kind {
            CustomRow::AppearanceModes => {
                use wacos_linux_preview::settings::AppearanceMode;
                draw_text(
                    ui,
                    Rect::from_min_size(rect.min + vec2(10.0, 8.0), vec2(140.0, 20.0)),
                    "外观",
                    13.0,
                    ink,
                    Align2::LEFT_CENTER,
                    false,
                );
                let current = match settings.appearance_mode() {
                    AppearanceMode::Light => 0,
                    AppearanceMode::Dark => 1,
                    AppearanceMode::Auto => 2,
                };
                for (k, name) in ["浅色", "深色", "自动"].iter().enumerate() {
                    let r = Rect::from_min_size(
                        pos2(
                            rect.right() - 11.0 - 71.5 - (2 - k) as f32 * 82.0,
                            rect.top() + 10.5,
                        ),
                        vec2(71.5, 48.5),
                    );
                    miniature(ui, r, k, pal.accent);
                    ui.painter().rect_stroke(
                        r.shrink(0.25),
                        7.0,
                        Stroke::new(0.5, pal.line),
                        egui::StrokeKind::Middle,
                    );
                    if current == k {
                        ui.painter().rect_stroke(
                            r.expand(2.0),
                            9.0,
                            Stroke::new(3.0, pal.accent),
                            egui::StrokeKind::Middle,
                        );
                    }
                    draw_text(
                        ui,
                        Rect::from_min_max(
                            pos2(r.left() - 20.0, rect.top() + 61.0),
                            pos2(r.right() + 20.0, rect.top() + 77.0),
                        ),
                        name,
                        11.0,
                        if current == k { ink } else { pal.secondary },
                        Align2::CENTER_CENTER,
                        false,
                    );
                    if active(
                        ui,
                        Rect::from_min_max(
                            pos2(r.left() - 4.0, rect.top()),
                            pos2(r.right() + 4.0, rect.bottom()),
                        ),
                        k,
                    ) && current != k
                    {
                        settings.set_appearance_mode(
                            [
                                AppearanceMode::Light,
                                AppearanceMode::Dark,
                                AppearanceMode::Auto,
                            ][k],
                        );
                        result.changed = true;
                    }
                }
            }
            CustomRow::Preview => {
                draw_text(
                    ui,
                    Rect::from_min_size(rect.min + vec2(10.0, 9.5), vec2(150.0, 20.0)),
                    "Liquid Glass",
                    13.0,
                    ink,
                    Align2::LEFT_CENTER,
                    false,
                );
                let r = Rect::from_min_size(
                    pos2(rect.right() - 277.5, rect.top() + 11.0),
                    vec2(267.5, 179.5),
                );
                let photo = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - 34.5));
                ui.painter()
                    .rect_filled(r, 14.0, color([0.45, 0.62, 0.8, 1.0]));
                if let Some(texture) = &self.preview {
                    let size = texture.size_vec2();
                    let scale = (photo.width() / size.x).max(photo.height() / size.y);
                    let visible = photo.size() / (size * scale);
                    let uv = Rect::from_center_size(pos2(0.5, 0.5), visible);
                    egui::Image::new(texture)
                        .uv(uv)
                        .corner_radius(egui::CornerRadius {
                            nw: 14,
                            ne: 14,
                            sw: 0,
                            se: 0,
                        })
                        .paint_at(ui, photo);
                }
                let caption = Rect::from_min_max(pos2(r.left(), r.bottom() - 34.5), r.max);
                ui.painter().rect_filled(
                    caption,
                    egui::CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 14,
                        se: 14,
                    },
                    if pal.dark {
                        color([0.16, 0.16, 0.17, 1.0])
                    } else {
                        hex(0xEAE6E0)
                    },
                );
                draw_text(
                    ui,
                    Rect::from_min_max(
                        caption.min + vec2(16.5, 9.0),
                        caption.max + vec2(-10.0, 7.5),
                    ),
                    "Golden Gate Bridge",
                    15.0,
                    pal.text,
                    Align2::LEFT_CENTER,
                    false,
                );
                let tint = if theme == Theme::GoldenGate {
                    settings.number("vidro_tinta", 0.5).clamp(0.0, 1.0)
                } else if settings.value("liquid_estilo", "nitido") == "tingido" {
                    0.85
                } else {
                    0.15
                };
                let fill = if pal.dark {
                    color([0.2, 0.2, 0.21, 0.18 + 0.72 * tint])
                } else {
                    color([1.0, 1.0, 1.0, 0.28 + 0.66 * tint])
                };
                let first = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2(73.5, 36.0));
                let second =
                    Rect::from_min_size(pos2(first.right() + 7.5, first.top()), vec2(36.0, 36.0));
                let third = Rect::from_min_max(
                    pos2(second.right() + 7.5, first.top()),
                    pos2(r.right() - 8.5, first.bottom()),
                );
                for q in [first, second, third] {
                    ui.painter().rect_filled(
                        q.translate(vec2(0.0, 1.0)),
                        18.0,
                        Color32::from_black_alpha(20),
                    );
                    ui.painter().rect_filled(q, 18.0, fill);
                    ui.painter().rect_stroke(
                        q.shrink(0.5),
                        17.5,
                        Stroke::new(
                            0.8,
                            Color32::from_white_alpha(if pal.dark { 64 } else { 204 }),
                        ),
                        egui::StrokeKind::Middle,
                    );
                }
                self.symbol(
                    ui,
                    "square.and.arrow.up",
                    Rect::from_min_size(first.min + vec2(11.0, 8.0), vec2(18.0, 20.0)),
                    pal.text,
                );
                for k in 0..3 {
                    ui.painter().circle_filled(
                        first.min + vec2(49.5 + k as f32 * 5.5, 18.0),
                        1.5,
                        pal.text,
                    );
                }
                for (x, y) in [(13.0, 13.0), (9.0, 9.0)] {
                    ui.painter().rect_stroke(
                        Rect::from_min_size(second.min + vec2(x, y), vec2(15.0, 14.0)),
                        3.0,
                        Stroke::new(1.5, pal.text),
                        egui::StrokeKind::Middle,
                    );
                }
                self.symbol(
                    ui,
                    "magnifyingglass",
                    Rect::from_min_size(third.min + vec2(10.0, 11.0), vec2(14.0, 14.0)),
                    pal.text,
                );
                draw_text(
                    ui,
                    Rect::from_min_max(third.min + vec2(32.0, 0.0), third.max - vec2(6.0, 0.0)),
                    "搜索",
                    13.0,
                    pal.secondary,
                    Align2::LEFT_CENTER,
                    false,
                );
            }
            CustomRow::GlassStyle => {
                if !row.label.is_empty() {
                    draw_text(
                        ui,
                        Rect::from_min_size(rect.min + vec2(10.0, 8.0), vec2(140.0, 20.0)),
                        row.label,
                        13.0,
                        ink,
                        Align2::LEFT_CENTER,
                        false,
                    );
                }
                let cur = usize::from(settings.value("liquid_estilo", "nitido") == "tingido");
                for (k, name) in ["透明", "着色"].iter().enumerate() {
                    let r = Rect::from_min_size(
                        pos2(
                            rect.right() - 10.0 - 148.0 + k as f32 * 82.0,
                            rect.top() + 12.0,
                        ),
                        vec2(66.0, 44.0),
                    );
                    gradient(
                        ui.painter(),
                        r,
                        6.0,
                        [
                            (0.0, color([0.3, 0.55, 0.98, 1.0])),
                            (0.55, color([0.66, 0.52, 0.74, 1.0])),
                            (1.0, color([0.95, 0.5, 0.55, 1.0])),
                        ],
                    );
                    let plate = r.shrink(9.0);
                    ui.painter().rect_filled(
                        plate,
                        8.0,
                        if k == 0 {
                            Color32::from_white_alpha(46)
                        } else if pal.dark {
                            color([0.16, 0.16, 0.17, 0.82])
                        } else {
                            color([0.97, 0.97, 0.98, 0.85])
                        },
                    );
                    ui.painter().rect_stroke(
                        plate,
                        8.0,
                        Stroke::new(0.8, Color32::from_white_alpha(191)),
                        egui::StrokeKind::Middle,
                    );
                    if k == cur {
                        ui.painter().rect_stroke(
                            r.expand(3.0),
                            8.0,
                            Stroke::new(2.5, pal.accent),
                            egui::StrokeKind::Middle,
                        );
                    }
                    draw_text(
                        ui,
                        Rect::from_min_max(
                            pos2(r.left() - 12.0, r.bottom() + 6.0),
                            pos2(r.right() + 12.0, r.bottom() + 24.0),
                        ),
                        name,
                        11.0,
                        if k == cur { ink } else { pal.secondary },
                        Align2::CENTER_CENTER,
                        false,
                    );
                    if active(ui, r.expand(6.0), k) {
                        set(
                            settings,
                            "liquid_estilo",
                            if k == 0 { "nitido" } else { "tingido" },
                            result,
                        );
                    }
                }
            }
            CustomRow::AccentColors => {
                const KEYS: [&str; 10] = [
                    "multicor", "azul", "roxo", "rosa", "vermelho", "laranja", "amarelo", "verde",
                    "grafite", "lavanda",
                ];
                const COLORS: [u32; 10] = [
                    0, 0x007AFF, 0x953D96, 0xF74F9E, 0xE0383E, 0xF7821B, 0xFFC726, 0x62BA46,
                    0x989898, 0x98A8D9,
                ];
                const NAMES: [&str; 10] = [
                    "多色",
                    "蓝色",
                    "紫色",
                    "粉色",
                    "红色",
                    "橙色",
                    "黄色",
                    "绿色",
                    "石墨色",
                    "薰衣草",
                ];
                draw_text(
                    ui,
                    Rect::from_min_size(rect.min + vec2(10.0, 8.0), vec2(120.0, 20.0)),
                    "颜色",
                    13.0,
                    ink,
                    Align2::LEFT_CENTER,
                    false,
                );
                for k in 0..10 {
                    let center = pos2(
                        rect.right() - 21.75 - (9 - k) as f32 * 36.0,
                        rect.top() + 21.25,
                    );
                    if k == 0 {
                        color_wheel(ui.painter(), center, 11.75);
                    } else {
                        ui.painter().circle_filled(center, 11.75, hex(COLORS[k]));
                    }
                    if settings.value("destaque", "azul") == KEYS[k] {
                        ui.painter().circle_stroke(
                            center,
                            12.9,
                            Stroke::new(
                                1.5,
                                if pal.dark {
                                    Color32::from_gray(48)
                                } else {
                                    Color32::from_gray(247)
                                },
                            ),
                        );
                        ui.painter()
                            .circle_stroke(center, 14.5, Stroke::new(2.5, pal.accent));
                        draw_text(
                            ui,
                            Rect::from_min_size(
                                pos2(center.x - 50.0, rect.top() + 36.0),
                                vec2(100.0, 16.0),
                            ),
                            NAMES[k],
                            11.0,
                            pal.secondary,
                            Align2::CENTER_CENTER,
                            false,
                        );
                    }
                    if active(ui, Rect::from_center_size(center, vec2(30.0, 30.0)), k) {
                        set(settings, "destaque", KEYS[k], result);
                    }
                }
            }
            CustomRow::IconStyles => {
                const KEYS: [&str; 4] = ["padrao", "escuro", "transparente", "tingido"];
                const NAMES: [&str; 4] = ["默认", "深色", "透明", "着色"];
                let cur = KEYS
                    .iter()
                    .position(|k| *k == settings.value("estilo_icones", "padrao"))
                    .unwrap_or(0);
                draw_text(
                    ui,
                    Rect::from_min_size(rect.min + vec2(10.0, 8.0), vec2(220.0, 20.0)),
                    "图标和小组件样式",
                    13.0,
                    ink,
                    Align2::LEFT_CENTER,
                    false,
                );
                let pitch = NAMES
                    .iter()
                    .map(|s| text_width(ui, s, 11.0) + 6.0)
                    .fold(51.5_f32, f32::max);
                for (k, name) in NAMES.iter().enumerate() {
                    let r = Rect::from_min_size(
                        pos2(
                            rect.right() - 13.0 - 29.5 - (3 - k) as f32 * pitch,
                            rect.top() + 13.0,
                        ),
                        vec2(29.5, 29.5),
                    );
                    let (top, bot) = match k {
                        0 => (hex(0x5AB8F5), hex(0x1E7AE6)),
                        1 => (hex(0x2A2A2C), hex(0x0E0E10)),
                        2 => (hex(0xA9A9AE), hex(0x7E7E84)),
                        _ => (blend(pal.accent, Color32::WHITE, 0.25), pal.accent),
                    };
                    gradient(
                        ui.painter(),
                        r,
                        7.0,
                        [(0.0, top), (0.5, blend(top, bot, 0.5)), (1.0, bot)],
                    );
                    let c = r.center();
                    if k <= 1 {
                        ui.painter()
                            .circle_filled(c + vec2(4.5, -4.0), 5.5, hex(0xFFC52E));
                    }
                    let cloud = if k == 2 {
                        color([0.93, 0.93, 0.95, 1.0])
                    } else {
                        Color32::WHITE
                    };
                    ui.painter().circle_filled(c + vec2(-4.0, 2.5), 5.0, cloud);
                    ui.painter().circle_filled(c + vec2(1.0, 0.0), 5.5, cloud);
                    ui.painter().rect_filled(
                        Rect::from_min_max(c + vec2(-9.0, 1.5), c + vec2(9.0, 7.5)),
                        3.0,
                        cloud,
                    );
                    if k == cur {
                        ui.painter().rect_stroke(
                            r.expand(2.5),
                            9.0,
                            Stroke::new(3.0, pal.accent),
                            egui::StrokeKind::Middle,
                        );
                    }
                    draw_text(
                        ui,
                        Rect::from_min_size(
                            pos2(r.center().x - pitch / 2.0, rect.top() + 46.0),
                            vec2(pitch, 16.0),
                        ),
                        name,
                        11.0,
                        if k == cur { ink } else { pal.secondary },
                        Align2::CENTER_CENTER,
                        false,
                    );
                    if active(
                        ui,
                        Rect::from_min_max(
                            pos2(r.left() - 10.0, rect.top() + 8.0),
                            pos2(r.right() + 10.0, rect.top() + 64.0),
                        ),
                        k,
                    ) {
                        set(settings, "estilo_icones", KEYS[k], result);
                    }
                }
                if cur == 1 {
                    let auto = settings.enabled("estilo_escuro_auto", false);
                    for (i, label) in ["始终", "自动"].iter().enumerate() {
                        let center = pos2(
                            rect.right() - if i == 0 { 123.5 } else { 52.5 },
                            rect.top() + 85.5,
                        );
                        let selected = (i == 1) == auto;
                        ui.painter().circle_filled(
                            center,
                            7.0,
                            if selected { pal.accent } else { pal.control },
                        );
                        if selected {
                            ui.painter().circle_filled(center, 2.8, Color32::WHITE);
                        }
                        draw_text(
                            ui,
                            Rect::from_min_size(center + vec2(13.0, -10.0), vec2(67.0, 20.0)),
                            label,
                            13.0,
                            ink,
                            Align2::LEFT_CENTER,
                            false,
                        );
                        if active(
                            ui,
                            Rect::from_min_size(center + vec2(-9.0, -10.0), vec2(70.0, 20.0)),
                            4 + i,
                        ) {
                            set(
                                settings,
                                "estilo_escuro_auto",
                                if i == 1 { "1" } else { "0" },
                                result,
                            );
                        }
                    }
                }
            }
            CustomRow::Material => {
                draw_text(
                    ui,
                    Rect::from_min_size(rect.min + vec2(10.0, 0.0), vec2(160.0, 38.0)),
                    "材质",
                    13.0,
                    ink,
                    Align2::LEFT_CENTER,
                    false,
                );
                let current = if !settings.enabled("liquid_glass", true) {
                    0
                } else if settings.value("liquid_estilo", "nitido") == "tingido" {
                    2
                } else {
                    1
                };
                for (k, name) in ["Sequoia", "透明", "着色"].iter().enumerate() {
                    let r = Rect::from_min_size(
                        pos2(
                            rect.right() - 10.0 - 308.0 + k as f32 * 108.0,
                            rect.top() + 12.0,
                        ),
                        vec2(92.0, 58.0),
                    );
                    let colors = if pal.dark {
                        [
                            [0.1, 0.16, 0.38, 1.0],
                            [0.3, 0.12, 0.4, 1.0],
                            [0.55, 0.2, 0.25, 1.0],
                        ]
                    } else {
                        [
                            [0.38, 0.62, 0.98, 1.0],
                            [0.78, 0.52, 0.95, 1.0],
                            [1.0, 0.62, 0.45, 1.0],
                        ]
                    };
                    gradient(
                        ui.painter(),
                        r,
                        6.0,
                        [
                            (0.0, color(colors[0])),
                            (0.55, color(colors[1])),
                            (1.0, color(colors[2])),
                        ],
                    );
                    ui.painter().circle_filled(
                        pos2(r.left() + 30.0, r.bottom() - 14.0),
                        10.0,
                        color([1.0, 0.85, 0.35, 0.85]),
                    );
                    ui.painter().circle_filled(
                        pos2(r.right() - 24.0, r.bottom() - 20.0),
                        8.0,
                        color([0.2, 0.85, 0.75, 0.8]),
                    );
                    let dock = Rect::from_min_max(
                        pos2(r.left() + 12.0, r.bottom() - 22.0),
                        pos2(r.right() - 12.0, r.bottom() - 7.0),
                    );
                    let radius = if k == 0 { 3.5 } else { 7.5 };
                    ui.painter().rect_filled(
                        dock,
                        radius,
                        if pal.dark {
                            color([0.13, 0.14, 0.15, [0.52, 0.26, 0.72][k]])
                        } else {
                            color([1.0, 1.0, 1.0, [0.42, 0.16, 0.62][k]])
                        },
                    );
                    ui.painter().rect_stroke(
                        dock,
                        radius,
                        Stroke::new(
                            if k == 0 { 0.6 } else { 1.0 },
                            Color32::from_white_alpha(if k == 0 { 128 } else { 204 }),
                        ),
                        egui::StrokeKind::Inside,
                    );
                    for (i, c) in [0x0A84FF, 0x34C759, 0xFF9500, 0xFF2D55]
                        .into_iter()
                        .enumerate()
                    {
                        let x = dock.left() + 7.0 + i as f32 * (dock.width() - 23.0) / 3.0;
                        ui.painter().rect_filled(
                            Rect::from_min_size(pos2(x, dock.top() + 3.0), vec2(9.0, 9.0)),
                            2.2,
                            hex(c),
                        );
                    }
                    if k == current {
                        ui.painter().rect_stroke(
                            r.expand(3.0),
                            8.0,
                            Stroke::new(2.5, pal.accent),
                            egui::StrokeKind::Middle,
                        );
                    }
                    draw_text(
                        ui,
                        Rect::from_min_max(
                            pos2(r.left() - 10.0, r.bottom() + 6.0),
                            pos2(r.right() + 10.0, r.bottom() + 24.0),
                        ),
                        name,
                        11.0,
                        if k == current { ink } else { pal.secondary },
                        Align2::CENTER_CENTER,
                        false,
                    );
                    if active(ui, r.expand(6.0), k) {
                        if k == 0 {
                            settings.set_theme(Theme::Sequoia);
                            result.changed = true;
                        } else {
                            set(settings, "liquid_glass", "1", result);
                            set(
                                settings,
                                "liquid_estilo",
                                if k == 1 { "nitido" } else { "tingido" },
                                result,
                            );
                        }
                    }
                }
            }
            CustomRow::Theme | CustomRow::FolderColors => {
                let mut popup = row.clone();
                popup.kind = Kind::Popup;
                self.row(
                    ui,
                    rect,
                    &popup,
                    settings,
                    theme,
                    pal,
                    ui.input(|i| i.time),
                    result,
                );
                if kind == CustomRow::FolderColors {
                    const COLORS: [u32; 9] = [
                        0xFF453A, 0xFF9F0A, 0xFFD60A, 0x30D158, 0x64D2FF, 0x0A84FF, 0xBF5AF2,
                        0xFF375F, 0x8E8E93,
                    ];
                    let value = settings.number("cor_pastas", -1.0) as i32;
                    let text = row
                        .options
                        .iter()
                        .find(|c| c.value == settings.value("cor_pastas", "-1"))
                        .map(|c| c.label)
                        .unwrap_or("自动");
                    let x = rect.right() - 33.25 - 9.75 - 13.0 - text_width(ui, text, 13.0) - 16.5;
                    ui.painter().circle_filled(
                        pos2(x, rect.center().y),
                        8.0,
                        if value < 0 {
                            pal.accent
                        } else {
                            hex(COLORS[value.clamp(0, 8) as usize])
                        },
                    );
                }
            }
        }
        if !row.enabled {
            if let Some(reason) = row.disabled_reason {
                ui.interact(
                    self.hit_rect(rect),
                    egui::Id::new(("settings-disabled", row.id)),
                    Sense::hover(),
                )
                .on_hover_text(reason);
            }
        }
    }
}

fn miniature(ui: &egui::Ui, rect: Rect, mode: usize, accent: Color32) {
    for dark in [false, true] {
        if mode != 2 && dark != (mode == 1) {
            continue;
        }
        let clip = if mode == 2 {
            if dark {
                Rect::from_min_max(pos2(rect.center().x, rect.top()), rect.max)
            } else {
                Rect::from_min_max(rect.min, pos2(rect.center().x, rect.bottom()))
            }
        } else {
            rect
        };
        let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
        let colors = if dark {
            [
                [0.33, 0.33, 0.72, 1.0],
                [0.14, 0.16, 0.52, 1.0],
                [0.05, 0.07, 0.28, 1.0],
            ]
        } else {
            [
                [0.8, 0.82, 0.86, 1.0],
                [0.35, 0.58, 0.92, 1.0],
                [0.1, 0.36, 0.85, 1.0],
            ]
        };
        gradient(
            &painter,
            rect,
            7.0,
            [
                (0.0, color(colors[0])),
                (0.55, color(colors[1])),
                (1.0, color(colors[2])),
            ],
        );
        let top = Rect::from_min_size(rect.min + vec2(3.0, 3.0), vec2(41.0, 18.0));
        painter.rect_filled(
            top,
            3.5,
            if dark {
                color([0.1, 0.1, 0.22, 0.85])
            } else {
                Color32::from_white_alpha(184)
            },
        );
        painter.rect_filled(
            Rect::from_min_max(top.min + vec2(3.0, 8.0), top.max + vec2(-3.0, -4.0)),
            1.5,
            accent,
        );
        let win = Rect::from_min_max(rect.min + vec2(19.0, 26.0), rect.max + vec2(6.0, 6.0));
        painter.rect_filled(
            win.intersect(rect),
            5.0,
            if dark {
                color([0.07, 0.07, 0.09, 1.0])
            } else {
                Color32::from_gray(247)
            },
        );
        for (i, c) in [0xFF6159, 0xFEBC2E, 0x28C840].into_iter().enumerate() {
            painter.circle_filled(win.min + vec2(11.0 + i as f32 * 7.5, 11.0), 2.6, hex(c));
        }
    }
}
fn gradient(painter: &egui::Painter, rect: Rect, radius: f32, stops: [(f32, Color32); 3]) {
    let center = rect.center();
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let sample = |p: egui::Pos2| {
        let delta = rect.size();
        let q = p - rect.min;
        let t = (q.dot(delta) / delta.length_sq()).clamp(0.0, 1.0);
        if t <= stops[1].0 {
            blend(stops[0].1, stops[1].1, t / stops[1].0)
        } else {
            blend(
                stops[1].1,
                stops[2].1,
                (t - stops[1].0) / (1.0 - stops[1].0),
            )
        }
    };
    let mut mesh = egui::epaint::Mesh::default();
    mesh.colored_vertex(center, sample(center));
    for (c, start) in [
        (pos2(rect.right() - r, rect.top() + r), -90.0_f32),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), 90.0),
        (pos2(rect.left() + r, rect.top() + r), 180.0),
    ] {
        for i in 0..=12 {
            let angle = (start + 90.0 * i as f32 / 12.0).to_radians();
            let p = c + vec2(angle.cos(), angle.sin()) * r;
            mesh.colored_vertex(p, sample(p));
        }
    }
    let n = mesh.vertices.len() as u32;
    for i in 1..n {
        mesh.add_triangle(0, i, if i + 1 == n { 1 } else { i + 1 });
    }
    painter.add(mesh);
}
fn color_wheel(painter: &egui::Painter, center: egui::Pos2, radius: f32) {
    let mut mesh = egui::epaint::Mesh::default();
    mesh.colored_vertex(center, Color32::WHITE);
    for s in 0..=36 {
        let hue = s as f32 / 36.0;
        let angle = (s as f32 * 10.0).to_radians();
        let c = color([
            ((hue * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0),
            (2.0 - (hue * 6.0 - 2.0).abs()).clamp(0.0, 1.0),
            (2.0 - (hue * 6.0 - 4.0).abs()).clamp(0.0, 1.0),
            1.0,
        ]);
        mesh.colored_vertex(center + vec2(angle.cos(), angle.sin()) * radius, c);
    }
    for i in 1..=36 {
        mesh.add_triangle(0, i, i + 1);
    }
    painter.add(mesh);
}

fn row_value(settings: &Settings, row: &Row) -> String {
    if row.custom == Some(CustomRow::Theme) {
        match settings.theme() {
            Theme::GoldenGate => "golden",
            Theme::Tahoe => "tahoe",
            Theme::Sequoia => "sequoia",
            Theme::Leopard => "leopard",
        }
        .into()
    } else {
        settings
            .value(row.key.unwrap_or(row.id), row.fallback)
            .into()
    }
}
