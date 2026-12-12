# WacOS Linux Rust port

Linux port of the maintained `rust-teste/` implementation, starting with Tahoe.
The current build runs as a normal preview window. It is a working portion of
the port, **not yet a complete 1:1 WacOS desktop**. The full scope and remaining
differences are tracked in [FIDELITY.md](FIDELITY.md).

## Build and run

Requires Rust 1.88+, a C linker, pkg-config, GIO development headers, and Linux
X11/Wayland/OpenGL libraries. On the development host: Rust 1.96.0, GIO 2.84.4,
Deepin/KWin/X11. The independent Cargo workspace leaves the Windows build alone.

```sh
cd rust-teste/linux
cargo build --locked
cargo run --locked -- --appearance dark
cargo run --locked -- --scene controls --appearance dark
cargo run --locked -- --scene apps --appearance light
cargo run --locked -- --settings
cargo run --locked -- --settings-page dock
cargo run --locked -- --finder /path/to/folder
cargo run --locked -- --fullscreen
cargo run --locked -- --list-apps
```

Keep one development preview open (reuses the existing window):

```sh
python3 scripts/preview.py
# After rebuilding, replace that one preview without an exit timer:
python3 scripts/preview.py --restart
```

Run from a graphical session. SSH needs the session's DISPLAY, XAUTHORITY and
D-Bus environment. `--screenshot PATH` saves the application's own content after
two seconds and exits. Normal runs have no automatic exit. `--capture-dir DIR`
enables F12 screenshots without closing the window. `--quit-after-ms N` bounds a smoke run.
F12 captures the focused native window: desktop images use `capture-NNN.png`,
Settings uses `settings-NNN.png`, and each Finder window uses
`finder-WINDOW_ID-NNN.png`.
`--animate-background` moves the supplied wallpaper to inspect optical sampling;
it is a diagnostic, not a port of the original moving wallpapers.
`--live-backdrop` opts into experimental X11 Composite window sampling; it
excludes the preview's own window hierarchy and maps physical desktop coordinates
to the client area. It is capped at 15 samples/s and does not reproduce compositor
shadows or provide native Wayland capture. See [capture validation](tests/backdrop_x11/README.md).

Ctrl+Space opens Spotlight; Ctrl+1 opens Applications; Ctrl+M toggles Dock
magnification; Ctrl+Q exits. Escape clears the query, returns Applications to
Spotlight, then closes. Clicking the desktop closes a panel. The menu bar's
Display menu includes reduced motion and appearance.
Open the built-in Settings from the WacOS menu, Applications or its Dock icon.
It is a separate native window; its red traffic light and Ctrl+W/Ctrl+Q close
only Settings. `--settings-page` accepts `aparencia`, `dock`,
`personalizar_dock`, `central` and `transparencia`.
On X11, hover over Settings' green window button for 650 ms to request its layout
menu. Leaving or pressing the button cancels the hover wait. An ordinary press
or title-bar double click maximizes/restores Settings with a 240 ms snapshot
transition on composited X11. Reduce Motion uses the native operation directly.
The layout menu is a separate native window
and can extend beyond Settings' client bounds. Its [scoped native checks pass](FIDELITY.md#settings-green-button-layout-menu-scoped-native-acceptance);
first-display latency and full visual/motion parity remain incomplete.
The Dock's Finder, Downloads and Trash open the built-in Finder. `--finder`
accepts a local path or GIO URI; unavailable URI services report an error.
Finder supports separate native windows and tabs. Closing its last tab or window
leaves the desktop preview running.

## Implemented portion

- Real OpenGL Gaussian blur, source saturation, Snell refraction, RGB dispersion,
  deterministic grain, source tint and rim lighting. Original material parameters
  differ between Dock, Spotlight and Control Center; this is not a flat opacity
  approximation. Currently the default backdrop is the repository wallpaper.
- Original panel and Control Center timing, reversible transitions, Dock bounce
  and magnification math. Tahoe Applications has a seven-column **scrolling**
  grid, categories, keyboard navigation, and a distinct search-result layout.
- Original Tahoe icon assets for corresponding applications and original SVG
  symbols in Control Center; light/dark backgrounds; CJK font fallback.
  `WACOS_FONT=/path/to/font.ttf` can select an installed primary font.
- Applications supports long-press editing, icon wobble, drag reordering,
  hide/restore and grid/list switching. IDs and ordering persist; hiding does not
  uninstall an application. Search can still find hidden applications.
