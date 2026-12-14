//! Shared asset discovery, wallpaper loading, icon resolution, SVG symbols, and fonts.

use crate::{catalog, theme::Theme};
use std::path::{Path, PathBuf};

/// Locate the WacOS repository/asset root containing `icones/`.
///
/// Lookup order:
/// 1. `WACOS_ASSET_ROOT` environment variable (if it contains `icones/`)
/// 2. Ancestor directories of the running executable (supports relocated/packaged binaries)
/// 3. Compile-time `CARGO_MANIFEST_DIR/../../../..` (development workspace fallback)
pub fn asset_root() -> PathBuf {
    if let Some(env_root) = std::env::var_os("WACOS_ASSET_ROOT") {
        let candidate = PathBuf::from(env_root);
        if candidate.join("icones").is_dir() {
            return candidate;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1) {
            if ancestor.join("icones").is_dir() {
                return ancestor.to_path_buf();
            }
            let shared = ancestor.join("share/wacos-linux-preview");
            if shared.join("icones").is_dir() {
                return shared;
            }
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

/// Resolve a relative asset path under the WacOS root (e.g. `"icones/tahoe/Finder.png"`).
pub fn asset(relative: &str) -> PathBuf {
    asset_root().join(relative)
}

/// Load the Tahoe dark or light wallpaper as an RGBA8 image.
pub fn wallpaper(dark: bool) -> Result<image::RgbaImage, String> {
    let path = if dark {
        "icones/bloqueio/tahoe-escuro.jpg"
    } else {
        "icones/bloqueio/tahoe-claro.jpg"
    };
    let full = asset(path);
    image::open(&full)
        .map(|img| img.to_rgba8())
        .map_err(|e| format!("{}: {e}", full.display()))
}

/// Resolve the preferred icon path for an application using WacOS theme packs first,
/// falling back to the freedesktop icon theme.
pub fn app_icon_path(
    app: &catalog::Application,
    theme: Theme,
    icon_theme: &str,
) -> Option<PathBuf> {
    let name = app.id.to_lowercase();
    let original = if name == catalog::FINDER_ID {
        Some("Finder")
    } else if name.contains("terminal") || name.contains("konsole") || name.contains("foot") {
        Some("Terminal")
    } else if name.contains("control-center")
        || name.contains("systemsettings")
        || name == catalog::SETTINGS_ID
    {
        Some("Settings")
    } else if name.contains("calculator") {
        Some("Calculator")
    } else if name.contains("google-chrome") {
        Some("Google Chrome")
    } else if name.contains("firefox") {
        Some("Firefox")
    } else if name.contains("scale-browser") {
        Some("Safari")
    } else if name.contains("editor") {
        Some("TextEdit")
    } else {
        None
    };

    original
        .map(|n| {
            let packs: &[&str] = match theme {
                Theme::Tahoe | Theme::GoldenGate => &["tahoe", "sequoia"],
                Theme::Sequoia => &["sequoia"],
                Theme::Leopard => &["leopard", "extra", "sequoia"],
            };
            packs
                .iter()
                .map(|pack| asset(&format!("icones/{pack}/{n}.png")))
                .find(|p| p.exists())
                .unwrap_or_else(|| asset(&format!("icones/sequoia/{n}.png")))
        })
        .filter(|p| p.exists())
        .or_else(|| app.icon_path(icon_theme))
}

/// Resolve a Dock utility icon (Launchpad, Downloads, Trash) for the active theme.
pub fn dock_special_icon(theme: Theme, name: &str) -> Option<PathBuf> {
    let packs: &[&str] = match theme {
        Theme::Tahoe | Theme::GoldenGate => &["tahoe", "sequoia"],
        Theme::Sequoia => &["sequoia"],
        Theme::Leopard => &["leopard", "extra", "sequoia"],
    };
    packs
        .iter()
        .map(|pack| asset(&format!("icones/{pack}/{name}.png")))
        .find(|p| p.exists())
}

/// Read an SF-style WacOS SVG symbol normalized to pure white so UI backends can tint it.
pub fn symbol_svg_white(name: &str) -> Option<String> {
    let relative = if name == "bluetooth" {
        "icones/menubar/bluetooth.svg".to_string()
    } else {
        format!("icones/simbolos/{name}.svg")
    };
    let raw = std::fs::read_to_string(asset(&relative)).ok()?;
    Some(
        raw.replace("'black'", "'white'")
            .replace("\"black\"", "\"white\"")
            .replace("#000000", "#ffffff"),
    )
}

/// Return existing font file paths in priority order (explicit `WACOS_FONT`, CJK, Latin).
pub fn system_font_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(custom) = std::env::var_os("WACOS_FONT") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            paths.push(p);
        }
    }
    for candidate in [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ] {
        let p = Path::new(candidate);
        if p.is_file() {
            paths.push(p.to_path_buf());
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_root_finds_icones_directory() {
        let root = asset_root();
        assert!(
            root.join("icones").is_dir(),
            "expected icones/ under {}",
            root.display()
        );
        assert!(asset("icones/bloqueio/tahoe-escuro.jpg").is_file());
        assert!(asset("icones/tahoe/Finder.png").is_file());
        assert!(symbol_svg_white("wifi").is_some());
    }
}
