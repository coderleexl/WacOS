//! Image, wallpaper, icon, SVG symbol, and font caching for GPUI + Skia.
//!
//! GPUI's `RenderImage` expects straight-alpha BGRA8888 rows (`ColorType::BGRA8888`,
//! `AlphaType::Unpremul` in `gpui_renderer_skia/src/atlas.rs`).

use gpui::{App, RenderImage};
use image::{DynamicImage, Frame, RgbaImage, imageops::FilterType};
use std::{borrow::Cow, collections::HashMap, path::Path, sync::Arc};
use wacos_core::{assets, catalog::Application, theme::Theme};

pub fn rgba_to_render_image(mut rgba: RgbaImage) -> Arc<RenderImage> {
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2); // RGBA -> BGRA (straight alpha preserved)
    }
    Arc::new(RenderImage::new([Frame::new(rgba)]))
}

fn load_icon_image(path: &Path, max_dim: u32) -> Option<Arc<RenderImage>> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    {
        let svg = std::fs::read_to_string(path).ok()?;
        return render_svg_to_image(&svg, max_dim, None);
    }
    let img = image::open(path).ok()?;
    let resized = downscale_if_needed(img, max_dim);
    Some(rgba_to_render_image(resized))
}

fn downscale_if_needed(img: DynamicImage, max_dim: u32) -> RgbaImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w <= max_dim && h <= max_dim {
        return rgba;
    }
    let scale = (max_dim as f32 / w as f32).min(max_dim as f32 / h as f32);
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);

    // Premultiply before downscaling so semi-transparent curved icon corners never
    // bleed transparent pixel RGB or ring into a white/dark fringe.
    let mut premul = rgba;
    for px in premul.pixels_mut() {
        let a = px.0[3] as u16;
        if a == 0 {
            px.0 = [0, 0, 0, 0];
        } else if a < 255 {
            px.0[0] = ((px.0[0] as u16 * a + 127) / 255) as u8;
            px.0[1] = ((px.0[1] as u16 * a + 127) / 255) as u8;
            px.0[2] = ((px.0[2] as u16 * a + 127) / 255) as u8;
        }
    }
    let mut resized = image::imageops::resize(&premul, nw, nh, FilterType::Triangle);
    for px in resized.pixels_mut() {
        let a = px.0[3];
        if a == 0 {
            px.0 = [0, 0, 0, 0];
        } else if a < 255 {
            let af = a as f32;
            px.0[0] = ((px.0[0] as f32 * 255.0) / af).round().clamp(0.0, 255.0) as u8;
            px.0[1] = ((px.0[1] as f32 * 255.0) / af).round().clamp(0.0, 255.0) as u8;
            px.0[2] = ((px.0[2] as f32 * 255.0) / af).round().clamp(0.0, 255.0) as u8;
        }
    }
    resized
}

/// Rasterize an SVG into a straight-alpha BGRA `RenderImage`, optionally tinting
/// monochrome symbols with `tint_rgb` (`[r, g, b]` in 0..=255).
pub fn render_svg_to_image(
    svg: &str,
    size_px: u32,
    tint_rgb: Option<[u8; 3]>,
) -> Option<Arc<RenderImage>> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(svg, &opt).ok()?;
    let size = size_px.max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)?;
    let tree_size = tree.size();
    if tree_size.width() <= 0.0 || tree_size.height() <= 0.0 {
        return None;
    }
    let scale = (size as f32 / tree_size.width()).min(size as f32 / tree_size.height());
    let tx = (size as f32 - tree_size.width() * scale) * 0.5;
    let ty = (size as f32 - tree_size.height() * scale) * 0.5;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let mut out = RgbaImage::new(size, size);
    for (dst, src) in out.pixels_mut().zip(pixmap.pixels()) {
        let a = src.alpha();
        if a == 0 {
            dst.0 = [0, 0, 0, 0];
            continue;
        }
        let (r, g, b) = if let Some([tr, tg, tb]) = tint_rgb {
            (tr, tg, tb)
        } else {
            // Unpremultiply tiny-skia's premultiplied RGBA
            let af = a as f32;
            (
                ((src.red() as f32 * 255.0) / af).round().clamp(0.0, 255.0) as u8,
                ((src.green() as f32 * 255.0) / af).round().clamp(0.0, 255.0) as u8,
                ((src.blue() as f32 * 255.0) / af).round().clamp(0.0, 255.0) as u8,
            )
        };
        // Store as BGRA straight alpha for RenderImage.
        dst.0 = [b, g, r, a];
    }
    Some(Arc::new(RenderImage::new([Frame::new(out)])))
}

pub struct ImageCache {
    pub wallpaper_dark: Option<Arc<RenderImage>>,
    pub wallpaper_light: Option<Arc<RenderImage>>,
    pub wallpaper_size: [f32; 2],
    app_icons: HashMap<String, Option<Arc<RenderImage>>>,
    special_icons: HashMap<String, Option<Arc<RenderImage>>>,
    symbols: HashMap<(String, u32, u32), Option<Arc<RenderImage>>>,
    theme: Theme,
    icon_theme: String,
}