- GIO application discovery/search/native launch; pin/unpin and reorder in Dock;
  real X11 running-window indicators, existing-window activation and explicit
  minimize actions. Finder, Downloads and Trash open their actual locations in
  the built-in Finder; an explicitly pinned external file manager remains its
  own application.
- Background reads of actual Wi-Fi, Bluetooth and audio state; explicit Wi-Fi
  and Bluetooth power toggles and volume-slider actions. Unavailable capabilities
  are shown as such, and Bluetooth power is read back after a request.
- Control Center expands Wi-Fi, Bluetooth, Focus, Display and Sound using the
  original source rectangle, spring and content fade. Device lists come from
  Linux; explicit clicks can activate an existing Wi-Fi profile, connect or
  disconnect a paired Bluetooth device, or select a default audio output.
  Unknown network credentials and unpaired devices require system settings.
- Control Center editing uses the original four-column packing and 28-item
  gallery: search/categories, click to add/remove, drag to reorder/insert, eight
  empty slots and Done. Layout IDs persist, including a deliberately empty
  layout; Esc leaves a detail or editor before closing the panel. Catalog
  presence does not imply that every control has a Linux action backend.
- Control Center media reads MPRIS title, artists, playback, local artwork and
  button capabilities through GIO D-Bus. Previous/play-pause/next buttons control
  the selected real player only when clicked; missing/unsupported controls are
  disabled. Discovery does not launch players or download remote artwork.
- Display brightness reads actual Linux backlight values. Its slider shares the
  source volume-slider geometry and pressed lens; dragging changes only a draft,
  and release submits one action then reads the state again. Missing hardware,
  multiple unselected backlights and denied actions are reported without fake
  levels. Failed actions display a readable message and restore observed values.
- Atomic application-specific settings in
  `$XDG_CONFIG_HOME/wacos-linux-preview/state.json`, falling back to
  `~/.config/wacos-linux-preview/state.json`. Corrupt settings disable writes
  rather than overwriting the file.
- Built-in Settings has the source sidebar/search/navigation and five page
  models: Appearance, Desktop & Dock, Customize Dock, Control Center, and
  Transparency & Effects. Tahoe is the current visual implementation target.
  Light/Dark/Auto, accent, glass style/tint/refraction, reduced transparency,
  Dock geometry/items/position/hiding, and selected menubar/time options affect
  the preview. Unsupported rows are disabled with a reason; theme/icon-style
  switching and OS-wide desktop effects are not advertised as implemented.
  Legacy preview settings migrate without losing pins or deliberately empty
  layouts; atomic saves preserve unrelated changes found on disk and unknown
  fields. Sliders update live and throttle disk writes to 120 ms while held.
- Settings' green-button menu implements the source Tahoe/Golden grid, Alt
  palettes, three-item full-screen submenu and non-Liquid plain-menu branch.
  The grid appears/disappears immediately; plain menus use the shared 50 ms
  off / 50 ms on selection blink and 160 ms fade. All 18 source placement IDs
  have a real X11 backend, including multi-window layouts, native constraints,
  geometry readback and target activation. Normal Finder/Settings windows
  sharing the process remain eligible; Root, Dock and helper roles are excluded.
  [Backend validation](tests/window_layout_x11/README.md) and the separate
  [14-check menu UI flow plus five first-visible observations](artifacts/green-menu-ui/run-20261209-080657-7zgrq6v9/results.json)
  pass within their recorded scope. Normal opening waits for hidden glass and
  foreground drawing before mapping, without consuming the submenu animation.
- Tahoe/Golden Settings render scrolling rows and sidebar/account content into
  separate transparent GPU targets, then apply the source's 12-DIP Gaussian blur
  and top-edge fades. Toolbar/search/buttons, scrollbar and popups remain sharp;
  rows hidden under the toolbar cannot receive a new click. This samples the
  actual current UI content and is separate from desktop-background glass.
- Built-in Finder has Tahoe toolbar/sidebar geometry, icon/list/column/gallery
  views, multiple native windows and tabs, navigation history, typed paths,
  sorting, multi-selection and bounded recursive filename search. Directory
  metadata loads asynchronously without reading file contents; GIO directory
  monitoring refreshes external changes after the source's 150 ms delay while
  preserving selection and the visible snapshot.
