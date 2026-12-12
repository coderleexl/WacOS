//! Glow renderer for shell/genio.rs's default DirectComposition strip model.
//!
//! The pure `genie` module owns the original 20-knot Hermite curves and CPU
//! texture preparation. This module uploads those premultiplied textures and
//! inverts each sampled seven-coefficient homography in the fragment shader.
//! Lower-resolution levels draw first; each level draws bottom strips first,
//! with its row-average immediately below its regular image. The extra source
//! row in every non-final clip is retained. Global opacity is applied ONCE to
//! an offscreen group, rather than independently to overlapping strips.
//!
//! All public GL operations require eframe's current shared Glow context.
//! `prepare_genie_levels` belongs on a worker, before `prepare`; no file I/O or
//! GPU readback happens here. `clear` frees the snapshot/group but keeps shader
//! resources. `destroy` is idempotent; Drop intentionally performs no GL calls.
//! A renderer failure must make the owner use actual native minimize/restore,
//! never an old snapshot or a successful-looking substitute animation.

use eframe::{egui, egui_glow, glow};
use glow::HasContext;
use std::sync::Arc;
use wacos_linux_preview::genie::{
    GeniePlan, GenieStripFrame, GenieTextureLevel, RectPx, GENIE_DURATION_MS,
};

const MAX_PIXELS: u64 = 32 * 1024 * 1024;

struct LevelTextures {
    size: [u32; 2],
    strip_count: u32,
    regular: glow::Texture,
    averaged: glow::Texture,
}
struct Target {
    size: [u32; 2],
    texture: glow::Texture,
}
/// Only the successfully completed private group is retained. Plan/snapshot
/// mutations invalidate this record; parent, clip and PPP affect composition
/// only and must be applied afresh on every call.
#[derive(Clone, Copy, Debug)]
struct CachedGroup {
    elapsed_ms: f64,
    size: [u32; 2],
    opacity: f32,
}
impl CachedGroup {
    fn matches(self, elapsed_ms: f64, size: [u32; 2]) -> bool {
        elapsed_ms.is_finite()
            && self.elapsed_ms == elapsed_ms.clamp(0.0, GENIE_DURATION_MS)
            && self.size == size
    }
}

struct StripUniforms {
    screen: Option<glow::UniformLocation>,
    bounds: Option<glow::UniformLocation>,
    source: Option<glow::UniformLocation>,
    texture_size: Option<glow::UniformLocation>,
    project_x: Option<glow::UniformLocation>,
    project_y: Option<glow::UniformLocation>,
    edges: Option<glow::UniformLocation>,
    opacity: Option<glow::UniformLocation>,
}

pub(super) struct GenieRenderer {
    gl: Arc<glow::Context>,
    strips: glow::Program,
    composite: glow::Program,
    uniforms: StripUniforms,
    layer_uniform: Option<glow::UniformLocation>,
    opacity_uniform: Option<glow::UniformLocation>,
    vao: glow::VertexArray,
    framebuffer: glow::Framebuffer,
    levels: Vec<LevelTextures>,
    target: Option<Target>,
    cached_group: Option<CachedGroup>,
    plan: Option<GeniePlan>,
    max_texture_size: u32,
    destroyed: bool,
    pub last_error: Option<String>,
}

/// `Painter::read_screen_rgba` constructs Color32 directly from the framebuffer
/// bytes. Flatten those bytes unchanged; do NOT premultiply them a second time.
pub(super) fn premultiplied_pixels(image: &egui::ColorImage) -> Vec<u8> {
    image
        .pixels
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect()
}

