//! Linux GPU translation of WacOS's backdrop_rg.rs optical pipeline.
//!
//! The caller supplies the backdrop image. This renderer does not obtain desktop
//! pixels and must not be described as desktop capture. GL resources are created
//! in eframe's creation callback, used only inside egui_glow paint callbacks, and
//! destroyed from App::on_exit while that same context is current.
//! The only unsafe code is the OpenGL FFI boundary, with owned resource handles.

use eframe::{egui, egui_glow, glow};
use glow::HasContext;
use std::sync::{Arc, Mutex};

/// Complete the current viewport's hidden opening frame before exposing it.
/// Called only from the final egui_glow callback, while this GL context is
/// current. Keep the synchronization in the existing OpenGL FFI boundary.
pub(super) fn finish_frame(gl: &glow::Context) -> Result<(), String> {
    unsafe {
        gl.finish();
        match gl.get_error() {
            glow::NO_ERROR => Ok(()),
            error => Err(format!("菜单首画 OpenGL 错误：{error:#x}")),
        }
    }
}

/// Standalone fixtures include this module without window_effects. Keep the
/// opt-in submission-side timing self-contained: no GPU wait or readback.
struct GlassTraceSpan {
    stage: &'static str,
    kind: &'static str,
    size: [u32; 2],
    screen_size: [u32; 2],
    source_size: [u32; 2],
    cache_entries: usize,
    captured: bool,
    pending_image: bool,
    started_utc_us: u128,
    started: std::time::Instant,
}

impl GlassTraceSpan {
    fn begin(
        stage: &'static str,
        renderer: &GlassRenderer,
        info: &egui::PaintCallbackInfo,
        style: Option<GlassStyle>,
    ) -> Option<Self> {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENABLED.get_or_init(|| std::env::var("WACOS_GENIE_TRACE").is_ok_and(|v| v == "1")) {
            return None;
        }
        Some(Self {
            stage,
            kind: match style {
                Some(s) if s.menu.is_some() => "menu",
                Some(s) if s.native_frost => "native_frost",
                Some(_) => "shell",
                None => "wallpaper",
            },
            size: [info.viewport.width(), info.viewport.height()]
                .map(|v| (v * info.pixels_per_point).round().max(0.0) as u32),
            screen_size: info.screen_size_px,
            source_size: renderer.source_size,
            cache_entries: renderer.blur_cache.len(),
            captured: renderer.framebuffer_source,
            pending_image: renderer.pending_image.is_some(),
            started_utc_us: glass_trace_utc_us(),
            started: std::time::Instant::now(),
        })
    }
}

fn glass_trace_utc_us() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros()
}

