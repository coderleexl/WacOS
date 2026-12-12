//! Owned-display fixture exercising the actual production Genie GL renderer.
//! The Python oracle independently recomputes the original source equations.
extern crate self as wacos_linux_preview;
#[path = "../../src/genie.rs"]
pub mod genie;
#[path = "../../src/genie_gl.rs"]
#[allow(dead_code)]
mod genie_gl;
#[path = "../../src/motion.rs"]
pub mod motion;

use eframe::{egui, glow};
use genie::{
    GenieDirection, GenieGeometry, GeniePlan, GenieTextureLevel, RectPx, prepare_genie_levels,
};
use genie_gl::GenieRenderer;
use glow::HasContext;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

const BACKGROUND: [u8; 4] = [17, 29, 43, 255];
#[derive(Clone)]
struct Scene {
    name: String,
    direction: GenieDirection,
    time: f64,
    density: f32,
    window: RectPx,
    dock: RectPx,
    size: [u32; 2],
}
impl Scene {
    fn new(name: String) -> Self {
        let density = if name.starts_with("hidpi_") { 2.0 } else { 1.0 };
        let base = name.strip_prefix("hidpi_").unwrap_or(&name);
        let direction = if base.starts_with("restore_") {
            GenieDirection::Restore
        } else {
            GenieDirection::Minimize
        };
        let time = match base {
            "min_start" | "restore_start" | "clear" | "error_prepare" | "background" => 0.0,
            "min_early" => 75.0,
            "min_mid" => 230.0,
            "upward" => 100.0,
            "min_late" => 400.0,
            "min_end" | "restore_end" | "restore_reuse" => 580.0,
            "restore_early" => 120.0,
            "restore_mid" => 290.0,
            _ => panic!("Unknown fixture scene: {name}"),
        };
        let rect = |left, top, right, bottom| RectPx {
            left: left * density,
            top: top * density,
            right: right * density,
            bottom: bottom * density,
        };
        Self {
            window: rect(80.0, 40.0, 400.0, 280.0),
            dock: if base == "upward" {
                rect(500.0, -1000.0, 548.0, -952.0)
            } else {
                rect(500.0, 400.0, 548.0, 448.0)
            },
            size: [(320.0 * density) as u32, (240.0 * density) as u32],
            name,
            direction,
            time,
            density,
        }
    }
    fn plan(&self, direction: GenieDirection) -> GeniePlan {
        GeniePlan::new(
            GenieGeometry {
                window: self.window,
                dock_slot: self.dock,
                overlay_origin: [0.0, 0.0],
                capture_size: self.size,
            },
            direction,
        )
        .unwrap()
    }
    fn metadata(&self) -> serde_json::Value {
        let rect = |r: RectPx| [r.left, r.top, r.right, r.bottom];
        serde_json::json!({
            "name": self.name, "direction": format!("{:?}", self.direction),
            "elapsed_ms": self.time, "density": self.density,
            "window": rect(self.window), "dock_slot": rect(self.dock),
            "overlay_origin": [0,0], "source_size": self.size,
            "canvas_size": [(640.0*self.density) as u32,(480.0*self.density) as u32],
            "background": BACKGROUND, "source_encoding": "top-left premultiplied RGBA8",
            "source": format!("{}-source.png",self.name),
        })
    }
}

