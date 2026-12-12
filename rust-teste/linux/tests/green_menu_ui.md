# Native green-button layout menu

Run an already built candidate; the script never invokes Cargo:

```sh
python3 tests/green_menu_ui.py --binary artifacts/CANDIDATE/wacos-linux-preview
```

The script uses `finder_trash_restore.sandbox_command` (as used by
`traffic_lights_ui.py`) to create a private mount/PID namespace, HOME/XDG tree,
D-Bus and X11 socket directory. It starts its own 1920 × 1080 Xvfb and KWin
OpenGL compositor, verifies a real `_NET_WM_CM_S0` owner, and records the software
renderer. A temporary socket reserves `:0` before `-displayfd` allocation; every
input helper rejects `:0`. No host session bus or real HOME is exposed. This UI fixture removes the
shared helper’s D-Bus service directory before launch: portals and document
mount helpers cannot be automatically activated. The final session config and
its hash are retained; explicit KWin/application processes use this private bus.
Device commands are private failure stubs. Only the frozen executable, explicit icon
assets and fixture files enter the namespace. The test reaps its processes.

The fixture imports `DockObservation` for real XIDs, root-relative client
geometry, mapping, EWMH state, focus, workarea and frame-extents observations.
Before manipulating an XID it verifies the fixture application's PID. It uses
actual pointer coordinates acknowledged by the private X server, and sends
keys only after the intended owned client has native input focus. All screen
captures use Pillow X11 readback without F12 or synthetic repaint events.

Before starting the application, it records the bare desktop's actual workarea
properties and then creates a separate fixture-owned, managed 1920 × 24 X11
DOCK client at the top of the screen. This client has the Python fixture PID,
its own `GreenMenuFixturePanel` class, `WM_HINTS.input=false`, and a real
`_NET_WM_STRUT_PARTIAL` reserving the top 24 pixels across x=0..1919. The script
waits for KWin to manage/map that client and publish the real workarea
`[0,24,1920,1056]`; it does not write `_NET_WORKAREA` or any other root property.
Actual panel geometry, strut, focus and workarea publication observations are
retained. The panel is destroyed before its X11 connection closes. It stays
separate from the tested application's PID and window discovery.

## Source and acceptance

- Settings hover: `apps/ajustes/src/main.rs` green-button motion/timer handling;
  `comum/src/ampliacao.rs::verde/verde_tick`: 650 ms, leaving cancels, green
  button-down cancels. `WM_LBUTTONDOWN` at line 2993 calls `click`, whose
  `H::Light` branch at 2550 executes the button on **press**, before release.
  The held-green case requires actual native maximization before sending any
  mouseup. Moving that held press outside must neither drag the window nor
  activate a second time on release. A separate ordinary green press then
  restores the original acknowledged geometry. `hit_test_nc` at 2647 excludes
  the modern lights band (x=10..<76, y<40) and arrows band from caption dragging.
  Early observations retain start/end times; a read crossing
  the deadline is not mislabelled as proof of an early map. At least three full
  pre-deadline native reads are required. This is sampled evidence, not a claim
  to observe every possible instant.
- `shell/src/verde.rs::tiling` (70–230, 281–314): 264 × 218 body, two four-cell
  palettes, current Alt state, hover captions, immediate full-screen-row entry.
  The Linux native surface adds 24 pixels of shadow on each side, making its
  client 312 × 266 at the forced 1× scale. The script requires those exact sizes.
  At the first mapped observation, passive `XShapeGetRectangles(ShapeInput)`
  must return exactly `[24,24,264,218]`; it must not include the transparent
  shadow. The script also verifies the original Settings green button lies in
  that native shadow, then clicks it without activating Settings artificially:
  Settings must maximize, the menu must close, and a follow-up ordinary click
  must restore the original Settings rectangle.
