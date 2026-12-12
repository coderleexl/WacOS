//! Platform-neutral Tahoe Control Center geometry, from `shell/src/central.rs`:
//! CTLS, layout_cc_for, panel_h, detail_h, gal_paint and drag_preview.
//! Coordinates are original logical pixels relative to the 308-point panel.

pub const PANEL_WIDTH: f32 = 308.0;
pub const MARGIN: f32 = 8.0;
pub const GAP: f32 = 12.0;
pub const COLUMNS: usize = 4;
pub const CELL: f32 = (PANEL_WIDTH - 2.0 * MARGIN - 3.0 * GAP) / 4.0;
pub const CAPSULE_HEIGHT: f32 = 64.0;
pub const BAR_HEIGHT: f32 = 64.0;
pub const EDIT_HEIGHT: f32 = 24.0;
pub const EDIT_WIDTH: f32 = 112.0;
pub const EDIT_ROWS: usize = 2;
pub const DRAG_THRESHOLD: f32 = 6.0;
pub const DETAIL_TOP: f32 = 44.0;
pub const DETAIL_ROW: f32 = 32.0;
pub const DETAIL_SEPARATOR: f32 = 11.0;
pub const DETAIL_LINK: f32 = 22.0;
pub const DETAIL_HEADER: f32 = 16.0;
pub const DETAIL_RESPONSE: f32 = 0.22;
pub const DETAIL_DAMPING: f32 = 0.92;
pub const DETAIL_ANIMATION_MS: f64 = 450.0;
pub const GALLERY_WIDTH: f32 = 600.0;
pub const GALLERY_HEIGHT: f32 = 520.0;
pub const GALLERY_SIDEBAR: f32 = 184.0;
pub const GALLERY_FOOTER: f32 = 48.0;
pub const GALLERY_GAP: f32 = 18.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Bounds {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub fn right(self) -> f32 {
        self.x + self.width
    }
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }
    pub fn center(self) -> [f32; 2] {
        [self.x + self.width / 2.0, self.y + self.height / 2.0]
    }
    pub fn contains(self, p: [f32; 2]) -> bool {
        p[0] >= self.x && p[0] < self.right() && p[1] >= self.y && p[1] < self.bottom()
    }
    pub fn centered_at(self, p: [f32; 2]) -> Self {
        Self::new(
            p[0] - self.width / 2.0,
            p[1] - self.height / 2.0,
            self.width,
            self.height,
        )
    }
    pub fn lerp_edges(self, to: Self, amount: f32) -> Self {
        let lerp = |a: f32, b: f32| a + (b - a) * amount;
        let x = lerp(self.x, to.x);
        let y = lerp(self.y, to.y);
        Self::new(
            x,
            y,
            lerp(self.right(), to.right()) - x,
            lerp(self.bottom(), to.bottom()) - y,
        )
    }
}

/// Original catalog metadata only. An entry does not imply a Linux backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub width: usize,
    pub height: usize,
    pub symbol: &'static str,
    pub fallback: u16,
}

macro_rules! ctl {
    ($id:literal, $name:literal, $cat:literal, $w:literal, $h:literal, $sym:literal, $fb:literal) => {
        Control {
            id: $id,
            name: $name,
            category: $cat,
            width: $w,
            height: $h,
            symbol: $sym,
            fallback: $fb,
        }
    };
}

