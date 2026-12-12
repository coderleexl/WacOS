//! Deterministic content, rendered through the product's actual scene callbacks.
#[path = "../../src/scroll_glass.rs"]
mod scroll_glass;

use eframe::egui::{self, pos2, vec2, Color32, Rect};
use scroll_glass::{RoundedClip, SceneStyle, ScrollRenderer};
use std::sync::{Arc, Mutex};

struct App {
    renderer: Arc<Mutex<ScrollRenderer>>,
    frame: usize,
    mode: String,
    requested: bool,
}

fn background(p: &egui::Painter, canvas: Rect, changed: bool) {
    p.rect_filled(canvas, 0, Color32::from_rgb(31, 49, 77));
    for y in (0..canvas.height().ceil() as usize).step_by(8) {
        for x in (0..canvas.width().ceil() as usize).step_by(8) {
            let odd = (x / 8 + y / 8) % 2 == 0;
            let c = match (changed, odd) {
                (false, true) => Color32::from_rgb(12, 45, 93),
                (false, false) => Color32::from_rgb(100, 37, 22),
                (true, true) => Color32::from_rgb(160, 207, 47),
                (true, false) => Color32::from_rgb(30, 151, 198),
            };
            p.rect_filled(
                Rect::from_min_size(pos2(x as f32, y as f32), vec2(8.0, 8.0)),
                0,
                c,
            );
        }
    }
}

