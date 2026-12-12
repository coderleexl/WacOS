//! GPU translation of comum/tahoe.rs::scene_begin/scene_draw (scrolling UI blur).
//!
//! Integration contract, tied to the pinned egui_glow 0.33.3 renderer:
//! - Append `begin`, ordinary UI shapes, and `end` to the SAME PaintList, in order.
//! - Use a full native viewport `canvas` for both callbacks, absolute DIP `area`.
//! - Do not put another GL PaintCallback, viewport, or nested scene between them.
//! - Paint toolbar controls and scrollbars AFTER `end`; draw scene content under
//!   the toolbar before `end` while restricting input separately.
//! - `Painter::prepare_painting` restores meshes' GL state but deliberately does
//!   not bind a framebuffer. The original Painter thus draws its text/font/SVG
//!   meshes directly into our transparent FBO, using its existing texture table.
//!   No readback, copied wallpaper, second mesh renderer or per-frame CPU image.
//! - Create from eframe's current-context creation callback; call `destroy` from
//!   App::on_exit, with that GL context current. Drop cannot safely issue GL calls.
//!
//! If target creation fails, begin restores the native framebuffer and records
//! `last_error`; subsequent ordinary shapes render directly. The caller can use
//! this error to choose the hard-clipped fallback on the next layout frame.

use eframe::{egui, egui_glow, glow};
use glow::HasContext;
use std::sync::{Arc, Mutex};

/// CPU-side callback boundaries only; meshes between begin/end are separate.
/// Kept std-only so independent scroll fixtures need no application module.
struct ScrollTraceSpan {
    stage: &'static str,
    slot: usize,
    size: [u32; 2],
    started_utc_us: u128,
    started: std::time::Instant,
}

impl ScrollTraceSpan {
    fn begin(stage: &'static str, slot: usize, size: [u32; 2]) -> Option<Self> {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENABLED.get_or_init(|| std::env::var("WACOS_GENIE_TRACE").is_ok_and(|v| v == "1")) {
            return None;
        }
        Some(Self {
            stage,
            slot,
            size,
            started_utc_us: scroll_trace_utc_us(),
            started: std::time::Instant::now(),
        })
    }
}

fn scroll_trace_utc_us() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros()
}

impl Drop for ScrollTraceSpan {
    fn drop(&mut self) {
        let cpu_side_us = self.started.elapsed().as_micros();
        let utc_us = scroll_trace_utc_us();
        eprintln!(
            "SCROLL_TRACE {{\"event\":\"scroll_span\",\"stage\":\"{}\",\"slot\":{},\"size_px\":{:?},\"started_utc_us\":{},\"utc_us\":{},\"cpu_side_us\":{}}}",
            self.stage, self.slot, self.size, self.started_utc_us, utc_us, cpu_side_us,
        );
    }
}

const SLOT_COUNT: usize = 4;

