//! Finder's Go to Folder sheet, from apps/finder/src/painel.rs:284–543.
//!
//! The original collects six suggestions but its fixed 183-point sheet paints
//! only five. Keep its five-row geometry and scroll that window when the sixth
//! suggestion is selected, so a keyboard-selected target is never invisible.
use eframe::egui::{self, pos2, vec2, Color32, FontId, Rect, Sense, Stroke};
use wacos_linux_preview::finder_navigation::{NavigationTarget, PathNavigator};

pub(super) enum GoToOutcome {
    None,
    Cancel,
    Navigate(NavigationTarget),
    /// Parent launches its supported Linux terminal in this directory. Input
    /// is matched against a fixed alias list, never interpreted as shell code.
    Terminal {
        directory_uri: String,
    },
}

pub(super) struct GoToSheet {
    navigator: PathNavigator,
    current: String,
    text: String,
    selected: usize,
    first_visible: usize,
    opened: bool,
    waker_set: bool,
}

impl GoToSheet {
    pub(super) fn new(location: &str) -> Self {
        Self {
            navigator: PathNavigator::new(location),
            current: location.to_owned(),
            text: String::new(),
            selected: 0,
            first_visible: 0,
            opened: false,
            waker_set: false,
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, dark: bool, accent: Color32) -> GoToOutcome {
        let ctx = ui.ctx().clone();
        if !self.waker_set {
            let ctx = ctx.clone();
            let viewport = ctx.viewport_id();
            self.navigator
                .set_waker(move || ctx.request_repaint_of(viewport));
            self.waker_set = true;
        }
        self.navigator.poll();
        let enabled = ui.is_enabled();
        let first_frame = !self.opened;
        self.opened = true;
        let canvas = ui.max_rect();
        let width = 460.0_f32.min((canvas.width() - 20.0).max(1.0));
        let panel = Rect::from_min_size(
            pos2(canvas.center().x - width * 0.5, canvas.top() + 8.0),
            vec2(width, 183.0),
        );
        let area_id = ui.id().with("finder-go-to");
        let input_id = area_id.with("path");
        let area = egui::Area::new(area_id)
            .order(egui::Order::Foreground)
            .fixed_pos(panel.min)
            .movable(false)
            .constrain(false)
            .fade_in(false)
            .sense(Sense::hover());
        if enabled {
            ctx.memory_mut(|memory| memory.set_modal_layer(area.layer()));
        }
        // Consume these before TextEdit: Tab must complete the selected path,
        // and Enter must not surrender focus on a failed asynchronous lookup.
        let keys = if enabled {
            take_sheet_keys(&ctx)
        } else {
            Vec::new()
        };
        let mut cancel = keys.contains(&egui::Key::Escape);
        if enabled && !first_frame {
            cancel |= ctx.input(|input| {
                input.pointer.any_pressed()
                    && input
                        .pointer
                        .interact_pos()
                        .is_some_and(|point| !panel.contains(point))
            });
        }
        if cancel {
            ctx.memory_mut(|memory| memory.surrender_focus(input_id));
            consume_remaining_keyboard(&ctx);
            return GoToOutcome::Cancel;
        }
        let mut outcome = GoToOutcome::None;
        area.show(&ctx, |sheet| {
            sheet.set_min_size(panel.size());
            sheet.set_max_size(panel.size());
            sheet.set_clip_rect(canvas);
            if !enabled {
                sheet.disable();
                sheet.set_opacity(1.0);
            }
            let ink = if dark {
                Color32::from_rgb(245, 245, 247)
            } else {
                Color32::from_rgb(28, 28, 31)
            };
            let monochrome = if dark { Color32::WHITE } else { Color32::BLACK };
            let secondary = monochrome.gamma_multiply(0.50);
            let face = if dark {
                Color32::from_rgb(43, 43, 46)
            } else {
                Color32::from_rgb(250, 250, 250)
            };
            for k in (1..=4).rev() {
                let k = k as f32;
                let shadow = Rect::from_min_max(
                    panel.min + vec2(-1.5 * k, -k + 4.0),
                    panel.max + vec2(1.5 * k, 2.5 * k),
                );
                sheet.painter().rect_filled(
                    shadow,
                    16.0 + k,
                    Color32::from_black_alpha(if dark { 26 } else { 13 }),
                );
            }
            sheet.painter().rect_filled(panel, 16.0, face);
            sheet.painter().rect_stroke(
                panel.shrink(0.5),
                15.5,
                Stroke::new(
                    1.0,
                    if dark {
                        Color32::from_white_alpha(36)
                    } else {
                        Color32::from_black_alpha(26)
                    },
                ),
                egui::StrokeKind::Middle,
            );
            sheet.painter().rect_filled(
                Rect::from_min_max(
                    pos2(panel.left(), panel.top() + 34.0),
                    pos2(panel.right(), panel.top() + 35.0),
                ),
                0.0,
                monochrome.gamma_multiply(0.10),
            );
            let field = Rect::from_min_max(
                panel.min + vec2(16.0, 0.0),
                pos2(panel.right() - 44.0, panel.top() + 34.0),
            );
            sheet.visuals_mut().selection.bg_fill = accent.gamma_multiply(0.30);
            sheet.visuals_mut().selection.stroke = Stroke::new(1.0, ink);
            // The source keeps caret input active across list clicks and async
            // errors. This modal has exactly one focusable text control.
            if enabled {
                ctx.memory_mut(|memory| memory.request_focus(input_id));
            }
            let response = sheet.put(
                field,
                egui::TextEdit::singleline(&mut self.text)
                    .id(input_id)
                    .font(FontId::proportional(17.0))
                    .frame(false)
                    .margin(egui::Margin::ZERO)
                    .vertical_align(egui::Align::Center)
                    .text_color(ink)
                    .hint_text(egui::RichText::new("输入路径").color(secondary))
                    .lock_focus(true),
            );
            if response.changed() {
                self.text_changed();
            }
            for key in &keys {
                match key {
                    egui::Key::ArrowDown => {
                        self.selected = (self.selected + 1)
                            .min(self.navigator.suggestions().len().saturating_sub(1));
                    }
                    egui::Key::ArrowUp => self.selected = self.selected.saturating_sub(1),
                    egui::Key::Tab => {
                        if let Some(suggestion) = self.navigator.suggestions().get(self.selected) {
                            self.text = suggestion.completion.clone();
                            self.text_changed();
                            cursor_to_end(&ctx, input_id, &self.text);
                            ctx.request_repaint();
                        }
                    }
                    egui::Key::Enter => outcome = self.accept(),
                    _ => {}
                }
            }
            let close_center = pos2(panel.right() - 24.0, panel.top() + 17.0);
            sheet
                .painter()
                .circle_filled(close_center, 7.5, monochrome.gamma_multiply(0.45));
            let close_ink = if dark { face } else { Color32::WHITE };
            for direction in [-1.0, 1.0] {
                sheet.painter().line_segment(
                    [
                        close_center + vec2(-3.0, direction * 3.0),
                        close_center + vec2(3.0, -direction * 3.0),
                    ],
                    Stroke::new(1.5, close_ink),
                );
            }
            // Match the source's full right-hand 40×34 close hit region.
            let close = Rect::from_min_max(
                pos2(panel.right() - 40.0, panel.top()),
                pos2(panel.right(), panel.top() + 34.0),
            );
            if sheet
                .interact(close, area_id.with("close"), Sense::click())
                .clicked()
            {
                outcome = GoToOutcome::Cancel;
            }
            self.keep_selected_visible();
            let heading = if let Some(error) = self.navigator.error() {
                Some((error.to_owned(), Color32::from_rgb(218, 103, 85)))
            } else if !self.navigator.suggestions().is_empty() {
                Some(("前往文件夹：".to_owned(), secondary))
            } else if self.navigator.busy() {
                Some(("正在读取…".to_owned(), secondary))
            } else {
                None
            };
            if let Some((heading, color)) = heading {
                let clip = Rect::from_min_max(
                    panel.min + vec2(18.0, 46.0),
                    pos2(
                        panel.right() - 18.0,
                        if self.navigator.suggestions().is_empty() {
                            panel.bottom() - 8.0
                        } else {
                            panel.top() + 66.0
                        },
                    ),
                );
                let galley = sheet.painter().layout(
                    heading,
                    weighted_font(sheet, 13.0, "finder-semibold"),
                    color,
                    clip.width(),
                );
                sheet.painter().with_clip_rect(clip).galley(
                    clip.min + vec2(0.0, ((20.0 - galley.size().y) * 0.5).max(0.0)),
                    galley,
                    color,
                );
            }
            let prefix = typed_prefix_len(&self.text);
            let suggestions: Vec<_> = self
                .navigator
                .suggestions()
                .iter()
                .enumerate()
                .skip(self.first_visible)
                .take(5)
                .map(|(index, suggestion)| (index, suggestion.label.clone()))
                .collect();
            for (visible, (index, label)) in suggestions.iter().enumerate() {
                let y = panel.top() + 68.0 + visible as f32 * 22.0;
                let row = Rect::from_min_max(
                    pos2(panel.left() + 10.0, y),
                    pos2(panel.right() - 10.0, y + 22.0),
                );
                let selected = *index == self.selected;
                if selected {
                    sheet.painter().rect_filled(row, 11.0, accent);
                }
                let color = if selected { Color32::WHITE } else { ink };
                let text_rect = Rect::from_min_max(
                    pos2(panel.left() + 18.0, y),
                    pos2(panel.right() - 18.0, y + 22.0),
                );
                draw_breadcrumb(sheet, text_rect, label, prefix, color);
                if sheet
                    .interact(row, area_id.with(("suggestion", index)), Sense::click())
                    .clicked()
                {
                    self.selected = *index;
                    outcome = self.accept();
                }
            }
        });
        if enabled {
            consume_remaining_keyboard(&ctx);
            // Apply asynchronous acceptance only after current-frame edits.
            // A fresh keystroke invalidates even an already completed reply.
            if matches!(outcome, GoToOutcome::None) {
                if let Some(target) = self.navigator.take_accepted() {
                    outcome = GoToOutcome::Navigate(target);
                }
            }
        }
        if !matches!(outcome, GoToOutcome::None) {
            ctx.memory_mut(|memory| memory.surrender_focus(input_id));
        }
        outcome
    }

    fn text_changed(&mut self) {
        self.navigator.set_text(&self.text);
        self.selected = 0;
        self.first_visible = 0;
    }

    fn keep_selected_visible(&mut self) {
        self.selected = self
            .selected
            .min(self.navigator.suggestions().len().saturating_sub(1));
        if self.selected < self.first_visible {
            self.first_visible = self.selected;
        } else if self.selected >= self.first_visible + 5 {
            self.first_visible = self.selected - 4;
        }
    }

    fn accept(&mut self) -> GoToOutcome {
        if is_terminal_alias(&self.text) {
            return GoToOutcome::Terminal {
                directory_uri: self.current.clone(),
            };
        }
        let selected =
            (self.selected < self.navigator.suggestions().len()).then_some(self.selected);
        self.navigator.accept(selected);
        GoToOutcome::None
    }
}

fn is_terminal_alias(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "cmd"
            | "cmd.exe"
            | "powershell"
            | "powershell.exe"
            | "pwsh"
            | "pwsh.exe"
            | "wt"
            | "wt.exe"
            | "terminal"
            | "bash"
            | "sh"
    )
}

