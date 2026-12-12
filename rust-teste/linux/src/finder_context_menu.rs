//! Finder's menu entries come from apps/finder/src/acoes.rs. Layout, painting,
//! hit testing, submenus and exit timing follow comum/src/ctxmenu.rs.
//! Linux-only unavailable operations keep their original place and a reason.
use super::finder_content::ContextRequest;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use wacos_linux_preview::{
    finder_model::{SortKey, ViewMode},
    theme::Theme,
    window_layout::LayoutAction,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ContextActionKind {
    Open,
    NewTab,
    Rename,
    QuickLook,
    Copy,
    CopyPaths,
    Trash,
    RestoreFromTrash,
    NewFolder,
    Paste,
    Sort,
    ToggleHidden,
    Terminal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ContextAction {
    Open,
    NewTab,
    Rename,
    QuickLook,
    Copy,
    CopyPaths,
    Trash,
    RestoreFromTrash,
    NewFolder,
    Paste,
    Sort(SortKey),
    ToggleHidden,
    Terminal,
    /// Source shell/verde.rs menus share this menu engine; their native owner
    /// handles the window action, never Finder's file-operation dispatcher.
    WindowLayout(LayoutAction),
}
pub(super) enum ContextOutcome {
    None,
    Closed,
    Action(ContextAction),
}

#[derive(Clone)]
pub(super) struct ContextCapabilities {
    pub enabled: BTreeSet<ContextActionKind>,
    pub disabled_reasons: BTreeMap<ContextActionKind, String>,
    pub sort: SortKey,
    pub ascending: bool,
    pub show_hidden: bool,
}
impl ContextCapabilities {
    pub(super) fn new(_view: ViewMode, sort: SortKey, ascending: bool, show_hidden: bool) -> Self {
        Self {
            enabled: [ContextActionKind::Sort, ContextActionKind::ToggleHidden]
                .into_iter()
                .collect(),
            disabled_reasons: BTreeMap::new(),
            sort,
            ascending,
            show_hidden,
        }
    }
    pub(super) fn allow(&mut self, kind: ContextActionKind) {
        self.enabled.insert(kind);
        self.disabled_reasons.remove(&kind);
    }
    pub(super) fn deny(&mut self, kind: ContextActionKind, reason: impl Into<String>) {
        self.enabled.remove(&kind);
        self.disabled_reasons.insert(kind, reason.into());
    }
    fn reason(&self, kind: ContextActionKind) -> &str {
        self.disabled_reasons
            .get(&kind)
            .map(String::as_str)
            .unwrap_or("此位置或当前状态尚不支持此操作")
    }
}

#[derive(Clone, Copy)]
pub(super) struct MenuStyle {
    pub theme: Theme,
    pub dark: bool,
    pub reduced_motion: bool,
    /// Available viewport area. Native monitor/workspace placement is a
    /// separate compositor integration, not inferred from a client rectangle.
    pub work_rect: Rect,
}
#[derive(Clone, Copy, Debug)]
pub(super) enum MenuPaintPass {
    Begin,
    End,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct MenuPaint {
    pub pass: MenuPaintPass,
    pub radius: f32,
    pub tint: [f32; 4],
    pub opacity: f32,
    pub shadow_sigma: f32,
    pub shadow_offset: Vec2,
    pub shadow_alpha: f32,
}
#[derive(Clone, Copy)]
struct Metrics {
    row: f32,
    separator: f32,
    pad: f32,
    inset: f32,
    icon_center: f32,
    icon_text: f32,
    plain_text: f32,
    radius: f32,
    hover_radius: f32,
}
impl Metrics {
    // ctxmenu.rs 836–909. Non-Tahoe values remain source-derived tokens;
    // they do not claim a validated Leopard/Sequoia native menu renderer.
    fn new(theme: Theme) -> Self {
        match theme {
            Theme::Tahoe => Self {
                row: 24.,
                separator: 11.,
                pad: 5.,
                inset: 5.,
                icon_center: 22.5,
                icon_text: 33.,
                plain_text: 14.,
                radius: 12.,
                hover_radius: 8.,
            },
            Theme::GoldenGate => Self {
                row: 24.,
                separator: 11.,
                pad: 5.5,
                inset: 5.5,
                icon_center: 23.,
                icon_text: 41.,
                plain_text: 16.,
                radius: 11.,
                hover_radius: 7.,
            },
            _ => Self {
                row: 22.,
                separator: 9.,
                pad: 5.,
                inset: 5.,
                icon_center: 23.,
                icon_text: 34.,
                plain_text: 16.,
                radius: 12.,
                hover_radius: 4.,
            },
        }
    }
}
impl MenuStyle {
    fn paint(self, opacity: f32) -> MenuPaint {
        let tahoe = matches!(self.theme, Theme::Tahoe | Theme::GoldenGate);
        let tint = match (self.theme, self.dark) {
            (Theme::GoldenGate, true) => [0.17, 0.165, 0.165, 0.88],
            (Theme::GoldenGate, false) => [0.95, 0.945, 0.94, 0.84],
            (Theme::Tahoe, true) => [0.165, 0.165, 0.172, 0.85],
            (Theme::Tahoe, false) => [0.96, 0.96, 0.965, 0.77],
            (Theme::Leopard, _) => [1., 1., 1., 0.94],
            (_, true) => [0.17, 0.17, 0.18, 0.80],
            (_, false) => [0.965, 0.965, 0.965, 0.80],
        };
        MenuPaint {
            pass: MenuPaintPass::Begin,
            radius: Metrics::new(self.theme).radius,
            tint,
            opacity,
            shadow_sigma: if tahoe {
                if self.dark {
                    7.5
                } else {
                    6.5
                }
            } else {
                9.
            },
            shadow_offset: vec2(
                0.,
                if tahoe {
                    if self.dark {
                        4.
                    } else {
                        2.
                    }
                } else {
                    5.
                },
            ),
            shadow_alpha: if tahoe {
                if self.dark {
                    0.29
                } else {
                    0.39
                }
            } else {
                0.30
            },
        }
    }
}

#[derive(Clone)]
struct Item {
    label: String,
    icon: u16,
    shortcut: &'static str,
    checked: bool,
    enabled: bool,
    reason: String,
    action: Option<ContextAction>,
    children: Vec<Item>,
    arrow: bool,
    separator: bool,
    dots: bool,
}
impl Item {
    fn action(
        label: impl Into<String>,
        icon: u16,
        kind: ContextActionKind,
        action: ContextAction,
        caps: &ContextCapabilities,
    ) -> Self {
        Self {
            label: label.into(),
            icon,
            shortcut: "",
            checked: false,
            enabled: caps.enabled.contains(&kind),
            reason: caps.reason(kind).into(),
            action: Some(action),
            children: vec![],
            arrow: false,
            separator: false,
            dots: false,
        }
    }
    fn unavailable(label: impl Into<String>, icon: u16, reason: &str) -> Self {
        Self {
            label: label.into(),
            icon,
            shortcut: "",
            checked: false,
            enabled: false,
            reason: reason.into(),
            action: None,
            children: vec![],
            arrow: false,
            separator: false,
            dots: false,
        }
    }
    fn separator() -> Self {
        Self {
            separator: true,
            ..Self::unavailable("", 0, "")
        }
    }
    fn submenu(label: &str, icon: u16, children: Vec<Item>) -> Self {
        Self {
            enabled: true,
            arrow: true,
            children,
            ..Self::unavailable(label, icon, "")
        }
    }
    fn unavailable_sub(label: &str, icon: u16, reason: &str) -> Self {
        Self {
            arrow: true,
            ..Self::unavailable(label, icon, reason)
        }
    }
    fn selectable(&self) -> bool {
        self.enabled && !self.separator && !self.dots
    }
    fn height(&self, m: Metrics) -> f32 {
        if self.separator {
            m.separator
        } else if self.dots {
            22.
        } else {
            m.row
        }
    }
}
/// Source comum/src/ctxmenu.rs::layout (1277–1357), shared by initial native
/// viewport sizing and the actual painted level. Font measurement uses the
/// caller's initialized egui font set; no separate approximate text formula.
fn content_size(ctx: &egui::Context, items: &[Item], theme: Theme) -> (Vec2, f32, f32) {
    let m = Metrics::new(theme);
    let has_icon = items.iter().any(|item| item.icon != 0);
    let text_left = if has_icon {
        m.icon_text
    } else if items.iter().any(|item| item.checked) {
        26.
    } else {
        m.plain_text
    };
    let text_right = if items.iter().any(|item| item.arrow) {
        34.
    } else if matches!(theme, Theme::Tahoe | Theme::GoldenGate) {
        14.
    } else {
        18.
    };
    let measure = |s: &str| {
        ctx.fonts_mut(|fonts| {
            fonts.layout_no_wrap(s.to_owned(), FontId::proportional(13.), Color32::WHITE)
        })
        .size()
        .x
    };
    let mut max_label = 0f32;
    let mut max_short = 0f32;
    for item in items {
        if !item.separator {
            max_label = max_label.max(measure(&item.label));
        }
        if item.dots {
            max_label = max_label.max(7. * 20. + 4.);
        }
        max_short = max_short.max(measure(item.shortcut));
    }
    if max_short > 0. {
        max_label += max_short + 28.;
    }
    let width = (text_left + max_label.ceil() + 2. + text_right)
        .clamp(190., 380.)
        .ceil();
    let height = (2. * m.pad + items.iter().map(|i| i.height(m)).sum::<f32>()).ceil();
    (vec2(width, height), text_left, text_right)
}

fn layout_items(entries: &[Option<(LayoutAction, &str)>]) -> Vec<Item> {
    entries
        .iter()
        .map(|entry| match entry {
            Some((action, label)) => Item {
                enabled: true,
                action: Some(ContextAction::WindowLayout(*action)),
                ..Item::unavailable(*label, 0, "")
            },
            None => Item::separator(),
        })
        .collect()
}

#[derive(Clone)]
struct Level {
    items: Vec<Item>,
    rect: Rect,
    rows: Vec<Rect>,
    text_left: f32,
    text_right: f32,
    hover: Option<usize>,
    open_child: Option<usize>,
}
impl Level {
    fn new(
        ui: &egui::Ui,
        items: Vec<Item>,
        style: MenuStyle,
        anchor: Pos2,
        parent: Option<(Rect, f32)>,
    ) -> Self {
        let m = Metrics::new(style.theme);
        let (size, text_left, text_right) = content_size(ui.ctx(), &items, style.theme);
        let width = size.x;
        let height = size.y.min(style.work_rect.height());
        let rect = place_menu(anchor, vec2(width, height), parent, style.work_rect, m.pad);
        let mut y = rect.top() + m.pad;
        let rows = items
            .iter()
            .map(|item| {
                let r = Rect::from_min_size(pos2(rect.left(), y), vec2(width, item.height(m)));
                y = r.bottom();
                r
            })
            .collect();
        Self {
            items,
            rect,
            rows,
            text_left,
            text_right,
            hover: None,
            open_child: None,
        }
    }
    fn hit(&self, point: Pos2) -> Option<usize> {
        if !self.rect.contains(point) {
            return None;
        }
        self.rows.iter().position(|row| row.contains(point))
    }
    fn move_hover(&mut self, dir: isize) {
        let n = self.items.len() as isize;
        if n == 0 {
            return;
        }
        let mut i = self
            .hover
            .map(|i| i as isize)
            .unwrap_or(if dir > 0 { -1 } else { 0 });
        for _ in 0..n {
            i = (i + dir).rem_euclid(n);
            if self.items[i as usize].selectable() {
                self.hover = Some(i as usize);
                break;
            }
        }
    }
}
fn place_menu(anchor: Pos2, size: Vec2, parent: Option<(Rect, f32)>, work: Rect, pad: f32) -> Rect {
    let mut p = anchor + vec2(1., 1.);
    if let Some((parent, top)) = parent {
        p = pos2(parent.right() - 3., top - pad);
        if p.x + size.x > work.right() {
            p.x = parent.left() - size.x + 3.;
        }
        if p.y + size.y > work.bottom() {
            p.y = work.bottom() - size.y;
        }
    } else {
        if p.x + size.x > work.right() {
            p.x = anchor.x - size.x;
        }
        if p.y + size.y > work.bottom() {
            p.y = anchor.y - size.y;
        }
    }
    p.x = p.x.max(work.left());
    p.y = p.y.max(work.top());
    Rect::from_min_size(p, size)
}
#[derive(Clone, Copy, PartialEq)]
enum BlinkPhase {
    Off,
    On,
}
#[derive(Clone, Copy)]
enum Exit {
    Blink {
        phase: BlinkPhase,
        painted_at: Option<f64>,
        level: usize,
        row: usize,
        action: ContextAction,
    },
    Fade {
        started: f64,
    },
}
struct Pending {
    level: usize,
    row: Option<usize>,
    at: f64,
}
static NEXT_MENU: AtomicU64 = AtomicU64::new(1);
pub(super) struct FinderContextMenu {
    pub request: ContextRequest,
    id: u64,
    levels: Vec<Level>,
    opened: Option<f64>,
    last_frame: Option<u64>,
    pending: Option<Pending>,
    exit: Option<Exit>,
    alive: bool,
    last_pointer: Option<Pos2>,
    symbols: HashMap<u16, egui::ImageSource<'static>>,
    custom_items: Option<Vec<Item>>,
    selection_committed: bool,
    waiting_for_initial_focus: bool,
}
impl FinderContextMenu {
    pub(super) fn new(request: ContextRequest) -> Self {
        Self {
            request,
            id: NEXT_MENU.fetch_add(1, Ordering::Relaxed),
            levels: vec![],
            opened: None,
            last_frame: None,
            pending: None,
            exit: None,
            alive: true,
            last_pointer: None,
            symbols: HashMap::new(),
            custom_items: None,
            selection_committed: false,
            waiting_for_initial_focus: false,
        }
    }
    /// Plain source window-layout entries. Labels are copied and None keeps an
    /// actual separator; no Finder items/capabilities are appended or inferred.
    pub(super) fn layout_menu(position: Pos2, entries: &[Option<(LayoutAction, &str)>]) -> Self {
        let mut menu = Self::new(ContextRequest {
            position,
            location: String::new(),
            selection: vec![],
        });
        menu.custom_items = Some(layout_items(entries));
        // These entries live in a newly mapped native viewport. Focus is a
        // WM request, not a synchronous acknowledgment in its first egui pass.
        // Ordinary Finder menus already belong to their focused owner and
        // retain the existing immediate focus-loss behavior.
        menu.waiting_for_initial_focus = true;
        menu
    }
    /// Body size only, before work-area clipping and without native shadow.
    /// Call within an egui frame, after this Context's fonts are initialized.
    pub(super) fn layout_size(
        ctx: &egui::Context,
        theme: Theme,
        entries: &[Option<(LayoutAction, &str)>],
    ) -> Vec2 {
        content_size(ctx, &layout_items(entries), theme).0
    }
    /// A committed selection can still be awaiting the existing off/on blink.
    /// dismiss() cannot revoke it. Execute only ContextOutcome::Action, once;
    /// keep painting while is_alive() to complete the existing 160 ms fade.
    pub(super) fn action_committed(&self) -> bool {
        self.selection_committed
    }
    /// The same source input/blink/fade renderer with custom layout entries.
    pub(super) fn show_layout(
        &mut self,
        ui: &mut egui::Ui,
        style: MenuStyle,
        background: &mut dyn FnMut(&egui::Ui, Rect, MenuPaint) -> bool,
    ) -> ContextOutcome {
        debug_assert!(self.custom_items.is_some());
        let caps = ContextCapabilities::new(ViewMode::Icons, SortKey::Name, true, false);
        self.show_styled(ui, &caps, style, background)
    }
    /// Paint the native owner's hidden first frame and warm its actual font/
    /// symbol resources without starting the menu's opening/input lifecycle.
    pub(super) fn preview_layout(
        &mut self,
        ui: &mut egui::Ui,
        style: MenuStyle,
        background: &mut dyn FnMut(&egui::Ui, Rect, MenuPaint) -> bool,
    ) {
        debug_assert!(self.custom_items.is_some());
        if !self.alive {
            return;
        }
        let caps = ContextCapabilities::new(ViewMode::Icons, SortKey::Name, true, false);
        self.ensure_levels(ui, &caps, style);
        for index in 0..self.levels.len() {
            self.paint_level(ui, index, style, 1.0, background);
        }
    }

    fn ensure_levels(&mut self, ui: &egui::Ui, caps: &ContextCapabilities, style: MenuStyle) {
        if self.levels.is_empty() {
            self.levels.push(Level::new(
                ui,
                self.custom_items
                    .clone()
                    .unwrap_or_else(|| items(&self.request, caps)),
                style,
                self.request.position,
                None,
            ));
        }
    }
    pub(super) fn is_alive(&self) -> bool {
        self.alive
    }
    pub(super) fn is_interactive(&self) -> bool {
        self.alive && !matches!(self.exit, Some(Exit::Fade { .. }))
    }
    /// The native owner checks this before disabling its content. Checking
    /// both down and a batched click lets the content receive the entire new
    /// right-click gesture, including backends that deliver down/up separately.
    pub(super) fn outside_secondary_click(&self, ctx: &egui::Context) -> bool {
        self.alive
            && self.exit.is_none()
            && !self.levels.is_empty()
            && ctx.input(|input| {
                // Source pump_for discards pointer input during Blink. Also
                // respect a leaf release earlier in this native event batch:
                // the owner asks before input() can turn that release into
                // Blink, so the final pointer position alone loses its action.
                for event in &input.events {
                    if let egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        ..
                    } = event
                    {
                        if !pressed
                            && matches!(
                                button,
                                egui::PointerButton::Primary | egui::PointerButton::Secondary
                            )
                            && !self.is_opening_release(*pos, input.time)
                            && self
                                .levels
                                .iter()
                                .rev()
                                .find_map(|level| level.hit(*pos).map(|row| &level.items[row]))
                                .is_some_and(|item| {
                                    item.selectable()
                                        && item.children.is_empty()
                                        && item.action.is_some()
                                })
                        {
                            return false;
                        }
                        if *button == egui::PointerButton::Secondary
                            && (*pressed || input.pointer.secondary_clicked())
                            && !self.levels.iter().any(|level| level.rect.contains(*pos))
                        {
                            return true;
                        }
                    }
                }
                false
            })
    }
    fn is_opening_release(&self, pos: Pos2, now: f64) -> bool {
        self.opened.is_some_and(|opened| now - opened < 0.5)
            && (pos.x - self.request.position.x).abs() <= 3.
            && (pos.y - self.request.position.y).abs() <= 3.
    }
    pub(super) fn dismiss(&mut self, now: f64) {
        if self.exit.is_none() {
            self.cancel(now);
        }
    }
    /// Advance timed exit state before the owner routes new keyboard input.
    /// Source blink draws off, waits 50ms, draws on, then waits another 50ms.
    /// Both states must paint even after a slow frame. Once on has painted,
    /// an overdue action is emitted exactly once before owner key handling.
    pub(super) fn advance(&mut self, now: f64, reduced_motion: bool) -> ContextOutcome {
        if !self.alive {
            return ContextOutcome::Closed;
        }
        match self.exit {
            Some(Exit::Blink {
                phase,
                painted_at,
                level,
                row,
                action,
            }) => {
                self.levels[level].hover = (phase == BlinkPhase::On).then_some(row);
                if reduced_motion {
                    self.exit = Some(Exit::Fade { started: now });
                    self.alive = false;
                    return ContextOutcome::Action(action);
                }
                if painted_at.is_some_and(|time| now >= time + 0.05) {
                    if phase == BlinkPhase::Off {
                        self.levels[level].hover = Some(row);
                        self.exit = Some(Exit::Blink {
                            phase: BlinkPhase::On,
                            painted_at: None,
                            level,
                            row,
                            action,
                        });
                    } else {
                        // Source starts fade_out_async only after blink has
                        // returned. Its separate 160ms animation starts here,
                        // even when the native frame completed blink late.
                        self.exit = Some(Exit::Fade { started: now });
                        return ContextOutcome::Action(action);
                    }
                }
            }
            Some(Exit::Fade { started }) if reduced_motion || now - started >= 0.16 => {
                self.alive = false;
                return ContextOutcome::Closed;
            }
            _ => {}
        }
        ContextOutcome::None
    }
    #[cfg(test)]
    fn show(&mut self, ui: &mut egui::Ui, caps: &ContextCapabilities) -> ContextOutcome {
        let style = MenuStyle {
            theme: Theme::Tahoe,
            dark: ui.visuals().dark_mode,
            reduced_motion: true,
            work_rect: ui.max_rect(),
        };
        self.show_styled(ui, caps, style, &mut |_, _, _| false)
    }
    /// Returning true for Begin opts into an entire-menu GPU layer: draw its
    /// backdrop at full opacity, accept ordinary egui content, then composite
    /// once at End using MenuPaint.opacity (source ctxmenu root.Opacity).
    pub(super) fn show_styled(
        &mut self,
        ui: &mut egui::Ui,
        caps: &ContextCapabilities,
        style: MenuStyle,
        background: &mut dyn FnMut(&egui::Ui, Rect, MenuPaint) -> bool,
    ) -> ContextOutcome {
        if !self.alive {
            return ContextOutcome::Closed;
        }
        let now = ui.input(|i| i.time);
        self.opened.get_or_insert(now);
        self.ensure_levels(ui, caps, style);
        let frame = ui.ctx().cumulative_frame_nr();
        if self.last_frame != Some(frame) {
            let opening_frame = self.last_frame.is_none();
            self.last_frame = Some(frame);
            if self.exit.is_none() {
                self.input(ui, style, now, opening_frame);
            }
        }
        let outcome = self.advance(now, style.reduced_motion);
        let opacity = match self.exit {
            Some(Exit::Fade { started }) => 1. - fade_curve(((now - started) / 0.16) as f32),
            _ => 1.,
        };
        if self.alive {
            for index in 0..self.levels.len() {
                let painted = self.paint_level(ui, index, style, opacity, background);
                match &mut self.exit {
                    Some(Exit::Blink {
                        level, painted_at, ..
                    }) if painted && *level == index => {
                        // Mark only after the phase's visible layer was submitted.
                        // Repeated passes never reset its 50ms hold.
                        painted_at.get_or_insert(now);
                    }
                    _ => {}
                }
            }
            if self.exit.is_some() {
                ui.ctx().request_repaint_after(Duration::from_millis(8));
            }
            if let Some(pending) = &self.pending {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64((pending.at - now).max(0.001)));
            }
        }
        outcome
    }
    fn cancel(&mut self, now: f64) {
        self.pending = None;
        self.exit = Some(Exit::Fade { started: now });
    }
    fn close_after(&mut self, level: usize) {
        self.levels.truncate(level + 1);
        self.levels[level].open_child = None;
    }
    fn open_sub(
        &mut self,
        ui: &egui::Ui,
        style: MenuStyle,
        level: usize,
        row: usize,
        keyboard: bool,
    ) {
        if !self.levels[level].items[row].selectable()
            || self.levels[level].items[row].children.is_empty()
        {
            return;
        }
        if self.levels[level].open_child != Some(row) || self.levels.len() <= level + 1 {
            self.close_after(level);
            let parent = &mut self.levels[level];
            parent.open_child = Some(row);
            let mut child = Level::new(
                ui,
                parent.items[row].children.clone(),
                style,
                parent.rect.right_top(),
                Some((parent.rect, parent.rows[row].top())),
            );
            if keyboard {
                child.hover = child.items.iter().position(Item::selectable);
            }
            self.levels.push(child);
        } else if keyboard {
            self.levels[level + 1].hover = self.levels[level + 1]
                .items
                .iter()
                .position(Item::selectable);
        }
    }
    fn choose(&mut self, level: usize, row: usize) {
        if let Some(action) = self.levels[level].items[row].action {
            self.selection_committed = true;
            self.pending = None;
            self.exit = Some(Exit::Blink {
                phase: BlinkPhase::Off,
                painted_at: None,
                level,
                row,
                action,
            });
        }
    }
    fn input(&mut self, ui: &egui::Ui, style: MenuStyle, now: f64, opening_frame: bool) {
        let (point, focused, events) =
            ui.input(|i| (i.pointer.hover_pos(), i.focused, i.events.clone()));
        if self.waiting_for_initial_focus {
            if !focused {
                // Still paint the complete menu at opacity 1, without
                // accepting input or beginning the source's exit animation.
                // The native owner remains responsible for a focus timeout.
                return;
            }
            self.waiting_for_initial_focus = false;
        }
        if !focused {
            self.cancel(now);
            return;
        }
        let hovered = point.and_then(|point| {
            self.levels
                .iter()
                .enumerate()
                .rev()
                .find(|(_, l)| l.rect.contains(point))
                .map(|(index, l)| (index, l.hit(point)))
        });
        if point != self.last_pointer {
            self.last_pointer = point;
            if let Some((level, row)) = hovered {
                for ancestor in 0..level {
                    self.levels[ancestor].hover = self.levels[ancestor].open_child;
                }
                if self.pending.as_ref().is_some_and(|p| p.level < level) {
                    self.pending = None;
                }
                let selected = row.filter(|row| self.levels[level].items[*row].selectable());
                self.levels[level].hover = selected;
                if let Some(row) = selected {
                    if !self.levels[level].items[row].children.is_empty() {
                        if self.levels[level].open_child == Some(row) {
                            self.pending = None;
                        } else if !self
                            .pending
                            .as_ref()
                            .is_some_and(|p| p.level == level && p.row == Some(row))
                        {
                            self.pending = Some(Pending {
                                level,
                                row: Some(row),
                                at: now + 0.14,
                            });
                        }
                    } else if self.levels.len() > level + 1 {
                        if !self
                            .pending
                            .as_ref()
                            .is_some_and(|pending| pending.level == level && pending.row.is_none())
                        {
                            self.pending = Some(Pending {
                                level,
                                row: None,
                                at: now + 0.26,
                            });
                        }
                    } else {
                        self.pending = None;
                    }
                }
            } else if let Some(last) = self.levels.last_mut() {
                last.hover = None;
            }
        }
        if self.pending.as_ref().is_some_and(|p| p.at <= now) {
            let pending = self.pending.take().unwrap();
            if pending.level < self.levels.len() {
                if let Some(row) = pending.row {
                    self.open_sub(ui, style, pending.level, row, false);
                } else {
                    self.close_after(pending.level);
                }
            }
        }
        for event in events {
            // Finder creates this menu after processing the opening release.
            // A backend may batch its down+up into that same egui frame; the
            // original native menu never sees those already-dispatched events.
            if opening_frame && matches!(event, egui::Event::PointerButton { .. }) {
                continue;
            }
            match event {
                egui::Event::Key {
                    key, pressed: true, ..
                } if key != egui::Key::F12 => {
                    self.pending = None;
                    let level = self.levels.len() - 1;
                    match key {
                        egui::Key::Escape => {
                            if level > 0 {
                                self.close_after(level - 1);
                            } else {
                                self.cancel(now);
                            }
                        }
                        egui::Key::ArrowLeft => {
                            if level > 0 {
                                self.close_after(level - 1);
                            }
                        }
                        egui::Key::ArrowDown => self.levels[level].move_hover(1),
                        egui::Key::ArrowUp => self.levels[level].move_hover(-1),
                        egui::Key::ArrowRight | egui::Key::Enter | egui::Key::Space => {
                            if let Some(row) = self.levels[level].hover {
                                if !self.levels[level].items[row].children.is_empty() {
                                    self.open_sub(ui, style, level, row, true);
                                } else if key != egui::Key::ArrowRight
                                    && self.levels[level].items[row].selectable()
                                {
                                    self.choose(level, row);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                egui::Event::PointerButton {
                    pos, pressed: true, ..
                } if !self.levels.iter().any(|l| l.rect.contains(pos)) => {
                    self.cancel(now);
                }
                egui::Event::PointerButton {
                    pos,
                    pressed: false,
                    button: egui::PointerButton::Primary | egui::PointerButton::Secondary,
                    ..
                } => {
                    // Source ignores the release that opened the menu, including
                    // an edge-clamped card under the unchanged pointer.
                    if self.is_opening_release(pos, now) {
                        continue;
                    }
                    if let Some((level, row)) = self
                        .levels
                        .iter()
                        .enumerate()
                        .rev()
                        .find_map(|(index, l)| l.hit(pos).map(|row| (index, row)))
                    {
                        if self.levels[level].items[row].selectable() {
                            if self.levels[level].items[row].children.is_empty() {
                                self.choose(level, row);
                            } else {
                                self.pending = None;
                                self.open_sub(ui, style, level, row, false);
                            }
                        }
                    }
                }
                _ => {}
            }
            if self.exit.is_some() {
                break;
            }
        }
        // Native menu consumes keyboard input. F12 is the application's
        // developer capture key, deliberately kept for isolated UI evidence.
        ui.input_mut(|i| {
            i.events.retain(|event| {
                !matches!(event,
                    egui::Event::Key{key,..} if *key!=egui::Key::F12
                ) && !matches!(
                    event,
                    egui::Event::Text(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                )
            })
        });
    }
    fn paint_level(
        &mut self,
        ui: &egui::Ui,
        index: usize,
        style: MenuStyle,
        opacity: f32,
        background: &mut dyn FnMut(&egui::Ui, Rect, MenuPaint) -> bool,
    ) -> bool {
        let level = self.levels[index].clone();
        let interactive = self.is_interactive();
        let blink_off = matches!(self.exit,Some(Exit::Blink{level:li,..}) if li==index)
            && level.hover.is_none();
        let area = egui::Area::new(ui.id().with(("finder-source-menu", self.id, index)))
            .order(egui::Order::Foreground)
            .fixed_pos(level.rect.min)
            .default_size(level.rect.size())
            .constrain(false)
            .movable(false)
            .interactable(interactive)
            .fade_in(false);
        area.show(ui.ctx(), |area_ui| {
            // Area still registers the real floating layer and hit region.
            // Its automatic first-frame sizing UI is invisible even though
            // all menu geometry is already known. Paint through a fresh Ui on
            // that registered layer so a newly opened submenu is visible in
            // the key/hover frame itself, without an extra measurement frame.
            area_ui.set_min_size(level.rect.size());
            area_ui.set_max_size(level.rect.size());
            let mut content = egui::Ui::new(
                ui.ctx().clone(),
                area_ui.id().with("known-menu-content"),
                egui::UiBuilder::new()
                    .layer_id(area_ui.layer_id())
                    .max_rect(level.rect),
            );
            let menu = &mut content;
            menu.set_min_size(level.rect.size());
            menu.set_max_size(level.rect.size());
            menu.set_clip_rect(style.work_rect);
            let paint = style.paint(opacity);
            let layered = background(menu, level.rect, paint);
            if !layered {
                fallback_background(menu, level.rect, paint, style.dark);
            }
            // Fade the finished menu, not overlapping text/highlight/card
            // separately. Intrinsic ink/icon alpha remains unchanged.
            let opacity = if layered { 1.0 } else { opacity };
            menu.set_clip_rect(level.rect.intersect(style.work_rect));
            let m = Metrics::new(style.theme);
            let dark = style.dark && style.theme != Theme::Leopard;
            let ink = if dark {
                Color32::from_white_alpha(235)
            } else {
                Color32::from_black_alpha(if style.theme == Theme::Leopard {
                    255
                } else {
                    224
                })
            };
            let dim = if dark {
                Color32::from_white_alpha(77)
            } else {
                Color32::from_black_alpha(77)
            };
            let separator = if dark {
                Color32::from_white_alpha(31)
            } else {
                Color32::from_black_alpha(26)
            };
            let painter = menu
                .painter()
                .with_clip_rect(level.rect.intersect(style.work_rect));
            for (row, item) in level.items.iter().enumerate() {
                let rect = level.rows[row];
                if item.separator {
                    let y = (rect.center().y * menu.pixels_per_point()).floor()
                        / menu.pixels_per_point()
                        + 0.5 / menu.pixels_per_point();
                    painter.line_segment(
                        [
                            pos2(rect.left() + m.inset + 5., y),
                            pos2(rect.right() - m.inset - 5., y),
                        ],
                        Stroke::new(
                            1. / menu.pixels_per_point(),
                            separator.gamma_multiply(opacity),
                        ),
                    );
                    continue;
                }
                if item.dots {
                    let colors = if dark {
                        [
                            0xff4245, 0xff9230, 0xffd600, 0x30d158, 0x0091ff, 0xdb34f2, 0x98989d,
                        ]
                    } else {
                        [
                            0xff383c, 0xff8d28, 0xffcc00, 0x34c759, 0x0088ff, 0xcb30e0, 0x8e8e93,
                        ]
                    };
                    for (k, rgb) in colors.iter().enumerate() {
                        painter.circle_filled(
                            pos2(
                                rect.left() + level.text_left + 7.5 + k as f32 * 20.,
                                rect.center().y,
                            ),
                            6.,
                            Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, *rgb as u8)
                                .gamma_multiply(0.4 * opacity),
                        );
                    }
                } else {
                    let hot = item.selectable()
                        && !blink_off
                        && (level.hover == Some(row)
                            || (level.hover.is_none() && level.open_child == Some(row)));
                    if hot {
                        painter.rect_filled(
                            rect.shrink2(vec2(m.inset, 0.)),
                            m.hover_radius,
                            Color32::from_rgb(0, 99, 224).gamma_multiply(opacity),
                        );
                    }
                    let fg = if !item.enabled {
                        dim
                    } else if hot {
                        Color32::WHITE
                    } else {
                        ink
                    };
                    let fg = fg.gamma_multiply(opacity);
                    let text_rect = Rect::from_min_max(
                        pos2(rect.left() + level.text_left, rect.top()),
                        pos2(rect.right() - level.text_right, rect.bottom()),
                    );
                    painter
                        .with_clip_rect(text_rect.intersect(level.rect))
                        .text(
                            text_rect.left_center(),
                            Align2::LEFT_CENTER,
                            &item.label,
                            FontId::proportional(13.),
                            fg,
                        );
                    if !item.shortcut.is_empty() {
                        painter.text(
                            pos2(rect.right() - level.text_right, rect.center().y),
                            Align2::RIGHT_CENTER,
                            item.shortcut,
                            FontId::proportional(13.),
                            if hot { fg } else { dim.gamma_multiply(opacity) },
                        );
                    }
                    if item.checked {
                        let p = pos2(rect.left() + 12., rect.center().y);
                        painter.line_segment([p, p + vec2(3.5, 3.5)], Stroke::new(1.6, fg));
                        painter.line_segment(
                            [p + vec2(3.5, 3.5), p + vec2(10., -4.)],
                            Stroke::new(1.6, fg),
                        );
                    } else if item.icon != 0 {
                        self.icon(
                            menu,
                            item.icon,
                            Rect::from_center_size(
                                pos2(rect.left() + m.icon_center, rect.center().y),
                                vec2(13., 13.),
                            ),
                            fg,
                        );
                    }
                    if item.arrow {
                        let p = pos2(rect.right() - 17., rect.center().y);
                        painter.line_segment(
                            [p + vec2(0., -4.), p + vec2(4., 0.)],
                            Stroke::new(1.5, fg),
                        );
                        painter.line_segment(
                            [p + vec2(4., 0.), p + vec2(0., 4.)],
                            Stroke::new(1.5, fg),
                        );
                    }
                }
                if interactive && !item.reason.is_empty() && (!item.enabled || item.dots) {
                    menu.interact(rect, menu.id().with(row), egui::Sense::hover())
                        .on_hover_text(&item.reason);
                }
            }
            if layered {
                menu.set_clip_rect(style.work_rect);
                background(
                    menu,
                    level.rect,
                    MenuPaint {
                        pass: MenuPaintPass::End,
                        ..paint
                    },
                );
            }
            menu.is_visible()
        })
        .inner
    }
    fn icon(&mut self, ui: &egui::Ui, glyph: u16, rect: Rect, color: Color32) {
        if let Some(name) = symbol_name(glyph) {
            let source = self.symbols.entry(glyph).or_insert_with(|| {
                let svg =
                    std::fs::read_to_string(super::asset(&format!("icones/simbolos/{name}.svg")))
                        .unwrap_or_default()
                        .replace("'black'", "'white'")
                        .replace("\"black\"", "\"white\"")
                        .replace("#000000", "#ffffff");
                egui::ImageSource::Bytes {
                    uri: format!("bytes://finder-menu/{glyph:x}.svg").into(),
                    bytes: svg.into_bytes().into(),
                }
            });
            egui::Image::new(source.clone())
                .tint(color)
                .paint_at(ui, rect);
        } else {
            vector_icon(ui, glyph, rect, color);
        }
    }
}

fn fade_curve(progress: f32) -> f32 {
    let x = progress.clamp(0., 1.);
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..16 {
        let t = (lo + hi) * 0.5;
        let px = 3. * (1. - t).powi(2) * t * 0.3 + 3. * (1. - t) * t * t * 0.6 + t * t * t;
        if px < x {
            lo = t;
        } else {
            hi = t;
        }
    }
    let t = (lo + hi) * 0.5;
    3. * (1. - t) * t * t + t * t * t
}

fn items(request: &ContextRequest, caps: &ContextCapabilities) -> Vec<Item> {
    use ContextAction as A;
    use ContextActionKind as K;
    let add = |label: &str, icon, kind, action| Item::action(label, icon, kind, action, caps);
    fn unavailable(label: impl Into<String>, icon: u16, reason: &str) -> Item {
        Item::unavailable(label, icon, reason)
    }
    let sep = Item::separator;
    let selected = &request.selection;
    if request.location.starts_with("trash:") {
        if selected.is_empty() {
            return vec![
                unavailable("清倒废纸篓…", 0xE74D, "清空废纸篓及确认流程尚未接入"),
                sep(),
                unavailable("按移除日期排列", 0xE8CB, "当前文件模型未读取废纸篓删除时间"),
            ];
        }
        return vec![
            add("放回原处", 0xE7A7, K::RestoreFromTrash, A::RestoreFromTrash),
            unavailable("立即删除…", 0xE74D, "永久删除及确认流程尚未接入"),
            sep(),
            unavailable("显示简介", 0xE946, "文件信息窗口尚未移植"),
            if selected.len() == 1 {
                add("快速查看", 0xE890, K::QuickLook, A::QuickLook)
            } else {
                unavailable("快速查看", 0xE890, "当前 Quick Look 只支持单个项目")
            },
            sep(),
            add("复制", 0xE8C8, K::Copy, A::Copy),
        ];
    }
    if request.location.starts_with("computer:") && selected.is_empty() {
        return vec![sort_item(caps, true)];
    }
    if selected.is_empty() {
        let mut hidden = add("显示隐藏文件", 0xE7B3, K::ToggleHidden, A::ToggleHidden);
        hidden.checked = caps.show_hidden;
        hidden.shortcut = "Ctrl+Shift+.";
        return vec![
            add("新建文件夹", 0xE8F4, K::NewFolder, A::NewFolder),
            Item::unavailable_sub(
                "新建文件",
                0xE8A5,
                "原版 Windows 文件模板尚未适配 Linux 模板目录",
            ),
            sep(),
            unavailable("显示简介", 0xE946, "文件信息窗口尚未移植"),
            add("复制文件夹路径", 0xE71B, K::CopyPaths, A::CopyPaths),
            sep(),
            add("粘贴项目", 0xE77F, K::Paste, A::Paste),
            sep(),
            sort_item(caps, false),
            unavailable(
                "显示视图选项",
                0xE713,
                "原版视图选项面板尚未完整移植；四种视图仍可从工具栏切换",
            ),
            hidden,
            add("在文件夹中新建终端", 0xE756, K::Terminal, A::Terminal),
            sep(),
            unavailable("快速操作", 0xE945, "Windows Shell 扩展菜单尚未适配 Linux"),
        ];
    }
    let single = selected.len() == 1;
    let mut rows = vec![add("打开", 0xE8E5, K::Open, A::Open)];
    if selected.iter().all(|e| e.is_dir) {
        rows.extend([
            add("在新标签页中打开", 0xE8A7, K::NewTab, A::NewTab),
            Item::unavailable_sub("自定文件夹", 0xE790, "尚未移植文件夹颜色和图案的存储与绘制"),
            unavailable("添加到 Dock", 0xE718, "尚未接入 Finder 文件夹固定到 Dock"),
        ]);
    } else {
        if selected.iter().all(|e| extension(&e.name) == "ps1") {
            rows.push(unavailable(
                "在终端中运行",
                0xE756,
                "原版 PowerShell 脚本执行尚未接入 Linux",
            ));
        }
        if selected.iter().all(|e| {
            matches!(
                extension(&e.name).as_str(),
                "ps1" | "exe" | "bat" | "cmd" | "msi"
            )
        }) {
            rows.push(unavailable(
                "以管理员身份运行",
                0xEA18,
                "Windows 提权和安装器动作不适用于当前 Linux 后端",
            ));
        }
        rows.push(Item::unavailable_sub(
            "打开方式",
            0xE7AC,
            "已接入默认程序打开；应用选择与永久关联菜单尚未移植",
        ));
    }
    rows.extend([
        sep(),
        add("移到废纸篓", 0xE74D, K::Trash, A::Trash),
        sep(),
        unavailable("显示简介", 0xE946, "文件信息窗口尚未移植"),
    ]);
    if single {
        rows.push(add("重命名", 0xE8AC, K::Rename, A::Rename));
    }
    let name = if single {
        format!("“{}”", selected[0].display_name)
    } else {
        format!("{} 个项目", selected.len())
    };
    rows.push(unavailable(
        format!("压缩{name}"),
        0xF012,
        "压缩归档的后端尚未接入",
    ));
    if selected.iter().all(|e| extension(&e.name) == "zip") {
        rows.push(unavailable(
            format!("解压缩{name}"),
            0xE8B7,
            "ZIP 解压和目标冲突处理尚未接入",
        ));
    }
    rows.extend([
        unavailable(
            "制作副本",
            0xF413,
            "原版自动命名的原目录副本操作尚未移植；可使用复制和粘贴",
        ),
        unavailable("制作替身", 0xE71B, "Linux 链接和原版快捷方式语义尚未接入"),
    ]);
    if single {
        rows.push(Item::action(
            format!("快速查看{name}"),
            0xE890,
            K::QuickLook,
            A::QuickLook,
            caps,
        ));
    }
    rows.extend([
        sep(),
        add("复制", 0xE8C8, K::Copy, A::Copy),
        add(
            if single {
                "复制路径"
            } else {
                "复制所选项目的路径"
            },
            0xE71B,
            K::CopyPaths,
            A::CopyPaths,
        ),
        unavailable("共享…", 0xE72D, "系统共享菜单尚未接入"),
    ]);
    if single
        && matches!(
            extension(&selected[0].name).as_str(),
            "jpg" | "jpeg" | "png" | "bmp" | "gif" | "tif" | "tiff" | "webp" | "heic" | "jfif"
        )
    {
        rows.push(unavailable(
            "设定桌面图片",
            0xE91B,
            "Finder 的桌面图片设置动作尚未接入",
        ));
    }
    rows.extend([
        sep(),
        Item {
            dots: true,
            ..unavailable(" ", 0, "颜色标签尚未接入 Linux 文件扩展属性；当前不可修改")
        },
        Item::unavailable_sub(
            "标签",
            0xE8EC,
            "原版 NTFS 标签流及索引尚未适配 Linux 扩展属性",
        ),
        sep(),
        unavailable("快速操作", 0xE945, "Windows Shell 扩展菜单尚未适配 Linux"),
    ]);
    rows
}
fn sort_item(caps: &ContextCapabilities, computer: bool) -> Item {
    let mut children = vec![];
    for (label, key) in [
        ("名称", SortKey::Name),
        ("大小", SortKey::Size),
        ("种类", SortKey::Kind),
        ("修改日期", SortKey::Modified),
    ] {
        let mut row = Item::action(
            label,
            0,
            ContextActionKind::Sort,
            ContextAction::Sort(key),
            caps,
        );
        row.checked = caps.sort == key;
        if row.checked && row.enabled {
            row.reason = if caps.ascending {
                "当前升序，再次选择切换为降序"
            } else {
                "当前降序，再次选择切换为升序"
            }
            .into();
        }
        children.push(row);
    }
    children.push(Item::unavailable(
        "创建日期",
        0,
        "当前真实文件模型未提供创建时间",
    ));
    if computer {
        children.push(Item::unavailable(
            "驱动器盘符",
            0,
            "Linux 挂载点没有 Windows 盘符",
        ));
    }
    Item::submenu("排列方式", 0xE8CB, children)
}
fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or(String::new(), |(_, ext)| ext.to_ascii_lowercase())
}

/// The original menu uses the unavailable Segoe Fluent Icons font. Prefer the
/// project's actual SVG symbols for matching pictograms; the few remaining
/// glyphs have explicit vector fallbacks, never emoji/font fallback squares.
fn symbol_name(glyph: u16) -> Option<&'static str> {
    Some(match glyph {
        0xE8E5 => "folder",
        0xE74D => "trash",
        0xE946 => "info.circle.fill",
        0xE71B => "link",
        0xE72D => "square.and.arrow.up",
        0xE8F4 => "folder.badge.plus",
        0xE713 => "slider.horizontal.3",
        0xE718 => "pin",
        0xE790 => "square.and.pencil",
        0xE91B => "photo.on.rectangle",
        0xE945 => "gear.badge",
        0xE7A7 => "arrow.uturn.backward",
        0xEA18 => "shield.lefthalf.filled",
        _ => return None,
    })
}
fn vector_icon(ui: &egui::Ui, glyph: u16, rect: Rect, color: Color32) {
    let p = ui.painter();
    let s = Stroke::new(1., color);
    let origin = rect.min;
    let q = |x, y| origin + vec2(x, y);
    let line = |a: Pos2, b: Pos2| {
        p.line_segment([a, b], s);
    };
    let box_at = |x, y, w, h| {
        p.rect_stroke(
            Rect::from_min_size(q(x, y), vec2(w, h)),
            1.,
            s,
            egui::StrokeKind::Inside,
        );
    };
    match glyph {
        0xE8C8 | 0xF413 => {
            box_at(1., 1., 8., 8.);
            box_at(4., 4., 8., 8.);
        }
        0xE77F => {
            box_at(2., 2., 9., 10.);
            p.rect_filled(Rect::from_min_size(q(4., 1.), vec2(5., 3.)), 0.7, color);
        }
        0xE8A7 => {
            box_at(1., 2., 11., 10.);
            line(q(1., 5.), q(12., 5.));
            line(q(8., 7.), q(8., 11.));
            line(q(6., 9.), q(10., 9.));
        }
        0xE7AC => {
            box_at(1., 2., 11., 10.);
            line(q(1., 5.), q(12., 5.));
            line(q(4., 8.), q(9., 8.));
            line(q(7., 6.), q(9., 8.));
            line(q(7., 10.), q(9., 8.));
        }
        0xE8AC => {
            box_at(1., 3., 11., 7.);
            line(q(7., 1.), q(7., 12.));
            line(q(5., 1.), q(9., 1.));
            line(q(5., 12.), q(9., 12.));
        }
        0xE8A5 => {
            box_at(2., 1., 9., 11.);
            line(q(4., 5.), q(9., 5.));
            line(q(4., 8.), q(9., 8.));
        }
        0xE756 => {
            box_at(1., 2., 11., 10.);
            line(q(3., 5.), q(5., 7.));
            line(q(5., 7.), q(3., 9.));
            line(q(7., 9.), q(10., 9.));
        }
        0xE890 | 0xE7B3 => {
            let points = (0..=24)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::TAU / 24.;
                    q(6.5 + a.cos() * 5.5, 6.5 + a.sin() * 3.5)
                })
                .collect();
            p.add(egui::Shape::closed_line(points, s));
            p.circle_stroke(q(6.5, 6.5), 1.7, s);
            if glyph == 0xE7B3 {
                line(q(1., 1.), q(12., 12.));
            }
        }
        0xE8EC => {
            p.add(egui::Shape::closed_line(
                vec![q(1., 1.), q(7., 1.), q(12., 6.), q(6., 12.), q(1., 7.)],
                s,
            ));
            p.circle_stroke(q(4., 4.), 1., s);
        }
        0xE8CB => {
            for (y, w) in [(3., 9.), (6.5, 6.), (10., 3.)] {
                line(q(1., y), q(w, y));
            }
            line(q(11., 2.), q(11., 11.));
            line(q(9., 9.), q(11., 11.));
            line(q(11., 11.), q(13., 9.));
        }
        0xF012 | 0xE8B7 => {
            box_at(1., 3., 11., 9.);
            box_at(1., 1., 11., 3.);
            if glyph == 0xF012 {
                for y in [4., 6., 8., 10.] {
                    line(q(6., y), q(8., y));
                }
            } else {
                line(q(6.5, 5.), q(6.5, 10.));
                line(q(4., 7.5), q(6.5, 10.));
                line(q(6.5, 10.), q(9., 7.5));
            }
        }
        _ => {}
    }
}
fn fallback_background(ui: &egui::Ui, rect: Rect, style: MenuPaint, dark: bool) {
    // Explicit software painting fallback. The parent normally supplies real
    // framebuffer-backed GPU glass; this does not claim backdrop blur.
    let shadow = egui::epaint::Shadow {
        offset: [
            style.shadow_offset.x.round() as i8,
            style.shadow_offset.y.round() as i8,
        ],
        blur: (style.shadow_sigma * 2.).round() as u8,
        spread: 0,
        color: Color32::from_black_alpha((255. * style.shadow_alpha * style.opacity).round() as u8),
    };
    ui.painter()
        .add(shadow.as_shape(rect, egui::CornerRadius::same(style.radius.round() as u8)));
    let [r, g, b, a] = style.tint;
    ui.painter().rect_filled(
        rect,
        style.radius,
        Color32::from_rgba_unmultiplied(
            (r * 255.).round() as u8,
            (g * 255.).round() as u8,
            (b * 255.).round() as u8,
            (a * style.opacity * 255.).round() as u8,
        ),
    );
    let border =
        |alpha: f32| Color32::from_black_alpha((255. * alpha * style.opacity).round() as u8);
    ui.painter().rect_stroke(
        rect.shrink(0.5),
        style.radius - 0.5,
        Stroke::new(1., border(if dark { 0.30 } else { 0.10 })),
        egui::StrokeKind::Middle,
    );
    let span = rect.width().min(rect.height()) * 0.5 + rect.width().max(rect.height()) * 0.18;
    let gain = if dark { 0.75 } else { 0.95 };
    let gradient = |t: f32| {
        if t <= 0. {
            1.
        } else if t < 0.45 {
            1. + (0.28 - 1.) * t / 0.45
        } else if t < 1. {
            0.28 * (1. - t) / 0.55
        } else {
            0.
        }
    };
    for (inset, strength) in [(1., 0.85), (2., 0.10)] {
        for (reverse, weight) in [(false, 0.42), (true, 0.20)] {
            outline_gradient(ui, rect.shrink(inset), style.radius - inset, 1., |point| {
                let t = if reverse {
                    (rect.right() - point.x + rect.bottom() - point.y) / span
                } else {
                    (point.x - rect.left() + point.y - rect.top()) / span
                };
                Color32::from_white_alpha(
                    (255. * gradient(t) * gain * strength * weight * style.opacity).round() as u8,
                )
            });
        }
    }
    ui.painter().rect_stroke(
        rect.shrink(1.),
        style.radius - 1.,
        Stroke::new(
            1.,
            Color32::from_white_alpha(
                (255. * if dark { 0.16 } else { 0.22 } * style.opacity).round() as u8,
            ),
        ),
        egui::StrokeKind::Middle,
    );
}
fn outline_gradient(
    ui: &egui::Ui,
    rect: Rect,
    radius: f32,
    width: f32,
    color: impl Fn(Pos2) -> Color32,
) {
    let mut mesh = egui::Mesh::default();
    let radius = radius.max(0.);
    let corners = [
        (
            pos2(rect.right() - radius, rect.top() + radius),
            -std::f32::consts::FRAC_PI_2,
        ),
        (pos2(rect.right() - radius, rect.bottom() - radius), 0.),
        (
            pos2(rect.left() + radius, rect.bottom() - radius),
            std::f32::consts::FRAC_PI_2,
        ),
        (
            pos2(rect.left() + radius, rect.top() + radius),
            std::f32::consts::PI,
        ),
    ];
    for (center, start) in corners {
        for segment in 0..=12 {
            let angle = start + segment as f32 * std::f32::consts::FRAC_PI_2 / 12.;
            let direction = vec2(angle.cos(), angle.sin());
            let mid = center + direction * radius;
            for d in [-width * 0.5, width * 0.5] {
                mesh.colored_vertex(mid + direction * d, color(mid));
            }
        }
    }
    let count = mesh.vertices.len() / 2;
    for i in 0..count {
        let a = (i * 2) as u32;
        let b = (((i + 1) % count) * 2) as u32;
        mesh.add_triangle(a, b, a + 1);
        mesh.add_triangle(a + 1, b, b + 1);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;
    use wacos_linux_preview::finder_model::Entry;
    fn request(selected: bool) -> ContextRequest {
        ContextRequest {
            position: pos2(300., 100.),
            location: "file:///fixture".into(),
            selection: if selected {
                vec![Entry {
                    uri: "file:///fixture/a.txt".into(),
                    path: None,
                    name: "a.txt".into(),
                    display_name: "a.txt".into(),
                    is_dir: false,
                    is_symlink: false,
                    size: 1,
                    modified: None,
                    content_type: "text/plain".into(),
                    icon_names: vec![],
                    hidden: false,
                }]
            } else {
                vec![]
            },
        }
    }
    struct Harness {
        ctx: egui::Context,
        time: f64,
        caps: ContextCapabilities,
        style: MenuStyle,
        painted: Vec<(Rect, bool)>,
        highlights: Vec<Rect>,
        opacities: Vec<f32>,
        retarget_requested: bool,
        focused: bool,
    }
    impl Harness {
        fn new() -> Self {
            let mut caps = ContextCapabilities::new(ViewMode::Icons, SortKey::Name, true, false);
            for kind in [
                ContextActionKind::Open,
                ContextActionKind::NewTab,
                ContextActionKind::NewFolder,
                ContextActionKind::Copy,
                ContextActionKind::CopyPaths,
                ContextActionKind::Paste,
                ContextActionKind::Rename,
                ContextActionKind::QuickLook,
                ContextActionKind::Trash,
                ContextActionKind::Terminal,
            ] {
                caps.allow(kind);
            }
            Self {
                ctx: egui::Context::default(),
                time: 0.,
                caps,
                painted: Vec::new(),
                highlights: Vec::new(),
                opacities: Vec::new(),
                retarget_requested: false,
                focused: true,
                style: MenuStyle {
                    theme: Theme::Tahoe,
                    dark: false,
                    reduced_motion: false,
                    work_rect: Rect::from_min_size(Pos2::ZERO, vec2(1060., 680.)),
                },
            }
        }
        fn frame(
            &mut self,
            menu: &mut FinderContextMenu,
            dt: f64,
            events: Vec<egui::Event>,
        ) -> ContextOutcome {
            self.time += dt;
            self.painted.clear();
            self.opacities.clear();
            let input = egui::RawInput {
                screen_rect: Some(self.style.work_rect),
                time: Some(self.time),
                events,
                focused: self.focused,
                ..Default::default()
            };
            let mut result = ContextOutcome::None;
            let output = self.ctx.run(input, |ctx| {
                // The native owner makes this decision before painting its
                // disabled content or allowing a replacement context request.
                self.retarget_requested = menu.outside_secondary_click(ctx);
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let mut background = |ui: &egui::Ui, rect, paint: MenuPaint| {
                            self.painted.push((rect, ui.is_visible()));
                            self.opacities.push(paint.opacity);
                            false
                        };
                        result = if menu.custom_items.is_some() {
                            menu.show_layout(ui, self.style, &mut background)
                        } else {
                            menu.show_styled(ui, &self.caps, self.style, &mut background)
                        };
                    });
            });
            self.highlights = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(0, 99, 224) => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .collect();
            result
        }
        fn key(&mut self, menu: &mut FinderContextMenu, key: egui::Key) -> ContextOutcome {
            self.frame(
                menu,
                0.01,
                vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            )
        }
    }
    fn button(pos: Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }
    #[test]
    fn layout_menu_size_matches_painted_plain_rows_in_each_source_theme() {
        let full = [
            Some((LayoutAction::from_id(40).unwrap(), "整个屏幕")),
            Some((LayoutAction::from_id(41).unwrap(), "屏幕左侧")),
            Some((LayoutAction::from_id(42).unwrap(), "屏幕右侧")),
        ];
        let plain = [
            Some((LayoutAction::from_id(1).unwrap(), "填充")),
            Some((LayoutAction::from_id(2).unwrap(), "居中")),
            None,
            Some((LayoutAction::from_id(10).unwrap(), "左侧")),
            Some((LayoutAction::from_id(11).unwrap(), "右侧")),
            Some((LayoutAction::from_id(12).unwrap(), "顶部")),
            Some((LayoutAction::from_id(13).unwrap(), "底部")),
            None,
            Some((LayoutAction::from_id(20).unwrap(), "左上角")),
            Some((LayoutAction::from_id(21).unwrap(), "右上角")),
            Some((LayoutAction::from_id(22).unwrap(), "左下角")),
            Some((LayoutAction::from_id(23).unwrap(), "右下角")),
        ];
        for (theme, full_height, plain_height, left) in [
            (Theme::Tahoe, 82., 272., 14.),
            (Theme::GoldenGate, 83., 273., 16.),
            (Theme::Sequoia, 76., 248., 16.),
            (Theme::Leopard, 76., 248., 16.),
        ] {
            for (entries, height) in [
                (full.as_slice(), full_height),
                (plain.as_slice(), plain_height),
            ] {
                let mut h = Harness::new();
                h.style.theme = theme;
                let mut menu = FinderContextMenu::layout_menu(pos2(23., 23.), entries);
                h.frame(&mut menu, 0., vec![]);
                let measured = FinderContextMenu::layout_size(&h.ctx, theme, entries);
                assert_eq!(measured, vec2(190., height));
                assert_eq!(
                    menu.levels[0].rect,
                    Rect::from_min_size(pos2(24., 24.), measured)
                );
                assert_eq!(menu.levels[0].text_left, left);
                assert_eq!(menu.levels[0].items.len(), entries.len());
                for (actual, entry) in menu.levels[0].items.iter().zip(entries) {
                    match entry {
                        Some((action, label)) => {
                            assert_eq!(actual.action, Some(ContextAction::WindowLayout(*action)));
                            assert_eq!(actual.label, *label);
                            assert!(actual.enabled);
                            assert_eq!(actual.icon, 0);
                        }
                        None => assert!(actual.separator && actual.action.is_none()),
                    }
                }
                let long = "long window layout label ".repeat(20);
                let entries = [Some((LayoutAction::from_id(1).unwrap(), long.as_str()))];
                let mut menu = FinderContextMenu::layout_menu(pos2(23., 23.), &entries);
                h.frame(&mut menu, 0.01, vec![]);
                assert_eq!(
                    FinderContextMenu::layout_size(&h.ctx, theme, &entries).x,
                    380.
                );
                assert_eq!(menu.levels[0].rect.width(), 380.);
            }
        }
    }

    #[test]
    fn layout_selection_reuses_source_keyboard_skip_blink_action_and_fade_once() {
        let mut h = Harness::new();
        let action = LayoutAction::from_id(2).unwrap();
        let mut menu = FinderContextMenu::layout_menu(
            pos2(23., 23.),
            &[
                Some((LayoutAction::from_id(1).unwrap(), "填充")),
                None,
                Some((action, "居中")),
            ],
        );
        h.frame(&mut menu, 0., vec![]);
        assert!(!menu.action_committed());
        h.key(&mut menu, egui::Key::ArrowDown);
        h.key(&mut menu, egui::Key::ArrowDown);
        assert_eq!(menu.levels[0].hover, Some(2));
        assert!(matches!(
            h.key(&mut menu, egui::Key::Enter),
            ContextOutcome::None
        ));
        assert!(menu.action_committed());
        menu.dismiss(h.time); // Losing the parent cannot revoke the chosen leaf.
        assert!(matches!(
            menu.exit,
            Some(Exit::Blink {
                phase: BlinkPhase::Off,
                ..
            })
        ));
        assert!(matches!(
            h.frame(&mut menu, 0.051, vec![]),
            ContextOutcome::None
        ));
        assert!(matches!(h.frame(&mut menu, 0.051, vec![]),
                         ContextOutcome::Action(ContextAction::WindowLayout(chosen)) if chosen == action));
        assert!(menu.is_alive());
        assert!(!menu.is_interactive());
        assert!(menu.action_committed());
        assert!(matches!(
            h.frame(&mut menu, 0.08, vec![]),
            ContextOutcome::None
        ));
        assert!(matches!(
            h.frame(&mut menu, 0.081, vec![]),
            ContextOutcome::Closed
        ));
    }

    #[test]
    fn hidden_layout_preview_does_not_start_time_consume_input_or_skip_opening_release() {
        let mut h = Harness::new();
        let mut menu = FinderContextMenu::layout_menu(
            pos2(23., 23.),
            &[Some((LayoutAction::Maximize, "整个屏幕"))],
        );
        for (time, focused) in [(1.0, false), (2.0, true), (4.0, false)] {
            h.time = time;
            let point = menu
                .levels
                .first()
                .map_or(pos2(100., 40.), |l| l.rows[0].center());
            let events = vec![
                egui::Event::PointerMoved(point),
                button(point, egui::PointerButton::Primary, true),
                button(point, egui::PointerButton::Primary, false),
                egui::Event::Key {
                    key: egui::Key::ArrowDown,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            let mut opacities = Vec::new();
            let output = h.ctx.run(
                egui::RawInput {
                    screen_rect: Some(h.style.work_rect),
                    time: Some(time),
                    events,
                    focused,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            let before = ui.input(|input| input.events.clone());
                            menu.preview_layout(ui, h.style, &mut |_, _, paint| {
                                opacities.push(paint.opacity);
                                false
                            });
                            assert_eq!(ui.input(|input| input.events.clone()), before);
                        });
                },
            );
            assert_eq!(opacities, vec![1.0]);
            assert!(output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(_))));
            assert_eq!(menu.levels.len(), 1);
            assert_eq!(
                menu.levels[0].items[0].action,
                Some(ContextAction::WindowLayout(LayoutAction::Maximize))
            );
            assert_eq!(menu.levels[0].hover, None);
            assert!(menu.opened.is_none() && menu.last_frame.is_none());
            assert!(menu.pending.is_none() && menu.exit.is_none() && menu.last_pointer.is_none());
            assert!(menu.waiting_for_initial_focus && !menu.action_committed());
        }
        let point = menu.levels[0].rows[0].center();
        h.focused = true;
        // A release over an actionable row on the first actual show is still
        // the opening release, even after several seconds of hidden previews.
        assert!(matches!(
            h.frame(
                &mut menu,
                0.1,
                vec![button(point, egui::PointerButton::Primary, false)]
            ),
            ContextOutcome::None
        ));
        assert_eq!(menu.opened, Some(h.time));
        assert!(menu.last_frame.is_some() && !menu.waiting_for_initial_focus);
        assert!(menu.exit.is_none() && !menu.action_committed());
        h.key(&mut menu, egui::Key::ArrowDown);
        h.key(&mut menu, egui::Key::Enter);
        assert!(menu.action_committed());
        assert!(matches!(
            h.frame(&mut menu, 0.051, vec![]),
            ContextOutcome::None
        ));
        assert!(matches!(
            h.frame(&mut menu, 0.051, vec![]),
            ContextOutcome::Action(ContextAction::WindowLayout(LayoutAction::Maximize))
        ));
    }

    #[test]
    fn native_layout_paints_while_awaiting_focus_then_later_focus_loss_cancels() {
        let mut h = Harness::new();
        h.focused = false;
        let entries = [Some((LayoutAction::Maximize, "整个屏幕"))];
        let mut menu = FinderContextMenu::layout_menu(pos2(23., 23.), &entries);
        h.key(&mut menu, egui::Key::ArrowDown);
        h.key(&mut menu, egui::Key::Enter);
        assert!(menu.is_alive() && menu.is_interactive());
        assert!(menu.waiting_for_initial_focus);
        assert!(menu.exit.is_none() && !menu.action_committed());
        assert_eq!(menu.levels[0].hover, None);
        assert!(!h.painted.is_empty());
        assert!(h.painted.iter().all(|(_, visible)| *visible));
        assert_eq!(h.opacities, vec![1.]);
        let point = menu.levels[0].rows[0].center();
        h.frame(
            &mut menu,
            0.30,
            vec![
                egui::Event::PointerMoved(point),
                button(point, egui::PointerButton::Primary, true),
                button(point, egui::PointerButton::Primary, false),
            ],
        );
        h.key(&mut menu, egui::Key::Escape);
        assert!(menu.is_interactive() && menu.exit.is_none());
        assert_eq!(
            menu.levels[0].hover, None,
            "prefocus pointer input is ignored"
        );

        // Real RawInput.focused becomes true. No forced/faked focus is passed
        // into the menu implementation, and normal keyboard input now works.
        h.focused = true;
        h.key(&mut menu, egui::Key::ArrowDown);
        assert!(!menu.waiting_for_initial_focus);
        assert_eq!(menu.levels[0].hover, Some(0));
        h.focused = false;
        h.frame(&mut menu, 0.01, vec![]);
        assert!(!menu.is_interactive());
        assert!(!menu.action_committed());
        assert_eq!(h.opacities, vec![1.]);
        assert!(matches!(
            h.frame(&mut menu, 0.161, vec![]),
            ContextOutcome::Closed
        ));
    }

    #[test]
    fn native_layout_focus_ack_preserves_keyboard_action_and_source_blink() {
        let mut h = Harness::new();
        h.focused = false;
        let entries = [Some((LayoutAction::Maximize, "整个屏幕"))];
        let mut menu = FinderContextMenu::layout_menu(pos2(23., 23.), &entries);
        h.frame(&mut menu, 0., vec![]);
        h.frame(&mut menu, 0.4, vec![]);
        assert!(menu.is_interactive() && menu.exit.is_none());
        h.focused = true;
        h.key(&mut menu, egui::Key::ArrowDown);
        h.key(&mut menu, egui::Key::Enter);
        assert!(menu.action_committed());
        assert!(matches!(
            menu.exit,
            Some(Exit::Blink {
                phase: BlinkPhase::Off,
                ..
            })
        ));
        assert!(matches!(
            h.frame(&mut menu, 0.051, vec![]),
            ContextOutcome::None
        ));
        assert!(matches!(
            h.frame(&mut menu, 0.051, vec![]),
            ContextOutcome::Action(ContextAction::WindowLayout(LayoutAction::Maximize))
        ));
        assert!(!menu.is_interactive() && menu.is_alive());
        assert!(matches!(
            h.frame(&mut menu, 0.161, vec![]),
            ContextOutcome::Closed
        ));
    }

    #[test]
    fn initial_focus_wait_is_layout_only_and_never_blocks_explicit_owner_dismissal() {
        let mut h = Harness::new();
        h.focused = false;
        let mut finder = FinderContextMenu::new(request(true));
        h.frame(&mut finder, 0., vec![]);
        assert!(!finder.waiting_for_initial_focus);
        assert!(
            !finder.is_interactive(),
            "ordinary Finder still immediately cancels without focus"
        );
        assert!(matches!(
            h.frame(&mut finder, 0.161, vec![]),
            ContextOutcome::Closed
        ));

        let entries = [Some((LayoutAction::Maximize, "整个屏幕"))];
        let mut layout = FinderContextMenu::layout_menu(pos2(23., 23.), &entries);
        h.frame(&mut layout, 0., vec![]);
        assert!(layout.is_interactive());
        layout.dismiss(h.time);
        assert!(!layout.is_interactive());
        assert!(matches!(
            h.frame(&mut layout, 0.161, vec![]),
            ContextOutcome::Closed
        ));
    }

    #[test]
    fn layout_release_needs_no_press_and_cancellation_does_not_commit_an_action() {
        let mut h = Harness::new();
        let action = LayoutAction::from_id(40).unwrap();
        let entries = [Some((action, "整个屏幕"))];
        let mut menu = FinderContextMenu::layout_menu(pos2(23., 23.), &entries);
        h.frame(&mut menu, 0., vec![]);
        let point = menu.levels[0].rows[0].center();
        h.frame(
            &mut menu,
            0.01,
            vec![button(point, egui::PointerButton::Primary, false)],
        );
        assert!(menu.action_committed());
        h.frame(&mut menu, 0.051, vec![]);
        assert!(matches!(h.frame(&mut menu, 0.051, vec![]),
                         ContextOutcome::Action(ContextAction::WindowLayout(chosen)) if chosen == action));

        let mut cancelled = FinderContextMenu::layout_menu(pos2(23., 23.), &entries);
        h.frame(&mut cancelled, 0., vec![]);
        h.key(&mut cancelled, egui::Key::Escape);
        assert!(!cancelled.action_committed());
        assert!(!cancelled.is_interactive());
        assert!(matches!(
            h.frame(&mut cancelled, 0.161, vec![]),
            ContextOutcome::Closed
        ));
        assert!(!cancelled.action_committed());
    }

    #[test]
    fn source_metrics_dynamic_width_and_edge_placement() {
        let mut harness = Harness::new();
        let mut menu = FinderContextMenu::new(request(true));
        harness.frame(&mut menu, 0., vec![]);
        let l = &menu.levels[0];
        assert_eq!(l.rect.min, pos2(301., 101.));
        assert!((190.0..=380.0).contains(&l.rect.width()));
        assert_eq!(l.text_left, 33.);
        assert_eq!(l.text_right, 34.);
        assert_eq!(l.rows[0].top() - l.rect.top(), 5.);
        assert_eq!(l.rows[0].height(), 24.);
        for (i, row) in l.items.iter().enumerate() {
            assert_eq!(
                l.rows[i].height(),
                if row.separator {
                    11.
                } else if row.dots {
                    22.
                } else {
                    24.
                }
            );
        }
        assert_eq!(l.rect.bottom() - l.rows.last().unwrap().bottom(), 5.);
        let mut long = request(true);
        long.selection[0].display_name = "long filename ".repeat(30);
        long.position = pos2(1050., 670.);
        let mut long = FinderContextMenu::new(long);
        harness.frame(&mut long, 0.01, vec![]);
        assert_eq!(long.levels[0].rect.width(), 380.);
        assert_eq!(long.levels[0].rect.right(), 1050.);
        assert_eq!(long.levels[0].rect.bottom(), 670.);
        let m = Metrics::new(Theme::GoldenGate);
        assert_eq!(
            (m.pad, m.icon_text, m.radius, m.hover_radius),
            (5.5, 41., 11., 7.)
        );
    }
    #[test]
    fn hover_submenu_keyboard_skip_and_source_blink_then_fade() {
        let mut h = Harness::new();
        let mut menu = FinderContextMenu::new(request(false));
        h.frame(&mut menu, 0., vec![]);
        h.key(&mut menu, egui::Key::ArrowDown);
        assert_eq!(menu.levels[0].hover, Some(0));
        h.key(&mut menu, egui::Key::ArrowDown);
        assert_eq!(
            menu.levels[0].items[menu.levels[0].hover.unwrap()].action,
            Some(ContextAction::CopyPaths)
        );
        let sort = menu.levels[0]
            .items
            .iter()
            .position(|i| !i.children.is_empty())
            .unwrap();
        let point = menu.levels[0].rows[sort].center();
        h.frame(&mut menu, 0.01, vec![egui::Event::PointerMoved(point)]);
        h.frame(&mut menu, 0.139, vec![]);
        assert_eq!(menu.levels.len(), 1);
        h.frame(&mut menu, 0.002, vec![]);
        assert_eq!(menu.levels.len(), 2);
        assert_eq!(menu.levels[1].text_left, 26.);
        assert_eq!(menu.levels[1].rect.left(), menu.levels[0].rect.right() - 3.);
        assert_eq!(
            menu.levels[1].rect.top(),
            menu.levels[0].rows[sort].top() - 5.
        );
        h.key(&mut menu, egui::Key::Escape);
        assert_eq!(menu.levels.len(), 1);
        assert!(menu.is_interactive());
        h.key(&mut menu, egui::Key::ArrowRight);
        assert_eq!(menu.levels[1].hover, Some(0));
        h.key(&mut menu, egui::Key::ArrowDown);
        assert_eq!(menu.levels[1].hover, Some(1));
        assert!(matches!(
            h.key(&mut menu, egui::Key::Enter),
            ContextOutcome::None
        ));
        assert!(menu.is_interactive());
        assert_eq!(menu.levels[1].hover, None);
        h.frame(&mut menu, 0.049, vec![]);
        assert_eq!(menu.levels[1].hover, None);
        h.frame(&mut menu, 0.002, vec![]);
        assert_eq!(menu.levels[1].hover, Some(1));
        assert!(matches!(
            h.frame(&mut menu, 0.05, vec![]),
            ContextOutcome::Action(ContextAction::Sort(SortKey::Size))
        ));
        assert!(!menu.is_interactive());
        assert!(menu.is_alive());
        assert!(matches!(
            h.frame(&mut menu, 0.08, vec![]),
            ContextOutcome::None
        ));
        assert!(matches!(
            h.frame(&mut menu, 0.081, vec![]),
            ContextOutcome::Closed
        ));
        assert!(!menu.is_alive());
    }
    #[test]
    fn disabled_click_opening_release_outside_cancel_and_keyboard_capture() {
        let mut h = Harness::new();
        let mut menu = FinderContextMenu::new(request(true));
        let origin = menu.request.position;
        h.frame(
            &mut menu,
            0.,
            vec![
                button(origin, egui::PointerButton::Secondary, true),
                button(origin, egui::PointerButton::Secondary, false),
            ],
        );
        assert!(menu.is_interactive());
        let disabled = menu.levels[0]
            .items
            .iter()
            .position(|i| !i.enabled && !i.separator)
            .unwrap();
        let point = menu.levels[0].rows[disabled].center();
        h.frame(
            &mut menu,
            0.01,
            vec![
                egui::Event::PointerMoved(point),
                button(point, egui::PointerButton::Primary, true),
            ],
        );
        assert!(matches!(
            h.frame(
                &mut menu,
                0.01,
                vec![button(point, egui::PointerButton::Primary, false)]
            ),
            ContextOutcome::None
        ));
        assert!(menu.is_interactive());
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        };
        h.frame(
            &mut menu,
            0.01,
            vec![
                key(egui::Key::W),
                key(egui::Key::F12),
                egui::Event::Text("blocked".into()),
            ],
        );
        assert!(!h.ctx.input(|i| i.events.iter().any(|e| matches!(
            e,
            egui::Event::Key {
                key: egui::Key::W,
                ..
            } | egui::Event::Text(_)
        ))));
        assert!(h.ctx.input(|i| i.events.iter().any(|e| matches!(
            e,
            egui::Event::Key {
                key: egui::Key::F12,
                ..
            }
        ))));
        h.frame(
            &mut menu,
            0.01,
            vec![button(
                pos2(1000., 600.),
                egui::PointerButton::Primary,
                true,
            )],
        );
        assert!(!menu.is_interactive());
        assert!(menu.is_alive());
        assert!(matches!(
            h.frame(&mut menu, 0.161, vec![]),
            ContextOutcome::Closed
        ));
    }
    #[test]
    fn newly_opened_submenu_paints_in_the_key_frame_without_an_invisible_sizing_frame() {
        let mut h = Harness::new();
        let mut menu = FinderContextMenu::new(request(false));
        h.frame(&mut menu, 0., vec![]);
        let sort = menu.levels[0]
            .items
            .iter()
            .position(|item| !item.children.is_empty())
            .unwrap();
        menu.levels[0].hover = Some(sort);
        h.key(&mut menu, egui::Key::ArrowRight);
        let child = menu.levels[1].rect;
        assert!(h.painted.iter().any(|(rect, visible)| *rect == child && *visible), "source menus have known geometry and must paint immediately; an egui sizing-only first frame hides the submenu when input/capture is coalesced");
    }
    fn finish_copy_blink_once(h: &mut Harness, menu: &mut FinderContextMenu) {
        assert!(menu.is_interactive(), "blink must still block its owner");
        assert!(matches!(h.frame(menu, 0.06, vec![]), ContextOutcome::None));
        assert!(matches!(
            h.frame(menu, 0.06, vec![]),
            ContextOutcome::Action(ContextAction::Copy)
        ));
        assert!(!menu.is_interactive());
        assert!(matches!(h.frame(menu, 0.08, vec![]), ContextOutcome::None));
        assert!(matches!(
            h.frame(menu, 0.081, vec![]),
            ContextOutcome::Closed
        ));
    }
    fn copy_point(menu: &FinderContextMenu) -> Pos2 {
        let level = &menu.levels[0];
        level.rows[level
            .items
            .iter()
            .position(|item| item.action == Some(ContextAction::Copy))
            .unwrap()]
        .center()
    }
    #[test]
    fn blink_rejects_outside_secondary_without_losing_selected_action() {
        let mut h = Harness::new();
        let mut menu = FinderContextMenu::new(request(true));
        h.frame(&mut menu, 0., vec![]);
        let point = copy_point(&menu);
        h.frame(
            &mut menu,
            0.01,
            vec![
                egui::Event::PointerMoved(point),
                button(point, egui::PointerButton::Primary, true),
                button(point, egui::PointerButton::Primary, false),
            ],
        );
        let outside = pos2(1000., 600.);
        h.frame(
            &mut menu,
            0.01,
            vec![
                egui::Event::PointerMoved(outside),
                button(outside, egui::PointerButton::Secondary, true),
                button(outside, egui::PointerButton::Secondary, false),
            ],
        );
        assert!(
            !h.retarget_requested,
            "moving Blink to the visual-only fade list would discard its action"
        );
        finish_copy_blink_once(&mut h, &mut menu);
    }
    #[test]
    fn earlier_leaf_release_in_batch_prevents_outside_secondary_retarget() {
        let mut h = Harness::new();
        let mut menu = FinderContextMenu::new(request(true));
        h.frame(&mut menu, 0., vec![]);
        let point = copy_point(&menu);
        let outside = pos2(1000., 600.);
        h.frame(
            &mut menu,
            0.01,
            vec![
                egui::Event::PointerMoved(point),
                button(point, egui::PointerButton::Primary, true),
                button(point, egui::PointerButton::Primary, false),
                egui::Event::PointerMoved(outside),
                button(outside, egui::PointerButton::Secondary, true),
                button(outside, egui::PointerButton::Secondary, false),
            ],
        );
        assert!(
            !h.retarget_requested,
            "the owner must let the earlier leaf selection enter Blink first"
        );
        finish_copy_blink_once(&mut h, &mut menu);
    }
    #[test]
    fn idle_outside_secondary_retargets_for_split_and_batched_input() {
        for batched in [false, true] {
            let mut h = Harness::new();
            let mut menu = FinderContextMenu::new(request(true));
            h.frame(&mut menu, 0., vec![]);
            let outside = pos2(1000., 600.);
            let mut events = vec![
                egui::Event::PointerMoved(outside),
                button(outside, egui::PointerButton::Secondary, true),
            ];
            if batched {
                events.push(button(outside, egui::PointerButton::Secondary, false));
            }
            h.frame(&mut menu, 0.01, events);
            assert!(
                h.retarget_requested,
                "idle right-click still opens a new menu"
            );
            assert!(!menu.is_interactive());
            assert!(matches!(
                h.frame(&mut menu, 0.161, vec![]),
                ContextOutcome::Closed
            ));
        }
    }
    #[test]
    fn slow_blink_paints_both_phases_then_starts_one_complete_fade() {
        let mut h = Harness::new();
        let mut menu = FinderContextMenu::new(request(true));
        h.frame(&mut menu, 0., vec![]);
        h.key(&mut menu, egui::Key::ArrowDown);
        let selected = menu.levels[0].rows[0].center();
        assert!(h.highlights.iter().any(|rect| rect.contains(selected)));
        h.key(&mut menu, egui::Key::Enter);
        assert!(menu.is_interactive());
        assert!(
            h.highlights.is_empty(),
            "the selected row must first paint off"
        );
        // A late owner wake cannot skip the source's explicit second draw.
        assert!(matches!(
            menu.advance(h.time + 0.6, false),
            ContextOutcome::None
        ));
        assert!(matches!(
            menu.advance(h.time + 0.6, false),
            ContextOutcome::None
        ));
        assert!(matches!(
            h.frame(&mut menu, 0.6, vec![]),
            ContextOutcome::None
        ));
        assert!(
            h.highlights.iter().any(|rect| rect.contains(selected)),
            "a delayed frame must submit the selected row on before the action"
        );
        assert!(matches!(
            menu.advance(h.time + 0.049, false),
            ContextOutcome::None
        ));
        // Source starts fade_out_async after blink returns. A late wake must
        // still give that separate animation its complete 160ms duration.
        let dispatched_at = h.time + 0.6;
        assert!(matches!(
            menu.advance(dispatched_at, false),
            ContextOutcome::Action(ContextAction::Open)
        ));
        assert!(!menu.is_interactive());
        assert!(menu.is_alive());
        assert!(matches!(
            menu.advance(dispatched_at, false),
            ContextOutcome::None
        ));
        assert!(matches!(
            h.frame(&mut menu, 0.6, vec![]),
            ContextOutcome::None
        ));
        assert_eq!(h.opacities, vec![1.]);
        assert!(matches!(
            h.frame(&mut menu, 0.08, vec![]),
            ContextOutcome::None
        ));
        assert!(h.opacities.iter().all(|alpha| *alpha > 0. && *alpha < 1.));
        assert!(matches!(
            menu.advance(dispatched_at + 0.159, false),
            ContextOutcome::None
        ));
        assert!(matches!(
            menu.advance(dispatched_at + 0.161, false),
            ContextOutcome::Closed
        ));
        assert!(!menu.is_alive());
    }
    #[test]
    fn reduced_motion_wrapper_uses_same_source_model() {
        let ctx = egui::Context::default();
        let caps = ContextCapabilities::new(ViewMode::Icons, SortKey::Name, true, false);
        let mut menu = FinderContextMenu::new(request(false));
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = menu.show(ui, &caps);
            });
        });
        assert!(menu.is_alive());
        assert!((fade_curve(0.) - 0.).abs() < 0.0001);
        assert!((fade_curve(1.) - 1.).abs() < 0.0001);
    }
}