#[derive(Clone, Copy, Debug)]
pub struct RoundedClip {
    pub rect: egui::Rect,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct SceneStyle {
    /// Absolute logical coordinates in this native viewport.
    pub area: egui::Rect,
    /// Top band in DIP. Source settings content=62, sidebar=search bottom+12.
    pub band: f32,
    /// Straight-alpha sRGB background fade; source content uses alpha .9.
    pub fade: [f32; 4],
    pub clip: Option<RoundedClip>,
}

struct Scene {
    size: [u32; 2],
    source: glow::Texture,
    horizontal: glow::Texture,
    vertical: glow::Texture,
}

pub struct ScrollRenderer {
    gl: Arc<glow::Context>,
    blur: glow::Program,
    composite: glow::Program,
    vao: glow::VertexArray,
    framebuffer: glow::Framebuffer,
    scenes: [Option<Scene>; SLOT_COUNT],
    active: Option<usize>,
    destroyed: bool,
    /// Sticky until the owner explicitly takes/clears it, so a successful second
    /// slot cannot hide a failed first slot in the same native frame.
    pub last_error: Option<String>,
}

impl ScrollRenderer {
    /// Must run while eframe's GL context is current.
    pub fn new(gl: Arc<glow::Context>) -> Result<Self, String> {
        let version = egui_glow::ShaderVersion::get(&gl);
        let prefix = if version.is_embedded() {
            "#version 300 es\nprecision highp float;\nprecision highp int;\n"
        } else {
            "#version 140\n"
        };
        // SAFETY: caller supplies the current eframe context; all handles are
        // owned here and partial initialization is explicitly unwound on error.
        unsafe {
            let blur = compile(&gl, prefix, include_str!("shaders/scroll_blur.frag"))?;
            let composite =
                match compile(&gl, prefix, include_str!("shaders/scroll_composite.frag")) {
                    Ok(program) => program,
                    Err(error) => {
                        gl.delete_program(blur);
                        return Err(error);
                    }
                };
            let vao = match gl.create_vertex_array() {
                Ok(vao) => vao,
                Err(error) => {
                    gl.delete_program(blur);
                    gl.delete_program(composite);
                    return Err(error);
                }
            };
            let framebuffer = match gl.create_framebuffer() {
                Ok(fbo) => fbo,
                Err(error) => {
                    gl.delete_program(blur);
                    gl.delete_program(composite);
                    gl.delete_vertex_array(vao);
                    return Err(error);
                }
            };
            Ok(Self {
                gl,
                blur,
                composite,
                vao,
                framebuffer,
                scenes: std::array::from_fn(|_| None),
                active: None,
                destroyed: false,
                last_error: None,
            })
        }
    }

