//! Real egui meshes and production menu-card/layer callbacks; no mock renderer.
#[path = "../../src/glass.rs"]
#[allow(dead_code)]
mod glass;
#[path = "../../src/menu_layer.rs"]
mod menu_layer;

use eframe::egui::{self, pos2, vec2, Color32, Rect};
use eframe::glow::{self, HasContext};
use glass::{GlassRenderer, GlassStyle, MenuMaterial};
use menu_layer::MenuLayer;
use std::sync::{Arc, Mutex};

struct Renderer {
    gl: Arc<glow::Context>,
    layer: MenuLayer,
    glass: GlassRenderer,
    error: Option<String>,
    probe_before: Vec<[u8; 4]>,
}
struct App {
    renderer: Arc<Mutex<Renderer>>,
    mode: String,
    frame: usize,
    requested: bool,
    parent_texture: Option<egui::TextureHandle>,
}

fn background(p: &egui::Painter, canvas: Rect, changed: bool) {
    for y in (0..canvas.height().ceil() as usize).step_by(16) {
        for x in (0..canvas.width().ceil() as usize).step_by(16) {
            let odd = (x / 16 + y / 16) % 2 == 0;
            let rgb = match (changed, odd) {
                (false, false) => (27, 53, 97),
                (false, true) => (178, 57, 28),
                (true, false) => (30, 169, 205),
                (true, true) => (176, 210, 39),
            };
            p.rect_filled(
                Rect::from_min_size(pos2(x as f32, y as f32), vec2(16., 16.)),
                0.,
                Color32::from_rgb(rgb.0, rgb.1, rgb.2),
            );
        }
    }
}
fn foreground(p: &egui::Painter, rect: Rect, opacity: f32) {
    let color = |color: Color32| color.gamma_multiply(opacity);
    p.text(
        rect.min + vec2(34., 20.),
        egui::Align2::LEFT_TOP,
        "Open fixture 012345",
        egui::FontId::proportional(13.),
        color(Color32::from_black_alpha(230)),
    );
    p.rect_filled(
        Rect::from_min_size(rect.min + vec2(6., 49.), vec2(rect.width() - 12., 28.)),
        8.,
        color(Color32::from_rgb(0, 99, 224)),
    );
    p.circle_filled(
        rect.min + vec2(24., 63.),
        10.,
        color(Color32::from_rgba_unmultiplied(255, 47, 111, 125)),
    );
    p.text(
        rect.min + vec2(40., 63.),
        egui::Align2::LEFT_CENTER,
        "Copy Aa HMWim 09",
        egui::FontId::proportional(13.),
        color(Color32::WHITE),
    );
    p.line_segment(
        [
            rect.min + vec2(12., 99.),
            rect.min + vec2(rect.width() - 12., 99.),
        ],
        egui::Stroke::new(1., color(Color32::from_black_alpha(70))),
    );
    p.text(
        rect.min + vec2(34., 115.),
        egui::Align2::LEFT_TOP,
        "Disabled semi-transparent",
        egui::FontId::proportional(13.),
        color(Color32::from_black_alpha(80)),
    );
    for i in 0..6 {
        p.circle_filled(
            rect.min + vec2(26. + i as f32 * 24., 167.),
            8.,
            color(Color32::from_rgba_unmultiplied(230, 50 + i * 30, 85, 100)),
        );
    }
}
const PROBE_POINTS: [[i32; 2]; 5] = [[531, 276], [64, 63], [323, 63], [64, 65], [315, 325]];
fn read_probes(gl: &glow::Context, size: [u32; 2]) -> Vec<[u8; 4]> {
    PROBE_POINTS
        .iter()
        .map(|[x, y]| {
            let mut rgba = [0_u8; 4];
            // Diagnostic-only synchronous read of the fixture's current FBO.
            unsafe {
                gl.read_pixels(
                    *x,
                    size[1] as i32 - 1 - *y,
                    1,
                    1,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut rgba)),
                );
            }
            rgba
        })
        .collect()
}
fn menu(
    p: &egui::Painter,
    renderer: &Arc<Mutex<Renderer>>,
    canvas: Rect,
    rect: Rect,
    opacity: f32,
    old: bool,
) {
    let style = GlassStyle {
        radius: 12.,
        opacity: if old { opacity } else { 1. },
        menu: Some(MenuMaterial {
            face: [0.96, 0.96, 0.965, 0.77],
            blur_physical: 16.,
            shadow_sigma: 6.5,
            shadow_offset: [0., 2.],
            shadow_alpha: 0.39,
            rim: true,
        }),
        ..Default::default()
    };
    let shared = Arc::clone(renderer);
    let probe = std::env::var("MENU_LAYER_PROBE").as_deref() == Ok("1");
    p.add(egui::PaintCallback {
        rect: GlassRenderer::callback_rect(rect, style),
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
            let mut renderer = shared.lock().unwrap();
            let parent = painter.intermediate_fbo();
            if probe {
                unsafe {
                    renderer.gl.bind_framebuffer(glow::FRAMEBUFFER, parent);
                }
                renderer.probe_before = read_probes(&renderer.gl, info.screen_size_px);
            }
            let result = (|| {
                if old {
                    renderer.glass.paint_captured(&info, parent, canvas, style)
                } else {
                    let layer = renderer.layer.begin(info.screen_size_px, parent)?;
                    renderer
                        .glass
                        .paint_captured_to(&info, parent, Some(layer), canvas, style)
                }
            })();
            if let Err(error) = result {
                renderer.layer.cancel(parent);
                renderer.error = Some(error);
            }
        })),
    });
    foreground(p, rect, if old { opacity } else { 1. });
    if !old {
        let shared = Arc::clone(renderer);
        p.add(egui::PaintCallback {
            rect: canvas,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                let mut renderer = shared.lock().unwrap();
                let layer_pixels = if probe { read_probes(&renderer.gl, info.screen_size_px) } else { vec![] };
                if let Err(error) =
                    renderer
                        .layer
                        .end(&info, painter.intermediate_fbo(), rect.expand(24.), opacity)
                {
                    renderer.error = Some(error);
                }
                if probe {
                    let after = read_probes(&renderer.gl, info.screen_size_px);
                    for (i, point) in PROBE_POINTS.iter().enumerate() {
                        println!("MENU_LAYER_PROBE {{\"point\":{:?},\"rect\":{:?},\"opacity\":{},\"before\":{:?},\"layer\":{:?},\"after\":{:?}}}", point, [rect.left(),rect.top(),rect.right(),rect.bottom()], opacity, renderer.probe_before[i],layer_pixels[i],after[i]);
                    }
                }
            })),
        });
    }
}