impl Drop for GlassTraceSpan {
    fn drop(&mut self) {
        let cpu_side_us = self.started.elapsed().as_micros();
        let utc_us = glass_trace_utc_us();
        // All string fields are static identifiers; arrays/bools are valid JSON.
        // capture_to includes paint, so these nested spans must not be summed.
        eprintln!(
            "GLASS_TRACE {{\"event\":\"glass_span\",\"stage\":\"{}\",\"kind\":\"{}\",\"size_px\":{:?},\"screen_size_px\":{:?},\"source_size\":{:?},\"cache_entries\":{},\"captured\":{},\"pending_image\":{},\"started_utc_us\":{},\"utc_us\":{},\"cpu_side_us\":{}}}",
            self.stage, self.kind, self.size, self.screen_size, self.source_size, self.cache_entries,
            self.captured, self.pending_image, self.started_utc_us, utc_us, cpu_side_us,
        );
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GlassStyle {
    pub radius: f32,
    /// Native window frost from comum/tahoe.rs; keeps the Shell optical path separate.
    pub native_frost: bool,
    /// Context-menu card over a captured application framebuffer. The source
    /// delegates backdrop blur to Windows; this explicit Linux Gaussian is an
    /// adapter, not a claim about the undocumented HostBackdropBrush kernel.
    pub menu: Option<MenuMaterial>,
    /// Composition color-brush face, before the app's `tint` overlay. Native
    /// mode quantizes this to u8 exactly as tahoe::ucol; alpha .97 reduces transparency.
    pub native_face: [f32; 4],
    pub refraction: f32,
    pub tint_strength: f32,
    /// Tahoe's Clear/Tinted preference; distinct from a material's base color.
    pub tinted: bool,
    /// Base straight-alpha sRGB tint. Alpha follows upstream tint_strength.
    pub tint: [f32; 4],
    pub dark: bool,
    pub opacity: f32,
    pub min_frost: f32,
    pub chromatic: bool,
    /// comum::vidro::borda clear material (no dark outer stroke).
    pub clear_border: bool,
    pub border_strength: f32,
    pub specular: f32,
    /// Relative light position, or [-1,-1] for the upstream default top-left.
    pub pointer: [f32; 2],
}

#[derive(Clone, Copy, Debug)]
pub struct MenuMaterial {
    pub face: [f32; 4],
    pub blur_physical: f32,
    pub shadow_sigma: f32,
    pub shadow_offset: [f32; 2],
    pub shadow_alpha: f32,
    pub rim: bool,
}

impl Default for GlassStyle {
    fn default() -> Self {
        Self {
            radius: 20.0,
            native_frost: false,
            menu: None,
            native_face: [0.95, 0.95, 0.955, 0.71],
            refraction: 0.6,
            tint_strength: 0.5,
            tinted: false,
            tint: [1.0, 1.0, 1.0, 0.0],
            dark: false,
            opacity: 1.0,
            min_frost: 0.0,
            chromatic: true,
            clear_border: true,
            border_strength: 1.0,
            specular: 1.0,
            pointer: [-1.0; 2],
        }
    }
}

struct Blurred {
    key: i32,
    mirrored: bool,
    horizontal: glow::Texture,
    vertical: glow::Texture,
}

pub struct GlassRenderer {
    gl: Arc<glow::Context>,
    program: glow::Program,
    blur_program: glow::Program,
    vao: glow::VertexArray,
    source: glow::Texture,
    snell: glow::Texture,
    noise: glow::Texture,
    framebuffer: glow::Framebuffer,
    source_size: [u32; 2],
    blur_size: [u32; 2],
    blur_cache: Vec<Blurred>,
    pending_image: Option<image::RgbaImage>,
    framebuffer_source: bool,
    /// Image-relative UV pan: applied consistently to clear and refracted image.
    pub pan: [f32; 2],
    pub last_error: Option<String>,
    destroyed: bool,
}

impl GlassRenderer {
    /// Call from eframe's creation callback with its current GL context.
    pub fn new(gl: Arc<glow::Context>, image: &image::RgbaImage) -> Result<Self, String> {
        if image.width() == 0 || image.height() == 0 {
            return Err("Empty backdrop image".into());
        }
        let version = egui_glow::ShaderVersion::get(&gl);
        let prefix = if version.is_embedded() {
            "#version 300 es\nprecision highp float;\nprecision highp int;\n"
        } else {
            "#version 140\n"
        };
        // SAFETY: eframe calls creation with this context current. Every shader,
        // texture, VAO and framebuffer is owned by this renderer.
        unsafe {
            let program = compile(&gl, prefix, include_str!("shaders/glass.frag"))?;
            let blur_program = match compile(&gl, prefix, include_str!("shaders/blur.frag")) {
                Ok(p) => p,
                Err(e) => {
                    gl.delete_program(program);
                    return Err(e);
                }
            };
            let vao = gl.create_vertex_array()?;
            let source = texture(&gl, image.width(), image.height(), Some(image.as_raw()))?;
            let snell = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(snell));
            set_texture_parameters(&gl);
            let table = snell_lut();
            let bytes: Vec<u8> = table.iter().flat_map(|v| v.to_ne_bytes()).collect();
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::R32F as i32,
                257,
                1,
                0,
                glow::RED,
                glow::FLOAT,
                glow::PixelUnpackData::Slice(Some(&bytes)),
            );
            // Same 128×128 LCG grain as backdrop_rg.rs (seed 7), not a
            // time-varying hash: the material must not sparkle while idle.
            let mut seed = 7_u32;
            let grain: Vec<u8> = (0..128 * 128)
                .flat_map(|_| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    let value = ((seed >> 16) & 255) as u8;
                    [value, value, value, 255]
                })
                .collect();
            let noise = texture(&gl, 128, 128, Some(&grain))?;
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
            let framebuffer = gl.create_framebuffer()?;
            gl.bind_texture(glow::TEXTURE_2D, None);
            let mut this = Self {
                gl,
                program,
                blur_program,
                vao,
                source,
                snell,
                noise,
                framebuffer,
                source_size: [image.width(), image.height()],
                blur_size: [1, 1],
                blur_cache: Vec::new(),
                pending_image: None,
                framebuffer_source: false,
                pan: [0.0; 2],
                last_error: None,
                destroyed: false,
            };
            this.update_blur_size();
            Ok(this)
        }
    }

    /// Queue a new frame. Upload is deferred to the next GL paint callback.
    pub fn update_background(&mut self, image: &image::RgbaImage) {
        if image.width() > 0 && image.height() > 0 {
            self.pending_image = Some(image.clone());
        }
    }

    fn update_blur_size(&mut self) {
        // Preserve source resolution for visual comparisons. A lower-resolution
        // performance tier must be explicit, not silently change the material.
        self.blur_size = self.source_size;
    }

    pub fn background(renderer: &Arc<Mutex<Self>>, canvas: egui::Rect) -> egui::PaintCallback {
        Self::callback(renderer, canvas, canvas, None)
    }

    /// Read this native viewport after its shapes have been painted. eframe's
    /// immediate Glow viewports currently omit the Screenshot command handler.
    /// Use its existing framebuffer reader in the render callback, before swap.
    pub fn capture(
        canvas: egui::Rect,
        sender: std::sync::mpsc::SyncSender<Result<egui::ColorImage, String>>,
    ) -> egui::PaintCallback {
        egui::PaintCallback {
            rect: canvas,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                let [width, height] = info.screen_size_px;
                let result = if width == 0
                    || height == 0
                    || u64::from(width) * u64::from(height) > 32 * 1024 * 1024
                {
                    Err("截图尺寸超出范围".into())
                } else {
                    Ok(painter.read_screen_rgba([width, height]))
                };
                let _ = sender.try_send(result);
            })),
        }
    }

    pub fn glass(
        renderer: &Arc<Mutex<Self>>,
        rect: egui::Rect,
        canvas: egui::Rect,
        style: GlassStyle,
    ) -> egui::PaintCallback {
        Self::callback(
            renderer,
            Self::callback_rect(rect, style),
            canvas,
            Some(style),
        )
    }

    /// Native panel's outside stroke occupies one logical point beyond its body.
    /// Other wrappers (NativeSurface) must use the same viewport expansion; paint
    /// derives the original body from it. Shell callbacks remain unchanged.
    pub fn callback_rect(rect: egui::Rect, style: GlassStyle) -> egui::Rect {
        if style.menu.is_some() {
            rect.expand(24.0)
        } else if style.native_frost {
            rect.expand(1.0)
        } else {
            rect
        }
    }

    /// Captures only the owning app's already painted framebuffer on the GPU.
    /// Call before painting the menu's shadow/card, so neither feeds back into
    /// its own blur. A separate renderer keeps wallpaper and capture caches apart.
    pub(super) fn paint_captured(
        &mut self,
        info: &egui::PaintCallbackInfo,
        target: Option<glow::Framebuffer>,
        canvas: egui::Rect,
        style: GlassStyle,
    ) -> Result<(), String> {
        self.paint_captured_to(info, target, target, canvas, style)
    }

    /// Read the application backdrop before painting a menu into a separate
    /// transparent layer. The read texture and output FBO must remain distinct.
    pub(super) fn paint_captured_to(
        &mut self,
        info: &egui::PaintCallbackInfo,
        read_target: Option<glow::Framebuffer>,
        draw_target: Option<glow::Framebuffer>,
        canvas: egui::Rect,
        style: GlassStyle,
    ) -> Result<(), String> {
        let _trace = GlassTraceSpan::begin("capture_to", self, info, Some(style));
        if self.destroyed {
            return Err("Menu renderer already released".into());
        }
        let [width, height] = info.screen_size_px;
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 32 * 1024 * 1024 {
            return Err("Menu framebuffer dimensions out of range".into());
        }
        // SAFETY: invoked in the owning current Glow context. The read source
        // is eframe's current target and the destination texture belongs to us.
        unsafe {
            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.source));
            if self.source_size != [width, height] {
                self.gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    width as i32,
                    height as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                self.source_size = [width, height];
                self.update_blur_size();
                self.clear_blur_cache();
            }
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, read_target);
            self.gl.copy_tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                0,
                0,
                0,
                width as i32,
                height as i32,
            );
        }
        self.framebuffer_source = true;
        self.pending_image = None;
        self.paint(info, draw_target, canvas, Some(style))
    }

    fn callback(
        renderer: &Arc<Mutex<Self>>,
        rect: egui::Rect,
        canvas: egui::Rect,
        style: Option<GlassStyle>,
    ) -> egui::PaintCallback {
        let renderer = Arc::clone(renderer);
        egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut renderer) = renderer.lock() {
                    if renderer.destroyed {
                        return;
                    }
                    let result = renderer.paint(&info, painter.intermediate_fbo(), canvas, style);
                    if let Err(error) = result {
                        renderer.last_error = Some(error);
                    }
                }
            })),
        }
    }

    pub(super) fn paint(
        &mut self,
        info: &egui::PaintCallbackInfo,
        target: Option<glow::Framebuffer>,
        canvas: egui::Rect,
        style: Option<GlassStyle>,
    ) -> Result<(), String> {
        let _trace = GlassTraceSpan::begin("paint", self, info, style);
        if canvas.width() <= 0.0 || canvas.height() <= 0.0 {
            return Ok(());
        }
        // SAFETY: executed by egui_glow with its context current, on its render
        // thread. Only owned GL handles and valid slices are passed into FFI.
        unsafe {
            let gl = Arc::clone(&self.gl);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.bind_vertex_array(Some(self.vao));
            let prepared = {
                if let Some(image) = self.pending_image.take() {
                    self.framebuffer_source = false;
                    gl.bind_texture(glow::TEXTURE_2D, Some(self.source));
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        image.width() as i32,
                        image.height() as i32,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(image.as_raw())),
                    );
                    self.source_size = [image.width(), image.height()];
                    self.clear_blur_cache();
                    self.update_blur_size();
                }
                if let Some(style) = style {
                    // Pixels per logical point in the image after cover fitting.
                    let image_per_point = (self.source_size[0] as f32 / canvas.width())
                        .min(self.source_size[1] as f32 / canvas.height());
                    // The Win32 Compositor host-backdrop works in physical
                    // pixels: unlike the D2D UI scene's 12-DIP blur, frost's 16
                    // is not scaled with DPI (set_panel scales only its geometry).
                    let logical_sigma = if let Some(menu) = style.menu {
                        menu.blur_physical.max(0.01) / info.pixels_per_point.max(0.1)
                    } else if style.native_frost {
                        16.0 / info.pixels_per_point.max(0.1)
                    } else {
                        (0.6 + 11.0 * style.tint_strength.clamp(0.0, 1.0)).max(style.min_frost)
                    };
                    let sigma = logical_sigma * image_per_point * self.blur_size[0] as f32
                        / self.source_size[0] as f32;
                    let region = (self.framebuffer_source && style.menu.is_some())
                        .then(|| self.menu_blur_region(info, canvas));
                    self.blurred(
                        sigma.max(0.01),
                        style.native_frost || style.menu.is_some(),
                        region,
                    )
                } else {
                    Ok(self.source)
                }
            };
            // Always restore the painter framebuffer and clip, including errors
            // during intermediate FBO setup. egui restores its remaining state.
            gl.bind_framebuffer(glow::FRAMEBUFFER, target);
            if style.is_some_and(|style| style.menu.is_some()) {
                // A menu's shadow extends outside the window near an edge.
                // Clamping the viewport would stretch the original local UVs
                // into a smaller rectangle. GL permits a negative origin;
                // retain the complete geometry and clip only the fragments.
                let ppp = info.pixels_per_point;
                let left = (info.viewport.left() * ppp).round() as i32;
                let right = (info.viewport.right() * ppp).round() as i32;
                let bottom =
                    info.screen_size_px[1] as i32 - (info.viewport.bottom() * ppp).round() as i32;
                let top =
                    info.screen_size_px[1] as i32 - (info.viewport.top() * ppp).round() as i32;
                gl.viewport(left, bottom, (right - left).max(0), (top - bottom).max(0));
            } else {
                let viewport = info.viewport_in_pixels();
                gl.viewport(
                    viewport.left_px,
                    viewport.from_bottom_px,
                    viewport.width_px,
                    viewport.height_px,
                );
            }
            let clip = info.clip_rect_in_pixels();
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(
                clip.left_px,
                clip.from_bottom_px,
                clip.width_px,
                clip.height_px,
            );
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            let input = prepared?;
            gl.use_program(Some(self.program));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(input));
            gl.uniform_1_i32(gl.get_uniform_location(self.program, "u_image").as_ref(), 0);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.snell));
            gl.uniform_1_i32(gl.get_uniform_location(self.program, "u_snell").as_ref(), 1);
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.noise));
            gl.uniform_1_i32(gl.get_uniform_location(self.program, "u_noise").as_ref(), 2);
            gl.active_texture(glow::TEXTURE0);
            let s = style.unwrap_or_default();
            let aspect_image = self.source_size[0] as f32 / self.source_size[1] as f32;
            let aspect_canvas = canvas.width() / canvas.height();
            let cover = if aspect_image > aspect_canvas {
                [aspect_canvas / aspect_image, 1.0]
            } else {
                [1.0, aspect_image / aspect_canvas]
            };
            for (name, value) in [
                ("u_radius", s.radius),
                ("u_refraction", s.refraction),
                ("u_tint_strength", s.tint_strength.clamp(0.0, 1.0)),
                ("u_opacity", s.opacity.clamp(0.0, 1.0)),
                ("u_pixel", 1.0 / info.pixels_per_point.max(0.1)),
                ("u_border_strength", s.border_strength.max(0.0)),
                ("u_specular", s.specular.max(0.0)),
            ] {
                gl.uniform_1_f32(gl.get_uniform_location(self.program, name).as_ref(), value);
            }
            for (name, value) in [
                ("u_background", style.is_none()),
                ("u_native_frost", s.native_frost),
                ("u_menu", s.menu.is_some()),
                ("u_dark", s.dark),
                ("u_chromatic", s.chromatic),
                ("u_clear_border", s.clear_border),
                ("u_tinted", s.tint[3] > 0.001),
            ] {
                gl.uniform_1_i32(
                    gl.get_uniform_location(self.program, name).as_ref(),
                    i32::from(value),
                );
            }
            for (name, values) in [
                ("u_canvas", [canvas.width(), canvas.height()]),
                ("u_cover", cover),
                ("u_pan", self.pan),
                ("u_pointer", s.pointer),
            ] {
                gl.uniform_2_f32(
                    gl.get_uniform_location(self.program, name).as_ref(),
                    values[0],
                    values[1],
                );
            }
            let r = if s.menu.is_some() {
                info.viewport.shrink(24.0)
            } else if s.native_frost && style.is_some() {
                info.viewport.shrink(1.0)
            } else {
                info.viewport
            };
            gl.uniform_4_f32(
                gl.get_uniform_location(self.program, "u_rect").as_ref(),
                r.left() - canvas.left(),
                r.top() - canvas.top(),
                r.width(),
                r.height(),
            );
            if let Some(menu) = s.menu {
                gl.uniform_4_f32_slice(
                    gl.get_uniform_location(self.program, "u_menu_face")
                        .as_ref(),
                    &menu.face,
                );
                gl.uniform_4_f32_slice(
                    gl.get_uniform_location(self.program, "u_menu_shadow")
                        .as_ref(),
                    &[
                        menu.shadow_sigma,
                        menu.shadow_offset[0],
                        menu.shadow_offset[1],
                        menu.shadow_alpha,
                    ],
                );
                gl.uniform_1_i32(
                    gl.get_uniform_location(self.program, "u_menu_rim").as_ref(),
                    i32::from(menu.rim),
                );
            }
            let mut tint = s.tint;
            if !s.native_frost && tint[3] > 0.001 {
                let strength = s.tint_strength.clamp(0.0, 1.0);
                tint[3] = if strength < 0.5 {
                    tint[3] * 2.0 * strength
                } else {
                    tint[3] + (1.0 - tint[3]) * (strength - 0.5) * 1.4
                };
                if s.min_frost > 0.0 {
                    tint[3] = tint[3].max(s.tint[3] * (0.70 + 0.6 * strength).min(1.0));
                }
            } else if !s.native_frost {
                tint[3] = 0.0;
            }
            if !s.native_frost && s.tinted {
                tint[3] += (1.0 - tint[3]) * 0.25;
            }
            gl.uniform_4_f32_slice(
                gl.get_uniform_location(self.program, "u_tint").as_ref(),
                &tint,
            );
            if s.native_frost {
                let face = s
                    .native_face
                    .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() / 255.0);
                gl.uniform_4_f32_slice(
                    gl.get_uniform_location(self.program, "u_native_face")
                        .as_ref(),
                    &face,
                );
                gl.uniform_2_f32_slice(
                    gl.get_uniform_location(self.program, "u_native_corner[0]")
                        .as_ref(),
                    native_corner(),
                );
            }
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                return Err(format!("Glass GL error: 0x{error:04x}"));
            }
        }
        Ok(())
    }

    /// Pixels the menu can sample from the final Gaussian texture, in its
    /// bottom-left framebuffer coordinates. Keep the original texture size and
    /// UV mapping; scissoring only avoids computing pixels no fragment uses.
    fn menu_blur_region(&self, info: &egui::PaintCallbackInfo, canvas: egui::Rect) -> [i32; 4] {
        let [width, height] = self.blur_size;
        let aspect_image = self.source_size[0] as f32 / self.source_size[1] as f32;
        let aspect_canvas = canvas.width() / canvas.height();
        let cover = if aspect_image > aspect_canvas {
            egui::vec2(aspect_canvas / aspect_image, 1.0)
        } else {
            egui::vec2(1.0, aspect_image / aspect_canvas)
        };
        let body = info
            .viewport
            .shrink(24.0)
            .expand(1.0 / info.pixels_per_point.max(0.1));
        let uv = |point: egui::Pos2| {
            ((point - canvas.min) / canvas.size() - egui::vec2(0.5, 0.5)) * cover
                + egui::vec2(0.5 + self.pan[0], 0.5 + self.pan[1])
        };
        let min = uv(body.min);
        let max = uv(body.max);
        // Two extra texels preserve bilinear interpolation and floating-point
        // rounding at fractional/DPI-scaled card edges. Out-of-canvas UVs use
        // the same clamped edge texel as the unscissored final texture.
        [
            ((min.x * width as f32).floor() as i32 - 2).clamp(0, width as i32 - 1),
            (((1.0 - max.y) * height as f32).floor() as i32 - 2).clamp(0, height as i32 - 1),
            ((max.x * width as f32).ceil() as i32 + 2).clamp(1, width as i32),
            (((1.0 - min.y) * height as f32).ceil() as i32 + 2).clamp(1, height as i32),
        ]
    }

    unsafe fn blurred(
        &mut self,
        sigma: f32,
        mirrored: bool,
        region: Option<[i32; 4]>,
    ) -> Result<glow::Texture, String> {
        let key = (sigma * 100.0).round() as i32;
        let cached = self
            .blur_cache
            .iter()
            .position(|cache| cache.key == key && cache.mirrored == mirrored);
        if !self.framebuffer_source {
            if let Some(index) = cached {
                return Ok(self.blur_cache[index].vertical);
            }
        }
        // Captured UI changes on each frame. Recompute into the same owned
        // textures; retaining a cache hit would freeze the menu backdrop, while
        // allocating a fresh full-screen pair every paint would cause churn.
        let reusable = cached.map(|index| self.blur_cache.remove(index));
        if self.blur_cache.len() >= 3 {
            let old = self.blur_cache.remove(0);
            self.gl.delete_texture(old.horizontal);
            self.gl.delete_texture(old.vertical);
        }
        let gl = &self.gl;
        let [w, h] = self.blur_size;
        let (horizontal, vertical) = match reusable {
            Some(cache) => (cache.horizontal, cache.vertical),
            None => {
                let horizontal = texture(gl, w, h, None)?;
                let vertical = match texture(gl, w, h, None) {
                    Ok(tex) => tex,
                    Err(error) => {
                        gl.delete_texture(horizontal);
                        return Err(error);
                    }
                };
                (horizontal, vertical)
            }
        };
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
        gl.viewport(0, 0, w as i32, h as i32);
        gl.use_program(Some(self.blur_program));
        gl.uniform_1_i32(
            gl.get_uniform_location(self.blur_program, "u_image")
                .as_ref(),
            0,
        );
        gl.uniform_1_f32(
            gl.get_uniform_location(self.blur_program, "u_sigma")
                .as_ref(),
            sigma,
        );
        let kernel = (self.framebuffer_source || mirrored)
            .then(|| paired_gaussian_kernel(sigma))
            .flatten();
        gl.uniform_1_i32(
            gl.get_uniform_location(self.blur_program, "u_kernel_count")
                .as_ref(),
            kernel.as_ref().map_or(0, |kernel| kernel.len() as i32),
        );
        if let Some(kernel) = &kernel {
            gl.uniform_2_f32_slice(
                gl.get_uniform_location(self.blur_program, "u_kernel[0]")
                    .as_ref(),
                kernel.as_flattened(),
            );
        }
        for (pass, (input, output, step, flip)) in [
            (
                self.source,
                horizontal,
                [1.0 / w as f32, 0.0],
                self.framebuffer_source,
            ),
            (horizontal, vertical, [0.0, 1.0 / h as f32], true),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some([left, bottom, right, top]) = region {
                // The vertical pass needs the horizontal intermediate above
                // and below the visible region by the complete kernel radius.
                // Captured framebuffers and both blur passes share GL's origin.
                // Mirroring remains at the real full-texture boundary.
                let padding = if pass == 0 {
                    (3.0 * sigma).ceil() as i32 + 1
                } else {
                    0
                };
                let bottom = (bottom - padding).max(0);
                let top = (top + padding).min(h as i32);
                gl.enable(glow::SCISSOR_TEST);
                gl.scissor(left, bottom, right - left, top - bottom);
            }
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(output),
                0,
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                gl.delete_texture(horizontal);
                gl.delete_texture(vertical);
                return Err("Glass blur framebuffer is incomplete".into());
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(input));
            if mirrored {
                // D2D BORDER_MODE_HARD mirrors the input at the full backdrop
                // boundary, while leaving the output size unchanged. Only
                // native frost changes addressing; restore it after each draw.
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_S,
                    glow::MIRRORED_REPEAT as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_T,
                    glow::MIRRORED_REPEAT as i32,
                );
            }
            gl.uniform_2_f32(
                gl.get_uniform_location(self.blur_program, "u_step")
                    .as_ref(),
                step[0],
                step[1],
            );
            gl.uniform_1_i32(
                gl.get_uniform_location(self.blur_program, "u_flip")
                    .as_ref(),
                i32::from(flip),
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            if mirrored {
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_S,
                    glow::CLAMP_TO_EDGE as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_T,
                    glow::CLAMP_TO_EDGE as i32,
                );
            }
        }
        self.blur_cache.push(Blurred {
            key,
            mirrored,
            horizontal,
            vertical,
        });
        Ok(vertical)
    }

    unsafe fn clear_blur_cache(&mut self) {
        for cache in self.blur_cache.drain(..) {
            self.gl.delete_texture(cache.horizontal);
            self.gl.delete_texture(cache.vertical);
        }
    }

    /// Call from eframe::App::on_exit, while the eframe context is current.
    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        // SAFETY: on_exit supplies the owning current context; handles are not
        // shared with egui and are deleted exactly once.
        unsafe {
            self.clear_blur_cache();
            self.gl.delete_program(self.program);
            self.gl.delete_program(self.blur_program);
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_texture(self.source);
            self.gl.delete_texture(self.snell);
            self.gl.delete_texture(self.noise);
            self.gl.delete_framebuffer(self.framebuffer);
        }
        self.destroyed = true;
    }
}

