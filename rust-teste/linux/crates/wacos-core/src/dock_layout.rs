//! Tahoe Dock geometry ported from `../../shell/src/dock.rs::{fit_tile,layout}`
//! and its paint path (icon baseline, separators and running indicators).
//! Original WacOS repository LICENSE applies. Units are logical pixels.
//!
//! Magnification is measured against the original, unscaled slot centers. The
//! final slots are then recentered as a group; feeding their moving centers
//! back into the distance calculation would make icons chase the pointer.

use crate::{motion, settings::Settings, theme::Theme};

pub const SLOT_MS: f64 = 300.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Position {
    #[default]
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideMode {
    Never,
    Automatic,
    Disabled,
    UnsupportedSmart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Auto,
    Light,
    Dark,
    Accent,
}

/// shell::ui::ACCENTS / accent(), shared with the Settings preview.
pub fn accent(name: &str, _dark: bool) -> [f32; 4] {
    let rgb = match name {
        "roxo" => 0x953D96,
        "rosa" => 0xF74F9E,
        "vermelho" => 0xE0383E,
        "laranja" => 0xF7821B,
        "amarelo" => 0xFCB827,
        "verde" => 0x62BA46,
        "grafite" => 0x8C8C8C,
        "lavanda" => 0x98A8D9,
        _ => 0x007AFF,
    };
    [
        ((rgb >> 16) & 255) as f32 / 255.0,
        ((rgb >> 8) & 255) as f32 / 255.0,
        (rgb & 255) as f32 / 255.0,
        1.0,
    ]
}

/// Runtime settings from shell::dock::load_settings, not the rounded defaults
/// displayed by the Settings sliders. Empty radius/margin/opacity mean auto.
#[derive(Clone, Copy, Debug)]
pub struct DockPreferences {
    pub geometry: DockOptions,
    pub position: Position,
    pub hide: HideMode,
    pub hidden_bar: bool,
    pub finder: bool,
    pub launchpad: bool,
    pub downloads: bool,
    pub separator: bool,
    pub separate_running: bool,
    pub indicators: bool,
    pub indicator_bar: bool,
    pub large_indicator: bool,
    pub labels: bool,
    pub launch_bounce: bool,
    pub color: Tint,
    pub opacity: Option<f32>,
    /// This is extra *window work-area reservation*, never visible Dock padding.
    pub window_gap: f32,
}

impl DockPreferences {
    pub fn read(settings: &Settings) -> Self {
        let theme = settings.theme();
        let tile = settings.number("tamanho", 48.0).clamp(16.0, 128.0);
        let optional = |key: &str, divisor: f32, max: f32| {
            let value = settings.number(key, -1.0);
            (value >= 0.0).then_some((value / divisor).min(max))
        };
        Self {
            geometry: DockOptions {
                theme,
                tile,
                large: settings
                    .number("ampliacao_tamanho", 128.0)
                    .clamp(tile, 256.0),
                spacing: settings.number("dock_espaco", 0.0).clamp(0.0, 48.0),
                margin: optional("dock_margem", 1.0, 80.0),
                radius: optional("dock_raio", 100.0, 1.0),
                magnify: settings.enabled("ampliacao", false),
                ..Default::default()
            },
            position: if theme == Theme::Leopard {
                Position::Bottom
            } else {
                match settings.value("dock_posicao", "baixo") {
                    "esquerda" => Position::Left,
                    "direita" => Position::Right,
                    _ => Position::Bottom,
                }
            },
            hide: match settings.value("ocultar", "0") {
                "1" => HideMode::Automatic,
                "desligado" => HideMode::Disabled,
                "inteligente" => HideMode::UnsupportedSmart,
                _ => HideMode::Never,
            },
            hidden_bar: settings.enabled("dock_barra_oculto", true),
            finder: settings.enabled("dock_finder", true),
            launchpad: settings.enabled("dock_launchpad", true),
            downloads: settings.enabled("dock_downloads", true),
            separator: settings.enabled("dock_separador", true),
            separate_running: settings.enabled("dock_separar_abertos", true),
            indicators: settings.enabled("indicadores", true),
            indicator_bar: settings.value("dock_indicador", "ponto") == "traco",
            large_indicator: settings.value("dock_indicador_tamanho", "normal") == "grande",
            labels: settings.enabled("dock_rotulos", true),
            launch_bounce: settings.enabled("animar_abertura", true),
            color: match settings.value("dock_cor", "auto") {
                "clara" => Tint::Light,
                "escura" => Tint::Dark,
                "destaque" => Tint::Accent,
                _ => Tint::Auto,
            },
            opacity: optional("dock_opacidade", 100.0, 1.0),
            window_gap: settings.number("dock_folga", 0.0).clamp(0.0, 24.0),
        }
    }

    pub fn tint(self, dark: bool, accent: [f32; 4]) -> [f32; 4] {
        let liquid = matches!(self.geometry.theme, Theme::Tahoe | Theme::GoldenGate);
        let mut tint = match (liquid, dark) {
            (true, true) => [0.28, 0.28, 0.29, 0.39],
            (true, false) => [0.56, 0.56, 0.57, 0.39],
            (false, true) => [0.13, 0.14, 0.15, 0.50],
            (false, false) => [0.98, 0.98, 0.99, 0.38],
        };
        let rgb = match self.color {
            Tint::Auto => [tint[0], tint[1], tint[2]],
            Tint::Light => [0.97, 0.97, 0.98],
            Tint::Dark => [0.10, 0.10, 0.11],
            Tint::Accent => [accent[0], accent[1], accent[2]],
        };
        tint[..3].copy_from_slice(&rgb);
        if let Some(opacity) = self.opacity {
            tint[3] = opacity;
        }
        tint
    }
}

/// The original rotates the Dock coordinate system for side placement, while
/// icon art stays upright. The neutral axis always advances in increasing x.
#[derive(Clone, Copy, Debug)]
pub struct DockAxis {
    pub position: Position,
    pub canvas: Bounds,
    pub top_reserved: f32,
}

impl DockAxis {
    pub fn length(self) -> f32 {
        if self.position == Position::Bottom {
            self.canvas.width
        } else {
            self.canvas.height - self.top_reserved
        }
    }
    pub fn bottom(self) -> f32 {
        if self.position == Position::Bottom {
            self.canvas.height
        } else {
            self.canvas.width
        }
    }
    pub fn point(self, x: f32, y: f32) -> [f32; 2] {
        let [x, y] = match self.position {
            Position::Bottom => [x, y],
            Position::Left => [self.canvas.width - y, self.top_reserved + x],
            Position::Right => [y, self.top_reserved + x],
        };
        [self.canvas.x + x, self.canvas.y + y]
    }
    pub fn local(self, point: [f32; 2]) -> [f32; 2] {
        let [x, y] = [point[0] - self.canvas.x, point[1] - self.canvas.y];
        match self.position {
            Position::Bottom => [x, y],
            Position::Left => [y - self.top_reserved, self.canvas.width - x],
            Position::Right => [y - self.top_reserved, x],
        }
    }
    pub fn bounds(self, r: Bounds) -> Bounds {
        let a = self.point(r.x, r.y);
        let b = self.point(r.x + r.width, r.y + r.height);
        Bounds {
            x: a[0].min(b[0]),
            y: a[1].min(b[1]),
            width: (b[0] - a[0]).abs(),
            height: (b[1] - a[1]).abs(),
        }
    }
    /// Edge trigger covers the full monitor edge, matching want_hidden().
    pub fn near_edge(self, pointer: Option<[f32; 2]>, reveal: f32, thickness: f32) -> bool {
        let Some(pointer) = pointer else { return false };
        let local = self.local(pointer);
        let distance = self.bottom()
            - local[1]
            - if self.position == Position::Left {
                0.0
            } else {
                1.0
            };
        let along = if self.position == Position::Bottom {
            local[0] >= 0.0 && local[0] < self.length()
        } else {
            pointer[1] >= self.canvas.y && pointer[1] < self.canvas.y + self.canvas.height
        };
        along
            && distance >= 0.0
            && (distance <= 1.0 || (reveal > 0.5 && distance < thickness + 30.0))
    }
    pub fn hidden_bar(self) -> Bounds {
        let width = (self.length() / 3.0).max(80.0);
        self.bounds(Bounds {
            x: (self.length() - width) / 2.0,
            y: self.bottom() - 9.0,
            width,
            height: 5.0,
        })
    }
}

#[derive(Clone, Copy)]
struct Metrics {
    top: f32,
    bottom: f32,
    x: f32,
    slot: f32,
    separator: f32,
}
fn metrics(theme: Theme) -> Metrics {
    match theme {
        Theme::Tahoe | Theme::GoldenGate => Metrics {
            top: 0.156,
            bottom: 0.148,
            x: 0.125,
            slot: 1.0625,
            separator: 0.484,
        },
        Theme::Sequoia => Metrics {
            top: 0.099,
            bottom: 0.196,
            x: 0.041,
            slot: 1.076,
            separator: 0.40,
        },
        Theme::Leopard => Metrics {
            top: 0.06,
            bottom: 0.36,
            x: 0.55,
            slot: 1.17,
            separator: 0.80,
        },
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    App,
    Fixed,
    Minimized,
    Separator,
    Ghost,
}

#[derive(Clone, Copy, Debug)]
pub struct DockItem {
    pub kind: ItemKind,
    /// `slot_factor` for entering/leaving apps, ghosts, or minimized windows.
    pub factor: f32,
    /// Previous center is used only while dragging, as in the original layout.
    pub previous_center: Option<f32>,
}

impl DockItem {
    pub fn new(kind: ItemKind) -> Self {
        Self {
            kind,
            factor: 1.0,
            previous_center: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DockOptions {
    pub theme: Theme,
    pub tile: f32,
    pub large: f32,
    pub spacing: f32,
    /// None uses the original tile * 0.10 bottom margin.
    pub margin: Option<f32>,
    pub radius: Option<f32>,
    pub magnify: bool,
    pub mag_amount: f32,
    pub pointer_x: Option<f32>,
    pub last_pointer_x: Option<f32>,
    pub dragging: bool,
    pub reveal: f32,
}

impl Default for DockOptions {
    fn default() -> Self {
        Self {
            theme: Theme::Tahoe,
            tile: 48.0,
            large: 128.0,
            spacing: 0.0,
            margin: None,
            radius: None,
            magnify: true,
            mag_amount: 0.0,
            pointer_x: None,
            last_pointer_x: None,
            dragging: false,
            reveal: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ItemGeometry {
    pub theme: Theme,
    pub kind: ItemKind,
    pub base_center_x: f32,
    pub center_x: f32,
    pub size: f32,
    pub draw_size: f32,
    pub slot_width: f32,
    pub baseline: f32,
}

impl ItemGeometry {
    /// Pack icons include their own transparent margins. Native icons draw at
    /// 80% of the slot's icon size, centered vertically within the full size.
    /// Bounce is already a signed y offset from `motion::dock_bounce`.
    pub fn art_bounds(self, pack_icon: bool, bounce_y: f32) -> Bounds {
        let art = self.draw_size
            * match (self.theme == Theme::Leopard, pack_icon) {
                (true, true) => 1.25,
                (true, false) | (false, true) => 1.0,
                (false, false) => 0.8,
            };
        Bounds {
            x: self.center_x - art / 2.0,
            y: self.baseline - (self.draw_size + art) / 2.0 + bounce_y,
            width: art,
            height: art,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Indicator {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub bar_half_width: f32,
}

#[derive(Clone, Debug)]
pub struct DockLayout {
    pub theme: Theme,
    pub tile: f32,
    pub plate: Bounds,
    pub radius: f32,
    pub items: Vec<ItemGeometry>,
    pub base_width: f32,
    pub current_width: f32,
    pub full_width: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct LeopardShelf {
    pub back: f32,
    pub front: f32,
    pub inset: f32,
}

impl DockLayout {
    pub fn leopard_shelf(&self) -> LeopardShelf {
        let baseline = self.plate.y + self.tile * 1.06;
        let back = baseline - self.tile * 0.52;
        let front = self.plate.y + self.plate.height - (self.tile * 0.04).max(2.0);
        LeopardShelf {
            back,
            front,
            inset: (front - back) * 0.95,
        }
    }
}

impl DockLayout {
    /// Indicator follows the slot center but does not bounce or magnify. Call
    /// only for running App items (the original Finder is always running).
    pub fn indicator(&self, index: usize, large: bool) -> Option<Indicator> {
        let item = self.items.get(index)?;
        let liquid = matches!(self.theme, Theme::Tahoe | Theme::GoldenGate);
        (item.kind == ItemKind::App).then_some(Indicator {
            x: item.center_x,
            y: self.plate.y + self.plate.height - self.tile * if liquid { 0.088 } else { 0.068 },
            radius: (self.tile * if liquid { 0.028 } else { 0.034 }).max(1.25)
                * if large { 1.7 } else { 1.0 },
            bar_half_width: self.tile * 0.16,
        })
    }

    pub fn separator(&self, index: usize) -> Option<Bounds> {
        let item = self.items.get(index)?;
        let height = self.tile * 0.93;
        (item.kind == ItemKind::Separator).then_some(Bounds {
            x: item.center_x,
            y: self.plate.y + (self.plate.height - height) / 2.0,
            width: 1.0,
            height,
        })
    }
}

/// Exactly the original fit_tile calculation, including its 16 pt lower bound.
/// As upstream, explicit extra spacing is included in the initial unit count.
pub fn fit_tile(axis_width: f32, items: &[DockItem], options: DockOptions) -> f32 {
    let tile = options.tile.clamp(16.0, 128.0);
    let metrics = metrics(options.theme);
    let units = items
        .iter()
        .map(|item| {
            if item.kind == ItemKind::Separator {
                metrics.separator
            } else {
                metrics.slot + options.spacing / tile
            }
        })
        .sum::<f32>()
        + 2.0 * metrics.x;
    if tile * units > axis_width - 16.0 {
        ((axis_width - 16.0) / units).max(16.0)
    } else {
        tile
    }
}

/// Layout a horizontal Tahoe Dock. X is local to an axis beginning at zero;
/// `screen_bottom` is the screen/canvas bottom in the caller's y coordinates.
/// Supply items in the current drag order, retaining each previous center.
pub fn layout(
    axis_width: f32,
    screen_bottom: f32,
    items: &[DockItem],
    options: DockOptions,
) -> DockLayout {
    let tile = fit_tile(axis_width, items, options);
    let metrics = metrics(options.theme);
    let (pad_x, pad_top, pad_bottom) =
        (tile * metrics.x, tile * metrics.top, tile * metrics.bottom);
    let slot = tile * metrics.slot + options.spacing;
    let sep = tile * metrics.separator;
    let slot_base = |item: &DockItem| {
        if item.kind == ItemKind::Separator {
            sep
        } else {
            slot
        }
    };
    let base_width = 2.0 * pad_x + items.iter().map(slot_base).sum::<f32>();
    let base_left = (axis_width - base_width) / 2.0;
    let pointer = options
        .pointer_x
        .or(options.last_pointer_x)
        .filter(|x| *x >= 0.0);
    let mut base_cursor = base_left + pad_x;
    let mut current_width = 2.0 * pad_x;
    let mut full_width = current_width;
    let mut geometries = Vec::with_capacity(items.len());
    for item in items {
        let base_slot = slot_base(item);
        let base_center_x = base_cursor + base_slot / 2.0;
        base_cursor += base_slot;
        let (mut scale, mut full_scale) = (1.0, 1.0);
        if options.magnify && options.mag_amount > 0.001 && !options.dragging {
            if let Some(pointer) = pointer {
                let distance = (pointer - base_center_x).abs() / slot;
                if distance < 3.5 {
                    let k = (distance / 3.5 * std::f32::consts::PI / 2.0).cos();
                    let maximum = if item.kind == ItemKind::Separator {
                        40.0 / 31.0
                    } else {
                        options.large / tile
                    };
                    scale = 1.0 + (maximum - 1.0) * k * k * options.mag_amount;
                    full_scale = 1.0 + (maximum - 1.0) * k * k;
                }
            }
        }
        let factor = match item.kind {
            ItemKind::App | ItemKind::Ghost | ItemKind::Minimized => item.factor,
            _ => 1.0,
        };
        let slot_width = base_slot * scale * factor;
        current_width += slot_width;
        full_width += base_slot * full_scale * factor;
        let size = if item.kind == ItemKind::Separator {
            0.0
        } else {
            tile * scale
        };
        let draw_size = if matches!(item.kind, ItemKind::App | ItemKind::Ghost) {
            size * factor
        } else {
            size
        };
        geometries.push(ItemGeometry {
            theme: options.theme,
            kind: item.kind,
            base_center_x,
            center_x: 0.0,
            size,
            draw_size,
            slot_width,
            baseline: 0.0,
        });
    }
    let margin = options
        .margin
        .unwrap_or(if options.theme == Theme::Leopard {
            0.0
        } else {
            tile * 0.10
        });
    let height = tile + pad_top + pad_bottom;
    let hide = motion::dock_hidden_fraction(options.reveal) * (height + margin + 2.0);
    let bottom = screen_bottom - margin + hide;
    let plate_width = if options.magnify
        && options.pointer_x.is_some_and(|x| x >= 0.0)
        && options.mag_amount < 0.999
        && !options.dragging
    {
        current_width.max(full_width)
    } else {
        current_width
    };
    let plate = Bounds {
        x: (axis_width - plate_width) / 2.0,
        y: bottom - height,
        width: plate_width,
        height,
    };
    let mut x = (axis_width - current_width) / 2.0 + pad_x;
    for (item, geometry) in items.iter().zip(&mut geometries) {
        let target = x + geometry.slot_width / 2.0;
        geometry.center_x = if options.dragging {
            item.previous_center
                .filter(|old| *old > 0.0)
                .map_or(target, |old| reorder_center(old, target))
        } else {
            target
        };
        geometry.baseline = bottom - pad_bottom;
        x += geometry.slot_width;
    }
    DockLayout {
        theme: options.theme,
        tile,
        plate,
        radius: options.radius.map_or(
            tile * if matches!(options.theme, Theme::Tahoe | Theme::GoldenGate) {
                0.40
            } else {
                0.28
            },
            |fraction| height * 0.5 * fraction,
        ),
        items: geometries,
        base_width,
        current_width,
        full_width,
    }
}

/// Original app/ghost/minimized-window insertion/removal ease (300 ms).
pub fn slot_factor(elapsed_ms: f64, leaving: bool) -> f32 {
    let factor = motion::ease((elapsed_ms / SLOT_MS).clamp(0.0, 1.0) as f32);
    if leaving {
        1.0 - factor
    } else {
        factor
    }
}

/// Original per-layout drag easing. Upstream uses 0.35 per frame rather than
/// dt, so this helper intentionally preserves that behavior.
pub fn reorder_center(current: f32, target: f32) -> f32 {
    current + (target - current) * 0.35
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.001, "{a} != {b}");
    }
    fn apps(count: usize) -> Vec<DockItem> {
        vec![DockItem::new(ItemKind::App); count]
    }

    #[test]
    fn settings_adapter_changes_real_geometry_and_restores_automatic_defaults() {
        let mut settings = Settings::default();
        let original = DockPreferences::read(&settings);
        assert!(!original.geometry.magnify);
        assert_eq!(original.geometry.margin, None);
        assert_eq!(original.geometry.radius, None);
        assert_eq!(original.opacity, None);
        for (key, value) in [
            ("tamanho", "80"),
            ("ampliacao", "1"),
            ("ampliacao_tamanho", "200"),
            ("dock_espaco", "12"),
            ("dock_margem", "20"),
            ("dock_raio", "100"),
            ("dock_opacidade", "73"),
            ("dock_cor", "escura"),
        ] {
            settings.set_value(key, value.into());
        }
        let changed = DockPreferences::read(&settings);
        let dock = layout(1280.0, 800.0, &apps(3), changed.geometry);
        near(dock.tile, 80.0);
        near(dock.plate.width, 311.0);
        near(dock.plate.y + dock.plate.height, 780.0);
        near(dock.radius, dock.plate.height / 2.0);
        assert_eq!(
            changed.tint(false, accent("verde", false)),
            [0.10, 0.10, 0.11, 0.73]
        );
        assert!(changed.geometry.magnify);
        assert_eq!(changed.geometry.large, 200.0);
        for key in ["dock_espaco", "dock_margem", "dock_raio", "dock_opacidade"] {
            settings.set_value(key, String::new());
        }
        let restored = DockPreferences::read(&settings);
        assert_eq!(restored.geometry.margin, None);
        assert_eq!(restored.geometry.radius, None);
        assert_eq!(restored.opacity, None);
        assert_eq!(restored.geometry.spacing, 0.0);
    }

    #[test]
    fn settings_adapter_preserves_item_toggles_and_does_not_fake_smart_hide() {
        let mut settings = Settings::default();
        for key in [
            "dock_finder",
            "dock_launchpad",
            "dock_downloads",
            "dock_separador",
            "dock_separar_abertos",
            "indicadores",
            "dock_rotulos",
            "animar_abertura",
            "dock_barra_oculto",
        ] {
            settings.set_value(key, "0".into());
        }
        settings.set_value("dock_indicador", "traco".into());
        settings.set_value("dock_indicador_tamanho", "grande".into());
        settings.set_value("ocultar", "inteligente".into());
        let prefs = DockPreferences::read(&settings);
        assert!(
            !prefs.finder
                && !prefs.launchpad
                && !prefs.downloads
                && !prefs.separator
                && !prefs.separate_running
        );
        assert!(!prefs.indicators && !prefs.labels && !prefs.launch_bounce && !prefs.hidden_bar);
        assert!(prefs.indicator_bar && prefs.large_indicator);
        assert_eq!(prefs.hide, HideMode::UnsupportedSmart);
        settings.set_value("ocultar", "desligado".into());
        assert_eq!(DockPreferences::read(&settings).hide, HideMode::Disabled);
    }

    #[test]
    fn side_axes_roundtrip_and_reveal_at_each_exact_screen_edge() {
        for position in [Position::Bottom, Position::Left, Position::Right] {
            let axis = DockAxis {
                position,
                canvas: Bounds {
                    x: 100.0,
                    y: 200.0,
                    width: 1280.0,
                    height: 800.0,
                },
                top_reserved: 30.0,
            };
            let p = axis.point(230.0, axis.bottom() - 40.0);
            assert_eq!(axis.local(p), [230.0, axis.bottom() - 40.0]);
            let dock = layout(
                axis.length(),
                axis.bottom(),
                &apps(4),
                DockOptions::default(),
            );
            let plate = axis.bounds(dock.plate);
            if position == Position::Bottom {
                assert!(plate.width > plate.height);
            } else {
                assert!(plate.height > plate.width);
            }
            let edge = match position {
                Position::Bottom => [740.0, 999.0],
                Position::Left => [100.0, 600.0],
                Position::Right => [1379.0, 600.0],
            };
            assert!(axis.near_edge(Some(edge), 0.0, dock.plate.height));
            assert!(!axis.near_edge(Some([740.0, 600.0]), 0.0, dock.plate.height));
            assert!(axis.near_edge(Some(p), 1.0, dock.plate.height));
        }
    }

    #[test]
    fn four_theme_geometry_matches_source_and_leopard_forces_bottom() {
        for (theme, height, width, art) in [
            (Theme::Tahoe, 62.592, 165.0, 48.0),
            (Theme::GoldenGate, 62.592, 165.0, 48.0),
            (Theme::Sequoia, 62.16, 158.88, 48.0),
            (Theme::Leopard, 68.16, 221.28, 60.0),
        ] {
            let mut settings = Settings::default();
            settings.set_theme(theme);
            settings.set_value("dock_posicao", "esquerda".into());
            let prefs = DockPreferences::read(&settings);
            let dock = layout(1280.0, 800.0, &apps(3), prefs.geometry);
            near(dock.plate.height, height);
            near(dock.plate.width, width);
            near(dock.items[0].art_bounds(true, 0.0).width, art);
            if theme == Theme::Leopard {
                assert_eq!(prefs.position, Position::Bottom);
                let shelf = dock.leopard_shelf();
                near(shelf.back, 757.76);
                near(shelf.front, 798.0);
                near(dock.plate.y + dock.plate.height, 800.0);
            } else {
                assert_eq!(prefs.position, Position::Left);
            }
        }
    }

    #[test]
    fn default_geometry_preserves_original_spacing_baseline_and_indicator() {
        let dock = layout(1280.0, 800.0, &apps(7), DockOptions::default());
        near(dock.plate.width, 369.0);
        near(dock.plate.height, 62.592);
        near(dock.plate.y, 732.608);
        near(dock.items[3].center_x, 640.0);
        near(dock.items[3].art_bounds(true, 0.0).y, 740.096);
        near(dock.items[3].art_bounds(false, 0.0).width, 38.4);
        let dot = dock.indicator(3, false).unwrap();
        near(dot.y, 790.976);
        near(dot.radius, 1.344);
        near(dock.indicator(3, true).unwrap().radius, 1.344 * 1.7);
    }

    #[test]
    fn entering_magnification_grows_plate_to_full_width_before_icons() {
        let options = DockOptions {
            pointer_x: Some(640.0),
            mag_amount: 0.25,
            ..Default::default()
        };
        let dock = layout(1280.0, 800.0, &apps(7), options);
        near(dock.current_width, 443.375);
        near(dock.full_width, 666.5);
        near(dock.plate.width, 666.5);
        near(dock.items[3].size, 68.0);
        near(dock.items[3].base_center_x, 640.0);
        let disabled = layout(
            1280.0,
            800.0,
            &apps(7),
            DockOptions {
                magnify: false,
                ..options
            },
        );
        near(disabled.plate.width, 369.0);
        assert!(disabled.items.iter().all(|item| item.size == 48.0));
        let exiting = layout(
            1280.0,
            800.0,
            &apps(7),
            DockOptions {
                pointer_x: None,
                last_pointer_x: Some(640.0),
                ..options
            },
        );
        near(exiting.plate.width, 443.375);
    }

    #[test]
    fn fixed_pointer_distances_do_not_follow_magnified_centers() {
        let options = DockOptions {
            pointer_x: Some(550.0),
            mag_amount: 0.25,
            ..Default::default()
        };
        let entering = layout(1280.0, 800.0, &apps(7), options);
        let settled = layout(
            1280.0,
            800.0,
            &apps(7),
            DockOptions {
                mag_amount: 1.0,
                ..options
            },
        );
        for (a, b) in entering.items.iter().zip(&settled.items) {
            near(a.base_center_x, b.base_center_x);
            near(a.size - 48.0, (b.size - 48.0) * 0.25);
        }
        assert!((entering.items[1].center_x - settled.items[1].center_x).abs() > 1.0);
    }

    #[test]
    fn many_items_fit_the_axis_and_separators_use_their_own_scale() {
        let fitted = layout(1280.0, 800.0, &apps(30), DockOptions::default());
        near(fitted.plate.width, 1264.0);
        near(fitted.tile, 1264.0 / (30.0 * 1.0625 + 0.25));
        let items = [
            DockItem::new(ItemKind::App),
            DockItem::new(ItemKind::Separator),
            DockItem::new(ItemKind::Fixed),
        ];
        let dock = layout(
            1280.0,
            800.0,
            &items,
            DockOptions {
                pointer_x: Some(640.0),
                mag_amount: 1.0,
                ..Default::default()
            },
        );
        near(dock.items[1].slot_width, 48.0 * 0.484 * 40.0 / 31.0);
        near(dock.separator(1).unwrap().height, 48.0 * 0.93);
        assert!(dock.indicator(1, false).is_none());
        assert!(dock.indicator(2, false).is_none());
    }

    #[test]
    fn slot_lifecycle_and_drag_preserve_original_curves() {
        near(slot_factor(0.0, false), 0.0);
        near(slot_factor(300.0, false), 1.0);
        near(slot_factor(300.0, true), 0.0);
        near(slot_factor(150.0, true) + slot_factor(150.0, false), 1.0);
        let mut items = apps(3);
        items[1].factor = 0.5;
        items[1].previous_center = Some(600.0);
        let dock = layout(
            1280.0,
            800.0,
            &items,
            DockOptions {
                dragging: true,
                pointer_x: Some(640.0),
                mag_amount: 1.0,
                ..Default::default()
            },
        );
        near(dock.items[1].slot_width, 25.5);
        near(dock.items[1].draw_size, 24.0);
        near(dock.items[1].center_x, 614.0);
        let hidden = layout(
            1280.0,
            800.0,
            &items,
            DockOptions {
                reveal: 0.0,
                ..Default::default()
            },
        );
        near(hidden.plate.y, 802.0);
    }
}