impl ImageCache {
    pub fn new(theme: Theme, icon_theme: String, initial_dark: bool) -> Self {
        let mut cache = Self {
            wallpaper_dark: None,
            wallpaper_light: None,
            wallpaper_size: [1920.0, 1080.0],
            app_icons: HashMap::new(),
            special_icons: HashMap::new(),
            symbols: HashMap::new(),
            theme,
            icon_theme,
        };
        let _ = cache.wallpaper(initial_dark);
        cache
    }

    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme != theme {
            self.theme = theme;
            self.app_icons.clear();
            self.special_icons.clear();
        }
    }

    pub fn wallpaper(&mut self, dark: bool) -> Option<Arc<RenderImage>> {
        let slot = if dark {
            &mut self.wallpaper_dark
        } else {
            &mut self.wallpaper_light
        };
        if slot.is_none()
            && let Ok(img) = assets::wallpaper(dark)
        {
            self.wallpaper_size = [img.width() as f32, img.height() as f32];
            *slot = Some(rgba_to_render_image(img));
        }
        slot.clone()
    }

    pub fn app_icon(&mut self, app: &Application) -> Option<Arc<RenderImage>> {
        if let Some(cached) = self.app_icons.get(&app.id) {
            return cached.clone();
        }
        let loaded = assets::app_icon_path(app, self.theme, &self.icon_theme)
            .and_then(|path| load_icon_image(&path, 256));
        self.app_icons.insert(app.id.clone(), loaded.clone());
        loaded
    }

    pub fn special_icon(&mut self, name: &str) -> Option<Arc<RenderImage>> {
        if let Some(cached) = self.special_icons.get(name) {
            return cached.clone();
        }
        let loaded = assets::dock_special_icon(self.theme, name)
            .and_then(|path| load_icon_image(&path, 256));
        self.special_icons.insert(name.to_owned(), loaded.clone());
        loaded
    }

    pub fn symbol(&mut self, name: &str, rgb_hex: u32, size_px: u32) -> Option<Arc<RenderImage>> {
        let canonical = resolve_symbol_alias(name);
        let key = (canonical.to_owned(), rgb_hex, size_px);
        if let Some(cached) = self.symbols.get(&key) {
            return cached.clone();
        }
        let rgb = [
            ((rgb_hex >> 16) & 0xff) as u8,
            ((rgb_hex >> 8) & 0xff) as u8,
            (rgb_hex & 0xff) as u8,
        ];
        let loaded = assets::symbol_svg_white(canonical)
            .or_else(|| builtin_symbol_svg(canonical).map(str::to_owned))
            .and_then(|svg| render_svg_to_image(&svg, size_px, Some(rgb)));
        self.symbols.insert(key, loaded.clone());
        loaded
    }
}

fn resolve_symbol_alias(name: &str) -> &str {
    match name {
        "proprio.bluetooth" => "bluetooth",
        "proprio.calculadora" => "x.squareroot",
        "square.grid.3x3.fill" => "square.grid.2x2.fill",
        "waveform.path.ecg" => "waveform",
        "battery.25" => "battery.25percent",
        "alarm" | "stopwatch" => "timer",
        "arrow.down.circle" => "arrow.down.circle.fill",
        "photo" => "photo.fill",
        "internaldrive" => "internaldrive.fill",
        "doc" | "doc.text" => "note.text",
        other => other,
    }
}

fn builtin_symbol_svg(name: &str) -> Option<&'static str> {
    match name {
        "backward.fill" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="white" d="M12.5 6.2L4.2 12l8.3 5.8V6.2zm8.3 0L12.5 12l8.3 5.8V6.2z"/></svg>"#,
        ),
        "squares.leading.rectangle" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4.5" width="3.5" height="3.5" rx="0.8" fill="white" stroke="none"/><rect x="3" y="10.2" width="3.5" height="3.5" rx="0.8" fill="white" stroke="none"/><rect x="3" y="16" width="3.5" height="3.5" rx="0.8" fill="white" stroke="none"/><rect x="9.5" y="4.5" width="11.5" height="15" rx="2.4"/></svg>"#,
        ),
        "camera.viewfinder" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8.5V6a2 2 0 0 1 2-2h2.5M20 8.5V6a2 2 0 0 0-2-2h-2.5M4 15.5V18a2 2 0 0 0 2 2h2.5M20 15.5V18a2 2 0 0 1-2 2h-2.5"/><rect x="7.5" y="8" width="9" height="8" rx="1.6"/></svg>"#,
        ),
        "terminal" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="M7.5 10l3 2.5-3 2.5M12.5 15h4"/></svg>"#,
        ),
        "house" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="white"><path d="M12 3.5L3.5 10.8a1 1 0 0 0 .65 1.76H6v6.94a1 1 0 0 0 1 1h3.5v-5.5h3V20.5H17a1 1 0 0 0 1-1v-6.94h1.85a1 1 0 0 0 .65-1.76L12 3.5z"/></svg>"#,
        ),
        _ => None,
    }
}

/// Register system CJK/Latin fonts with GPUI's text system and return the primary font family.
pub fn register_fonts(cx: &mut App) -> &'static str {
    let mut buffers: Vec<Cow<'static, [u8]>> = Vec::new();
    for path in assets::system_font_paths() {
        if let Ok(bytes) = std::fs::read(&path) {
            buffers.push(Cow::Owned(bytes));
        }
    }
    if !buffers.is_empty()
        && let Err(err) = cx.text_system().add_fonts(buffers)
    {
        eprintln!("WacOS GPUI font registration warning: {err:#}");
    }
    "Noto Sans CJK SC"
}