fn take_sheet_keys(ctx: &egui::Context) -> Vec<egui::Key> {
    ctx.input_mut(|input| {
        let mut keys = Vec::new();
        input.events.retain(|event| {
            if let egui::Event::Key { key, pressed, .. } = event {
                if matches!(
                    key,
                    egui::Key::ArrowUp
                        | egui::Key::ArrowDown
                        | egui::Key::Tab
                        | egui::Key::Enter
                        | egui::Key::Escape
                ) {
                    if *pressed {
                        keys.push(*key);
                    }
                    return false;
                }
            }
            true
        });
        keys
    })
}

fn consume_remaining_keyboard(ctx: &egui::Context) {
    ctx.input_mut(|input| {
        input.events.retain(|event| match event {
            // Native capture is processed after the sheet and does not invoke
            // a file operation. Keep its diagnostic key available to the host.
            egui::Event::Key { key, .. } => *key == egui::Key::F12,
            egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut | egui::Event::Copy => {
                false
            }
            _ => true,
        });
    });
}

fn cursor_to_end(ctx: &egui::Context, id: egui::Id, text: &str) {
    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(text.chars().count()),
            )));
        state.store(ctx, id);
    }
}

fn weighted_font(ui: &egui::Ui, size: f32, name: &str) -> FontId {
    let family = egui::FontFamily::Name(name.into());
    if ui.fonts(|fonts| fonts.definitions().families.contains_key(&family)) {
        FontId::new(size, family)
    } else {
        FontId::proportional(size)
    }
}

