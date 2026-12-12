//! Shared hover regions from the original Rust window controls.
//!
//! Finder: apps/finder/src/pasta.rs::over_lights_area (219–220),
//! main.rs::on_mouse_move (1593–1607), desenho.rs::draw_lights (569, 591).
//! Settings: apps/ajustes/src/main.rs WM_MOUSEMOVE (2971–2975) and
//! draw_lights (1505, 1522). Sharing hover does not register a group click target.
use eframe::egui::{pos2, Pos2, Rect, Ui};

#[derive(Clone, Copy, Debug)]
pub enum Group {
    /// Pass the actual source layout centers; no theme geometry is inferred.
    Finder {
        center_y: f32,
        last_center_x: f32,
    },
    Settings,
}

impl Group {
    fn contains(self, pointer: Pos2) -> bool {
        match self {
            Self::Finder {
                center_y,
                last_center_x,
            } => {
                pointer.x >= 5.0
                    && pointer.x < last_center_x + 15.0
                    && (pointer.y - center_y).abs() <= 10.0
            }
            Self::Settings => pointer.x >= 10.0 && pointer.x < 84.0 && pointer.y < 40.0,
        }
    }

    /// Visual state only. Register no widget, take no focus, and consume no
    /// event: individual 16/18-point click targets remain with their callers.
    pub fn hovered(self, ui: &Ui) -> bool {
        let bounds = match self {
            Self::Finder {
                center_y,
                last_center_x,
            } => Rect::from_min_max(
                pos2(5.0, center_y - 10.0),
                pos2(last_center_x + 15.0, center_y + 10.0),
            ),
            Self::Settings => Rect::from_min_max(pos2(10.0, 0.0), pos2(84.0, 40.0)),
        };
        ui.is_enabled()
            && ui.rect_contains_pointer(bounds)
            && ui.input(|input| input.pointer.hover_pos().is_some_and(|p| self.contains(p)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, vec2, Event, Id, Modifiers, PointerButton, RawInput, Sense};

    const FINDER: Group = Group::Finder {
        center_y: 26.0,
        last_center_x: 72.0,
    };

    #[test]
    fn source_edges_and_gaps_are_distinct_from_click_targets() {
        for p in [pos2(5.0, 26.0), pos2(37.0, 26.0), pos2(86.9, 36.0)] {
            assert!(FINDER.contains(p));
        }
        for p in [pos2(4.9, 26.0), pos2(87.0, 26.0), pos2(37.0, 36.1)] {
            assert!(!FINDER.contains(p));
        }
        for p in [pos2(10.0, 0.0), pos2(34.0, 25.0), pos2(83.9, 39.9)] {
            assert!(Group::Settings.contains(p));
        }
        for p in [pos2(9.9, 25.0), pos2(84.0, 25.0), pos2(34.0, 40.0)] {
            assert!(!Group::Settings.contains(p));
        }
    }

    #[derive(Default)]
    struct Harness {
        ctx: egui::Context,
        without_group: bool,
        hovered: bool,
        clicked: Vec<usize>,
        time: f64,
    }

    impl Harness {
        fn frame(&mut self, group: Group, focused: bool, enabled: bool, events: Vec<Event>) {
            self.time += 0.02;
            let mut input = RawInput {
                time: Some(self.time),
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
                focused,
                ..Default::default()
            };
            input
                .viewports
                .entry(input.viewport_id)
                .or_default()
                .focused = Some(focused);
            let output = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        if !enabled {
                            ui.disable();
                        }
                        self.hovered = !self.without_group && group.hovered(ui);
                        let (first, y, diameter) = match group {
                            Group::Finder { center_y, .. } => (26.0, center_y, 16.0),
                            Group::Settings => (23.0, 25.0, 18.0),
                        };
                        for index in 0..3 {
                            let center = pos2(first + 23.0 * index as f32, y);
                            if ui
                                .interact(
                                    Rect::from_center_size(center, vec2(diameter, diameter)),
                                    Id::new(("light", index)),
                                    Sense::click(),
                                )
                                .clicked()
                            {
                                self.clicked.push(index);
                            }
                        }
                    });
            });
            assert!(output
                .viewport_output
                .values()
                .all(|v| v.commands.is_empty()));
            assert!(self.ctx.memory(|m| m.focused().is_none()));
        }

        fn click(&mut self, group: Group, position: Pos2) {
            for pressed in [true, false] {
                self.frame(
                    group,
                    true,
                    true,
                    vec![
                        Event::PointerMoved(position),
                        Event::PointerButton {
                            pos: position,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        }
    }

    #[test]
    fn real_pointer_events_hover_inactive_group_and_leave_without_focus_commands() {
        for (group, gap) in [
            (FINDER, pos2(37.0, 26.0)),
            (Group::Settings, pos2(34.0, 25.0)),
        ] {
            let mut h = Harness::default();
            h.frame(group, false, true, vec![]);
            h.frame(group, false, true, vec![Event::PointerMoved(gap)]);
            assert!(h.hovered, "inactive windows still show the whole group");
            h.frame(
                group,
                false,
                true,
                vec![Event::PointerMoved(pos2(100.0, 25.0))],
            );
            assert!(!h.hovered);
            h.frame(group, false, true, vec![Event::PointerMoved(gap)]);
            assert!(h.hovered);
            h.frame(group, false, true, vec![Event::PointerGone]);
            assert!(!h.hovered);
            h.frame(group, true, false, vec![Event::PointerMoved(gap)]);
            assert!(
                !h.hovered,
                "a disabled underlying UI must not react through a modal"
            );
        }
    }

    #[test]
    fn group_hover_does_not_change_existing_button_click_targeting() {
        for (group, gap, first, y) in [
            (FINDER, pos2(37.0, 26.0), 26.0, 26.0),
            (Group::Settings, pos2(34.0, 25.0), 23.0, 25.0),
        ] {
            let mut h = Harness::default();
            let mut previous = Harness {
                without_group: true,
                ..Default::default()
            };
            h.frame(group, true, true, vec![]);
            previous.frame(group, true, true, vec![]);
            h.click(group, gap);
            previous.click(group, gap);
            assert!(h.hovered);
            // egui may choose a nearby small button with its existing hit-test
            // search radius. Adding group hover must neither add nor remove it.
            assert_eq!(h.clicked, previous.clicked);
            let prior = h.clicked.len();
            for index in 0..3 {
                h.click(group, pos2(first + index as f32 * 23.0, y));
                previous.click(group, pos2(first + index as f32 * 23.0, y));
            }
            assert_eq!(h.clicked, previous.clicked);
            assert_eq!(h.clicked[prior..], [0, 1, 2]);
        }
    }
}