impl GenieRenderer {
    pub fn new(gl: Arc<glow::Context>) -> Result<Self, String> {
        let prefix = if egui_glow::ShaderVersion::get(&gl).is_embedded() {
            "#version 300 es\nprecision highp float;\nprecision highp int;\n"
        } else {
            "#version 140\n"
        };
        // SAFETY: caller has the current eframe context. Partial construction
        // explicitly deletes every handle allocated before the failed step.
        unsafe {
            let max_texture_size = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(0) as u32;
            if max_texture_size == 0 {
                return Err("Genie texture limit is unavailable".into());
            }
            let strips = compile(
                &gl,
                prefix,
                include_str!("shaders/genie.vert"),
                include_str!("shaders/genie.frag"),
            )?;
            let composite = match compile(
                &gl,
                prefix,
                include_str!("shaders/genie_composite.vert"),
                include_str!("shaders/genie_composite.frag"),
            ) {
                Ok(program) => program,
                Err(error) => {
                    gl.delete_program(strips);
                    return Err(error);
                }
            };
            let vao = match gl.create_vertex_array() {
                Ok(vao) => vao,
                Err(error) => {
                    gl.delete_program(strips);
                    gl.delete_program(composite);
                    return Err(error);
                }
            };
            let framebuffer = match gl.create_framebuffer() {
                Ok(framebuffer) => framebuffer,
                Err(error) => {
                    gl.delete_vertex_array(vao);
                    gl.delete_program(strips);
                    gl.delete_program(composite);
                    return Err(error);
                }
            };
            Ok(Self {
                uniforms: StripUniforms {
                    screen: gl.get_uniform_location(strips, "u_screen"),
                    bounds: gl.get_uniform_location(strips, "u_bounds"),
                    source: gl.get_uniform_location(strips, "u_source"),
                    texture_size: gl.get_uniform_location(strips, "u_texture_size"),
                    project_x: gl.get_uniform_location(strips, "u_project_x"),
                    project_y: gl.get_uniform_location(strips, "u_project_y"),
                    edges: gl.get_uniform_location(strips, "u_edges[0]"),
                    opacity: gl.get_uniform_location(strips, "u_opacity"),
                },
                layer_uniform: gl.get_uniform_location(composite, "u_layer"),
                opacity_uniform: gl.get_uniform_location(composite, "u_opacity"),
                gl,
                strips,
                composite,
                vao,
                framebuffer,
                levels: Vec::new(),
                target: None,
                cached_group: None,
                plan: None,
                max_texture_size,
                destroyed: false,
                last_error: None,
            })
        }
    }

    /// Upload an already prepared, top-left premultiplied RGBA snapshot.
    /// Invalid input/allocation failure leaves no active plan, so a subsequent
    /// paint can never display the previous window by mistake.
    pub fn prepare(&mut self, plan: GeniePlan, images: &[GenieTextureLevel]) -> Result<(), String> {
        self.clear();
        let result = self.prepare_inner(plan, images);
        if let Err(error) = &result {
            self.clear();
            self.last_error = Some(error.clone());
        } else {
            self.last_error = None;
        }
        result
    }

    fn prepare_inner(
        &mut self,
        plan: GeniePlan,
        images: &[GenieTextureLevel],
    ) -> Result<(), String> {
        if self.destroyed {
            return Err("Genie renderer already released".into());
        }
        if images.is_empty() || images.len() > 6 || images.len() != plan.levels().len() {
            return Err("Genie snapshot level count does not match its plan".into());
        }
        for (image, expected) in images.iter().zip(plan.levels()) {
            validate_size(image.size, self.max_texture_size)?;
            let bytes = image.size[0] as usize * image.size[1] as usize * 4;
            if image.size != expected.size
                || image.strip_count != expected.strip_count
                || image.rgba.len() != bytes
                || image.averaged_rgba.len() != bytes
            {
                return Err("Genie snapshot dimensions/strips/bytes do not match its plan".into());
            }
        }
        // SAFETY: GL-current upload; texture() cleans its own allocation error.
        // A partial list is owned by self and cleared by prepare() on failure.
        unsafe {
            self.gl.active_texture(glow::TEXTURE0);
            for image in images {
                let regular = texture(&self.gl, image.size, Some(&image.rgba))?;
                let averaged = match texture(&self.gl, image.size, Some(&image.averaged_rgba)) {
                    Ok(texture) => texture,
                    Err(error) => {
                        self.gl.delete_texture(regular);
                        return Err(error);
                    }
                };
                self.levels.push(LevelTextures {
                    size: image.size,
                    strip_count: image.strip_count,
                    regular,
                    averaged,
                });
            }
            self.gl.bind_texture(glow::TEXTURE_2D, None);
        }
        self.plan = Some(plan);
        Ok(())
    }

