//! Screenshot renderer for shell/ampliar.rs's ordinary maximize/restore path.
//!
//! `zoom::grow` prepares the extended, top-left premultiplied RGBA image on a
//! worker. Upload it once. Normal frames move and round-clip that image at scale
//! one; only the explicit unclipped fallback scales its screenshot. This is one
//! texture and one source-over draw, so opacity is applied once to the complete
//! image, without a second group FBO, glass material or Genie strips.
//!
//! Frame positions supplied here are OVERLAY-LOCAL PHYSICAL pixels. The owner
//! subtracts its actual overlay screen origin from ZoomPlan's screen position.
//! `info.pixels_per_point` converts egui's callback clip only, never the image or
//! sampled curve again. All GL methods require the caller's current context.
//! `clear` releases the snapshot; `destroy` additionally releases program/VAO.
//! Drop does not perform GL calls. Successful paint means submission, not swap
//! or presentation: native first-frame readback belongs to the coordinator.

use eframe::{egui, egui_glow, glow};
use glow::HasContext;
use std::sync::Arc;
use wacos_linux_preview::zoom::{ZoomFrame, ZoomImage};

const MAX_PIXELS: u64 = 32 * 1024 * 1024;

struct Snapshot {
    texture: glow::Texture,
    size: [u32; 2],
}

struct Uniforms {
    screen: Option<glow::UniformLocation>,
    bounds: Option<glow::UniformLocation>,
    source: Option<glow::UniformLocation>,
    texture_size: Option<glow::UniformLocation>,
    origin: Option<glow::UniformLocation>,
    scale: Option<glow::UniformLocation>,
    clip_size: Option<glow::UniformLocation>,
    clip_enabled: Option<glow::UniformLocation>,
    radius: Option<glow::UniformLocation>,
    opacity: Option<glow::UniformLocation>,
}

pub(super) struct ZoomRenderer {
    gl: Arc<glow::Context>,
    program: glow::Program,
    vao: glow::VertexArray,
    uniforms: Uniforms,
    snapshot: Option<Snapshot>,
    max_texture_size: u32,
    sampler_objects: bool,
    srgb_write_control: bool,
    destroyed: bool,
    pub last_error: Option<String>,
}