- Finder and Tahoe Settings floating sidebars use the source native frost
  pipeline: 16-physical-pixel blur, saturation 1.65, quantized gray face, panel tint, reflection and
  continuous-corner rim. Reduced transparency raises face alpha to .97;
  Settings keeps its own source panel geometry. Finder's List header shares the
  tinted content color.
  This is distinct from the Shell's refractive glass. This round's validation
  uses repository wallpaper; the optional live-backdrop provider is unchanged.
- Go to Folder starts with an empty field and loads up to six non-hidden
  directory suggestions in a cancellable worker. Arrow keys select, Tab completes
  a path, and Enter/click validates the target before leaving the sheet. A file
  path opens its parent and reveals/selects that file; invalid paths retain the
  input. Linux `~`, `$NAME`/`${NAME}`, relative paths and file URIs are supported
  without running a shell. The fixed five-row panel scrolls to show candidate six.
- New Folder immediately creates an unused name (`新建文件夹`, `新建文件夹 2`, …)
  with exclusive mkdir, then selects/reveals it and starts inline rename. Escape
  cancels the rename while preserving the created directory. Dotted directory
  names are fully selected; regular files initially select only the basename.
- Item and background context menus apply the source selection rules, preserve
  multi-selection, and resolve ancestor/child column clicks to that directory.
  Open, new tab, rename, Quick Look, copy/path-copy/Trash and background folder
  creation/paste/sorting/hidden/terminal actions use actual existing backends.
  Unported source actions stay disabled with a reason. Custom menu drawing now
  follows source label-measured widths, row/separator spacing, icon column,
  rounded highlights, keyboard navigation and delayed submenus. Selection draws
  explicit off/on phases with a 50 ms hold each before dispatch, then starts a
  160 ms fade while the app accepts input; a slow frame cannot skip either phase.
  Pointer input during that blink preserves the chosen action. Each menu level
  fades as one composed layer, including its text, highlight and shadow.
- Finder menu glass captures the actual application framebuffer on the GPU, including
  UI beneath nested menus, and paints the source face, directional border and
  light/dark Gaussian shadow. The Windows HostBackdropBrush blur kernel is not
  exposed by the source; Linux uses an explicit 16-physical-pixel Gaussian
  adapter. Source SVG/vector icon fallbacks do not establish Segoe glyph parity,
  and these Finder context menus currently stay inside their application viewport.
  Settings' green-button menus instead use independent native windows and
  regional X11 Composite sampling of the actual underlying windows. They include
  Settings/Root and, for the submenu, the parent menu; only the relevant menu
  hierarchies are excluded. Their shadow padding is excluded from native input
  before the first map, and fading menus become click-through.
  Captured blur computes only the required pixels and convolution margin, using
  paired linear samples of the same kernel at full resolution. Edge clipping
  preserves card geometry. [GPU comparisons](tests/glass_gpu/README.md) and
  [isolated timing results](artifacts/glass-menu-performance/README.md) record
  the visual precision and performance limits.
  The [whole-menu opacity fixture](tests/menu_layer_gpu/README.md) separately
  checks overlapping content and restored framebuffer state. Finder/Settings
  scroll blur also retains its original kernel with paired sampling; the
  [Finder-sized comparison](artifacts/finder-scroll-prototypes/README.md) and
  [20-scene regression](artifacts/scroll-glass-paired-validation/metrics.json)
  record that optimization's scope.
- Finder pairs clicks by file identity, tab, location, time and position, so
  rapid selection of different items does not accidentally open a file.
  A real Ctrl-double-click opens a directory in a new tab; Shift-double-click
  extends selection. Repeated layout passes cannot replay an activation.
- Finder native windows now repaint independently using deferred egui viewports.
  Directory watchers wake their owning window; root appearance changes wake all
  open Finders, and clipboard responses wake the requesting window. This keeps
  the existing framework and drawing code. The isolated `--lifecycle` check
  observes two windows without sending input or F12 while awaiting updates.
  Cold appearance changes remain slow; independent repainting alone does not
  establish smooth animation or complete original-app fidelity.
- Settings keeps its native creation geometry separate from observed window
  movement and size. This avoids feeding asynchronous X11 positions back into
  repeated move commands. User resizing still updates saved dimensions, and
  reopening uses the last observed position and client size.
- Ctrl+Z undoes successful renames and moves to Trash without replacing existing
  files, retaining up to 30 history entries per window, shared across its tabs.
  Each Trash batch is one entry; Undo finds the latest available deleted version
  at each original path, matching the source. An attempted undo consumes its
  entry after the worker accepts it, including collision failure. Single-item
  restoration selects that item in its original folder; a batch preserves the
  current selection. Text editors keep their own Ctrl+Z. This does not add
  general undo/redo for copy, move or new-folder actions.
