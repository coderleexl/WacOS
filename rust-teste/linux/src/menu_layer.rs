//! One premultiplied layer for a native menu's card, shadow and egui meshes.
//!
//! The pinned egui_glow 0.33.3 Painter restores mesh state after callbacks but
//! does not change the framebuffer. Append begin, the complete menu at opacity
//! one, and end to the same Area's PaintList. Each submenu needs its own pair;
//! pairs may reuse this layer sequentially but must never nest.
//!
//! The caller captures the parent backdrop before drawing into this layer.
//! `end` applies opacity once to the complete group, including foreground text.
//! Creation, painting and explicit destruction require the current GL context.
//! Drop deliberately issues no GL calls.

use eframe::{egui, egui_glow, glow};
use glow::HasContext;
use std::sync::Arc;

const MAX_PIXELS: u64 = 32 * 1024 * 1024;
const VERTEX: &str = r#"
out vec2 v_uv;
void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    v_uv = p;
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
"#;
const FRAGMENT: &str = r#"
in vec2 v_uv;
out vec4 out_color;
uniform sampler2D u_layer;
uniform float u_opacity;
void main() {
    // Texture and mesh colors are premultiplied: fade RGB and alpha together.
    out_color = texture(u_layer, v_uv) * u_opacity;
}
"#;

struct Texture {
    handle: glow::Texture,
    size: [u32; 2],
}

struct Active {
    parent: Option<glow::Framebuffer>,
    size: [u32; 2],
}

pub(super) struct MenuLayer {
    gl: Arc<glow::Context>,
    program: glow::Program,
    vao: glow::VertexArray,
    framebuffer: glow::Framebuffer,
    layer_uniform: Option<glow::UniformLocation>,
    opacity_uniform: Option<glow::UniformLocation>,
    texture: Option<Texture>,
    active: Option<Active>,
    max_texture_size: u32,
    destroyed: bool,
}

impl MenuLayer {
    pub(super) fn new(gl: Arc<glow::Context>) -> Result<Self, String> {
        let version = egui_glow::ShaderVersion::get(&gl);
        let prefix = if version.is_embedded() {
            "#version 300 es\nprecision highp float;\nprecision highp int;\n"
        } else {
            "#version 140\n"
        };
        // SAFETY: the caller supplies its current eframe GL context. Every
        // partially created handle is released on an initialization error.
        unsafe {
            let max_texture_size = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(0) as u32;
            if max_texture_size == 0 {
                return Err("Menu layer texture limit is unavailable".into());
            }
            let program = compile(&gl, prefix)?;
            let vao = match gl.create_vertex_array() {
                Ok(vao) => vao,
                Err(error) => {
                    gl.delete_program(program);
                    return Err(error);
                }
            };
            let framebuffer = match gl.create_framebuffer() {
                Ok(framebuffer) => framebuffer,
                Err(error) => {
                    gl.delete_vertex_array(vao);
                    gl.delete_program(program);
                    return Err(error);
                }
            };
            Ok(Self {
                layer_uniform: gl.get_uniform_location(program, "u_layer"),
                opacity_uniform: gl.get_uniform_location(program, "u_opacity"),
                gl,
                program,
                vao,
                framebuffer,
                texture: None,
                active: None,
                max_texture_size,
                destroyed: false,
            })
        }
    }

