//! Control gallery from shell/src/central.rs::{gal_paint, gal_proc, gal_formats}.
//! Layout edits are local UI operations; none of these cells invoke a system action.
use super::*;
use wacos_linux_preview::{
    control_edit::DragSource,
    control_layout::{self as layout, Bounds},
};

impl Shell {
    pub(super) fn control_gallery(
        &mut self,
        ui: &mut egui::Ui,
        canvas: Rect,
        origin: egui::Pos2,
        state: motion::Panel,
    ) {
        let anchor = origin + vec2(layout::PANEL_WIDTH * 0.8, 0.0);
        let scale = state.scale.max(0.01);
        let gallery = layout::gallery_bounds([origin.x, origin.y], canvas.left());
        let to_screen = |bounds: Bounds| {
            let min = pos2(gallery.x + bounds.x, gallery.y + bounds.y);
            Rect::from_min_size(
                anchor + (min - anchor) * scale,
                vec2(bounds.width, bounds.height) * scale,
            )
        };
        let outer = to_screen(Bounds::new(0.0, 0.0, gallery.width, gallery.height));
        // The shell draws the panel after this gallery. On narrow windows they can overlap;
        // raw pointer capture must respect the visible top surface just like egui widgets do.
        let panel_cover = Rect::from_min_size(
            anchor + (origin - anchor) * scale,
            vec2(
                layout::PANEL_WIDTH,
                self.control_edit.layout().panel_height(true, None),
            ) * scale,
        );
        ui.interact(
            outer,
            egui::Id::new("control-gallery-background"),
            Sense::click(),
        );
        let mut gallery_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("control-gallery")
                .max_rect(outer),
        );
        gallery_ui.set_clip_rect(outer.intersect(ui.clip_rect()));
        let dark = self.settings.dark;
        let fade = state.fade;
        let ink = if dark {
            rgba(1.0, 1.0, 1.0, 0.94 * fade)
        } else {
            rgba(0.0, 0.0, 0.0, 0.86 * fade)
        };
        let muted = if dark {
            rgba(1.0, 1.0, 1.0, 0.55 * fade)
        } else {
            rgba(0.0, 0.0, 0.0, 0.5 * fade)
        };
        let blue = rgba(0.04, 0.52, 1.0, fade);
        // Original gallery has one backdrop, then a deliberately more opaque sheet.
        // Tiles below only overlay that sheet: sampling the desktop anew per tile would punch holes into it.
        self.material(
            &gallery_ui,
            outer,
            canvas,
            GlassStyle {
                radius: 24.0 * scale,
                opacity: fade,
                border_strength: 0.0,
                specular: 0.0,
                tint: if dark {
                    [0.13, 0.13, 0.15, 0.86]
                } else {
                    [0.96, 0.96, 0.98, 0.86]
                },
                ..Default::default()
            },
            Material::Clear,
        );
        gallery_ui.painter().rect_filled(
            outer,
            24.0 * scale,
            if dark {
                rgba(0.14, 0.14, 0.16, 0.78 * fade)
            } else {
                rgba(0.97, 0.97, 0.98, 0.80 * fade)
            },
        );
        gallery_ui.painter().rect_filled(
            to_screen(Bounds::new(8.0, 8.0, 176.0, 504.0)),
            16.0 * scale,
            if dark {
                rgba(0.0, 0.0, 0.0, 0.14 * fade)
            } else {
                rgba(1.0, 1.0, 1.0, 0.30 * fade)
            },
        );

        let search = to_screen(layout::GALLERY_SEARCH);
        gallery_ui.painter().rect_filled(
            search,
            14.0 * scale,
            rgba(1.0, 1.0, 1.0, if dark { 0.10 * fade } else { 0.75 * fade }),
        );
        self.symbol(
            &gallery_ui,
            "magnifyingglass",
            to_screen(Bounds::new(27.0, 26.0, 12.0, 12.0)),
            muted,
        );
        let text_rect = to_screen(Bounds::new(46.0, 18.0, 120.0, 28.0));
        let response = gallery_ui.put(
            text_rect,
            egui::TextEdit::singleline(&mut self.control_gallery_query)
                .id(egui::Id::new("control-gallery-query"))
                .hint_text(egui::RichText::new("搜索控件").color(muted))
                .font(FontId::proportional(12.5 * scale))
                .text_color(ink)
                .frame(false)
                .margin(egui::Margin::ZERO)
                .vertical_align(egui::Align::Center)
                .desired_width(text_rect.width())
                .clip_text(true),
        );
        if response.changed() {
            self.control_gallery_scroll = 0.0;
        }

