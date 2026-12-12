#[path = "../../src/glass.rs"]
#[allow(dead_code)] // Native child-capture API is covered by application UI tests.
mod glass;
use eframe::egui;
use std::sync::{Arc, Mutex};
struct App {
    glass: Arc<Mutex<glass::GlassRenderer>>,
    menu: Arc<Mutex<glass::GlassRenderer>>,
    frame: u32,
}
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.frame += 1;
        let canvas = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::background());
        let mode = std::env::var("GLASS_MODE").unwrap_or_default();
        if self.frame == 2 && matches!(mode.as_str(), "update" | "native_update") {
            self.glass
                .lock()
                .unwrap()
                .update_background(&backdrop(800, true));
        }
        if matches!(mode.as_str(), "pan" | "native_pan") {
            self.glass.lock().unwrap().pan = [0.05, 0.025];
        }
        painter.add(glass::GlassRenderer::background(&self.glass, canvas));
        if mode.starts_with("menu_") {
            if self.frame == 2 && mode.ends_with("resize") {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1000.0, 500.0)));
            }
            let changed = mode.ends_with("update") && self.frame >= 2;
            // These are real egui pixels painted AFTER the wallpaper callback.
            // The menu must capture them, not reuse its original source image.
            for i in 0..12 {
                painter.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(40.0 + i as f32 * 30.0, 45.0),
                        egui::vec2(16.0, 300.0),
                    ),
                    0.0,
                    if changed {
                        egui::Color32::from_rgb(30, 180, 50)
                    } else {
                        egui::Color32::from_rgb(220, 40, 90)
                    },
                );
            }
            if !mode.starts_with("menu_background") {
                let dark = mode == "menu_dark";
                let style = glass::GlassStyle {
                    radius: 12.0,
                    dark,
                    opacity: if mode == "menu_half" { 0.5 } else { 1.0 },
                    menu: Some(glass::MenuMaterial {
                        face: if dark {
                            [0.165, 0.165, 0.172, 0.85]
                        } else {
                            [0.96, 0.96, 0.965, 0.77]
                        },
                        blur_physical: 16.0,
                        shadow_sigma: if dark { 7.5 } else { 6.5 },
                        shadow_offset: [0.0, if dark { 4.0 } else { 2.0 }],
                        shadow_alpha: if dark { 0.29 } else { 0.39 },
                        rim: true,
                    }),
                    ..Default::default()
                };
                let panel = |rect: egui::Rect| {
                    let menu = Arc::clone(&self.menu);
                    painter.add(egui::PaintCallback {
                        rect: glass::GlassRenderer::callback_rect(rect, style),
                        callback: Arc::new(eframe::egui_glow::CallbackFn::new(
                            move |info, painter| {
                                let mut menu = menu.lock().unwrap();
                                if let Err(error) = menu.paint_captured(
                                    &info,
                                    painter.intermediate_fbo(),
                                    canvas,
                                    style,
                                ) {
                                    menu.last_error = Some(error);
                                }
                            },
                        )),
                    });
                };
                if mode.starts_with("menu_edges") {
                    // Both framebuffer boundaries and half-physical-pixel
                    // edges must retain full-image mirror sampling. Reusing
                    // one renderer also exercises disjoint cached-texture ROIs.
                    for position in [
                        egui::pos2(-0.25, -0.25),
                        egui::pos2(600.25, -0.25),
                        egui::pos2(-0.25, 280.25),
                        egui::pos2(600.25, 280.25),
                    ] {
                        panel(egui::Rect::from_min_size(
                            position,
                            egui::vec2(200.0, 120.0),
                        ));
                    }
                } else if mode.starts_with("menu_move") {
                    // Reuse the same blur textures across distant, partially
                    // offscreen regions before the final fractional position.
                    let positions = [
                        egui::pos2(460.0, 190.0),
                        egui::pos2(0.0, 0.0),
                        egui::pos2(401.0, 173.0),
                        egui::pos2(20.0, 42.0),
                        egui::pos2(-80.0, 230.0),
                        egui::pos2(459.25, 172.75),
                    ];
                    let index = self.frame.saturating_sub(1).min(5) as usize;
                    panel(egui::Rect::from_min_size(
                        positions[index],
                        egui::vec2(300.0, 200.0),
                    ));
                } else {
                    panel(egui::Rect::from_min_size(
                        egui::pos2(60.0, 80.0),
                        egui::vec2(300.0, 200.0),
                    ));
                    if mode == "menu_nested" {
                        panel(egui::Rect::from_min_size(
                            egui::pos2(250.0, 140.0),
                            egui::vec2(300.0, 200.0),
                        ));
                    }
                }
            }
        } else if mode != "background" {
            let native = mode.starts_with("native_");
            let dark = mode == "native_dark";
            let edge = mode == "native_edge";
            let knobs = mode == "native_knobs";
            let rect = egui::Rect::from_min_size(
                if mode == "mixed_shell" {
                    egui::pos2(450.0, 0.0)
                } else if edge {
                    egui::Pos2::ZERO
                } else {
                    egui::pos2(60.0, 80.0)
                },
                egui::vec2(300.0, 200.0),
            );
            let mut style = glass::GlassStyle {
                radius: if edge {
                    0.0
                } else if native {
                    19.0
                } else {
                    36.0
                },
                chromatic: mode != "nodisp",
                refraction: if mode == "lowref" { 0.0 } else { 0.6 },
                min_frost: if matches!(mode.as_str(), "highblur" | "mixed_shell") {
                    16.0
                } else {
                    0.0
                },
                ..Default::default()
            };
            if native {
                style.native_frost = true;
                style.dark = dark;
                style.native_face = if dark {
                    [0.176, 0.176, 0.185, 0.74]
                } else {
                    [
                        0.95,
                        0.95,
                        0.955,
                        if mode == "native_reduced" { 0.97 } else { 0.71 },
                    ]
                };
                style.tint = if dark {
                    [0.0, 0.0, 0.0, 0.10]
                } else {
                    [1.0, 1.0, 1.0, 0.18]
                };
                if knobs {
                    style.chromatic = false;
                    style.refraction = 0.0;
                    style.min_frost = 64.0;
                    style.tint_strength = 1.0;
                    style.tinted = true;
                    style.clear_border = false;
                    style.border_strength = 0.0;
                    style.specular = 0.0;
                    style.pointer = [1.0, 1.0];
                }
            }
            painter.add(glass::GlassRenderer::glass(
                &self.glass,
                rect,
                canvas,
                style,
            ));
            if mode == "native_mixed" {
                painter.add(glass::GlassRenderer::glass(
                    &self.glass,
                    egui::Rect::from_min_size(egui::pos2(450.0, 0.0), egui::vec2(300.0, 200.0)),
                    canvas,
                    glass::GlassStyle {
                        radius: 36.0,
                        min_frost: 16.0,
                        ..Default::default()
                    },
                ));
            }
        }
        if let Some(err) = &self.glass.lock().unwrap().last_error {
            eprintln!("GL-ERROR: {err}");
            std::process::exit(1);
        }
        if let Some(err) = &self.menu.lock().unwrap().last_error {
            eprintln!("GL-ERROR: {err}");
            std::process::exit(1);
        }
        if self.frame == 6 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        for event in ctx.input(|i| i.events.clone()) {
            if let egui::Event::Screenshot { image, .. } = event {
                let buf: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    std::env::var("GLASS_OUTPUT").unwrap_or("/tmp/wacos-glass-check.png".into()),
                    &buf,
                    image.size[0] as u32,
                    image.size[1] as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                println!("GPU render succeeded");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        ctx.request_repaint();
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.glass.lock().unwrap().destroy();
        self.menu.lock().unwrap().destroy();
        self.menu.lock().unwrap().destroy();
        self.glass.lock().unwrap().destroy();
    }
}
fn backdrop(width: u32, changed: bool) -> image::RgbaImage {
    let mut image = image::RgbaImage::new(width, 400);
    for (x, y, p) in image.enumerate_pixels_mut() {
        let c = if ((x / 25) + (y / 25)) % 2 == 0 {
            220
        } else {
            65
        };
        let green = ((x as f32 / width as f32) * 255.0) as u8;
        *p = image::Rgba([
            c,
            if changed { 255 - green } else { green },
            ((y as f32 / 400.0) * 255.0) as u8,
            255,
        ]);
    }
    image
}
fn main() -> eframe::Result {
    let mode = std::env::var("GLASS_MODE").unwrap_or_default();
    let mut image = backdrop(if mode.contains("cover") { 1600 } else { 800 }, false);
    if mode == "native_edge" {
        for (x, _, pixel) in image.enumerate_pixels_mut() {
            let value = if (x / 4) % 2 == 0 { 235 } else { 20 };
            *pixel = image::Rgba([value, value, value, 255]);
        }
    }
    eframe::run_native(
        "Glass GPU check",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size(
                if mode.ends_with("hidpi") {
                    [1600.0, 800.0]
                } else {
                    [800.0, 400.0]
                },
            ),
            ..Default::default()
        },
        Box::new(move |cc| {
            if mode.ends_with("hidpi") {
                cc.egui_ctx.set_pixels_per_point(2.0);
            }
            let glass = glass::GlassRenderer::new(cc.gl.clone().unwrap(), &image)
                .map_err(std::io::Error::other)?;
            let menu =
                glass::GlassRenderer::new(cc.gl.clone().unwrap(), &image::RgbaImage::new(1, 1))
                    .map_err(std::io::Error::other)?;
            Ok(Box::new(App {
                glass: Arc::new(Mutex::new(glass)),
                menu: Arc::new(Mutex::new(menu)),
                frame: 0,
            }))
        }),
    )
}
