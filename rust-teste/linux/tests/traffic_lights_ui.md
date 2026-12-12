# Shared traffic-light hover

Original Rust behavior:

- Finder `apps/finder/src/pasta.rs:219–220` defines one hover region: `x >= 5`, `x < last_center.x + 15`, `abs(y - first_center.y) <= 10`. `main.rs:1593–1607` updates `hover_lights`; `desenho.rs:569,591` uses it for every light's active color and glyph.
- Settings `apps/ajustes/src/main.rs:2971–2975` uses `10 <= x < 84`, `y < 40`; `1505,1522` shares that state across all three lights. `2983–2988` clears it on native leave.

Linux uses these regions only for visual state. Individual Finder 16×16 and Settings 18×18 click rectangles, egui's existing small-target hit testing, glyph drawing, close/minimize/maximize actions, and Genie remain unchanged. This does not complete the other theme skins or the green-button window-placement menu.

CPU coverage in `src/traffic_lights.rs` feeds actual egui pointer events: source boundaries, inactive hover, `PointerGone`, disabled UI, no focus/viewport commands, and identical button click results with/without shared hover. The native fixture is separate:

```sh
python3 tests/traffic_lights_ui.py --binary target/debug/wacos-linux-preview
```

It copies/hashes the requested binary and the fixture, then reuses the filesystem/PID/D-Bus sandbox from `finder_trash_restore.py`. Only private fixture paths and read-only runtime/assets are mounted. A private Xvfb and KWin use ClickToFocus; display `:0` is refused. Four cases cover Finder and Settings in Light and Dark.

Before freezing the active plain reference, the fixture waits for all three fully covered interiors to contain their exact production fill colors. This is native paint readiness, not an extra fixed delay or an F12 repaint. It then moves into a gap without clicking, verifies glyph darkening in all three interiors, compares hovering a single button to hovering the gap, then raises an inactive subject without activating it.

Inactive Finder interiors must equal their existing opaque neutral fill. Settings uses black alpha `40/255` in Light or white alpha `45/255` in Dark (`color()` truncates the source `.16/.18` values); those circles retain the blue sidebar's hue. The inactive check requires the exterior 9–10px annulus to remain pixel-identical to the active reference, then checks every inner pixel against the measured local background's source-over channel envelope, with one code for RGBA8 input/final rounding. Every inner pixel must also lose its active fill color. On this controlled smooth background, glyph strokes fall outside the envelope; the measured ranges are retained. This is a local fill/no-glyph check, not a general backdrop reconstruction or D2D antialiasing-parity claim.

Inactive-gap interiors must still **exactly** equal active-gap interiors, while both `_NET_ACTIVE_WINDOW` and actual X input focus remain unchanged. Leaving the native window must exactly restore the previous inactive pixels. None of these equality/focus checks were relaxed.

Images are actual owned-display X11 readbacks cropped using before/after client geometry, with input/active focus read on both sides. They intentionally do not send F12: activating the subject to obtain a screenshot would invalidate the inactive-hover test. Logs, inputs, hashes, actual geometry, focus IDs, screenshots, and failures remain in the run directory. The fixture does not click any window button or measure animation FPS.

Candidate `41e1c3f638dc` passes all four cases in [run040711](../artifacts/traffic-lights-ui/run-20261209-040711-a2dj7i66/results.json), with fixture SHA `d9f1dcc0acef377e878952bc4e308935e9eb06b76375d3fb504a6e7132889c5e`. Every glyph equality, inactive composite and unchanged native-focus check passes. The light Finder and dark Settings inactive-gap images were also visually inspected.

The initial fixture's four failures remain in `artifacts/traffic-lights-ui/run-20261209-035437-qs9xwj8c`. Its Finder references were captured before their first paint (all three sampled interiors were black); its Settings assertion incorrectly required the translucent inactive fills to be achromatic. `fixture-analysis/` in that run records the input hashes, actual composite values, correction hash, and offline negative checks. Those failures are not rewritten as native passes.