pub static CTLS: &[Control] = &[
    ctl!("wifi", "Wi‑Fi", "Conectividade", 2, 1, "wifi", 0xE701),
    ctl!(
        "tocando",
        "Tocando Agora",
        "Tocando Agora",
        2,
        2,
        "play.fill",
        0xE768
    ),
    ctl!(
        "bluetooth",
        "Bluetooth",
        "Conectividade",
        2,
        1,
        "proprio.bluetooth",
        0xE702
    ),
    ctl!(
        "airdrop",
        "AirDrop",
        "Conectividade",
        2,
        1,
        "dot.radiowaves.left.and.right",
        0xE72D
    ),
    ctl!(
        "mission",
        "Mission Control",
        "Mesa e Finder",
        1,
        1,
        "rectangle.3.group",
        0xE7C4
    ),
    ctl!(
        "organizador",
        "Organizador Visual",
        "Mesa e Finder",
        1,
        1,
        "squares.leading.rectangle",
        0xE7C4
    ),
    ctl!(
        "espelhar",
        "Espelhar Tela",
        "Tela e Brilho",
        1,
        1,
        "rectangle.on.rectangle",
        0xEC15
    ),
    ctl!(
        "escuro",
        "Modo Escuro",
        "Tela e Brilho",
        1,
        1,
        "circle.lefthalf.filled",
        0xE793
    ),
    ctl!(
        "captura",
        "Captura de Tela",
        "Captura de Tela",
        1,
        1,
        "camera.viewfinder",
        0xE722
    ),
    ctl!("foco", "Foco", "Foco", 2, 1, "moon.fill", 0xE708),
    ctl!("tela", "Tela", "Tela e Brilho", 4, 1, "sun.max", 0xE706),
    ctl!("som", "Som", "Sons", 4, 1, "speaker.wave.3.fill", 0xE767),
    ctl!(
        "calculadora",
        "Calculadora",
        "Utilitários",
        1,
        1,
        "proprio.calculadora",
        0xE8EF
    ),
    ctl!(
        "bloquear",
        "Bloquear Tela",
        "Tela Bloqueada",
        1,
        1,
        "lock.fill",
        0xE72E
    ),
    ctl!(
        "mesa",
        "Mostrar Mesa",
        "Mesa e Finder",
        1,
        1,
        "menubar.dock.rectangle",
        0xE7F4
    ),
    ctl!(
        "launchpad",
        "Apps",
        "Mesa e Finder",
        1,
        1,
        "square.grid.3x3.fill",
        0xF0E2
    ),
    ctl!(
        "spotlight",
        "Spotlight",
        "Mesa e Finder",
        1,
        1,
        "magnifyingglass",
        0xE721
    ),
    ctl!(
        "monitor",
        "Monitor de Atividade",
        "Utilitários",
        1,
        1,
        "waveform.path.ecg",
        0xE9D9
    ),
    ctl!(
        "terminal",
        "Terminal",
        "Utilitários",
        1,
        1,
        "terminal",
        0xE756
    ),
    ctl!(
        "lupa",
        "Lupa",
        "Acessibilidade",
        1,
        1,
        "plus.magnifyingglass",
        0xE71E
    ),
    ctl!(
        "teclado",
        "Teclado na Tela",
        "Teclados",
        1,
        1,
        "keyboard",
        0xE765
    ),
    ctl!("alarme", "Alarme", "Relógio", 1, 1, "alarm", 0xEA8F),
    ctl!(
        "cronometro",
        "Cronômetro",
        "Relógio",
        1,
        1,
        "stopwatch",
        0xE916
    ),
    ctl!(
        "temporizador",
        "Temporizador",
        "Relógio",
        1,
        1,
        "timer",
        0xE823
    ),
    ctl!(
        "luznoturna",
        "Night Shift",
        "Tela e Brilho",
        1,
        1,
        "sun.max",
        0xE706
    ),
    ctl!("hdr", "HDR", "Tela e Brilho", 1, 1, "sparkles", 0xE7F8),
    ctl!(
        "ajustestela",
        "Ajustes de Tela",
        "Tela e Brilho",
        1,
        1,
        "display",
        0xE7F8
    ),
    ctl!(
        "bateria",
        "Modo de Baixo Consumo",
        "Bateria",
        1,
        1,
        "battery.25",
        0xE850
    ),
];

pub const DEFAULT_LAYOUT: &str =
    "wifi|tocando|bluetooth|airdrop|organizador|espelhar|escuro|captura|foco|tela|som";

pub fn find_control(id: &str) -> Option<&'static Control> {
    CTLS.iter().find(|c| c.id == id)
}
pub fn default_ids() -> Vec<String> {
    DEFAULT_LAYOUT.split('|').map(str::to_owned).collect()
}

