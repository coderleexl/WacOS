# X11 backdrop capture: implementation and isolated evidence

`src/backdrop_x11.rs` is an opt-in background worker for Linux/X11. It reads actual Composite window pixmaps and composes them in root `QueryTree` stacking order. It never requests an image of the root window or the compositor overlay. The supplied fixture uses only windows it creates in a separate Xvfb server; no real user window was sampled during this validation.

## Integration

```toml
x11rb = { version = "=0.13.2", features = ["composite", "render", "shape"] }
```

The cached `composite` feature already brings `xfixes`, `render` and `shape` transitively; listing the three used protocols explicitly documents the requirements. `image::RgbaImage` is the existing image type. There is no unsafe code or new native library dependency.

```rust
let backdrop = X11Backdrop::spawn(CaptureConfig {
    wallpaper: Some(known_wallpaper),
    ..Default::default()
})?;

// Called from the UI update loop; never waits for X11.
if let Some(result) = backdrop.take_latest() {
    match result {
        Ok(frame) => {
            // frame.rgba covers the selected X11 screen in physical pixels.
            // Crop using the preview's physical client-area desktop coordinates
            // minus frame.origin before passing it to update_background().
            // Report frame.background and frame.has_client_content honestly.
        }
        Err(error) => {
            // Surface the error and retain the previous valid frame if useful.
            // A fallback wallpaper is not a successful live-window capture.
        }
    }
}
```

`CaptureConfig::default()` excludes `std::process::id()` and limits sampling to fewer than 15 fps. The root children can be window-manager frames: all descendants are checked for `_NET_WM_PID`, and a matching descendant excludes the complete frame. Input-only and unmapped windows are skipped. `set_excluded_windows(Vec<u32>)` replaces supplementary exclusions, useful when registering a new surface before its PID property exists. Changing this set discards any stale in-flight frame.

The caller must publish `_NET_WM_PID` on every surface or register its native XID before showing it. PID-less unrelated popups cannot be reliably attributed to the application by X11 alone. The native app integration should verify its windows set the PID property.

`BackdropFrame` reports the ordered captured and excluded hierarchy IDs, source timestamp, physical screen origin, `has_client_content`, and `BackgroundSource::{RootWallpaperPixmap, ProvidedWallpaper, SolidFallback}`. Root wallpaper comes only from a genuine pixmap advertised by `_XROOTPMAP_ID`/`ESETROOT_PMAP_ID`; a window XID in these properties is rejected. The provided image is center-cover fitted and flattened to an opaque base. An empty desktop is explicitly distinct from captured clients. Any eligible-window failure discards the frame rather than hiding it behind wallpaper.

## Rendering and lifetime

The connection requests **automatic** Composite redirection, which can coexist with an existing compositor's manual redirection. It does not acquire the compositor selection, redirect the root itself, map the overlay, move windows or alter their contents. Pixmaps include the window border and descendants; Shape bounding rectangles remove pixels outside shaped windows. XRender visual masks determine channel ordering and premultiplied alpha; `_NET_WM_WINDOW_OPACITY` is applied separately.

A fresh pixmap is named for each window on each sample, because resize/remap replaces the backing storage. Every successfully named pixmap is freed even when subsequent decoding fails. Coordinates come from the window-to-root translation with border adjustment. Move/resize or stacking changes detected during a sample discard that sample for retry. Screen and hierarchy size limits bound allocations and traversal.

Dropping `X11Backdrop` signals the worker immediately; it does not block the UI on an X server reply. The worker owns its connection, so returning drops that connection and releases its automatic redirection. If the server stops responding during a reply, cleanup waits on that reply in the detached worker; no UI thread joins it. The fixture verifies redirection is gone after normal shutdown.

## Reproduce without reading the real desktop

From the repository root, with Rust and Xvfb installed:

```bash
cargo build --offline --manifest-path rust-teste/linux/tests/backdrop_x11/Cargo.toml --target-dir rust-teste/linux/target
xvfb-run -a -s '-screen 0 320x240x24 +extension Composite +extension RENDER +extension SHAPE' env -u WAYLAND_DISPLAY XDG_SESSION_TYPE=x11 WACOS_ISOLATED_BACKDROP_TEST=1 rust-teste/linux/target/debug/wacos-backdrop-check
cargo clippy --offline --manifest-path rust-teste/linux/tests/backdrop_x11/Cargo.toml --target-dir rust-teste/linux/target -- -D warnings
```

The harness refuses to run without its isolated-test marker and checks the fixture screen dimensions. Do not set that marker on the real desktop. It defaults to `artifacts/backdrop-validation/` (override with `WACOS_BACKDROP_OUTPUT`) and writes `results.json` only after all pixel assertions pass and writes these real captured images:

| Image | Assertion |
| --- | --- |
| `stacking-and-self-exclusion.png` | Blue covers red; the green own-process child excludes its entire outer frame |
| `explicit-exclusion.png` | Excluding blue reveals red beneath it |
| `moved-and-resized.png` | Blue's new position/size are correct; its old position reveals the scene |
| `restacked.png` | Raising red changes overlap pixels to red |
| `window-opacity.png` | Half-opacity blue over red produces the expected red/blue blend |
| `shape-clipping.png` | Outside blue's shape, underlying red remains visible |
| `argb-premultiplied.png` | Half-alpha green over red produces `[127,128,0,255]` |
| `border-coordinate.png` | Border-inclusive pixmap and interior origin match desktop coordinates |
| `offscreen-coordinate.png` | A partially offscreen window is cropped without shifting its pixels |

Further assertions cover worker delivery/exclusion updates, nonblocking drop, root-wallpaper window-ID rejection, provided-wallpaper alpha, explicit empty/fallback state, Wayland rejection, and release of Composite redirection.

## Boundaries

Native Wayland capture is not implemented. The adapter refuses Wayland sessions even if an XWayland `DISPLAY` is present; those X11 clients do not represent all native Wayland surfaces. A future Wayland backend needs compositor/portal integration and a reliable way to exclude the shell's surfaces.

This is a CPU composition prototype capped at 15 fps, not a replacement compositor or a performance-tuned desktop service. It does not reproduce compositor-generated shadows, color-management transforms, effects or transition animations. Window-management and multi-output scale conversion remain caller responsibilities. Only the selected X11 screen is captured; its RandR monitor coordinates are root-relative. The isolated tests do not establish compatibility with every real window manager, compositor, driver or initial-redirection repaint behavior.

## Actual eframe app integration

After building the main Linux binary with `--live-backdrop` support:

```bash
python3 rust-teste/linux/tests/backdrop_x11/integration.py
```

This script creates its own private 1280 × 800 Xvfb with two colored X11 windows and a real wallpaper pixmap. It starts the main binary with `--live-backdrop --capture-dir ... --quit-after-ms 22000` on that private display only. Screenshots come from the app's F12 path, so screenshot tools cannot disturb pointer grabs or long-press interactions. The script never opens or closes a window on the user's display.

The assertions check `_NET_WM_PID` against the launched app PID; the first `BACKDROP_READY` record must exclude the actual app window and include both fixture windows. Exact pixels in the opaque foreground app must match the windows behind it. Moving and recoloring one fixture must change both the clear background and Dock glass; a later frame with fixed input must remain stable. F12 must leave the app running and the timed exit must succeed. Captures, logs and a machine-readable result are written to `artifacts/backdrop-integration/`.
