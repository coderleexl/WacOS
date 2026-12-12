//! Vector content and mouse semantics of shell/src/verde.rs::tiling (70–230,
//! 256–314). The original WacOS Rust source remains the authority: two 4-cell
//! palettes, Alt variants, hover captions, and release-only activation.
//!
//! Draw relative to ui.max_rect().min, with a margin-free child Ui. The caller owns the
//! native 264 × 218 surface, its glass/rim, opening delay, focus/Esc dismissal,
//! and the independent full-screen submenu. No animation is added here.
use eframe::egui::{self, pos2, vec2, Color32, FontFamily, FontId, Pos2, Rect, Stroke};
use wacos_linux_preview::window_layout::LayoutAction;

pub const SIZE: egui::Vec2 = vec2(264.0, 218.0);
const MARGIN: f32 = 13.0;
const CELL_WIDTH: f32 = 54.0;
const CELL_HEIGHT: f32 = 44.0;
const ACCENT: Color32 = Color32::from_rgb(0, 99, 224); // Source (0, .39, .88).

#[derive(Default, Debug)]
pub struct MenuResponse {
    pub action: Option<LayoutAction>,
    /// Entering the full-screen row or releasing there requests the separate
    /// source submenu; it does not directly toggle full screen.
    pub fullscreen_requested: bool,
}

#[derive(Clone, Default)]
struct InputState {
    hover: Option<usize>,
    processed_frame: Option<u64>,
}

struct Icon {
    label: &'static str,
    id: i32,
    regions: &'static [[f32; 4]],
}

const QUARTERS: &[[f32; 4]] = &[
    [0.0, 0.0, 0.5, 0.5],
    [0.5, 0.0, 1.0, 0.5],
    [0.0, 0.5, 0.5, 1.0],
    [0.5, 0.5, 1.0, 1.0],
];
const MOVE: [Icon; 4] = [
    Icon {
        label: "左侧",
        id: 10,
        regions: &[[0.0, 0.0, 0.5, 1.0]],
    },
    Icon {
        label: "右侧",
        id: 11,
        regions: &[[0.5, 0.0, 1.0, 1.0]],
    },
    Icon {
        label: "顶部",
        id: 12,
        regions: &[[0.0, 0.0, 1.0, 0.5]],
    },
    Icon {
        label: "底部",
        id: 13,
        regions: &[[0.0, 0.5, 1.0, 1.0]],
    },
];
const MOVE_ALT: [Icon; 4] = [
    Icon {
        label: "左上角",
        id: 20,
        regions: &[[0.0, 0.0, 0.5, 0.5]],
    },
    Icon {
        label: "右上角",
        id: 21,
        regions: &[[0.5, 0.0, 1.0, 0.5]],
    },
    Icon {
        label: "左下角",
        id: 22,
        regions: &[[0.0, 0.5, 0.5, 1.0]],
    },
    Icon {
        label: "右下角",
        id: 23,
        regions: &[[0.5, 0.5, 1.0, 1.0]],
    },
];
const FILL: [Icon; 4] = [
    Icon {
        label: "填充",
        id: 1,
        regions: &[[0.0, 0.0, 1.0, 1.0]],
    },
    Icon {
        label: "左侧与右侧",
        id: 30,
        regions: &[[0.0, 0.0, 0.5, 1.0], [0.5, 0.0, 1.0, 1.0]],
    },
    Icon {
        label: "左侧与四分区",
        id: 31,
        regions: &[
            [0.0, 0.0, 0.5, 1.0],
            [0.5, 0.0, 1.0, 0.5],
            [0.5, 0.5, 1.0, 1.0],
        ],
    },
    Icon {
        label: "四分区",
        id: 32,
        regions: QUARTERS,
    },
];
const FILL_ALT: [Icon; 4] = [
    Icon {
        label: "居中",
        id: 2,
        regions: &[[0.2, 0.15, 0.8, 0.85]],
    },
    Icon {
        label: "右侧与左侧",
        id: 33,
        regions: &[[0.5, 0.0, 1.0, 1.0], [0.0, 0.0, 0.5, 1.0]],
    },
    Icon {
        label: "右侧与四分区",
        id: 34,
        regions: &[
            [0.5, 0.0, 1.0, 1.0],
            [0.0, 0.0, 0.5, 0.5],
            [0.0, 0.5, 0.5, 1.0],
        ],
    },
    Icon {
        label: "四分区",
        id: 32,
        regions: QUARTERS,
    },
];