- Finder keyboard selection uses each key event's Shift/Ctrl state, including
  fast press/release pairs arriving in one frame. Finder and Tahoe Settings
  share the original group hover regions for their three window buttons: moving
  into a gap displays all three symbols, including on an inactive window.
- Explicit Finder actions create folders, rename inline, copy regular files,
  move without overwrite or cross-filesystem fallback, and use GIO Trash with
  real errors. Copy/cut publishes URI text to the system clipboard; paste requires
  that text to match the shared Finder file selection; the copy/cut operation
  type remains internal. Native file MIME interoperability is still missing.
  Regular-file copy publishes a completed local temporary file
  atomically; directory copy is unsupported. Space opens local image/text Quick
  Look, with image zoom/pan, text scrolling and the source opening/closing
  curves. These are partial Finder capabilities, not complete application parity.
- Trash's first context-menu item, Put Back, restores selected top-level GVfs
  entries to their recorded original locations. Files, directory trees and
  symbolic links retain their actual names, including non-UTF-8 bytes. The
  worker checks every destination before moving and never overwrites an existing
  file or dangling link; a late conflict reports actual partial completion.
  The current Trash view refreshes after completion. Missing original parent
  directories produce a visible error; automatic parent recreation,
  permanent deletion and Empty Trash remain unimplemented.

