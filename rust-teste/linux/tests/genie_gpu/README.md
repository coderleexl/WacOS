# Genie GPU validation

This standalone fixture includes the production `genie.rs`, `genie_gl.rs` and
shaders. It renders a known top-left premultiplied RGBA8 image containing rounded
transparent corners, a semitransparent central region and high-frequency rows
and columns. No screenshots or pixels from the user's desktop are read.

The Python oracle independently evaluates the original Rust source's 20-knot
Hermite transforms, width-only levels, per-strip row averages, clip overlap,
projective texture lookup and source-over draw order. Product `sample()` output
is never supplied as expected geometry. Source images in the artifacts are the
fixture's input, not renderer outputs. Negative controls omit LOD/row averages or
apply global opacity separately to strips, so a visually plausible shortcut
cannot pass merely because it creates a PNG.

Coverage includes minimize/restore endpoints and intermediate times, an upward
target, 1x/2x density, retained-snapshot restore, invalid preparation, clear and
double destroy. A normal egui marker drawn after the callback verifies that the
native parent framebuffer is restored. Scene metadata, binary/source hashes,
logs, references, negative controls and pixel metrics are saved.

```bash
cargo build --offline --manifest-path tests/genie_gpu/Cargo.toml --target-dir target
cargo test --offline --manifest-path tests/genie_gpu/Cargo.toml --target-dir target
cargo clippy --offline --manifest-path tests/genie_gpu/Cargo.toml --target-dir target --all-targets -- -D warnings
python3 tests/genie_gpu/verify.py
```

Run commands from `rust-teste/linux`. Do not run GPU validation concurrently with
other render timings. The runner creates and terminates its own Xvfb, copies the
binary before execution, removes `WAYLAND_DISPLAY`, isolates XDG directories and
refuses display `:0`. It does not launch or manipulate the live preview.

`--scenes min_start min_mid` runs a smaller scope. `--reuse-existing` performs
only offline analysis and writes `metrics-reanalysis.json`; the initial strict
report remains intact. Initial interior acceptance is at most one 8-bit code;
failures must be investigated before changing any limit. Exact background and
state restoration checks have no tolerance.

This tests the Linux GPU implementation of the source geometry and composition.
DirectComposition's proprietary SOFT-edge rasterizer is not available here;
matching its per-edge antialias pixels, or compositor scheduling, is not claimed.
The original also does not specify linear-filter fractional precision or its
implicit intermediate surface/rounding. Its BGRA8 premultiplied **input** format
does not establish one RGBA8 half-up quantization after each visual. The
independent oracle explicitly chooses float64 inverse/linear sampling and one
such destination quantization per draw. The unchanged one-code interior gate
tests that documented Linux numerical model; a failure is retained for
investigation, but is not by itself proof of a Windows pixel mismatch. Conversely,
passing it would not establish DirectComposition's exact interior bytes.
Native window minimize/restore and Dock lifecycle require the separate product
integration harness. No GPU results are claimed until actual runs are recorded.

## First recorded run (strict pixel gate remains failed)

`artifacts/genie-gpu-validation/metrics.json` records 19 actual GPU scenes,
binary SHA256 `8ca491ccff669b66d2bbe43505c56ba71477a7e17eb3cf9926137b37bdf44821`.
The standalone 29 CPU tests and strict Clippy passed. All scenes rendered without
GL errors and double destruction completed. Of 84 checks, 72 passed; twelve
interior pixel comparisons exceed the original one-code gate (maximum two or
three 8-bit codes). **This is not an overall pixel-validation pass.**

Outside/background/error cleanup are exactly unchanged. The retained snapshot's
restore endpoint is byte-identical to a freshly prepared restore endpoint.
Native framebuffer markers, 1x/2x dimensions and all three negative-control
feature discriminations passed. The offline `metrics-reanalysis.json` adds a
fourth negative control removing the extra source row: it produces localized
seam differences up to 39 codes, clearly beyond the correct reference residual.
This boundary-specific check includes boundary pixels (the interior gate does
not), and brings the total to 73/85 passed with the same twelve strict failures.

`artifacts/genie-gpu-diagnostic/comparison.json` independently compares the CPU
reference against diagnostic product plan/texture exports: every texture byte,
clip, sampled matrix coefficient and effective strip opacity matches in the
three inspected scenes. Its raw global-opacity delta at mid animation is an
original Hermite overshoot above one; both renderers clamp the effective value.
These diagnostic product exports are not read by `verify.py` as expected data.

`artifacts/genie-gpu-probe/captures` and `draw-differences.json` use an artifact
copy of the renderer with per-draw FBO readback to localize accumulated UNORM
rounding. At mid-frame pixel `(408,260)`, the opaque source interpolation predicts
182.723 in ideal arithmetic; rounding the horizontal interpolation weight to
1/256 predicts 182.422 and the observed byte 182. Explicit sampler/blend
quantization explains most residuals but a few two-code residuals remain under
that preliminary model. Those hypotheses are diagnostic, not accepted bounds.