fn icon(index: usize, alt: bool) -> &'static Icon {
    match (index < 4, alt) {
        (true, false) => &MOVE[index],
        (true, true) => &MOVE_ALT[index],
        (false, false) => &FILL[index - 4],
        (false, true) => &FILL_ALT[index - 4],
    }
}

fn cell_rect(index: usize) -> Rect {
    let gap = (SIZE.x - 2.0 * MARGIN - 4.0 * CELL_WIDTH) / 3.0;
    let x = MARGIN + (index % 4) as f32 * (CELL_WIDTH + gap);
    Rect::from_min_size(
        pos2(x, if index < 4 { 32.0 } else { 117.0 }),
        vec2(CELL_WIDTH, CELL_HEIGHT),
    )
}

fn fullscreen_rect() -> Rect {
    Rect::from_min_max(pos2(5.0, 182.0), pos2(259.0, 206.0))
}

fn contains(rect: Rect, point: Pos2) -> bool {
    point.x >= rect.min.x && point.x < rect.max.x && point.y >= rect.min.y && point.y < rect.max.y
}

fn hit_at(point: Pos2, clip: Rect) -> Option<usize> {
    if !clip.contains(point) {
        return None;
    }
    (0..8)
        .find(|&index| contains(cell_rect(index), point))
        .or_else(|| contains(fullscreen_rect(), point).then_some(8))
}

/// Gate menu events without changing the source's normal content colors.
pub fn disable_input(ui: &mut egui::Ui) {
    // Waiting for native focus, or routing input to the child, does not dim
    // the source menu. Ui::disable also changes painter opacity by default.
    let opacity = ui.opacity();
    ui.disable();
    ui.set_opacity(opacity);
}

