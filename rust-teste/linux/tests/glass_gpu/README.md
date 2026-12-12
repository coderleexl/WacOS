# Linux GPU glass validation

This harness renders the Linux `GlassRenderer` through the same eframe/Glow callbacks as the preview. It checks the shell's optical glass, the native Finder sidebar's separate frost pipeline, and context menus capturing already painted application pixels. It supplies a deterministic checkerboard, color gradient and actual egui color bars, saves real GPU output, and checks the pixels. It does not capture the desktop or validate the whole shell against Windows screenshots.

From the repository root, with Rust, Xvfb and Python Pillow installed:

```bash
cargo build --locked --manifest-path rust-teste/linux/tests/glass_gpu/Cargo.toml --target-dir rust-teste/linux/target
python3 rust-teste/linux/tests/glass_gpu/verify.py
cargo test --locked --manifest-path rust-teste/linux/tests/glass_gpu/Cargo.toml --target-dir rust-teste/linux/target
```

The standalone manifest does not change the preview's dependency graph. The verifier owns an Xvfb display, temporary configuration and a frozen, SHA256-recorded binary; it never uses the inherited display or session bus. It fails on application/GL errors, missing or incomplete screenshots, incorrect source coordinates, optical parameters having no effect, incorrect native composition, or leaked shell settings into native frost. It overwrites PNGs and `metrics.json` in `../../artifacts/glass-validation/` (or `--output DIR`). The harness requests the screenshot on rendered frame six and calls resource destruction twice through `App::on_exit` to check idempotence.

| Output | Change from `full.png` | Assertion |
| --- | --- | --- |
| `full.png` | Default source parameters, 300 × 200 logical-pixel glass | Real blur, refraction and border output exists |
| `nodisp.png` | Chromatic dispersion disabled | Red/blue change; green remains exactly unchanged |
| `lowref.png` | Refraction 0.6 → 0.0 | Image changes; 0.0 means the original 40% strength, not no refraction |
| `highblur.png` | Minimum frost 0 → 16 | Image changes without changing tint, veil or refraction settings |
| `background.png` | No glass | Five source samples exactly match uploaded RGB values and orientation |
| `pan.png` | UV offset [0.05, 0.025] | Exact +40 source pixels X and +10 pixels Y outside glass; glass image changes |
| `cover.png` | Source width 800 → 1600, same canvas | Centered cover sampling maps canvas X to source X + 400 |
| `update.png` | Frame 2 replaces the source, inverting its green channel | Clear pixels match replacement exactly; blur cache updates and glass changes |
| `hidpi.png` | 2× UI density, 1600 × 800 physical output | Source samples, including just outside glass bounds, match bilinear sampling within 1/255 |

The original nine checks remain in place. An optional same-driver baseline compares every pixel and requires whole-image MAE below .001/255, maximum difference at most 2/255, and fewer than .1% changed pixels:

```sh
python3 rust-teste/linux/tests/glass_gpu/verify.py \
  --shell-baseline rust-teste/linux/artifacts/glass-native-baseline
```

That directory must contain the nine pre-change PNGs. The baseline captured before the native frost branch uses frozen binary SHA256 `a2b3aa66a04225e4a7f528b0c69d36fd2608c36ceb30a2f0d7ba7d36c28bef51`; it is local validation evidence, not a portable golden image across graphics drivers. The earlier binary predates the current fixture build; shell optical calculations/defaults are unchanged, but sparse compiler/quantization differences must be recorded rather than described as bit-identical.

| Additional output | Independent assertion |
| --- | --- |
| `native_light`, `native_dark`, `native_reduced` | Source-derived Gaussian/saturation, quantized face, application tint and white sheen match an independent Pillow composition reference |
| `native_knobs` | Changing shell refraction, dispersion, grain-related tint options and shell border parameters has exactly zero effect on native frost |
| `native_hidpi` | At 2× density, sigma remains 16 **physical** pixels; a deliberately wrong 32-pixel reference must fit worse |
| `native_edge` | Panel starts at the image boundary; mirrored input must fit better than clamped input |
| `native_cover`, `native_pan`, `native_update` | Same color reference verifies centered-cover coordinates, pan and cache replacement after a real image update |
| `native_mixed`, `mixed_shell` | Drawing native then shell glass with equal numeric sigma leaves shell output identical, including near the source boundary; mirror/clamp caches and texture state stay distinct |