/// A missing setting loads defaults; an explicitly empty setting stays empty.
/// Matches saved_ids' unknown-ID filtering and stable deduplication upstream.
pub fn saved_ids(saved: Option<&[String]>) -> Vec<String> {
    let Some(saved) = saved else {
        return default_ids();
    };
    let mut ids = Vec::new();
    for id in saved {
        if find_control(id).is_some() && !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    ids
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub control: &'static Control,
    pub bounds: Bounds,
    pub index: usize,
    pub row: usize,
    pub column: usize,
}

impl Slot {
    pub fn remove_center(self) -> [f32; 2] {
        let radius = if self.control.width == 1 && self.control.height == 1 {
            self.bounds.width / 2.0
        } else {
            26.0_f32.min(self.bounds.height / 2.0)
        };
        [
            self.bounds.x + radius * 0.29 + 2.0,
            self.bounds.y + radius * 0.29 + 2.0,
        ]
    }
    pub fn remove_hit_bounds(self) -> Bounds {
        let [x, y] = self.remove_center();
        Bounds::new(x - 13.0, y - 13.0, 26.0, 26.0)
    }
}

#[derive(Clone, Debug)]
pub struct ControlLayout {
    pub slots: Vec<Slot>,
    pub body_height: f32,
}

impl ControlLayout {
    pub fn panel_height(&self, editing: bool, detail_height: Option<f32>) -> f32 {
        let base = self.edit_button(editing).bottom() + MARGIN;
        detail_height.map_or(base, |height| base.max(MARGIN + height + MARGIN))
    }
    pub fn edit_button(&self, editing: bool) -> Bounds {
        let extra = if editing {
            EDIT_ROWS as f32 * (CAPSULE_HEIGHT + GAP)
        } else {
            0.0
        };
        Bounds::new(
            (PANEL_WIDTH - EDIT_WIDTH) / 2.0,
            self.body_height + extra + GAP,
            EDIT_WIDTH,
            EDIT_HEIGHT,
        )
    }
    /// Original eight placeholder circles, radius 30, appended below the layout.
    pub fn empty_slots(&self) -> Vec<Bounds> {
        (0..EDIT_ROWS)
            .flat_map(|row| {
                (0..COLUMNS).map(move |col| {
                    Bounds::new(
                        MARGIN + col as f32 * (CELL + GAP) + 2.0,
                        self.body_height + GAP + row as f32 * (CAPSULE_HEIGHT + GAP) + 2.0,
                        CAPSULE_HEIGHT - 4.0,
                        CAPSULE_HEIGHT - 4.0,
                    )
                })
            })
            .collect()
    }
}

/// Exact first-free row-major 4-column packing, including 2×2 and 4×1 controls.
pub fn layout_cc_for(ids: &[String]) -> ControlLayout {
    let mut occupied: Vec<[bool; COLUMNS]> = Vec::new();
    let mut bar_rows = Vec::new();
    let mut positions = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        let Some(control) = find_control(id) else {
            continue;
        };
        let mut row = 0;
        loop {
            let column = (0..=COLUMNS - control.width).find(|&col| {
                (row..row + control.height).all(|r| {
                    (col..col + control.width).all(|c| r >= occupied.len() || !occupied[r][c])
                })
            });
            if let Some(column) = column {
                while occupied.len() < row + control.height {
                    occupied.push([false; COLUMNS]);
                    bar_rows.push(false);
                }
                for r in row..row + control.height {
                    occupied[r][column..column + control.width].fill(true);
                    if control.width == COLUMNS {
                        bar_rows[r] = true;
                    }
                }
                positions.push((control, row, column, index));
                break;
            }
            row += 1;
        }
    }
    let mut row_y = Vec::with_capacity(occupied.len() + 1);
    let mut y = MARGIN;
    for bar in bar_rows {
        row_y.push(y);
        y += if bar { BAR_HEIGHT } else { CAPSULE_HEIGHT } + GAP;
    }
    row_y.push(y);
    let slots = positions
        .into_iter()
        .map(|(control, row, column, index)| Slot {
            control,
            index,
            row,
            column,
            bounds: Bounds::new(
                MARGIN + column as f32 * (CELL + GAP),
                row_y[row],
                control.width as f32 * CELL + (control.width - 1) as f32 * GAP,
                row_y[row + control.height] - GAP - row_y[row],
            ),
        })
        .collect();
    ControlLayout {
        slots,
        body_height: if occupied.is_empty() { MARGIN } else { y - GAP },
    }
}

