//! Tahoe Dock UI over the original neutral geometry port.
//! Ordering, hover bounds, insertion/removal and drag behavior follow
//! `../../shell/src/dock.rs::{build_items,layout,hit_test,paint_on}`.
//! Finder, Downloads and Trash use the built-in native Finder. Minimized items
//! display captured windows supplied by the window-effects lifecycle owner.

use super::window_effects::{physical_rect, DockTargets, MinimizedWindow, WindowKey};
use super::*;
use gio::prelude::*;
use wacos_linux_preview::{
    dock_layout::{self, DockAxis, DockItem, DockPreferences, HideMode, ItemKind, Position},
    theme::Theme,
};

/// Actual interaction geometry of the one native Dock frame. The native owner
/// controls popup-wide outside-click capture and restores focus only when no
/// selected action has deliberately handed it to another window.
#[derive(Default)]
pub(super) struct DockInput {
    pub regions: Vec<Rect>,
    pub popup_open: bool,
    pub activates_window: bool,
}

impl DockInput {
    fn add_region(&mut self, rect: Rect) {
        if rect.is_finite() && rect.is_positive() {
            self.regions.push(rect);
        }
    }

    fn surface_regions(
        canvas: Rect,
        position: Position,
        hide: HideMode,
        reveal: f32,
        plate: Rect,
        hover: Rect,
    ) -> Self {
        let mut result = Self::default();
        if hide == HideMode::Disabled {
            return result;
        }
        if hide == HideMode::Automatic {
            // Source want_hidden()/near_edge(): full edge, not a broad strip
            // over other apps. The left coordinate has no trailing -1 offset.
            let edge = match position {
                Position::Bottom => Rect::from_min_max(
                    pos2(canvas.left(), (canvas.bottom() - 2.0).max(canvas.top())),
                    canvas.right_bottom(),
                ),
                Position::Right => Rect::from_min_max(
                    pos2((canvas.right() - 2.0).max(canvas.left()), canvas.top()),
                    canvas.right_bottom(),
                ),
                Position::Left => Rect::from_min_max(
                    canvas.left_top(),
                    pos2((canvas.left() + 1.0).min(canvas.right()), canvas.bottom()),
                ),
            };
            result.add_region(edge);
        }
        if reveal > 0.01 {
            result.add_region(plate);
            if reveal > 0.5 {
                result.add_region(hover);
            }
        }
        result
    }
}

fn dock_pointer(native: Option<egui::Pos2>, event: Option<egui::Pos2>) -> Option<egui::Pos2> {
    native
        .filter(|point| point.is_finite())
        .or_else(|| event.filter(|point| point.is_finite()))
}