/// A linear sample at i + b/(a+b), weighted by a+b, equals the original
/// adjacent taps a*f(i) + b*f(i+1). Preserve all taps through ceil(3*sigma),
/// including mirrored native-frost/framebuffer edges; no downsampling or smaller blur.
fn paired_gaussian_kernel(sigma: f32) -> Option<Vec<[f32; 2]>> {
    if !sigma.is_finite() {
        return None;
    }
    let radius = (3.0 * sigma.max(0.01)).ceil() as usize;
    if radius > 256 {
        return None;
    }
    let weights: Vec<_> = (0..=radius)
        .map(|i| (-0.5 * (i * i) as f32 / (sigma * sigma).max(0.0001)).exp())
        .collect();
    let total: f32 = (-(radius as i32)..=radius as i32)
        .map(|i| weights[i.unsigned_abs() as usize])
        .sum();
    let mut kernel = vec![[0.0, weights[0] / total]];
    for i in (1..=radius).step_by(2) {
        let a = weights[i];
        let b = weights.get(i + 1).copied().unwrap_or_default();
        let weight = a + b;
        if weight > 0.0 {
            kernel.push([i as f32 + b / weight, weight / total]);
        }
    }
    Some(kernel)
}

unsafe fn set_texture_parameters(gl: &glow::Context) {
    for (parameter, value) in [
        (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, value as i32);
    }
}

