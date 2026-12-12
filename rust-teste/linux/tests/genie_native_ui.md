# Native Genie fixture

This fixture runs a real KWin **OpenGL compositor** on its own Xvfb with a private
D-Bus, temporary configuration/data and device-command stubs. It refuses `:0`.
`_NET_WM_CM_S0` selection ownership, the KWin `active` property and support report,
and a software OpenGL renderer must all pass before a product scene starts.
KWin's own minimize/restore effects are disabled by default; compositing remains enabled.
`--wm-effects` omits all plugin and animation-duration overrides, retaining the
private WM's installed defaults without reading or modifying the user's WM.

```sh
python3 tests/genie_native_ui.py --compositor-only
python3 tests/genie_native_ui.py --binary /absolute/frozen/preview --application finder
python3 tests/genie_native_ui.py --binary /absolute/frozen/preview --application settings
python3 tests/genie_native_ui.py --binary /absolute/frozen/preview --application finder --disabled
python3 tests/genie_native_ui.py --binary /absolute/frozen/preview --application settings --disabled
python3 tests/genie_native_ui.py --binary /absolute/frozen/preview --application finder --wm-effects
```

Dependencies: Xvfb, KWin X11, D-Bus, gdbus, glxinfo, xdotool, wmctrl, Python with
Pillow, NumPy, SciPy and Tkinter. System GSettings schemas are used read-only;
the fixture never loads the user's KWin configuration. The product executable
is copied and SHA256 recorded before launch. Failure directories are retained.

## Current single-window acceptance scope

- Click the **real yellow traffic light**, then observe both ICCCM `IconicState`
  and EWMH hidden state, while the original XID remains in the client list.
- The separate click canary is temporarily unmapped only for the independent
  pre-motion source screenshot, then remapped for the actual click-through test.
  It cannot become mistaken screenshot content in the reference.
- Sample the owned screen passively with XGetImage and record actual timestamps;
  F12 is used once before the transition solely to establish initial render
  readiness. Sampling frequency is not reported as rendering performance.