/// Test every insertion index against the item's resulting packed center.
/// Strict `<` preserves the original earliest-index tie break.
pub fn drag_insertion(saved: &[String], id: &str, point: [f32; 2]) -> Option<Vec<String>> {
    find_control(id)?;
    let base: Vec<_> = saved
        .iter()
        .filter(|item| item.as_str() != id)
        .cloned()
        .collect();
    let mut best = None;
    let mut distance = f32::MAX;
    for index in 0..=base.len() {
        let mut candidate = base.clone();
        candidate.insert(index, id.to_owned());
        let layout = layout_cc_for(&candidate);
        let slot = layout.slots.iter().find(|slot| slot.control.id == id)?;
        let [x, y] = slot.bounds.center();
        let d = (x - point[0]).powi(2) + (y - point[1]).powi(2);
        if d < distance {
            distance = d;
            best = Some(candidate);
        }
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    Wifi,
    Bluetooth,
    Focus,
    Display,
    Sound,
}

impl Detail {
    pub fn for_control(id: &str) -> Option<Self> {
        match id {
            "wifi" => Some(Self::Wifi),
            "bluetooth" => Some(Self::Bluetooth),
            "foco" => Some(Self::Focus),
            "tela" => Some(Self::Display),
            "som" => Some(Self::Sound),
            _ => None,
        }
    }
}

/// Live backend counts. Empty device lists reserve one empty/loading row.
#[derive(Clone, Copy, Debug, Default)]
pub struct DetailCounts {
    pub connected_wifi: bool,
    pub networks: usize,
    pub bluetooth_devices: usize,
    pub outputs: usize,
}

pub fn detail_height(detail: Detail, counts: DetailCounts) -> f32 {
    let body = match detail {
        Detail::Wifi => {
            (if counts.connected_wifi {
                DETAIL_HEADER + DETAIL_ROW
            } else {
                0.0
            }) + 22.0
                + counts.networks.clamp(1, 6) as f32 * DETAIL_ROW
        }
        Detail::Bluetooth => {
            DETAIL_HEADER + counts.bluetooth_devices.clamp(1, 6) as f32 * DETAIL_ROW
        }
        Detail::Focus => 4.0 * DETAIL_ROW,
        Detail::Display => 30.0 + 12.0 + 69.0,
        Detail::Sound => 30.0 + DETAIL_HEADER + counts.outputs.max(1) as f32 * DETAIL_ROW,
    };
    DETAIL_TOP + body + DETAIL_SEPARATOR + DETAIL_LINK + 10.0
}

pub fn detail_bounds(detail: Detail, counts: DetailCounts) -> Bounds {
    Bounds::new(
        MARGIN,
        MARGIN,
        PANEL_WIDTH - 2.0 * MARGIN,
        detail_height(detail, counts),
    )
}

pub fn gallery_categories(translate: impl Fn(&str) -> String) -> Vec<&'static str> {
    let mut categories = Vec::new();
    for control in CTLS {
        if !categories.contains(&control.category) {
            categories.push(control.category);
        }
    }
    categories.sort_by_key(|category| translate(category).to_lowercase());
    categories
}

pub const GALLERY_SEARCH: Bounds = Bounds::new(18.0, 18.0, GALLERY_SIDEBAR - 28.0, 28.0);
pub const GALLERY_CLIP: Bounds = Bounds::new(
    GALLERY_SIDEBAR + 8.0,
    8.0,
    GALLERY_WIDTH - GALLERY_SIDEBAR - 16.0,
    GALLERY_HEIGHT - GALLERY_FOOTER - 8.0,
);
pub const GALLERY_OK: Bounds = Bounds::new(
    GALLERY_WIDTH - 78.0,
    GALLERY_HEIGHT - GALLERY_FOOTER + 10.0,
    60.0,
    GALLERY_FOOTER - 22.0,
);

