//! Real-GL cache contract: exact fresh/cached RGBA, primitive count and state.
extern crate self as wacos_linux_preview;
#[path = "../../src/genie.rs"]
pub mod genie;
#[path = "../../src/genie_gl.rs"]
#[allow(dead_code)]
mod genie_gl;
#[path = "../../src/motion.rs"]
pub mod motion;
use eframe::{egui, glow};
use genie::{GenieDirection, GenieGeometry, GeniePlan, RectPx, prepare_genie_levels};
use genie_gl::GenieRenderer;
use glow::HasContext;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};
fn plan(direction: GenieDirection, offset: f32) -> GeniePlan {
    GeniePlan::new(
        GenieGeometry {
            window: RectPx {
                left: 80. + offset,
                top: 40.,
                right: 400. + offset,
                bottom: 280.,
            },
            dock_slot: RectPx {
                left: 500.,
                top: 400.,
                right: 548.,
                bottom: 448.,
            },
            overlay_origin: [0., 0.],
            capture_size: [320, 240],
        },
        direction,
    )
    .unwrap()
}
fn pixels(changed: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for y in 0..240 {
        for x in 0..320 {
            let a = if x < 9 || y < 7 || x >= 311 || y >= 233 {
                0
            } else if (x / 19 + y / 23) % 3 == 0 {
                128
            } else {
                255
            };
            let rgb = if changed {
                [35, 210, 90]
            } else {
                [
                    if x % 4 < 2 { 220 } else { 25 },
                    30 + y * 210 / 239,
                    if y % 6 < 3 { 200 } else { 40 },
                ]
            };
            for c in rgb {
                out.push(((c * a + 127) / 255) as u8);
            }
            out.push(a as u8);
        }
    }
    out
}
struct Target {
    texture: glow::Texture,
    fbo: glow::Framebuffer,
    size: [u32; 2],
}
impl Target {
    unsafe fn new(gl: &glow::Context, size: [u32; 2]) -> Self {
        unsafe {
            let texture = gl.create_texture().unwrap();
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(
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
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::NEAREST as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::NEAREST as i32,
            );
            let fbo = gl.create_framebuffer().unwrap();
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            assert_eq!(
                gl.check_framebuffer_status(glow::FRAMEBUFFER),
                glow::FRAMEBUFFER_COMPLETE
            );
            Self { texture, fbo, size }
        }
    }
    unsafe fn clear(&self, gl: &glow::Context, bg: [u8; 4]) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            gl.disable(glow::SCISSOR_TEST);
            gl.color_mask(true, true, true, true);
            gl.clear_color(
                bg[0] as f32 / 255.,
                bg[1] as f32 / 255.,
                bg[2] as f32 / 255.,
                bg[3] as f32 / 255.,
            );
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }
    unsafe fn read(&self, gl: &glow::Context) -> Vec<u8> {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            let mut data = vec![0; self.size[0] as usize * self.size[1] as usize * 4];
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            gl.read_pixels(
                0,
                0,
                self.size[0] as i32,
                self.size[1] as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut data)),
            );
            data
        }
    }
    unsafe fn destroy(self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.fbo);
            gl.delete_texture(self.texture);
        }
    }
}
fn save(path: PathBuf, size: [u32; 2], data: Vec<u8>) {
    let mut image = image::RgbaImage::from_raw(size[0], size[1], data).unwrap();
    image::imageops::flip_vertical_in_place(&mut image);
    image.save(path).unwrap();
}
fn info(size: [u32; 2], ppp: f32, clipped: bool) -> egui::PaintCallbackInfo {
    let viewport = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(size[0] as f32 / ppp, size[1] as f32 / ppp),
    );
    egui::PaintCallbackInfo {
        viewport,
        clip_rect: if clipped {
            egui::Rect::from_min_max(
                egui::pos2(100. / ppp, 100. / ppp),
                egui::pos2(420. / ppp, 300. / ppp),
            )
        } else {
            viewport
        },
        pixels_per_point: ppp,
        screen_size_px: size,
    }
}
unsafe fn poison(gl: &glow::Context, other: glow::Framebuffer) {
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(other));
        gl.viewport(7, 9, 17, 19);
        gl.enable(glow::SCISSOR_TEST);
        gl.scissor(0, 0, 0, 0);
        gl.enable(glow::DEPTH_TEST);
        gl.enable(glow::STENCIL_TEST);
        gl.enable(glow::CULL_FACE);
        gl.disable(glow::BLEND);
        gl.blend_equation(glow::FUNC_REVERSE_SUBTRACT);
        gl.blend_func(glow::ZERO, glow::ZERO);
        gl.color_mask(false, false, false, false);
        gl.active_texture(glow::TEXTURE3);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.bind_vertex_array(None);
        gl.use_program(None);
    }
}
fn run_cases(gl: Arc<glow::Context>, out: &std::path::Path, parent: Option<glow::Framebuffer>) {
    let mut cached = GenieRenderer::new(gl.clone()).unwrap();
    let mut fresh = GenieRenderer::new(gl.clone()).unwrap();
    let mut current = plan(GenieDirection::Minimize, 0.);
    let original = prepare_genie_levels(&current, &pixels(false)).unwrap();
    let changed = prepare_genie_levels(&current, &pixels(true)).unwrap();
    cached.prepare(current.clone(), &original).unwrap();
    fresh.prepare(current.clone(), &original).unwrap();
    let a = unsafe { Target::new(&gl, [640, 480]) };
    let b = unsafe { Target::new(&gl, [640, 480]) };
    let large = unsafe { Target::new(&gl, [800, 600]) };
    let query = unsafe { gl.create_query().unwrap() };
    let mut rows = Vec::new();
    let scenarios = [
        ("first_zero", 0., false),
        ("repeat_zero", 0., true),
        ("moving", 37., false),
        ("repeat_moving", 37., true),
        ("reverse_end", 580., false),
        ("restore_615", 615., true),
        ("restore_736", 736., true),
        ("clipped_poison", 855., true),
        ("ppp_clip_poison", 983., true),
        ("new_parent_background", 1095., true),
        ("resize_large", 1095., false),
        ("resize_back", 1095., false),
        ("prepare_changed", 580., false),
        ("repeat_changed", 615., true),
        ("reverse_min", 0., false),
        ("retarget", 0., false),
        ("clear", 0., false),
        ("repopulate_before_invalid", 580., false),
        ("invalid_prepare", 0., false),
        ("recover", 580., false),
        ("invalid_plan", 580., false),
    ];
    for (index, (name, elapsed, expected_hit)) in scenarios.into_iter().enumerate() {
        let expected_error = matches!(name, "clear" | "invalid_prepare" | "invalid_plan");
        match name {
            "reverse_end" | "reverse_min" | "retarget" => {
                current = plan(
                    if name == "reverse_end" {
                        GenieDirection::Restore
                    } else {
                        GenieDirection::Minimize
                    },
                    if name == "retarget" { 35. } else { 0. },
                );
                cached.set_plan(current.clone()).unwrap();
            }
            "prepare_changed" => {
                cached.prepare(current.clone(), &changed).unwrap();
                fresh.prepare(current.clone(), &changed).unwrap();
            }
            "clear" => cached.clear(),
            "invalid_prepare" => {
                assert!(cached.prepare(current.clone(), &[]).is_err());
            }
            "recover" | "repopulate_before_invalid" => {
                current = plan(GenieDirection::Restore, 0.);
                cached.prepare(current.clone(), &original).unwrap();
                fresh.prepare(current.clone(), &original).unwrap();
            }
            "invalid_plan" => {
                let mut geometry = current.geometry();
                geometry.capture_size = [640, 480];
                let bad = GeniePlan::new(geometry, GenieDirection::Restore).unwrap();
                assert!(cached.set_plan(bad).is_err());
            }
            _ => {}
        }
        let target = if name == "resize_large" {
            &large
        } else if name == "new_parent_background" {
            &b
        } else {
            &a
        };
        let bg = if name == "new_parent_background" {
            [90, 40, 135, 255]
        } else {
            [17, 29, 43, 255]
        };
        let params = info(
            target.size,
            if name == "ppp_clip_poison" { 2. } else { 1. },
            name == "clipped_poison" || name == "ppp_clip_poison",
        );
        unsafe {
            target.clear(&gl, bg);
            poison(&gl, b.fbo);
            gl.finish();
            gl.begin_query(glow::PRIMITIVES_GENERATED, query);
        }
        let start = Instant::now();
        let result = cached.paint(&params, Some(target.fbo), elapsed);
        unsafe {
            gl.end_query(glow::PRIMITIVES_GENERATED);
            gl.finish();
        }
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let primitives = unsafe { gl.get_query_parameter_u32(query, glow::QUERY_RESULT) };
        assert_eq!(result.is_err(), expected_error, "{name}");
        assert_eq!(
            unsafe { gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING) },
            target.fbo.0.get() as i32,
            "parent {name}"
        );
        let actual = unsafe { target.read(&gl) };
        let expected = if expected_error {
            bg.repeat((target.size[0] * target.size[1]) as usize)
        } else {
            fresh.set_plan(current.clone()).unwrap();
            unsafe {
                target.clear(&gl, bg);
                poison(&gl, b.fbo);
            }
            fresh.paint(&params, Some(target.fbo), elapsed).unwrap();
            unsafe {
                gl.finish();
                target.read(&gl)
            }
        };
        let max = actual
            .iter()
            .zip(&expected)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert_eq!(max, 0, "pixels {name}");
        if expected_error {
            assert_eq!(primitives, 0, "invalid group {name}");
        } else if expected_hit {
            assert_eq!(primitives, 1, "cache did not reuse {name}");
        } else {
            assert!(
                primitives > 1,
                "cache incorrectly reused {name}: {primitives}"
            );
        }
        let error = unsafe { gl.get_error() };
        assert_eq!(error, glow::NO_ERROR, "GL {name}");
        save(
            out.join(format!("{index:02}-{name}-cached.png")),
            target.size,
            actual,
        );
        save(
            out.join(format!("{index:02}-{name}-fresh.png")),
            target.size,
            expected,
        );
        rows.push(serde_json::json!({"case":name,"elapsed_ms":elapsed,"expected_hit":expected_hit,"expected_error":expected_error,"primitives":primitives,"completed_wall_ms":ms,"max_rgba_difference":max,"size":target.size,"pixels_per_point":params.pixels_per_point}));
    }
    cached.destroy();
    cached.destroy();
    fresh.destroy();
    fresh.destroy();
    unsafe {
        gl.delete_query(query);
        a.destroy(&gl);
        b.destroy(&gl);
        large.destroy(&gl);
        gl.bind_framebuffer(glow::FRAMEBUFFER, parent);
    }
    assert_eq!(unsafe { gl.get_error() }, glow::NO_ERROR);
    std::fs::write(out.join("cache-results.json"),serde_json::to_vec_pretty(&serde_json::json!({"passed":true,"cases":rows,"context":unsafe{gl.get_parameter_string(glow::RENDERER)}})).unwrap()).unwrap();
}