        let categories = layout::gallery_categories(translate);
        for (index, category) in std::iter::once(None)
            .chain(categories.iter().copied().map(Some))
            .enumerate()
        {
            let bounds = layout::gallery_category_bounds(index);
            let rect = to_screen(bounds);
            let selected = self.control_gallery_category.as_deref() == category;
            if selected {
                gallery_ui.painter().rect_filled(
                    rect,
                    9.0 * scale,
                    if dark {
                        rgba(1.0, 1.0, 1.0, 0.14 * fade)
                    } else {
                        rgba(0.0, 0.0, 0.0, 0.08 * fade)
                    },
                );
            }
            label(
                &gallery_ui,
                to_screen(Bounds::new(
                    bounds.x + 12.0,
                    bounds.y,
                    bounds.width - 18.0,
                    bounds.height,
                )),
                &category.map(translate).unwrap_or_else(|| "所有控件".into()),
                12.5 * scale,
                ink,
                false,
                false,
            );
            if gallery_ui
                .interact(
                    rect,
                    egui::Id::new(("control-gallery-category", index)),
                    Sense::click(),
                )
                .clicked()
            {
                self.control_gallery_category = category.map(str::to_owned);
                self.control_gallery_scroll = 0.0;
            }
        }
        let mut content = layout::gallery_layout(
            &categories,
            self.control_gallery_category.as_deref(),
            &self.control_gallery_query,
            self.control_gallery_scroll,
            translate,
        );
        let wheel = gallery_ui.input(|input| {
            if !input
                .pointer
                .hover_pos()
                .is_some_and(|p| outer.contains(p) && !panel_cover.contains(p))
            {
                return 0.0;
            }
            input
                .events
                .iter()
                .filter_map(|event| {
                    if let egui::Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                    } = event
                    {
                        if modifiers.ctrl || modifiers.command {
                            return None;
                        }
                        Some(match unit {
                            egui::MouseWheelUnit::Line => delta.y,
                            egui::MouseWheelUnit::Point => delta.y / 60.0,
                            egui::MouseWheelUnit::Page => {
                                delta.y * (layout::GALLERY_HEIGHT - layout::GALLERY_FOOTER - 16.0)
                                    / 60.0
                            }
                        })
                    } else {
                        None
                    }
                })
                .sum::<f32>()
        });
        if wheel != 0.0 {
            self.control_gallery_scroll =
                layout::gallery_scroll(self.control_gallery_scroll, wheel, content.content_height);
            content = layout::gallery_layout(
                &categories,
                self.control_gallery_category.as_deref(),
                &self.control_gallery_query,
                self.control_gallery_scroll,
                translate,
            );
        }
        let clip = to_screen(layout::GALLERY_CLIP).intersect(gallery_ui.clip_rect());
        let mut content_ui = gallery_ui.new_child(
            egui::UiBuilder::new()
                .id_salt("control-gallery-content")
                .max_rect(clip),
        );
        content_ui.set_clip_rect(clip);
        for (name, bounds) in &content.headers {
            label(
                &content_ui,
                to_screen(*bounds),
                &translate(name),
                13.0 * scale,
                ink,
                false,
                false,
            );
        }
        for item in &content.items {
            let rect = to_screen(item.shape);
            if !rect.expand(36.0 * scale).intersects(clip) {
                continue;
            }
            content_ui.painter().rect_filled(
                rect,
                rect.height() / 2.0,
                rgba(1.0, 1.0, 1.0, (if dark { 0.10 } else { 0.42 }) * 1.3 * fade),
            );
            glass_rim(
                content_ui.painter(),
                rect,
                rect.height() / 2.0,
                dark,
                0.8,
                fade,
                scale,
            );
            self.control_symbol(
                &content_ui,
                item.control.symbol,
                to_screen(item.symbol),
                ink,
            );
            let name = super::controls::control_title(item.control.id);
            if item.control.width >= 2 {
                label(
                    &content_ui,
                    to_screen(Bounds::new(
                        item.shape.x + 34.0,
                        item.shape.y,
                        item.shape.width - 40.0,
                        item.shape.height,
                    )),
                    name,
                    12.5 * scale,
                    ink,
                    false,
                    false,
                );
            }
            label(
                &content_ui,
                to_screen(item.label),
                name,
                10.5 * scale,
                muted,
                true,
                true,
            );
            if self
                .control_edit
                .ids()
                .iter()
                .any(|id| id == item.control.id)
            {
                let center = rect.min + vec2(rect.width() - 4.0 * scale, 4.0 * scale);
                content_ui
                    .painter()
                    .circle_filled(center, 8.0 * scale, blue);
                content_ui.painter().add(egui::Shape::line(
                    vec![
                        center + vec2(-3.5, 0.0) * scale,
                        center + vec2(-1.0, 2.5) * scale,
                        center + vec2(3.5, -2.5) * scale,
                    ],
                    Stroke::new(1.6 * scale, Color32::WHITE.gamma_multiply(fade)),
                ));
            }
            let hit = to_screen(item.hit).intersect(clip);
            let response = content_ui.interact(
                hit,
                egui::Id::new(("control-gallery-item", item.control.id)),
                Sense::click_and_drag(),
            );
            if response.hovered() {
                content_ui
                    .ctx()
                    .set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            // Original starts capture on down, toggles on a non-drag release, and inserts on drop.
            // controls.rs owns update_drag/release for BOTH panel and gallery: do not call twice here.
            if let Some(pointer) = content_ui.input(|input| {
                input
                    .pointer
                    .primary_pressed()
                    .then(|| input.pointer.interact_pos())
                    .flatten()
            }) {
                if hit.contains(pointer) && !panel_cover.contains(pointer) {
                    let local = anchor + (pointer - anchor) / scale - origin;
                    self.control_edit.press(
                        item.control.id,
                        [local.x, local.y],
                        DragSource::Gallery,
                    );
                }
            }
        }
        if self.control_edit.is_dragging() {
            gallery_ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        gallery_ui.painter().rect_filled(
            to_screen(Bounds::new(192.0, 472.0, 400.0, 1.0)),
            0.0,
            if dark {
                rgba(1.0, 1.0, 1.0, 0.10 * fade)
            } else {
                rgba(0.0, 0.0, 0.0, 0.08 * fade)
            },
        );
        label(
            &gallery_ui,
            to_screen(Bounds::new(206.0, 472.0, 304.0, 44.0)),
            "点按或拖动控件到控制中心。",
            11.5 * scale,
            muted,
            false,
            false,
        );
        let done = to_screen(layout::GALLERY_OK);
        gallery_ui.painter().rect_filled(done, 13.0 * scale, blue);
        label(
            &gallery_ui,
            done,
            "完成",
            12.5 * scale,
            Color32::WHITE.gamma_multiply(fade),
            true,
            false,
        );
        if gallery_ui
            .interact(done, egui::Id::new("control-gallery-done"), Sense::click())
            .clicked()
        {
            self.control_edit.end_edit();
        }
        glass_rim(
            gallery_ui.painter(),
            outer,
            24.0 * scale,
            dark,
            1.0,
            fade,
            scale,
        );
    }

    pub(super) fn control_symbol(&mut self, ui: &egui::Ui, name: &str, rect: Rect, color: Color32) {
        paint_control_symbol(&mut self.symbols, ui, name, rect, color);
    }
}

