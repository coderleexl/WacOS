//! Source-derived Settings theme tokens; intentionally not wired into the preview yet.
//!
//! Geometry: apps/ajustes/src/main.rs::{apply_window_theme, render_pagina, render_leopard}.
//! Colors: main.rs::{colors_base, colors, make_ctx}; dynamic wallpaper tint is separate.
//! These colors are straight RGBA, not premultiplied, and are not opaque backdrop substitutes.

pub type Rgba = [f32; 4];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Theme {
    Sequoia,
    Tahoe,
    GoldenGate,
    Leopard,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SettingsMetrics {
    pub initial_size: [f32; 2],
    pub sidebar_width: f32,
    pub toolbar_height: f32,
    pub sidebar_row_height: f32,
    /// Modern normal rows. Leopard's own form uses 24-point toggles / 30-point other rows.
    pub normal_row_height: f32,
    pub icon_row_height: f32,
    pub group_radius: f32,
    pub search_y: f32,
    pub account_y: f32,
    /// None means native non-Tahoe framing, not a claimed zero-radius window.
    pub window_radius: Option<f32>,
}

impl Theme {
    /// Exact precedence from ajustes::tema_row / semaforo::reler.
    pub const fn from_flags(liquid_glass: bool, golden_gate: bool, leopard: bool) -> Self {
        if liquid_glass {
            if golden_gate {
                Self::GoldenGate
            } else {
                Self::Tahoe
            }
        } else if leopard {
            Self::Leopard
        } else {
            Self::Sequoia
        }
    }

    /// (liquid_glass, golden_gate, leopard); Golden selection additionally sets liquid_estilo=nitido.
    pub const fn flags(self) -> (bool, bool, bool) {
        match self {
            Self::Sequoia => (false, false, false),
            Self::Tahoe => (true, false, false),
            Self::GoldenGate => (true, true, false),
            Self::Leopard => (false, false, true),
        }
    }

    pub const fn metrics(self) -> SettingsMetrics {
        match self {
            Self::Sequoia => SettingsMetrics {
                initial_size: [715.0, 640.0],
                sidebar_width: 215.0,
                toolbar_height: 52.0,
                sidebar_row_height: 28.0,
                normal_row_height: 38.0,
                icon_row_height: 42.0,
                group_radius: 8.0,
                search_y: 52.0,
                account_y: 90.0,
                window_radius: None,
            },
            Self::Tahoe => SettingsMetrics {
                initial_size: [801.0, 625.0],
                sidebar_width: 247.0,
                toolbar_height: 52.0,
                sidebar_row_height: 32.0,
                normal_row_height: 42.0,
                icon_row_height: 42.0,
                group_radius: 11.0,
                search_y: 52.0,
                account_y: 90.0,
                window_radius: Some(26.0),
            },
            Self::GoldenGate => SettingsMetrics {
                initial_size: [740.0, 690.0],
                sidebar_width: 231.0,
                toolbar_height: 52.0,
                sidebar_row_height: 32.0,
                normal_row_height: 37.5,
                icon_row_height: 49.0,
                group_radius: 11.0,
                search_y: 62.0,
                account_y: 96.0,
                window_radius: Some(16.0),
            },
            // No sidebar, account or modern group boxes. The separate Leopard renderer uses these zeros
            // only as absence markers, not as control coordinates.
            Self::Leopard => SettingsMetrics {
                initial_size: [715.0, 640.0],
                sidebar_width: 0.0,
                toolbar_height: 56.0,
                sidebar_row_height: 0.0,
                normal_row_height: 30.0,
                icon_row_height: 30.0,
                group_radius: 0.0,
                search_y: 31.0,
                account_y: 0.0,
                window_radius: None,
            },
        }
    }

    pub const fn supports_dark(self) -> bool {
        !matches!(self, Self::Leopard)
    }

    /// No modern palette for Leopard: its own renderer uses LEOPARD below.
    /// Tahoe callers must additionally apply wallpaper_tinted to content when enabled.
    pub fn modern_palette(self, dark: bool, active: bool, accent: Rgba) -> Option<SettingsPalette> {
        if self == Self::Leopard {
            return None;
        }
        let selection = if active {
            let k = if dark { 0.82 } else { 0.9 };
            [accent[0] * k, accent[1] * k, accent[2] * k, 1.0]
        } else if dark {
            white(0.12)
        } else {
            black(0.09)
        };
        let mut p = if dark {
            SettingsPalette {
                sidebar: black(0.22),
                content: [0.122, 0.125, 0.137, 1.0],
                text: white(0.88),
                secondary_text: white(0.55),
                tertiary_text: white(0.28),
                line: white(0.08),
                group: white(0.035),
                group_line: white(0.07),
                control: white(0.16),
                selection,
                selection_text: white(1.0),
                divider: black(0.55),
            }
        } else {
            SettingsPalette {
                sidebar: [0.95, 0.95, 0.95, 0.25],
                content: [0.925, 0.925, 0.925, 1.0],
                text: black(0.85),
                secondary_text: black(0.5),
                tertiary_text: black(0.25),
                line: black(0.08),
                group: black(0.028),
                group_line: black(0.055),
                control: white(1.0),
                selection,
                selection_text: if active { white(1.0) } else { black(0.85) },
                divider: black(0.12),
            }
        };
        if self == Self::GoldenGate {
            p.sidebar = if dark {
                rgb(43, 41, 40)
            } else {
                rgb(236, 235, 236)
            };
            p.content = if dark { rgb(29, 28, 29) } else { white(1.0) };
            p.group = if dark { white(0.088) } else { black(0.031) };
            p.divider = black(if dark { 0.5 } else { 0.06 });
            if active {
                p.selection = accent;
            }
        }
        Some(p)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SettingsPalette {
    pub sidebar: Rgba,
    pub content: Rgba,
    pub text: Rgba,
    pub secondary_text: Rgba,
    pub tertiary_text: Rgba,
    pub line: Rgba,
    pub group: Rgba,
    pub group_line: Rgba,
    pub control: Rgba,
    pub selection: Rgba,
    pub selection_text: Rgba,
    pub divider: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeopardTokens {
    pub content: Rgba,
    pub text: Rgba,
    pub secondary_text: Rgba,
    pub tertiary_text: Rgba,
    pub category_bands: [Rgba; 2],
    pub grid_pitch: f32,
    pub grid_row_height: f32,
    pub toggle_row_height: f32,
    pub metal_active: [Rgba; 2],
    pub metal_inactive: [Rgba; 2],
}

pub const LEOPARD: LeopardTokens = LeopardTokens {
    content: rgb(232, 232, 232),
    text: black(0.88),
    secondary_text: black(0.55),
    tertiary_text: black(0.3),
    category_bands: [[0.93, 0.93, 0.93, 1.0], [0.87, 0.87, 0.87, 1.0]],
    grid_pitch: 84.0,
    grid_row_height: 82.0,
    toggle_row_height: 24.0,
    metal_active: [rgb(197, 197, 197), rgb(150, 150, 150)],
    metal_inactive: [rgb(233, 233, 233), rgb(207, 207, 207)],
};

/// UI colors only; Golden bitmap gloss and Leopard gel still have to be drawn on top.
pub const TRAFFIC_LIGHT_COLORS: [Rgba; 3] = [
    [1.0, 0.373, 0.341, 1.0],
    [0.996, 0.737, 0.18, 1.0],
    [0.157, 0.784, 0.251, 1.0],
];
pub const TRAFFIC_LIGHT_GRAPHITE: Rgba = [0.58, 0.58, 0.59, 1.0];
pub const MODERN_TRAFFIC_LIGHT_CENTERS: [[f32; 2]; 3] = [[23.0, 25.0], [46.0, 25.0], [69.0, 25.0]];
pub const LEOPARD_TRAFFIC_LIGHT_CENTERS: [[f32; 2]; 3] = [[14.5, 11.0], [35.5, 11.0], [56.5, 11.0]];
pub const TRAFFIC_LIGHT_RADIUS: f32 = 7.0;
pub const BODY_FONT_SIZE: f32 = 13.0;
pub const NOTE_FONT_SIZE: f32 = 11.0;
pub const MODERN_TITLE_FONT_SIZE: f32 = 15.0;
pub const MODERN_FONT_PREFERENCE: [&str; 4] =
    ["SF Pro Text", "Inter", "Segoe UI Variable Text", "Segoe UI"];
pub const DISPLAY_FONT_PREFERENCE: [&str; 4] =
    ["SF Pro Display", "SF Pro Text", "Inter", "Segoe UI"];
pub const LEOPARD_FONT: &str = "Lucida Sans Unicode";

/// app2d::tinted. Supply the 24x24 wallpaper RGB average; no OS or image I/O here.
/// Apply only for Tahoe Settings content and only if tingir_janelas is enabled.
pub fn wallpaper_tinted(mut base: Rgba, average: [f32; 3], dark: bool) -> Rgba {
    let lum = 0.2126 * average[0] + 0.7152 * average[1] + 0.0722 * average[2];
    let k = if dark { 0.11 } else { 0.09 };
    for i in 0..3 {
        base[i] = (base[i] + (average[i] - lum).clamp(-0.3, 0.3) * k).clamp(0.0, 1.0);
    }
    base
}

const fn black(alpha: f32) -> Rgba {
    [0.0, 0.0, 0.0, alpha]
}
const fn white(alpha: f32) -> Rgba {
    [1.0, 1.0, 1.0, alpha]
}
const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}