fn focus_root_for_apps(ctx: &egui::Context) {
    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

#[derive(Clone)]
enum Entry {
    App {
        app: Application,
        pinned: bool,
        finder: bool,
    },
    Finder,
    Launchpad,
    Separator(&'static str),
    Downloads,
    Trash,
    Ghost(Application),
    Minimized(MinimizedWindow),
    LeavingMinimized(MinimizedWindow),
}

impl Entry {
    fn key(&self) -> String {
        match self {
            Self::App { app, .. } => format!("app:{}", app.id),
            Self::Ghost(app) => format!("ghost:{}", app.id),
            Self::Finder => "finder".into(),
            Self::Launchpad => "launchpad".into(),
            Self::Separator(name) => format!("separator:{name}"),
            Self::Downloads => "downloads".into(),
            Self::Trash => "trash".into(),
            Self::Minimized(window) | Self::LeavingMinimized(window) => {
                format!("minimized:{:?}", window.key)
            }
        }
    }

    fn app(&self) -> Option<&Application> {
        match self {
            Self::App { app, .. } | Self::Ghost(app) => Some(app),
            _ => None,
        }
    }

    fn label(&self) -> &str {
        match self {
            Self::App { finder: true, .. } | Self::Finder => "Finder",
            Self::App { app, .. } | Self::Ghost(app) => &app.name,
            Self::Launchpad => "应用程序",
            Self::Downloads => "下载",
            Self::Trash => "废纸篓",
            Self::Separator(_) => "",
            Self::Minimized(window) | Self::LeavingMinimized(window) => &window.title,
        }
    }
}

struct Ghost {
    app: Application,
    position: usize,
    started: Instant,
}

struct LeavingMinimized {
    window: MinimizedWindow,
    started: Instant,
}

struct Drag {
    id: String,
    original_pins: Vec<String>,
}

impl DockState {
    fn minimized_entries(
        &mut self,
        windows: Vec<MinimizedWindow>,
        into_app_icon: bool,
        reduced: bool,
    ) -> Vec<Entry> {
        self.reconcile_minimized(windows, into_app_icon, reduced, Instant::now())
    }

    fn reconcile_minimized(
        &mut self,
        windows: Vec<MinimizedWindow>,
        into_app_icon: bool,
        reduced: bool,
        now: Instant,
    ) -> Vec<Entry> {
        if into_app_icon {
            self.minimized_previous.clear();
            self.minimized_order.clear();
            self.minimized_appearing.clear();
            self.minimized_leaving.clear();
            return Vec::new();
        }
        for window in &windows {
            if !self.minimized_order.contains(&window.key) {
                self.minimized_order.push(window.key);
            }
            if !self
                .minimized_previous
                .iter()
                .any(|old| old.key == window.key)
            {
                self.minimized_appearing.insert(window.key, now);
            }
        }
        for old in &self.minimized_previous {
            if !windows.iter().any(|window| window.key == old.key)
                && !self
                    .minimized_leaving
                    .iter()
                    .any(|leaving| leaving.window.key == old.key)
            {
                self.minimized_leaving.push(LeavingMinimized {
                    window: old.clone(),
                    started: now,
                });
            }
        }
        self.minimized_previous = windows.clone();
        self.minimized_appearing.retain(|key, started| {
            !reduced
                && windows.iter().any(|window| window.key == *key)
                && now.saturating_duration_since(*started).as_millis() <= 330
        });
        self.minimized_leaving.retain(|leaving| {
            !reduced
                && !windows
                    .iter()
                    .any(|window| window.key == leaving.window.key)
                && now.saturating_duration_since(leaving.started).as_millis() <= 330
        });
        self.minimized_order.retain(|key| {
            windows.iter().any(|window| window.key == *key)
                || self
                    .minimized_leaving
                    .iter()
                    .any(|leaving| leaving.window.key == *key)
        });
        self.minimized_order
            .iter()
            .filter_map(|key| {
                windows
                    .iter()
                    .find(|window| window.key == *key)
                    .cloned()
                    .map(Entry::Minimized)
                    .or_else(|| {
                        self.minimized_leaving
                            .iter()
                            .find(|leaving| leaving.window.key == *key)
                            .map(|leaving| Entry::LeavingMinimized(leaving.window.clone()))
                    })
            })
            .collect()
    }
}

#[derive(Default)]
pub(super) struct DockState {
    initialized: bool,
    previous: Vec<Entry>,
    appearing: HashMap<String, Instant>,
    ghosts: Vec<Ghost>,
    centers: HashMap<String, f32>,
    running_order: Vec<String>,
    drag: Option<Drag>,
    trash_full: Option<bool>,
    trash_request: Option<Receiver<Option<bool>>>,
    last_trash: Option<Instant>,
    reveal: Option<f32>,
    position: Option<Position>,
    minimized_previous: Vec<MinimizedWindow>,
    minimized_order: Vec<WindowKey>,
    minimized_appearing: HashMap<WindowKey, Instant>,
    minimized_leaving: Vec<LeavingMinimized>,
}

fn is_finder(app: &Application) -> bool {
    app.id == catalog::FINDER_ID
}

/// Keep this selection in sync with Shell::icon: only bundled art already
/// includes macOS transparent margins and should occupy the full icon square.
fn uses_pack_icon(app: &Application) -> bool {
    let id = app.id.to_lowercase();
    [
        "wacos-finder",
        "terminal",
        "konsole",
        "control-center",
        "systemsettings",
        "calculator",
        "google-chrome",
        "firefox",
        "scale-browser",
        "editor",
        "wacos-settings",
    ]
    .iter()
    .any(|name| id.contains(name))
}

fn rect(bounds: dock_layout::Bounds) -> Rect {
    Rect::from_min_size(pos2(bounds.x, bounds.y), vec2(bounds.width, bounds.height))
}

/// Source icon_slot_rect / restore rectangle. Artwork padding and bounce do
/// not affect a window's destination, and a minimized target uses current size.
fn dock_tile(axis: DockAxis, geometry: &dock_layout::ItemGeometry, size: f32) -> Rect {
    rect(axis.bounds(dock_layout::Bounds {
        x: geometry.center_x - size / 2.0,
        y: geometry.baseline - size,
        width: size,
        height: size,
    }))
}

fn minimized_thumbnail(
    axis: DockAxis,
    geometry: &dock_layout::ItemGeometry,
    size: [u32; 2],
) -> Option<Rect> {
    if size.contains(&0) {
        return None;
    }
    let scale = (geometry.size * 0.92 / size[0] as f32).min(geometry.size * 0.92 / size[1] as f32);
    let center = axis.point(geometry.center_x, geometry.baseline - geometry.size / 2.0);
    // Original min_thumb_rect transforms its center only. The screenshot stays
    // upright and keeps its actual aspect ratio even in a vertical Dock.
    Some(Rect::from_center_size(
        pos2(center[0], center[1]),
        vec2(size[0] as f32 * scale, size[1] as f32 * scale),
    ))
}

fn downloads_uri() -> String {
    let path = gio::glib::user_special_dir(gio::glib::UserDirectory::Downloads)
        .unwrap_or_else(|| gio::glib::home_dir().join("Downloads"));
    gio::File::for_path(path).uri().to_string()
}

impl Shell {
    fn dock_entries(&mut self, preferences: DockPreferences) -> Vec<Entry> {
        let pins = self.settings.pins.as_deref().unwrap_or_default();
        let finder = pins
            .iter()
            .filter_map(|id| self.apps.iter().find(|app| &app.id == id))
            .find(|app| is_finder(app))
            .or_else(|| self.apps.iter().find(|app| is_finder(app)))
            .cloned();
        let finder_id = finder.as_ref().map(|app| app.id.clone());
        let finder_running = self.finder_is_open();
        let mut entries = Vec::new();
        if preferences.finder || finder_running {
            entries.push(if let Some(app) = finder {
                Entry::App {
                    app,
                    pinned: true,
                    finder: true,
                }
            } else {
                Entry::Finder
            });
        }
        if preferences.launchpad && preferences.geometry.theme != Theme::Leopard {
            entries.push(Entry::Launchpad);
        }
        let mut included = finder_id.into_iter().collect::<Vec<_>>();
        for id in pins {
            if !included.contains(id) {
                if let Some(app) = self.apps.iter().find(|app| &app.id == id) {
                    included.push(id.clone());
                    entries.push(Entry::App {
                        app: app.clone(),
                        pinned: true,
                        finder: false,
                    });
                }
            }
        }
        let running: Vec<_> = self
            .windows
            .windows
            .iter()
            .filter_map(|window| window.app_id.as_ref())
            .filter(|id| !included.contains(id) && self.apps.iter().any(|app| &app.id == *id))
            .cloned()
            .chain(
                self.settings_is_open()
                    .then(|| catalog::SETTINGS_ID.to_owned())
                    .filter(|id| !included.contains(id)),
            )
            .collect();
        self.dock_state
            .running_order
            .retain(|id| running.contains(id));
        for id in running {
            if !self.dock_state.running_order.contains(&id) {
                self.dock_state.running_order.push(id);
            }
        }
        if !self.dock_state.running_order.is_empty() {
            if preferences.separate_running
                && preferences.geometry.theme != Theme::Leopard
                && entries
                    .iter()
                    .any(|entry| matches!(entry, Entry::App { .. } | Entry::Finder))
            {
                entries.push(Entry::Separator("running"));
            }
            for id in &self.dock_state.running_order {
                if let Some(app) = self.apps.iter().find(|app| &app.id == id) {
                    entries.push(Entry::App {
                        app: app.clone(),
                        pinned: false,
                        finder: false,
                    });
                }
            }
        }
        if self.dock_state.initialized && self.dock_state.drag.is_none() {
            for entry in &entries {
                if let Entry::App { app, .. } = entry {
                    if !self
                        .dock_state
                        .previous
                        .iter()
                        .any(|old| old.app().is_some_and(|old| old.id == app.id))
                    {
                        self.dock_state
                            .appearing
                            .insert(app.id.clone(), Instant::now());
                    }
                }
            }
            for (position, old) in self.dock_state.previous.iter().enumerate() {
                if let Entry::App { app, .. } = old {
                    if !entries
                        .iter()
                        .any(|entry| entry.app().is_some_and(|current| current.id == app.id))
                        && !self
                            .dock_state
                            .ghosts
                            .iter()
                            .any(|ghost| ghost.app.id == app.id)
                    {
                        self.dock_state.ghosts.push(Ghost {
                            app: app.clone(),
                            position,
                            started: Instant::now(),
                        });
                    }
                }
            }
        }
        self.dock_state.previous = entries.clone();
        self.dock_state.initialized = true;
        self.dock_state
            .appearing
            .retain(|_, start| start.elapsed().as_millis() <= 330);
        self.dock_state
            .ghosts
            .retain(|ghost| ghost.started.elapsed().as_millis() <= 330);
        for ghost in &self.dock_state.ghosts {
            if !self.reduced {
                entries.insert(
                    ghost.position.min(entries.len()),
                    Entry::Ghost(ghost.app.clone()),
                );
            }
        }
        if preferences.separator || preferences.geometry.theme == Theme::Leopard {
            entries.push(Entry::Separator("files"));
        }
        if preferences.geometry.theme == Theme::Leopard {
            entries.push(Entry::Launchpad);
        }
        if preferences.downloads {
            entries.push(Entry::Downloads);
        }
        // Source build_items: user folders follow Downloads; minimized windows
        // retain their original order immediately before Trash. The provider
        // owns actual minimized state and supplies no placeholder captures.
        let minimized = self.window_effects.minimized_windows();
        entries.extend(self.dock_state.minimized_entries(
            minimized,
            self.settings.enabled("dock_minimizar_no_icone", false),
            self.reduced,
        ));
        entries.push(Entry::Trash);
        entries
    }

    fn poll_trash(&mut self, ctx: &egui::Context) {
        if let Some(receiver) = &self.dock_state.trash_request {
            match receiver.try_recv() {
                Ok(full) => {
                    self.dock_state.trash_full = full;
                    self.dock_state.trash_request = None;
                    self.dock_state.last_trash = Some(Instant::now());
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.dock_state.trash_request = None;
                    self.dock_state.last_trash = Some(Instant::now());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.dock_state.trash_request.is_none()
            && self
                .dock_state
                .last_trash
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(5))
        {
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let full = gio::File::for_uri("trash:///")
                    .query_info(
                        "trash::item-count",
                        gio::FileQueryInfoFlags::NONE,
                        gio::Cancellable::NONE,
                    )
                    .ok()
                    .filter(|info| info.has_attribute("trash::item-count"))
                    .map(|info| info.attribute_uint32("trash::item-count") > 0);
                let _ = sender.send(full);
            });
            self.dock_state.trash_request = Some(receiver);
        }
        if self.dock_state.trash_request.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    pub(super) fn dock_view(
        &mut self,
        ui: &mut egui::Ui,
        canvas: Rect,
        dt: f32,
        native_pointer: Option<egui::Pos2>,
    ) -> DockInput {
        let preferences = DockPreferences::read(&self.settings);
        if preferences.hide == HideMode::Disabled {
            self.window_effects.set_dock_targets(DockTargets {
                apps: HashMap::new(),
                minimized: HashMap::new(),
                fallback: None,
            });
            self.dock_state.minimized_previous.clear();
            self.dock_state.minimized_order.clear();
            self.dock_state.minimized_appearing.clear();
            self.dock_state.minimized_leaving.clear();
            if let Some(drag) = self.dock_state.drag.take() {
                self.settings.pins = Some(drag.original_pins);
            }
            self.dock_state.reveal = Some(0.0);
            return DockInput::default();
        }
        let axis = DockAxis {
            position: preferences.position,
            canvas: dock_layout::Bounds {
                x: canvas.left(),
                y: canvas.top(),
                width: canvas.width(),
                height: canvas.height(),
            },
            top_reserved: 30.0,
        };
        if self.dock_state.position != Some(preferences.position) {
            self.dock_state.centers.clear();
            self.dock_state.position = Some(preferences.position);
            self.last_mouse = -1.0;
        }
        self.poll_trash(ui.ctx());
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            if let Some(drag) = self.dock_state.drag.take() {
                self.settings.pins = Some(drag.original_pins);
            }
        }
        let entries = self.dock_entries(preferences);
        self.dock_state
            .centers
            .retain(|key, _| entries.iter().any(|entry| entry.key() == *key));
        let dragging = self.dock_state.drag.is_some();
        let items: Vec<_> = entries
            .iter()
            .map(|entry| {
                let kind = match entry {
                    Entry::App { .. } | Entry::Finder => ItemKind::App,
                    Entry::Ghost(_) => ItemKind::Ghost,
                    Entry::Minimized(_) | Entry::LeavingMinimized(_) => ItemKind::Minimized,
                    Entry::Separator(_) => ItemKind::Separator,
                    _ => ItemKind::Fixed,
                };
                let factor = if self.reduced {
                    1.0
                } else {
                    match entry {
                        Entry::App { app, .. } => {
                            self.dock_state.appearing.get(&app.id).map_or(1.0, |start| {
                                dock_layout::slot_factor(
                                    start.elapsed().as_secs_f64() * 1000.0,
                                    false,
                                )
                            })
                        }
                        Entry::Ghost(app) => self
                            .dock_state
                            .ghosts
                            .iter()
                            .find(|ghost| ghost.app.id == app.id)
                            .map_or(0.0, |ghost| {
                                dock_layout::slot_factor(
                                    ghost.started.elapsed().as_secs_f64() * 1000.0,
                                    true,
                                )
                            }),
                        Entry::Minimized(window) => self
                            .dock_state
                            .minimized_appearing
                            .get(&window.key)
                            .map_or(1.0, |start| {
                                dock_layout::slot_factor(
                                    start.elapsed().as_secs_f64() * 1000.0,
                                    false,
                                )
                            }),
                        Entry::LeavingMinimized(window) => self
                            .dock_state
                            .minimized_leaving
                            .iter()
                            .find(|leaving| leaving.window.key == window.key)
                            .map_or(0.0, |leaving| {
                                dock_layout::slot_factor(
                                    leaving.started.elapsed().as_secs_f64() * 1000.0,
                                    true,
                                )
                            }),
                        _ => 1.0,
                    }
                };
                DockItem {
                    kind,
                    factor,
                    previous_center: self.dock_state.centers.get(&entry.key()).copied(),
                }
            })
            .collect();
        if !self.reduced
            && (!self.dock_state.appearing.is_empty()
                || !self.dock_state.ghosts.is_empty()
                || !self.dock_state.minimized_appearing.is_empty()
                || !self.dock_state.minimized_leaving.is_empty())
        {
            ui.ctx().request_repaint();
        }
        // XQueryPointer supplies geometry outside our shaped native window.
        // Never inject it into egui's pointer/button stream: all clicks, presses
        // and drags below still come from real native events.
        let pointer = dock_pointer(native_pointer, ui.input(|input| input.pointer.hover_pos()));
        let pointer_local = pointer.map(|p| axis.local([p.x, p.y]));
        let base = dock_layout::layout(axis.length(), axis.bottom(), &items, preferences.geometry);
        let previous_reveal = self.dock_state.reveal.unwrap_or(1.0);
        let pressed = dragging
            || ui.input(|input| {
                input.pointer.primary_down()
                    && input
                        .pointer
                        .press_origin()
                        .is_some_and(|p| rect(axis.bounds(base.plate)).contains(p))
            });
        let hidden = preferences.hide == HideMode::Automatic
            && !pressed
            && !axis.near_edge(
                pointer.map(|p| [p.x, p.y]),
                previous_reveal,
                base.plate.height,
            );
        let reveal = if self.reduced {
            if hidden {
                0.0
            } else {
                1.0
            }
        } else {
            motion::dock_reveal_step(previous_reveal, hidden, dt)
        };
        self.dock_state.reveal = Some(reveal);
        if reveal != if hidden { 0.0 } else { 1.0 } {
            ui.ctx().request_repaint();
        }
        if preferences.hide == HideMode::Automatic && preferences.hidden_bar && reveal <= 0.98 {
            let bar = rect(axis.hidden_bar());
            ui.painter().rect_filled(
                bar,
                2.5,
                Color32::from_rgba_unmultiplied(219, 219, 224, (140.0 * (1.0 - reveal)) as u8),
            );
            ui.painter().rect_stroke(
                bar,
                2.5,
                Stroke::new(
                    0.5,
                    Color32::from_black_alpha((31.0 * (1.0 - reveal)) as u8),
                ),
                egui::StrokeKind::Inside,
            );
        }
        let current = dock_layout::layout(
            axis.length(),
            axis.bottom(),
            &items,
            dock_layout::DockOptions {
                magnify: self.magnify,
                mag_amount: self.mag_amount,
                last_pointer_x: Some(self.last_mouse),
                dragging,
                reveal,
                ..preferences.geometry
            },
        );
        let head = if self.magnify {
            preferences.geometry.large - base.tile
        } else {
            0.0
        };
        let hover_rect = rect(axis.bounds(dock_layout::Bounds {
            x: current.plate.x - base.tile,
            y: current.plate.y - head,
            width: current.plate.width + base.tile * 2.0,
            height: axis.bottom() - current.plate.y + head,
        }));
        let hover = reveal > 0.5
            && pointer_local.is_some_and(|[x, y]| {
                x >= current.plate.x - base.tile
                    && x < current.plate.x + current.plate.width + base.tile
                    && y >= current.plate.y - head
                    && y < axis.bottom()
            });
        if let Some([x, _]) = pointer_local.filter(|_| hover) {
            self.last_mouse = x;
        }
        let active = hover && self.magnify && !dragging;
        self.mag_amount = if self.reduced {
            f32::from(active)
        } else {
            motion::dock_magnification_step(self.mag_amount, active, dt)
        };
        if (self.mag_amount - f32::from(active)).abs() > 0.001 {
            ui.ctx().request_repaint();
        }
        let layout = dock_layout::layout(
            axis.length(),
            axis.bottom(),
            &items,
            dock_layout::DockOptions {
                magnify: self.magnify,
                mag_amount: self.mag_amount,
                pointer_x: pointer_local.filter(|_| hover).map(|p| p[0]),
                last_pointer_x: Some(self.last_mouse),
                dragging,
                reveal,
                ..preferences.geometry
            },
        );
        // Publish even when auto-hidden: geometry still has a real screen
        // position. No monitor origin is guessed if native conversion fails.
        // Targets use source tiles, never transparent artwork or bounce offsets.
        let mut targets = DockTargets {
            apps: HashMap::new(),
            minimized: HashMap::new(),
            fallback: None,
        };
        for (index, (entry, geometry)) in entries.iter().zip(&layout.items).enumerate() {
            let target = dock_tile(axis, geometry, layout.tile);
            match entry {
                Entry::App { app, .. } => {
                    if let Some(target) = physical_rect(ui.ctx(), target) {
                        targets.apps.insert(app.id.clone(), target);
                    }
                }
                Entry::Finder => {
                    if let Some(target) = physical_rect(ui.ctx(), target) {
                        targets.apps.insert(catalog::FINDER_ID.to_owned(), target);
                    }
                }
                Entry::Minimized(window) => {
                    if let Some(target) =
                        physical_rect(ui.ctx(), dock_tile(axis, geometry, geometry.size))
                    {
                        targets.minimized.insert(window.key, target);
                    }
                }
                Entry::Trash => {
                    let fallback = rect(axis.bounds(dock_layout::Bounds {
                        x: geometry.center_x
                            - base.items[index].slot_width / 2.0
                            - layout.tile / 2.0,
                        y: geometry.baseline - layout.tile,
                        width: layout.tile,
                        height: layout.tile,
                    }));
                    targets.fallback = physical_rect(ui.ctx(), fallback);
                }
                _ => {}
            }
        }
        self.window_effects.set_dock_targets(targets);
        let plate = rect(axis.bounds(layout.plate));
        let mut dock_input = DockInput::surface_regions(
            canvas,
            preferences.position,
            preferences.hide,
            reveal,
            plate,
            hover_rect,
        );
        if preferences.geometry.theme == Theme::Leopard {
            paint_leopard_shelf(ui, &layout, axis);
        } else {
            self.material(
                ui,
                plate,
                canvas,
                GlassStyle {
                    radius: layout.radius,
                    tint: preferences.tint(
                        self.settings.dark,
                        dock_layout::accent(
                            self.settings.value("destaque", "azul"),
                            self.settings.dark,
                        ),
                    ),
                    refraction: if matches!(layout.theme, Theme::Tahoe | Theme::GoldenGate) {
                        0.6
                    } else {
                        0.0
                    },
                    ..Default::default()
                },
                Material::Clear,
            );
        }
        if reveal <= 0.01 {
            return dock_input;
        }
        // Register the plate before its children so icon menus win hit testing.
        let plate_response = ui.interact(plate, egui::Id::new("dock-options"), Sense::click());
        if let Some(popup) = plate_response.context_menu(|ui| {
            ui.checkbox(&mut self.magnify, "启用放大");
            ui.checkbox(&mut self.reduced, "减少动态效果");
        }) {
            dock_input.add_region(popup.response.rect);
        }
        let mut popup_responses = vec![plate_response];
        let mut tooltip = None;
        for (index, (entry, geometry)) in entries.iter().zip(&layout.items).enumerate() {
            self.dock_state
                .centers
                .insert(entry.key(), geometry.center_x);
            if let Some(line) = layout.separator(index) {
                if layout.theme == Theme::Leopard {
                    paint_leopard_separator(ui, &layout, geometry.center_x, axis);
                    continue;
                }
                let line = rect(axis.bounds(line));
                let color = if self.settings.dark {
                    Color32::from_white_alpha(56)
                } else {
                    Color32::from_black_alpha(46)
                };
                ui.painter().line_segment(
                    [
                        line.left_top(),
                        if preferences.position == Position::Bottom {
                            line.left_bottom()
                        } else {
                            line.right_top()
                        },
                    ],
                    Stroke::new(1.0, color),
                );
                continue;
            }
            // The original reserves entering/leaving slots but hides their
            // thumbnails until settled, avoiding a duplicate of the Genie layer.
            if matches!(entry, Entry::LeavingMinimized(_)) {
                continue;
            }
            if let Entry::Minimized(window) = entry {
                if items[index].factor < 0.999 || self.window_effects.is_animating(window.key) {
                    continue;
                }
                self.paint_minimized_entry(ui, window, geometry, axis);
                let tile = dock_tile(axis, geometry, geometry.size);
                dock_input.add_region(tile);
                let response = ui.interact(
                    tile,
                    egui::Id::new(("dock-minimized", window.key)),
                    Sense::click(),
                );
                if response.clicked() {
                    dock_input.activates_window |= self
                        .window_effects
                        .restore(window.key, physical_rect(ui.ctx(), tile));
                }
                if preferences.labels && reveal > 0.9 && response.hovered() && !dragging {
                    tooltip = Some((window.title.clone(), geometry));
                }
                continue;
            }
            let app = entry.app();
            let is_dragged = app.is_some_and(|app| {
                self.dock_state
                    .drag
                    .as_ref()
                    .is_some_and(|drag| drag.id == app.id)
            });
            let mut bounce = 0.0;
            if let Some(app) = app {
                if let Some((id, started)) = &self.bounce {
                    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                    if id == &app.id
                        && preferences.launch_bounce
                        && elapsed < 8000.0
                        && self.windows.for_app(id).next().is_none()
                    {
                        bounce = motion::dock_bounce(
                            elapsed,
                            layout.tile,
                            motion::Bounce::Launch,
                            self.reduced,
                        );
                        if !self.reduced {
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
            let pack = app.is_none_or(uses_pack_icon);
            let icon = rect(axis.bounds(geometry.art_bounds(pack, bounce)));
            if !is_dragged && geometry.draw_size >= 1.0 {
                self.paint_dock_entry(ui, entry, icon, 1.0);
                if layout.theme == Theme::Leopard {
                    if let Some(uri) = self.dock_entry_uri(entry) {
                        paint_leopard_reflection(
                            ui,
                            &uri,
                            geometry.art_bounds(pack, bounce),
                            geometry.baseline + bounce,
                            &layout,
                            axis,
                        );
                    }
                }
            }
            let windows = app
                .map(|app| self.windows.for_app(&app.id).cloned().collect::<Vec<_>>())
                .unwrap_or_default();
            // shell/dock.rs:2254: Finder is always running, even with no
            // document window. Visibility when unpinned still follows windows.
            let running = matches!(entry, Entry::App { finder: true, .. } | Entry::Finder)
                || !windows.is_empty()
                || (app.is_some_and(|app| app.id == catalog::SETTINGS_ID)
                    && self.settings_is_open());
            if running && preferences.indicators {
                if let Some(dot) = layout.indicator(index, preferences.large_indicator) {
                    let color = match (layout.theme, self.settings.dark) {
                        (Theme::Tahoe | Theme::GoldenGate, true) => Color32::from_white_alpha(217),
                        (Theme::Tahoe | Theme::GoldenGate, false) => {
                            Color32::from_rgba_unmultiplied(13, 18, 51, 217)
                        }
                        (_, true) => Color32::from_white_alpha(140),
                        (_, false) => Color32::from_black_alpha(128),
                    };
                    if layout.theme == Theme::Leopard {
                        paint_leopard_indicator(ui, &layout, geometry.center_x, axis);
                    } else if preferences.indicator_bar {
                        let bar = rect(axis.bounds(dock_layout::Bounds {
                            x: dot.x - dot.bar_half_width,
                            y: dot.y - dot.radius * 0.8,
                            width: dot.bar_half_width * 2.0,
                            height: dot.radius * 1.6,
                        }));
                        ui.painter().rect_filled(bar, dot.radius * 0.8, color);
                    } else {
                        let [x, y] = axis.point(dot.x, dot.y);
                        ui.painter().circle_filled(pos2(x, y), dot.radius, color);
                    }
                }
            }
            if matches!(entry, Entry::Ghost(_)) {
                continue;
            }
            let hit = rect(axis.bounds(dock_layout::Bounds {
                x: geometry.center_x - geometry.size.max(layout.tile) / 2.0,
                y: layout.plate.y - head,
                width: geometry.size.max(layout.tile),
                height: axis.bottom() - layout.plate.y + head,
            }));
            dock_input.add_region(hit);
            let can_drag = matches!(
                entry,
                Entry::App {
                    pinned: true,
                    finder: false,
                    ..
                }
            );
            let response = ui.interact(
                hit,
                egui::Id::new(("dock-item", entry.key())),
                if can_drag {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                },
            );
            if response.drag_started() && can_drag {
                self.dock_state.drag = app.map(|app| Drag {
                    id: app.id.clone(),
                    original_pins: self.settings.pins.clone().unwrap_or_default(),
                });
            }
            if response.is_pointer_button_down_on() && !dragging {
                ui.painter().rect_filled(
                    icon,
                    geometry.draw_size * 0.22,
                    Color32::from_black_alpha(89),
                );
            }
            if response.clicked() {
                match entry {
                    Entry::App { app, .. } => {
                        dock_input.activates_window = true;
                        if !self.window_effects.restore_app(&app.id) {
                            self.launch(&app.id);
                        }
                    }
                    Entry::Launchpad => {
                        dock_input.activates_window = true;
                        self.toggle(Panel::Apps);
                        focus_root_for_apps(ui.ctx());
                    }
                    Entry::Finder => {
                        dock_input.activates_window = true;
                        if !self.window_effects.restore_app(catalog::FINDER_ID) {
                            self.open_dock_location(
                                &gio::File::for_path(gio::glib::home_dir()).uri(),
                            )
                        }
                    }
                    Entry::Downloads => {
                        dock_input.activates_window = true;
                        self.open_dock_location(&downloads_uri());
                    }
                    Entry::Trash => {
                        dock_input.activates_window = true;
                        self.open_dock_location("trash:///");
                    }
                    _ => {}
                }
            }
            if let Some(popup) = response.context_menu(|ui| {
                if let Entry::App {
                    app,
                    pinned,
                    finder,
                } = entry
                {
                    for window in &windows {
                        if ui.button(&window.title).clicked() {
                            dock_input.activates_window = true;
                            self.window_action = Some(window_manager::request_action(
                                WindowAction::Activate(window.id),
                            ));
                            ui.close();
                        }
                        if ui
                            .small_button(format!("最小化 {}", short_name(&window.title, 24)))
                            .clicked()
                        {
                            // The selected WM operation owns its resulting
                            // focus. Restoring the old target here could undo
                            // the requested minimization.
                            dock_input.activates_window = true;
                            self.window_action = Some(window_manager::request_action(
                                WindowAction::Minimize(window.id),
                            ));
                            ui.close();
                        }
                    }
                    if !windows.is_empty() {
                        ui.separator();
                    }
                    if ui.button("打开新窗口").clicked() {
                        if app.id == catalog::FINDER_ID {
                            dock_input.activates_window = true;
                            self.open_finder(None, true);
                        } else if app.id == catalog::SETTINGS_ID {
                            dock_input.activates_window = true;
                            self.launch(&app.id);
                        } else {
                            match app.launch() {
                                Ok(()) => dock_input.activates_window = true,
                                Err(error) => self.status = error,
                            }
                        }
                        ui.close();
                    }
                    if !finder
                        && ui
                            .button(if *pinned {
                                "从 Dock 移除"
                            } else {
                                "固定到 Dock"
                            })
                            .clicked()
                    {
                        let pins = self.settings.pins.get_or_insert_with(Vec::new);
                        if *pinned {
                            pins.retain(|id| id != &app.id);
                        } else if !pins.contains(&app.id) {
                            pins.push(app.id.clone());
                        }
                        self.save();
                        ui.close();
                    }
                } else if matches!(entry, Entry::Downloads | Entry::Trash | Entry::Finder) {
                    if ui.button("在文件管理器中打开").clicked() {
                        dock_input.activates_window = true;
                        let uri = match entry {
                            Entry::Downloads => downloads_uri(),
                            Entry::Trash => "trash:///".into(),
                            _ => gio::File::for_path(gio::glib::home_dir()).uri().to_string(),
                        };
                        self.open_dock_location(&uri);
                        ui.close();
                    }
                } else if matches!(entry, Entry::Launchpad) && ui.button("显示应用程序").clicked()
                {
                    dock_input.activates_window = true;
                    self.toggle(Panel::Apps);
                    focus_root_for_apps(ui.ctx());
                    ui.close();
                }
            }) {
                dock_input.add_region(popup.response.rect);
            }
            popup_responses.push(response.clone());
            if preferences.labels
                && reveal > 0.9
                && response.hovered()
                && self.dock_state.drag.is_none()
            {
                tooltip = Some((entry.label().to_owned(), geometry));
            }
        }
        if let Some((name, geometry)) = tooltip {
            let width = ui
                .painter()
                .layout_no_wrap(name.clone(), FontId::proportional(12.0), Color32::WHITE)
                .size()
                .x
                + 22.0;
            let tooltip = dock_tooltip(
                axis,
                geometry,
                width.min(if preferences.position == Position::Bottom {
                    f32::MAX
                } else {
                    250.0
                }),
            );
            self.glass(ui, tooltip, canvas, 6.0, 1.0);
            text(
                ui,
                tooltip.center(),
                Align2::CENTER_CENTER,
                &name,
                12.0,
                1.0,
            );
        }
        self.update_dock_drag(ui, axis, &entries, &layout);
        // Query after all menu closures ran: a later action may have closed a
        // popup that an earlier item still saw as open in this frame.
        dock_input.popup_open = popup_responses
            .iter()
            .any(egui::Response::context_menu_opened);
        dock_input
    }

    fn open_dock_location(&mut self, uri: &str) {
        self.open_finder(Some(uri), false);
    }

    fn paint_dock_entry(&mut self, ui: &egui::Ui, entry: &Entry, icon: Rect, opacity: f32) {
        if let Some(app) = entry.app() {
            self.icon(ui, app, icon, opacity);
            return;
        }
        if let Some(uri) = self.dock_entry_uri(entry) {
            egui::Image::from_uri(uri)
                .texture_options(
                    egui::TextureOptions::LINEAR
                        .with_mipmap_mode(Some(egui::TextureFilter::Nearest)),
                )
                .tint(Color32::WHITE.gamma_multiply(opacity))
                .paint_at(ui, icon);
        }
    }

    fn paint_minimized_entry(
        &mut self,
        ui: &egui::Ui,
        window: &MinimizedWindow,
        geometry: &dock_layout::ItemGeometry,
        axis: DockAxis,
    ) {
        let Some(thumbnail) = minimized_thumbnail(axis, geometry, window.size) else {
            return;
        };
        ui.painter().image(
            window.texture.id(),
            thumbnail,
            Rect::from_min_max(egui::Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let Some(app) = self
            .apps
            .iter()
            .find(|app| app.id == window.app_id)
            .cloned()
        else {
            return;
        };
        // Source: .40 of the current tile, .78 inside the thumbnail's corner
        // and .22 outside. Bundled art retains its own transparent margins.
        let size = geometry.size * 0.40;
        let badge = Rect::from_min_max(
            thumbnail.max - vec2(size * 0.78, size * 0.78),
            thumbnail.max + vec2(size * 0.22, size * 0.22),
        );
        if is_finder(&app) {
            paint_minimized_finder_badge(ui, badge);
            // Source shell/ui.rs::draw_folder uses Segoe's E8B7 folder here.
            // The matching repository SVG preserves the symbol's meaning;
            // its outline does not claim font-pixel parity.
            let glyph_size = (size * 0.40).round();
            self.symbol(
                ui,
                "folder",
                Rect::from_center_size(
                    badge.min + vec2(size * 0.5, size * 0.555),
                    vec2(glyph_size, glyph_size),
                ),
                rgba(0.05, 0.42, 0.72, 0.9),
            );
            return;
        }
        let art = size
            * match (geometry.theme == Theme::Leopard, uses_pack_icon(&app)) {
                (true, true) => 1.25,
                (false, false) => 0.8,
                _ => 1.0,
            };
        self.icon(
            ui,
            &app,
            Rect::from_center_size(badge.center(), vec2(art, art)),
            1.0,
        );
    }

    fn dock_entry_uri(&self, entry: &Entry) -> Option<String> {
        if let Some(app) = entry.app() {
            return self.icons.get(&app.id).cloned().flatten();
        }
        let name = match entry {
            Entry::Finder => "Finder",
            Entry::Launchpad => "Launchpad",
            Entry::Downloads => "folder downloads",
            Entry::Trash if self.dock_state.trash_full == Some(true) => "trashfull@2x",
            Entry::Trash => "trashempty@2x",
            _ => return None,
        };
        let theme = self.settings.theme();
        let directories: &[&str] = match theme {
            Theme::Leopard => &["leopard", "extra", "sequoia"],
            Theme::GoldenGate => &["extra", "goldengate", "tahoe", "sequoia"],
            Theme::Tahoe => &["extra", "tahoe", "sequoia"],
            Theme::Sequoia => &["extra", "sequoia"],
        };
        directories
            .iter()
            .map(|dir| asset(&format!("icones/{dir}/{name}.png")))
            .find(|path| path.is_file())
            .map(|path| format!("file://{}", path.display()))
    }

    fn update_dock_drag(
        &mut self,
        ui: &mut egui::Ui,
        axis: DockAxis,
        entries: &[Entry],
        layout: &dock_layout::DockLayout,
    ) {
        let Some(id) = self.dock_state.drag.as_ref().map(|drag| drag.id.clone()) else {
            return;
        };
        let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) else {
            return;
        };
        let local = axis.local([pointer.x, pointer.y]);
        let outside = local[1] < layout.plate.y - layout.tile * 1.2;
        let held = ui.input(|input| input.pointer.primary_down());
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if !outside {
            let before =
                entries
                    .iter()
                    .zip(&layout.items)
                    .find_map(|(entry, geometry)| match entry {
                        Entry::App {
                            app,
                            pinned: true,
                            finder: false,
                        } if app.id != id && local[0] < geometry.center_x => Some(app.id.clone()),
                        _ => None,
                    });
            if let Some(pins) = &mut self.settings.pins {
                reorder_pin(pins, &id, before.as_deref());
            }
        }
        if let Some(entry) = entries
            .iter()
            .find(|entry| entry.app().is_some_and(|app| app.id == id))
        {
            let size = layout.tile
                * match (
                    layout.theme == Theme::Leopard,
                    entry.app().is_some_and(uses_pack_icon),
                ) {
                    (true, true) => 1.25,
                    (true, false) | (false, true) => 1.0,
                    (false, false) => 0.8,
                };
            let icon = Rect::from_center_size(pointer, vec2(size, size));
            self.paint_dock_entry(ui, entry, icon, if outside { 0.5 } else { 1.0 });
            if outside {
                text(
                    ui,
                    icon.center_top() - vec2(0.0, 20.0),
                    Align2::CENTER_CENTER,
                    "移出 Dock",
                    12.0,
                    1.0,
                );
            }
        }
        if !held {
            if outside {
                if let Some(pins) = &mut self.settings.pins {
                    pins.retain(|pin| pin != &id);
                }
            }
            let original = self.dock_state.drag.take().unwrap().original_pins;
            if self.settings.pins.as_deref() != Some(original.as_slice()) {
                self.save();
            }
        }
        ui.ctx().request_repaint();
    }
}

/// shell/ui.rs::draw_folder, used specifically for minimized Finder windows.
/// Its folder body and front gradient are independent of the application's
/// normal Finder-face icon and of the selected Dock theme.
fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color32 {
    let [r, g, b, a] = [r, g, b, a].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn paint_minimized_finder_badge(ui: &egui::Ui, badge: Rect) {
    let size = badge.width();
    let area = |left: f32, top: f32, right: f32, bottom: f32| {
        Rect::from_min_max(
            badge.min + vec2(left, top) * size,
            badge.min + vec2(right, bottom) * size,
        )
    };
    let back = rgba(0.06, 0.49, 0.78, 1.0);
    ui.painter()
        .rect_filled(area(0.03, 0.08, 0.38, 0.20), size * 0.035, back);
    ui.painter()
        .rect_filled(area(0.03, 0.13, 0.97, 0.90), size * 0.06, back);
    let front = area(0.03, 0.19, 0.97, 0.90);
    let radius = size * 0.06;
    let color_at = |y: f32| {
        let t = ((y - front.top()) / front.height()).clamp(0.0, 1.0);
        rgba(0.32 - 0.18 * t, 0.78 - 0.15 * t, 0.98 - 0.11 * t, 1.0)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(front.center(), color_at(front.center().y));
    for (center, start_angle) in [
        (front.right_top() + vec2(-radius, radius), -90.0_f32),
        (front.right_bottom() - vec2(radius, radius), 0.0),
        (front.left_bottom() + vec2(radius, -radius), 90.0),
        (front.left_top() + vec2(radius, radius), 180.0),
    ] {
        for step in 0..=6 {
            let angle = (start_angle + step as f32 * 15.0).to_radians();
            let point = center + vec2(angle.cos(), angle.sin()) * radius;
            mesh.colored_vertex(point, color_at(point.y));
        }
    }
    let count = mesh.vertices.len() as u32 - 1;
    for index in 0..count {
        mesh.add_triangle(0, index + 1, (index + 1) % count + 1);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().line_segment(
        [
            pos2(front.left() + radius, front.top() + 0.6),
            pos2(front.right() - radius, front.top() + 0.6),
        ],
        Stroke::new(1.0, rgba(1.0, 1.0, 1.0, 0.28)),
    );
}

fn dock_tooltip(axis: DockAxis, item: &dock_layout::ItemGeometry, width: f32) -> Rect {
    if axis.position == Position::Bottom {
        let [x, y] = axis.point(item.center_x, item.baseline - item.size - 14.0 - 13.0);
        Rect::from_center_size(pos2(x, y), vec2(width, 26.0))
    } else {
        let [x, y] = axis.point(item.center_x, item.baseline - item.size - 7.5);
        let left = if axis.position == Position::Left {
            x + 6.5
        } else {
            x - 6.5 - width
        };
        Rect::from_min_size(pos2(left, y - 13.0), vec2(width, 26.0))
    }
}

fn colored_quad(ui: &egui::Ui, axis: DockAxis, points: [[f32; 2]; 4], colors: [Color32; 4]) {
    let mut mesh = egui::Mesh::default();
    for (point, color) in points.into_iter().zip(colors) {
        let [x, y] = axis.point(point[0], point[1]);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: pos2(x, y),
            uv: egui::epaint::WHITE_UV,
            color,
        });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Actual source perspective shelf, four-stop translucent top, bright front
/// lip and darker front face. Leopard never uses a rounded Tahoe plate.
fn paint_leopard_shelf(ui: &egui::Ui, layout: &dock_layout::DockLayout, axis: DockAxis) {
    let shelf = layout.leopard_shelf();
    let bg = layout.plate;
    let colors = [
        [1.0, 1.0, 1.0, 0.36],
        [0.96, 0.96, 0.98, 0.24],
        [0.92, 0.92, 0.95, 0.20],
        [0.95, 0.95, 0.97, 0.30],
    ];
    let stops = [0.0, 0.08, 0.45, 1.0];
    let color = |c: [f32; 4]| {
        Color32::from_rgba_unmultiplied(
            (c[0] * 255.0) as u8,
            (c[1] * 255.0) as u8,
            (c[2] * 255.0) as u8,
            (c[3] * 255.0) as u8,
        )
    };
    for i in 0..3 {
        let a = stops[i];
        let b = stops[i + 1];
        let y0 = shelf.back + (shelf.front - shelf.back) * a;
        let y1 = shelf.back + (shelf.front - shelf.back) * b;
        colored_quad(
            ui,
            axis,
            [
                [bg.x + shelf.inset * (1.0 - a), y0],
                [bg.x + bg.width - shelf.inset * (1.0 - a), y0],
                [bg.x + bg.width - shelf.inset * (1.0 - b), y1],
                [bg.x + shelf.inset * (1.0 - b), y1],
            ],
            [
                color(colors[i]),
                color(colors[i]),
                color(colors[i + 1]),
                color(colors[i + 1]),
            ],
        );
    }
    let px = 1.0 / ui.ctx().pixels_per_point();
    colored_quad(
        ui,
        axis,
        [
            [bg.x, shelf.front + px],
            [bg.x + bg.width, shelf.front + px],
            [bg.x + bg.width, bg.y + bg.height],
            [bg.x, bg.y + bg.height],
        ],
        [
            color([0.86, 0.86, 0.88, 0.80]),
            color([0.86, 0.86, 0.88, 0.80]),
            color([0.62, 0.62, 0.65, 0.80]),
            color([0.62, 0.62, 0.65, 0.80]),
        ],
    );
    for (a, b, alpha) in [
        ([bg.x, shelf.front], [bg.x + bg.width, shelf.front], 0.92),
        (
            [bg.x + shelf.inset, shelf.back],
            [bg.x + bg.width - shelf.inset, shelf.back],
            0.70,
        ),
        ([bg.x + shelf.inset, shelf.back], [bg.x, shelf.front], 0.35),
        (
            [bg.x + bg.width - shelf.inset, shelf.back],
            [bg.x + bg.width, shelf.front],
            0.35,
        ),
    ] {
        let a = axis.point(a[0], a[1]);
        let b = axis.point(b[0], b[1]);
        ui.painter().line_segment(
            [pos2(a[0], a[1]), pos2(b[0], b[1])],
            Stroke::new(px, Color32::from_white_alpha((alpha * 255.0) as u8)),
        );
    }
}

fn paint_leopard_separator(
    ui: &egui::Ui,
    layout: &dock_layout::DockLayout,
    cx: f32,
    axis: DockAxis,
) {
    let s = layout.leopard_shelf();
    let bg = layout.plate;
    let t = if bg.width > 0.0 {
        (cx - bg.x) / bg.width
    } else {
        0.5
    };
    let bx = cx + (bg.x + s.inset + t * (bg.width - 2.0 * s.inset) - cx) * 0.35;
    for i in 0..7 {
        let a = (i as f32 + 0.15) / 7.0;
        let b = (i as f32 + 0.62) / 7.0;
        let ya = s.back + (s.front - s.back) * a;
        let yb = s.back + (s.front - s.back) * b;
        let xa = bx + (cx - bx) * a;
        let xb = bx + (cx - bx) * b;
        let ha = layout.tile * (0.10 + 0.09 * a);
        let hb = layout.tile * (0.10 + 0.09 * b);
        let color =
            Color32::from_rgba_unmultiplied(219, 219, 224, ((0.28 + 0.22 * a) * 255.0) as u8);
        colored_quad(
            ui,
            axis,
            [[xa - ha, ya], [xa + ha, ya], [xb + hb, yb], [xb - hb, yb]],
            [color; 4],
        );
    }
}

fn paint_leopard_indicator(
    ui: &egui::Ui,
    layout: &dock_layout::DockLayout,
    cx: f32,
    axis: DockAxis,
) {
    let [x, y] = axis.point(
        cx,
        layout.plate.y + layout.plate.height - layout.tile * 0.13,
    );
    let rx = (layout.tile * 0.14).max(3.0);
    let ry = (layout.tile * 0.06).max(1.5);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(pos2(x, y), Color32::WHITE);
    for (radius, color) in [
        (0.32, Color32::from_rgba_unmultiplied(184, 222, 255, 242)),
        (1.0, Color32::TRANSPARENT),
    ] {
        for i in 0..=32 {
            let a = i as f32 * std::f32::consts::TAU / 32.0;
            mesh.colored_vertex(
                pos2(x + rx * radius * a.cos(), y + ry * radius * a.sin()),
                color,
            );
        }
    }
    for i in 0..32u32 {
        mesh.indices.extend_from_slice(&[
            0,
            i + 1,
            i + 2,
            i + 1,
            i + 34,
            i + 35,
            i + 1,
            i + 35,
            i + 2,
        ]);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Vertically mirrored icon, clipped to the shelf's trapezoid and faded from
/// alpha .30 to zero over tile*.42, as source paint_on::reflect specifies.
fn paint_leopard_reflection(
    ui: &egui::Ui,
    uri: &str,
    icon: dock_layout::Bounds,
    baseline: f32,
    layout: &dock_layout::DockLayout,
    axis: DockAxis,
) {
    let image = egui::Image::from_uri(uri);
    let Ok(egui::load::TexturePoll::Ready { texture }) =
        image.load_for_size(ui.ctx(), vec2(icon.width, icon.height))
    else {
        return;
    };
    let shelf = layout.leopard_shelf();
    let bg = layout.plate;
    let reflected_top = 2.0 * baseline - icon.y - icon.height;
    let top = reflected_top.max(shelf.back).max(baseline);
    let bottom = (reflected_top + icon.height)
        .min(shelf.front)
        .min(baseline + layout.tile * 0.42);
    if bottom <= top {
        return;
    }
    let mut mesh = egui::Mesh::with_texture(texture.id);
    for i in 0..16 {
        let y0 = top + (bottom - top) * i as f32 / 16.0;
        let y1 = top + (bottom - top) * (i + 1) as f32 / 16.0;
        let mut positions = [[0.0; 2]; 4];
        let mut valid = true;
        for (j, y) in [y0, y1].into_iter().enumerate() {
            let t = ((y - shelf.back) / (shelf.front - shelf.back)).clamp(0.0, 1.0);
            let left = icon.x.max(bg.x + shelf.inset * (1.0 - t));
            let right = (icon.x + icon.width).min(bg.x + bg.width - shelf.inset * (1.0 - t));
            if right <= left {
                valid = false;
                break;
            }
            if j == 0 {
                positions[0] = [left, y];
                positions[1] = [right, y];
            } else {
                positions[2] = [right, y];
                positions[3] = [left, y];
            }
        }
        if !valid {
            continue;
        }
        let start = mesh.vertices.len() as u32;
        for p in positions {
            let alpha = (0.30 * (1.0 - (p[1] - baseline) / (layout.tile * 0.42))).clamp(0.0, 0.30);
            let screen = axis.point(p[0], p[1]);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: pos2(screen[0], screen[1]),
                uv: pos2(
                    (p[0] - icon.x) / icon.width,
                    1.0 - (p[1] - reflected_top) / icon.height,
                ),
                color: Color32::WHITE.gamma_multiply(alpha),
            });
        }
        mesh.indices
            .extend_from_slice(&[start, start + 1, start + 2, start, start + 2, start + 3]);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

fn reorder_pin(pins: &mut Vec<String>, dragged: &str, before: Option<&str>) {
    let Some(from) = pins.iter().position(|id| id == dragged) else {
        return;
    };
    let id = pins.remove(from);
    let target = before
        .and_then(|before| pins.iter().position(|id| id == before))
        .unwrap_or(pins.len());
    pins.insert(target, id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_and_fully_hidden_input_do_not_cover_transparent_desktop() {
        let canvas = Rect::from_min_max(pos2(50.0, 30.0), pos2(1330.0, 830.0));
        let plate = Rect::from_min_max(pos2(450.0, 740.0), pos2(900.0, 820.0));
        let hover = plate.expand(60.0);
        for (position, expected_edge) in [
            (
                Position::Bottom,
                Rect::from_min_max(pos2(50.0, 828.0), pos2(1330.0, 830.0)),
            ),
            (
                Position::Right,
                Rect::from_min_max(pos2(1328.0, 30.0), pos2(1330.0, 830.0)),
            ),
            (
                Position::Left,
                Rect::from_min_max(pos2(50.0, 30.0), pos2(51.0, 830.0)),
            ),
        ] {
            let disabled =
                DockInput::surface_regions(canvas, position, HideMode::Disabled, 1.0, plate, hover);
            assert!(disabled.regions.is_empty());
            assert!(!disabled.popup_open && !disabled.activates_window);
            for reveal in [0.0, 0.01] {
                let hidden = DockInput::surface_regions(
                    canvas,
                    position,
                    HideMode::Automatic,
                    reveal,
                    plate,
                    hover,
                );
                assert_eq!(hidden.regions, [expected_edge]);
                assert!(!hidden.regions.iter().any(|r| r.contains(canvas.center())));
                assert!(!hidden.regions.iter().any(|r| r.contains(plate.center())));
            }
        }
    }

    #[test]
    fn revealing_dock_adds_only_actual_plate_hover_and_menu_geometry() {
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let plate = Rect::from_min_max(pos2(400.0, 720.0), pos2(900.0, 795.0));
        let hover = Rect::from_min_max(pos2(352.0, 640.0), pos2(948.0, 800.0));
        let revealing = DockInput::surface_regions(
            canvas,
            Position::Bottom,
            HideMode::Automatic,
            0.5,
            plate,
            hover,
        );
        assert!(revealing.regions.contains(&plate));
        assert!(!revealing.regions.contains(&hover));
        let mut visible = DockInput::surface_regions(
            canvas,
            Position::Bottom,
            HideMode::Automatic,
            1.0,
            plate,
            hover,
        );
        assert!(visible.regions.contains(&hover));
        assert!(
            !visible
                .regions
                .iter()
                .any(|r| r.contains(pos2(100.0, 730.0))),
            "No full-width 100-point band may consume another application's clicks"
        );
        let menu = Rect::from_min_max(pos2(500.0, 380.0), pos2(720.0, 710.0));
        visible.add_region(menu);
        assert!(visible.regions.iter().any(|r| r.contains(menu.center())));
        assert!(!visible
            .regions
            .iter()
            .any(|r| r.contains(pos2(100.0, 400.0))));
        let before = visible.regions.len();
        visible.add_region(Rect::NOTHING);
        visible.add_region(Rect::from_min_max(pos2(f32::NAN, 0.0), pos2(50.0, 50.0)));
        assert_eq!(visible.regions.len(), before);
    }

    #[test]
    fn native_pointer_updates_outside_shape_without_changing_button_events() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0))),
            events: vec![egui::Event::PointerMoved(pos2(640.0, 770.0))],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            let event = ctx.input(|i| i.pointer.hover_pos());
            // The native query still sees this point after our shaped window
            // stopped receiving moves; it must override a stale egui hover.
            assert_eq!(
                dock_pointer(Some(pos2(90.0, 50.0)), event),
                Some(pos2(90.0, 50.0))
            );
            assert_eq!(dock_pointer(None, event), Some(pos2(640.0, 770.0)));
            assert_eq!(dock_pointer(Some(pos2(f32::NAN, 0.0)), event), event);
            assert!(!ctx.input(|i| i.pointer.any_down() || i.pointer.any_click()));
            assert_eq!(ctx.input(|i| i.pointer.hover_pos()), event);
        });
    }

    fn captured(ctx: &egui::Context, id: u32, app: &str) -> MinimizedWindow {
        MinimizedWindow {
            key: WindowKey::Viewport(egui::ViewportId::from_hash_of(("test-window", id))),
            app_id: app.into(),
            title: "Two windows may share this title".into(),
            texture: ctx.load_texture(
                format!("owned-window-{id}"),
                egui::ColorImage::filled([2, 2], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            ),
            size: [800, 500],
        }
    }

    #[test]
    fn minimized_identity_survives_same_app_title_and_restore_removal() {
        let ctx = egui::Context::default();
        let mut state = DockState::default();
        let now = Instant::now();
        let first = captured(&ctx, 11, "same-app");
        let second = captured(&ctx, 12, "same-app");
        let entries =
            state.reconcile_minimized(vec![first.clone(), second.clone()], false, false, now);
        assert_eq!(entries.len(), 2);
        assert_ne!(entries[0].key(), entries[1].key());
        // Restoring the first consumes only that window; its old slot leaves
        // while the second remains a live, independently restorable item.
        let entries = state.reconcile_minimized(
            vec![second.clone()],
            false,
            false,
            now + Duration::from_millis(400),
        );
        assert!(matches!(&entries[0], Entry::LeavingMinimized(w) if w.key == first.key));
        assert!(matches!(&entries[1], Entry::Minimized(w) if w.key == second.key));
        assert_eq!(state.minimized_leaving.len(), 1);
        let entries =
            state.reconcile_minimized(vec![second], false, false, now + Duration::from_millis(731));
        assert_eq!(entries.len(), 1);
        assert!(
            state.minimized_leaving.is_empty(),
            "Expired leaving capture must be released"
        );
        assert!(state.minimized_appearing.is_empty());
    }

    #[test]
    fn reappearing_window_cancels_old_exit_and_app_icon_mode_drops_captures() {
        let ctx = egui::Context::default();
        let mut state = DockState::default();
        let now = Instant::now();
        let window = captured(&ctx, 11, "fixture");
        state.reconcile_minimized(vec![window.clone()], false, false, now);
        state.reconcile_minimized(Vec::new(), false, false, now + Duration::from_millis(400));
        let entries = state.reconcile_minimized(
            vec![window.clone()],
            false,
            false,
            now + Duration::from_millis(450),
        );
        assert_eq!(entries.len(), 1);
        assert!(matches!(&entries[0], Entry::Minimized(_)));
        assert!(state.minimized_leaving.is_empty());
        assert_eq!(state.minimized_appearing.len(), 1);
        assert!(state
            .reconcile_minimized(vec![window.clone()], true, false, now)
            .is_empty());
        assert!(state.minimized_previous.is_empty());
        assert!(state.minimized_appearing.is_empty());
        assert!(state.minimized_leaving.is_empty());
        let entries = state.reconcile_minimized(vec![window], false, true, now);
        assert_eq!(entries.len(), 1);
        assert!(
            state.minimized_appearing.is_empty(),
            "Reduced motion has no entering wait"
        );
        assert!(state
            .reconcile_minimized(Vec::new(), false, true, now)
            .is_empty());
    }

    #[test]
    fn overlapping_exits_keep_the_original_window_order_until_each_slot_expires() {
        let ctx = egui::Context::default();
        let mut state = DockState::default();
        let now = Instant::now();
        let first = captured(&ctx, 11, "same-app");
        let second = captured(&ctx, 12, "same-app");
        let keys = [
            Entry::Minimized(first.clone()).key(),
            Entry::Minimized(second.clone()).key(),
        ];
        state.reconcile_minimized(vec![first, second.clone()], false, false, now);
        state.reconcile_minimized(vec![second], false, false, now + Duration::from_millis(400));
        let entries =
            state.reconcile_minimized(Vec::new(), false, false, now + Duration::from_millis(450));
        assert_eq!(entries.iter().map(Entry::key).collect::<Vec<_>>(), keys);
        let entries =
            state.reconcile_minimized(Vec::new(), false, false, now + Duration::from_millis(731));
        assert_eq!(
            entries.iter().map(Entry::key).collect::<Vec<_>>(),
            [keys[1].clone()]
        );
        assert!(state
            .reconcile_minimized(Vec::new(), false, false, now + Duration::from_millis(781))
            .is_empty());
        assert!(state.minimized_order.is_empty());
    }

    #[test]
    fn window_targets_use_source_tiles_and_vertical_thumbnails_stay_upright() {
        let mut geometry = dock_layout::ItemGeometry {
            theme: Theme::Tahoe,
            kind: ItemKind::Minimized,
            base_center_x: 400.0,
            center_x: 420.0,
            size: 96.0,
            draw_size: 21.0,
            slot_width: 110.0,
            baseline: 780.0,
        };
        for position in [Position::Bottom, Position::Left, Position::Right] {
            let axis = DockAxis {
                position,
                canvas: dock_layout::Bounds {
                    x: 50.0,
                    y: 30.0,
                    width: 1280.0,
                    height: 800.0,
                },
                top_reserved: 30.0,
            };
            let base = dock_tile(axis, &geometry, 48.0);
            let restore = dock_tile(axis, &geometry, geometry.size);
            assert_eq!(base.size(), vec2(48.0, 48.0));
            assert_eq!(restore.size(), vec2(96.0, 96.0));
            let old = restore;
            geometry.draw_size = 9.0; // Image padding/fade may change, destination must not.
            assert_eq!(dock_tile(axis, &geometry, geometry.size), old);
            let thumb = minimized_thumbnail(axis, &geometry, [800, 500]).unwrap();
            assert!((thumb.width() / thumb.height() - 1.6).abs() < 0.0001);
            assert_eq!(thumb.center(), restore.center());
        }
        let axis = DockAxis {
            position: Position::Bottom,
            canvas: dock_layout::Bounds::default(),
            top_reserved: 0.0,
        };
        assert!(minimized_thumbnail(axis, &geometry, [0, 500]).is_none());
    }

    #[test]
    fn pin_reorder_preserves_finder_and_hidden_entries_without_duplicates() {
        let mut pins = vec!["finder", "a", "missing", "b", "c"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        reorder_pin(&mut pins, "c", Some("a"));
        assert_eq!(pins, ["finder", "c", "a", "missing", "b"]);
        reorder_pin(&mut pins, "c", None);
        assert_eq!(pins, ["finder", "a", "missing", "b", "c"]);
        reorder_pin(&mut pins, "missing-app", Some("a"));
        assert_eq!(pins, ["finder", "a", "missing", "b", "c"]);
    }
}