fn source(size: [u32; 2]) -> Vec<u8> {
    let [width, height] = size;
    let mut bytes = Vec::with_capacity(width as usize * height as usize * 4);
    let radius = 16.0_f32;
    for y in 0..height {
        for x in 0..width {
            let dx = (radius - (x as f32 + 0.5).min(width as f32 - x as f32 - 0.5)).max(0.0);
            let dy = (radius - (y as f32 + 0.5).min(height as f32 - y as f32 - 0.5)).max(0.0);
            let edge_alpha = (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
            let body_alpha =
                if x > width / 4 && x < width * 3 / 4 && y > height / 3 && y < height * 2 / 3 {
                    if (x / 7 + y / 9) % 2 == 0 { 96 } else { 192 }
                } else {
                    255
                };
            let alpha = (body_alpha as f32 * edge_alpha).round() as u8;
            let rgb = [
                if x % 4 < 2 { 220 } else { 35 },
                (35 + y * 220 / (height - 1)) as u8,
                if y % 6 < 3 { 210 } else { 30 },
            ];
            bytes.extend(rgb.map(|c| ((u32::from(c) * u32::from(alpha) + 127) / 255) as u8));
            bytes.push(alpha);
        }
    }
    bytes
}

struct State {
    renderer: GenieRenderer,
    gl: Arc<glow::Context>,
    changed: bool,
    error: Option<String>,
}
struct App {
    scene: Scene,
    state: Arc<Mutex<State>>,
    out: PathBuf,
    ready_frames: usize,
    requested: bool,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(error) = &self.state.lock().unwrap().error {
            panic!("GENIE_GPU_ERROR: {error}");
        }
        let canvas = ctx.content_rect();
        // egui's zoom bootstrap can expose the old 10000-point placeholder.
        // Do not capture or count frames until the actual logical canvas exists.
        if (canvas.width() - 640.0).abs() > 0.1
            || (canvas.height() - 480.0).abs() > 0.1
            || (ctx.pixels_per_point() - self.scene.density).abs() > 0.001
        {
            ctx.request_repaint();
            return;
        }
        self.ready_frames += 1;
        let painter = ctx.layer_painter(egui::LayerId::background());
        painter.rect_filled(
            canvas,
            0,
            egui::Color32::from_rgb(BACKGROUND[0], BACKGROUND[1], BACKGROUND[2]),
        );
        let shared = Arc::clone(&self.state);
        let scene = self.scene.clone();
        let step = self.ready_frames >= 3;
        painter.add(egui::PaintCallback {
            rect: canvas,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                let mut state = shared.lock().unwrap();
                let parent = painter.intermediate_fbo();
                let fault = matches!(scene.name.as_str(), "clear" | "error_prepare");
                let result = (|| -> Result<(), String> {
                    if step && !state.changed {
                        state.changed = true;
                        match scene.name.as_str() {
                            "clear" => {
                                state.renderer.clear();
                                state.renderer.clear();
                            }
                            "error_prepare" => {
                                let error = state
                                    .renderer
                                    .prepare(scene.plan(scene.direction), &[])
                                    .err()
                                    .ok_or("Empty prepare unexpectedly succeeded")?;
                                println!("GENIE_EXPECTED_ERROR {error}");
                            }
                            "restore_reuse" => state
                                .renderer
                                .set_plan(scene.plan(GenieDirection::Restore))?,
                            _ => {}
                        }
                    }
                    if scene.name != "background" {
                        let result = state.renderer.paint(&info, parent, scene.time);
                        if fault && step {
                            if result.is_ok() {
                                return Err("Cleared/invalid snapshot unexpectedly rendered".into());
                            }
                        } else {
                            result?;
                        }
                    }
                    let error = unsafe { state.gl.get_error() };
                    if error != glow::NO_ERROR {
                        return Err(format!("GL error 0x{error:x}"));
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    state.error = Some(error);
                }
            })),
        });
        // Ordinary egui mesh after the callback proves parent/FBO restoration.
        painter.rect_filled(
            egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(12.0, 12.0)),
            0,
            egui::Color32::from_rgb(255, 0, 255),
        );
        if self.ready_frames >= 6 && !self.requested {
            self.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        for event in ctx.input(|input| input.events.clone()) {
            if let egui::Event::Screenshot { image, .. } = event {
                let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    self.out.join(format!("{}.png", self.scene.name)),
                    &bytes,
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                println!(
                    "GENIE_GPU_OK scene={} frames={} size={}x{}",
                    self.scene.name,
                    self.ready_frames,
                    image.width(),
                    image.height()
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        ctx.request_repaint();
    }
    fn on_exit(&mut self, _: Option<&glow::Context>) {
        let mut state = self.state.lock().unwrap();
        state.renderer.destroy();
        state.renderer.destroy();
        assert_eq!(unsafe { state.gl.get_error() }, glow::NO_ERROR);
        println!("GENIE_DESTROY_OK");
    }
}

fn main() -> eframe::Result {
    let dump_only = std::env::var("GENIE_DUMP_ONLY").as_deref() == Ok("1");
    if !dump_only {
        assert_eq!(std::env::var("WACOS_PRIVATE_GPU_TEST").as_deref(), Ok("1"));
        assert!(!matches!(
            std::env::var("DISPLAY").as_deref(),
            Ok(":0" | ":0.0")
        ));
    }
    let scene = Scene::new(std::env::var("GENIE_MODE").unwrap_or_else(|_| "min_mid".into()));
    let out = PathBuf::from(std::env::var("GENIE_OUTPUT_DIR").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    let pixels = source(scene.size);
    image::save_buffer(
        out.join(format!("{}-source.png", scene.name)),
        &pixels,
        scene.size[0],
        scene.size[1],
        image::ColorType::Rgba8,
    )
    .unwrap();
    std::fs::write(
        out.join(format!("{}.json", scene.name)),
        serde_json::to_vec_pretty(&scene.metadata()).unwrap(),
    )
    .unwrap();
    let plan = scene.plan(if scene.name == "restore_reuse" {
        GenieDirection::Minimize
    } else {
        scene.direction
    });
    let levels: Vec<GenieTextureLevel> = prepare_genie_levels(&plan, &pixels).unwrap();
    if dump_only || std::env::var("GENIE_DIAGNOSTICS").as_deref() == Ok("1") {
        let frame = plan.sample(scene.time);
        let diagnostic = serde_json::json!({
            "scope": "Diagnostic comparison only; verify.py does not read this as expected output",
            "global_opacity": frame.global_opacity,
            "levels": frame.levels.iter().map(|level| serde_json::json!({
                "level": level.level,
                "strips": level.strips.iter().map(|strip| serde_json::json!({
                    "clip": [strip.clip.left,strip.clip.top,strip.clip.right,strip.clip.bottom],
                    "matrix": strip.transform.coefficients,
                    "regular":strip.regular_opacity.clamp(0.0,1.0),
                    "average":strip.average_opacity.clamp(0.0,1.0),
                })).collect::<Vec<_>>()
            })).collect::<Vec<_>>()
        });
        std::fs::write(
            out.join(format!("{}-diagnostic-frame.json", scene.name)),
            serde_json::to_vec_pretty(&diagnostic).unwrap(),
        )
        .unwrap();
        for (index, level) in levels.iter().enumerate() {
            for (name, bytes) in [("regular", &level.rgba), ("average", &level.averaged_rgba)] {
                image::save_buffer(
                    out.join(format!(
                        "{}-diagnostic-level-{index}-{name}.png",
                        scene.name
                    )),
                    bytes,
                    level.size[0],
                    level.size[1],
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
    }
    if dump_only {
        return Ok(());
    }
    let density = scene.density;
    eframe::run_native(
        "Genie GPU check",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([640.0 * density, 480.0 * density])
                .with_decorations(false),
            renderer: eframe::Renderer::Glow,
            vsync: false,
            ..Default::default()
        },
        Box::new(move |cc| {
            cc.egui_ctx.set_pixels_per_point(density);
            let gl = cc.gl.clone().unwrap();
            let mut renderer =
                GenieRenderer::new(Arc::clone(&gl)).map_err(std::io::Error::other)?;
            renderer
                .prepare(plan, &levels)
                .map_err(std::io::Error::other)?;
            println!("GENIE_GL {}", unsafe {
                gl.get_parameter_string(glow::VERSION)
            });
            Ok(Box::new(App {
                scene,
                out,
                state: Arc::new(Mutex::new(State {
                    renderer,
                    gl,
                    changed: false,
                    error: None,
                })),
                ready_frames: 0,
                requested: false,
            }))
        }),
    )
}