Straight top/bottom segments in the native light/dark images also verify the diagonal inner highlight's four stops and the black stroke outside the body. These assertions avoid conflating color/line placement with continuous-corner rasterization. `metrics.json` records actual errors, source samples, binary hash and scope. These original 20 scenes remain in the full 31-scene run.

## Application framebuffer menu checks

The menu fixture paints twelve colored bars with egui **after** the wallpaper callback. `paint_captured` must copy those actual framebuffer pixels before drawing the menu itself. Independent Pillow references use captured background-only scenes, separately from the menu output; they do not reuse the renderer's Gaussian code. Body comparisons exclude the rim. Straight-edge rim and exterior shadow samples have their own checks.

| Additional output | Independent assertion |
| --- | --- |
| `menu_background`, `menu_background_update`, `menu_background_resize`, `menu_background_hidpi` | Actual application pixels before menu painting, for normal/updated/resized/2× references |
| `menu_light`, `menu_dark` | Captured-background Gaussian plus source face RGB/alpha; vertically flipped or static-wallpaper references must fit worse |
| `menu_update` | Frame 2 changes the color bars; a stale previous-frame capture must fit worse |
| `menu_resize` | Frame 2 changes viewport dimensions to 1000×500; capture allocation and mapping must follow the new framebuffer |
| `menu_hidpi` | 1600×800 output uses the Linux adapter's 16-physical-pixel blur; an incorrect 32-pixel reference must fit worse |
| `menu_half` | Whole card, rim and shadow equal a 50% blend between the untouched framebuffer and the full-opacity result |
| `menu_nested` | Child blur includes the already painted parent's face, rim and shadow; the uncovered parent remains unchanged |

The menu light face is RGB(.96,.96,.965), alpha .77; dark is RGB(.165,.165,.172), alpha .85, from `comum/src/ctxmenu.rs::paint_body`. Shadow reference masks are independently rasterized at 4× then blurred with Pillow: light sigma 6.5 DIP, offset +2 DIP, alpha .39; dark sigma 7.5 DIP, offset +4 DIP, alpha .29. These shadow dimensions scale with output DPI, as in `draw_shadow`. The separate `comum/src/vidro.rs::borda` reference checks dark edge, two corner-highlight strokes and ambient white rim in source order.

The original menu delegates backdrop blur to Windows `CreateHostBackdropBrush`; its exact kernel is not specified here. The tested **16 physical pixels** is the Linux backdrop adapter's explicit choice, not a claim of source kernel parity. It is distinct from the source-defined shadow sigmas and from Finder's native-frost pipeline. Capturing an owning application's already painted framebuffer is also distinct from desktop/window-compositor capture.

To preserve the older 20-scene evidence and compare it with the current binary on the same driver:

```sh
python3 rust-teste/linux/tests/glass_gpu/verify.py \
  --output rust-teste/linux/artifacts/glass-menu-validation \
  --existing-baseline rust-teste/linux/artifacts/glass-validation
```

The baseline option checks all original 20 images with the same strict bounds as the nine-scene shell option: whole-image MAE below .001/255, maximum difference at most 2/255, and fewer than .1% changed pixels. It records exact deltas rather than claiming bit-identical output when rounding differs.

The 31-scene menu run passed on isolated Xvfb `:1`, using frozen fixture SHA256 `49fc28a3d831a33fcca90e3aabdbb05c20240c6b4dcb0b8450d169d8faeaf19f`. Evidence is in `artifacts/glass-menu-validation/metrics.json`, 31 scene PNGs, independent reference PNGs and per-scene logs. Menu body MAE was .0426–.1660/255, while the deliberately wrong static-wallpaper reference gave 5.7206/255 and stale-capture reference 15.1708/255. At 2× the incorrect 32-physical-pixel blur gave 1.4349/255. Nested-child MAE was .0969/255 versus 21.7229/255 when the parent was omitted; the uncovered parent had zero difference. Half-opacity whole-card MAE was .2857/255. Source shadow errors were .2913–.2949/255, below wrong-offset errors of 1.6631–2.5243/255; straight-rim errors were .2509–.2818/255. All original 20 scenes were pixel-identical to the previous captures in this same-driver run.