unsafe fn texture(
    gl: &glow::Context,
    w: u32,
    h: u32,
    data: Option<&[u8]>,
) -> Result<glow::Texture, String> {
    let texture = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
    set_texture_parameters(gl);
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        w as i32,
        h as i32,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelUnpackData::Slice(data),
    );
    Ok(texture)
}

unsafe fn compile(
    gl: &glow::Context,
    prefix: &str,
    fragment: &str,
) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    let mut shaders = Vec::new();
    for (kind, source) in [
        (glow::VERTEX_SHADER, include_str!("shaders/fullscreen.vert")),
        (glow::FRAGMENT_SHADER, fragment),
    ] {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, &format!("{prefix}{source}"));
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let error = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            for shader in shaders {
                gl.delete_shader(shader);
            }
            gl.delete_program(program);
            return Err(format!("Glass shader compilation: {error}"));
        }
        gl.attach_shader(program, shader);
        shaders.push(shader);
    }
    gl.link_program(program);
    for shader in shaders {
        gl.detach_shader(program, shader);
        gl.delete_shader(shader);
    }
    if !gl.get_program_link_status(program) {
        let error = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(format!("Glass shader link: {error}"));
    }
    Ok(program)
}

/// Unit-radius continuous corner from comum/squircle.rs::perfil_sq. The native
/// shader scales this same 43-point polyline for body, inner and outer geometry.
fn native_corner() -> &'static [f32; 86] {
    static POINTS: std::sync::OnceLock<[f32; 86]> = std::sync::OnceLock::new();
    POINTS.get_or_init(|| {
        let smoothing = 0.6_f32;
        let p = 1.0 + smoothing;
        let arc_measure = 90.0 * (1.0 - smoothing);
        let arc_len = (arc_measure * 0.5).to_radians().sin() * std::f32::consts::SQRT_2;
        let alpha = (90.0 - arc_measure) * 0.5;
        let p34 = (alpha * 0.5).to_radians().tan();
        let beta = (45.0 * smoothing).to_radians();
        let c = p34 * beta.cos();
        let d = c * beta.tan();
        let b = (p - arc_len - c - d) / 3.0;
        let a = 2.0 * b;
        let p3 = [a + b + c, d];
        let p4 = [p3[0] + arc_len, p3[1] + arc_len];
        let mut values = Vec::with_capacity(86);
        let mut add = |x: f32, y: f32| {
            values.push(p - x);
            values.push(y);
        };
        let cubic = |points: [[f32; 2]; 4], t: f32| {
            let u = 1.0 - t;
            [0, 1].map(|axis| {
                u.powi(3) * points[0][axis]
                    + 3.0 * u * u * t * points[1][axis]
                    + 3.0 * u * t * t * points[2][axis]
                    + t.powi(3) * points[3][axis]
            })
        };
        for index in 0..=16 {
            let value = cubic(
                [[0.0, 0.0], [a, 0.0], [a + b, 0.0], p3],
                index as f32 / 16.0,
            );
            add(value[0], value[1]);
        }
        let center = [p - 1.0, 1.0];
        let a0 = (p3[1] - center[1]).atan2(p3[0] - center[0]);
        let a1 = (p4[1] - center[1]).atan2(p4[0] - center[0]);
        for index in 1..=10 {
            let angle = a0 + (a1 - a0) * index as f32 / 10.0;
            add(center[0] + angle.cos(), center[1] + angle.sin());
        }
        for index in 1..=16 {
            let value = cubic(
                [
                    p4,
                    [p4[0] + d, p4[1] + c],
                    [p4[0] + d, p4[1] + b + c],
                    [p4[0] + d, p4[1] + a + b + c],
                ],
                index as f32 / 16.0,
            );
            add(value[0], value[1]);
        }
        values
            .try_into()
            .expect("source continuous corner has 43 points")
    })
}