## Validation

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
python3 tests/window_manager_x11.py
python3 tests/apps_edit_smoke.py
python3 tests/media_mpris_fixture.py
python3 tests/control_center_services_ui.py
python3 tests/control_center_layout_ui.py
python3 tests/control_center_details_ui.py
python3 tests/settings_window_ui.py
python3 tests/settings_dock_ui.py
python3 tests/settings_render_ui.py
python3 tests/settings_scroll_ui.py
python3 tests/finder_ui.py
# Narrow regression for deferred native-window lifecycle and shared appearance:
python3 tests/finder_ui.py --lifecycle
python3 tests/native_pointer_ui.py
python3 tests/native_pointer_ui.py --geometry-only
cargo build --locked --manifest-path tests/scroll_glass_gpu/Cargo.toml --target-dir target
python3 tests/scroll_glass_gpu/verify.py
xvfb-run -a -s '-screen 0 1280x800x24' python3 tests/ui_smoke.py
```

The X11 fixture uses its own Xvfb. The GUI smoke test must also run under Xvfb;
it records the isolated test screen and exercises search, scroll, rapid toggles,
appearance, outside dismissal and magnification. Its output goes to
`artifacts/ui-smoke/`. It does not change networking, audio, brightness or other
applications. The appearance test writes only a temporary configuration.

The Apps editing test starts its own Xvfb and creates 42 temporary XDG entries
and temporary settings. It verifies long-press editing, persisted drag order,
hiding without deleting desktop entries, and Esc leaving the Apps grid open.
Native F12 screenshots, state snapshots and results go to
`artifacts/apps-edit-smoke/`. It never uses the inherited display or the normal
single-instance preview. This run does not verify restore-menu interaction,
edge-scroll interaction or Windows rendering parity.

The three Settings tests each own an Xvfb display, private D-Bus/configuration,
fake system commands, and a frozen copy of the tested binary. They check native
window lifecycle, preference persistence and shell effects, Dock configuration,
and light/dark page captures. Evidence is written under
`artifacts/settings-window-ui/`, `artifacts/settings-dock-ui/` and
`artifacts/settings-render-ui/`. These tests do not modify hardware or the user's
desktop and do not establish complete Windows visual parity.

The Settings scroll test verifies native input, content/sidebar fades, sharp
chrome, hidden-row hit exclusion and popup selection on its own Xvfb. The
separate [GPU scroll fixture](tests/scroll_glass_gpu/README.md) compares actual
framebuffer pixels with an independent Gaussian/composition reference, including
DPI, resizing, background/content changes, mirrored texture edges and error
recovery. Neither fixture reads the user's screen.
Add `--record` to the Settings scroll test for a timestamped video of its owned
child window. `settings_render_ui.py --theme golden --pages aparencia central`
captures the Golden Gate variant; the default remains Tahoe.

The Finder test owns its Xvfb and private D-Bus/configuration, freezes the binary,
and records native F12 images and filesystem read-back under
`artifacts/finder-ui/`. Its file fixtures and private `XDG_DATA_HOME/Trash` stay
on the home filesystem so GIO can select the isolated Trash. It creates,
renames, copies, moves and trashes only those fixture files, then removes them.
`--smoke` checks native-window creation/capture; `--file-actions` runs the
mutation portion. `--navigation` exercises Go to Folder suggestions, file
selection, modal input, terminal launch arguments and immediate inline New Folder
against owned temporary paths; add `--appearance dark` for its dark rendering. `--visual-only --appearance dark` checks the dark variant,
and `--smoke --record --appearance dark` captures a short owned-window movie.
`--context-actions --context-stage actions`, `selection`, `extras` and `input`
isolate menu file operations, selection, additional actions and input/motion.
Visible blink/fade analysis is recorded separately from action success; a
decodable movie's sampling rate alone does not prove animation performance.
The full light run, dark visual run, menu-clipboard follow-up and corrected
material captures have passed; exact builds and scope are recorded in
[FINDER_FIDELITY.md](FINDER_FIDELITY.md#verified-native-baseline--2026-12-08).
These checks do not establish complete Windows visual or motion equivalence.

The media fixture needs `dbus-run-session` and Python GIO bindings. The Control
Center services test creates its own Xvfb and D-Bus session, clicks the fake
player's transport buttons, and records F12 captures under
`artifacts/control-center-services/`. With one readable backlight it also checks
that dragging makes no write, release makes exactly one request, and a simulated
denial produces a visible error and fresh read-back. Its `brightnessctl` is a
refusing test double; network, Bluetooth and audio commands are disabled. Without
one readable backlight, that UI subtest reports a skip; sysfs fixture unit tests
still cover missing/invalid/multiple devices.

Runtime system controls use available session services and tools: NetworkManager
(`nmcli`), BlueZ (`bluetoothctl`), PulseAudio/PipeWire-Pulse (`pactl`), and
`brightnessctl` for explicit backlight writes. MPRIS uses the current session
D-Bus directly. Tool presence does not guarantee hardware access or permission.

[GPU validation](tests/glass_gpu/README.md) covers blur/refraction/dispersion,
background replacement, cover coordinates and 2× density using controlled images.
These tests prove specific behaviors, not screenshot parity with Windows.

The [validated native-frost change](artifacts/native-frost-candidate/validation.json) extends
equivalent paired Gaussian sampling to static native glass, preserving full
resolution and the source blur width; ordinary Shell glass keeps its previous
path. The [validation record](artifacts/static-frost-prototype/VALIDATION.md)
retains one-unit RGBA8 differences and the rejected broader Shell experiment.
Its isolated cold-draw median improves from 1,533 to 629 ms; this is not an app
frame-rate measurement. The candidate passes 168 application tests, strict
Clippy/build, [35 GPU scenes](artifacts/glass-native-frost-validation/metrics.json)
and the [two-window lifecycle](artifacts/finder-ui/run-20261208-233926-iza6lzn4/results.json).
That lifecycle's cold theme readiness takes 3.94 seconds versus 5.44 in one prior
run. [Native Settings sidebar checks](tests/settings_sidebar_material.md) pass
light/dark startup with and without reduced transparency, including real search
input and source-derived body/rim samples. Interactive settings-transition
and persistence regression also passes, with [32 native captures](artifacts/native-frost-candidate/settings-ui/run-20261208-234624-gi4bo79m/results.json).
These captures validate the earlier `ad5bdf90…` native-frost build. The
[historical live-preview checkpoint](artifacts/undo-hover-candidates/41e1c3f638dc/live-preview.json)
ran `41e1c3f6…`, incorporating the subsequent native Dock/Genie work,
Finder Put Back/Trash Undo and shared window-button hover. Complete original UI, motion and interaction parity remains
unfinished.

The native Genie candidate now captures the actual Finder/Settings window,
animates it into the Dock, and restores the same native window from its captured
thumbnail. Enabled and disabled animation both pass their first isolated X11
lifecycle checks; see [the native fixture and evidence](tests/genie_native_ui.md).
A separate transparent native Dock now uses the existing renderer once, with
bounded native input regions. Its [first private X11 acceptance](artifacts/dock-native-ui/run-20261209-010906-t916z2xs/results.json)
passes all ten checks, including exact composed pixels against the earlier Dock,
click-through and menu focus. The [c675 geometry retest](artifacts/dock-native-ui/run-20261209-013831-06piqdkr/results.json)
also verifies all three fully revealed and hidden terminal images with zero pixel
difference. The [ROOT minimize/restore test](artifacts/dock-native-ui/run-20261209-013626-02q_4ubi/results.json)
covers native Dock lifetime and menu focus cleanup. The scoped transparent-window
initialization fix and native layer readback now pass the stronger contract in
[Settings run023940](artifacts/dock-native-ui/run-20261209-023940-kf0fnpob/results.json).
The earlier `008e` candidate also passes [two complete Finder cycles](artifacts/dock-native-ui/run-20261209-032535-id4lqovl/results.json),
with changed window size/background, unchanged native window identities and
exact restored main-content pixels after the snapshot disappears. The fixture
now keeps native sampling alive until it actually brackets the last screen
capture. [Settings run032436](artifacts/dock-native-ui/run-20261209-032436-8mg5nlbi/results.json)
passes its original lifecycle and restored-content checks, but remains failed
on additional preparation/layering evidence. Earlier failures are retained;
stable timing and complete native behavior are still unproven.

The current `41e1` preview subsequently passes [two complete Settings cycles](artifacts/dock-native-ui/run-20261209-042049-8302t9pl/results.json),
including changed size/background, the same native window identities, exact
restored main-content pixels and the unchanged native layer/input gates. The
observer now brackets actual native reads and copied raw bytes before decoding
the image; the earlier unstable read remains a failed historical result. This
is scoped lifecycle evidence, not a hardware frame-rate or full-parity claim.

Genie now [reuses its completed private image](artifacts/genie-group-cache/README.md)
for repeated timestamps and the fixed endpoint. All 21 cache cases and 19 prior
GPU scenes match the earlier renderer exactly. This avoids redundant endpoint
work without changing the original motion or shaders; it is not an overall
source-pixel or native-window acceptance pass. [The integration
ledger](FIDELITY.md#independent-native-dock-and-first-content-stacking) retains
candidate hashes, failures and limits. The [strict Genie GPU pixel gate](tests/genie_gpu/README.md)
still retains twelve failed comparisons.
An [isolated manual-interpolation experiment](artifacts/genie-manual-bilinear-prototype/README.md)
reduces some numerical error but still fails; it was not integrated into the
preview. The strict oracle's rounding model is explicit and is not a recovered
model of Windows's unpublished compositor precision.

Finder Put Back has [13 real private-GVfs checks](artifacts/finder-trash-restore/run-datfvheb/results.json)
and a [six-check native right-click flow](artifacts/finder-trash-ui/run-20261209-033852-0w_py_9l/results.json),
including exact restored bytes, live Trash-list refresh and preservation of both
files during a destination conflict. See [the UI fixture](tests/finder_trash_ui.md).

The earlier `41e1c3f6` preview passed 256 ordinary Cargo tests, formatting, strict Clippy
and build. Its [19 private-GVfs checks](artifacts/finder-trash-restore/run-85_rtdq8/results.json)
also cover Trash Undo version selection, expired history, conflicts and original
path revalidation. The [seven-check native Undo flow](artifacts/finder-trash-undo-ui/run-20261209-040602-tbgcb3j7/results.json)
verifies single/batch restoration, selection, editor focus, shared tabs and
independent window histories. The original rapid Shift+Down failure is retained
alongside the product fix and regression tests. [Four native window-button cases](artifacts/traffic-lights-ui/run-20261209-040711-a2dj7i66/results.json)
verify light/dark group hover, inactive appearance and unchanged native focus.
All native automation uses private files, D-Bus/GVfs and Xvfb; the live preview
is kept open for manual use. [Candidate acceptance](artifacts/undo-hover-candidates/41e1c3f638dc/acceptance.json)
binds the tested binary/source hashes and records the remaining limits.

The earlier menu candidate [`c14e2229…`](artifacts/green-first-frame-candidates/c14e2229f627/manifest.json)
passes [all 14 native menu checks and five first-visible observations](artifacts/green-menu-ui/run-20261209-070124-0t0s0r56/results.json).
The first sampled non-background material and text match the same opening's
stable content with maximum RGB difference **0** for cold/warm Tahoe, its child,
a changed position, and Sequoia. The child appeared in **0.550136 seconds**,
below the unchanged <650 ms gate. Hidden preparation retains normal text/icon
opacity, does not start the blink/fade clock, and cancellation cannot leave a
late popup or rearm a cancelled hover. Bounded socket-readiness waiting replaces
fixed 1 ms polling without changing the 2 s deadline or native identity/shape
checks. [Validation and retained failures](FIDELITY.md#settings-menu-first-visible-content-acceptance)
include 337 ordinary CPU tests across the main and separately authorized socket
runs, 19 Python CPU tests, formatting, strict Clippy and build. These sampled
comparisons do not prove every scanout, Windows kernel parity or hardware FPS.

The candidate's [two-cycle Settings Genie regression](artifacts/dock-native-ui/run-20261209-070254-prknosju/results.json)
**failed overall**: cycle 1 passed all 14 checks, but cycle 2 did not show two
distinct nonlinear funnel silhouettes. The [older-binary control](artifacts/dock-native-ui/run-20261209-070553-9uusamsb/results.json)
also failed that curve check and retained a first-cycle layering/evidence failure.
A [repeat of c14](artifacts/dock-native-ui/run-20261209-070811-2mg_rgup/results.json)
passed eleven base checks in each cycle, including the curve and restored-body
checks, but failed the extra preparation/layering evidence in both cycles. All
three failed runs remain failed; candidate-wide native acceptance is not claimed.
At that checkpoint the live process remained `36bd6963…`, PID 3762965;
the c14 candidate was not promoted.

The later [run071623](artifacts/dock-native-ui/run-20261209-071623-udz7fwbu/results.json)
recorded a PASS, but independent review found that an earlier unmapped flag
excluded a later actual mapped, wrong-order UNKNOWN sample. Its retained
[offline reanalysis](artifacts/genie-mapped-probe-audit/reanalysis.json) rejects
cycle 1 and accepts cycle 2 without changing the original records or inferring
a historical first mapping. The verifier now includes actual mapped native
evidence even when the earlier visibility query disagrees, and records later
real mapping observations for new runs. Its [28 CPU tests](artifacts/genie-mapped-probe-audit/cpu-tests.log)
pass. The corrected [run072529](artifacts/dock-native-ui/run-20261209-072529-m2y42w38/results.json)
passes all 14 checks in cycle 1, but cycle 2 again supplies only one distinct
nonlinear funnel shape and fails before restore. All thresholds remain intact;
these failures led to the frame-progression investigation below. The c14 binary
was not promoted.

The earlier accepted green-menu preview [`36bd6963…`](artifacts/green-menu-candidates/36bd6963dc0b/manifest.json)
passes 313 CPU tests (one separate ignored test), formatting, strict Clippy and
build. Its unchanged X11 layout backend separately passes
[all 18 actions / 96 checks](artifacts/window-layout-native/run-5tv5lqaf/results.json).
The [native menu run055031](artifacts/green-menu-ui/run-20261209-055031-pstczahc/results.json)
passes all 14 checks: source button-down behavior, first-map body-only input,
shadow click-through, Alt icon/caption exact return, submenu focus/cancellation,
actual maximization/restoration, and real Left/Center placements. The submenu
appeared in 0.5205 seconds, satisfying its existing <650 ms gate. Earlier
failures remain linked in [the ledger](FIDELITY.md#settings-green-button-layout-menu-scoped-native-acceptance).

The 650 ms source threshold starts opening; it does not mean the Linux menu is
visible at exactly 650 ms. The earlier private software-renderer observation
took about 1.5–1.6 seconds from hover to first visibility. In that version, Shape
acknowledgement could precede the first captured backdrop and expose a flat
fallback. The new first-visible scope above addresses that normal-path defect;
the [old negative run and offline analysis](artifacts/green-first-visible-roi-reanalysis/offline-20261209-divider-mask/results.json)
remain unchanged evidence. Source-equivalent main-menu latency and complete
visual/motion parity are still not established.

For the historical 36bd binary, [two-cycle Settings Genie run060432](artifacts/dock-native-ui/run-20261209-060432-c2n27a1y/results.json)
passes all 14 checks per cycle, plus five restored-body checks per cycle. The
actual window changes from 960 × 600 to 1000 × 640; the last passive restored
frames match their fixed source-content regions with maximum RGB difference 0.
The [earlier-binary control](artifacts/dock-native-ui/run-20261209-055527-j5grbxn4/results.json)
also passes. The [first failure](artifacts/dock-native-ui/run-20261209-054704-0su4z2nk/results.json)
and [follow-up failure](artifacts/dock-native-ui/run-20261209-055212-rr48i8q9/results.json)
remain failed records; the later pass does not erase their preparation-evidence
and silhouette instability. The fixture's guarded atomic diagnostic has 22 CPU
tests, but **was never entered in the final native run**. That run proves neither
the diagnostic's native behavior nor a performance improvement.

The [historical live preview verification](artifacts/green-menu-candidates/36bd6963dc0b/live-preview.json)
records PID 3762965 with the tested `36bd6963…` binary: only Root and Dock are
visible, with Genie hidden and the previous process exited. Verification used
read-only process and X11 properties, without input, screenshot or timing tests
on `:0`. This batch's scoped acceptance does not establish complete 1:1 parity
or GPU frame rates.

The current accepted preview is [`4ad2ea3b…`](artifacts/dock-confirmation-candidates/4ad2ea3b22b2/acceptance.json).
It retains Rust/egui/Glow and the source animation curves. Dock acknowledgements
still reach their consumer, but routine already-confirmed geometry updates no
longer request another ROOT repaint. Initial/rearmed confirmations, pointer
changes and errors still wake the UI. This removes a redundant repaint path;
hardware FPS and sustained smoothness have not been measured.

The [current Settings Genie run](artifacts/dock-native-ui/run-20261209-080459-p8phm3bk/results.json)
passes all 14 checks in each of two cycles, with four/two distinct nonlinear
shapes and exact fixed-body restoration. Its independent
[evidence audit](artifacts/dock-native-ui/run-20261209-080459-p8phm3bk/acceptance-audit.md)
includes all mapped fault observations. The same binary passes
[14 menu checks and five first-visible comparisons](artifacts/green-menu-ui/run-20261209-080657-7zgrq6v9/results.json);
the child menu appears in 0.480933 seconds against the unchanged <650 ms gate.
Formatting, 338 executed Cargo tests, strict all-target Clippy and build pass.
Two unchanged socket cases retain their prior separate pass; two ignored tests
are not counted as executed. The shader's twelve strict numerical failures
remain open.

An earlier test run of this same binary timed out. A
[controlled private-X reproduction](artifacts/pillow-atomic-guard/controlled-reproduction.md)
confirmed a reachable Pillow/GIL/server-grab deadlock in the sampler. A shared
capture lock now prevents that overlap, while an external owned-process-group
watchdog contains failures. The 41 sampler and five watchdog CPU cases pass;
the timeout and historical curve failures remain recorded. None of these
diagnostics substitutes for the separate application acceptance above.

The [single live preview](artifacts/dock-confirmation-candidates/4ad2ea3b22b2/live-preview.json)
now runs PID 4176496, SHA `4ad2ea3b…`; the old process exited first. Only Root and
Dock are mapped, with Genie hidden. It has no automatic exit. Promotion used
read-only window/process checks, with no input or screenshots on `:0`.

## Remaining scope

A real desktop replacement, native Wayland integration, four-theme coverage,
Genie/Mission Control/Stage Manager, desktop widgets and icons, remaining Control
Center actions, full Spotlight modes, Launchpad folders and the original built-in
applications remain incomplete, including the rest of Settings and Leopard's
separate preference-grid renderer. Finder still lacks native file clipboard MIME
interoperability, recursive directory copy and missing-parent recovery,
permanent deletion/emptying, complete context actions,
drag/drop, open/save picker mode, session persistence, tags and
whole-computer indexing. Quick Look still lacks PDF,
audio/video and Office previews; the other three Finder themes and exact Tahoe
rendering/motion parity remain incomplete. Exact Direct2D rasterization and font
parity remain unproven. The pinned winit0.30.13 has local X11 cursor-cache and
non-activating tool-surface fixes, each with retained failing native evidence. The package version stays
unchanged; provenance, minimal diff and comparison are in [vendor/PATCHES.md](vendor/PATCHES.md). System menus are only partially mapped. No autostart or replacement
of the user's desktop is installed.

The ordinary Settings maximize/restore transition passes four native button
and title-bar operations at 1440 × 900, including a drawn frame within each
240 ms motion and restored opacity. Reduce Motion passes native maximize and
restore without a snapshot. See the [native verification](artifacts/settings-zoom-ui/run-20261210-164102-naaf5ivc/results.json)
and [scope notes](FIDELITY.md#ordinary-settings-maximize-and-restore).
The 300 ms scale fallback, other resolutions and compositor configurations
still need native validation. The independent Dock does not yet publish a
workarea strut. Green-menu multi-monitor/fractional-DPI cases have CPU coverage,
not complete native acceptance; X11 Composite sampling does not establish the
Windows backdrop kernel, native Wayland support or hardware frame rates.

Upstream source and assets retain the root repository license; dependency
licenses remain applicable. No distribution or remote publication is performed.