/// Source tiling content only; no background, rim, focus or viewport commands.
/// A caller reusing this surface can give each opening a fresh Ui id to reset
/// its source hover state. The Alt argument is the caller's current Alt state.
pub fn show(ui: &mut egui::Ui, dark: bool, alt: bool, keep_fullscreen_hover: bool) -> MenuResponse {
    let ctx = ui.ctx();
    let key = egui::Id::new(("green-menu-content", ctx.viewport_id(), ui.id()));
    let frame = ctx.cumulative_frame_nr();
    let enabled = ui.is_enabled();
    let origin = ui.max_rect().min.to_vec2();
    let clip = ui
        .clip_rect()
        .intersect(Rect::from_min_size(ui.max_rect().min, SIZE));
    let local_clip = clip.translate(-origin);
    let events = ui.input(|input| input.events.clone());
    let (hover, response) = ctx.data_mut(|data| {
        let state = data.get_temp_mut_or_default::<InputState>(key);
        let mut response = MenuResponse::default();
        if !enabled {
            state.hover = None;
        } else if state.processed_frame != Some(frame) {
            // Repaint/discard passes must not execute one native release twice.
            // Process raw releases, not Response::clicked(): the Win32 source
            // accepts mouse-up without a same-cell (or even local) mouse-down.
            for event in events {
                match event {
                    egui::Event::PointerMoved(point) => {
                        let next = hit_at(point - origin, local_clip);
                        if next == Some(8) && state.hover != next {
                            response.fullscreen_requested = true;
                        }
                        state.hover = next;
                    }
                    egui::Event::PointerGone if !keep_fullscreen_hover => state.hover = None,
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers,
                    } => match hit_at(pos - origin, local_clip) {
                        Some(8) => response.fullscreen_requested = true,
                        Some(index) => {
                            // Match the source's WM_LBUTTONUP-time Alt state;
                            // a later modifier event in this frame cannot
                            // change the action already chosen by this release.
                            response.action = LayoutAction::from_id(icon(index, modifiers.alt).id);
                            response.fullscreen_requested = false;
                            // The source hides immediately after the first
                            // accepted action, before another mouse message.
                            break;
                        }
                        None => {}
                    },
                    _ => {}
                }
            }
        }
        state.processed_frame = Some(frame);
        (state.hover, response)
    });

    let text = if dark {
        alpha(true, 0.92)
    } else {
        alpha(false, 0.88)
    };
    let secondary = if dark {
        alpha(true, 0.55)
    } else {
        alpha(false, 0.50)
    };
    let painter = ui.painter().with_clip_rect(clip);
    let header = FontFamily::Name("finder-semibold".into());
    let header = if ui.fonts(|fonts| fonts.families().contains(&header)) {
        header
    } else {
        FontFamily::Proportional
    };
    for (range, title, y) in [(0..4, "移动和调整大小", 6.0), (4..8, "填充和排列", 91.0)]
    {
        let label = hover
            .filter(|index| range.contains(index))
            .map_or(title, |index| icon(index, alt).label);
        label_in_rect(
            &painter,
            Rect::from_min_max(pos2(14.0, y), pos2(251.0, y + 24.0)).translate(origin),
            label,
            FontId::new(13.0, header.clone()),
            secondary,
        );
    }
    for index in 0..8 {
        let cell = cell_rect(index).translate(origin);
        let hot = hover == Some(index);
        if hot {
            painter.rect_filled(cell, 9.0, alpha(dark, if dark { 0.12 } else { 0.07 }));
        }
        let screen = Rect::from_center_size(cell.center(), vec2(34.0, 24.0));
        for (region_index, region) in icon(index, alt).regions.iter().enumerate() {
            let occupied = Rect::from_min_max(
                screen.min + vec2(3.25 + 29.0 * region[0], 3.25 + 19.0 * region[1]),
                screen.min + vec2(1.75 + 29.0 * region[2], 1.75 + 19.0 * region[3]),
            );
            let color = if hot {
                ACCENT
            } else if region_index == 0 {
                text
            } else {
                secondary
            };
            painter.rect_filled(occupied, 2.0, color);
        }
        painter.rect_stroke(
            screen,
            5.0,
            Stroke::new(1.2, if hot { ACCENT } else { secondary }),
            egui::StrokeKind::Middle,
        );
    }
    for y in [85.0, 170.0] {
        painter.rect_filled(
            Rect::from_min_max(pos2(13.0, y), pos2(251.0, y + 1.0 / ctx.pixels_per_point()))
                .translate(origin),
            0.0,
            alpha(dark, 0.10),
        );
    }
    let fullscreen = fullscreen_rect().translate(origin);
    let fullscreen_hot = hover == Some(8) || keep_fullscreen_hover;
    if fullscreen_hot {
        painter.rect_filled(fullscreen, 8.0, ACCENT);
    }
    let full_color = if fullscreen_hot { Color32::WHITE } else { text };
    label_in_rect(
        &painter,
        Rect::from_min_max(pos2(14.0, 182.0), pos2(251.0, 206.0)).translate(origin),
        "全屏",
        FontId::proportional(13.0),
        full_color,
    );
    painter.line_segment(
        [pos2(243.0, 190.0) + origin, pos2(247.0, 194.0) + origin],
        Stroke::new(1.5, full_color),
    );
    painter.line_segment(
        [pos2(247.0, 194.0) + origin, pos2(243.0, 198.0) + origin],
        Stroke::new(1.5, full_color),
    );
    response
}

fn alpha(white: bool, opacity: f32) -> Color32 {
    let alpha = (opacity * 255.0).round() as u8;
    if white {
        Color32::from_white_alpha(alpha)
    } else {
        Color32::from_black_alpha(alpha)
    }
}