pub(super) fn paint_control_symbol(
    symbols: &mut HashMap<String, egui::ImageSource<'static>>,
    ui: &egui::Ui,
    name: &str,
    rect: Rect,
    color: Color32,
) {
    // Two source-drawn symbols (central.rs::sym), independent of Windows icon fonts.
    let center = rect.center();
    let hh = rect.width().min(rect.height());
    let p = |x: f32, y: f32| center + vec2(x, y) * hh;
    let stroke = Stroke::new(hh * 0.085, color);
    match name {
        "proprio.bluetooth" => {
            ui.painter().add(egui::Shape::line(
                vec![
                    p(-0.21, -0.20),
                    p(0.21, 0.20),
                    p(0.0, 0.40),
                    p(0.0, -0.40),
                    p(0.21, -0.20),
                    p(-0.21, 0.20),
                ],
                stroke,
            ));
        }
        "proprio.calculadora" => {
            for (a, b) in [
                ((-0.40, -0.25), (-0.10, -0.25)),
                ((-0.25, -0.40), (-0.25, -0.10)),
                ((0.10, 0.25), (0.40, 0.25)),
                ((0.30, -0.40), (-0.30, 0.40)),
            ] {
                ui.painter()
                    .line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
            }
        }
        "squares.leading.rectangle" => {
            // Source SVG is absent; reproduce the Stage Manager layout with rounded cells.
            let h = hh * 0.16;
            for y in [-0.28, 0.0, 0.28] {
                ui.painter().rect_filled(
                    Rect::from_center_size(p(-0.34, y), vec2(h, h)),
                    hh * 0.035,
                    color,
                );
            }
            ui.painter().rect_stroke(
                Rect::from_min_max(p(-0.15, -0.38), p(0.43, 0.38)),
                hh * 0.06,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        "camera.viewfinder" => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                ui.painter().add(egui::Shape::line(
                    vec![
                        p(x * 0.42, y * 0.18),
                        p(x * 0.42, y * 0.38),
                        p(x * 0.22, y * 0.38),
                    ],
                    stroke,
                ));
            }
            ui.painter().rect_stroke(
                Rect::from_center_size(center, vec2(hh * 0.52, hh * 0.34)),
                hh * 0.06,
                stroke,
                egui::StrokeKind::Inside,
            );
            ui.painter().circle_stroke(center, hh * 0.09, stroke);
        }
        "square.grid.3x3.fill" => {
            for y in [-0.30, 0.0, 0.30] {
                for x in [-0.30, 0.0, 0.30] {
                    ui.painter().rect_filled(
                        Rect::from_center_size(p(x, y), vec2(hh * 0.20, hh * 0.20)),
                        hh * 0.035,
                        color,
                    );
                }
            }
        }
        "battery.25" => paint_symbol(symbols, ui, "battery.25percent", rect, color),
        // Upstream uses Segoe Fluent fallback glyphs for these absent SVGs.
        // Linux vector fallbacks keep symbols legible without relying on a proprietary PUA font.
        "bed.double.fill" => {
            ui.painter().rect_filled(
                Rect::from_min_max(p(-0.43, -0.02), p(0.43, 0.29)),
                hh * 0.04,
                color,
            );
            for (left, right) in [(-0.41, -0.025), (0.025, 0.41)] {
                ui.painter().rect_filled(
                    Rect::from_min_max(p(left, -0.27), p(right, -0.02)),
                    hh * 0.06,
                    color,
                );
            }
            for x in [-0.43, 0.43] {
                ui.painter().line_segment([p(x, -0.05), p(x, 0.43)], stroke);
            }
        }
        "terminal" => {
            ui.painter().rect_stroke(
                rect.shrink(hh * 0.1),
                hh * 0.08,
                stroke,
                egui::StrokeKind::Inside,
            );
            ui.painter().add(egui::Shape::line(
                vec![p(-0.24, -0.16), p(-0.06, 0.0), p(-0.24, 0.16)],
                stroke,
            ));
            ui.painter()
                .line_segment([p(0.04, 0.20), p(0.28, 0.20)], stroke);
        }
        "waveform.path.ecg" => {
            ui.painter().add(egui::Shape::line(
                vec![
                    p(-0.45, 0.0),
                    p(-0.25, 0.0),
                    p(-0.10, -0.32),
                    p(0.08, 0.35),
                    p(0.25, -0.12),
                    p(0.34, 0.0),
                    p(0.45, 0.0),
                ],
                stroke,
            ));
        }
        "alarm" | "stopwatch" => {
            ui.painter()
                .circle_stroke(center + vec2(0.0, 0.06) * hh, hh * 0.32, stroke);
            ui.painter()
                .line_segment([p(0.0, 0.06), p(0.0, -0.12)], stroke);
            ui.painter()
                .line_segment([p(0.0, 0.06), p(0.15, 0.14)], stroke);
            if name == "stopwatch" {
                ui.painter()
                    .line_segment([p(-0.10, -0.44), p(0.10, -0.44)], stroke);
                ui.painter()
                    .line_segment([p(0.0, -0.44), p(0.0, -0.28)], stroke);
            } else {
                for (a, b) in [
                    ((-0.39, -0.22), (-0.24, -0.36)),
                    ((0.24, -0.36), (0.39, -0.22)),
                    ((-0.22, 0.33), (-0.30, 0.43)),
                    ((0.22, 0.33), (0.30, 0.43)),
                ] {
                    ui.painter()
                        .line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
                }
            }
        }
        _ => paint_symbol(symbols, ui, name, rect, color),
    }
}