fn typed_prefix_len(text: &str) -> usize {
    text.rsplit_once('/')
        .map_or(0, |(_, name)| name.chars().count())
}

fn draw_breadcrumb(ui: &egui::Ui, rect: Rect, path: &str, prefix: usize, color: Color32) {
    let parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let parts = &parts[parts.len().saturating_sub(3)..];
    let normal = FontId::proportional(15.0);
    let bold = weighted_font(ui, 15.0, "finder-bold");
    let mut x = rect.left();
    let painter = ui.painter().with_clip_rect(rect);
    let draw = |text: &str, font: FontId, x: &mut f32| {
        let galley = painter.layout_no_wrap(text.into(), font, color);
        let width = galley.size().x;
        painter.galley(
            pos2(*x, rect.center().y - galley.size().y * 0.5),
            galley,
            color,
        );
        *x += width;
    };
    for (index, part) in parts.iter().enumerate() {
        let last = index + 1 == parts.len();
        if last && prefix > 0 && prefix <= part.chars().count() {
            let cut = part
                .char_indices()
                .nth(prefix)
                .map_or(part.len(), |(byte, _)| byte);
            draw(&part[..cut], bold.clone(), &mut x);
            draw(&part[cut..], normal.clone(), &mut x);
        } else {
            draw(part, normal.clone(), &mut x);
        }
        if !last {
            // Exact source spacing is six points on each side of the chevron.
            x += 6.0;
            draw("›", normal.clone(), &mut x);
            x += 6.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use wacos_linux_preview::finder_model::uri_for_path;

    struct Harness {
        context: egui::Context,
        time: f64,
    }
    impl Harness {
        fn new(sheet: &mut GoToSheet) -> Self {
            let mut harness = Self {
                context: egui::Context::default(),
                time: 0.0,
            };
            harness.frame(sheet, vec![]);
            harness.frame(sheet, vec![]);
            harness
        }
        fn frame(&mut self, sheet: &mut GoToSheet, events: Vec<egui::Event>) -> GoToOutcome {
            self.time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1060.0, 680.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut outcome = GoToOutcome::None;
            let _ = self.context.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        outcome = sheet.show(ui, false, Color32::from_rgb(0, 122, 255));
                    });
            });
            outcome
        }
        fn replace(&mut self, sheet: &mut GoToSheet, text: &str) {
            let mut events = shortcut(egui::Key::A, egui::Modifiers::CTRL);
            events.push(egui::Event::Paste(text.into()));
            self.frame(sheet, events);
        }
    }
    fn shortcut(key: egui::Key, mut modifiers: egui::Modifiers) -> Vec<egui::Event> {
        // winit maps Linux Control to both ctrl and the cross-platform command.
        modifiers.command |= modifiers.ctrl;
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
            .collect()
    }
    fn key(key: egui::Key) -> Vec<egui::Event> {
        shortcut(key, egui::Modifiers::NONE)
    }
    fn settle(sheet: &mut GoToSheet) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while sheet.navigator.busy() {
            sheet.navigator.poll();
            assert!(Instant::now() < deadline, "path lookup timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn pointer(point: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(point),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }

    #[test]
    fn tab_completes_directory_at_caret_and_enter_navigates_without_focus_leak() {
        let tree = tempfile::tempdir().unwrap();
        let child = tree.path().join("Children");
        let nested = child.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let mut sheet = GoToSheet::new(&uri_for_path(tree.path()));
        let mut harness = Harness::new(&mut sheet);
        assert!(sheet.text.is_empty());
        harness.replace(&mut sheet, &format!("{}/Ch", tree.path().display()));
        settle(&mut sheet);
        assert_eq!(sheet.navigator.suggestions().len(), 1);
        harness.frame(&mut sheet, key(egui::Key::Tab));
        assert_eq!(sheet.text, format!("{}/", child.display()));
        let focus = harness.context.memory(|memory| memory.focused()).unwrap();
        let state = egui::TextEdit::load_state(&harness.context, focus).unwrap();
        assert_eq!(
            state.cursor.char_range().unwrap().primary.index,
            sheet.text.chars().count()
        );
        harness.frame(&mut sheet, vec![egui::Event::Text("nested".into())]);
        assert_eq!(sheet.text, nested.to_string_lossy());
        settle(&mut sheet);
        harness.frame(&mut sheet, key(egui::Key::Enter));
        settle(&mut sheet);
        let outcome = harness.frame(&mut sheet, vec![]);
        let GoToOutcome::Navigate(target) = outcome else {
            panic!("valid path did not navigate")
        };
        assert_eq!(target.directory_uri, uri_for_path(&nested));
        assert_eq!(target.select_uri, None);
        assert_eq!(harness.context.memory(|memory| memory.focused()), None);
    }

    #[test]
    fn invalid_path_stays_open_and_new_typing_invalidates_already_returned_acceptance() {
        let tree = tempfile::tempdir().unwrap();
        let file = tree.path().join("actual.txt");
        std::fs::write(&file, "real test file").unwrap();
        let mut sheet = GoToSheet::new(&uri_for_path(tree.path()));
        let mut harness = Harness::new(&mut sheet);
        harness.replace(&mut sheet, &tree.path().join("missing").to_string_lossy());
        settle(&mut sheet);
        harness.frame(&mut sheet, key(egui::Key::Enter));
        settle(&mut sheet);
        assert!(matches!(
            harness.frame(&mut sheet, vec![]),
            GoToOutcome::None
        ));
        assert!(sheet.navigator.error().is_some());
        assert!(harness.context.memory(|memory| memory.focused()).is_some());

        harness.replace(&mut sheet, &file.to_string_lossy());
        settle(&mut sheet);
        harness.frame(&mut sheet, key(egui::Key::Enter));
        settle(&mut sheet);
        // The worker has returned a valid target, but this frame contains newer
        // input. It must not navigate to that now-stale accepted file.
        let outcome = harness.frame(&mut sheet, vec![egui::Event::Text("-new-input".into())]);
        assert!(matches!(outcome, GoToOutcome::None));
        assert!(sheet.navigator.take_accepted().is_none());
        assert!(sheet.text.ends_with("actual.txt-new-input"));

        harness.replace(&mut sheet, &file.to_string_lossy());
        settle(&mut sheet);
        harness.frame(&mut sheet, key(egui::Key::Enter));
        settle(&mut sheet);
        let GoToOutcome::Navigate(target) = harness.frame(&mut sheet, vec![]) else {
            panic!(
                "file target did not navigate to its parent: text={:?} error={:?} busy={}",
                sheet.text,
                sheet.navigator.error(),
                sheet.navigator.busy()
            )
        };
        assert_eq!(target.directory_uri, uri_for_path(tree.path()));
        assert_eq!(target.select_uri, Some(uri_for_path(&file)));
    }

    #[test]
    fn sixth_keyboard_suggestion_is_visible_and_click_accepts_that_actual_row() {
        let tree = tempfile::tempdir().unwrap();
        for number in 0..6 {
            std::fs::create_dir(tree.path().join(format!("directory-{number}"))).unwrap();
        }
        let mut sheet = GoToSheet::new(&uri_for_path(tree.path()));
        let mut harness = Harness::new(&mut sheet);
        harness.replace(&mut sheet, &format!("{}/", tree.path().display()));
        settle(&mut sheet);
        assert_eq!(sheet.navigator.suggestions().len(), 6);
        for _ in 0..5 {
            harness.frame(&mut sheet, key(egui::Key::ArrowDown));
        }
        assert_eq!((sheet.selected, sheet.first_visible), (5, 1));
        let expected = sheet.navigator.suggestions()[5].uri.clone();
        harness.frame(&mut sheet, pointer(pos2(530.0, 175.0), true));
        harness.frame(&mut sheet, pointer(pos2(530.0, 175.0), false));
        settle(&mut sheet);
        let GoToOutcome::Navigate(target) = harness.frame(&mut sheet, vec![]) else {
            panic!("visible sixth suggestion did not accept its click")
        };
        assert_eq!(target.directory_uri, expected);
    }

    #[test]
    fn escape_and_outside_press_cancel_and_terminal_text_is_only_an_alias() {
        let mut sheet = GoToSheet::new("file:///tmp");
        let mut harness = Harness::new(&mut sheet);
        let outcome = harness.frame(&mut sheet, key(egui::Key::Escape));
        assert!(matches!(outcome, GoToOutcome::Cancel));
        assert!(!harness
            .context
            .input(|input| input.key_pressed(egui::Key::Escape)));
        let mut sheet = GoToSheet::new("file:///tmp");
        let mut harness = Harness::new(&mut sheet);
        assert!(matches!(
            harness.frame(&mut sheet, pointer(pos2(100.0, 400.0), true)),
            GoToOutcome::Cancel
        ));
        assert!(!is_terminal_alias("bash -c echo unexpected"));
        assert!(!is_terminal_alias("/tmp/terminal"));
        assert!(is_terminal_alias("  Powershell.exe  "));
        let mut sheet = GoToSheet::new("file:///tmp");
        let mut harness = Harness::new(&mut sheet);
        let mut events = shortcut(egui::Key::W, egui::Modifiers::CTRL);
        events.extend(shortcut(egui::Key::T, egui::Modifiers::CTRL));
        events.extend(key(egui::Key::F12));
        harness.frame(&mut sheet, events);
        assert!(harness
            .context
            .input(|input| input.key_pressed(egui::Key::F12)));
        assert!(!harness
            .context
            .input(|input| input.key_pressed(egui::Key::W) || input.key_pressed(egui::Key::T)));
    }
}