    pub fn begin(
        renderer: &Arc<Mutex<Self>>,
        canvas: egui::Rect,
        slot: usize,
    ) -> egui::PaintCallback {
        let renderer = Arc::clone(renderer);
        egui::PaintCallback {
            rect: canvas,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut renderer) = renderer.lock() {
                    let target = painter.intermediate_fbo();
                    if let Err(error) = renderer.begin_scene(slot, info.screen_size_px, target) {
                        renderer.last_error = Some(error);
                    }
                }
            })),
        }
    }

    pub fn end(
        renderer: &Arc<Mutex<Self>>,
        canvas: egui::Rect,
        slot: usize,
        style: SceneStyle,
    ) -> egui::PaintCallback {
        let renderer = Arc::clone(renderer);
        egui::PaintCallback {
            rect: canvas,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut renderer) = renderer.lock() {
                    if let Err(error) =
                        renderer.end_scene(slot, &info, painter.intermediate_fbo(), style)
                    {
                        renderer.last_error = Some(error);
                    }
                }
            })),
        }
    }

    pub(super) fn begin_scene(
        &mut self,
        slot: usize,
        size: [u32; 2],
        target: Option<glow::Framebuffer>,
    ) -> Result<(), String> {
        let _trace = ScrollTraceSpan::begin("begin_scene", slot, size);
        // SAFETY: called only from egui_glow with current context. The native
        // target is restored BEFORE validation/allocation and never cleared.
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, target);
        }
        if self.active.take().is_some() {
            return Err("Nested/unpaired scroll scene callbacks".into());
        }
        if self.destroyed || slot >= SLOT_COUNT {
            return Err("Unavailable scroll scene renderer or invalid slot".into());
        }
        let max = unsafe { self.gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) }.max(0) as u32;
        if size[0] == 0
            || size[1] == 0
            || size[0] > max
            || size[1] > max
            || u64::from(size[0]) * u64::from(size[1]) > 32 * 1024 * 1024
        {
            return Err(format!(
                "Scroll scene viewport exceeds texture limit: {size:?}"
            ));
        }
        if self.scenes[slot]
            .as_ref()
            .is_none_or(|scene| scene.size != size)
        {
            let scene = self.allocate_scene(size, target)?;
            if let Some(old) = self.scenes[slot].replace(scene) {
                self.delete_scene(old);
            }
        }
        let source = self.scenes[slot].as_ref().unwrap().source;
        // Only the successfully allocated offscreen target may be cleared.
        unsafe {
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            self.gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(source),
                0,
            );
            self.gl.disable(glow::SCISSOR_TEST);
            self.gl.color_mask(true, true, true, true);
            self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
        self.active = Some(slot);
        // egui_glow now restores mesh state, while preserving this FBO binding.
        Ok(())
    }

    fn allocate_scene(
        &self,
        size: [u32; 2],
        target: Option<glow::Framebuffer>,
    ) -> Result<Scene, String> {
        let mut textures = Vec::new();
        // SAFETY: allocation runs in begin callback. All temporary handles are
        // cleaned up on failure, and the native target is restored on every path.
        let result = unsafe {
            (|| {
                for _ in 0..3 {
                    let texture = self.gl.create_texture()?;
                    textures.push(texture);
                    self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                    self.gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MIN_FILTER,
                        glow::LINEAR as i32,
                    );
                    self.gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_MAG_FILTER,
                        glow::LINEAR as i32,
                    );
                    self.gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_WRAP_S,
                        glow::MIRRORED_REPEAT as i32,
                    );
                    self.gl.tex_parameter_i32(
                        glow::TEXTURE_2D,
                        glow::TEXTURE_WRAP_T,
                        glow::MIRRORED_REPEAT as i32,
                    );
                    self.gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        size[0] as i32,
                        size[1] as i32,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(None),
                    );
                    self.gl
                        .bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
                    self.gl.framebuffer_texture_2d(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(texture),
                        0,
                    );
                    if self.gl.check_framebuffer_status(glow::FRAMEBUFFER)
                        != glow::FRAMEBUFFER_COMPLETE
                    {
                        return Err("Incomplete scroll scene framebuffer".to_owned());
                    }
                    self.gl.disable(glow::SCISSOR_TEST);
                    self.gl.color_mask(true, true, true, true);
                    self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    self.gl.clear(glow::COLOR_BUFFER_BIT);
                }
                Ok(Scene {
                    size,
                    source: textures[0],
                    horizontal: textures[1],
                    vertical: textures[2],
                })
            })()
        };
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, target);
        }
        if result.is_err() {
            for texture in textures {
                unsafe {
                    self.gl.delete_texture(texture);
                }
            }
        }
        result
    }

    pub(super) fn end_scene(
        &mut self,
        slot: usize,
        info: &egui::PaintCallbackInfo,
        target: Option<glow::Framebuffer>,
        style: SceneStyle,
    ) -> Result<(), String> {
        let _trace = ScrollTraceSpan::begin("end_scene", slot, info.screen_size_px);
        // Restore even when the begin callback failed, so siblings/toolbar always
        // draw into the native window. No native framebuffer clear occurs here.
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, target);
        }
        if self.active.take() != Some(slot) {
            return Ok(());
        }
        let Some(scene) = self.scenes.get(slot).and_then(Option::as_ref) else {
            return Err("Scroll scene missing at end".into());
        };
        let ppp = info.pixels_per_point;
        if self.destroyed
            || scene.size != info.screen_size_px
            || !ppp.is_finite()
            || ppp <= 0.0
            || !style.area.is_finite()
            || !style.band.is_finite()
        {
            return Err("Invalid scroll scene coordinates or density".into());
        }
        let size = scene.size;
        let gl = &self.gl;
        let screen = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0] as f32 / ppp, size[1] as f32 / ppp),
        );
        let area = style.area.intersect(info.clip_rect).intersect(screen);
        if !area.is_positive() {
            return Ok(());
        }
        // SAFETY: all textures/FBO/programs belong to this renderer. This block
        // contains no early returns after rebinding the FBO; final target restore
        // is unconditional. eframe restores VAO/program/viewport after callback.
        unsafe {
            gl.bind_vertex_array(Some(self.vao));
            gl.viewport(0, 0, size[0] as i32, size[1] as i32);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.enable(glow::SCISSOR_TEST);
            gl.color_mask(true, true, true, true);
            gl.active_texture(glow::TEXTURE0);
            if style.band > 0.0 {
                let sigma = 12.0 * ppp;
                let support = (3.0 * sigma).ceil() / ppp;
                let edge = style.area.top() + style.band;
                let horizontal = egui::Rect::from_min_max(
                    egui::pos2(area.left(), (style.area.top() - support).max(0.0)),
                    egui::pos2(area.right(), (edge + support).min(screen.bottom())),
                );
                let vertical = egui::Rect::from_min_max(
                    egui::pos2(area.left(), style.area.top().max(0.0)),
                    egui::pos2(area.right(), edge.min(screen.bottom())),
                );
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
                gl.use_program(Some(self.blur));
                gl.uniform_1_i32(gl.get_uniform_location(self.blur, "u_image").as_ref(), 0);
                gl.uniform_1_f32(
                    gl.get_uniform_location(self.blur, "u_sigma").as_ref(),
                    sigma,
                );
                let kernel = paired_kernel(sigma);
                gl.uniform_1_i32(
                    gl.get_uniform_location(self.blur, "u_kernel_count")
                        .as_ref(),
                    kernel.as_ref().map_or(0, |kernel| kernel.len() as i32),
                );
                if let Some(kernel) = &kernel {
                    gl.uniform_2_f32_slice(
                        gl.get_uniform_location(self.blur, "u_kernel[0]").as_ref(),
                        kernel.as_flattened(),
                    );
                }
                for (input, output, direction, region) in [
                    (
                        scene.source,
                        scene.horizontal,
                        [1.0 / size[0] as f32, 0.0],
                        horizontal,
                    ),
                    (
                        scene.horizontal,
                        scene.vertical,
                        [0.0, 1.0 / size[1] as f32],
                        vertical,
                    ),
                ] {
                    gl.framebuffer_texture_2d(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(output),
                        0,
                    );
                    gl.bind_texture(glow::TEXTURE_2D, Some(input));
                    gl.uniform_2_f32(
                        gl.get_uniform_location(self.blur, "u_step").as_ref(),
                        direction[0],
                        direction[1],
                    );
                    set_scissor(gl, region, size, ppp);
                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                }
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, target);
            gl.use_program(Some(self.composite));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(scene.source));
            gl.uniform_1_i32(
                gl.get_uniform_location(self.composite, "u_scene").as_ref(),
                0,
            );
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(scene.vertical));
            gl.uniform_1_i32(
                gl.get_uniform_location(self.composite, "u_blur").as_ref(),
                1,
            );
            gl.uniform_2_f32(
                gl.get_uniform_location(self.composite, "u_screen_points")
                    .as_ref(),
                screen.width(),
                screen.height(),
            );
            gl.uniform_1_f32(
                gl.get_uniform_location(self.composite, "u_pixels_per_point")
                    .as_ref(),
                ppp,
            );
            gl.uniform_1_f32(
                gl.get_uniform_location(self.composite, "u_top").as_ref(),
                style.area.top(),
            );
            gl.uniform_1_f32(
                gl.get_uniform_location(self.composite, "u_band").as_ref(),
                style.band.max(0.0),
            );
            gl.uniform_4_f32_slice(
                gl.get_uniform_location(self.composite, "u_fade").as_ref(),
                &style.fade,
            );
            gl.uniform_1_i32(
                gl.get_uniform_location(self.composite, "u_clip_enabled")
                    .as_ref(),
                i32::from(style.clip.is_some()),
            );
            if let Some(clip) = style.clip {
                gl.uniform_4_f32(
                    gl.get_uniform_location(self.composite, "u_clip").as_ref(),
                    clip.rect.left(),
                    clip.rect.top(),
                    clip.rect.right(),
                    clip.rect.bottom(),
                );
                gl.uniform_1_f32(
                    gl.get_uniform_location(self.composite, "u_radius").as_ref(),
                    clip.radius.max(0.0),
                );
            }
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            set_scissor(gl, area, size, ppp);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE0);
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                return Err(format!("Scroll scene GL error: 0x{error:x}"));
            }
        }
        Ok(())
    }

    fn delete_scene(&self, scene: Scene) {
        // SAFETY: called only by GL-current allocation or explicit destroy.
        unsafe {
            for texture in [scene.source, scene.horizontal, scene.vertical] {
                self.gl.delete_texture(texture);
            }
        }
    }

    /// Explicit GL-current lifecycle endpoint. Safe to call more than once.
    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        self.active = None;
        for index in 0..SLOT_COUNT {
            if let Some(scene) = self.scenes[index].take() {
                self.delete_scene(scene);
            }
        }
        // SAFETY: caller ensures the context is current before eframe destroys it.
        unsafe {
            self.gl.delete_framebuffer(self.framebuffer);
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_program(self.blur);
            self.gl.delete_program(self.composite);
        }
    }
}