fn translate(text: &str) -> String {
    let category = match text {
        "Conectividade" => Some("连接"),
        "Mesa e Finder" => Some("桌面与访达"),
        "Tela e Brilho" => Some("显示与亮度"),
        "Captura de Tela" => Some("截屏"),
        "Foco" => Some("专注模式"),
        "Sons" => Some("声音"),
        "Utilitários" => Some("实用工具"),
        "Tela Bloqueada" => Some("锁定屏幕"),
        "Acessibilidade" => Some("辅助功能"),
        "Teclados" => Some("键盘"),
        "Relógio" => Some("时钟"),
        "Bateria" => Some("电池"),
        "Tocando Agora" => Some("正在播放"),
        _ => None,
    };
    if let Some(category) = category {
        return category.into();
    }
    layout::CTLS
        .iter()
        .find(|control| control.name == text)
        .map(|control| super::controls::control_title(control.id))
        .unwrap_or(text)
        .into()
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
        (a * 255.0).round() as u8,
    )
}

fn label(
    ui: &egui::Ui,
    rect: Rect,
    text: &str,
    size: f32,
    color: Color32,
    center: bool,
    wrap: bool,
) {
    let mut job =
        egui::text::LayoutJob::simple(text.into(), FontId::proportional(size), color, rect.width());
    job.halign = if center {
        egui::Align::Center
    } else {
        egui::Align::Min
    };
    job.wrap.max_rows = if wrap { 2 } else { 1 };
    job.wrap.break_anywhere = wrap;
    job.wrap.overflow_character = if wrap { Some('…') } else { None };
    let galley = ui.painter().layout_job(job);
    let x = if center { rect.center().x } else { rect.left() };
    let y = if wrap {
        rect.top()
    } else {
        rect.center().y - galley.size().y / 2.0
    };
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(pos2(x, y), galley, color);
}

