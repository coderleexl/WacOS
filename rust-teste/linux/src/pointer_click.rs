//! Native title-bar click pairing. Win32 double clicks require both time and
//! proximity; egui 0.33.3's global click count only compares timestamps.
//! Keep the native target and viewport identity without changing the framework.
use eframe::egui::{self, Id, Pos2, Response, Ui};

#[derive(Clone, Copy)]
struct Click {
    target: Id,
    position: Pos2,
    time: f64,
}

#[derive(Clone, Default)]
struct TitleClicks {
    previous: Option<Click>,
    frame: Option<u64>,
}

/// Call once for the native title drag region on every UI frame, including
/// frames clicked elsewhere. Ordinary controls, dragging and focus loss break
/// the pair. A consumed pair cannot also become a triple-click activation.
pub(super) fn title_double_clicked(ui: &Ui, response: &Response) -> bool {
    let ctx = ui.ctx();
    let key = Id::new(("native-title-click-pair", ctx.viewport_id()));
    let frame = ctx.cumulative_frame_nr();
    let (time, releases, focused) = ui.input(|input| {
        let origin = input
            .viewport()
            .inner_rect
            .map_or(egui::Vec2::ZERO, |r| r.min.to_vec2());
        let releases: Vec<_> = input
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    pos,
                    ..
                } => Some(
                    response
                        .interact_rect
                        .contains(*pos)
                        .then_some(*pos + origin),
                ),
                egui::Event::PointerButton {
                    button,
                    pressed: true,
                    ..
                } if *button != egui::PointerButton::Primary => Some(None),
                _ => None,
            })
            .collect();
        (
            input.time,
            releases,
            input.viewport().focused.unwrap_or(true),
        )
    });
    let (delay, distance) = ctx.options(|options| {
        (
            options.input_options.max_double_click_delay,
            options.input_options.max_click_dist,
        )
    });
    // Response queries may read Context; finish them before its data write lock.
    let interrupted = !ui.is_enabled() || !focused || response.dragged();
    let clicked = response.clicked();
    ctx.data_mut(|data| {
        let state = data.get_temp_mut_or_default::<TitleClicks>(key);
        if state.frame == Some(frame) {
            return false;
        }
        state.frame = Some(frame);
        if interrupted {
            state.previous = None;
            return false;
        }
        let mut toggle = false;
        // A slow native render can batch down/up/down/up into one RawInput.
        // The Response is only one boolean; preserve all accepted releases so
        // a real pair is not reduced to one click. A release outside this title
        // or another mouse button interrupts the sequence in event order.
        for position in releases {
            let Some(position) = position.filter(|_| clicked) else {
                state.previous = None;
                continue;
            };
            let paired = state.previous.is_some_and(|previous| {
                previous.target == response.id
                    && (0.0..=delay).contains(&(time - previous.time))
                    && previous.position.distance(position) <= distance
            });
            state.previous = (!paired).then_some(Click {
                target: response.id,
                position,
                time,
            });
            toggle ^= paired;
        }
        toggle
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Event, Modifiers, PointerButton, RawInput, Rect, Sense, ViewportId};

    #[derive(Default)]
    struct Harness {
        ctx: egui::Context,
        toggles: usize,
        egui_double: bool,
        egui_triple: bool,
    }
    impl Harness {
        fn frame(
            &mut self,
            time: f64,
            events: Vec<Event>,
            target: &'static str,
            viewport: ViewportId,
        ) {
            let mut input = RawInput {
                time: Some(time),
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))),
                viewport_id: viewport,
                ..Default::default()
            };
            input.viewports.entry(viewport).or_default().focused = Some(true);
            let _ = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let response = ui.interact(
                        Rect::from_min_max(pos2(10.0, 10.0), pos2(590.0, 50.0)),
                        Id::new(target),
                        Sense::click_and_drag(),
                    );
                    self.egui_double |= response.double_clicked();
                    self.egui_triple |= response.triple_clicked();
                    if title_double_clicked(ui, &response) {
                        self.toggles += 1;
                    }
                    assert!(!title_double_clicked(ui, &response), "one action per frame");
                    ui.interact(
                        Rect::from_min_max(pos2(10.0, 70.0), pos2(590.0, 390.0)),
                        Id::new("content"),
                        Sense::click(),
                    );
                });
            });
        }
        fn click(&mut self, time: f64, position: Pos2, target: &'static str, viewport: ViewportId) {
            self.button(time, position, target, viewport, PointerButton::Primary);
        }
        fn button(
            &mut self,
            time: f64,
            position: Pos2,
            target: &'static str,
            viewport: ViewportId,
            button: PointerButton,
        ) {
            for (offset, pressed) in [(0.0, true), (0.01, false)] {
                self.frame(
                    time + offset,
                    vec![
                        Event::PointerMoved(position),
                        Event::PointerButton {
                            pos: position,
                            button,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    target,
                    viewport,
                );
            }
        }
        fn new() -> Self {
            let mut h = Self::default();
            h.frame(0.0, vec![], "title", ViewportId::ROOT);
            h
        }
    }

    #[test]
    fn content_then_title_does_not_maximize_but_two_title_clicks_do() {
        let mut h = Harness::new();
        h.click(1.0, pos2(100.0, 200.0), "title", ViewportId::ROOT);
        h.click(1.1, pos2(100.0, 25.0), "title", ViewportId::ROOT);
        assert!(
            h.egui_double,
            "fixture reproduces old global counter false positive"
        );
        assert_eq!(h.toggles, 0);
        h.click(1.2, pos2(100.0, 25.0), "title", ViewportId::ROOT);
        assert!(
            h.egui_triple,
            "valid title pair can be egui's global triple click"
        );
        assert_eq!(h.toggles, 1);
        h.click(1.3, pos2(100.0, 25.0), "title", ViewportId::ROOT);
        assert_eq!(h.toggles, 1, "consumed pair cannot repeat");
    }
    #[test]
    fn far_apart_or_expired_title_clicks_do_not_pair() {
        let mut h = Harness::new();
        h.click(1.0, pos2(40.0, 25.0), "title", ViewportId::ROOT);
        h.click(1.1, pos2(540.0, 25.0), "title", ViewportId::ROOT);
        assert!(h.egui_double);
        assert_eq!(h.toggles, 0);
        h.click(2.0, pos2(540.0, 25.0), "title", ViewportId::ROOT);
        assert_eq!(h.toggles, 0);
        h.click(2.1, pos2(542.0, 25.0), "title", ViewportId::ROOT);
        assert_eq!(h.toggles, 1);
    }
    #[test]
    fn content_and_secondary_clicks_interrupt_a_pending_title_pair() {
        let mut h = Harness::new();
        h.click(1.0, pos2(100.0, 25.0), "title", ViewportId::ROOT);
        h.click(1.08, pos2(100.0, 200.0), "title", ViewportId::ROOT);
        h.click(1.16, pos2(100.0, 25.0), "title", ViewportId::ROOT);
        assert_eq!(h.toggles, 0);
        h.button(
            1.22,
            pos2(100.0, 25.0),
            "title",
            ViewportId::ROOT,
            PointerButton::Secondary,
        );
        h.click(1.3, pos2(100.0, 25.0), "title", ViewportId::ROOT);
        assert_eq!(h.toggles, 0);
        h.click(1.4, pos2(100.0, 25.0), "title", ViewportId::ROOT);
        assert_eq!(h.toggles, 1);
    }
    #[test]
    fn different_targets_and_native_viewports_do_not_pair() {
        let mut h = Harness::new();
        h.click(1.0, pos2(100.0, 25.0), "title", ViewportId::ROOT);
        h.frame(1.04, vec![], "replacement-title", ViewportId::ROOT);
        h.click(
            1.1,
            pos2(100.0, 25.0),
            "replacement-title",
            ViewportId::ROOT,
        );
        assert_eq!(h.toggles, 0);
        let child = ViewportId::from_hash_of("settings");
        h.frame(1.14, vec![], "replacement-title", child);
        h.click(1.2, pos2(100.0, 25.0), "replacement-title", child);
        assert_eq!(h.toggles, 0);
        h.click(1.3, pos2(100.0, 25.0), "replacement-title", child);
        assert_eq!(h.toggles, 1);
    }
    #[test]
    fn same_frame_press_and_release_still_pair() {
        let mut h = Harness::new();
        let point = pos2(100.0, 25.0);
        for time in [1.0, 1.1] {
            h.frame(
                time,
                vec![
                    Event::PointerMoved(point),
                    Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                    Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    },
                ],
                "title",
                ViewportId::ROOT,
            );
        }
        assert_eq!(h.toggles, 1);
    }
    #[test]
    fn two_complete_native_clicks_in_one_frame_still_pair() {
        let mut h = Harness::new();
        let point = pos2(100.0, 25.0);
        let mut events = vec![Event::PointerMoved(point)];
        for pressed in [true, false, true, false] {
            events.push(Event::PointerButton {
                pos: point,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        h.frame(1.0, events, "title", ViewportId::ROOT);
        assert!(h.egui_double);
        assert_eq!(h.toggles, 1);
    }
    #[test]
    fn batched_clicks_preserve_content_and_distance_boundaries() {
        for first in [pos2(100.0, 200.0), pos2(400.0, 25.0)] {
            let mut h = Harness::new();
            let mut events = Vec::new();
            for point in [first, pos2(100.0, 25.0)] {
                events.push(Event::PointerMoved(point));
                for pressed in [true, false] {
                    events.push(Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            h.frame(1.0, events, "title", ViewportId::ROOT);
            assert!(h.egui_double);
            assert_eq!(h.toggles, 0);
            h.click(1.1, pos2(100.0, 25.0), "title", ViewportId::ROOT);
            assert_eq!(h.toggles, 1);
        }
    }
}