    /// Retarget/reverse a retained snapshot without re-uploading its pixels.
    /// The owner serializes transitions; this is not an implicit interruption.
    pub fn set_plan(&mut self, plan: GeniePlan) -> Result<(), String> {
        self.plan = None;
        self.cached_group = None;
        if self.destroyed
            || plan.levels().len() != self.levels.len()
            || plan
                .levels()
                .iter()
                .zip(&self.levels)
                .any(|(expected, level)| {
                    expected.size != level.size || expected.strip_count != level.strip_count
                })
        {
            let error = "Genie replacement plan does not match the retained snapshot".to_owned();
            self.last_error = Some(error.clone());
            return Err(error);
        }
        self.plan = Some(plan);
        Ok(())
    }

    /// Render and composite a complete frame. Every path restores `parent`;
    /// no partial frame is composited if its geometry or rendering is invalid.
    /// Plan coordinates are physical pixels relative to the overlay origin;
    /// do not multiply them by egui pixels_per_point a second time.
    pub fn paint(
        &mut self,
        info: &egui::PaintCallbackInfo,
        parent: Option<glow::Framebuffer>,
        elapsed_ms: f64,
    ) -> Result<(), String> {
        let result = self.paint_inner(info, parent, elapsed_ms);
        // SAFETY: paint is entered with the caller's GL context current.
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, parent);
        }
        if let Err(error) = &result {
            self.last_error = Some(error.clone());
        }
        result
    }

    fn paint_inner(
        &mut self,
        info: &egui::PaintCallbackInfo,
        parent: Option<glow::Framebuffer>,
        elapsed_ms: f64,
    ) -> Result<(), String> {
        if self.destroyed || !elapsed_ms.is_finite() {
            return Err("Unavailable Genie renderer or invalid animation time".into());
        }
        let plan = self.plan.as_ref().ok_or("Genie has no prepared snapshot")?;
        validate_size(info.screen_size_px, self.max_texture_size)?;
        if !info.pixels_per_point.is_finite()
            || info.pixels_per_point <= 0.0
            || !info.clip_rect.is_finite()
        {
            return Err("Invalid Genie viewport coordinates".into());
        }
        let effective_elapsed = elapsed_ms.clamp(0.0, GENIE_DURATION_MS);
        if let Some(cached) = self
            .cached_group
            .filter(|cached| cached.matches(effective_elapsed, info.screen_size_px))
        {
            return self.composite_group(info, parent, cached.opacity);
        }
        let frame = plan.sample(effective_elapsed);
        if !frame.global_opacity.is_finite() {
            return Err("Non-finite Genie group opacity".into());
        }
        if frame.global_opacity <= 0.0 {
            return Ok(());
        }
        if frame.levels.len() != self.levels.len() {
            return Err("Genie frame level count changed".into());
        }
        // Validate all projections before drawing; an invalid strip must not
        // leave a convincing but incomplete window animation on the screen.
        let mut projected = Vec::with_capacity(frame.levels.len());
        for level in &frame.levels {
            if level.level >= self.levels.len() {
                return Err("Genie frame level is missing".into());
            }
            let strips = level
                .strips
                .iter()
                .map(project_strip)
                .collect::<Result<Vec<_>, _>>()?;
            projected.push(strips);
        }
        self.ensure_target(info.screen_size_px)?;
        // A failed or partial redraw must never be reusable as the old group.
        self.cached_group = None;
        let size = info.screen_size_px;
        // SAFETY: all geometry and texture sizes are validated. The private FBO
        // is distinct from the saved native parent, and is cleared on every miss.
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.viewport(0, 0, size[0] as i32, size[1] as i32);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::CULL_FACE);
            gl.color_mask(true, true, true, true);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.bind_vertex_array(Some(self.vao));
            gl.use_program(Some(self.strips));
            gl.active_texture(glow::TEXTURE0);
            gl.uniform_1_i32(self.uniforms.source.as_ref(), 0);
            gl.uniform_2_f32(
                self.uniforms.screen.as_ref(),
                size[0] as f32,
                size[1] as f32,
            );
            for (level, projections) in frame.levels.iter().zip(&projected).rev() {
                let texture = &self.levels[level.level];
                gl.uniform_2_f32(
                    self.uniforms.texture_size.as_ref(),
                    texture.size[0] as f32,
                    texture.size[1] as f32,
                );
                for (strip, projection) in level.strips.iter().zip(projections).rev() {
                    if projection.bounds[2] <= projection.bounds[0] {
                        // A source curve may pass through a zero-area strip
                        // when the destination lies above the source window.
                        continue;
                    }
                    let c = strip.transform.coefficients;
                    gl.uniform_3_f32(self.uniforms.project_x.as_ref(), c[0], c[1], c[2]);
                    gl.uniform_4_f32(self.uniforms.project_y.as_ref(), c[3], c[4], c[5], c[6]);
                    gl.uniform_4_f32_slice(self.uniforms.bounds.as_ref(), &projection.bounds);
                    gl.uniform_3_f32_slice(self.uniforms.edges.as_ref(), &projection.edges);
                    for (handle, opacity) in [
                        (texture.averaged, strip.average_opacity),
                        (texture.regular, strip.regular_opacity),
                    ] {
                        if opacity <= 0.0 {
                            continue;
                        }
                        gl.bind_texture(glow::TEXTURE_2D, Some(handle));
                        gl.uniform_1_f32(self.uniforms.opacity.as_ref(), opacity.min(1.0));
                        gl.draw_arrays(glow::TRIANGLES, 0, 3);
                    }
                }
            }
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                return Err(format!("Genie strip rendering GL error: 0x{error:x}"));
            }
        }
        self.cached_group = Some(CachedGroup {
            elapsed_ms: effective_elapsed,
            size,
            opacity: frame.global_opacity.min(1.0),
        });
        self.composite_group(info, parent, frame.global_opacity.min(1.0))
    }

    fn composite_group(
        &self,
        info: &egui::PaintCallbackInfo,
        parent: Option<glow::Framebuffer>,
        opacity: f32,
    ) -> Result<(), String> {
        let target = self.target.as_ref().ok_or("Genie group is unavailable")?;
        let size = info.screen_size_px;
        // SAFETY: current context; the completed owned texture is sampled onto
        // the current parent's framebuffer. A cache hit cannot rely on GL state
        // left by its earlier paint or by another egui/Glow callback.
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, parent);
            gl.viewport(0, 0, size[0] as i32, size[1] as i32);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::CULL_FACE);
            gl.color_mask(true, true, true, true);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.enable(glow::SCISSOR_TEST);
            set_scissor(gl, info.clip_rect, size, info.pixels_per_point);
            gl.bind_vertex_array(Some(self.vao));
            gl.use_program(Some(self.composite));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(target.texture));
            gl.uniform_1_i32(self.layer_uniform.as_ref(), 0);
            gl.uniform_1_f32(self.opacity_uniform.as_ref(), opacity);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_vertex_array(None);
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                return Err(format!("Genie composite GL error: 0x{error:x}"));
            }
        }
        Ok(())
    }

    fn ensure_target(&mut self, size: [u32; 2]) -> Result<(), String> {
        if self
            .target
            .as_ref()
            .is_some_and(|target| target.size == size)
        {
            return Ok(());
        }
        self.cached_group = None;
        // SAFETY: current context, owned texture/FBO only; paint restores its
        // parent's binding whether attachment/allocation succeeds or fails.
        unsafe {
            let handle = texture(&self.gl, size, None)?;
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            self.gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(handle),
                0,
            );
            let complete =
                self.gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
            let error = self.gl.get_error();
            if !complete || error != glow::NO_ERROR {
                self.gl.delete_texture(handle);
                return Err(format!(
                    "Genie layer framebuffer allocation failed: GL 0x{error:x}"
                ));
            }
            if let Some(old) = self.target.replace(Target {
                size,
                texture: handle,
            }) {
                self.gl.delete_texture(old.texture);
            }
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        self.plan = None;
        self.cached_group = None;
        // SAFETY: owner calls clear while GL is current; every texture belongs
        // exclusively to this renderer. No window/OS lifetime is changed here.
        unsafe {
            for level in self.levels.drain(..) {
                self.gl.delete_texture(level.regular);
                self.gl.delete_texture(level.averaged);
            }
            if let Some(target) = self.target.take() {
                self.gl.delete_texture(target.texture);
            }
        }
    }

    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.clear();
        self.destroyed = true;
        // SAFETY: owner calls before context teardown; idempotence checked above.
        unsafe {
            self.gl.delete_framebuffer(self.framebuffer);
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_program(self.strips);
            self.gl.delete_program(self.composite);
        }
    }
}