fn label_in_rect(painter: &egui::Painter, rect: Rect, label: &str, font: FontId, color: Color32) {
    let galley = painter.layout_no_wrap(label.to_owned(), font, color);
    painter
        .with_clip_rect(painter.clip_rect().intersect(rect))
        .galley(
            pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput};

    #[derive(Default)]
    struct Harness {
        ctx: egui::Context,
        time: f64,
        origin: Pos2,
    }
    impl Harness {
        fn frame(
            &mut self,
            alt: bool,
            keep: bool,
            enabled: bool,
            events: Vec<Event>,
        ) -> (MenuResponse, egui::FullOutput) {
            self.time += 0.02;
            let mut response = MenuResponse::default();
            let output = self.ctx.run(
                RawInput {
                    time: Some(self.time),
                    screen_rect: Some(Rect::from_min_size(
                        Pos2::ZERO,
                        SIZE + self.origin.to_vec2() * 2.0,
                    )),
                    events,
                    modifiers: Modifiers {
                        alt,
                        ..Modifiers::NONE
                    },
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            let mut body = ui.new_child(
                                egui::UiBuilder::new()
                                    .id_salt("body")
                                    .max_rect(Rect::from_min_size(self.origin, SIZE)),
                            );
                            if !enabled {
                                disable_input(&mut body);
                            }
                            response = show(&mut body, false, alt, keep);
                        });
                },
            );
            assert!(output
                .viewport_output
                .values()
                .all(|v| v.commands.is_empty()));
            assert!(self.ctx.memory(|memory| memory.focused().is_none()));
            (response, output)
        }
    }

    fn release(position: Pos2, alt: bool) -> Event {
        Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers {
                alt,
                ..Modifiers::NONE
            },
        }
    }
    fn labels(output: &egui::FullOutput) -> Vec<String> {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn hidden_or_unfocused_content_keeps_normal_paint_without_routing_input() {
        let mut h = Harness::default();
        let (_, normal) = h.frame(false, false, true, vec![]);
        let point = cell_rect(0).center();
        let (response, hidden) = h.frame(
            false,
            false,
            false,
            vec![
                Event::PointerMoved(fullscreen_rect().center()),
                release(point, false),
            ],
        );
        assert!(response.action.is_none());
        assert!(!response.fullscreen_requested);
        assert_eq!(hidden.shapes, normal.shapes);
        let (response, visible) = h.frame(false, false, true, vec![]);
        assert!(response.action.is_none());
        assert!(!response.fullscreen_requested);
        assert_eq!(visible.shapes, normal.shapes);
        assert_eq!(
            h.frame(false, false, true, vec![release(point, false)])
                .0
                .action,
            Some(LayoutAction::Left)
        );
    }

    #[test]
    fn native_release_without_local_press_activates_exact_source_cells_and_alt_variants() {
        for (alt, ids) in [
            (false, [10, 11, 12, 13, 1, 30, 31, 32]),
            (true, [20, 21, 22, 23, 2, 33, 34, 32]),
        ] {
            let mut h = Harness::default();
            h.frame(alt, false, true, vec![]);
            for (index, id) in ids.into_iter().enumerate() {
                // Distinct physical release coordinates; no Response click
                // target or invented preceding down event is involved.
                let (response, _) = h.frame(
                    alt,
                    false,
                    true,
                    vec![release(cell_rect(index).center(), alt)],
                );
                assert_eq!(response.action, LayoutAction::from_id(id));
                assert!(!response.fullscreen_requested);
            }
        }
    }

    #[test]
    fn batched_alt_changes_after_release_cannot_retarget_the_selected_action() {
        // egui-winit represents native Alt modifier changes in the final
        // RawInput.modifiers, while each pointer event preserves its own
        // modifier snapshot. Alt itself is not an egui Key event. This is a
        // native batch with Alt down, mouse down/up, then Alt up before paint;
        // the reverse case also protects a later Alt down from changing a
        // release that already selected the ordinary palette.
        for (release_alt, final_alt, expected) in [(true, false, 20), (false, true, 10)] {
            let mut h = Harness::default();
            h.frame(false, false, true, vec![]);
            let point = cell_rect(0).center();
            let mut press = release(point, release_alt);
            if let Event::PointerButton { pressed, .. } = &mut press {
                *pressed = true;
            }
            let (response, _) = h.frame(
                final_alt,
                false,
                true,
                vec![
                    Event::PointerMoved(point),
                    press,
                    release(point, release_alt),
                ],
            );
            assert_eq!(response.action, LayoutAction::from_id(expected));
            assert!(!response.fullscreen_requested);
            assert!(h.frame(final_alt, false, true, vec![]).0.action.is_none());
        }
    }

    #[test]
    fn hover_changes_only_its_section_caption_and_alt_updates_without_pointer_motion() {
        let mut h = Harness::default();
        let (_, plain) = h.frame(false, false, true, vec![]);
        assert_eq!(labels(&plain), ["移动和调整大小", "填充和排列", "全屏"]);
        let (_, hovered) = h.frame(
            false,
            false,
            true,
            vec![Event::PointerMoved(pos2(40.0, 54.0))],
        );
        assert_eq!(labels(&hovered), ["左侧", "填充和排列", "全屏"]);
        let (_, alt) = h.frame(true, false, true, vec![]);
        assert_eq!(labels(&alt), ["左上角", "填充和排列", "全屏"]);
        let (_, second) = h.frame(
            true,
            false,
            true,
            vec![Event::PointerMoved(pos2(40.0, 139.0))],
        );
        assert_eq!(labels(&second), ["移动和调整大小", "居中", "全屏"]);
        let (_, leave) = h.frame(true, false, true, vec![Event::PointerGone]);
        assert_eq!(labels(&leave), ["移动和调整大小", "填充和排列", "全屏"]);
    }

    #[test]
    fn gaps_half_open_edges_secondary_release_and_disabled_ui_do_not_activate() {
        let mut h = Harness::default();
        h.frame(false, false, true, vec![]);
        for point in [
            pos2(12.9, 54.0),
            pos2(67.0, 54.0),
            pos2(69.0, 54.0),
            pos2(40.0, 76.0),
            pos2(40.0, 116.9),
            pos2(259.0, 194.0),
            pos2(40.0, 206.0),
        ] {
            let (response, _) = h.frame(false, false, true, vec![release(point, false)]);
            assert!(response.action.is_none(), "{point:?}");
            assert!(!response.fullscreen_requested, "{point:?}");
        }
        let mut secondary = release(pos2(40.0, 54.0), false);
        if let Event::PointerButton { button, .. } = &mut secondary {
            *button = PointerButton::Secondary;
        }
        assert!(h
            .frame(false, false, true, vec![secondary])
            .0
            .action
            .is_none());
        assert!(h
            .frame(false, false, false, vec![release(pos2(40.0, 54.0), false)])
            .0
            .action
            .is_none());
    }

    #[test]
    fn fullscreen_requests_on_entry_or_release_and_remains_highlighted_for_submenu() {
        let mut h = Harness::default();
        h.frame(false, false, true, vec![]);
        assert!(
            h.frame(
                false,
                false,
                true,
                vec![Event::PointerMoved(pos2(40.0, 194.0))]
            )
            .0
            .fullscreen_requested
        );
        assert!(!h.frame(false, true, true, vec![]).0.fullscreen_requested);
        let (response, output) = h.frame(false, true, true, vec![Event::PointerGone]);
        assert!(!response.fullscreen_requested);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.rect == fullscreen_rect() && rect.fill == ACCENT)));
        let (response, _) = h.frame(false, true, true, vec![release(pos2(40.0, 194.0), false)]);
        assert!(response.fullscreen_requested);
        assert!(response.action.is_none());
    }

    #[test]
    fn shadow_margin_translates_both_painted_vectors_and_release_coordinates() {
        let mut h = Harness {
            origin: pos2(24.0, 24.0),
            ..Default::default()
        };
        let (_, output) = h.frame(false, false, true, vec![]);
        let expected = Rect::from_min_size(pos2(47.0, 66.0), vec2(34.0, 24.0));
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.rect == expected && rect.stroke.width == 1.2)));
        assert!(h
            .frame(false, false, true, vec![release(pos2(40.0, 54.0), false)])
            .0
            .action
            .is_none());
        let (response, hovered) = h.frame(
            false,
            false,
            true,
            vec![
                Event::PointerMoved(pos2(64.0, 78.0)),
                release(pos2(64.0, 78.0), false),
            ],
        );
        assert_eq!(response.action, LayoutAction::from_id(10));
        assert_eq!(labels(&hovered), ["左侧", "填充和排列", "全屏"]);
        assert!(
            h.frame(
                false,
                false,
                true,
                vec![Event::PointerMoved(pos2(64.0, 218.0))]
            )
            .0
            .fullscreen_requested
        );
    }

    #[test]
    fn only_first_release_action_is_returned_and_another_pass_cannot_repeat_it() {
        let mut h = Harness::default();
        h.frame(false, false, true, vec![]);
        let mut results = Vec::new();
        let _ = h.ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
                events: vec![
                    release(pos2(40.0, 54.0), false),
                    release(pos2(40.0, 139.0), false),
                ],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        results.push(show(ui, false, false, false));
                        results.push(show(ui, false, false, false));
                    });
            },
        );
        assert_eq!(results[0].action, LayoutAction::from_id(10));
        assert!(results[1].action.is_none());
    }
}