struct State {
    gl: Arc<glow::Context>,
    done: bool,
}
struct App {
    state: Arc<Mutex<State>>,
    out: PathBuf,
}
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.state.lock().unwrap().done {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let shared = self.state.clone();
        let out = self.out.clone();
        ctx.layer_painter(egui::LayerId::background())
            .add(egui::PaintCallback {
                rect: ctx.content_rect(),
                callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_, painter| {
                    let mut state = shared.lock().unwrap();
                    if !state.done {
                        run_cases(state.gl.clone(), &out, painter.intermediate_fbo());
                        state.done = true;
                        println!("GENIE_CACHE_OK");
                    }
                })),
            });
        ctx.request_repaint();
    }
}
fn main() -> eframe::Result {
    assert_eq!(std::env::var("WACOS_PRIVATE_GPU_TEST").as_deref(), Ok("1"));
    assert!(!matches!(
        std::env::var("DISPLAY").as_deref(),
        Ok(":0" | ":0.0")
    ));
    let out = PathBuf::from(std::env::var("GENIE_OUTPUT_DIR").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    eframe::run_native(
        "Genie cache check",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([640., 480.]),
            renderer: eframe::Renderer::Glow,
            vsync: false,
            ..Default::default()
        },
        Box::new(move |cc| {
            Ok(Box::new(App {
                state: Arc::new(Mutex::new(State {
                    gl: cc.gl.clone().unwrap(),
                    done: false,
                })),
                out,
            }))
        }),
    )
}