## Menu region and kernel regression

The current full run adds four scenes, for 35 total. `menu_edges` and `menu_edges_hidpi` draw four menus at the framebuffer corners, with fractional positions and outside shadows. `menu_move` and `menu_move_hidpi` reuse the same blur textures while moving through six widely separated positions, including a partially offscreen position. The final image checks both the new menu's actual background and the vacated region. Each scene has an independent mirrored-Gaussian body reference at 1× or 2× density.

The optional `--menu-baseline DIR` compares all eleven original menu scenes against existing same-driver captures. `--roi-reference-binary PATH` renders the four new scenes with the same harness compiled against the full-frame Gaussian implementation, then compares every pixel. The reference must use the same viewport geometry as the candidate, so unrelated clipping fixes do not become kernel comparisons. Both executables are frozen and hashed before rendering. `--binary PATH` selects a specific candidate without replacing the shared build output.

Menu pixel comparisons are exact by default. `--menu-quantization 1` explicitly allows at most one 8-bit unit per channel when checking an equivalent kernel that combines adjacent taps through hardware bilinear interpolation. It does not relax the independent Gaussian, source-color, shadow, rim, capture-update or DPI assertions. Whole-image MAE, maximum error and changed-pixel counts are recorded even when this tolerance is selected. The old shell/native checks retain their separate regression bounds.

The ROI-only intermediate captures are in `artifacts/glass-roi-validation`: all original 31 scenes and the four new scenes were pixel-identical to the full-frame implementation. That run intentionally remains failed overall because the independent corner reference exposed an existing viewport clipping error in both implementations; matching a faulty baseline is insufficient.

The final 35-scene run passed on private Xvfb `:3`, including four additional full-frame-reference renders. Its frozen candidate is `b7b3ae8d37510f138c33825be1db7b1e6a2e354fb13ae404a89076978134f00f`; the reference is `78a02312aab099ce93a5218621431c432a31ddbf6d94453fd99923813525fd73`. The renderer source hash is `75dc61a4ae72e67c7cf7aa219e283ee83b8b9af9c82513680de05db3ab5d6866`. Source snapshots, unchanged-kernel and optimized fixtures, and all shader hashes are under `artifacts/glass-roi-fixture/`.

```sh
python3 tests/glass_gpu/verify.py \
  --binary artifacts/glass-roi-fixture/paired/wacos-glass-check \
  --output artifacts/glass-menu-final-validation \
  --existing-baseline artifacts/glass-menu-validation \
  --menu-baseline artifacts/glass-menu-validation \
  --roi-reference-binary artifacts/glass-roi-fixture/full-frame-viewport-fixed/wacos-glass-check \
  --menu-quantization 1
```

Run this recorded command from `rust-teste/linux`; rebuilding the regular harness also tests the current sources. `artifacts/glass-menu-final-validation/metrics.json` records every check. All original 20 shell/native scenes were pixel-identical. Of the eleven original menu scenes, only `menu_hidpi` differed: 20 of 1,280,000 pixels changed by 1/255, with whole-image MAE .000005208/255. Of the four new scenes compared with the full-frame kernel, only `menu_edges_hidpi` differed: 16 pixels by 1/255, MAE .000004167/255. The preceding strict-zero run and its failure remain in `artifacts/glass-menu-optimized-validation`; these sparse differences are not described as bit-identical.

Independent corner-body MAE was .059–.084/255 at 1× and .100–.174/255 at 2×. Moving-menu body MAE was .066/.113 at 1×/2×, and vacated areas matched the fresh background exactly. The source face/rim/shadow, updated capture, half opacity, nested-parent capture and physical-sigma checks also passed. The viewport correction preserves the full callback geometry outside the framebuffer and clips only fragments, so shadows crossing a screen boundary no longer compress the menu.

The same three-second immediate-window timing fixture measured single-menu median frame intervals of 262.44ms → 56.75ms → 32.58ms for full-frame, ROI-only and paired-tap kernels; two menus measured 579.37ms → 110.89ms → 57.84ms. The final speedups were 8.06× and 10.02× on llvmpipe. `artifacts/glass-menu-performance/README.md`, `summary.json` and per-stage raw logs preserve the method and limits: this is not a 60fps claim, other host workloads were uncontrolled, and the final single-menu process's cold first interval was still 413.87ms.