- Compare the actual screenshot of the native window with the Dock thumbnail,
  masking only its owner-app badge (source .40 tile × .78 inside, plus one
  boundary pixel; 16 px at this fixture's explicit 48 px tile). The matching region must improve over the
  pre-minimize Dock at the same location; a generic app icon is insufficient.
- For enabled animation, obtain at least two **distinct** screen shapes whose dominant
  silhouette has changing width and **nonlinear** edges. Translation, uniform
  scaling and an affine trapezoid are rejected by the independent detector.
  This predicate does not certify every original strip, kernel or source pixel.
- Record overlay map state, native focus and its X Shape input region. A real
  click through the visible overlay must reach a separate owned Tk canary.
- Observe the temporary zero opacity lease on the real source window and exact
  restoration of the original `_NET_WM_WINDOW_OPACITY` property (including an
  originally absent property), with no `_WACOS_GENIE_OPACITY_LEASE` left behind.
- Click the image-matched Dock thumbnail, without issuing a WM restore command.
  The same XID must become normal. Compare observed restore handoff and overlay
  cleanup with the original 600 ms handoff + 320 ms settle. Raw timings and
  sampling uncertainty are retained; the overlay must never own focus.
- `genio=0` still requires a real captured thumbnail and same-XID restoration,
  with no mapped animation overlay.

The full original goal additionally requires repeated/reversed/cancelled
operations, multiple windows and app grouping, movement of Dock targets, all
Dock orientations, DPI/monitor changes, preexisting opacity properties,
close/crash/capture failures, long-run GPU/native resource accounting, and real
external X11 windows. These are **not covered** by this first single-window
fixture. No Wayland or complete original parity claim follows from these tests.

## Environment evidence

`artifacts/genie-native-ui/run-20261209-001434-vj9it918/results.json` passed the
compositor-only gate: private display `:1`, selection owner `4194318`, KWin 5.27.2
active OpenGL/llvmpipe; all owned processes reaped. The previous
`run-20261209-001403-l0_1dcyk` failed before product launch because the empty data
path hid KWin's GSettings schemas. Its logs remain unchanged. The fixture now
supplies the system schema directory explicitly without exposing user data.

The Finder enabled run
[`run-20261209-003919-kycej9gq`](../artifacts/genie-native-ui/run-20261209-003919-kycej9gq/results.json)
passed all nine checks using binary `a6d1237f4e62d67c43d8668fd6e88847c70ca567177847d8ff98a9f28d914ce9`.
The real Finder XID `10485770` is retained from the yellow-button minimize
through Dock-thumbnail restore; temporary opacity and lease properties return
to their original absent state. The independent
[distinct-shape check](../artifacts/genie-native-ui/run-20261209-003919-kycej9gq/distinct-shape-check.json)
also verifies two different nonlinear silhouettes, rather than repeated samples
of one static curved image. This is evidence for that actual native-window
flow in private KWin/llvmpipe, not a claim of full original 1:1 fidelity or
production rendering frame rate.

The retained screen samples are available as short review videos:
[minimize](../artifacts/genie-native-ui/run-20261209-003919-kycej9gq/media/minimize.mp4)
and [restore](../artifacts/genie-native-ui/run-20261209-003919-kycej9gq/media/restore.mp4).
They contain exactly 59 and 54 input frames, preserving recorded sample intervals
with variable presentation timestamps rounded to one microsecond. No frames are
interpolated, duplicated, removed, redrawn or sped up. The original RGB PNGs
remain the quantitative evidence; these H.264 copies use normal lossy video
compression. [Encoding provenance](../artifacts/genie-native-ui/run-20261209-003919-kycej9gq/media/provenance.json)
records every PNG hash, original capture-completion time, verified output PTS,
codec command and video hash. Sampling intervals are about 21–62 ms and do not
measure the application's rendering FPS.

## Five-scope native evidence index

The [basic matrix](../artifacts/genie-native-ui/basic-matrix-a6d1237f4e62.json)
binds every original results JSON by SHA256. All five runs use the same frozen
`a6d1237f4e62d67c43d8668fd6e88847c70ca567177847d8ff98a9f28d914ce9`
executable and clean up every owned app, canary, WM and Xvfb process.

| Scope | Original result | Passive minimize + restore PNGs | Result |
|---|---|---:|---|
| Finder, Genie enabled | [003919-kycej9gq](../artifacts/genie-native-ui/run-20261209-003919-kycej9gq/results.json) | 59 + 54 | 9 checks pass |
| Settings, Genie enabled | [004023-94h09bc9](../artifacts/genie-native-ui/run-20261209-004023-94h09bc9/results.json) | 56 + 55 | 9 checks pass |
| Finder, Genie disabled | [004222-481u5ebv](../artifacts/genie-native-ui/run-20261209-004222-481u5ebv/results.json) | 41 + 30 | 5 checks pass |
| Settings, Genie disabled | [004327-p5dua_8j](../artifacts/genie-native-ui/run-20261209-004327-p5dua_8j/results.json) | 42 + 28 | 5 checks pass |
| Finder, installed KWin default effects | [004447-qj2m_o3j](../artifacts/genie-native-ui/run-20261209-004447-qj2m_o3j/results.json) | 56 + 54 | 9 checks pass |

Enabled runs showed 32-bit overlay windows, an empty input region, no overlay
activation, a real canary click during the mapped overlay, and exact opacity
property/lease cleanup. Native root geometry remained `(100,65,960,600)` for the
same XID. Observed overlay-to-Normal handoff / Normal-to-last-overlay durations
were **693/336 ms**, **766/320 ms**, and **702/328 ms** respectively. These include
presentation and polling uncertainty; they do not claim exact frame pacing.

The first two enabled runs were also checked **offline** against their saved
frames: each contains two different curved silhouettes (`distinct-shape-check.json`).
The final WM-default run applies that stronger distinct-shape check directly and
contains three. The enabled Finder/Settings thumbnail RGB RMSE was 21.92 / 22.46,
versus 139.44 / 128.59 at those positions before minimizing; the acceptance
threshold remained 26. These image comparisons establish the actual window
identity and appearance, not per-pixel identity with the Windows rasterizer.

The WM-default run saves `fixture-kwinrc` without `[Plugins]` overrides and has
no `kdeglobals` animation-duration override. Its support report lists `blur`,
`scissor`, `maximizeex` and other installed effects, with normal 300 ms animation
durations. The middle and restored images were inspected and show one transparent
funnel and normal handoff. **This installed default does not list `magiclamp` or
`squash`**; the run does not prove compatibility with every optional or third-party
minimize effect.

### Preserved failure and fixture corrections

The first candidate `576bbe67ea42ad210b4fee4c5dad041f193a1cf88d009c2c4a44a69762af27bf`
[failed native validation](../artifacts/genie-native-ui/run-20261209-003407-21hgngao/results.json).
Its overlay became `_NET_ACTIVE_WINDOW` at 0.4186 s and surrounded the actual
funnel with an opaque black rectangle. The real underlying click still passed
through, the same subject XID became Iconic, and the opacity lease was restored;
those successes did not turn the failed run into a pass. The original report,
56 frames and timing log remain unchanged.

The candidate fixes were a non-input WM hint for inactive tooltip windows before
mapping and an alpha-capable shared GL configuration. The second candidate passed
the same native flow. The fixture also corrected two independent reference issues
without increasing thresholds: the source `.40/.78` owner badge covers more than
the image's bottom third, and the separate overlaid canary must be absent from
the source screenshot. The original badge mask included blue owner-icon pixels;
the source-derived mask brought that old-image diagnostic RMSE from 35.75 to
23.78. Neither correction erases the original focus/opacity failure.