/// Identical sampling, normalization and constants to backdrop_rg.rs::snell_at.
fn snell_lut() -> [f32; 257] {
    let mut table = [0.0_f32; 257];
    let mut maximum = 0.0_f32;
    for (i, value) in table.iter_mut().enumerate() {
        let x = (i as f32 / 256.0).max(1e-4);
        let u = 1.0 - x;
        let slope = u * u * u / (1.0 - u * u * u * u).max(1e-6).powf(0.75) * 2.5;
        let angle = slope.atan();
        let refracted = (angle.sin() / 1.5).asin();
        *value = (angle - refracted).tan();
        maximum = maximum.max(*value);
    }
    for value in &mut table {
        *value = if maximum > 0.0 { *value / maximum } else { 0.0 };
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paired_gaussian_matches_full_rgba_kernel_at_mirrored_and_clamped_edges() {
        let pixels = [
            [0.0_f64, 0.0, 0.0, 0.0],
            [1.0, 0.2, 0.4, 1.0],
            [0.03, 0.1, 0.2, 0.2],
            [0.8, 0.7, 0.1, 0.8],
            [0.0, 0.0, 0.0, 0.0],
            [0.01, 0.015, 0.02, 0.02],
            [0.15, 0.5, 0.9, 1.0],
        ];
        for mirrored in [false, true] {
            let sample = |index: i32| {
                let len = pixels.len() as i32;
                let index = if mirrored {
                    let index = index.rem_euclid(len * 2);
                    if index < len {
                        index
                    } else {
                        len * 2 - 1 - index
                    }
                } else {
                    index.clamp(0, len - 1)
                };
                pixels[index as usize]
            };
            let linear = |position: f64| -> [f64; 4] {
                let index = position.floor() as i32;
                let fraction = position - f64::from(index);
                let left = sample(index);
                let right = sample(index + 1);
                std::array::from_fn(|channel| {
                    left[channel] * (1.0 - fraction) + right[channel] * fraction
                })
            };
            for sigma in [
                0.01_f32,
                0.7,
                1.0,
                7.5,
                16.0,
                21.0,
                28.8,
                48.0,
                85.33333,
                256.0 / 3.0,
            ] {
                let kernel = paired_gaussian_kernel(sigma).unwrap();
                assert!(kernel.len() <= 129);
                let radius = (3.0 * sigma).ceil() as i32;
                for origin in 0..pixels.len() as i32 {
                    // Independent full-tap RGBA convolution in double precision.
                    let mut expected = [0.0; 4];
                    let mut total = 0.0;
                    for offset in -radius..=radius {
                        let weight = (-0.5 * f64::from(offset).powi(2)
                            / f64::from(sigma).powi(2).max(0.0001))
                        .exp();
                        for (value, pixel) in expected.iter_mut().zip(sample(origin + offset)) {
                            *value += pixel * weight;
                        }
                        total += weight;
                    }
                    let expected = expected.map(|value| value / total);
                    let mut actual = sample(origin).map(|value| value * f64::from(kernel[0][1]));
                    for [offset, weight] in &kernel[1..] {
                        let left = linear(f64::from(origin) - f64::from(*offset));
                        let right = linear(f64::from(origin) + f64::from(*offset));
                        for ((value, left), right) in actual.iter_mut().zip(left).zip(right) {
                            *value += (left + right) * f64::from(*weight);
                        }
                    }
                    for (channel, (actual, expected)) in
                        actual.into_iter().zip(expected).enumerate()
                    {
                        assert!(
                            (actual - expected).abs() < 0.000002,
                            "sigma={sigma}, mirrored={mirrored}, origin={origin}, channel={channel}: {actual} != {expected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn paired_gaussian_retains_odd_tail_and_falls_back_without_truncation() {
        let sigma = 28.8_f32;
        let radius = (3.0 * sigma).ceil() as i32;
        assert_eq!(radius, 87);
        let kernel = paired_gaussian_kernel(sigma).unwrap();
        let tail = kernel.last().unwrap();
        assert_eq!(
            tail[0], radius as f32,
            "unpaired last tap stays at the exact radius"
        );
        let weight =
            |offset: i32| (-0.5 * f64::from(offset).powi(2) / f64::from(sigma).powi(2)).exp();
        let expected_tail = weight(radius) / (-radius..=radius).map(weight).sum::<f64>();
        assert!((f64::from(tail[1]) - expected_tail).abs() < 0.0000002);
        assert!(tail[1] > 0.0);
        assert_eq!(paired_gaussian_kernel(256.0 / 3.0).unwrap().len(), 129);
        for sigma in [
            85.5,
            86.0,
            100.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ] {
            assert!(
                paired_gaussian_kernel(sigma).is_none(),
                "sigma={sigma} must retain the full shader path"
            );
        }
    }

    #[test]
    fn upstream_refraction_lut_has_normalized_finite_falloff() {
        let lut = snell_lut();
        assert!((lut[0] - 1.0).abs() < 1e-6);
        assert!(lut[256].abs() < 1e-6);
        assert!(lut.iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0));
        assert!(lut.windows(2).all(|p| p[0] >= p[1]));
    }
}
