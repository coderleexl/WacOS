#[path = "../../src/backdrop_x11.rs"]
mod backdrop_x11;

use backdrop_x11::{BackgroundSource, CaptureConfig, X11Backdrop, X11Source};
use std::{
    error::Error,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::{
        composite::ConnectionExt as _,
        render::{ConnectionExt as _, PictType},
        shape::{ConnectionExt as _, SK, SO},
        xproto::*,
    },
    wrapper::ConnectionExt as _,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
fn main() -> Result<()> {
    assert_eq!(
        std::env::var("WACOS_ISOLATED_BACKDROP_TEST").as_deref(),
        Ok("1"),
        "Run only in the documented isolated Xvfb session"
    );
    if std::env::args().any(|arg| arg == "--wayland-boundary") {
        assert!(matches!(
            X11Source::connect(CaptureConfig::default()),
            Err(backdrop_x11::CaptureError::Unavailable(_))
        ));
        return Ok(());
    }
    let out = std::env::var_os("WACOS_BACKDROP_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/backdrop-validation")
        });
    std::fs::create_dir_all(&out)?;
    let _ = std::fs::remove_file(out.join("results.json"));
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    assert_eq!(
        (screen.width_in_pixels, screen.height_in_pixels),
        (320, 240)
    );
    let mut capture = X11Source::connect(CaptureConfig::default())?;
    let pid = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let opacity = conn
        .intern_atom(false, b"_NET_WM_WINDOW_OPACITY")?
        .reply()?
        .atom;
    let wallpaper = conn.intern_atom(false, b"_XROOTPMAP_ID")?.reply()?.atom;
    let foreign_pid = std::process::id().wrapping_add(10000);
    let base = conn.generate_id()?;
    conn.create_pixmap(screen.root_depth, base, screen.root, 320, 240)?
        .check()?;
    let gc = conn.generate_id()?;
    conn.create_gc(gc, base, &CreateGCAux::new().foreground(0x141e28))?
        .check()?;
    conn.poly_fill_rectangle(
        base,
        gc,
        &[Rectangle {
            x: 0,
            y: 0,
            width: 320,
            height: 240,
        }],
    )?
    .check()?;
    conn.change_property32(
        PropMode::REPLACE,
        screen.root,
        wallpaper,
        AtomEnum::PIXMAP,
        &[base],
    )?
    .check()?;
    let window = |x: i16, y: i16, w: u16, h: u16, color: u32, p: u32| -> Result<Window> {
        let id = conn.generate_id()?;
        conn.create_window(
            screen.root_depth,
            id,
            screen.root,
            x,
            y,
            w,
            h,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().background_pixel(color),
        )?
        .check()?;
        if p != 0 {
            conn.change_property32(PropMode::REPLACE, id, pid, AtomEnum::CARDINAL, &[p])?
                .check()?;
        }
        conn.map_window(id)?.check()?;
        Ok(id)
    };
    let red = window(20, 20, 140, 120, 0xff0000, foreign_pid)?;
    let blue = window(80, 60, 140, 120, 0x0000ff, foreign_pid)?;
    // A WM-like frame with no PID, containing a child with our PID. Exclude
    // the whole frame; otherwise its contents feed our glass back into itself.
    let own_frame = window(90, 80, 70, 70, 0x00ff00, 0)?;
    let own_child = conn.generate_id()?;
    conn.create_window(
        screen.root_depth,
        own_child,
        own_frame,
        0,
        0,
        70,
        70,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().background_pixel(0x00ff00),
    )?
    .check()?;
    conn.change_property32(
        PropMode::REPLACE,
        own_child,
        pid,
        AtomEnum::CARDINAL,
        &[std::process::id()],
    )?
    .check()?;
    conn.map_window(own_child)?.check()?;
    conn.flush()?;
    let first = capture.capture(&[])?;
    assert_eq!(first.origin, [0, 0]);
    assert!(first.captured_at.elapsed() < Duration::from_secs(1));
    assert_eq!(first.background, BackgroundSource::RootWallpaperPixmap);
    assert!(first.has_client_content);
    assert_eq!(first.captured_windows, vec![red, blue]);
    assert!(first.excluded_windows.contains(&own_frame));
    assert_eq!(first.rgba.get_pixel(100, 100).0, [0, 0, 255, 255]);
    assert_eq!(first.rgba.get_pixel(30, 30).0, [255, 0, 0, 255]);
    assert_eq!(first.rgba.get_pixel(5, 5).0, [20, 30, 40, 255]);
    first
        .rgba
        .save(out.join("stacking-and-self-exclusion.png"))?;
    let excluded = capture.capture(&[blue])?;
    assert_eq!(excluded.rgba.get_pixel(100, 100).0, [255, 0, 0, 255]);
    excluded.rgba.save(out.join("explicit-exclusion.png"))?;
    conn.configure_window(
        blue,
        &ConfigureWindowAux::new().x(180).y(40).width(70).height(50),
    )?
    .check()?;
    conn.clear_area(false, blue, 0, 0, 0, 0)?.check()?;
    let moved = capture.capture(&[])?;
    assert_eq!(moved.rgba.get_pixel(100, 100).0, [255, 0, 0, 255]);
    assert_eq!(moved.rgba.get_pixel(190, 50).0, [0, 0, 255, 255]);
    assert_eq!(moved.rgba.get_pixel(190, 100).0, [20, 30, 40, 255]);
    moved.rgba.save(out.join("moved-and-resized.png"))?;
    conn.configure_window(
        blue,
        &ConfigureWindowAux::new().x(80).y(60).width(140).height(120),
    )?
    .check()?;
    conn.clear_area(false, blue, 0, 0, 0, 0)?.check()?;
    conn.configure_window(red, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?
        .check()?;
    let raised = capture.capture(&[])?;
    assert_eq!(raised.rgba.get_pixel(100, 100).0, [255, 0, 0, 255]);
    raised.rgba.save(out.join("restacked.png"))?;
    conn.configure_window(
        blue,
        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
    )?
    .check()?;
    conn.change_property32(
        PropMode::REPLACE,
        blue,
        opacity,
        AtomEnum::CARDINAL,
        &[0x80000000],
    )?
    .check()?;
    let translucent = capture.capture(&[])?;
    let pixel = translucent.rgba.get_pixel(100, 100).0;
    assert!((127..=128).contains(&pixel[0]) && (127..=128).contains(&pixel[2]) && pixel[1] == 0);
    translucent.rgba.save(out.join("window-opacity.png"))?;
    conn.delete_property(blue, opacity)?.check()?;
    conn.shape_rectangles(
        SO::SET,
        SK::BOUNDING,
        ClipOrdering::UNSORTED,
        blue,
        0,
        0,
        &[Rectangle {
            x: 0,
            y: 0,
            width: 50,
            height: 120,
        }],
    )?
    .check()?;
    let shaped = capture.capture(&[])?;
    assert_eq!(shaped.rgba.get_pixel(100, 100).0, [0, 0, 255, 255]);
    assert_eq!(shaped.rgba.get_pixel(140, 100).0, [255, 0, 0, 255]);
    shaped.rgba.save(out.join("shape-clipping.png"))?;
    conn.unmap_window(blue)?.check()?;
    let formats = conn.render_query_pict_formats()?.reply()?;
    let (visual, format) = formats.screens[screen_num]
        .depths
        .iter()
        .flat_map(|d| &d.visuals)
        .find_map(|v| {
            formats
                .formats
                .iter()
                .find(|f| {
                    f.id == v.format
                        && f.depth == 32
                        && f.type_ == PictType::DIRECT
                        && f.direct.alpha_mask == 255
                })
                .map(|f| (v.visual, f.direct))
        })
        .ok_or("Xvfb lacks ARGB32 visual")?;
    let argb = conn.generate_id()?;
    let colormap = conn.generate_id()?;
    conn.create_colormap(ColormapAlloc::NONE, colormap, screen.root, visual)?
        .check()?;
    let argb_color = (128u32 << format.alpha_shift) | (128u32 << format.green_shift);
    conn.create_window(
        32,
        argb,
        screen.root,
        40,
        40,
        70,
        70,
        0,
        WindowClass::INPUT_OUTPUT,
        visual,
        &CreateWindowAux::new()
            .colormap(colormap)
            .background_pixel(argb_color)
            .border_pixel(0),
    )?
    .check()?;
    conn.change_property32(
        PropMode::REPLACE,
        argb,
        pid,
        AtomEnum::CARDINAL,
        &[foreign_pid],
    )?
    .check()?;
    conn.map_window(argb)?.check()?;
    let alpha = capture.capture(&[])?;
    assert_eq!(alpha.rgba.get_pixel(50, 50).0, [127, 128, 0, 255]);
    alpha.rgba.save(out.join("argb-premultiplied.png"))?;
    // Worker exercises nonblocking latest-frame delivery and dynamic exclusions.
    let worker = X11Backdrop::spawn(CaptureConfig::default())?;
    let wait_frame = || -> Result<backdrop_x11::BackdropFrame> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(frame) = worker.take_latest() {
                return Ok(frame?);
            }
            if Instant::now() > deadline {
                return Err("Worker frame timeout".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    };
    assert_eq!(wait_frame()?.rgba.get_pixel(50, 50).0, [127, 128, 0, 255]);
    worker.set_excluded_windows(vec![argb]);
    assert_eq!(wait_frame()?.rgba.get_pixel(50, 50).0, [255, 0, 0, 255]);
    let stop = Instant::now();
    drop(worker);
    assert!(stop.elapsed() < Duration::from_millis(100));
    // After all foreign clients unmap, report empty content explicitly.
    conn.unmap_window(red)?.check()?;
    conn.unmap_window(argb)?.check()?;
    let empty = capture.capture(&[])?;
    assert!(!empty.has_client_content);
    assert!(empty.captured_windows.is_empty());
    conn.delete_property(screen.root, wallpaper)?.check()?;
    let fallback = capture.capture(&[])?;
    assert_eq!(fallback.background, BackgroundSource::SolidFallback);
    assert!(!fallback.has_client_content);
    // Malformed wallpaper properties cannot trick capture into reading a window.
    conn.change_property32(
        PropMode::REPLACE,
        screen.root,
        wallpaper,
        AtomEnum::PIXMAP,
        &[own_frame],
    )?
    .check()?;
    let guarded = capture.capture(&[])?;
    assert_eq!(guarded.background, BackgroundSource::SolidFallback);
    assert_eq!(guarded.rgba.get_pixel(100, 100).0, [24, 24, 24, 255]);
    conn.delete_property(screen.root, wallpaper)?.check()?;
    let border = conn.generate_id()?;
    conn.create_window(
        screen.root_depth,
        border,
        screen.root,
        230,
        160,
        50,
        40,
        3,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new()
            .background_pixel(0xffff00)
            .border_pixel(0x00ffff),
    )?
    .check()?;
    conn.map_window(border)?.check()?;
    let bordered = capture.capture(&[])?;
    assert_eq!(bordered.rgba.get_pixel(230, 160).0, [0, 255, 255, 255]);
    assert_eq!(bordered.rgba.get_pixel(233, 163).0, [255, 255, 0, 255]);
    bordered.rgba.save(out.join("border-coordinate.png"))?;
    conn.unmap_window(border)?.check()?;
    let negative = window(-10, 190, 40, 30, 0xff00ff, foreign_pid)?;
    let clipped = capture.capture(&[])?;
    assert_eq!(clipped.rgba.get_pixel(0, 200).0, [255, 0, 255, 255]);
    assert_eq!(clipped.rgba.get_pixel(30, 200).0, [24, 24, 24, 255]);
    clipped.rgba.save(out.join("offscreen-coordinate.png"))?;
    conn.unmap_window(negative)?.check()?;
    let mut provided = X11Source::connect(CaptureConfig {
        wallpaper: Some(image::RgbaImage::from_pixel(
            320,
            240,
            image::Rgba([10, 20, 30, 128]),
        )),
        ..Default::default()
    })?;
    let provided_frame = provided.capture(&[])?;
    assert_eq!(
        provided_frame.background,
        BackgroundSource::ProvidedWallpaper
    );
    assert_eq!(provided_frame.rgba.get_pixel(0, 0).0, [17, 22, 27, 255]);
    drop(provided);
    let boundary = std::process::Command::new(std::env::current_exe()?)
        .arg("--wayland-boundary")
        .env("WAYLAND_DISPLAY", "isolated-boundary-test")
        .status()?;
    assert!(boundary.success());
    // On Xvfb there is no other compositor. Once both sources and the worker
    // exit, window pixmaps must no longer be nameable: redirection was released.
    drop(capture);
    conn.composite_query_version(0, 4)?.reply()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let pixmap = conn.generate_id()?;
        if conn
            .composite_name_window_pixmap(own_frame, pixmap)?
            .check()
            .is_err()
        {
            break;
        }
        conn.free_pixmap(pixmap)?.check()?;
        assert!(
            Instant::now() < deadline,
            "Capture worker retained its redirection after drop"
        );
        thread::sleep(Duration::from_millis(10));
    }
    std::fs::write(
        out.join("results.json"),
        r#"{
  "isolated_display": "Xvfb 320x240x24 with Composite/Render/Shape",
  "stacking": "pass: blue hides red in overlap, QueryTree order preserved",
  "own_pid_descendant_exclusion": "pass: own green child excludes its complete parent frame",
  "explicit_exclusion": "pass: excluding blue reveals original red pixels",
  "move_resize": "pass: new pixmap dimensions and desktop position match; old location revealed",
  "restacking": "pass: raised red becomes the frontmost pixel",
  "window_opacity": "pass: 50% global opacity blends red/blue within 1/255",
  "shape": "pass: outside bounding shape exposes underlying red",
  "argb": "pass: premultiplied half-alpha green over red yields [127,128,0,255]",
  "worker": "pass: latest-frame delivery, dynamic exclusions and nonblocking drop",
  "fallback": "pass: no captured clients is explicit, solid wallpaper fallback is labelled",
  "border_and_offscreen_coordinates": "pass: border-inclusive pixmap origin and negative coordinates are correct",
  "wallpaper_window_guard": "pass: a window ID in the wallpaper property is rejected without reading its pixels",
  "provided_wallpaper": "pass: input alpha is flattened into the explicitly reported opaque base",
  "wayland_boundary": "pass: Wayland sessions return Unavailable before connecting",
  "resource_cleanup": "pass: capture drop releases automatic redirection; window pixmaps cease to be nameable",
  "scope": "No real user desktop windows were read; no root window image read. Native Wayland is unsupported."
}
"#,
    )?;
    println!("All isolated X11 backdrop assertions passed");
    Ok(())
}