- `full_screen_sub` (394–415): independently mapped three-row submenu. Tahoe
  `ctxmenu` gives 190 × 82 body / 238 × 130 native client here, with exactly
  `[24,24,190,82]` ShapeInput on its first mapped readback. Its first mapped
  observation must precede another 650 ms delay. Escape closes both child and
  parent. The script records actual latency; it does not claim zero latency.
  A second opening tests clicking the parent Left cell while the child owns
  focus: both menus must close, with the Settings rectangle unchanged. The next
  successful menu opening must still have that same rectangle, proving the
  coordinator has returned to an interactive state without a leaked placement.
  A separate opening sends Down/Return to choose the first full-screen entry:
  after the shared context-menu blink/action/fade, Settings must be truly
  maximized and focused, with both menus closed. Its visible rectangle must
  match the real workarea; a normal green press restores the previous geometry.
- Ordinary green clicks still maximize and restore the same Settings XID and
  acknowledged native geometry. The target is 800 × 600, above its 680 × 420
  minimum. The private workarea must be at least 1360 × 840 so left-half sizing
  is not silently clamped by these minimum dimensions. Before that precondition
  is asserted, `workarea_observations` saves the complete raw `_NET_WORKAREA` and
  `_NET_CURRENT_DESKTOP`, actual X root size, every mapped client's/frame's
  geometry and strut properties, and owned Root/Dock geometry. A missing or
  narrow actual WM workarea fails; the screen size is never substituted. Root
  is not resized or maximized to hide the initial state.
- To test independence from the target client bounds, the script opens the menu,
  moves only its owned Settings target to the right without activating it,
  proves the native popup stayed fixed and the planned click is now outside the
  target, then clicks Left. It reads `_NET_WORKAREA`, retained struts and actual
  target/frame geometry; expected visible geometry is exactly the left half of
  that workarea. This is a real backend action, not an expected screenshot.
- Explicit `liquid_glass=0`, `golden_gate=0`, `leopard=0` starts Sequoia. Its plain
  menu has the original ten rows plus two separators (190 × 248 body, 238 × 296
  client). Two Down keys and Enter select Center; the test reads back the actual
  centered visible rectangle after the shared menu blink/fade completes.

Alt validation uses the first hovered source icon: its normal left-half fill
contains an opaque `[0,99,224]` interior at body x=29..35, y=56..59; its Alt
upper-left-quarter fill leaves that same interior unfilled. The script waits
for two equal actual crops, saves normal/held/released images, requires changed
pixels in both the icon and its caption, and exact return to the normal image
in those same regions. It does **not** use a vague whole-image difference
threshold or claim Windows font/raster/material pixel parity. Captures require
stable geometry and focus across each read. Changing background or unstable
output fails rather than automatically widening a tolerance.

The application runs with `WACOS_LAYOUT_TRACE=1`. Each opening has a fresh UTC
microsecond boundary. Before accepting its screenshots, the fixture requires
`LAYOUT_BACKDROP` success with the real Settings WM ancestor included and its
own menu ancestor excluded, followed by successful `LAYOUT_MATERIAL` submission.
The main grid uses physical sigma 24; the plain/submenu path uses 16. Captured
and submitted source sizes must both include the 72-pixel blur margin on each
side of the actual native client. For the child submenu, the included ancestor
is the main menu and the excluded ancestor is the child itself. Error rows are
retained. These logs establish actual capture and GL submission, **not** GPU
completion, pixel parity, or rendered frame rate; a fallback screenshot alone
cannot satisfy the material check.

The outside-target case deliberately moves Settings to `[1080,120]` and the
fixture-owned desktop preview to `[0,24]`, without changing the menu's screen
position or input focus. Actual native client/frame geometry must prove the
entire sampled region (including the blur margin) lies over that desktop and
does not intersect Settings. For this case alone, every accepted fresh sample
must include the desktop's WM ancestor and omit the Settings ancestor. The
fixture records geometry before/after the capture. Ordinary main-menu captures
still require Settings, and child captures still require their parent menu.

Each **menu screenshot** also establishes its own later UTC boundary, after
the pointer/Alt input for that image. It waits for at least three complete,
distinct successful backdrop samples after that boundary, all for the actual
native origin/size and included/excluded ancestor identities. The latest
continuous sequence must have two trailing `stable_count` values at least 2,
increasing by one. This counter compares the complete captured RGBA bytes to
the previous sample; it is not a screenshot tolerance. The latest successful
material submission must identify the qualified sample (or a subsequent sample
in the same byte-identical sequence) through `backdrop_utc_us`. A later failed
backdrop/material, changed bytes or late upload from an older sequence cannot
reuse past readiness. Only then do the unchanged two-equal-PNG checks and
exact-zero Alt restoration comparison begin. There is no fixed settling sleep.
`capture_source_readiness` preserves the fresh samples, exact uploaded sample,
submission and UTC boundary for each image. Pure CPU gate checks run with:

```sh
python3 -m unittest discover -s tests -p test_green_menu_capture.py -v
```

## Artifacts and limits

Each run retains the frozen harness and imported helper SHA256 values, executable
SHA256, private launch command, KWin configuration/support information, GL
renderer, all delivered input timing and acknowledged pointer coordinates,
window geometry/protocol/focus observations, and native PNG captures with hashes.
`results.json` names completed checks and retains any failure; a failed run also
attempts an uncropped screenshot of the owned display. No recorded failure is
converted to a pass by this script.

The original failed run `run-20261209-045901-zn4di1mp` remains unchanged: its
actual X root was 1920 × 1080, `_NET_CURRENT_DESKTOP` was `[0]`, `_NET_WORKAREA`
was absent, and no mapped struts existed. That establishes a missing private-WM
workarea, not an undersized one. The real panel above supplies the missing
desktop client in later runs; missing workarea remains an error in the product.

`run-20261209-050551-a4jwlgvg` also remains unchanged. It passed ordinary
maximize/restore, 650 ms/dimensions/first-map ShapeInput, real shadow click-through,
early leave and held-menu cancellation, then failed reopening after a green
press moved Settings from `[180,120]` to `[99,45]`. That revealed the title-drag
origin defect. Its old expectation that releasing outside should prevent all
green activation was also contrary to the source's DOWN action; the revised
case above validates the source behavior rather than retaining that oracle.

The later `run-20261209-051813-41fjst5l` passed the corrected DOWN action and
drag protection, then retained an exact-zero Alt restoration failure. Comparing
its original before/released images gives 563 changed caption pixels (maximum
1 color code), six changed first-icon pixels (maximum 1), and 37 changed pixels
in the blank strip immediately below the caption (maximum 1). The restored
icons/captions were semantically correct; asynchronous capture of the underlying
Settings hover state had not yet settled. The new capture readiness gate waits
for that actual byte-identical source and matching upload. It does not change
these original results, reuse their frames, or relax the zero-difference oracle.

The corrected fixture has seven passing CPU readiness-gate checks. Its
[native run055031](../artifacts/green-menu-ui/run-20261209-055031-pstczahc/results.json)
passes all 14 checks on frozen binary `36bd6963dc0b…`, including the exact-zero
Alt return, separate native submenu, actual Left placement and Sequoia Center.
The earlier outside-target fixture failures remain intact: run054515 incorrectly
required the moved-away Settings ancestor; run054835 required complete desktop
coverage without first positioning the initially centered desktop preview.
The explicit fixture placement above satisfies the same real-geometry and
byte-identical capture requirements without broadening any pixel tolerance.

These checks do not establish complete 1:1 fidelity, all monitor/DPI arrangements,
every layout action, exact font/material parity, or hardware-desktop performance.
The 650 ms trigger is preserved, but initial main-menu appearance still includes
native preparation delay; the first captured glass backdrop can also arrive
after the initially visible flat fallback.
# Optional first-observed-content evidence

```sh
python3 tests/green_menu_ui.py --binary /absolute/path/to/frozen-preview --first-visible
```

This opt-in scope adds five observations to the existing fourteen checks; it
does not change their inputs, exact Alt-return pixel threshold or timing bounds.
It observes the first Tahoe opening, its warm reopening, the first fullscreen
child, another opening at the real Left placement, and the Sequoia opening after
restarting the fixture application. The position case adds only an opening and
Escape after the existing placement check. The original checks still run when
an additional first-frame comparison fails; the final result remains failed.

`green_menu_first_visible.py` arms an independent X11 connection before the
triggering pointer input. It takes a real pre-open composited-root image and
confirms that the menu is not mapped. It then records native identity, actual
geometry and Shape INPUT before/after each real regional `XGetImage`, retaining
owned raw bytes. It neither requests repaint nor grabs the server. Requested
sampling is 60 Hz, with actual read timestamps and intervals retained; this is
not a claim of native FPS or capture of every physical scanout. PNG encoding and
pixel analysis occur only after the observer thread is stopped and joined.

