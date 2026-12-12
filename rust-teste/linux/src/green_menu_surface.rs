//! Native menu material over an independently captured X11 backdrop. Resource
//! creation/upload/destruction stays in the current Glow render context.
use super::{
    glass::{GlassRenderer, GlassStyle},
    menu_layer::MenuLayer,
};
use eframe::{egui, egui_glow, glow};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FrameTag {
    generation: u64,
    serial: u64,
}

pub(super) struct Surface {
    gl: Arc<glow::Context>,
    pending: Option<image::RgbaImage>,
    ready: bool,
    renderer: Option<GlassRenderer>,
    layer: Option<MenuLayer>,
    error: Option<String>,
    key: u8,
    source_size: [u32; 2],
    trace: bool,
    sampled: u128,
    pending_sample: u128,
    generation: u64,
    serial: u64,
    painted: Option<FrameTag>,
    completed: Option<FrameTag>,
    shown: bool,
    deferred: Option<(image::RgbaImage, u128)>,
    unavailable: Option<String>,
    capture_error: Option<String>,
}
impl Surface {
    pub fn new(gl: Arc<glow::Context>, key: u8) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            gl,
            pending: None,
            ready: false,
            renderer: None,
            layer: None,
            error: None,
            key,
            source_size: [0, 0],
            trace: std::env::var("WACOS_LAYOUT_TRACE").is_ok_and(|value| value == "1"),
            sampled: 0,
            pending_sample: 0,
            generation: 0,
            serial: 0,
            painted: None,
            completed: None,
            shown: false,
            deferred: None,
            unavailable: None,
            capture_error: None,
        }))
    }
    pub fn background(&mut self, pixels: image::RgbaImage, sampled: u128) {
        // Keep the successfully drawn hidden buffer's exact source until its
        // first map. A later capture must not invalidate that acknowledgement
        // between the UI's visibility decision and the actual paint/swap.
        if self.first_frame_ready() && !self.shown {
            self.deferred = Some((pixels, sampled));
            return;
        }
        self.pending = Some(pixels);
        self.pending_sample = sampled;
        self.ready = true;
        self.unavailable = None;
        self.capture_error = None;
    }
    pub fn reset(&mut self, generation: u64) {
        self.ready = false;
        self.pending = None;
        self.generation = generation;
        self.serial = 0;
        self.painted = None;
        self.completed = None;
        self.shown = false;
        self.deferred = None;
        self.unavailable = None;
        self.capture_error = None;
        self.error = None;
    }
    pub fn capture_failed(&mut self, error: String, unavailable: bool) {
        if unavailable {
            self.unavailable = Some(error.clone());
        }
        self.capture_error = Some(error);
        // A changed stack is a discarded sample, not a reason to flash a flat
        // card. Keep only this generation's last successfully captured image.
    }
    pub fn fallback(&self) -> bool {
        self.error.is_some() || self.unavailable.is_some()
    }
    pub fn preparation_error(&self) -> Option<&str> {
        self.error
            .as_deref()
            .or(self.unavailable.as_deref())
            .or(self.capture_error.as_deref())
    }
    pub fn first_frame_ready(&self) -> bool {
        self.completed
            .is_some_and(|frame| frame.generation == self.generation)
    }
    pub fn frame(&mut self) -> FrameTag {
        self.serial = self.serial.wrapping_add(1);
        FrameTag {
            generation: self.generation,
            serial: self.serial,
        }
    }
    pub fn shown(&mut self) {
        self.shown = true;
        if let Some((pixels, sampled)) = self.deferred.take() {
            self.background(pixels, sampled);
        }
    }
    pub fn available(&self) -> bool {
        self.ready && self.error.is_none()
    }
    fn prepare(
        &mut self,
        size: [u32; 2],
        parent: Option<glow::Framebuffer>,
        needs_layer: bool,
    ) -> Result<(), String> {
        if let Some(pixels) = self.pending.take() {
            self.source_size = [pixels.width(), pixels.height()];
            self.sampled = self.pending_sample;
            if let Some(renderer) = &mut self.renderer {
                renderer.update_background(&pixels);
            } else {
                self.renderer = Some(GlassRenderer::new(Arc::clone(&self.gl), &pixels)?);
            }
        }
        if self.renderer.is_none() {
            return Err("菜单背景尚未就绪".into());
        }
        if needs_layer && self.layer.is_none() {
            let mut layer = MenuLayer::new(Arc::clone(&self.gl))?;
            if let Err(error) = layer.begin(size, parent) {
                layer.destroy();
                return Err(error);
            }
            layer.cancel(parent);
            self.layer = Some(layer);
        }
        Ok(())
    }
    pub fn begin(
        surface: &Arc<Mutex<Self>>,
        backdrop_canvas: egui::Rect,
        rect: egui::Rect,
        style: GlassStyle,
        frame: FrameTag,
        needs_layer: bool,
    ) -> egui::PaintCallback {
        let surface = Arc::clone(surface);
        egui::PaintCallback {
            rect: GlassRenderer::callback_rect(rect, style),
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut surface) = surface.lock() {
                    if frame.generation != surface.generation {
                        return;
                    }
                    let parent = painter.intermediate_fbo();
                    let result = (|| {
                        surface.prepare(info.screen_size_px, parent, needs_layer)?;
                        let target = if style.opacity < 1.0 {
                            Some(
                                surface
                                    .layer
                                    .as_mut()
                                    .unwrap()
                                    .begin(info.screen_size_px, parent)?,
                            )
                        } else {
                            parent
                        };
                        surface.renderer.as_mut().unwrap().paint(
                            &info,
                            target,
                            backdrop_canvas,
                            Some(GlassStyle {
                                opacity: 1.0,
                                ..style
                            }),
                        )
                    })();
                    surface.painted = result.is_ok().then_some(frame);
                    if surface.trace {
                        eprintln!(
                            "LAYOUT_MATERIAL {}",
                            serde_json::json!({
                            "key":surface.key,"ok":result.is_ok(),"utc_us":super::green_menu_backdrop::utc_us(),"backdrop_utc_us":surface.sampled,
                                "source_size":surface.source_size,"blur_physical":style.menu.map(|m|m.blur_physical),"opacity":style.opacity,
                            })
                        );
                    }
                    if let Err(error) = result {
                        if let Some(layer) = &mut surface.layer {
                            layer.cancel(parent);
                        }
                        eprintln!("Layout menu material: {error}");
                        surface.error = Some(error);
                    }
                }
            })),
        }
    }
    /// Place on the final viewport layer, after material, text and any fade
    /// composite. eframe 0.33's immediate viewport paints/swaps even while
    /// hidden, and applies Visible/Focus commands only after that swap.
    pub fn finish(
        surface: &Arc<Mutex<Self>>,
        canvas: egui::Rect,
        frame: FrameTag,
        fallback: bool,
        ctx: egui::Context,
    ) -> egui::PaintCallback {
        let surface = Arc::clone(surface);
        egui::PaintCallback {
            rect: canvas,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_, _| {
                let Ok(mut surface) = surface.lock() else {
                    return;
                };
                if surface.shown || frame.generation != surface.generation {
                    return;
                }
                let glass = surface.painted == Some(frame) && surface.error.is_none();
                if !(glass || fallback && surface.fallback()) {
                    return;
                }
                // Only the hidden opening frames synchronize. This callback
                // runs after the complete foreground and uses the current
                // viewport's GL context; subsequent live frames do not wait.
                if let Err(error) = super::glass::finish_frame(&surface.gl) {
                    surface.error = Some(error);
                    surface.completed = None;
                    return;
                }
                let first = !surface.first_frame_ready();
                surface.completed = Some(frame);
                if surface.trace {
                    eprintln!(
                        "LAYOUT_FIRST_FRAME {}",
                        serde_json::json!({"key":surface.key,"generation":frame.generation,
                            "frame":frame.serial,"glass":glass,"fallback":!glass,
                            "utc_us":super::green_menu_backdrop::utc_us(),
                            "backdrop_utc_us":surface.sampled,"source_size":surface.source_size,
                            "gpu_complete":true,"hidden":true})
                    );
                }
                drop(surface);
                if first {
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            })),
        }
    }
    pub fn end(
        surface: &Arc<Mutex<Self>>,
        canvas: egui::Rect,
        body: egui::Rect,
        opacity: f32,
    ) -> egui::PaintCallback {
        let surface = Arc::clone(surface);
        egui::PaintCallback {
            rect: canvas,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut surface) = surface.lock() {
                    if let Some(layer) = &mut surface.layer {
                        if let Err(error) = layer.end(
                            &info,
                            painter.intermediate_fbo(),
                            body.expand(24.0),
                            opacity,
                        ) {
                            surface.error = Some(error);
                        }
                    }
                }
            })),
        }
    }
    pub fn destroy(&mut self) {
        if let Some(mut renderer) = self.renderer.take() {
            renderer.destroy();
        }
        if let Some(mut layer) = self.layer.take() {
            layer.destroy();
        }
        self.reset(self.generation.wrapping_add(1));
    }
}