/// Combine adjacent weights through LINEAR texture sampling without changing
/// the discrete Gaussian's radius, normalization or premultiplied RGBA. A pair
/// a*f(i) + b*f(i+1) equals (a+b)*f_linear(i + b/(a+b)), including mirrored edges.
/// The source sigma12 DIP needs radius72 at 2x, beyond the menu kernel's limit.
/// Larger densities that exceed the uniform array retain the original shader.
fn paired_kernel(sigma: f32) -> Option<Vec<[f32; 2]>> {
    let radius = (3.0 * sigma).ceil() as usize;
    if radius > 256 {
        return None;
    }
    let weights: Vec<f32> = (0..=radius)
        .map(|i| (-0.5 * (i * i) as f32 / (sigma * sigma)).exp())
        .collect();
    let total: f32 = (-(radius as i32)..=radius as i32)
        .map(|i| weights[i.unsigned_abs() as usize])
        .sum();
    let mut pairs = vec![[0.0, weights[0] / total]];
    for i in (1..=radius).step_by(2) {
        let a = weights[i];
        let b = weights.get(i + 1).copied().unwrap_or_default();
        let weight = a + b;
        if weight > 0.0 {
            pairs.push([i as f32 + b / weight, weight / total]);
        }
    }
    Some(pairs)
}