impl ZoomRenderer {
    pub fn new(gl: Arc<glow::Context>) -> Result<Self, String> {
        let embedded = egui_glow::ShaderVersion::get(&gl).is_embedded();
        let prefix = if embedded {
            "#version 300 es\nprecision highp float;\nprecision highp int;\n"
        } else {
            "#version 140\n"
        };
        let version = gl.version();
        let sampler_objects = embedded
            || version.major > 3
            || (version.major == 3 && version.minor >= 3)
            || gl.supported_extensions().contains("GL_ARB_sampler_objects");
        let srgb_write_control = !embedded
            || gl
                .supported_extensions()
                .contains("GL_EXT_sRGB_write_control");
        // SAFETY: caller owns the current eframe context. Compilation does not
        // change binding state; all partial resource allocations are released.
        unsafe {
            let max_texture_size = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(0) as u32;
            if max_texture_size == 0 {
                return Err("Zoom texture limit is unavailable".into());
            }
            let program = compile(&gl, prefix)?;
            let vao = match gl.create_vertex_array() {
                Ok(vao) => vao,
                Err(error) => {
                    gl.delete_program(program);
                    return Err(error);
                }
            };
            let uniforms = Uniforms {
                screen: gl.get_uniform_location(program, "u_screen"),
                bounds: gl.get_uniform_location(program, "u_bounds"),
                source: gl.get_uniform_location(program, "u_source"),
                texture_size: gl.get_uniform_location(program, "u_texture_size"),
                origin: gl.get_uniform_location(program, "u_origin"),
                scale: gl.get_uniform_location(program, "u_scale"),
                clip_size: gl.get_uniform_location(program, "u_clip_size"),
                clip_enabled: gl.get_uniform_location(program, "u_clip_enabled"),
                radius: gl.get_uniform_location(program, "u_radius"),
                opacity: gl.get_uniform_location(program, "u_opacity"),
            };
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                gl.delete_vertex_array(vao);
                gl.delete_program(program);
                return Err(format!("Zoom initialization GL error: 0x{error:x}"));
            }
            Ok(Self {
                gl,
                program,
                vao,
                uniforms,
                snapshot: None,
                max_texture_size,
                sampler_objects,
                srgb_write_control,
                destroyed: false,
                last_error: None,
            })
        }
    }

    /// The source bytes are already premultiplied; never premultiply again.
    /// Any failed replacement leaves no old snapshot available for painting.
    pub fn prepare(&mut self, image: &ZoomImage) -> Result<(), String> {
        self.clear();
        let result = self.prepare_inner(image);
        self.last_error = result.as_ref().err().cloned();
        result
    }

    fn prepare_inner(&mut self, image: &ZoomImage) -> Result<(), String> {
        if self.destroyed {
            return Err("Zoom renderer already released".into());
        }
        validate_size(image.size, self.max_texture_size)?;
        if image.pixels.len() != image.size[0] as usize * image.size[1] as usize * 4 {
            return Err("Zoom snapshot dimensions do not match its RGBA bytes".into());
        }
        // SAFETY: validated bounded bytes; texture helper restores upload state
        // and deletes its allocation on every upload error.
        let texture = unsafe { upload(&self.gl, image)? };
        self.snapshot = Some(Snapshot {
            texture,
            size: image.size,
        });
        Ok(())
    }

    pub fn paint(
        &mut self,
        info: &egui::PaintCallbackInfo,
        parent: Option<glow::Framebuffer>,
        frame: &ZoomFrame,
    ) -> Result<(), String> {
        // SAFETY: same current context as egui's callback. State is captured
        // before any binding change and restored on both validation/GL errors.
        let saved =
            unsafe { PaintState::capture(&self.gl, self.sampler_objects, self.srgb_write_control) };
        let result = self.paint_inner(info, parent, frame);
        unsafe { saved.restore(&self.gl, parent) };
        self.last_error = result.as_ref().err().cloned();
        result
    }

    fn paint_inner(
        &self,
        info: &egui::PaintCallbackInfo,
        parent: Option<glow::Framebuffer>,
        frame: &ZoomFrame,
    ) -> Result<(), String> {
        if self.destroyed {
            return Err("Zoom renderer already released".into());
        }
        let snapshot = self
            .snapshot
            .as_ref()
            .ok_or("Zoom has no prepared snapshot")?;
        validate_size(info.screen_size_px, self.max_texture_size)?;
        if !info.pixels_per_point.is_finite()
            || info.pixels_per_point <= 0.0
            || !info.clip_rect.is_finite()
            || !info.viewport.is_finite()
        {
            return Err("Invalid Zoom callback coordinates/density".into());
        }
        let bounds = frame_bounds(frame, snapshot.size)?;
        let clip = info.clip_rect.intersect(info.viewport);
        if frame.opacity <= 0.0 || !clip.is_positive() {
            return Ok(());
        }
        let [width, height] = info.screen_size_px;
        // SAFETY: validated target/geometry/texture; one premultiplied image is
        // written directly to the supplied framebuffer, never read from it.
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, parent);
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                return Err(format!("Zoom parent framebuffer incomplete: 0x{status:x}"));
            }
            gl.viewport(0, 0, width as i32, height as i32);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::SCISSOR_TEST);
            set_scissor(gl, clip, info.screen_size_px, info.pixels_per_point);
            gl.color_mask(true, true, true, true);
            if self.srgb_write_control {
                gl.disable(glow::FRAMEBUFFER_SRGB);
            }
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.bind_vertex_array(Some(self.vao));
            gl.use_program(Some(self.program));
            gl.active_texture(glow::TEXTURE0);
            if self.sampler_objects {
                gl.bind_sampler(0, None);
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(snapshot.texture));
            let u = &self.uniforms;
            gl.uniform_1_i32(u.source.as_ref(), 0);
            gl.uniform_2_f32(u.screen.as_ref(), width as f32, height as f32);
            gl.uniform_4_f32_slice(u.bounds.as_ref(), &bounds);
            gl.uniform_2_f32(
                u.texture_size.as_ref(),
                snapshot.size[0] as f32,
                snapshot.size[1] as f32,
            );
            gl.uniform_2_f32_slice(u.origin.as_ref(), &frame.position);
            gl.uniform_2_f32_slice(u.scale.as_ref(), &frame.scale);
            gl.uniform_2_f32_slice(u.clip_size.as_ref(), &frame.clip_size);
            gl.uniform_1_i32(u.clip_enabled.as_ref(), i32::from(frame.clip));
            gl.uniform_1_f32(u.radius.as_ref(), frame.radius);
            gl.uniform_1_f32(u.opacity.as_ref(), frame.opacity.min(1.0));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                return Err(format!("Zoom paint GL error: 0x{error:x}"));
            }
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        if let Some(snapshot) = self.snapshot.take() {
            // SAFETY: caller guarantees current context; handle is owned once.
            unsafe { self.gl.delete_texture(snapshot.texture) };
        }
        self.last_error = None;
    }

    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.clear();
        // SAFETY: unique owned objects, explicit current-context destruction.
        unsafe {
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_program(self.program);
        }
        self.destroyed = true;
    }
}

