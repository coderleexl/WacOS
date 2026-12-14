//! Tahoe Liquid Glass surface drawing on top of GPUI's custom Skia `paint_glass`.

use gpui::{
    BorderStyle, Bounds, BoxShadow, Corners, Pixels, Window, point, px, quad, rgba, size,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GlassPreset {
    Dock,
    Controls,
    Spotlight,
    Tooltip,
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w.max(0.0)), px(h.max(0.0))))
}

fn rgba_u32(r: u8, g: u8, b: u8, a: f32) -> u32 {
    let alpha = (a.clamp(0.0, 1.0) * 255.0).round() as u32;
    ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | alpha
}

/// Paint a layered Tahoe Liquid Glass surface using Skia's live backdrop blur + SkSL
/// refraction (`window.paint_glass`), tinted fill, elevation shadow, and subtle
/// analytical-AA DRRect rim border (no harsh white halo).
pub fn paint_glass_surface(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    radius: f32,
    opacity: f32,
    dark: bool,
    preset: GlassPreset,
) {
    let opacity = opacity.clamp(0.0, 1.0);
    if opacity <= 0.01
        || f32::from(bounds.size.width) <= 1.0
        || f32::from(bounds.size.height) <= 1.0
    {
        return;
    }
    let clamped_r = radius
        .min(f32::from(bounds.size.width) * 0.5)
        .min(f32::from(bounds.size.height) * 0.5)
        .max(0.0);
    let radii: Corners<Pixels> = px(clamped_r).into();

    let (sigma, refraction, fill_hex, border_hex, border_w, shadow_blur, shadow_y, shadow_a) =
        match (preset, dark) {
            (GlassPreset::Dock, true) => (
                10.0,
                20.0,
                rgba_u32(28, 34, 56, 0.28 * opacity),
                rgba_u32(255, 255, 255, 0.14 * opacity),
                1.0,
                16.0,
                8.0,
                0.32 * opacity,
            ),
            (GlassPreset::Dock, false) => (
                10.0,
                20.0,
                rgba_u32(246, 248, 255, 0.34 * opacity),
                rgba_u32(255, 255, 255, 0.36 * opacity),
                1.0,
                14.0,
                6.0,
                0.18 * opacity,
            ),
            (GlassPreset::Controls, true) => (
                11.0,
                16.0,
                rgba_u32(42, 46, 70, 0.32 * opacity),
                rgba_u32(255, 255, 255, 0.22 * opacity),
                1.0,
                14.0,
                8.0,
                0.26 * opacity,
            ),
            (GlassPreset::Controls, false) => (
                11.0,
                16.0,
                rgba_u32(245, 248, 255, 0.38 * opacity),
                rgba_u32(255, 255, 255, 0.52 * opacity),
                1.0,
                14.0,
                8.0,
                0.16 * opacity,
            ),
            (GlassPreset::Spotlight, true) => (
                14.0,
                14.0,
                rgba_u32(24, 26, 36, 0.74 * opacity),
                rgba_u32(255, 255, 255, 0.20 * opacity),
                1.0,
                24.0,
                14.0,
                0.42 * opacity,
            ),
            (GlassPreset::Spotlight, false) => (
                14.0,
                14.0,
                rgba_u32(248, 249, 252, 0.80 * opacity),
                rgba_u32(255, 255, 255, 0.58 * opacity),
                1.0,
                24.0,
                14.0,
                0.22 * opacity,
            ),
            (GlassPreset::Tooltip, true) => (
                8.0,
                10.0,
                rgba_u32(26, 30, 44, 0.72 * opacity),
                rgba_u32(255, 255, 255, 0.22 * opacity),
                1.0,
                10.0,
                5.0,
                0.28 * opacity,
            ),
            (GlassPreset::Tooltip, false) => (
                8.0,
                10.0,
                rgba_u32(248, 250, 255, 0.78 * opacity),
                rgba_u32(255, 255, 255, 0.55 * opacity),
                1.0,
                10.0,
                5.0,
                0.18 * opacity,
            ),
        };

    // 1. Soft elevation drop shadow behind the glass surface.
    window.paint_drop_shadows(
        bounds,
        radii,
        &[
            BoxShadow::new(
                px(0.0),
                px(shadow_y),
                rgba(rgba_u32(8, 10, 28, shadow_a)).into(),
            )
            .blur_radius(px(shadow_blur)),
        ],
    );

    // 2. Real Skia backdrop blur + SkSL edge refraction.
    window.paint_glass(bounds, radii, px(sigma), px(refraction));

    // 3. Translucent tint body + crisp Skia DRRect rim border (no foggy white halo).
    window.paint_quad(quad(
        bounds,
        radii,
        rgba(fill_hex),
        px(border_w),
        rgba(border_hex),
        BorderStyle::Solid,
    ));
}
