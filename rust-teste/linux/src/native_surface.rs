//! Per-window deferred graphics for built-in applications. Creation/destruction
//! runs in Glow callbacks, never in a platform event or background I/O worker.
use super::{
    glass::{GlassRenderer, GlassStyle},
    menu_layer::MenuLayer,
    scroll_glass::{SceneStyle, ScrollRenderer},
};
use eframe::{egui, egui_glow, glow};
use std::sync::{Arc, Mutex};

pub(super) struct NativeSurface {
    gl: Arc<glow::Context>,
    image: Arc<image::RgbaImage>,
    glass: Option<GlassRenderer>,
    menu: Option<GlassRenderer>,
    menu_layer: Option<MenuLayer>,
    scroll: Option<ScrollRenderer>,
    pub error: Option<String>,
    destroyed: bool,
}
impl NativeSurface {
    pub fn new(gl: Arc<glow::Context>, image: Arc<image::RgbaImage>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            gl,
            image,
            glass: None,
            menu: None,
            menu_layer: None,
            scroll: None,
            error: None,
            destroyed: false,
        }))
    }
    pub fn background(&mut self, image: Arc<image::RgbaImage>) {
        if let Some(renderer) = &mut self.glass {
            renderer.update_background(&image);
        }
        self.image = image;
    }
    fn prepare(&mut self) -> Result<(), String> {
        if self.destroyed {
            return Err("Native surface already released".into());
        }
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        if self.glass.is_none() {
            self.glass = Some(GlassRenderer::new(Arc::clone(&self.gl), &self.image)?);
        }
        if self.scroll.is_none() {
            self.scroll = Some(ScrollRenderer::new(Arc::clone(&self.gl))?);
        }
        Ok(())
    }
    pub fn glass(
        surface: &Arc<Mutex<Self>>,
        canvas: egui::Rect,
        rect: egui::Rect,
        style: GlassStyle,
    ) -> egui::PaintCallback {
        let surface = Arc::clone(surface);
        egui::PaintCallback {
            rect: GlassRenderer::callback_rect(rect, style),
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut surface) = surface.lock() {
                    let result = surface.prepare().and_then(|()| {
                        surface.glass.as_mut().unwrap().paint(
                            &info,
                            painter.intermediate_fbo(),
                            canvas,
                            Some(style),
                        )
                    });
                    if let Err(error) = result {
                        surface.error = Some(error);
                    }
                }
            })),
        }
    }
    pub fn scene(
        surface: &Arc<Mutex<Self>>,
        canvas: egui::Rect,
        slot: usize,
        paint_rect: egui::Rect,
        style: SceneStyle,
    ) -> Option<super::settings_content::ContentScene> {
        if surface.lock().ok()?.error.is_some() {
            return None;
        }
        let begin_surface = Arc::clone(surface);
        let end_surface = Arc::clone(surface);
        Some(super::settings_content::ContentScene {
            paint_rect,
            begin: egui::PaintCallback {
                rect: canvas,
                callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                    if let Ok(mut surface) = begin_surface.lock() {
                        let result = surface.prepare().and_then(|()| {
                            surface.scroll.as_mut().unwrap().begin_scene(
                                slot,
                                info.screen_size_px,
                                painter.intermediate_fbo(),
                            )
                        });
                        if let Err(error) = result {
                            surface.error = Some(error);
                        }
                    }
                })),
            },
            end: egui::PaintCallback {
                rect: canvas,
                callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                    if let Ok(mut surface) = end_surface.lock() {
                        if let Some(renderer) = &mut surface.scroll {
                            if let Err(error) =
                                renderer.end_scene(slot, &info, painter.intermediate_fbo(), style)
                            {
                                surface.error = Some(error);
                            }
                        }
                    }
                })),
            },
        })
    }
    /// The menu samples actual UI pixels already painted in this viewport.
    /// During a fade, shadow, surface and subsequent ordinary egui meshes draw
    /// into one transparent layer. Pair with menu_end on the SAME PaintList.
    pub fn menu_begin(
        surface: &Arc<Mutex<Self>>,
        canvas: egui::Rect,
        rect: egui::Rect,
        style: GlassStyle,
    ) -> egui::PaintCallback {
        let surface = Arc::clone(surface);
        egui::PaintCallback {
            rect: GlassRenderer::callback_rect(rect, style),
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut surface) = surface.lock() {
                    let parent = painter.intermediate_fbo();
                    let result = (|| {
                        if surface.destroyed {
                            return Err("Native menu surface already released".into());
                        }
                        if surface.menu.is_none() {
                            surface.menu = Some(GlassRenderer::new(
                                Arc::clone(&surface.gl),
                                &image::RgbaImage::new(1, 1),
                            )?);
                        }
                        if surface.menu_layer.is_none() {
                            // Prepare once when opening the menu; shader/texture
                            // creation must not stall its short exit animation.
                            let mut layer = MenuLayer::new(Arc::clone(&surface.gl))?;
                            if let Err(error) = layer.begin(info.screen_size_px, parent) {
                                layer.destroy();
                                return Err(error);
                            }
                            layer.cancel(parent);
                            surface.menu_layer = Some(layer);
                        }
                        if style.opacity >= 1.0 {
                            // Identity opacity needs no extra texture/composite.
                            return surface
                                .menu
                                .as_mut()
                                .unwrap()
                                .paint_captured(&info, parent, canvas, style);
                        }
                        let layer = surface
                            .menu_layer
                            .as_mut()
                            .unwrap()
                            .begin(info.screen_size_px, parent)?;
                        surface.menu.as_mut().unwrap().paint_captured_to(
                            &info,
                            parent,
                            Some(layer),
                            canvas,
                            GlassStyle {
                                opacity: 1.0,
                                ..style
                            },
                        )
                    })();
                    if let Err(error) = result {
                        if let Some(layer) = &mut surface.menu_layer {
                            layer.cancel(parent);
                        }
                        surface.error = Some(error);
                    }
                }
            })),
        }
    }
    pub fn menu_end(
        surface: &Arc<Mutex<Self>>,
        canvas: egui::Rect,
        rect: egui::Rect,
        opacity: f32,
    ) -> egui::PaintCallback {
        let surface = Arc::clone(surface);
        egui::PaintCallback {
            rect: canvas,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut surface) = surface.lock() {
                    if let Some(layer) = &mut surface.menu_layer {
                        if let Err(error) = layer.end(
                            &info,
                            painter.intermediate_fbo(),
                            rect.expand(24.0),
                            opacity,
                        ) {
                            surface.error = Some(error);
                        }
                    }
                }
            })),
        }
    }
    /// Call only with the application GL context current (paint or on_exit).
    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        if let Some(mut renderer) = self.glass.take() {
            renderer.destroy();
        }
        if let Some(mut renderer) = self.scroll.take() {
            renderer.destroy();
        }
        if let Some(mut renderer) = self.menu.take() {
            renderer.destroy();
        }
        if let Some(mut layer) = self.menu_layer.take() {
            layer.destroy();
        }
    }
    pub fn dispose(canvas: egui::Rect, surfaces: Vec<Arc<Mutex<Self>>>) -> egui::PaintCallback {
        egui::PaintCallback {
            rect: canvas,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_, _| {
                for surface in &surfaces {
                    if let Ok(mut surface) = surface.lock() {
                        surface.destroy();
                    }
                }
            })),
        }
    }
}