fn validate_size(size: [u32; 2], max_texture_size: u32) -> Result<(), String> {
    if size.contains(&0)
        || size
            .iter()
            .any(|&value| value > max_texture_size || value > i32::MAX as u32)
        || u64::from(size[0]) * u64::from(size[1]) > MAX_PIXELS
    {
        Err(format!("Zoom dimensions out of range: {size:?}"))
    } else {
        Ok(())
    }
}

fn frame_bounds(frame: &ZoomFrame, size: [u32; 2]) -> Result<[f32; 4], String> {
    if !frame
        .position
        .iter()
        .chain(&frame.clip_size)
        .chain(&frame.scale)
        .chain([&frame.radius, &frame.opacity])
        .all(|value| value.is_finite())
        || frame.clip_size.iter().any(|&value| value <= 0.0)
        || frame.scale.iter().any(|&value| value <= 0.0)
        || frame.radius < 0.0
        || (frame.clip && frame.scale != [1.0, 1.0])
    {
        return Err("Invalid Zoom frame, or scaled normal clip path".into());
    }
    let mut extent = [
        size[0] as f32 * frame.scale[0],
        size[1] as f32 * frame.scale[1],
    ];
    if frame.clip {
        for (value, limit) in extent.iter_mut().zip(frame.clip_size) {
            *value = value.min(limit);
        }
    }
    let bounds = [
        frame.position[0] - 1.0,
        frame.position[1] - 1.0,
        frame.position[0] + extent[0] + 1.0,
        frame.position[1] + extent[1] + 1.0,
    ];
    if !bounds.iter().all(|value| value.is_finite()) {
        return Err("Zoom frame extent overflowed".into());
    }
    Ok(bounds)
}

struct PaintState {
    program: Option<glow::Program>,
    vao: Option<glow::VertexArray>,
    read_framebuffer: Option<glow::Framebuffer>,
    viewport: [i32; 4],
    scissor: [i32; 4],
    capabilities: [(u32, bool); 5],
    srgb: Option<bool>,
    color_mask: [bool; 4],
    blend_factors: [u32; 4],
    blend_equations: [u32; 2],
    active_texture: u32,
    texture0: Option<glow::Texture>,
    sampler0: Option<Option<glow::Sampler>>,
}