unsafe fn set_scissor(gl: &glow::Context, rect: egui::Rect, size: [u32; 2], ppp: f32) {
    let x0 = (rect.left() * ppp).floor().clamp(0.0, size[0] as f32) as i32;
    let x1 = (rect.right() * ppp).ceil().clamp(0.0, size[0] as f32) as i32;
    let y0 = (rect.top() * ppp).floor().clamp(0.0, size[1] as f32) as i32;
    let y1 = (rect.bottom() * ppp).ceil().clamp(0.0, size[1] as f32) as i32;
    // SAFETY: bounded native framebuffer coordinates and nonnegative extents.
    unsafe {
        gl.scissor(x0, size[1] as i32 - y1, (x1 - x0).max(0), (y1 - y0).max(0));
    }
}

unsafe fn compile(
    gl: &glow::Context,
    prefix: &str,
    fragment: &str,
) -> Result<glow::Program, String> {
    // SAFETY: caller is GL-current; partial shader/program creation is unwound.
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        let result = (|| {
            for (kind, source) in [
                (
                    glow::VERTEX_SHADER,
                    include_str!("shaders/scroll_quad.vert"),
                ),
                (glow::FRAGMENT_SHADER, fragment),
            ] {
                let shader = gl.create_shader(kind)?;
                shaders.push(shader);
                gl.shader_source(shader, &format!("{prefix}{source}"));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            Ok(program)
        })();
        for shader in shaders {
            gl.delete_shader(shader);
        }
        if result.is_err() {
            gl.delete_program(program);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::paired_kernel;

    // Independent f64 convolution over premultiplied RGBA, with a tiny input
    // that forces repeated mirror crossings even for the 2x radius72 kernel.
    const TEXELS: [[f64; 4]; 7] = [
        [0.0, 0.0, 0.0, 0.0],
        [0.12, 0.03, 0.06, 0.15],
        [0.8, 0.2, 0.1, 1.0],
        [0.04, 0.39, 0.16, 0.5],
        [0.03, 0.06, 0.09, 0.1],
        [0.2, 0.3, 0.6, 0.75],
        [0.9, 0.9, 0.7, 1.0],
    ];

    fn mirrored(index: i32) -> [f64; 4] {
        let size = TEXELS.len() as i32;
        let folded = index.rem_euclid(2 * size);
        TEXELS[if folded < size {
            folded
        } else {
            2 * size - 1 - folded
        } as usize]
    }

    fn linear(position: f64) -> [f64; 4] {
        let left = position.floor() as i32;
        let fraction = position - f64::from(left);
        let a = mirrored(left);
        let b = mirrored(left + 1);
        std::array::from_fn(|channel| a[channel] * (1.0 - fraction) + b[channel] * fraction)
    }

    #[test]
    fn paired_scroll_matches_discrete_rgba_at_mirrored_edges() {
        for density in [1.0_f32, 1.25, 2.0] {
            let sigma = 12.0 * density;
            let kernel = paired_kernel(sigma).unwrap();
            let radius = (3.0 * f64::from(sigma)).ceil() as i32;
            for origin in [-2, 0, 1, 3, 6, 8] {
                let mut expected = [0.0; 4];
                let mut total = 0.0;
                for offset in -radius..=radius {
                    let weight =
                        (-0.5 * f64::from(offset).powi(2) / f64::from(sigma).powi(2)).exp();
                    let value = mirrored(origin + offset);
                    total += weight;
                    for channel in 0..4 {
                        expected[channel] += value[channel] * weight;
                    }
                }
                let mut actual = mirrored(origin).map(|value| value * f64::from(kernel[0][1]));
                for [offset, weight] in kernel.iter().skip(1) {
                    let a = linear(f64::from(origin) - f64::from(*offset));
                    let b = linear(f64::from(origin) + f64::from(*offset));
                    for channel in 0..4 {
                        actual[channel] += (a[channel] + b[channel]) * f64::from(*weight);
                    }
                }
                for channel in 0..4 {
                    let error = (actual[channel] - expected[channel] / total).abs();
                    assert!(
                        error < 3e-6,
                        "density={density}, origin={origin}, channel={channel}: {error}"
                    );
                }
                assert!(actual[..3]
                    .iter()
                    .all(|&color| color >= 0.0 && color <= actual[3]));
            }
        }
    }

    #[test]
    fn fractional_and_two_x_kernels_keep_the_entire_support() {
        assert_eq!(paired_kernel(12.0).unwrap().len(), 19);
        let fractional = paired_kernel(15.0).unwrap();
        assert_eq!(fractional.len(), 24);
        assert_eq!(fractional.last().unwrap()[0], 45.0);
        let doubled = paired_kernel(24.0).unwrap();
        assert_eq!(doubled.len(), 37);
        assert!(doubled.last().unwrap()[0] > 71.0);
        assert!(doubled.last().unwrap()[1] > 0.0);
    }

    #[test]
    fn oversized_kernels_fall_back_instead_of_truncating() {
        assert_eq!(paired_kernel(85.25).unwrap().len(), 129);
        assert!(paired_kernel(86.0).is_none());
        assert!(paired_kernel(12.0 * 8.0).is_none());
    }
}