An independent review of per-draw readbacks (`two-stage-lerp-blend-probe.json`)
confirms that the Mesa fixture rounds the two bilinear axes in succession for
the inspected samples. Applying that model plus float32 inverse coordinates
reduces the stable-area mean error to 0.0065 codes at mid animation and 0.0054
for the upward case; five and two pixels respectively still differ by two codes.
These results are in `f32-inverse-comparison.json`. The original float oracle,
one-code gate and strict failure status remain unchanged.

The artifact-only `genie-fragcoord-prototype` replaces an interpolated screen
coordinate with `gl_FragCoord`. It changes very few pixels and does not remove
the remaining residuals. It has **not** been applied to the production shader.
The initial strict reports and all source/binary hashes remain available.

## Exact completed-group cache regression

The production renderer now retains only a successfully completed **private
premultiplied group**, keyed by exact elapsed time clamped to 0..580 ms and the
physical target size. `prepare`, `set_plan`, `clear` and target reconstruction
invalidate it. The parent framebuffer is never cached. A hit establishes the
composite GL state again and applies the current parent, clip and pixel density
with global opacity once. Shader/math/LOD/order are unchanged.

`cache_harness.rs` exercises 21 real GL cases: repeated time 0 and a moving sample;
restore 580 followed by 615/736/855/983/1095; changed parent/background; changed
clip/PPP; resize out and back; changed pixels, reverse/retarget; clear, failed
prepare, recovery and invalid replacement plan. Before failed prepare, it
explicitly prepares and paints a valid endpoint to populate the cache. It poisons
viewport/scissor, depth/stencil/cull, blend, color mask, texture unit, program,
VAO and framebuffer state before calls. A separate renderer forced to rerasterize
provides fresh output; all RGBA bytes must match exactly. `PRIMITIVES_GENERATED`
must report exactly one triangle on a hit, more than one on a miss, and zero on
an expected error. Error output must be the unchanged parent background. This
checks actual reuse as well as visual equality, without production debug counters.

The [recorded cache run](../../artifacts/genie-group-cache/run-20261209-cache-validation/metrics.json)
passes all 21 cases, the unchanged full 19-scene baseline comparison, and the
endpoint benchmark image comparison, all at maximum RGBA difference **0**.
The compared baseline renderer SHA256 is
`58dd53f26545ef43e179244e83cd1f8205c44d9bc7e0ebd257a956f66e725b26`;
the GPU-tested cache renderer is
`9658659b9776ecd095a017ef286bd795a9351496f663350c15da11c24de66efd`.
The application's edition-2021 formatter subsequently changes only the import
ordering; that later application source hash is recorded by its own manifest.
The frozen GPU binaries/source hashes remain in
[`artifacts/genie-group-cache/frozen/manifest.json`](../../artifacts/genie-group-cache/frozen/manifest.json).

The [continuity comparison](../../artifacts/genie-group-cache/run-20261209-cache-validation/strict-oracle-continuity.json)
also verifies that these baseline images equal the previous independent-oracle
images in every RGBA byte. The original **twelve strict source-pixel failures
remain**, rather than being reclassified by the cache's baseline-equivalence pass.

A separate endpoint-only microbenchmark retains a 960×600 snapshot on a 964×728
canvas and measures elapsed 580/615/736/855/983/1095 repeatedly (180 samples after
warmup). `glFinish` brackets `paint`; parent clear, screenshot I/O, WM, swap and
presentation are excluded. Under isolated Xvfb **llvmpipe software GL**, median
completed wall time is 39.205 → 1.572 ms, p95 46.440 → 2.236 ms. First paint is
51.293 / 51.308 ms. This demonstrates eliminated repeated endpoint rasterization,
not a faster first draw, native animation FPS, or a hardware-desktop measurement.
See [the artifact report](../../artifacts/genie-group-cache/README.md) for raw data.

Reproduce from `rust-teste/linux`, with an otherwise idle private GPU slot:

```sh
$HOME/.cargo/bin/cargo build --offline --manifest-path tests/genie_gpu/Cargo.toml --target-dir target --bins
python3 tests/genie_gpu/cache_verify.py \
  --scene-binary artifacts/genie-group-cache/frozen/wacos-genie-check \
  --cache-binary artifacts/genie-group-cache/frozen/wacos-genie-cache-check \
  --baseline-binary artifacts/genie-instancing-prototype/frozen/baseline/wacos-genie-instance-check \
  --baseline-bench artifacts/genie-group-cache/frozen/settle-baseline \
  --cached-bench artifacts/genie-group-cache/frozen/settle-cached \
  --output artifacts/genie-group-cache/new-run-directory
```

The displayed command uses the frozen, hash-recorded executables. To test a new
build, explicitly pass its `target/debug` scene/cache binaries instead. The runner
creates owned Xvfb/private D-Bus/temporary XDG state, records exact binary and
renderer provenance, rejects the live display and reaps its own server. It does
not replace the live preview or alter the existing strict oracle/thresholds.