## Original-source mapping

The optical shader follows `shell/src/backdrop_rg.rs`: the 257-sample Snell lookup (index 1.5, slope 2.5), bezel and displacement limits, source saturation 1.8, ±10% chromatic offsets, deterministic 128 × 128 grain, tint adjustment, and the 5% white veil. The displacement map reproduces the original 32-physical-pixel size snapping, 8-bit channel encoding and bilinear interpolation. The renderer preserves full source resolution and uses a separable Gaussian kernel with radius ceil(3σ), caching results for repeated draws.

For shell glass, blur σ in image pixels is the original logical σ multiplied by `min(source_width/canvas_width, source_height/canvas_height)`. This is the inverse of the centered-cover scale; changing output DPI therefore does not double the blur's logical radius. Output density separately controls antialiasing and the physical displacement-map grid.

The shader composites `comum/src/vidro.rs` borders in source order: optional dark outside stroke, the two one-logical-pixel corner-highlight strokes, then the weak all-around white stroke. `GlassStyle.clear_border`, `border_strength`, and `specular` correspond to `clara`, `k`, and `spec`. Defaults match `liquid::rim0`. The original `spec_for` highlight applies only to untinted pieces.

Native frost instead follows `comum/src/tahoe.rs::frost`, `size` and `panel`, plus Finder's application overlay. Composition's source constant sigma 16 has no effect DPI multiplier, so it is treated as 16 physical pixels; this source-derived convention is separate from the scrolling-content renderer's sigma 12 DIP. The CPU reference uses independently mirrored input and Pillow's Gaussian approximation, saturation 1.65 with RGB luminance weights .213/.715/.072, clamps that stage, then applies these source-over layers:

- Face after `ucol` 8-bit rounding: dark RGB(45,45,47), alpha 189/255; light RGB(242,242,244), alpha 181/255; reduced transparency alpha 247/255.
- Finder overlay: black .10 in dark mode or white .18 in light mode.
- Panel sheen: white .03 dark or .10 light.
- Inner line: one DIP wide, inset .5, diagonal gradient at 0/.25/.75/1 with dark alpha .34/.08/.05/.22 or light .95/.45/.35/.80.
- Outer line: one DIP wide, outset .5, black alpha .40 dark or .08 light.

The native path has no shell Snell displacement, chromatic split, noise or shell rim. The tests deliberately vary those parameters to detect accidental reuse. Native clipping/corners and the Windows compositor's actual captured backdrop remain separate integration concerns.

## Recorded native-frost run

The 20-scene run passed on isolated Xvfb `:1` with fixture binary SHA256 `a82540e0eae56a1d1a1832c891694338dff673f837a56c4e0cc85257f6c8b5ff`. Evidence is in `artifacts/glass-validation/metrics.json`, PNGs and per-scene logs. Native source-color MAE was .0039–.1403/255; mirrored-edge MAE .0476 versus 3.6190 for the deliberately incorrect clamp reference; 2× physical-sigma MAE .1403 versus 2.3454 for the incorrect 32-physical-pixel blur. Inner/outer line errors were below .314/255. Shell-knob isolation and same-sigma native/shell cache isolation both had zero pixel difference.

Against the frozen earlier shell binary, clear background pixels were identical. Other original scenes changed at most 90 of 320,000 pixels (15 of 1,280,000 in the 2× scene), with maximum channel difference 2/255 and largest whole-image MAE .000162/255. These sparse differences are recorded, not called bit-identical. The standalone unit test and Clippy with warnings denied also passed.

Remaining comparison limits: Direct2D's Gaussian implementation, effect precision and rasterization can differ from this OpenGL kernel. Shell glass still uses a rounded-rectangle mask. Native frost uses the source's 43-point continuous-corner profile, but these straight-edge color checks do not establish matched Direct2D corner antialiasing. Transparent external-window backdrop capture is not provided by this renderer. A running original build and matched screenshots are still required before claiming complete 1:1 parity.