fn content(p: &egui::Painter, canvas: Rect, offset: f32) {
    // An opaque scene makes its premultiplied alpha known. The resulting edge
    // is still translucent because scene_draw fades the entire scene itself.
    p.rect_filled(canvas, 0, Color32::from_rgb(244, 245, 246));
    for x in (60..270).step_by(2) {
        p.rect_filled(
            Rect::from_min_max(pos2(x as f32, 0.0), pos2(x as f32 + 1.0, canvas.bottom())),
            0,
            Color32::from_rgb(10, 18, 24),
        );
    }
    for row in -30_i32..70 {
        let y = row as f32 * 19.0 - offset;
        let color = match row.rem_euclid(4) {
            0 => Color32::from_rgb(220, 35, 54),
            1 => Color32::from_rgb(15, 166, 106),
            2 => Color32::from_rgb(26, 104, 221),
            _ => Color32::from_rgb(234, 150, 18),
        };
        p.rect_filled(
            Rect::from_min_size(pos2(60.0, y), vec2(210.0, 5.0)),
            0,
            color,
        );
        p.text(
            pos2(286.0, y),
            egui::Align2::LEFT_TOP,
            format!("{:02}  HMWim  Scroll 0123456789", row.rem_euclid(99)),
            egui::FontId::proportional(12.0),
            Color32::from_rgb(12, 20, 28),
        );
        p.line_segment(
            [pos2(286.0, y + 16.0), pos2(canvas.right() - 45.0, y + 16.0)],
            egui::Stroke::new(1.0, color),
        );
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.frame += 1;
        if let Some(error) = &self.renderer.lock().unwrap().last_error {
            if self.mode == "error_invalid_slot" && error.contains("invalid slot") {
                if self.frame == 2 {
                    println!("EXPECTED_SCENE_ERROR: {error}");
                }
            } else {
                eprintln!("GL-ERROR: {error}");
                std::process::exit(1);
            }
        }
        if self.mode == "rapid" {
            match self.frame {
                8 => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(800.0, 500.0))),
                24 => {
                    ctx.set_pixels_per_point(2.0);
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(640.0, 400.0)));
                }
                48 => {
                    ctx.set_pixels_per_point(1.0);
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(640.0, 400.0)));
                }
                60 => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(640.0, 400.0))),
                _ => {}
            }
        }
        let canvas = ctx.content_rect();
        if self.mode == "rapid" && matches!(self.frame, 8 | 24 | 48 | 60 | 90) {
            println!(
                "RAPID frame={} logical={}x{} ppp={}",
                self.frame,
                canvas.width(),
                canvas.height(),
                ctx.pixels_per_point()
            );
        }
        let p = ctx.layer_painter(egui::LayerId::background());
        background(
            &p,
            canvas,
            self.mode == "parent_changed" || self.mode == "background_b",
        );
        if self.mode == "error_invalid_slot" {
            p.add(ScrollRenderer::begin(&self.renderer, canvas, 99));
            p.rect_filled(
                Rect::from_min_size(pos2(100.0, 100.0), vec2(30.0, 30.0)),
                0,
                Color32::from_rgb(255, 0, 255),
            );
            p.add(ScrollRenderer::end(
                &self.renderer,
                canvas,
                99,
                SceneStyle {
                    area: canvas,
                    band: 62.0,
                    fade: [0.0; 4],
                    clip: None,
                },
            ));
            p.rect_filled(
                Rect::from_min_size(pos2(8.0, 8.0), vec2(20.0, 20.0)),
                0,
                Color32::from_rgb(255, 0, 255),
            );
        } else if !self.mode.contains("background_") {
            let offset = if self.mode.starts_with("scroll") {
                37.0
            } else if self.mode == "rapid" && self.frame < 76 {
                ((self.frame * 17) % 211) as f32
            } else {
                0.0
            };
            let source_only = self.mode.ends_with("source");
            let area = if source_only || self.mode == "edge" {
                canvas
            } else if self.mode == "dual" {
                Rect::from_min_max(pos2(40.0, 40.0), pos2(300.0, 360.0))
            } else {
                Rect::from_min_max(pos2(40.0, 40.0), canvas.max - vec2(40.0, 40.0))
            };
            let band = if source_only || self.mode == "nomask" {
                0.0
            } else {
                62.0
            };
            p.add(ScrollRenderer::begin(&self.renderer, canvas, 0));
            content(&p, canvas, offset);
            p.add(ScrollRenderer::end(
                &self.renderer,
                canvas,
                0,
                SceneStyle {
                    area,
                    band,
                    fade: if self.mode == "no_fade" || self.mode == "edge" {
                        [0.0; 4]
                    } else {
                        [0.87, 0.88, 0.90, 0.9]
                    },
                    clip: (self.mode == "rounded").then_some(RoundedClip {
                        rect: area,
                        radius: 26.0,
                    }),
                },
            ));
            if self.mode == "dual" {
                p.add(ScrollRenderer::begin(&self.renderer, canvas, 1));
                content(&p, canvas, 37.0);
                p.add(ScrollRenderer::end(
                    &self.renderer,
                    canvas,
                    1,
                    SceneStyle {
                        area: Rect::from_min_max(pos2(340.0, 40.0), pos2(600.0, 360.0)),
                        band: 62.0,
                        fade: [0.87, 0.88, 0.90, 0.9],
                        clip: None,
                    },
                ));
            }
            // This foreground stays sharp and proves GL framebuffer/state was
            // restored before egui continues drawing subsequent shapes.
            if !source_only {
                p.rect_filled(
                    Rect::from_min_size(pos2(8.0, 8.0), vec2(20.0, 20.0)),
                    0,
                    Color32::from_rgb(255, 0, 255),
                );
            }
        }
        let ready = self.frame >= if self.mode == "rapid" { 90 } else { 6 };
        if ready
            && !self.requested
            && (self.mode != "rapid" || (canvas.size() - vec2(640.0, 400.0)).length() < 0.1)
        {
            self.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        for event in ctx.input(|i| i.events.clone()) {
            if let egui::Event::Screenshot { image, .. } = event {
                let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    std::env::var("SCROLL_GLASS_OUTPUT").unwrap(),
                    &bytes,
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                println!(
                    "SCROLL_GPU_OK mode={} frames={} size={}x{}",
                    self.mode,
                    self.frame,
                    image.width(),
                    image.height()
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        ctx.request_repaint();
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.renderer.lock().unwrap().destroy();
        self.renderer.lock().unwrap().destroy();
    }
}

fn main() -> eframe::Result {
    assert_eq!(
        std::env::var("WACOS_PRIVATE_GPU_TEST").as_deref(),
        Ok("1"),
        "Use verify.py's private Xvfb"
    );
    assert!(
        !matches!(std::env::var("DISPLAY").as_deref(), Ok(":0" | ":0.0")),
        "Refusing :0"
    );
    let mode = std::env::var("SCROLL_GLASS_MODE").unwrap_or_else(|_| "full".into());
    let density = if mode.starts_with("hidpi") { 2.0 } else { 1.0 };
    let size = if mode.starts_with("resized") {
        [800.0, 500.0]
    } else {
        [640.0 * density, 400.0 * density]
    };
    eframe::run_native(
        "Scroll glass GPU check",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size(size)
                .with_decorations(false),
            renderer: eframe::Renderer::Glow,
            ..Default::default()
        },
        Box::new(move |cc| {
            cc.egui_ctx.set_pixels_per_point(density);
            let renderer =
                ScrollRenderer::new(cc.gl.clone().unwrap()).map_err(std::io::Error::other)?;
            Ok(Box::new(App {
                renderer: Arc::new(Mutex::new(renderer)),
                frame: 0,
                mode,
                requested: false,
            }))
        }),
    )
}