impl PaintState {
    unsafe fn capture(gl: &glow::Context, samplers: bool, srgb: bool) -> Self {
        // SAFETY: context-current state queries; caller restores this snapshot.
        unsafe {
            let mut viewport = [0; 4];
            let mut scissor = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            gl.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut scissor);
            let active_texture = gl.get_parameter_i32(glow::ACTIVE_TEXTURE) as u32;
            gl.active_texture(glow::TEXTURE0);
            Self {
                program: gl.get_parameter_program(glow::CURRENT_PROGRAM),
                vao: gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING),
                read_framebuffer: gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING),
                viewport,
                scissor,
                capabilities: [
                    glow::DEPTH_TEST,
                    glow::STENCIL_TEST,
                    glow::CULL_FACE,
                    glow::SCISSOR_TEST,
                    glow::BLEND,
                ]
                .map(|capability| (capability, gl.is_enabled(capability))),
                srgb: srgb.then(|| gl.is_enabled(glow::FRAMEBUFFER_SRGB)),
                color_mask: gl.get_parameter_bool_array(glow::COLOR_WRITEMASK),
                blend_factors: [
                    glow::BLEND_SRC_RGB,
                    glow::BLEND_DST_RGB,
                    glow::BLEND_SRC_ALPHA,
                    glow::BLEND_DST_ALPHA,
                ]
                .map(|name| gl.get_parameter_i32(name) as u32),
                blend_equations: [glow::BLEND_EQUATION_RGB, glow::BLEND_EQUATION_ALPHA]
                    .map(|name| gl.get_parameter_i32(name) as u32),
                active_texture,
                texture0: gl.get_parameter_texture(glow::TEXTURE_BINDING_2D),
                sampler0: samplers.then(|| gl.get_parameter_sampler(glow::SAMPLER_BINDING)),
            }
        }
    }

    unsafe fn restore(self, gl: &glow::Context, parent: Option<glow::Framebuffer>) {
        // SAFETY: only captured binding handles/validated GL enums are restored.
        unsafe {
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, parent);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, self.read_framebuffer);
            gl.viewport(
                self.viewport[0],
                self.viewport[1],
                self.viewport[2],
                self.viewport[3],
            );
            gl.scissor(
                self.scissor[0],
                self.scissor[1],
                self.scissor[2],
                self.scissor[3],
            );
            for (capability, enabled) in self
                .capabilities
                .into_iter()
                .chain(self.srgb.map(|enabled| (glow::FRAMEBUFFER_SRGB, enabled)))
            {
                if enabled {
                    gl.enable(capability);
                } else {
                    gl.disable(capability);
                }
            }
            gl.color_mask(
                self.color_mask[0],
                self.color_mask[1],
                self.color_mask[2],
                self.color_mask[3],
            );
            gl.blend_func_separate(
                self.blend_factors[0],
                self.blend_factors[1],
                self.blend_factors[2],
                self.blend_factors[3],
            );
            gl.blend_equation_separate(self.blend_equations[0], self.blend_equations[1]);
            gl.use_program(self.program);
            gl.bind_vertex_array(self.vao);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, self.texture0);
            if let Some(sampler) = self.sampler0 {
                gl.bind_sampler(0, sampler);
            }
            gl.active_texture(self.active_texture);
        }
    }
}

unsafe fn upload(gl: &glow::Context, image: &ZoomImage) -> Result<glow::Texture, String> {
    // SAFETY: sizes/bytes have been checked; restore all pixel-unpack state even
    // if creation/upload fails. Never interpret the supplied bytes as a PBO offset.
    unsafe {
        let active = gl.get_parameter_i32(glow::ACTIVE_TEXTURE) as u32;
        gl.active_texture(glow::TEXTURE0);
        let previous = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
        let pbo = gl.get_parameter_buffer(glow::PIXEL_UNPACK_BUFFER_BINDING);
        let unpack_names = [
            glow::UNPACK_ALIGNMENT,
            glow::UNPACK_ROW_LENGTH,
            glow::UNPACK_SKIP_PIXELS,
            glow::UNPACK_SKIP_ROWS,
        ];
        let unpack = unpack_names.map(|name| gl.get_parameter_i32(name));
        let result = (|| {
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
            for (name, value) in unpack_names.into_iter().zip([1, 0, 0, 0]) {
                gl.pixel_store_i32(name, value);
            }
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                image.size[0] as i32,
                image.size[1] as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&image.pixels)),
            );
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                gl.delete_texture(texture);
                return Err(format!("Zoom upload GL error: 0x{error:x}"));
            }
            Ok(texture)
        })();
        gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, pbo);
        for (name, value) in unpack_names.into_iter().zip(unpack) {
            gl.pixel_store_i32(name, value);
        }
        gl.bind_texture(glow::TEXTURE_2D, previous);
        gl.active_texture(active);
        result
    }
}

unsafe fn set_scissor(gl: &glow::Context, clip: egui::Rect, size: [u32; 2], ppp: f32) {
    let x0 = (clip.left() * ppp).floor().clamp(0.0, size[0] as f32) as i32;
    let x1 = (clip.right() * ppp).ceil().clamp(x0 as f32, size[0] as f32) as i32;
    let y0 = (clip.top() * ppp).floor().clamp(0.0, size[1] as f32) as i32;
    let y1 = (clip.bottom() * ppp)
        .ceil()
        .clamp(y0 as f32, size[1] as f32) as i32;
    // SAFETY: physical scissor has been clamped to validated framebuffer bounds.
    unsafe { gl.scissor(x0, size[1] as i32 - y1, x1 - x0, y1 - y0) };
}

unsafe fn compile(gl: &glow::Context, prefix: &str) -> Result<glow::Program, String> {
    // SAFETY: context current; every intermediate shader/program is owned here.
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        let result = (|| {
            for (kind, source) in [
                (glow::VERTEX_SHADER, include_str!("shaders/zoom.vert")),
                (glow::FRAGMENT_SHADER, include_str!("shaders/zoom.frag")),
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