struct Projection {
    bounds: [f32; 4],
    edges: [f32; 12],
}

fn project_strip(strip: &GenieStripFrame) -> Result<Projection, String> {
    let c = strip.transform.coefficients;
    let RectPx {
        left,
        top,
        right,
        bottom,
    } = strip.clip;
    if !c.iter().all(|value| value.is_finite())
        || ![
            left,
            top,
            right,
            bottom,
            strip.regular_opacity,
            strip.average_opacity,
        ]
        .iter()
        .all(|value| value.is_finite())
        || right <= left
        || bottom <= top
        || c[0].abs() < 1e-10
    {
        return Err("Invalid Genie strip transform/clip/opacity".into());
    }
    let mut points = [[0.0; 2]; 4];
    for (point, [x, y]) in
        points
            .iter_mut()
            .zip([[left, top], [right, top], [right, bottom], [left, bottom]])
    {
        let w = c[4] * y + c[6];
        if w <= 1e-6 {
            return Err("Genie strip crosses the projective horizon".into());
        }
        *point = [(c[0] * x + c[1] * y + c[2]) / w, (c[3] * y + c[5]) / w];
        if !point.iter().all(|value| value.is_finite()) {
            return Err("Non-finite Genie strip projection".into());
        }
    }
    // Translate before measuring orientation: summing absolute screen products
    // loses subpixel strip heights near a far-away second monitor.
    let origin = points[0];
    let area = (0..4)
        .map(|index| {
            let a = points[index];
            let b = points[(index + 1) % 4];
            f64::from(a[0] - origin[0]) * f64::from(b[1] - origin[1])
                - f64::from(b[0] - origin[0]) * f64::from(a[1] - origin[1])
        })
        .sum::<f64>();
    if area.abs() <= 1e-8 {
        return Ok(Projection {
            bounds: [0.0; 4],
            edges: [0.0; 12],
        });
    }
    // The original supports targets above the window. Its sampled homography
    // can reverse a strip vertically; retain that transform and orient the
    // coverage half-planes accordingly instead of inventing a different path.
    let orientation = area.signum() as f32;
    let mut bounds = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    let mut edges = [0.0; 12];
    for index in 0..4 {
        let a = points[index];
        let b = points[(index + 1) % 4];
        bounds[0] = bounds[0].min(a[0] - 1.0);
        bounds[1] = bounds[1].min(a[1] - 1.0);
        bounds[2] = bounds[2].max(a[0] + 1.0);
        bounds[3] = bounds[3].max(a[1] + 1.0);
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let length = dx.hypot(dy);
        if length < 1e-7 {
            return Err("Degenerate Genie strip edge".into());
        }
        let normal = [-dy / length * orientation, dx / length * orientation];
        edges[index * 3..index * 3 + 3].copy_from_slice(&[
            normal[0],
            normal[1],
            -normal[0] * a[0] - normal[1] * a[1],
        ]);
    }
    Ok(Projection { bounds, edges })
}