/// Overlay-only comum/vidro.rs::borda(clear=true,lx=-1,ly=-1).
/// A fresh desktop shader pass here would incorrectly erase the sheet under each tile.
fn glass_rim(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    dark: bool,
    strength: f32,
    fade: f32,
    scale: f32,
) {
    let span = (rect.width().min(rect.height()) * 0.5 + rect.width().max(rect.height()) * 0.18)
        / std::f32::consts::SQRT_2;
    let direction = vec2(
        std::f32::consts::FRAC_1_SQRT_2,
        std::f32::consts::FRAC_1_SQRT_2,
    );
    let gain = (if dark { 0.75 } else { 0.95 }) * strength;
    for (inset, weight) in [(1.0, 0.85), (2.0, 0.10)] {
        let points = round_path(
            rect.shrink(inset * scale),
            (radius - inset * scale).max(0.0),
        );
        for (reverse, amount) in [(false, 0.42), (true, 0.20)] {
            let start = if reverse { rect.max } else { rect.min };
            let dir = if reverse { -direction } else { direction };
            let stroke = egui::epaint::PathStroke::new_uv(scale, move |_, position| {
                let t = ((position - start).dot(dir) / span).clamp(0.0, 1.0);
                let alpha = if t <= 0.45 {
                    1.0 + (0.28 - 1.0) * t / 0.45
                } else {
                    0.28 * (1.0 - (t - 0.45) / 0.55)
                };
                rgba(1.0, 1.0, 1.0, alpha * weight * amount * gain * fade)
            });
            painter.add(egui::epaint::PathShape::closed_line(points.clone(), stroke));
        }
    }
    painter.add(egui::epaint::PathShape::closed_line(
        round_path(rect.shrink(scale), (radius - scale).max(0.0)),
        Stroke::new(
            scale,
            rgba(
                1.0,
                1.0,
                1.0,
                (if dark { 0.24 } else { 0.42 }) * strength * fade,
            ),
        ),
    ));
}

fn round_path(rect: Rect, radius: f32) -> Vec<egui::Pos2> {
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let mut points = Vec::new();
    for (center, start) in [
        (pos2(rect.right() - r, rect.top() + r), -90.0_f32),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), 90.0),
        (pos2(rect.left() + r, rect.top() + r), 180.0),
    ] {
        for i in 0..=12 {
            let angle = (start + 90.0 * i as f32 / 12.0).to_radians();
            let point = center + vec2(angle.cos(), angle.sin()) * r;
            if i == 0 {
                if let Some(&last) = points.last() {
                    let delta: egui::Vec2 = point - last;
                    let steps = (delta.length() / 4.0).ceil() as usize;
                    for step in 1..steps {
                        points.push(last + delta * (step as f32 / steps as f32));
                    }
                }
            }
            points.push(point);
        }
    }
    let delta = points[0] - *points.last().unwrap();
    let last = *points.last().unwrap();
    let steps = (delta.length() / 4.0).ceil() as usize;
    for step in 1..steps {
        points.push(last + delta * (step as f32 / steps as f32));
    }
    points
}
