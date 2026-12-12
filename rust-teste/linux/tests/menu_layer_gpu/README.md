# Menu group-opacity GPU regression

This standalone fixture imports the production `MenuLayer` and `GlassRenderer`.
It draws the real captured-parent menu card at opacity one, followed by ordinary
egui text glyphs, a blue selected row, overlapping translucent icons, separator
and disabled text. The layer's full-canvas end callback fades that entire result
once. It also renders the old per-item opacity path as a negative control.

From `rust-teste/linux`:

```sh
cargo build --locked --offline --manifest-path tests/menu_layer_gpu/Cargo.toml --target-dir target
python3 tests/menu_layer_gpu/verify.py
```

Coordinate with other GPU/performance runs before starting the verifier. It
owns a private Xvfb, refuses `:0`, uses temporary XDG directories and nonexistent
session/system bus addresses, and freezes/hash-records the executable. It never
opens or changes the user's preview. Captures use eframe's native framebuffer
Screenshot command. Logs, PNGs, source/binary hashes and `metrics.json` are saved
under `artifacts/menu-layer-validation/`; `--output` preserves a separate run.

The independent pixel reference is the **unrounded** identity
`half = .5 * full + .5 * background`. RGBA8 blending quantizes the half source
RGB and the blend factor separately. Including the final rounding and half the
full-reference rounding gives a bound of1.75 bytes; the error has half-byte
steps, so the realizable maximum is1.5. The verifier therefore evaluates the
exact integer relation `abs(2*half-full-background) <= 3`. Glyph/highlight/icon
interiors and opaque group versus direct output retain a1-byte bound; zero
opacity and parent/framebuffer restoration must match exactly. The old per-item
path must fail the same group identity by a substantial margin.

The 34 scenes cover 1×/2× density, actual native resize, partly offscreen cards,
changed parent content, moving/reusing the same texture, and two disjoint menus
using the same layer sequentially. An overlapping child also must match a fresh
render whose parent is the previously captured, already composited root menu;
a separate image-upload identity check guards that reference path. Invalid dimensions, nested begin, invalid end
and cancellation must preserve the parent and subsequent ordinary egui meshes;
cancel followed by an empty new layer must not expose old red pixels. Every
process destroys both renderers twice and checks for GL errors. The fixture uses
no mocked GL context. `--reuse-existing` analyzes already captured PNGs, records
the original binary/source hashes and writes a separate `metrics-quantized.json`;
it neither renders again nor replaces the original `metrics.json` result.
`--analyze-only` prints the offline pixel analysis without creating a new report.

The first [34-scene result](../../artifacts/menu-layer-validation/metrics.json)
retains its stricter1-byte **failure**: one edge pixel and four changed-background
pixels differed by1.5 bytes from the exact half reference. The
[separate bounded analysis](../../artifacts/menu-layer-validation/metrics-quantized.json)
passes on those same captures. This adjustment follows an actual FBO probe and
a uniform float32/UNORM8 model, rather than an arbitrary increase: the
[quantization report](../../artifacts/menu-layer-probe/quantization-analysis.json)
matches all30 distinct probe samples/90 RGB channels exactly and exhausts
8,421,376 legal premultiplied channel/alpha/background combinations. The old
per-item path differs by up to72 bytes, while zero/state/texture-reuse/overlap
checks remain exactly equal.

To reproduce the short diagnostic separately:

```sh
python3 tests/menu_layer_gpu/verify.py --probe --output artifacts/menu-layer-probe
python3 artifacts/menu-layer-probe/analyze_quantization.py
```

The optional probe reads actual parent/layer/output RGBA at the five boundary
points in only four private GPU scenes; it does not alter production code or
report itself as a complete validation run. Its readbacks are diagnostic and
must not be used as a rendering-performance benchmark.

These are compositing/lifecycle checks. They do not change native motion
acceptance thresholds or claim precise 50/50/160ms timing, rendering throughput,
complete Finder fidelity, or equality to Windows' undocumented backdrop kernel.