fn validate_size(size: [u32; 2], max: u32) -> Result<(), String> {
    if size[0] == 0
        || size[1] == 0
        || size[0] > max
        || size[1] > max
        || u64::from(size[0]) * u64::from(size[1]) > MAX_PIXELS
    {
        Err(format!("Genie texture dimensions out of range: {size:?}"))
    } else {
        Ok(())
    }
}

unsafe fn texture(
    gl: &glow::Context,
    size: [u32; 2],
    bytes: Option<&[u8]>,
) -> Result<glow::Texture, String> {
    // SAFETY: current context and size/byte-count validation by the caller.
    unsafe {
        let texture = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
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
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            size[0] as i32,
            size[1] as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(bytes),
        );
        let error = gl.get_error();
        if error != glow::NO_ERROR {
            gl.delete_texture(texture);
            return Err(format!("Genie texture upload failed: GL 0x{error:x}"));
        }
        Ok(texture)
    }
}

unsafe fn set_scissor(gl: &glow::Context, clip: egui::Rect, size: [u32; 2], ppp: f32) {
    let x0 = (clip.left() * ppp).floor().clamp(0.0, size[0] as f32) as i32;
    let x1 = (clip.right() * ppp).ceil().clamp(x0 as f32, size[0] as f32) as i32;
    let y0 = (clip.top() * ppp).floor().clamp(0.0, size[1] as f32) as i32;
    let y1 = (clip.bottom() * ppp)
        .ceil()
        .clamp(y0 as f32, size[1] as f32) as i32;
    // SAFETY: clamped to the validated native framebuffer extent.
    unsafe {
        gl.scissor(x0, size[1] as i32 - y1, x1 - x0, y1 - y0);
    }
}