Each `first-visible/<opening>/results.json` binds all frames, the real pre-open
background and a stable reference from that same opening. The reference must
pass the existing fresh byte-stable background plus corresponding material
submission gate. Fixed interior material strips exclude corners, rim, icons,
dividers and hover regions. The grid's source divider rows are native y109 and
y194 (body y85/y170 plus the 24-pixel shadow); each divider and its adjacent
one-pixel antialias band are excluded by fixed coordinates, never image fitting.
A separate fixed caption region supplies actual ink
positions from the reference. Both material and ink in the **first sampled
non-background content frame** must match the reference exactly, maximum RGB
difference **0**. A later favorable image is never substituted. Only a complete
unchanged interior is treated as no observed menu content; unstable native
brackets, absent ink, missing material proof or an ambiguous reference remain
UNKNOWN and cannot pass.

Exact equality is deliberately narrower than general live-backdrop correctness:
it is meaningful when the opening retains the same caption/hover and underlying
scene. This observer currently records identity, geometry and input shape, but
not per-frame active-window/pointer state or the exact first-frame backdrop
pixels. Settings focus changes can recolor its selected sidebar row, and source
menu hover changes captions. A mismatch alone therefore does not establish a
flat-frame product defect; its cause must be checked against the actual images
and source state. No tolerance or later-frame substitution is used to conceal
such a mismatch. Hidden GPU completion also is not a native presentation fence;
the evidence remains the real composited screen samples.

For the light Tahoe grid, the recorded pre-open background also permits an
independent negative comparison against the old source-colored flat fallback:
`(245,245,246,242)` source-over the actual background. Its mathematical UNORM8
prediction first rounds the source's premultiplied RGB to `(233,233,233)` and
permits at most one code for classification only. The stable actual
material must differ by more than two codes in at least 32 sampled material
pixels before this distinction is accepted; an indistinguishable scene remains
UNKNOWN. That bound never relaxes the exact first-versus-reference comparison.
Plain/child cases establish exact material/text consistency with the proven live
reference, not independent reconstruction of Windows's backdrop kernel.

The CPU tests in `test_green_menu_first_visible.py` reject a synthetic flat first
frame even when later glass is correct, missing first-frame text, one-code real
frame changes, mismatched native/region evidence, and indistinguishable reference
images. They also exercise real ctypes buffer copying/destruction and the
thread's in-flight-read shutdown. These are fixture regressions, **not a native
render or timing measurement**.

The original 36bd negative run
[`run-063145`](../artifacts/green-menu-ui/run-20261209-063145-e498fito/results.json)
retains its fourteen legacy passes and five first-visible failures. The initial
mask mistakenly included the two divider strokes. The fixed source-coordinate
mask was applied only in a new
[`offline reanalysis`](../artifacts/green-first-visible-roi-reanalysis/offline-20261209-divider-mask/results.json),
which checks every reused PNG hash and preserves the first selected frame.
Its Tahoe cold/warm/position first material matches the independently calculated
flat fallback exactly (maximum difference 0), while the stable glass differs;
all three remain failed. Child and Sequoia remain content mismatches. No original
result or image was overwritten. The same offline analysis keeps f21's
[`run-064056`](../artifacts/green-menu-ui/run-20261209-064056-d5jaf_t3/results.json)
cold material/text comparison at exact 0, its warm first-frame geometry bracket
UNKNOWN, and its interrupted child observation UNKNOWN. The warm read spans
native geometry `[0,0,312,266]` to `[185,143,312,266]`; no subsequent stable frame
is substituted and this non-atomic bracket does not prove a visible position bug.

Reproduce the offline analysis into a fresh output directory:

```sh
python3 artifacts/green-first-visible-roi-reanalysis/reanalyze.py --project . \
  --run artifacts/green-menu-ui/run-20261209-063145-e498fito \
  --run artifacts/green-menu-ui/run-20261209-064056-d5jaf_t3 \
  --output /tmp/green-first-visible-reanalysis-new
```