fn fault(p: &egui::Painter, renderer: &Arc<Mutex<Renderer>>, canvas: Rect, mode: &str) {
    let shared = Arc::clone(renderer);
    p.add(egui::PaintCallback {
        rect: canvas,
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
            let mut renderer = shared.lock().unwrap();
            if let Err(error) = renderer
                .layer
                .begin(info.screen_size_px, painter.intermediate_fbo())
            {
                renderer.error = Some(error);
            }
        })),
    });
    // These conspicuous old pixels must never escape after failure/cancel.
    p.rect_filled(canvas, 0., Color32::from_rgb(255, 17, 30));
    let shared = Arc::clone(renderer);
    let mode = mode.to_owned();
    p.add(egui::PaintCallback {
        rect: canvas,
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
            let mut renderer = shared.lock().unwrap();
            let parent = painter.intermediate_fbo();
            let result = (|| -> Result<(), String> {
                match mode.as_str() {
                    "error_nested" => {
                        let error = renderer
                            .layer
                            .begin(info.screen_size_px, parent)
                            .err()
                            .ok_or("Nested begin succeeded")?;
                        println!("EXPECTED_LAYER_ERROR: {error}");
                    }
                    "error_zero" => {
                        renderer.layer.end(&info, parent, canvas, 0.)?;
                        let error = renderer
                            .layer
                            .begin([0, info.screen_size_px[1]], parent)
                            .err()
                            .ok_or("Zero begin succeeded")?;
                        println!("EXPECTED_LAYER_ERROR: {error}");
                    }
                    "error_end" => {
                        let error = renderer
                            .layer
                            .end(&info, parent, canvas, f32::NAN)
                            .err()
                            .ok_or("Invalid end succeeded")?;
                        println!("EXPECTED_LAYER_ERROR: {error}");
                    }
                    "cancel_clear" => {
                        renderer.layer.cancel(parent);
                        renderer.layer.cancel(parent);
                        renderer.layer.begin(info.screen_size_px, parent)?;
                    }
                    _ => return Err("Unknown fault mode".into()),
                }
                renderer.layer.end(&info, parent, canvas, 0.5)
            })();
            if let Err(error) = result {
                renderer.error = Some(error);
            }
        })),
    });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.frame += 1;
        if let Some(error) = &self.renderer.lock().unwrap().error {
            eprintln!("GL-ERROR: {error}");
            std::process::exit(1);
        }
        if self.mode.starts_with("resize_") && self.frame == 2 {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(800., 500.)));
        }
        let canvas = ctx.content_rect();
        let p = ctx.layer_painter(egui::LayerId::background());
        let changed =
            self.mode.starts_with("changed_") || self.mode == "moving_half" && self.frame >= 6;
        if let Some(texture) = &self.parent_texture {
            p.image(
                texture.id(),
                canvas,
                Rect::from_min_max(egui::Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        } else {
            background(&p, canvas, changed);
        }
        let alpha = if self.mode.ends_with("_half") {
            0.5
        } else if self.mode.ends_with("_zero") {
            0.
        } else {
            1.
        };
        if self.mode.starts_with("error_") || self.mode == "cancel_clear" {
            fault(&p, &self.renderer, canvas, &self.mode);
        } else if matches!(
            self.mode.as_str(),
            "overlap_parent" | "overlap_half" | "overlap_fresh_child"
        ) {
            if self.mode != "overlap_fresh_child" {
                menu(
                    &p,
                    &self.renderer,
                    canvas,
                    Rect::from_min_size(pos2(64., 56.), vec2(260., 270.)),
                    0.5,
                    false,
                );
            }
            if self.mode != "overlap_parent" {
                menu(
                    &p,
                    &self.renderer,
                    canvas,
                    Rect::from_min_size(pos2(220., 120.), vec2(260., 230.)),
                    0.5,
                    false,
                );
            }
        } else if !self.mode.ends_with("_background") {
            let mut positions = vec![pos2(64., 56.)];
            let mut size = vec2(260., 270.);
            if self.mode.starts_with("edge_") {
                positions = vec![pos2(-20.25, -25.25), canvas.max - vec2(110.25, 130.25)];
            } else if matches!(self.mode.as_str(), "left_half" | "right_half" | "dual_half") {
                positions = match self.mode.as_str() {
                    "left_half" => vec![pos2(25., 56.)],
                    "right_half" => vec![pos2(390., 56.)],
                    _ => vec![pos2(25., 56.), pos2(390., 56.)],
                };
                size = vec2(220., 270.);
            } else if self.mode == "moving_half" && self.frame < 6 {
                positions = vec![pos2(350. - self.frame as f32 * 30., 100.)];
            }
            for pos in positions {
                menu(
                    &p,
                    &self.renderer,
                    canvas,
                    Rect::from_min_size(pos, size),
                    alpha,
                    self.mode.starts_with("old_"),
                );
            }
        }
        // Must stay on the parent and remain sharp after every end/error path.
        p.rect_filled(
            Rect::from_min_size(pos2(8., 8.), vec2(20., 20.)),
            0.,
            Color32::from_rgb(255, 0, 255),
        );
        let ready =
            self.frame >= 10 && (!self.mode.starts_with("resize_") || canvas.width() == 800.);
        if ready && !self.requested {
            self.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        for event in ctx.input(|input| input.events.clone()) {
            if let egui::Event::Screenshot { image, .. } = event {
                let bytes: Vec<_> = image
                    .pixels
                    .iter()
                    .flat_map(|pixel| pixel.to_array())
                    .collect();
                image::save_buffer(
                    std::env::var("MENU_LAYER_OUTPUT").unwrap(),
                    &bytes,
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                println!(
                    "MENU_LAYER_OK mode={} frames={} size={}x{}",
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
    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        let mut renderer = self.renderer.lock().unwrap();
        renderer.layer.destroy();
        renderer.layer.destroy();
        renderer.glass.destroy();
        renderer.glass.destroy();
        let error = unsafe { gl.unwrap().get_error() };
        assert_eq!(error, glow::NO_ERROR, "destroy must be idempotent");
        println!("MENU_LAYER_DESTROY_OK");
    }
}
fn main() -> eframe::Result {
    assert_eq!(std::env::var("WACOS_PRIVATE_GPU_TEST").as_deref(), Ok("1"));
    assert!(!matches!(
        std::env::var("DISPLAY").as_deref(),
        Ok(":0" | ":0.0")
    ));
    let mode = std::env::var("MENU_LAYER_MODE").unwrap_or_else(|_| "basic_full".into());
    let density = if mode.starts_with("hidpi_") { 2. } else { 1. };
    eframe::run_native(
        "Menu layer GPU check",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([640. * density, 400. * density])
                .with_decorations(false),
            renderer: eframe::Renderer::Glow,
            ..Default::default()
        },
        Box::new(move |cc| {
            cc.egui_ctx.set_pixels_per_point(density);
            let gl = cc.gl.clone().unwrap();
            let layer = MenuLayer::new(Arc::clone(&gl)).map_err(std::io::Error::other)?;
            let glass = GlassRenderer::new(Arc::clone(&gl), &image::RgbaImage::new(1, 1))
                .map_err(std::io::Error::other)?;
            let parent_texture =
                if matches!(mode.as_str(), "overlap_background" | "overlap_fresh_child") {
                    let image = image::open(std::env::var("MENU_LAYER_PARENT").unwrap())
                        .unwrap()
                        .to_rgba8();
                    Some(cc.egui_ctx.load_texture(
                        "captured-overlap-parent",
                        egui::ColorImage::from_rgba_unmultiplied(
                            [image.width() as usize, image.height() as usize],
                            image.as_raw(),
                        ),
                        egui::TextureOptions::NEAREST,
                    ))
                } else {
                    None
                };
            Ok(Box::new(App {
                renderer: Arc::new(Mutex::new(Renderer {
                    gl,
                    layer,
                    glass,
                    error: None,
                    probe_before: vec![],
                })),
                mode,
                frame: 0,
                requested: false,
                parent_texture,
            }))
        }),
    )
}