unsafe fn compile(
    gl: &glow::Context,
    prefix: &str,
    vertex: &str,
    fragment: &str,
) -> Result<glow::Program, String> {
    // SAFETY: current context. All partial shader/program handles are deleted.
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        let result = (|| {
            for (kind, source) in [
                (glow::VERTEX_SHADER, vertex),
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
    use super::*;
    use wacos_linux_preview::genie::{GenieDirection, GenieGeometry, GenieTransform};

    fn strip(coefficients: [f32; 7]) -> GenieStripFrame {
        GenieStripFrame {
            clip: RectPx {
                left: 0.0,
                top: 25.0,
                right: 240.0,
                bottom: 51.0,
            },
            transform: GenieTransform { coefficients },
            regular_opacity: 1.0,
            average_opacity: 0.0,
        }
    }

    #[test]
    fn cached_time_is_exact_until_the_source_endpoint_and_rejects_new_targets() {
        let first = CachedGroup {
            elapsed_ms: 0.0,
            size: [964, 728],
            opacity: 1.0,
        };
        assert!(first.matches(-10.0, [964, 728]));
        assert!(first.matches(0.0, [964, 728]));
        assert!(!first.matches(0.00001, [964, 728]));
        let last = CachedGroup {
            elapsed_ms: GENIE_DURATION_MS,
            ..first
        };
        for elapsed in [580.0, 615.0, 736.0, 855.0, 983.0, 1095.0] {
            assert!(last.matches(elapsed, [964, 728]));
        }
        assert!(!last.matches(579.99999, [964, 728]));
        assert!(!last.matches(580.0, [965, 728]));
        for elapsed in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!last.matches(elapsed, [964, 728]));
        }
    }

    #[test]
    fn inverse_projective_mapping_recovers_source_instead_of_affine_uvs() {
        let source = strip([1.1, -0.4, 79.0, 1.7, 0.007, 38.0, 0.8]);
        let [a, b, c, d, e, f, g] = source.transform.coefficients;
        for point in [[0.0, 25.0], [240.0, 51.0], [83.25, 38.125]] {
            let [x, y] = source.transform.project(point);
            let sy = (y * g - f) / (d - y * e);
            let sx = (x * (e * sy + g) - b * sy - c) / a;
            assert!((sx - point[0]).abs() < 0.0001);
            assert!((sy - point[1]).abs() < 0.0001);
        }
        let top = source.transform.project([120.0, 25.0]);
        let bottom = source.transform.project([120.0, 51.0]);
        let true_middle = source.transform.project([120.0, 38.0]);
        assert!((true_middle[1] - (top[1] + bottom[1]) * 0.5).abs() > 0.5);
    }

    #[test]
    fn source_clip_keeps_the_extra_row_and_soft_edge_is_in_physical_pixels() {
        let projection = project_strip(&strip([1.0, 0.0, 30.0, 1.0, 0.0, 70.0, 1.0])).unwrap();
        assert_eq!(projection.bounds, [29.0, 94.0, 271.0, 122.0]);
        let coverage = |x: f32, y: f32| {
            let distance = projection
                .edges
                .chunks_exact(3)
                .map(|edge| edge[0] * x + edge[1] * y + edge[2])
                .fold(f32::INFINITY, f32::min);
            (distance + 0.5).clamp(0.0, 1.0)
        };
        assert_eq!(coverage(100.0, 120.5), 1.0); // original extra source row
        assert_eq!(coverage(100.0, 121.0), 0.5);
        assert_eq!(coverage(100.0, 121.5), 0.0);
    }

    #[test]
    fn original_sampled_curves_have_drawable_projective_strips() {
        for direction in [GenieDirection::Minimize, GenieDirection::Restore] {
            let plan = GeniePlan::new(
                GenieGeometry {
                    window: RectPx {
                        left: -540.0,
                        top: 60.0,
                        right: 100.0,
                        bottom: 480.0,
                    },
                    dock_slot: RectPx {
                        left: 850.0,
                        top: 710.0,
                        right: 898.0,
                        bottom: 758.0,
                    },
                    overlay_origin: [-640.0, 0.0],
                    capture_size: [640, 420],
                },
                direction,
            )
            .unwrap();
            for elapsed in [0.0, 37.0, 109.0, 230.0, 400.0, 550.0, 580.0, 920.0] {
                for level in plan.sample(elapsed).levels {
                    for strip in level.strips {
                        assert!(
                            project_strip(&strip).is_ok(),
                            "{direction:?} at {elapsed} ms"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn invalid_horizon_and_allocations_are_rejected_and_capture_alpha_is_unchanged() {
        assert!(project_strip(&strip([1.0, 0.0, 0.0, 1.0, -0.02, 0.0, 1.0])).is_err());
        assert!(project_strip(&strip([f32::NAN, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0])).is_err());
        assert!(validate_size([0, 4], 16384).is_err());
        assert!(validate_size([u32::MAX, 4], 16384).is_err());
        assert!(validate_size([8192, 8192], 16384).is_err());
        let image = egui::ColorImage::new(
            [1, 1],
            vec![egui::Color32::from_rgba_premultiplied(64, 32, 16, 128)],
        );
        assert_eq!(premultiplied_pixels(&image), [64, 32, 16, 128]);
    }

    #[test]
    fn upward_source_path_keeps_reversed_strips_and_skips_zero_area() {
        let reversed = project_strip(&strip([1.0, 0.0, 30.0, -1.0, 0.0, 70.0, 1.0])).unwrap();
        assert_eq!(reversed.bounds, [29.0, 18.0, 271.0, 46.0]);
        for edge in reversed.edges.chunks_exact(3) {
            assert!(edge[0] * 100.0 + edge[1] * 32.0 + edge[2] > 0.0);
        }
        let collapsed = project_strip(&strip([1.0, 0.0, 30.0, 0.0, 0.0, 70.0, 1.0])).unwrap();
        assert_eq!(collapsed.bounds, [0.0; 4]);
    }
}