    /// Clear only this owned layer and leave its framebuffer bound for meshes.
    /// A failed or nested begin restores the saved parent and invalidates the
    /// pair, so a later end cannot composite stale pixels.
    pub(super) fn begin(
        &mut self,
        size: [u32; 2],
        parent: Option<glow::Framebuffer>,
    ) -> Result<glow::Framebuffer, String> {
        let previous = self.active.take();
        let restore = previous.as_ref().map_or(parent, |active| active.parent);
        // SAFETY: begin is called from a GL-current paint callback. Restore the
        // actual saved parent before any validation or allocation can fail.
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, restore);
        }
        if previous.is_some() {
            return Err("Nested/unpaired menu layer callbacks".into());
        }
        if self.destroyed {
            return Err("Menu layer already released".into());
        }
        if size[0] == 0
            || size[1] == 0
            || size[0] > self.max_texture_size
            || size[1] > self.max_texture_size
            || u64::from(size[0]) * u64::from(size[1]) > MAX_PIXELS
        {
            return Err(format!("Menu layer dimensions out of range: {size:?}"));
        }
        if self
            .texture
            .as_ref()
            .is_none_or(|texture| texture.size != size)
        {
            let texture = self.allocate_texture(size, parent)?;
            if let Some(old) = self.texture.replace(texture) {
                // SAFETY: resize runs with the owning context current.
                unsafe { self.gl.delete_texture(old.handle) };
            }
        }
        let texture = self.texture.as_ref().unwrap().handle;
        // SAFETY: allocation succeeded, so only a valid owned FBO is cleared.
        // Any GL error restores the parent before the caller paints fallback UI.
        unsafe {
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            self.gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            if self.gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, parent);
                return Err("Incomplete menu layer framebuffer".into());
            }
            self.gl.disable(glow::SCISSOR_TEST);
            self.gl.color_mask(true, true, true, true);
            self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
            let error = self.gl.get_error();
            if error != glow::NO_ERROR {
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, parent);
                return Err(format!("Menu layer begin GL error: 0x{error:x}"));
            }
        }
        self.active = Some(Active { parent, size });
        Ok(self.framebuffer)
    }

    /// Restore the pair's parent, then composite the entire premultiplied group.
    /// No active begin means a safe no-op; a failed begin never reuses old pixels.
    pub(super) fn end(
        &mut self,
        info: &egui::PaintCallbackInfo,
        parent: Option<glow::Framebuffer>,
        area: egui::Rect,
        opacity: f32,
    ) -> Result<(), String> {
        let active = self.active.take();
        let restore = active.as_ref().map_or(parent, |active| active.parent);
        // SAFETY: restore unconditionally, before validation or early returns.
        unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, restore) };
        let Some(active) = active else {
            return Ok(());
        };
        if self.destroyed || active.parent != parent {
            return Err("Unavailable menu layer or mismatched parent framebuffer".into());
        }
        let Some(texture) = self.texture.as_ref() else {
            return Err("Menu layer texture missing at end".into());
        };
        let size = info.screen_size_px;
        let ppp = info.pixels_per_point;
        if size != active.size
            || texture.size != size
            || !ppp.is_finite()
            || ppp <= 0.0
            || !area.is_finite()
            || !info.clip_rect.is_finite()
            || !opacity.is_finite()
        {
            return Err("Invalid menu layer coordinates, size or opacity".into());
        }
        if opacity <= 0.0 {
            return Ok(());
        }
        let screen = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0] as f32 / ppp, size[1] as f32 / ppp),
        );
        let area = area.intersect(info.clip_rect).intersect(screen);
        if !area.is_positive() {
            return Ok(());
        }
        // SAFETY: the validated texture is distinct from the saved parent.
        // All sizes/scissor bounds are clamped to the full native framebuffer.
        // egui_glow restores program/VAO/viewport/mesh state after this callback.
        unsafe {
            let gl = &self.gl;
            gl.viewport(0, 0, size[0] as i32, size[1] as i32);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::SCISSOR_TEST);
            gl.color_mask(true, true, true, true);
            set_scissor(gl, area, size, ppp);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.bind_vertex_array(Some(self.vao));
            gl.use_program(Some(self.program));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture.handle));
            gl.uniform_1_i32(self.layer_uniform.as_ref(), 0);
            gl.uniform_1_f32(self.opacity_uniform.as_ref(), opacity.min(1.0));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_vertex_array(None);
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                return Err(format!("Menu layer composite GL error: 0x{error:x}"));
            }
        }
        Ok(())
    }

    /// Abort a failed card paint without compositing a partial or stale layer.
    pub(super) fn cancel(&mut self, parent: Option<glow::Framebuffer>) {
        let restore = self.active.take().map_or(parent, |active| active.parent);
        // SAFETY: only called in the owning GL-current callback.
        unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, restore) };
    }

    /// Explicit GL-current teardown; safe to call twice, including mid-pair.
    pub(super) fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        // SAFETY: the owner calls this before its GL context is destroyed.
        unsafe {
            if let Some(active) = self.active.take() {
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, active.parent);
            }
            if let Some(texture) = self.texture.take() {
                self.gl.delete_texture(texture.handle);
            }
            self.gl.delete_framebuffer(self.framebuffer);
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_program(self.program);
        }
    }

    fn allocate_texture(
        &self,
        size: [u32; 2],
        parent: Option<glow::Framebuffer>,
    ) -> Result<Texture, String> {
        // SAFETY: GL-current resize; allocation failure deletes only the new
        // temporary texture, retains the old allocation and restores parent.
        unsafe {
            let handle = self.gl.create_texture()?;
            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(handle));
            for (parameter, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                self.gl
                    .tex_parameter_i32(glow::TEXTURE_2D, parameter, value as i32);
            }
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
                Some(handle),
                0,
            );
            let complete =
                self.gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
            let error = self.gl.get_error();
            self.gl.bind_texture(glow::TEXTURE_2D, None);
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, parent);
            if !complete || error != glow::NO_ERROR {
                self.gl.delete_texture(handle);
                return Err(format!(
                    "Menu layer texture allocation failed: GL 0x{error:x}"
                ));
            }
            Ok(Texture { handle, size })
        }
    }
}

unsafe fn set_scissor(gl: &glow::Context, rect: egui::Rect, size: [u32; 2], ppp: f32) {
    let x0 = (rect.left() * ppp).floor().clamp(0.0, size[0] as f32) as i32;
    let x1 = (rect.right() * ppp).ceil().clamp(0.0, size[0] as f32) as i32;
    let y0 = (rect.top() * ppp).floor().clamp(0.0, size[1] as f32) as i32;
    let y1 = (rect.bottom() * ppp).ceil().clamp(0.0, size[1] as f32) as i32;
    // SAFETY: coordinates and extents are bounded by the native framebuffer.
    unsafe { gl.scissor(x0, size[1] as i32 - y1, x1 - x0, y1 - y0) };
}

unsafe fn compile(gl: &glow::Context, prefix: &str) -> Result<glow::Program, String> {
    // SAFETY: current context; all partial shader/program handles are released.
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        let result = (|| {
            for (kind, source) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, FRAGMENT),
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
