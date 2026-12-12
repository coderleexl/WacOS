# Scroll-content Gaussian GPU validation

This standalone harness includes the product `src/scroll_glass.rs` and runs its
paired scene callbacks through eframe/Glow. Text, fine lines and colored rows
are ordinary egui shapes captured into the scene target. The test therefore
checks blurred **rendered content**, rather than a supplied wallpaper texture.

From `rust-teste/linux`, with Rust, Xvfb and Python Pillow installed:

```bash
cargo build --offline --locked --manifest-path tests/scroll_glass_gpu/Cargo.toml --target-dir target
python3 tests/scroll_glass_gpu/verify.py
```

Use `--output DIR` to preserve earlier evidence, and `--binary FILE` to verify a
specific executable. The paired-sampling implementation's 20-scene regression
is recorded in [its separate output](../../artifacts/scroll-glass-paired-validation/metrics.json).
The same finite Gaussian and its mirror boundaries are retained at 1x and 2x;
the source's 12-DIP sigma is not reduced to obtain the speedup.

The verifier starts and stops its own Xvfb, refuses display `:0`, uses temporary
XDG directories and a nonexistent user bus, and freezes a copy of the binary.
It does not access an existing desktop preview. Output, logs, reference images,
the frozen binary SHA256 and numerical assertions are recorded under
`artifacts/scroll-glass-validation/`. Screenshots come from the application's
native GPU framebuffer through eframe's Screenshot command.

The independent Python reference uses Pillow Gaussian blur and the original
`comum/src/tahoe.rs::scene_draw` composition order: sharp scene, blurred scene,
then background fade. Sigma is 12 logical points; the sharp scene appears in
the last 45% of the band, blur opacity is `.30 → .85 → 0` with the middle stop
at `.6`, and fade opacity is `1 → .85 → 0` with the middle stop at `.5`.
Settings content uses a 62-point top band and fade alpha `.9`.

The scenes verify:

- Band-zero identity, exact clear central/bottom content, no rendering outside
  the scene area, and an ordinary foreground shape after the scene callbacks.
- Gaussian loss of fine-line contrast and agreement with independent pixel
  composition for the normal and no-fade variants.
- Content scrolling changes the blurred band and matches the newly rendered
  source. A frozen wallpaper blur cannot pass this check.
- Changing only the high-frequency parent background preserves scene content
  after subtracting the original masks' known parent contribution. Raw band
  pixels are expected to change because the correct effect is translucent.
- 1× and 2× density, window resize, rounded clipping, two independent scene
  slots, and rapid programmatic scrolling/resize/DPI changes followed by an
  exact return to the initial image.
- Source text/color stripes at the full scene's top boundary distinguish the
  original HARD input mirroring from an incorrect clamp-to-edge implementation.
- An invalid scene slot reports its expected error while leaving the native
  parent image and later ordinary egui drawing intact; destruction is called
  twice to exercise the explicit idempotent resource cleanup path.

The original effect is top-only. Bottom pixels are checked for sharp identity;
the test does not invent a bottom fade or assert native input semantics. Pillow
and GPU kernels have a small tolerance for independent Gaussian approximation
and rasterization rounding. The Direct2D source also uses its default BALANCED
optimization, which may use backend-specific approximations. These tests
validate the optical pipeline and its state handling, not complete screenshot
parity with a running Direct2D build.