pub fn gallery_category_bounds(index: usize) -> Bounds {
    Bounds::new(
        16.0,
        58.0 + index as f32 * 29.0,
        GALLERY_SIDEBAR - 24.0,
        28.0,
    )
}

/// Gallery is aligned to the panel top, 18 points left, clamped to work-area x+8.
pub fn gallery_bounds(panel_origin: [f32; 2], work_left: f32) -> Bounds {
    Bounds::new(
        (work_left + 8.0).max(panel_origin[0] - GALLERY_WIDTH - GALLERY_GAP),
        panel_origin[1],
        GALLERY_WIDTH,
        GALLERY_HEIGHT,
    )
}

#[derive(Clone, Copy, Debug)]
pub struct GalleryItem {
    pub control: &'static Control,
    pub shape: Bounds,
    pub symbol: Bounds,
    pub label: Bounds,
    pub hit: Bounds,
}

#[derive(Clone, Debug)]
pub struct GalleryLayout {
    pub headers: Vec<(&'static str, Bounds)>,
    pub items: Vec<GalleryItem>,
    /// Original gal_paint value, including its scroll-dependent arithmetic.
    pub content_height: f32,
}

/// Caller supplies categories sorted by translated names, as gal_show does.
pub fn gallery_layout(
    categories: &[&'static str],
    category: Option<&str>,
    query: &str,
    scroll: f32,
    translate: impl Fn(&str) -> String,
) -> GalleryLayout {
    let x0 = GALLERY_SIDEBAR + 22.0;
    let cw = (GALLERY_WIDTH - GALLERY_SIDEBAR - 44.0) / 4.0;
    let mut y = 20.0 - scroll;
    let top0 = y;
    let mut headers = Vec::new();
    let mut items = Vec::new();
    let query = query.to_lowercase();
    for &name in categories {
        let controls: Vec<_> = CTLS
            .iter()
            .filter(|control| {
                control.category == name
                    && category
                        .is_none_or(|selected| selected.is_empty() || selected == control.category)
                    && (query.is_empty() || translate(control.name).to_lowercase().contains(&query))
            })
            .collect();
        if controls.is_empty() {
            continue;
        }
        headers.push((name, Bounds::new(x0, y, GALLERY_WIDTH - 20.0 - x0, 22.0)));
        y += 28.0;
        for (index, control) in controls.into_iter().enumerate() {
            if index > 0 && index % COLUMNS == 0 {
                y += 100.0;
            }
            let cx = x0 + (index % COLUMNS) as f32 * cw + cw / 2.0;
            let cy = y + 30.0;
            let shape = if control.width >= 2 {
                Bounds::new(cx - 46.0, cy - 22.0, 92.0, 44.0)
            } else {
                Bounds::new(cx - 26.0, cy - 26.0, 52.0, 52.0)
            };
            let symbol = if control.width >= 2 {
                Bounds::new(shape.x + 12.0, cy - 9.0, 18.0, 18.0)
            } else {
                Bounds::new(cx - 11.0, cy - 11.0, 22.0, 22.0)
            };
            items.push(GalleryItem {
                control,
                shape,
                symbol,
                label: Bounds::new(cx - cw / 2.0 + 2.0, cy + 30.0, cw - 4.0, 32.0),
                hit: Bounds::new(cx - cw / 2.0, y, cw, 96.0),
            });
        }
        y += 108.0;
    }
    GalleryLayout {
        headers,
        items,
        content_height: y + scroll - top0,
    }
}

pub fn gallery_scroll(scroll: f32, wheel_notches: f32, content_height: f32) -> f32 {
    let view = GALLERY_HEIGHT - GALLERY_FOOTER - 16.0;
    (scroll - wheel_notches * 60.0).clamp(0.0, (content_height - view).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_slots_match_original_capsules_and_bars() {
        let layout = layout_cc_for(&default_ids());
        let expected = [
            ("wifi", 8.0, 8.0, 140.0, 64.0),
            ("tocando", 160.0, 8.0, 140.0, 140.0),
            ("bluetooth", 8.0, 84.0, 140.0, 64.0),
            ("airdrop", 8.0, 160.0, 140.0, 64.0),
            ("organizador", 160.0, 160.0, 64.0, 64.0),
            ("espelhar", 236.0, 160.0, 64.0, 64.0),
            ("escuro", 8.0, 236.0, 64.0, 64.0),
            ("captura", 84.0, 236.0, 64.0, 64.0),
            ("foco", 160.0, 236.0, 140.0, 64.0),
            ("tela", 8.0, 312.0, 292.0, 64.0),
            ("som", 8.0, 388.0, 292.0, 64.0),
        ];
        assert_eq!(layout.slots.len(), expected.len());
        for (index, (slot, (id, x, y, width, height))) in
            layout.slots.iter().zip(expected).enumerate()
        {
            assert_eq!(slot.control.id, id);
            assert_eq!(slot.index, index);
            assert_eq!(slot.bounds, Bounds::new(x, y, width, height));
        }
        assert_eq!(layout.body_height, 452.0);
        assert_eq!(layout.panel_height(false, None), 496.0);
        assert_eq!(layout.panel_height(true, None), 648.0);
        assert_eq!(
            layout.edit_button(false),
            Bounds::new(98.0, 464.0, 112.0, 24.0)
        );
        assert_eq!(layout.empty_slots().len(), 8);
        assert_eq!(
            layout.empty_slots()[0],
            Bounds::new(10.0, 466.0, 60.0, 60.0)
        );
    }

    #[test]
    fn packing_backfills_holes_and_preserves_empty_layout() {
        let ids = ["tocando", "tela", "wifi", "mission"].map(str::to_owned);
        let layout = layout_cc_for(&ids);
        assert_eq!((layout.slots[2].row, layout.slots[2].column), (0, 2));
        assert_eq!((layout.slots[3].row, layout.slots[3].column), (1, 2));
        assert_eq!(layout.slots[1].row, 2);
        assert_eq!(saved_ids(None), default_ids());
        assert!(saved_ids(Some(&[])).is_empty());
        let dirty = ["wifi", "missing", "wifi", "som"].map(str::to_owned);
        assert_eq!(saved_ids(Some(&dirty)), ["wifi", "som"]);
        let empty = layout_cc_for(&[]);
        assert_eq!(empty.body_height, 8.0);
        assert_eq!(empty.panel_height(false, None), 52.0);
    }

    #[test]
    fn detail_heights_follow_live_counts_and_source_limits() {
        let empty = DetailCounts::default();
        assert_eq!(detail_height(Detail::Wifi, empty), 141.0);
        assert_eq!(detail_height(Detail::Bluetooth, empty), 135.0);
        assert_eq!(detail_height(Detail::Focus, empty), 215.0);
        assert_eq!(detail_height(Detail::Display, empty), 198.0);
        assert_eq!(detail_height(Detail::Sound, empty), 165.0);
        let full = DetailCounts {
            connected_wifi: true,
            networks: 100,
            bluetooth_devices: 100,
            outputs: 8,
        };
        assert_eq!(detail_height(Detail::Wifi, full), 349.0);
        assert_eq!(detail_height(Detail::Bluetooth, full), 295.0);
        assert_eq!(detail_height(Detail::Sound, full), 389.0);
    }

    #[test]
    fn gallery_uses_source_group_spacing_and_translated_search() {
        let categories = gallery_categories(str::to_owned);
        let gallery = gallery_layout(&categories, Some("Conectividade"), "", 0.0, str::to_owned);
        assert_eq!(gallery.items.len(), 3);
        assert_eq!(gallery.headers[0].1, Bounds::new(206.0, 20.0, 374.0, 22.0));
        assert_eq!(gallery.items[0].shape, Bounds::new(206.5, 56.0, 92.0, 44.0));
        assert_eq!(gallery.content_height, 136.0);
        let found = gallery_layout(&categories, None, "无线", 0.0, |name| {
            if name == "Wi‑Fi" {
                "无线网络".into()
            } else {
                name.into()
            }
        });
        assert_eq!(found.items.len(), 1);
        assert_eq!(found.items[0].control.id, "wifi");
        assert_eq!(
            gallery_bounds([972.0, 42.0], 0.0),
            Bounds::new(354.0, 42.0, 600.0, 520.0)
        );
    }
}
