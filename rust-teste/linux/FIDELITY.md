# WacOS Rust → Linux fidelity ledger

## Scope and evidence rules

User objective: **按照原版 Rust 要求 1 比 1 复刻，动效、交互、UI**. Linux is the only target platform. A launcher, a glass shader sample, or a static desktop picture is not equivalent to the complete objective.

Upstream baseline: commit `8b73e39882c0303e0f8c410b923d132970007551` in `coderleexl/WacOS`. The source of truth is `rust-teste/`, because root `README.md:318` and `CONTRIBUTING.md:23` freeze the C++ implementation. Source paths below are relative to `rust-teste/`; line numbers refer to this baseline. Some screenshots predate the baseline, so a screenshot alone cannot override current Rust geometry or behavior.

This ledger was prepared at the start of the visual rewrite. Status entries are a **baseline audit with explicitly documented implementation deltas**, not assertions about unreviewed later edits. Mark a row complete only after recording implementation paths and actual comparison evidence. New modules, passing unit tests and successful compilation do not independently prove visual/interaction fidelity.

For every completed component record:

1. Upstream theme, light/dark mode, viewport, device scale, language and source state.
2. Matching Linux state, implementation and any platform substitutions.
3. Reference/result screenshots and a timed recording for animated states.
4. An interaction trace with observed application/system state after each action.
5. Remaining differences. An unsupported Linux operation remains a gap until explicitly resolved; a decorative control is not a working substitute.

## Visually inspected references

These local files were opened and inspected, not inferred only from names:

| Reference (relative to repository root) | What it establishes | Limit |
|---|---|---|
| `docs/screenshots/desktop.png` | Tahoe full-desktop composition: slim top menubar, bottom centered glass Dock, right-hand desktop widgets, blue/purple wallpaper | Old captured application names/time and wallpaper are fixture content, not current system state |
| `docs/screenshots/control-center.png` | Separate rounded capsules/circles at upper right; a two-column media tile; display/sound sliders; small Edit Controls pill | This is not one opaque enclosing application card |
| `docs/screenshots/spotlight.png` | A horizontal glass search capsule centered at approximately 30% screen height; large search text; desktop remains visible | Empty-state screenshot does not establish results, modes, keyboard interaction or animation |
| `icones/bloqueio/tahoe-escuro.jpg` | Repository-provided 1920×1080 dark Tahoe background | Same visual family but different wave placement from the old desktop screenshot |
| `icones/bloqueio/tahoe-claro.jpg` | Repository-provided 1920×1080 light Tahoe background | Must use matching light reference when comparing |

For comparisons, use the same wallpaper frame on both implementations. Do not use an entire desktop screenshot as a wallpaper: it already contains the Dock, menubar, widgets and private application state. The repository also has `icones/bloqueio/tahoe-escuro.mp4` and `tahoe-claro.mp4` for moving wallpaper; these require explicit frame selection for deterministic comparison.

## Measured geometry from the Rust source

All values are logical points unless otherwise indicated. DPI conversion must happen once, at the rendering/window boundary.

| Component | Authoritative geometry and defaults | Source |
|---|---|---|
| Menubar | Tahoe/Golden 30 pt; Sequoia 26; Leopard 22. User height modifier −3 / 0 / +6. Tahoe status icon side padding 8, otherwise 10 | `shell/src/menubar.rs:57–94` |
| Menubar highlight | Tahoe active pill inset 1 horizontally and 2 vertically; radius `(height−4)/2`; fill alpha dark .24 / light .55, outline dark .18 / light .45 | `shell/src/menubar.rs:1395` |
| Typeface | `SF Pro Text`, then `Inter`, `Segoe UI Variable Text`, `Segoe UI`; Leopard first tries `Lucida Sans Unicode` | `shell/src/ui.rs:61–64` |
| Dock defaults | Icon tile 48; maximum magnification size 128; magnification initially **off**; icon size supported 16–128, max magnification clamped to tile–256 | `shell/src/dock.rs:353–382`, `3411–3421` |
| Tahoe Dock | Top padding `.156×tile`; bottom `.148×tile`; horizontal `.125×tile`; default edge margin `.10×tile`; slot `1.0625×tile + spacing`; separator `.484×tile`; radius `.40×tile` | `shell/src/dock.rs:448–477` |
| Sequoia Dock | Top `.099×tile`, bottom `.196×tile`, horizontal `.041×tile`, slot `1.076×tile`, separator `.40×tile`, radius `.28×tile` | same functions |
| Leopard Dock | Top `.06×tile`, bottom `.36×tile`, horizontal `.55×tile`, slot `1.17×tile`, separator `.80×tile`, edge margin 0; separate shelf/reflection drawing | same functions, `paint_back` |
| Dock magnification | `1 + (large/tile−1) × cos²(distance/radius × π/2) × amount`; radius Tahoe 3.5 slots, otherwise 2.6; neighboring slot widths also change | `shell/src/dock.rs:848–899` |
| Dock layout transitions | Slot transition 300 ms; removal poof 420 ms | `shell/src/dock.rs:201–202` |
| Dock running indicator | Draw only for real application windows (upstream Finder is a special always-running shell app); Tahoe radius `max(tile×.028,1.25)` and y `bottom−tile×.088`; dark white alpha .85, light RGB(.05,.07,.20) alpha .85; optional large scale×1.7 or dash | `shell/src/dock.rs:2254–2290` |
| Launchpad grid | 7 columns × 5 rows. `k = logical_height/1080`; x step `216k`, y step `166k`; icon `108k×size_setting`, size setting .6–1; first-row center Tahoe `178k`, otherwise `140k` | `shell/src/launchpad.rs:59–63`, `797–823` |
| Launchpad search | Tahoe width `480k`, y `24k..64k`; other themes width `300k`, y `29k..59k`; horizontal center | `shell/src/launchpad.rs:821–826` |
| Launchpad categories | y `80k`, height `30k`, gap `8k`, text width + `30k`; 9 categories; page dots y `930k` | `shell/src/launchpad.rs:443–445`, `827–829`, `853–866` |
| Launchpad typography | Label 14k, category 14k, search 13k; ellipsis behavior retained | `shell/src/launchpad.rs:841–851` |
| Spotlight | Tahoe width 640, field height56, card57; app mode764 wide. Sequoia width720/field60/card66. Golden Gate field85/width520, app mode842, results gap11. Leopard width380/field34/card20 | `shell/src/spotlight.rs:47–63`, `475–504` |
| Spotlight placement | Centered horizontally; Tahoe top at `.30×monitor_height`, other themes `.22×monitor_height`; monitor origin and work-area adjustments matter | `shell/src/spotlight.rs:3028`, `4506` |
| Tahoe control center | Width308, margin8, gap12, computed cell64; capsule64, slider64, edit button24; slider knob20×16, pressed size×1.25 | `shell/src/central.rs:67–79` |
| Control center layout | Four-cell occupancy layout with each control's width/height span; default `wifi|tocando|bluetooth|airdrop|organizador|espelhar|escuro|captura|foco|tela|som` | `shell/src/central.rs:200`, `378–433` |

The initial Linux prototype's tile size, grid, 35% Dock amplification and general launcher card did not match these values. They cannot be treated as a visual baseline.

## Material and motion invariants

### Liquid Glass

Source: `shell/src/backdrop_rg.rs:1346–1585`, `shell/src/backdrop.rs`, `comum/src/vidro.rs`, `shell/src/liquid.rs`.

- The visible backdrop is sampled underneath the glass, then processed through crop → Gaussian blur → saturation → displacement → RGB dispersion → tint/edge layers.
- Refraction LUT uses refractive index 1.5 and slope factor 2.5 (`backdrop_rg.rs:1351`). Preserve shape and units, including lookup interpolation.
- Edge region `min(w,h)×.25` is clamped to `[4×DPI,20×DPI]`; maximum displacement `min(min(w,h)×.8,60×DPI)×(.4+refraction)`; blur sigma `max(.6+11×tint,min_frost)×DPI`; saturation1.8 (`1521–1542`).
- Chromatic dispersion splits and recombines the channels; `vidro_cromatico=0` must visibly disable it while preserving the rest.
- Rim highlights use opposing corners, direction-sensitive illumination, and two fine rings. `span=min(w,h)×.5+max(w,h)×.18`; gain dark .75 / light .95; main/back highlights .42/.20 (`comum/src/vidro.rs:21–74`).
- A background texture drawn inside the demo window proves shader behavior only. Full-shell completion requires live content behind the real Linux surfaces, correct occlusion, no self-feedback, and correct multi-monitor coordinates.

### Motion

Source: `shell/src/anim.rs:27–187`, `shell/src/launchpad.rs:131–150`, `shell/src/dock.rs:3294`.

- Default easing is cubic Bézier(.25,.1,.25,1), not an arbitrary ease-out.
- Default spring response .55 s and damping .825.
- Tahoe panel entrance uses fade around 80 ms and scale .98→1 with out-exponential easing to 300 ms; exit 100 ms.
- Control center entrance width/scale .95→1 in 100 ms, fade 250 ms, done 260 ms; ordinary exit 220 ms to scale .88. Reduced-motion paths have separate rules.
- Launchpad fade 220 ms; spring interval 650 ms, response .42 / damping .86; page response .32 / damping .9.
- The same wall-clock timestamps must produce the same geometry at 30, 60 and 144 Hz. Test interruption, direction reversal and reduced-motion behavior; endpoint-only tests are insufficient.

## Component / interaction coverage ledger

Status definitions: **partial** = implemented subset with fidelity gaps; **missing** = no equivalent implementation at the time of this audit. Rows naming a Linux module include only the verified delta described below. Work underway is not a pass until evidence is recorded.

Bare module names in this table are under `shell/src/`; shared theme modules are under `comum/src/`, and settings are under `apps/ajustes/src/`.

| Component / source | Baseline Linux status | Required acceptance states and actions |
|---|---|---|
| Themes / `liquid.rs`, `comum/src/tahoe.rs`, `comum/src/leopard.rs`, `ajustes` | Partial: extracted theme tokens drive Settings and Dock; native Settings supports Light/Dark/Auto and selected material/accent options. Global four-theme switching remains disabled because the rest of the shell is incomplete | Golden Gate, Tahoe, Sequoia, Leopard × light/dark where upstream supports it; accent, icon styles Default/Dark/Clear/Tinted; persist/restart; material and dimensions match each theme |
| Desktop / `mesa.rs`, `widgets.rs`, `ponteiro.rs` | Missing | Wallpaper fit/fill and animation, desktop icon size/grid/selection/drag/rename/context menu, show/hide icons, widgets, multiple monitors and scale; no duplicate system desktop underneath |
| Menubar / `menubar.rs`, `menus.rs`, `tray.rs` | Partial static menus plus built-in Settings entry, selected status icons, clock/height/hide preferences; active-app menus, tray and full layout remain missing | Active application name/menu switching, logo menu, keyboard navigation, status icons, overflow tray, time/date, top/bottom placement, all/primary monitors; opened/hovered/disabled states |
| Dock / `dock.rs`, `pastas.rs`, `pilhas.rs`, `previa.rs` | Partial: source theme geometry, configurable magnification/appearance/items, bottom/left/right, automatic hiding, and built-in Settings/Finder lifecycle are integrated. Downloads/Trash open the built-in Finder. X11 application association/explicit actions exist; smart hide, previews, stacks and full WM verification remain pending | Real geometry, configurable magnification, animation continuity, bottom/left/right, always/smart hide, separators, labels, drag reorder/remove/add, resizing, per-app running indicators, multiple windows, previews, minimized windows, downloads stack and Trash; actions reflect actual OS state |
| Spotlight / `spotlight.rs`, `indice.rs` | Only application-name/description filter exists in a different UI | Empty/search/results/no-results; Applications/Files/Actions/Clipboard modes, calculator/web/AI entry, keyboard selection/Enter/Escape, file results/open/reveal, suggested completion, drag/edit/hide; Linux system actions preserve UI intent rather than invoking Windows commands |
| Launchpad / `launchpad.rs` | Partial plain application grid only | Full-screen 7×5 grid, search, categories, page dots/wheel/swipe, folder open/close/rename, long-press edit/wiggle, drag/reorder/group, hide/unhide, custom icons, keyboard and Escape; open/close/page spring timings |
| Control Center / `central.rs`, `som.rs`, `brilho.rs` | Partial: Tahoe expanded details, real device inventories, media/backlight, 28-item gallery and persisted editing are implemented; isolated editing/media/device-action evidence is recorded below. Focus and several actions remain unavailable, four-theme and complete visual parity remain pending | Collapsed/expanded Wi-Fi and Bluetooth; actual state transitions, device lists, media controls, focus, dark mode, screenshot, display/sound sliders, pressed knob lens, editing/reorder/remove/add controls and persistence; failures surfaced instead of fake toggles |
| Notifications / `notificacoes.rs`, `alertas.rs` | Missing | Banner arrive/dismiss, grouped notifications, clear/show details, hover and click actions, widgets, pause/focus, persistence settings and geometry |
| Mission Control / `missioncontrol.rs`, `espacos.rs`, `mesas.rs` | Missing | Real window snapshots, hover labels, select/focus, close, multi-monitor, workspace change, transitions and canceled activation; cannot substitute a static gallery |
| Genie / `genio.rs`, window management / `janelas.rs`, `encaixe.rs`, `verde.rs` | Partial: source Genie geometry/GPU layers and first actual Finder/Settings X11 minimize/restore flows are implemented; see native Genie delta below. Exact pixels, Dock stacking, external-window capture/hooks, snap/fullscreen and native Wayland remain incomplete | Minimize into correct Dock target, restore, target movement, rapid reversal, resize/snap/fullscreen, live occlusion; no lost or permanently hidden windows |
| Stage Manager / `palco.rs`, Hot Corners / `cantos.rs`, gestures / `gestos.rs` | Missing | Activate/deactivate, real grouping/switching, corner trigger delays and cancellation, touchpad gesture start/update/cancel/end |
| Quick Look / `quicklook.rs`, `fotojanela.rs` | Partial: Finder's local image/text overlay has source open/close curves, image zoom/pan and text scrolling; PDF, media, Office and full theme/interaction parity remain missing | Space preview, text scroll, images zoom/rotate, PDF pages, audio/video playback controls, Escape, unsupported/error; theme-specific HUD and open/close animation |
| Dynamic Island / `ilha*.rs`, `espectro.rs`, `spotify.rs` | Missing | Pill/notch, collapsed/expanded, media/timer/notification/volume, clipboard history, keyboard/pointer, state transitions; displayed status derived from actual sources |
| Native decorations/dialogs / `janelas/`, `dialogo/` | Missing | Traffic lights and hover glyphs, rounded clipping/shadows, focus/inactive/fullscreen; alerts and file open/save interactions; separate system-app decoration proof, not only own-window styling |
| AI / `siri.rs`, `assistente.rs`, `voz*.rs` | Missing | Type/voice states, provider selection, waiting/streaming/error/cancel, local model/app routes, keyboard invocation; test with explicitly selected local fixture/provider |
| Accessibility / `anim.rs`, settings | Missing | Reduced motion, reduced transparency, keyboard focus, readable contrast, CJK/13-language layout and date formats, large DPI and text overflow |
| Runtime integration / `boot.rs`, `jogo.rs`, `memoria.rs`, `sentinela.rs` | Missing | Safe start/exit/recovery; game/fullscreen suspend/resume effects, no runaway redraw, no leaked resources after repeated interactions; only enable desktop takeover after recovery is verified |

## Verified backend deltas (2026-12-08)

- `linux/src/system_status.rs`: actual command-backed NetworkManager radio/SSID, BlueZ power and PulseAudio/PipeWire-Pulse sink volume/mute queries. Worker requests keep CLI waits off the UI thread. Each command has a deadline and a combined 64 KiB stdout/stderr limit. Unavailable services yield `None` plus reasons. Five tests cover parsing, failures, timeout/child cleanup and output limits. The sandbox smoke test returned all values unavailable because it denied session-service connections; that result is not proof of working hardware controls. Wi-Fi/volume setters exist for explicit user interactions but were not invoked.
- `linux/src/media.rs`: direct GIO D-Bus MPRIS discovery, title/artists/album, playback state, identity/desktop entry, capabilities and local artwork path. Missing capabilities/state remain unknown; remote artwork is not downloaded. A private connection has a 2.5-second cancellation budget, each call a 600 ms timeout and a 64 KiB reply limit, with `NO_AUTO_START` so reading never launches players. Five unit tests pass. `linux/tests/media_mpris_fixture.py` passed inside a private temporary D-Bus session, proving metadata reads and PlayPause/Next against a fake player, plus rejection of unsupported Previous and a disappeared player. No user's player was controlled; live session access remains blocked in the sandbox.
- `linux/src/brightness.rs`: reads `/sys/class/backlight` actual/max brightness, with explicitly labeled fallback to requested brightness only when the actual attribute does not exist. No hardware gives `None`; multiple devices require selection rather than an invented monitor mapping. Four fixture tests pass. A read-only hardware smoke test observed `intel_backlight`, actual/max `120000/120000`, normalized `1.0`, with `brightnessctl` present. The explicit write API delegates to brightnessctl and never writes sysfs or invokes sudo; no live brightness was changed. `system_status::set_bluetooth_power` also exists as an explicit action and verifies power by rereading the controller; it was not invoked against hardware.
- `linux/src/window_manager.rs`: X11 EWMH client list and active window plus per-window title, WM_CLASS, PID and EWMH/ICCCM minimized state. Excludes own-process/own-class windows and Dock/desktop/other non-taskbar surfaces. StartupWMClass is preferred for desktop-entry association, followed by exact desktop ID/class and executable matching; equal-strength ambiguity stays unassigned. Reads have a three-second snapshot budget, eight concurrent reads and a 128-client cap; partial results are labeled.
- Window evidence: eight adapter unit tests plus the five command-helper tests pass. `linux/tests/window_manager_x11.py` passed against a private, temporary Xvfb with real X properties: Unicode/quoted title, class, PID, active/minimized state, application association, own-window and Dock exclusion. The fixture supplies the EWMH properties; this verifies querying/parsing, not behavior of a production window manager. The test does not connect to or manipulate the user's desktop.
- Explicit `activate`, `minimize` and `request_action` APIs validate managed-client membership and reject own windows before requesting an action through `wmctrl`/`xdotool`. These actions were not exercised against user windows. Command success means a request was sent; a refreshed snapshot must confirm the outcome. Native Wayland is unsupported; an available XWayland DISPLAY only exposes the XWayland subset and is marked partial.
- Upstream Dock behavior still to integrate: running dots require actual windows (`dock.rs:2254`); clicking the foreground application defaults to hiding its window group (`dock.rs:2790–2804`); activating a background application raises existing windows, or restores one if all are minimized (`apps.rs:1797–1838`); the context-menu window selection restores/focuses that individual window (`dock.rs:2683`). A one-window minimize API is not group hiding, window thumbnails or Genie parity.

## Built-in application inventory

Launching a Linux system application with a similar purpose does **not** port the original application's UI or interaction. Each item below needs its own theme screenshots, primary user-flow test, keyboard/window behavior and Linux backend mapping.

| Original app | Rust source under `apps/` | Minimum representative states |
|---|---|---|
| Finder | `finder/src/` | Sidebar, paths, list/icon/column/gallery views, tabs, select/multi-select, navigation, search, rename/copy/move/delete, open/save picker, Quick Look and drag/drop |
| System Settings | `ajustes/src/` | Sidebar/navigation, appearance/themes, Dock, desktop, controls, accessibility, persistence, unavailable setting handling |
| Activity Monitor | `monitor/src/main.rs` | Live process list, sort/search, memory pressure and charts, selection/force quit confirmation |
| Terminal | `terminal/src/main.rs:1–5` | Linux PTY replacing ConPTY, VT colors/cursor/erase/scroll, Unicode input/output, resize, copy/paste, process exit and title-bar path/shell/geometry |
| Calculator | `calculadora/src/main.rs` | Buttons/keyboard, numeric formatting, operation chaining, clear/errors |
| Notes | `notas/src/main.rs:1–8`, `editor.rs`, `dados.rs` | Sidebar/list/gallery/editor, create/edit/delete, folders/pinning/recently deleted, rich text/math notes/tables/attachments/drawing, search, save/reopen, writing tools |
| Reminders | `lembretes/src/main.rs:1–2` | Smart/user lists, add/edit/check/remind, subtasks/repetition, keyboard, persistence |
| Calendar | `calendario/src/main.rs:1–3`, `878`, `993` | Day/week/month/year navigation, calendars, event add/edit, dated reminders, .ics import, locale/week start, holidays |
| TextEdit | `textedit/src/main.rs` | Open/save, editing, unsaved prompt, selection and document controls |
| Preview | `preview/src/main.rs:1–2`, `861` | Image/PDF open, zoom/rotate, pages/thumbnails, toolbar/sidebar, annotation tools and crop, export/error |
| Photos | `fotos/src/main.rs:1–2` | Image/video library/thumbnails, favorites/search, selected photo, navigation/zoom, adjustments/filters/rotate/crop/save-copy |
| Music | `musica/src/main.rs` | Library/search, play/pause/seek, track changes, unavailable media |
| QuickTime Player | `quicktime/src/main.rs` | Open movie/audio, play/pause/seek/volume/fullscreen, toolbar animation |
| Clock | `relogio/src/main.rs` | World clocks, alarm, stopwatch, timer, expired states |
| Weather | `clima/src/main.rs` | City selection, current/hourly/daily, units, loading/offline/errors |
| Contacts | `contatos/src/main.rs` | List/search/details, add/edit/delete, persistence |
| Time Machine | `timemachine/src/main.rs` and `../shell/src/tempo.rs` | Backup target/history browsing, selection/restore and truthful Linux backend status |
| Screenshot | `captura/src/main.rs` | Screen/window/region selection, timer, save/cancel, multiple displays |
| Force Quit | `forcar/src/main.rs` | Current application list, selection, confirmation, actual termination/error |

Auxiliary setup/title-bar/switcher executables (`setup`, `titulos`, `troca`) also require platform integration; a successful Rust compilation on Linux does not cover them.

## Comparison and completion gates

- Establish reproducible source references at 1920×1080 and 3440×1440, at device scales 1 and 2, rather than stretching a screenshot to fit.
- Capture empty, populated, hover, pressed, focused, disabled, loading, error and active-animation states for each relevant control.
- For glass, use stationary high-frequency text/checkerboard and moving background windows; verify blur radius, refraction direction/strength, chromatic edges and source exclusion. Solid translucent rectangles cannot pass this gate.
- For motion, record timestamps and screenshots throughout opening, steady state, closing, interrupted opening, and immediate reopening. Compare position/opacity/scale, not merely total duration.
- Test pointer and keyboard routes through the same action. Verify system state using read-only platform observations after actions; labels changing alone are insufficient.
- Measure idle and animation CPU/GPU/frame-time/memory and repeat transitions to detect leaks. A 60 Hz target implies a 16.7 ms frame budget, but that is a target until measured.
- Verify real X11 and Wayland behavior separately. Native Wayland capture/window control requires compositor-specific capabilities; passing an X11 sample is not Wayland verification.
- Mark the overall objective complete only when all required rows have authoritative evidence, or the user explicitly changes scope. Do not silently redefine the task to the implementation already present.

## Integrated Linux preview evidence (2026-12-08)

- `src/glass.rs` and `src/shaders/`: actual GPU optical passes; nine-scene
  checkerboard/source-coordinate suite is in `tests/glass_gpu/`. The default
  preview uses supplied original wallpapers.
- `src/backdrop_x11.rs` and `src/desktop_backdrop.rs`: opt-in window-pixmap
  reconstruction with own-PID exclusion. `tests/backdrop_x11/integration.py`
  proved real fixture pixels reach the main application, a moved fixture changes
  Dock pixels, stable successive frames have zero pixel difference, and F12
  captures leave the application running. `artifacts/backdrop-integration/`
  contains outputs. CPU capture is capped at 15 Hz, has no compositor shadows,
  and has only been exercised on isolated Xvfb so far. This is not completed
  native-desktop or Wayland validation.
- `tests/ui_smoke.py`: actual input and native egui screenshots exercise search,
  query-clear/Escape, grid scrolling, rapid Control Center reversal, long press,
  light/dark change, outside dismissal and magnification. Output including video
  is under `artifacts/ui-smoke/`. The test uses a private display and config.
- `src/controls.rs` and `src/control_services.rs`: MPRIS metadata and transport
  capabilities now drive the original 46×46 artwork, title/artist and three
  transport buttons. Brightness shares the volume track/pressed-lens geometry;
  both retain drafts while dragging and submit on release. The Bluetooth circle
  submits the explicit power action. Media/brightness reads, pending actions and
  post-action refreshes run asynchronously; pre-action reads are discarded.
  Three controller tests verify unknown-vs-empty media state, stale-read rejection
  and user-readable errors without backend paths/commands.
- `tests/control_center_services_ui.py` is the reproducible UI fixture. The
  2026-12-08 run passed under private Xvfb and D-Bus: the fake player observed
  exactly PlayPause then Next; F12 frames show the pause/play glyph and updated
  track title. A test-only brightnessctl recorded zero calls while dragging and
  exactly one on release, then returned a permission denial. The UI showed the
  Chinese access-denied message and read the slider back to the observed 100%.
  Real brightness/playback/Bluetooth/network settings and the user's display
  were not changed. Evidence is in
  `artifacts/control-center-services/run-20261208-163000-6pgu6nz3/`: frames 001–003
  are media states, 004 is the pressed draft, and 005 is rejection/read-back.
  These tests prove interaction wiring and failure handling; physical hardware
  writes, remote artwork and media seek/device-selection UIs are not verified.
- `python3 tests/apps_edit_smoke.py`: reproducible Apps editing input on an owned
  Xvfb with 42 temporary XDG entries and temporary settings. It checks a 750 ms
  hold entering the original 550 ms edit mode, moves the first app to the fourth
  slot and verifies the persisted desktop-ID order, hides it and verifies that
  its desktop entry remains installed, then confirms Esc removes editing
  decorations while leaving Apps open. All images use `--capture-dir`/F12 and
  appear under `artifacts/apps-edit-smoke/` with state snapshots and results.
  No fixture app is activated; the user's display and preview are never used.
  This checks that editing flow, not restore-menu interaction, edge-scroll
  interaction or frame-by-frame Windows motion parity.
- The user-facing development preview remains open, one instance per selected
  display, through `scripts/preview.py`. Automatic tests use private displays.

These are component-level results. The overall goal remains open: native shell
placement/occlusion, all four themes, all built-in app UIs and the remaining
component acceptance states above have not been completed.

## Control Center detail and editing implementation (2026-12-08)

`control_layout.rs` and `control_edit.rs` extract the 28-entry catalog, default
11-control order, four-column first-free packing, 308 pt panel, 112×24 Edit/Done
pill, eight editing placeholders, and 600×520 gallery from `shell/src/central.rs`.
Details interpolate from the selected module to the 292 pt content width with
spring response .22 / damping .92, reveal content after progress .35, and close
immediately like the source. Reordering is immediate; the dragged module follows
the pointer without an invented spring. Empty saved layouts remain empty.

`controls.rs`, `control_gallery.rs` and `control_details.rs` connect this geometry
to the actual pointer, keyboard and persistence paths. Gallery click toggles a
control, gallery drag commits inside the panel, panel drag changes packed order,
and removal never invokes the control's underlying action. Every edit opening
resets gallery filters. Esc exits detail/edit before dismissing the parent.

`connectivity.rs` reads cached Wi-Fi access points and saved profile metadata,
known Bluetooth devices (including paired/connected/battery status) and audio
outputs, without requesting scans, pairing or device changes during discovery.
Explicit actions only activate a matching saved Wi-Fi profile, connect/disconnect
an already paired device, or set the default audio sink. Requests are bounded;
accepted commands are distinguished from freshly confirmed state. An unknown
secure network, ambiguous profile or unpaired device requires system settings.
Switching a default sink does not silently relocate existing audio streams.

This remains a partial port. Focus modes, AirDrop, Mission Control, Stage Manager
and several catalog actions are not implemented. Device-specific settings links
still open an installed Linux settings application. The WacOS menu and app
catalog now have a separate built-in Settings window, described below.
`SETTINGS_FIDELITY.md` records the four original themes and settings-page
requirements. `theme.rs` tokens are connected to Settings and Dock, while global
four-theme switching remains incomplete. Original custom Bluetooth/calculator glyphs are drawn;
missing Segoe PUA glyphs use documented vector fallbacks, not claimed pixel parity.

## Connectivity validation evidence (2026-12-08)

Nine `connectivity::tests` use strict in-memory command fixtures to verify escaped
SSID/profile fields, JSON sink data, missing-vs-empty services, exact saved-profile
activation, configuration requirements, Bluetooth exit-zero failure replies,
accepted-vs-confirmed actions, malformed input and bounded requests. Read-only
host discovery on 2026-12-08 returned 24 cached APs / 13 saved profiles, 64 known
Bluetooth devices (explicitly partial at the device cap), and two audio outputs
in 3.8 seconds. This observation made no connection, scan or setting changes.

`tests/control_center_details_ui.py` passed on private Xvfb and D-Bus with strict
fake CLI services. The final run, after adding immediate system-status refresh
on action completion, is
`artifacts/control-center-details/run-20261208-170951-qmz5npt5/`. Its command log
contains exactly saved Work activation, paired-device connect/disconnect, and
default-sink selection. Opening detail labels sends no power action; unknown
secured Wi-Fi displays the configuration message, and Esc restores the grid.
Each action waits for a subsequent inventory query and verifies the rendered
state before continuing. `trace.json` distinguishes pending screenshots from
verified frames: 003 shows Work connected, 004 the configuration message, 006,
008 and 009 the Bluetooth states, and 011 the old output inactive / Headphones
blue. The log has 143 calls, exactly four actions and no forbidden commands. The
earlier 16:59 run did not wait for the audio selection repaint and is superseded
by this evidence. These fixtures verify UI/backend wiring and read-back handling;
they do not validate physical Wi-Fi, Bluetooth or audio routing operations.

`tests/control_center_layout_ui.py` also passed against the fixed preview binary;
`artifacts/control-center-layout-ui/results.json` and 14 screenshots record the
editing regression. Restart restored the saved layout, and exiting a detail
restored the panel with zero pixel difference in both comparisons. The test also
passed the gallery ghost-click check and confirmed that reopening editing clears
its filters. The unit/integration suite passed 65 library, 10 binary and one
integration test; the subsequently added Wi-Fi row ordering/deduplication test
passed separately (77 tests in total).

## Built-in Settings and desktop preferences (2026-12-08)

`settings_model.rs` ports the original page/group/row metadata for Appearance,
Desktop & Dock, Customize Dock, Control Center, and Transparency & Effects,
including source defaults, dependencies, ordering and unavailable-option reasons.
`settings_window.rs` opens one native child viewport; closing or minimizing it
does not close the desktop. It provides the source sidebar ordering, deep search
over translated and original labels/options, back/forward history and resizing.
The primary implementation target is Tahoe at 801×625 logical points. The content
renderer in `settings_content.rs` uses the source cards, slider/default marks,
popup geometry, toggle spring and smooth scroll math. F12 reads that viewport's
framebuffer through a Glow paint callback because eframe 0.33.3's immediate
viewport path does not process its normal Screenshot command.

Supported settings update actual consumers: Light/Dark/Auto (07:00–18:59 light),
accent and text selection, Clear/Tinted glass, tint/refraction, reduced
transparency, Settings wallpaper tint, Dock sizing/magnification/position/hiding,
item visibility/separators/labels/indicators, and selected menubar/clock options.
The Dock adapter includes source dimensions for four themes and a separate
Leopard perspective shelf/reflection. This is component coverage, not proof that
the other shell surfaces or asset fallbacks match those four themes.

`settings.rs` keeps versioned preferences alongside legacy preview fields,
preserves deliberately empty lists and unknown JSON fields, and merges local,
baseline and on-disk values before atomic replacement. Corrupt on-disk data
blocks writes. An explicit BOM key=value import/export API preserves original
keys and empty values; no user's Windows file is automatically imported. Slider
changes affect the UI live, save at most every 120 ms while held, and flush on
release. Restore Dock Defaults resets the source's narrow key subset rather
than erasing unrelated choices.

Remaining Settings differences include Leopard's separate preference grid and right-aligned
Aqua forms, exact Golden/Leopard traffic-light bitmap gloss, original font and
all symbol/asset parity, full four-theme shell switching, other settings pages,
theme/icon/folder styles, monitor/work-area integration and unimplemented system
actions. Clock Auto currently uses 24-hour formatting rather than querying the
desktop's hour-cycle preference. Window size persists, but monitor-aware
position restoration and compositor/Wayland decoration behavior are not yet
verified. The opt-in X11 live backdrop remains separate from this work.

Validation uses owned Xvfb displays, isolated configuration/D-Bus and rejecting
hardware-command stubs. Each Settings script freezes and hashes its binary;
native F12 images come from the actual root or Settings viewport, not a composed
mockup. The final build passed 83 library, 11 binary and one integration test
(95 total), formatting and all-target Clippy with warnings denied. CLI checks
also verify page validation/help and one built-in Settings catalog entry.

- `tests/settings_dock_ui.py`: 24 captures in `artifacts/settings-dock-ui/`,
  with `results.json` recording four-theme component fixtures, left/right Dock,
  automatic hide/reveal, size/color/spacing/item changes, real native Settings
  size/magnify/Downloads clicks, closing only the child, restart persistence
  and the exact source Restore subset. Restored hidden-state and restarted Dock
  regions both had zero pixel difference. Tested binary SHA256:
  `df2ad1df249ea588a44e67eacbfc20664212ace9c5f8259cad944d12663f0839`.
- `tests/settings_render_ui.py`: all five Tahoe pages × light/dark × top/bottom
  passed with 20 native captures in
  `artifacts/settings-render-ui/run-20261208-174006-7ormcu_p/`. After the final
  glyph changes, the three affected pages were recaptured in 12 states under
  `run-20261208-174403-4tpcjqyn/` using binary SHA256
  `813b74d4915f165d40050c4e651f2e343abd7cf320117efd4bca60fe08c02332`.
  `artifacts/settings-render-ui/REVIEW.md` records direct visual inspection and
  the remaining font/blur/theme limits. Nonzero scroll differences establish
  content movement, not similarity to a Windows screenshot.
- `tests/settings_window_ui.py --only-controls`: 13 native screenshots under
  `artifacts/settings-window-ui/run-20261208-174436-_f8vtl6q/` verify Wi-Fi icon
  hiding, short clock, seconds and menubar height through both persisted values
  and root viewport pixels. This uses the same final `813b74…` binary.
- The final complete `tests/settings_window_ui.py` run also passed on that
  binary: `artifacts/settings-window-ui/run-20261208-174545-kcjtk1gm/` contains
  32 native captures, state snapshots, trace and hash. It covers Light/Dark/Auto,
  accent changing the actual Dock, deep original-language option search,
  disabled controls making no writes, dependent-slider activation, history,
  closing only Settings and reopening it from the WacOS menu, two restarts
  retaining empty pins/layout and unknown data, reduced-transparency material
  changes and disabled refraction, plus the menubar checks above.
- The existing Control Center editor also passed again after the integration:
  `artifacts/control-center-layout-ui/results.json` records 14 captures,
  add/remove/drag/restart/Esc and stale-filter/ghost-drag checks. Saved-layout
  restoration and return from detail both had zero pixel difference. Its fixture
  now rejects all hardware CLI commands and isolates both D-Bus addresses.

## Settings scrolling-content blur (2026-12-08)

`scroll_glass.rs` and `shaders/scroll_*.{vert,frag}` translate
`comum/src/tahoe.rs:519–637`: two full-viewport transparent GPU scenes contain
the actual egui text/image/widget meshes. Paired callbacks reuse the pinned
egui_glow 0.33.3 painter and its texture table. This implementation relies on its
documented-in-source callback state restoration retaining the framebuffer
binding, so begin/end must be in the same PaintList with no nested GL callbacks.
It performs no CPU pixel capture during normal rendering.

The original scene order is retained: sharp content with alpha 0→1 over the last
45% of the top band, then Gaussian sigma 12 DIP × pixels-per-point with blur
alpha .30→.85→0 at 0/.6/1, then background fade. Content uses a 62 DIP band with
fade alpha .9→.765→0 at 0/.5/1. The sidebar has no color fade; Tahoe's band starts
at y7 and ends at y92, Golden's starts at 0 and ends at 102. Hard-border sampling
mirrors at the full scene's boundaries rather than clamping pixels at the
visible panel edge, per [Direct2D Gaussian blur semantics](https://learn.microsoft.com/en-us/windows/win32/direct2d/gaussian-blur).
These equations do not reproduce all internal Direct2D BALANCED optimization or
font rasterization details; Windows pixel equality remains unproven.

`settings_content.rs` separates the painted scene from its clickable rectangle.
Rows can scroll behind the toolbar, while new presses above y52 cannot trigger
them. Toolbar/navigation/search/window buttons, scrollbar and popup render after
scene composition. `settings_window.rs` also restores the original sidebar
behavior: account scrolls with rows, filtered results omit group gaps, sidebar
wheel changes position directly, and only content uses the smooth-scroll curve.
Reduced transparency does not disable these scroll scenes, matching the source.
Unsupported renderer allocation selects an explicit hard-clip fallback and
reports that the scrolling effect is unavailable. GL targets are reused across
frames, recreated on physical resize and explicitly destroyed on application
exit.

Evidence, all on owned Xvfb displays with temporary state:

- `tests/scroll_glass_gpu/`: 20 real-GPU scenes passed; actual framebuffer output
  compared against independent Gaussian and premultiplied source-over reference
  has mean error .27–.40 on an 8-bit channel. `artifacts/scroll-glass-validation/metrics.json`
  also records unchanged sharp central/bottom pixels, content-vs-parent sampling,
  mirrored edge discrimination, 1×/2× density, resize, rounded clipping, two
  slots, rapid changes returning to exactly the initial image, invalid-slot
  recovery preserving the native framebuffer, and repeated destruction. Its
  frozen fixture binary is `08fbfdcd5f1a00e63fe3f3ee6a93351656bbc9762a8c3e5d86d6b9619f2586c7`.
- `tests/settings_scroll_ui.py`: 11 native captures and state checks in
  `artifacts/settings-scroll-ui/run-20261208-180050-fxali2jg/` prove both moving
  content bands, unchanged opaque title/button pixels, exact sidebar scroll-back,
  successful visible-toggle interaction, an inert covered enabled toggle, and
  a working popup selection. Application binary:
  `fe3be59e277ab1e9ea608fefb4399eac6ed22474beb08b868c6581ea93b3daf5`.
- Eight actual Tahoe Appearance/Control Center light/dark top/bottom captures
  passed in `artifacts/settings-render-ui/run-20261208-175906-2jcf7oaa/`. Direct
  inspection and `scroll-comparison.json` compare against the former hard-clip
  version: the intended top band changes, while content below it differs only
  .009–.042/255 from RGBA8 intermediate rounding. Details are in
  `artifacts/scroll-glass-validation/NATIVE_REVIEW.md`.
- The full 32-frame Settings interaction/persistence regression passed again in
  `artifacts/settings-window-ui/run-20261208-180106-q9lvl7ed/`; the 95 main tests,
  main all-target Clippy and independent GPU-fixture Clippy also passed.
- Final search-chrome source corrections add the three shadows, original gray
  tint/outline, text insets and Golden's y61/29-point capsule. Binary
  `b60d8432976fcfb433c08c6810fcb135e3d71c0e70ec23e5af52f17d6307e2e0`
  passed the eleven scroll/input assertions again in
  `artifacts/settings-scroll-ui/run-20261208-180747-ez1z1oez/`. Its optional
  `--record` output is a decoded 13.11-second H.264 recording of only the owned
  Settings child on private Xvfb; events and screenshots carry UTC and host
  elapsed timestamps. Recorder-launch time has a small encoder-startup offset,
  so these timestamps are not claimed as exact video PTS or a Windows motion
  comparison. The same binary passed eight Golden Gate Appearance/Control
  Center light/dark/top/bottom captures in
  `artifacts/settings-render-ui/run-20261208-180749-0yqys4lc/`, including measured
  740×690 window and x231 sidebar split. Golden's content blur was visually
  inspected; a separate Golden sidebar-scroll input test remains unperformed.

This closes the implementation gap for these scrolling layers. It does not
close the separate whole-app four-theme, native compositor, font/pixel parity or
other desktop/application requirements in this ledger.

## Built-in Finder integration (2026-12-08)

The full original contract and source measurements remain in
[FINDER_FIDELITY.md](FINDER_FIDELITY.md). This round implements a Tahoe-first
portion of that contract in `finder_model.rs`, `finder_window.rs`,
`finder_content.rs` and `finder_preview.rs`. `native_surface.rs` and
`native_capture.rs` support its native windows and actual framebuffer captures.
The other original Finder themes and complete Tahoe parity remain open.

The shell catalog now contains `wacos-finder.desktop`. The Dock's leading Finder
item, Downloads and Trash route to this built-in application; pinned external
file managers keep their own identities, icons and launch paths. Finder retains
the source's always-running Dock indicator (`shell/src/dock.rs:2254`), including
when no Finder window is visible. `--finder PATH_OR_URI` opens a separate native
Finder window. Windows have independent browsers/tabs; closing one or its last
tab does not close the desktop. GL resources are destroyed while the context is
current. F12 output is `finder-WINDOW_ID-NNN.png` under `--capture-dir`.

Implemented interaction paths include the Tahoe toolbar/floating sidebar,
icon/list/column/gallery views, native window controls, separate windows and
tabs, back/forward/up, typed Go to Folder, sorting, hidden-file visibility and
multi-selection. Columns distinguish selecting a folder to preview its child
from explicitly entering that folder. Tab state retains location, history,
view, scroll and selected URIs during the process. These states are not yet
saved across application restarts.

The GIO model reads metadata on a cancellable background worker. Bounded batches
and request generations prevent a superseded navigation/search from replacing
the current folder. Discovery requests fast MIME metadata rather than content
sniffing and never launches a file or reads its contents. Search is recursive
filename search within the current folder, with the source 250 ms debounce and
3,000-result cap; symlink directories are not traversed. The additional Linux
limits are 50,000 entries per folder, 100,000 scanned search entries and a bounded
directory queue; truncation and unreadable locations are reported. URI identity
remains case-sensitive on Linux. Unsupported `trash:///` or other URI services
return actual errors rather than a decorative empty folder.

A separate GIO monitor watches the active folder nonrecursively, suspends while
searching, and debounces changes for the source's 150 ms. It wakes the native
viewport when idle. Same-folder refresh preserves the visible snapshot until
the read finishes and retains selection by URI; watch failure is reported and
manual refresh remains available.

File changes run only after explicit UI actions and use a shared bounded worker
queue. The implemented actions are folder creation, inline rename, regular-file
copy to a local directory, move without overwrite or cross-filesystem fallback,
and GIO Trash. Copy writes an owned temporary file then publishes it without
clobbering an existing target; directory and symlink copy are rejected before
the operation begins. Multi-file partial completion is reported with the actual
completed items. Trash has no permanent-delete fallback. Copy/cut/paste currently
publishes real URI text to the desktop clipboard and accepts a paste only when
the returned text matches the shared Finder file selection; copy/cut operation
type remains internal to Finder. Native `text/uri-list` and
`x-special/gnome-copied-files` MIME interoperability remains missing.
New Folder now follows the source's immediate unused-name creation and inline
rename. Every candidate uses exclusive mkdir, avoiding the original check-then-
create race. A reload selects/reveals the new entry in the originating tab and
location; cancelling rename preserves the directory. The GoTo sheet now loads
six directory candidates asynchronously, supports arrows/Tab/Enter/click, and
validates directory or file targets before navigating. Invalid paths keep the
sheet/input; a file target is revealed/selected in its parent. Its source fixed
panel paints five rows; Linux scrolls the list when the sixth is selected.
Native light/dark interaction validation is recorded in the follow-up below.

Quick Look currently opens local image/text previews with bounded reads. It
uses the source 240 ms quartic opening and 190 ms quadratic closing, source-icon
position when available, image zoom/pan and text scrolling. The capability does
not extend to PDF pages, Office documents, audio/video playback, image rotation,
full source preview navigation or all theme-specific HUD states.

Validation completed at this integration stage: ten `finder_model` tests cover
real temporary-directory metadata, hidden/symlink handling, history, tabs,
selection/sorting, columns, search limits, stale requests, no-overwrite file
operations and idle directory-monitor refresh. Library Clippy passed with
warnings denied. The integrated suite also passed 93 library, 21 binary and one
integration test (115 total). These are functional checks; they do not establish
Windows visual or animation equality. `tests/finder_ui.py` is the reproducible
native validation entry point, with private Xvfb/D-Bus/configuration, a frozen
binary, application F12 captures and file-action read-back under
`artifacts/finder-ui/`. The light full run, dark visual run, native-menu clipboard
follow-up, corrected-material captures and motion recording have passed; each
retains its actual build hash and covered scope in [FINDER_FIDELITY.md](FINDER_FIDELITY.md#verified-native-baseline--2026-12-08).

The initial native-material build is `50687e358619db54599675093e38ec27feb76793a64f407019648f6afd69a298`.
Finder uses a separate native frost mode: source16-physical-pixel blur,
saturation1.65, the rounded8-bit gray face, application tint, soft reflection
and the original continuous-corner inner/outer rim. Reduced transparency uses
the source face alpha.97. The List header uses the same tinted content color.
The [20-scene GPU fixture](artifacts/glass-validation/metrics.json) independently
checks colors, mirrored edges,2× physical blur width, rim and cache isolation.
Its source-color mean error is at most.141/255; existing Shell scenes have only
sparse differences up to2/255 (mean at most.000162/255), not bit-identical output.
The supplied backdrop is still wallpaper; this does not establish live native
compositor capture or exact Direct2D BALANCED rasterization/kernel equality.

Remaining Finder scope includes native file clipboard MIME interoperability, recursive
directory copy, Trash restore, complete item/background context menus,
drag/drop and drag auto-scroll, open/save picker integration,
tags/smart locations and whole-computer indexing, full volume/sidebar management,
per-window/session persistence, and all remaining Quick Look formats/actions.
Source thumbnail/icon fidelity, grouping and all view-option details, complete
toolbar/menu behavior, other three themes,
native compositor shadows/backdrop/Wayland behavior, exact font/rasterization and
frame-by-frame motion comparison also remain open. This round does not complete
the built-in Finder contract or the overall desktop objective.


### Finder navigation and New Folder follow-up

Navigation follow-up build:
`8c824cd237cbb5fc21e6a11bd5b7623e74c21affeac87ab6228389f34869866a`.
The 2026-12-08 follow-up passes 99 library, 26 binary and one integration test
(126 total), formatting and all-target strict Clippy. The new tests exercise real
temporary paths, stale background replies, UTF-8/non-UTF8 URI identity, symlinks,
exclusive concurrent directory creation, real egui text/arrow/Tab/pointer events,
and selected-item visibility across all four views. Environment expansion is
one pass and never invokes a shell; suggestion identities bypass re-expansion.

Failed rename preserves the typed name and original selection. New-folder input
stays modal through asynchronous creation/reload until the inline editor is
ready. Explicit root-Dock navigation discards the reused child window's previous
path/rename/preview UI and releases its text focus. Already submitted operations
retain their origin; their selection/reveal completion cannot target a different
tab or directory. Native validation for these changes is recorded in
[FINDER_FIDELITY.md](FINDER_FIDELITY.md), separately from the earlier material build.

The GoTo source surface and row geometry are ported, but exact font parity is
not established. `WACOS_FONT_BOLD` can supply a preferred bold face; the available
fallback uses Liberation Sans Bold and Noto Sans CJK Bold, including for the
source semibold heading. Native file clipboard MIME and the rest of the full
Finder/desktop contract remain open.


Native input defect found in that build: the pinned winit 0.30.13 X11 backend emits
an Enter-generated CursorMoved without synchronizing its own cached cursor
position. A subsequent single motion back to the old cached point can then be
suppressed, leaving egui's button coordinate stale. The native test reproduced
this with root/child focus transitions; two distinct motion samples establish
the correct coordinate and allow Finder's editor-cancellation behavior to be
verified. That build did not patch the dependency. The follow-up below fixes this exact
Enter/motion cache defect; broader native-input fidelity remains in scope. It is not evidence of a
Finder mutation occurring at the wrong location, nor a claim of complete input
parity. See the exact-source and event-log record in FINDER_FIDELITY.md.


### Cursor cache, context menus and rename undo follow-up

The existing winit 0.30.13 version is now supplied as a provenance-checked local
path dependency with one X11 Enter-handling correction. Its shared cursor cache
is synchronized before dispatching the corresponding CursorMoved event; callbacks
run after releasing the lock. All other published files and dependency edges are
preserved. [Patch inventory and source diff](vendor/PATCHES.md) and the independent
[direct-pointer baseline comparison](artifacts/finder-ui/pointer-cache-comparison-20261208.json)
record an actual old-build failure and patched-build pass using the same single
motion path, with no intermediate pointer movement workaround. This establishes
the reproduced cache defect's correction, not every native input/DPI combination.

Content right-click now applies original selected/unselected/blank rules, retains
multi-selection and changes focus to the clicked member without moving its Shift
anchor. Column context resolves the clicked ancestor or prefetched child before
building the request. Shift+F10 uses the selected item's location. Menus follow
source item/background/Trash ordering; available actions dispatch through actual
Finder/GIO operations. Unsupported archive, duplicate/alias, tags, info, Open With,
share and Trash restore/permanent-delete actions remain disabled with reasons.
The egui popup presentation is an interim Linux rendering; original native menu
icons, exact font/shadow/geometry parity and complete accessories remain open.

Rename undo now uses a per-window 30-entry history. Only successful recorded
renames enter it; restoring an exact previous URI supports non-UTF8 filenames,
requires the same parent and uses the existing native no-replace operation.
A successful queue submission consumes the undo entry even if the subsequent
operation collides, matching vistas.rs::undo. Queue rejection leaves history
untouched. Trash adds an unavailable restore boundary, including partial success,
so Ctrl+Z cannot unexpectedly skip a newer Trash action and rename an older file.
No copy/move/new-folder undo or redo is claimed. Source Ctrl+Z is active outside
text editors; the current partial action toolbar also exposes rename undo near
Refresh while the original app menubar integration remains incomplete.

Three new history tests use actual temporary files to verify exact name recovery,
collision preservation, same-directory restrictions and the 30-operation bound.
Three actual egui pointer tests verify context selection, disabled-modal input,
keyboard invocation and ancestor/child column scope. The integrated 132 tests
(102 library,29 binary,1 integration), formatting and strict all-target Clippy
passed before native menu validation. Native evidence is appended separately to
FINDER_FIDELITY.md with each actual build hash.

The native multi-selection regression exposed a separate input defect: egui's
global double-click count can classify rapid clicks on different files as a
double-click. The old candidate opened the second file through its real GIO
handler, stealing the subsequent context click. The isolated fixture now installs
its own MIME handler and records launches, so this failure is asserted directly
without relying on focus changes or increasing the time between clicks.

Candidate `e664cdb59f99c91025d0f0c3894a0e3e3ee50dd6631e36f074332260fc3f8faf`
replaces that file-item check with consecutive primary-click pairs scoped to
URI, tab, directory, elapsed time and pointer distance. It handles `a → b → b`
without depending on egui's global triple-click count, and avoids applying the
selection toggle again on the second click. Ctrl-double-click on a directory
opens a new tab; Shift without Ctrl extends selection. Context clicks, keyboard
navigation, disabled/focus-lost content and unrelated clicks break the pair.
The existing popup outside-dismissal behavior was retained after tracing proved
it was not the cause; temporary instrumentation was removed.

The final code suite passes 135 tests (102 library, 32 binary, one integration),
including actual egui event sequences for all four Finder views and a popup
multi-pass/dismissal check. Formatting, all-target strict Clippy and the locked
offline build also pass. Native launch-log/menu evidence is tracked separately
in FINDER_FIDELITY.md.

The same candidate then passes the complete light native context/undo flow
([47 captures and actual file/clipboard/terminal checks](artifacts/finder-ui/run-20261208-201637-rt86_3d9/results.json))
and the dark selection/menu flow
([11 captures](artifacts/finder-ui/run-20261208-201709-i35vrglt/results.json)).
The light run verifies all four views' actual menu Rename, no-overwrite rename
undo and its Trash boundary, text Quick Look, disabled actions, copy/move/paste,
multi-selection, folder creation, new tabs, real size sorting, hidden-file
operations, native path-clipboard read-back and an owned terminal's working
directory. Both runs record no unintended file-handler launches. The sole live
development preview was updated to this exact executable and left open.

That source audit also found global `double_clicked()` call sites in Apps
(`spotlight.rs`) and the Finder/Settings title bars. Their follow-up correction
and independent native validation are recorded below; the file-item fix alone
did not establish correct double-click handling throughout the desktop.

### Custom menus and remaining rapid-click corrections

The Finder menu now uses custom source-derived layout and painting: measured
190–380-point widths, Tahoe 24-point rows/11-point separators, 5-point padding,
12-point cards, 8-point highlights, the original icon/check/text columns and
tag-dot geometry. Keyboard arrows skip disabled rows and wrap; Right/Enter/Space
open submenus, Left/Escape leave a child before cancelling the root. Submenus
use the original 140 ms opening and 260 ms closing delay. Choosing an action
blinks the highlight off/on for 50+50 ms, dispatches once, and fades for 160 ms
with the source cubic curve while the underlying application accepts input.
Outside secondary clicks retire the old menu before current-geometry hit
testing, including a press/release delivered in one frame after modal content.

Menu material samples the actual current application framebuffer through a GPU
copy before painting its own shadow/card. A dedicated renderer recomputes blur
in reusable textures, refreshes nested-menu backgrounds and reallocates on
resize; wallpaper and native-sidebar caches remain separate. The source menu
face and vidro::borda parameters are used directly, with light shadow sigma6.5,
offset2/alpha.39 and dark sigma7.5, offset4/alpha.29. HostBackdropBrush itself is
a Windows compositor service without an exposed kernel here: the menu's
16-physical-pixel Gaussian is an explicit Linux adapter, not proof of identical
Windows blur. Current popup clipping/placement is within the application
viewport; cross-window/monitor/Dock integration remains open. Actual repository
SVGs and explicit vector fallbacks provide icons, but the unavailable Segoe
Fluent Icons font and exact typography/rasterization parity remain unresolved.

The [31-scene GPU verification](artifacts/glass-menu-validation/metrics.json)
checks actual UI sampling, image orientation, cache refresh, resizing, 2x DPI,
nested-menu sampling, fading, shadow geometry and border colors against an
independent Pillow reference. Menu body MAE is .0426–.166/255; incorrect static
wallpaper, doubled DPI blur and stale/omitted parent inputs are rejected by
explicit negative comparisons. The previous 20 Shell/native-frost scenes are
pixel-identical to their saved baseline. This is evidence for the implemented
Linux material, not a full Direct2D/HostBackdrop visual-parity certificate.

Apps now follows the original first-click-select/next-click-open rule without
egui's cross-widget double-click shortcut. A separate title-bar pairing helper
requires consecutive clicks on the same native viewport/target, near the same
screen point and within the time threshold; unrelated clicks, drags and focus
loss interrupt it. Complete press/release pairs delivered in one native frame
are retained in order, so slow frames neither lose a valid title double-click
nor turn an Apps selection into an accidental cross-item launch. The threshold
currently follows egui input options; reading desktop-environment double-click
preferences remains open.

Native testing of the initial custom-menu candidate also exposed two timing
defects. The menu now paints known submenu geometry on its registered layer in
the opening frame, bypassing egui Area's invisible sizing UI. Timed actions
advance before Finder routes new keys, so an already-expired highlight blink
cannot swallow the next Ctrl+L. A delayed frame dispatches the captured action
once and preserves the original fade deadline. Real egui regression tests
reproduce the invisible first submenu frame and batched native clicks, and a
600 ms clock jump verifies the action/fade lifecycle.

Candidate `96380a891b92a74ff43cf4d9159f98adeb700853923cf1023fca702c80ab23c7`
passes 153 tests (102 library, 50 binary, one integration), formatting,
all-target strict Clippy and the locked offline build. Its independent
[native pointer run](artifacts/native-pointer-ui/run-20261208-205459-yz39aapp/results.json)
passes all eight cases under an owned KWin/Xvfb session: Finder/Settings reject
content-to-title and distant-title pairs, accept a genuine 100 ms double-click
for maximize/restore, and Apps grid/list select across items before launching
the selected fixture application exactly once. The earlier baseline and failed
intermediate candidate remain saved for comparison.

The same build passes the
[menu input run](artifacts/finder-ui/run-20261208-205501-x7xq04u9/results.json):
19 captures verify keyboard wrap/disabled skipping, child-menu visibility and
Escape priority, outside-click consumption, secondary-click retargeting and
actual Copy Paths followed by Go To and editing. Its 60 fps recording is
decodable; recording frame rate alone is not an animation-performance claim.
Broader native Finder evidence is recorded in FINDER_FIDELITY.md; the full
Finder and desktop scope remains unchanged.

This candidate was not promoted to the live preview. The subsequent short
actions and extras runs expose missed input after menu selection: the first
context Rename can miss Ctrl+A and retain the previous extension, and choosing
Sort → Name could swallow the following Ctrl+L. These failures remained open
despite the earlier input/pointer successes and led to the timing investigation
below. The live preview was kept at `e664cdb5…` during that investigation. The
interrupted long run, without a completed results file, is not counted as a pass.

### Menu rendering cost and source exit ordering

The [native timing trace](artifacts/finder-ui/run-20261208-211255-9n77s5qi/menu-timing-summary.json)
measured roughly 300 ms per menu GPU callback. Capturing the UI was followed by
two full-window 97-tap Gaussian passes for every menu on every frame. This was
longer than the entire blink/fade interval; a separate immediate-viewport
fixture confirmed that the child repaint timer itself kept running.

Captured menus now compute only the sampled rectangle and the complete
convolution halo. Textures retain full resolution, original coordinates and
mirroring at the actual window edges. Adjacent Gaussian taps are combined by
linear texture filtering with precomputed normalized weights, retaining the
same discrete kernel; larger kernels retain the original shader path. Static
Shell and native-frost rendering retain their original path. Menu composition
also keeps its unclipped viewport geometry and clips fragments instead, fixing
the stretched card/shadow when the expanded viewport crosses a window edge.

The [final GPU verification](artifacts/glass-menu-final-validation/metrics.json)
passes 35 scenes plus four full-kernel comparison scenes, including all four
edges, fractional 2x geometry, movement, refresh and cleared previous positions.
The previous 20 Shell/native scenes are pixel-identical. The only comparison
differences are 20 pixels in the original 2x menu and 16 pixels in the new 2x
edge scene, each at most 1/255 per channel. Strict zero-difference results are
retained separately; the final comparison explicitly allows this one-unit
texture quantization, without relaxing the independent material reference.

In the same isolated 1000x700 child on software Mesa,
[frame-time medians](artifacts/glass-menu-performance/summary.json) improve from
262 to 33 ms for one menu and from 579 to 58 ms for two. These are fixture
measurements, not a 60 fps claim for the complete application; cold fixture
initialization and other host workloads are documented with the raw logs.

The source's `blink()` explicitly draws off, waits 50 ms, draws on, then waits
50 ms. The port now requires both phases to submit a visible layer before
their respective waits. `fade_out_async()` starts its 160 ms opacity animation
after blink returns, so the port starts fade at actual action dispatch, even
after a late frame. It neither backdates the fade nor restarts it on subsequent
frames. Real egui regression tests verify both visible phases after a 600 ms
gap, one action dispatch, full initial fade opacity, intermediate opacity and
the fade endpoint. Native movie verification is tracked in FINDER_FIDELITY.md.

The resulting application `2fbd5dd4c9024b215fc44e961ef0b636dd609ca7b05f7f05be3a59172b276372`
passes 154 tests (102 library, 51 binary, one integration), formatting and strict
all-target Clippy. Its [20-capture native input run](artifacts/finder-ui/run-20261208-213453-ksxvfuyx/results.json)
and [23-capture file-action run](artifacts/finder-ui/run-20261208-214737-w2qhe0yq/results.json)
verify the actual menu/keyboard interactions, four-view rename, Quick Look,
rename undo/collision handling, private Trash and content-preserving copy/move.
The [recording analysis](artifacts/finder-ui/run-20261208-213453-ksxvfuyx/menu-motion-analysis.json)
now proves the visible off/on blink but still has only one intermediate fade
state. The continuous-fade gate remains **failed**; no timing threshold was
relaxed, and no complete visual/motion parity is claimed.

After those functional checks, the sole development preview on `:0` was updated
to this exact executable and left open so the current menus and interaction
work are visible. PID `2121560`, one visible `WacOS Linux` root window and an
empty application log were verified. This is an iteration preview with a known
fade-smoothness limitation. Further rendering optimization, exact font/glyph
work, broader popup/compositor behavior and the remaining desktop/app fidelity
requirements stay in scope.

### Menu group opacity and scroll rendering follow-up

Source `ctxmenu::pump_for` discards input during the selected row's blink. The
owner previously allowed an outside secondary click to move that still-blinking
menu into the dismissed list, where its eventual selected action was ignored.
Retargeting now requires an idle menu and respects an earlier actionable leaf
release in the same raw event batch. Both real-egui regressions fail on the old
code and pass after the correction; normal idle right-click retargeting remains
covered. [Failure and fixed evidence](artifacts/menu-blink-retarget/baseline.json).

The source animates each menu level's complete composition root. Fading the
card, selected row, icons and text independently changes their overlap colors.
The port now draws each fading menu into a transparent premultiplied layer and
applies opacity once to the completed layer. Its blur reads the parent
framebuffer before painting into a separate layer framebuffer. Each Area pairs
its own begin/end callbacks, so a later child captures the already composed
parent. Fully opaque menus keep the direct rendering path. The layer is prepared
when opening the first menu, avoiding shader creation at the start of its short
exit animation; failed or cancelled pairs restore the parent without compositing
stale pixels.

Further menu-shadow shortcuts and fixed-kernel unrolling were measured and
rejected because they brought no timing benefit; the unrolled variants were
slower. [Prototype measurements](artifacts/menu-shadow-prototypes/README.md).
The corrected fixture uses the full client canvas, whereas the earlier timing
fixture had an eight-point CentralPanel inset. Neither fixture is the complete
native Finder application or a guarantee of 60 fps.

The actual Finder also renders two scroll scenes every frame. With its content
and sidebar geometry, those scenes added approximately 24–30 ms in the measured
software-rendered fixture. Their Gaussian now combines adjacent linear-filtered
samples while retaining sigma 12 DIP, the full discrete kernel, premultiplied
RGBA, full-size textures and mirrored boundaries. The 2x radius of 72 is fully
represented; radii above 256 retain the original shader instead of truncating.
Independent f64 tests cover fractional density, odd-radius tails, repeated
mirror crossings and the larger-kernel fallback.

The [recorded comparison](artifacts/finder-scroll-prototypes/README.md) includes
both 1060x680 and 1000x680 client sizes. In the latter, a clean repeated run
measures 56.24→45.83 ms for one menu and 83.53→71.24 ms for two. An earlier run
overlapped compilation and remains explicitly marked as disturbed. Ten paired
pixel comparisons at 1x, 1.25x and 2x differ at only two or three pixels each,
by at most 1/255 per channel.

The [independent scroll GPU regression](artifacts/scroll-glass-paired-validation/metrics.json)
passes all 20 scenes with its original thresholds, including source-order
composition, changed content, changed parent, mirrored edges, resize, rapid
reuse, error restoration and 2x density. Sharp regions and returned original
scenes remain pixel-identical. Fixture SHA256:
`18063d38c36e0628af9dc2b477564fd84675c0dae79437303aee9c60c29ee6f6`.

The new menu-layer fixture renders 34 scenes with real egui glyphs, selected
rows, translucent icons and the production glass card. Its first one-byte
half-opacity comparison [fails and remains retained](artifacts/menu-layer-validation/metrics.json):
one edge pixel and four changed-background pixels differ by 1.5/255 from the
unrounded half-full-plus-half-background identity. A separate four-scene
[probe](artifacts/menu-layer-probe/metrics.json) reads identical layer RGBA
bytes for full and half opacity. The float32/UNORM8 conversion and blend model
then reproduces all 30 sampled results (90 RGB channels) exactly. An offline
exhaustive check over 8,421,376 legal single-channel inputs gives the same
1.5/255 bound; the [derivation and reproducible calculation](artifacts/menu-layer-probe/quantization-analysis.json)
are preserved rather than treating the difference as an unexplained tolerance.

[Reanalysis of those same 34 captures](artifacts/menu-layer-validation/metrics-quantized.json)
passes the derived unrounded bound. It is explicitly a reanalysis, not another
GPU run. The old per-element fade has a 72/255 counterexample. Zero-opacity,
layer reuse, background refresh, two sequential menus, overlapping child
capture and framebuffer recovery after failure/cancellation remain exact.
The fully opaque direct path agrees with the grouped path within 1/255.

Combined application `f05bd0811b1f978fdd9d3074d10707e84af0b2bec0841b593196d38c6dfd8bc3`
passes 160 tests (102 library, 57 binary, one integration), formatting, strict
all-target Clippy and build. Its [native input regression](artifacts/finder-ui/run-20261208-221930-o3grwrpn/results.json)
passes 20 captures with process exit 0 and removes its owned fixture. The
[strict movie analysis](artifacts/finder-ui/run-20261208-221930-o3grwrpn/menu-motion-analysis.json)
still **fails** the continuous-fade gate: the off/on sequence is visible but
the pale card has only one qualifying intermediate tint. The high-contrast
[selected-row samples](artifacts/finder-ui/run-20261208-221930-o3grwrpn/menu-motion-highlight-values.json)
now show two intermediate colors at .6333/.7000 seconds, compared with one in
the previous preview; that improvement does not waive the existing gate.

The sole real-display preview was updated to this exact executable and left
running: PID `2233058`, one visible `WacOS Linux` root window, log empty.
[Runtime identity](artifacts/menu-group-scroll-candidate/live-preview.json)
records the verification. It remains an iteration preview with incomplete
fade-smoothness acceptance and the broader original desktop/app scope open.

### Independent Finder repainting — same Rust/egui renderer

Candidate `0be51c9407db93d5fe34bdcbab1b1f352ff66d403306b6cf83a0545812e498bc`
uses deferred native Finder viewports within the existing egui/eframe framework.
The root still registers every live viewport, but a child redraw runs its own
UI without also redrawing the root and other Finder windows. Shared state uses
normal `Send + Sync` constraints; weak callback references avoid a context/state
ownership cycle. Watchers wake their child, root appearance changes wake every
Finder, and root-mediated clipboard responses wake the original requesting
window. Closing a child preserves the shared GL resource cleanup path.
Settings remains an immediate viewport; this is not a framework migration.

The [frozen build checks](artifacts/finder-deferred-candidate/checks.json) pass
164 tests (102 library, 61 binary, one integration), formatting, strict
all-target Clippy and build. The [native input run](artifacts/finder-ui/run-20261208-224308-c7jjtiwd/results.json)
passes all 20 captures with exit 0. Its unchanged [strict movie analysis](artifacts/finder-ui/run-20261208-224308-c7jjtiwd/menu-motion-analysis.json)
now **passes**: highlighted/off/on/exit states are visible and the card has two
intermediate tint levels, 247.5 and 250.0, between 245.33 and 252. This evidence
comes from the uninstrumented frozen executable. It establishes the visible
sequence in this private recording, not exact 50/50/160-ms timing, sustained
60-fps application rendering or complete original motion fidelity.

[Stable native menu captures](artifacts/finder-deferred-candidate/native-image-comparison.json)
retain the previous rendering: Copy-hover is pixel-identical, and the nested
Sort capture differs by at most one channel unit. Startup thumbnails and editor
carets are asynchronous; their separate comparisons are diagnostic, not
equal-state visual gates. Both stable menu images were also visually inspected.

The new [two-window lifecycle run](artifacts/finder-ui/run-20261208-224450-1ozx6van/results.json)
observes both directory watchers, root-driven appearance synchronization,
continued updates after one window closes, and root survival after the last
child closes. While waiting for changes it reads only the private Xvfb screen;
it sends neither input nor F12, which could otherwise conceal a missing wakeup.
Both watchers update in about 0.37 seconds; the surviving window updates in
about 0.34 seconds. Cold appearance synchronization takes **5.61 seconds** and
remains a performance gap. The earlier baseline run with a newly authored
three-second readiness limit [retains its partial-update failure](artifacts/finder-ui/run-20261208-223943-014ugphr/failure.json).
Only this readiness wait was raised to ten seconds; the animation gate and
native input rhythm were not relaxed. The partial update does not establish a
lost-repaint defect or prove that deferred scheduling fixed that earlier result.

The [baseline frame profile](artifacts/finder-frame-profile/baseline-analysis.json)
identifies menu and scroll Gaussian callbacks as the largest measured warm
costs; root-exclusive UI was already small. Instrumented runs are diagnostic
CPU wall-time spans, not isolated GPU execution measurements or motion
acceptance. Static native frost already caches its warm result; the subsequent
cold-kernel optimization and its separate validation are recorded below.

The [matched diagnostic comparison](artifacts/finder-frame-profile/comparison.json)
records 261→38 root updates over the full input flow while Finder updates remain
261→260. No root update occurs during the candidate's selected action through
menu disappearance. Its actual child UI start intervals have a 47.31-ms median
(eight intervals), versus 60.69 ms (five) in the baseline. Menu and scroll
callback medians remain essentially unchanged. The deferred UI callback does
not include later rendering/swap, so it is not compared directly with the old
complete immediate call. The unmeasured remainder includes later meshes,
driver/swap work and scheduling; no fixed vsync or timer delay is inferred.
Both diagnostic traces have no dropped records and exclude screenshot/flush
frames from warm costs. This single-run comparison is separate from the
uninstrumented animation acceptance above.

The same frozen production candidate passes [23 native file-action captures](artifacts/finder-ui/run-20261208-225109-spdetupp/results.json)
and [eight Dock-return captures](artifacts/finder-ui/run-20261208-225232-8w3hqjp0/results.json),
both with exit 0. These cover the actual root clipboard bridge for Copy/Paste
and Cut/Paste, collision protection, four-view menu Rename, Undo/Trash barriers,
loaded text Quick Look, and returning to the existing Finder with Go to Folder
and inline-editor state cleared. The tests use their own Xvfb, D-Bus and
temporary fixtures, all removed after execution.

At this checkpoint the wider native-pointer suite is **not fully passing**: the candidate's
[current run](artifacts/native-pointer-ui/run-20261208-225313-xg69ncb4/results.json)
passes seven of eight cases, with Settings' genuine title double-click failing
to maximize. All three Finder cases and both Apps cases pass. Repeating the
unchanged suite on frozen previous build `f05bd081…` produces
[the same seven passes and Settings failure](artifacts/native-pointer-ui/run-20261208-225440-xlwgjr43/results.json).
Settings, title-pairing and root menu source files are identical between those
builds. The failure screenshot shows the root in front with its File menu open;
the script's issued-click log alone does not establish actual event routing or
the cause. This remains an input/focus investigation, not a completed pointer
regression or a demonstrated defect introduced by deferred Finder scheduling.

### Settings native geometry feedback correction

The [combined native/egui trace](artifacts/input-routing-diagnostic/GEOMETRY_FEEDBACK.md)
then establishes the cause. The initial native position is temporarily 0,0
before the WM finishes placing Settings at 240,68. Returning each observed
position as the next `ViewportBuilder` request creates a repeating movement
loop: 724 builder/observation records, with all 723 subsequent builder values
matching the preceding observation. Independent X11 geometry samples confirm
the window actually moves between those two locations. In the traced failing
double-click, both releases reach the Settings title response and are accepted
as clicks, 94.861 ms apart; their screen-coordinate origins differ by 249.447
pixels, so the unchanged six-pixel pairing limit correctly rejects them.
This does not establish cross-window event forwarding. The earlier candidate
screenshot has File open, the frozen predecessor has Settings in front, and
the combined trace has Edit open; those observations are kept distinct.

Candidate `214c55fb13ec1640f32eb09ffdbfec7b908ce23cd39909aff2a4addf61ffe1a8`
changes only Settings geometry relative to `0be51c94…`. Its viewport keeps one
creation request per open lifetime. Native observations update the current
outer position and client size for persistence/reopening but do not generate
new move/resize requests. Closing clears only the creation request; reopening
uses the latest observations. Finder drawing, deferred scheduling and title
click pairing are unchanged. [Build and CPU checks](artifacts/settings-geometry-candidate/checks.json)
pass 167 tests (102 library, 64 binary, one integration), formatting, strict
all-target Clippy and build. Three additional tests use actual egui builder
patching to reproduce the old feedback commands and verify their absence,
native move/resize/maximize/restore observation, and outer-position/client-size
handling on reopening.

The frozen corrected executable passes [all eight original native pointer cases](artifacts/native-pointer-ui/run-20261208-230652-bs_97mrh/results.json)
with their original click rhythm, exit 0 and 16 native screenshots. Settings now
maximizes and restores on the genuine pair, while negative title cases and
Finder/Apps behavior still pass. The separate [native geometry scope](artifacts/native-pointer-ui/run-20261208-230744-vgxspez6/results.json)
checks stable centered startup, an actual X11 move/resize to 80,90 / 900x650,
saved client dimensions, closing Settings without closing the root, and
reopening at that same geometry. Each target is followed by one second of
passive X11 sampling with no input or F12; any observed bounce fails. Both runs
use private KWin/Xvfb and temporary fixtures. The restored Settings and first
Apps images were visually inspected; the latter has no open popup in this run,
which is not a blanket claim about every earlier root-menu observation.

[Source provenance](artifacts/settings-geometry-candidate/source-provenance.json)
compares all Rust source files against the validated deferred candidate: only
`settings_window.rs` changed. Finder's input/action/lifecycle/Dock and strict
movie evidence therefore remains explicitly attributed to `0be51c94…`; those
recordings are not relabeled as new runs of the final `214c55fb…` executable.
At that checkpoint the sole real `:0` preview was the latter, with PID `2383740`,
one visible `WacOS Linux` root and an empty log. Its actual `/proc` executable
hash matches the frozen tested build. [Runtime identity](artifacts/settings-geometry-candidate/live-preview.json).
Cold appearance latency and the remaining original desktop/app/interaction
requirements remain open; these focused passes do not complete the full goal.

### Static native frost and Settings material correction

[Validated build](artifacts/native-frost-candidate/validation.json) `ad5bdf90a2708186c8c449a299321f564baa130a31a8e381ea84aaab6656799a`
extends equivalent paired Gaussian sampling from captured menus to static native
frost. It keeps the full-resolution RGBA image, physical blur width, finite
support, mirrored edges and cache invalidation. Up to radius 256 uses 129 `vec2`
kernel entries; larger radii retain the original full-tap fallback. Ordinary
static Shell glass retains its previous sampling path. The
[adoption assessment](artifacts/static-frost-prototype/adoption-assessment.json)
combines ten original scenes with four corrected harness scenes: native-only
passes all 169 checks under the retained one-unit RGBA8 bound, including radius
256, radius-300 fallback, fractional/2× DPI, alpha edges, updates and valid resize.
Strict nonzero differences and earlier harness failures remain in the reports.
The broader Shell experiment reaches two units after saturation and was rejected;
its tolerance was not increased. This establishes finite-kernel equivalence
within measured quantization, not exact Direct2D BALANCED rasterization.

Tahoe Settings now selects this same source native material with its own
radius-19 panel, `(7,7,side_w−1,floor(H−7))`. The
[source mapping](artifacts/settings-native-frost-correction/source-mapping.md)
documents saturation 1.65, quantized face, application overlay and native rim;
reduced transparency raises face alpha to .97. Its former Shell refraction/tint
path and solid reduced-transparency rectangle no longer stand in for native
frost. Golden's solid sidebar and the separate 12-DIP content-scroll blur are
unchanged. This round's validation uses wallpaper; the existing backdrop provider
is unchanged and these tests do not establish Windows HostBackdrop equivalence.

[Fixture timing](artifacts/static-frost-prototype/VALIDATION.md) uses three fresh
processes per variant with Mesa's shader disk cache disabled. For a 1920×1080
source covering 640×600, sigma is 28.8 source pixels and radius 87: median cold
callback wall time falls from 1,532.7 to 628.7 ms; background-update recomputation
falls from 1,584.7 to 622.0 ms. These GPU-completion-synchronized callback times
include driver, allocation and lazy compilation, not application frame intervals.
Warm cached draws remain about 2.3–2.7 ms.

The [formal candidate checks](artifacts/native-frost-candidate/checks.json) pass
168 application tests, three glass-fixture tests, formatting, strict Clippy and
builds. The [35-scene GPU run](artifacts/glass-native-frost-validation/metrics.json)
passes; all nine old Shell and eleven old menu comparisons are pixel-identical.
[ES3 compilation](artifacts/native-frost-candidate/es3-compile-report.json) links
all eight programs; it is not an ES drawing test. The candidate's
[two-window lifecycle](artifacts/finder-ui/run-20261208-233926-iza6lzn4/results.json)
passes all five checks. Cold theme readiness is 3.9429 seconds versus 5.4362 for
the preceding build, approximately 27% shorter in these single runs; this is not
a steady-state benchmark or an animation-rate claim.

The [native Settings material run](artifacts/settings-sidebar-material/run-20261208-234430-3zxrd9np/results.json)
passes four startup states (light/dark, each with and without reduced
transparency), retaining twelve actual viewport captures. Real search input and
account/list removal are independently asserted before sampling. At 1×, body
mean error is .25945–.27140/255, straight inner-rim error .23232–.26466/255, and
outer-rim error .26667–.33333/255, all under the original thresholds. The
[test scope](tests/settings_sidebar_material.md) excludes curved corners, fonts,
live-backdrop integration and interactive preference transitions; the earlier
input-setup failures remain preserved. The [same oracle rejects two old native
captures](artifacts/settings-native-frost-correction/VALIDATION.md) from
`214c55fb…`, covering the former Shell material and solid reduced-transparency
fill with unchanged thresholds.

The separate [full dynamic Settings regression](artifacts/native-frost-candidate/settings-ui/run-20261208-234624-gi4bo79m/results.json)
passes with 32 native captures and an empty application log on the same `ad5bdf90…`
binary. It covers Light/Dark/Auto, accent and reduced-transparency updates in
the Shell, dependent controls, history, close/reopen/restart persistence and
Control Center menus. The [current sole live preview](artifacts/native-frost-candidate/live-preview.json)
is this validated build, PID `2513838`, with one visible `WacOS Linux` root,
matching executable SHA and an empty log. The earlier `214c55fb…` live record is
historical. These bounded material, performance and interaction results do not
complete the original application's full UI/motion/desktop requirements.

### Native Genie implementation and first real-window acceptance

The Linux candidate retains egui/eframe 0.33.3 + Glow. `src/genie.rs` ports the
original `shell/src/genio.rs` default compositor engine: 580 ms Bezier timing,
20-node Hermite projective coefficients, width-only mip levels, per-strip row
averages, one-row overlap, low-resolution-first drawing, and one final group
opacity. `src/genie_gl.rs` renders actual premultiplied window pixels rather than
an application icon or an affine shrinking rectangle. Restore hands back the
real window at 600 ms and retains the snapshot for another 320 ms.

`src/window_effects.rs` now connects real owning-framebuffer captures, worker
preparation, native overlay presentation, minimize/restore and Dock thumbnails.
It finishes the old operation before accepting a replacement, rejects stale WM
observations during native command acknowledgement, releases restored images,
and prevents old GL cleanup from clearing a newer upload. `genio=0` captures the
real thumbnail but performs ordinary native minimize/restore. The X11 opacity
lease identifies only this process's unique native window and restores the
exact original opacity property/absence; it does not change global WM settings.

The first native candidate (`576bbe67…`) exposed two real failures that unit
tests missed: the overlay took keyboard focus and its transparent background
was opaque black. The retained failure is
`artifacts/genie-native-ui/run-20261209-003407-21hgngao/`. The correction sets
ICCCM no-input hints on inactive tooltips before mapping, and requests an alpha
visual on ROOT because eframe shares ROOT's GL configuration with its children.
The [dependency patch record](vendor/PATCHES.md) describes the exact scope.

Frozen candidate
`a6d1237f4e62d67c43d8668fd6e88847c70ca567177847d8ff98a9f28d914ce9`
passes the [native single-window fixture](tests/genie_native_ui.md) under a
private, genuinely composited X11 display, private D-Bus and isolated XDG state:

| State | Actual evidence | Checks |
|---|---|---:|
| Finder, Genie enabled | [run003919](artifacts/genie-native-ui/run-20261209-003919-kycej9gq/results.json) | 9/9 |
| Settings, Genie enabled | [run004023](artifacts/genie-native-ui/run-20261209-004023-94h09bc9/results.json) | 9/9 |
| Finder, Genie disabled | [run004222](artifacts/genie-native-ui/run-20261209-004222-481u5ebv/results.json) | 5/5 |
| Settings, Genie disabled | [run004327](artifacts/genie-native-ui/run-20261209-004327-p5dua_8j/results.json) | 5/5 |

The enabled runs include independently detected nonlinear silhouettes, native
depth-32 transparent overlays, no overlay activation, real click-through to a
separate owned canary, screenshot-matched Dock thumbnails, restoration of the
same XID and exact opacity-lease cleanup. Finder's observed restore handoff was
0.6933 s after overlay mapping and retained the overlay for 0.3364 s after the
real window became normal; Settings measured 0.7662 s and 0.3197 s. These are
passive WM/compositor observations, not exact presentation times or FPS claims.

A fifth [Finder run with the private KWin defaults retained](artifacts/genie-native-ui/run-20261209-004447-qj2m_o3j/results.json)
also passes 9/9 checks, measuring 0.7024 s handoff and 0.3284 s retained overlay.
The fixture does not disable plugins or global animation duration in that run.
Its support report lists the actually loaded effects; it does not include
Magic Lamp/Squash, so this is not proof against every third-party WM effect.

The application test suite passes 115 library, 92 binary and one integration
test (208 total), including 10 new headless coordinator regressions. Locked
offline build, formatting and strict all-target Clippy pass. These do not
replace native rendering evidence. The separate [GPU fixture](tests/genie_gpu/README.md)
retains twelve strict one-code pixel-comparison failures (maximum two/three
codes); sampler/blend quantization investigations are recorded, not treated as
permission to loosen the gate. DirectComposition edge rasterization is also
not proven equal.

The candidate has **not** replaced the live `ad5bdf90…` preview. At that checkpoint, original Dock
layering was still incomplete: the source raises its separate Dock windows above
Genie, while that candidate painted Dock inside ROOT below the native overlay.
The [Dock layer audit](artifacts/genie-native-candidates/dock-layer-audit.md)
tracks the needed rendering and input work. External X11 window hooks/capture,
Wayland, multiple windows/monitors/DPI, native repeated/interrupted-operation
traces, resource endurance, all themes and the wider original desktop/app scope
remain open; these first four native states do not complete Genie or the goal.


### Independent native Dock and first-content stacking

This follow-up keeps Rust, egui/eframe 0.33.3 and Glow. A permanent transparent
Dock viewport matches ROOT's physical client rectangle and pixel density, and
calls the existing Dock renderer once. ROOT stops painting Dock after native
ownership is established. Keeping the full canvas preserves existing backdrop
mapping without cropping an opaque desktop screenshot into a fake Dock texture.
An X11 worker identifies this process's exact windows, controls bounded input
shapes and verifies relative stacking. Default plate/blank interaction does not
activate Dock; menus temporarily acquire focus and an outside-dismiss region.
The [design audit](artifacts/genie-native-candidates/dock-layer-audit.md) and
[independent fixture](tests/dock_native_ui.md) describe the limits.

| Frozen candidate and scope | Evidence | Result |
|---|---|---|
| `7c8d13f721429368808e87fa77d32ae58e0f075a8a11e6a215f6de337006d672`, basic | [run010906](artifacts/dock-native-ui/run-20261209-010906-t916z2xs/results.json) | 10/10. Actual compositor pixels in the bottom 120-pixel band are exactly equal to the `a6d1237f4e62…` baseline (maximum RGB difference 0). Depth-32 alpha, one Dock draw, managed-app occlusion, blank click-through, plate/item input, menu focus return and released dismissal region pass. |
| Same `7c8`, Genie | [run010941](artifacts/dock-native-ui/run-20261209-010941-8h31fca0/results.json) | Failed: native Dock was not above the real Genie overlay. The earlier nine Genie lifecycle checks passed; they do not substitute for the added layering assertion. |
| Same `7c8`, geometry | [run011124](artifacts/dock-native-ui/run-20261209-011124-gmktm31c/results.json), [run011524](artifacts/dock-native-ui/run-20261209-011524-ybodhjey/results.json) | First run failed because the maximized ROOT itself did not move. After fixing that fixture precondition, move/resize tracking, old-edge clearing and three hover orientations passed. Its old area-based auto-hide wait proved reveal/hide triggering only; it could stop mid-transition and does not prove the stricter final-raster condition. |
| `bd8dd1e47da33cac051f9c1cd7ff848f0aaf3eda064adcb9a573f9fd68b2e5f4`, Genie | [run012405](artifacts/dock-native-ui/run-20261209-012405-4iknnv9e/results.json) | Failed. The new first-content stack gate never received a valid Dock-above-Tooltip acknowledgement and withheld the snapshot; the log records timeout/native fallback. The fixture did not reach its canary-click precondition, so it is not a native acceptance pass; the legacy assertion text is not proof of an intercepted click. |
| Same `bd8`, menu action | [run012537](artifacts/dock-native-ui/run-20261209-012537-a0ohk17v/results.json) | 4/4. A real menu action opens the application without passing the click through or restoring the previous focus over the new application, and releases its outside-dismiss region. |

The first-content gate distinguishes an empty mapped transparent overlay from a
presented snapshot. It waits for the native worker's readback acknowledgement for
the active generation before drawing content; only the resulting actual content
acknowledgement permits hiding the source window and starting the animation.
Cancelled or late-generation acknowledgements cannot release another animation.
No native Dock, or disabled Dock, keeps the prior non-stacking path. The existing
four-second preparation timeout still falls back to native minimize/restore.

Follow-up diagnosis found KWin's Tooltip popup layer above the managed Dock layer;
ordinary relative restacking cannot cross that policy boundary. The new frozen
candidate `de3912c259c9df809470e3e9bc052e5b3cbcc7e6add81f3b0f16da77d0b0c327`
therefore uses an inactive Utility tool surface, while retaining the stack gate.
Its [manifest](artifacts/dock-native-candidates/de3912c259c9/manifest.json) records
123 library + 114 binary + 1 integration test (238 total), formatting, strict
all-target Clippy and build passes. Its subsequent [native Genie run](artifacts/dock-native-ui/run-20261209-012759-kn0qvy97/results.json)
also timed out into fallback. The [passive native timeline](artifacts/dock-native-ui/run-20261209-012759-kn0qvy97/minimize-timeline.json)
contains 35 available RGBA readbacks during wrong ordering, each with maximum
alpha 0 and zero nontransparent pixels. This verifies that the first-content
gate withheld a wrongly stacked snapshot; it does not validate the animation.
The fixture never reached a mapped-overlay-plus-minimized-source state for its
click, so its legacy “click intercepted” assertion does not establish actual
click interception. Utility alone is insufficient to fix this ordering.
The stricter geometry end-state verification remains pending at this checkpoint. The incomplete
[bd8 geometry run](artifacts/dock-native-ui/run-20261209-012637-puke2utp/results.json)
records a fixture `TypeError` after move/resize checks; it is not promoted to a pass.

All evidence above uses an owned 1280×800, 1× X11/KWin display, private D-Bus/XDG
state and software GL. ROOT's F12 capture intentionally excludes the native Dock;
visual comparison uses the actual compositor result. No real desktop or live
`ad5bdf90…` preview is changed. The Genie shader and its twelve strict GPU pixel
failures remain unchanged; these native checks do not establish DirectComposition
pixel parity, all themes, multi-monitor/DPI coverage or complete original behavior.


#### Mapped ABOVE state and retained Dock lifecycle

The [protocol probe](artifacts/dock-native-ui/run-20261209-013136-fimxgjz4/native-protocol-probe.json)
resolves the second ordering failure independently of the requested builder flags.
The mapped native Dock's `_NET_WM_STATE` was empty, while the mapped Utility
Genie surface actually held `_NET_WM_STATE_ABOVE` / `STAYS_ON_TOP`. Repeated root
QueryTree observations put Dock below Genie; the latter's actual RGBA remained
fully transparent under the first-content gate. The creation-time winit level
request was sent while Dock was hidden and had not established its mapped WM
state. Changing Tooltip to Utility did not repair that missing acknowledgement.

The next candidate makes `dock_x11::require_topmost` verify this process's exact,
viewable Dock identity and read `_NET_WM_STATE_ABOVE` before relative restacking.
When absent, it sends an EWMH ADD request and returns pending; only a subsequent
actual property readback permits the relative-order check. Sending a request is
not counted as success. The existing generation-bound first-content gate remains.

The same candidate retains the registered Dock viewport, hidden at its last valid
geometry, when minimizing ROOT removes ROOT's reported `inner_rect`. It keeps the
worker/XID lease instead of letting egui discard the viewport; an initialization
worker can retarget a changed root rectangle before discovery finishes. Suspension
closes the Dock menu without restoring its previous focus, which could otherwise
undo the user's minimization. The native lifecycle result below exercises these paths in addition to the
headless coordinator tests.

Frozen candidate
`c675ece4a8335534d2e3c5ac20b3356ea50d10034578147d6aea8c6b8cd97425`
has [243 passing tests and a recorded build](artifacts/dock-native-candidates/c675ece4a833/manifest.json)
(123 library, 119 binary, one integration), with formatting and strict all-target
Clippy passes. Its new native results are:

| Scope | Evidence | Result |
|---|---|---|
| Finder Genie with native Dock | [run013532](artifacts/dock-native-ui/run-20261209-013532-tqpvvn_t/results.json) | 11/11. The same Finder XID minimizes/restores, actual pixels form the nonlinear funnel, input passes through the nonactivating overlay, opacity leases clean up, and real Dock artwork remains visible above Genie in both directions. |
| ROOT minimize/restore with normal Dock and open menu | [run013626](artifacts/dock-native-ui/run-20261209-013626-02q_4ubi/results.json) | 4/4. Both cycles retain the same Dock XID and working item input. Minimizing ROOT with its Dock menu open closes the focus/input lease without restoring ROOT or leaving a full-canvas input shape. |
| Basic native Dock | [run013654](artifacts/dock-native-ui/run-20261209-013654-oxhoco8_/results.json) | 10/10, including actual compositor baseline maximum RGB difference 0, bounded input, application click/focus and menu dismissal behavior. |
| Menu action | [run013746](artifacts/dock-native-ui/run-20261209-013746-8d2dob4s/results.json) | 4/4. A real action opens/focuses its application without click-through or stale focus restoration. |
| Strict geometry and terminal rasters | [run013831](artifacts/dock-native-ui/run-20261209-013831-06piqdkr/results.json) | 8/8. Bottom/left/right hover magnification, root move/resize and old-edge clearing pass. Each reveal reaches the same-side stationary small-Dock raster; each hide returns to its initial hidden raster. All six comparisons have maximum RGB difference 0, exceeding the older trigger-only coverage. |

The Genie timeline contains 23/23 stable mapped minimize observations and 22/22
stable restore observations with Dock above the overlay. One final restore sample
crosses an unmap boundary and is explicitly unknown, not counted as a correct
ordering sample. There are no stable wrong-order samples and no transparent-alpha
exception was needed to pass. Observed restore handoff/post-restore cover are
758 ms / 321 ms, including native/compositor sampling uncertainty; these are not
frame-rate or exact presentation-time claims. The added protocol review below
identifies an untested topmost-state condition despite these relative-order passes;
they must not be read as complete Genie acceptance.

Vendor `window.rs` remains `42c2e0c5…`; this change uses the existing
Rust/egui/Glow architecture and does not alter the Genie shader, its twelve strict
pixel failures, or the unchanged live preview.


#### Restore remapping and actual animation ABOVE state

The original `c675` eleven-check Genie JSON is retained unchanged. A subsequent
[review of its actual native protocol](artifacts/dock-native-ui/run-20261209-013532-tqpvvn_t/overlay-topmost-review.json)
found ABOVE present in all 23 minimize samples but absent in all 23 restore
samples. Dock remained above Genie, which is what those relative-order assertions
measured; they did not verify Genie's own topmost state against other application
windows. This is an additional acceptance gap, not a reason to erase the narrower
passing results or declare all Genie behavior complete.

Frozen candidate
`44f506ebebf88bd531b36d4ec7ef931984a95d17f4fae0b13a87eff17ceb9fa8`
replays the animation tool-window level after mapping on every operation. The
Dock backend requires actual ABOVE state on both mapped native surfaces before
acknowledging their relative order and releasing the first-content gate. Its
[manifest](artifacts/dock-native-candidates/44f506ebebf8/manifest.json) records the
same 243 passing application tests, formatting, strict all-target Clippy and build.
Finder, Settings and default-WM native retests with the added actual-ABOVE assertion
are pending at this checkpoint; broader window/monitor/DPI behavior is not implied.

The [live-retained record](artifacts/dock-native-candidates/live-retained-20261209.json)
confirms that these candidates have not replaced the single live `ad5bdf90…`
preview. Genie rendering and the twelve strict GPU pixel-comparison failures are
unchanged by these window-manager protocol fixes.

### Animation timing diagnosis (2026-12-09)

The independent capture stream in
[run015112](artifacts/dock-native-ui/run-20261209-015112-5gei48jb/observation-stream-analysis.json)
observed identical moving-window pixels over approximately 97 ms and 66 ms.
These are real captured plateaus, not interpolated frames or inferred FPS.
The opt-in `WACOS_GENIE_TRACE=1` records CPU callback spans without adding a
GPU completion wait or changing the animation clock. The subsequent
[a775 trace](artifacts/dock-native-ui/run-20261209-020030-2pnjf2qc/trace-diagnostic-summary.json)
shows repeated restore-endpoint submission spans of about 50–60 ms and a
121.532 ms gap between a minimize paint return and the next callback.

[Candidate 9cbe](artifacts/dock-native-candidates/9cbe8d3be39c/manifest.json)
adds default-off UI, glass and scrolling spans, preserving the original renderer.
Its 243 application tests, formatting, strict Clippy and build passed.
[Its native run](artifacts/dock-native-ui/run-20261209-021420-g09zexqh/results.json)
passed the previous nine lifecycle checks but remains **failed** on incomplete
restore preparation/layering evidence. The run's preparation observer also
predates the correction requiring an explicitly unmapped observation of the
same XID; it is retained as a timing diagnosis, not newer-contract acceptance.

All these native timing runs use isolated Xvfb/KWin with Mesa **llvmpipe**.
A read-only `glxinfo -B` query of the user's `:0` desktop instead reports
accelerated Mesa Intel UHD Graphics (CML GT2). Software-renderer timings do not
establish the live preview's frame rate. The exact-pixel instancing experiment
in [its report](artifacts/genie-instancing-prototype/README.md) offered a modest,
variable benefit and was not merged. No shader, original animation curve,
sampling resolution or strict source-pixel threshold was changed to obtain a
performance result. The twelve original strict GPU comparison failures remain.

The [UI interval analysis](artifacts/dock-native-ui/run-20261209-021420-g09zexqh/gap-analysis/README.md)
accounts for 55.589 ms of a 121.523 ms minimize callback gap without summing
nested spans twice. Finder scrolling callbacks occupy 44.341 ms; 65.934 ms is
still unassigned. This does not prove a VSync, framework scheduling or stale
animation-clock defect. Synchronous diagnostic logging can itself perturb timing.

### Completed private-group reuse

[Candidate 820114](artifacts/dock-native-candidates/820114982995/manifest.json)
reuses the successfully rendered private Genie group when its exact elapsed
time and physical target dimensions repeat. Times after the original 580 ms
endpoint share that endpoint. Snapshot preparation, plan changes, clear and
target reallocation invalidate the group. Each paint still composites onto the
current parent with the current clip and density, restoring required GL state
and applying group opacity once. There is no cached desktop/compositor result.

The [isolated GPU report](artifacts/genie-group-cache/run-20261209-cache-validation/metrics.json)
passes 21 cache/state/error cases and compares all 19 previous scenes against
the frozen original renderer: all 10,444,800 pixels match **exactly in RGBA**.
Primitive queries distinguish a real cache hit from a redraw. Failed preparation
is tested after a valid cache has been populated, so stale-image cleanup is
actually exercised. The frozen tested renderer and application renderer differ
only in Rust-edition import ordering; that exact difference was asserted before
the application's 244 tests, formatting, strict all-target Clippy and build.

For 180 repeated endpoint paints on llvmpipe, median completed draw time falls
from 39.205 ms to 1.572 ms and p95 from 46.440 ms to 2.236 ms; initial uncached
draw time remains approximately 51.3 ms. This measures repeated endpoint work,
not the moving geometry or hardware desktop FPS. Pixel equivalence to the old
Linux renderer does not resolve the twelve original source-oracle failures or
establish complete native window acceptance. The visible preview is unchanged.

[Native integration of that frozen application](artifacts/genie-group-cache/native-integration.json)
preserves all nine earlier lifecycle checks for both Finder and Settings. Both
runs still fail the stronger preparation/layering contract. Finder has one
initial order observation whose bracket crosses a stacking change; its read
buffer is entirely zero but lacks a proven same-XID unmapped starting state.
That observation remains unknown rather than being counted as a pass.
Settings restore has a stronger finding: at 0.589681 s, a complete unchanged
native bracket shows Genie without ABOVE while its existing redirected surface
contains nonzero RGBA (all 701,792 pixels have nonzero alpha). Dock remains above
it and input/focus remain correct. The actual image is retained in
[the failing run](artifacts/dock-native-ui/run-20261209-022306-ykjeuc8t/results.json);
it cannot receive a transparent-preparation exemption. This does not by itself
identify which client/compositor initialization step produced the image.

The Finder trace demonstrates the intended cache behavior in native integration:
the first completed restore endpoint at 618.02 ms takes 61.801 ms CPU-side;
the next four endpoint paints take 0.062–0.109 ms. These are callback spans,
not completion/presentation measurements. The original moving-geometry work
and first-paint cost remain outside this optimization.

A subsequent source review finds two initialization issues to address next:
the vendored X11 `CreateWindowAux` sets a border but no background, and window
mapping precedes the asynchronous level request. X11's default `None` background
does not initialize new window contents; changing a background attribute later
also does not itself clear existing contents. EWMH permits the initial state
property to be set before a withdrawn window maps, while managed-state changes
use client messages. A bounded fix should initialize only the owned transparent
inactive tool surfaces, preserve unrelated state atoms, and retain the mapped
readback gate. Neither a new initialization patch nor a successful native retest
is claimed at this checkpoint. See [Xlib window backgrounds](https://xorg.freedesktop.org/archive/current/doc/libX11/libX11/libX11.html)
and [EWMH window state](https://specifications.freedesktop.org/wm/latest/ar01s05.html).

[The live check](artifacts/genie-group-cache/live-retained.json) still finds
one visible root and the original PID 2513838 running executable `ad5bdf90…`,
with an empty preview log. The hardware query is retained alongside it.

### Transparent initialization and hidden-window drawing

The source `shell/src/genio.rs::create` and `comp_init` create hidden 1×1 tool
windows when Genie is enabled and retain their identity. The Linux coordinator
now does the same. The scoped X11 background/state correction described in
[vendor patches](vendor/PATCHES.md#winit-03013--transparent-tool-surface-initialization)
initializes transparent tool windows before mapping and preserves the requested
level across withdrawal, while retaining mapped WM requests and actual readback.
The [2578 application manifest](artifacts/dock-native-candidates/2578e38df6a5/manifest.json)
records 245 passing application tests, formatting, strict Clippy and build;
[four independent policy tests](artifacts/native-initialization/policy-validation.json)
cover the vendor helper. The package version and rendering framework are unchanged.

The [Settings native run](artifacts/dock-native-ui/run-20261209-023940-kf0fnpob/results.json)
passes all 12 checks, including the stronger preparation/layering contract.
Its 21 stable minimize and 28 stable restore samples have no wrong order,
missing ABOVE or unknown state. Four complete zero-RGBA preparation probes are
observed; subsequent content has the required state. This is actual composited
X11 evidence, not an inference from initialization code.

The expanded two-cycle fixture retains the original assertions and requires
actual same-XID hidden readiness, changed canary colour and second-cycle source
geometry. Initial runs on 2578 remain failures:
[Finder](artifacts/dock-native-ui/run-20261209-024100-r_kglhe5/results.json) and
[Settings](artifacts/dock-native-ui/run-20261209-024454-gpu23neq/results.json)
observe only one distinct curved stage in the first cycle. They do not complete
two-cycle acceptance and are not silently retried into passes.

[Candidate 008e](artifacts/dock-native-candidates/008efebc16c4/manifest.json)
additionally skips constructing Finder/Settings visual trees only when the
current native viewport reports `minimized == Some(true)`. It retains background
polling, commands, shortcuts, clipboard, capture-result processing and saving;
explicit F12 capture still requests the application image. Unknown or Normal
state still draws the original UI. The original motion, shaders and source-pixel
thresholds are unchanged. Its 245 application tests, formatting, strict Clippy
and build pass.

| 008e native scope | Evidence | Outcome |
| --- | --- | --- |
| Finder, diagnostic trace enabled | [024939](artifacts/dock-native-ui/run-20261209-024939-qkvmup7u/results.json) | 12/12, including two distinct curved stages and the stronger layering contract. |
| Dock static/input/menu | [025113](artifacts/dock-native-ui/run-20261209-025113-82hbtv6u/results.json) | 10/10. |
| Root minimize/restore | [025250](artifacts/dock-native-ui/run-20261209-025250-40uqdazx/results.json) | 4/4, same Dock identity and menu cleanup. |
| Menu application activation | [025302](artifacts/dock-native-ui/run-20261209-025302-7op3fp6c/results.json) | 4/4, target focus is retained. |
| Dock placement/resize/hiding | [025311](artifacts/dock-native-ui/run-20261209-025311-zrei5xhc/results.json) | 8/8, including strict final revealed/hidden pixel comparisons. |

[The opt-in trace analysis](artifacts/dock-native-ui/run-20261209-024939-qkvmup7u/trace-summary.md)
finds four actual minimized Finder callbacks with no scrolling or native-frost
draws, taking 84–183 µs UI-side. The maximum observed minimize callback gap is
still 87.544 ms, with 64.684 ms unassigned. This is not a single-variable
benchmark or proof that all motion stalls are fixed, and llvmpipe timing is not
the live Intel desktop's frame rate. Full source fidelity and the twelve strict
source-oracle pixel failures remain open.

### Repeated native restoration and final-frame observation

The [sampler shutdown correction](artifacts/genie-sampler-shutdown/README.md)
addresses a measured acquisition race: the final in-flight screen capture could
finish after the shared stop event had already ended native-state collection.
The independent image stream now stops first; the native stream continues until
an actual completed query starts after that same final image returns. There is
no extra screenshot, earlier-frame substitution, altered motion duration or
relaxed assertion. Four CPU interleaving tests and the 19 existing fixture tests
pass; the previous Finder cycle-02 failure remains recorded unchanged.

With the same frozen `008e` application, [Finder run032535](artifacts/dock-native-ui/run-20261209-032535-id4lqovl/results.json)
passes two complete cycles, each with 14 checks and two distinct curved stages.
Root, Finder, Dock and Genie retain their actual XIDs. Between cycles, the
visible owned canary changes colour and the Normal Finder resizes from 960×600
to 1000×640. The final passive images have genuine Normal/IsUnmapped brackets;
their fixed main-content interiors match each cycle's own pre-minimize image
exactly: 340,704 and 389,504 pixels, maximum RGB difference zero. Actual minimized
background images fail the same comparator as negative controls. This does not
assert sidebar/toolbar fidelity or native Wayland behavior.

[Settings run032436](artifacts/dock-native-ui/run-20261209-032436-8mg5nlbi/results.json)
uses the same binary with opt-in timing traces. Its original lifecycle checks,
three distinct curved stages and final-body comparison pass, but the additional
minimize layering/preparation assertion still fails. That run is not an overall
pass. The earlier Settings single-curved-stage failure also remains intact;
one later trace run does not establish consistently smooth rendering. Both runs
use isolated llvmpipe, so these measurements do not establish the visible Intel
desktop's frame rate or complete source fidelity.

### Finder Trash: original Put Back action

The original Trash menu's first `Devolver` action (`apps/finder/src/acoes.rs`,
Trash branch; `pasta.rs::trash_verb`) now has a Linux backend and native menu
route. `finder_model.rs::RestoreFromTrash` takes actual top-level GVfs Trash
URIs, reads each `trash::orig-path` BYTE_STRING without lossy UTF-8 conversion,
and checks the whole batch before native moves. Existing targets, including
dangling links, are never overwritten. Directories and links use the same
native-move path as files; a later conflict reports only moves actually
completed. The Finder worker keeps IO off the UI thread and refreshes the
originating Trash view after completion. The original menu order/appearance
and closing behavior remain shared with the existing context menu.

[The real isolated GVfs test](artifacts/finder-trash-restore/run-datfvheb/results.json)
passes 13 checks: Unicode and non-UTF-8 paths, directory trees, ordinary and
dangling symlinks, inode-preserving moves and Trash removal, existing/dangling
target conflicts, duplicate selections/destinations, absent parents, whole-batch
preflight and a late conflict with real partial completion. Two CPU tests cover
every non-NUL byte through GLib's actual BYTE_STRING representation and invalid
Trash identities. The real GVfs test is ignored in ordinary Cargo runs and
explicitly executed in its mount/PID namespace, private home/data and D-Bus;
the runner verifies one actual test ran and validates its case evidence.

[Candidate 1b1ffe](artifacts/finder-trash-candidates/1b1ffec89d0f/manifest.json)
passes all 247 ordinary application tests, formatting, strict all-target Clippy
and build. Its four changed production files add Restore and clarify the older
Undo message; Genie/Dock renderers and window protocol code match `008e`.
[The native UI run](artifacts/finder-trash-ui/run-20261209-033852-0w_py_9l/results.json)
passes six checks using real right-click input against `trash:///`: the first
item restores the exact original file and hash; the remaining row moves up in
the still-open Trash view; a subsequent real destination conflict preserves
both files and displays the explicit error. The retained error image was
visually inspected to confirm `原始位置已存在，未覆盖` rather than interpreting
the pixel gate as OCR. All test files, GVfs and Xvfb belong to the private
namespace. The two earlier fixture setup/coordinate failures are retained.

This covers Put Back for top-level items whose original parent still exists.
At this candidate, Trash Undo was unavailable; the subsequent implementation
below follows the original path/date matching semantics. Missing parents are
reported without recreation, and permanent deletion/Empty Trash remain
separate interaction gaps.

[The live record](artifacts/finder-trash-candidates/1b1ffec89d0f/live-preview.json)
confirms replacement of the old `ad5bdf90` process with one `1b1ffec8` instance,
one visible main window and its owned native Dock. The old instance had only
its main window visible at replacement; the new process has no automatic exit and produced no new log
errors. This preview update does not close the remaining full-fidelity scope
or the strict Genie pixel and Settings preparation-evidence failures.

### Trash Undo, event modifiers and shared window-button hover

[Candidate 41e1c3](artifacts/undo-hover-candidates/41e1c3f638dc/manifest.json)
adds the source's Trash history behavior (`apps/finder/src/vistas.rs`,
`record_trash`, `restore_from_bin`, `undo`). History stores original paths:
Undo selects the available Trash item with the latest deletion date for each
path. Strict `>` comparison retains the first enumerated item on equal dates;
it does not sort filenames or retain an invented permanent receipt. The
[private identity probe](artifacts/finder-trash-identity/run-0ul06_32/probe-results.json)
observes whole-second GVfs deletion timestamps, unordered enumeration and
possible inode reuse. Consequently, versions deleted in one second retain
GVfs enumeration order rather than Windows's finer date discrimination.
Linux paths remain byte- and case-exact, including non-UTF-8 names.

Only actually completed Trash moves are recorded, one history entry per batch,
up to 30 mixed Rename/Trash entries per Finder window. Tabs share that window's
history; other native Finder windows do not. Queue acceptance consumes an
attempt even when the restore fails, matching source Undo; queue rejection
does not. Expired members are skipped when others remain, while a fully expired
entry reports an error. The restore worker rechecks each selected Trash URI's
original-path metadata before any move, preventing reuse for a different
original path from restoring an unrelated item. Existing destination and
missing-parent checks reuse Put Back. This guard does not claim an atomic
identity lock across external filesystem mutations.

The [real private-GVfs suite](artifacts/finder-trash-restore/run-85_rtdq8/results.json)
passes 19 checks, adding latest version, partially/fully expired history,
conflicts, case/non-UTF-8 paths and deterministic reused-URI protection. Its
test executable and model hashes exactly match this candidate; they were not
changed by the subsequent UI keyboard fix. The [native Undo flow](artifacts/finder-trash-undo-ui/run-20261209-040602-tbgcb3j7/results.json)
passes seven checks: exact bytes and single-item selection, one-Undo batch
restore preserving the surviving selection, collision/history consumption,
text-editor focus, cross-tab restoration without navigation, independent native
window histories, and final file/Trash inventory. The collision footer was
visually inspected separately from its pixel-presence assertion.

The earlier [native failure](artifacts/finder-trash-undo-ui/run-20261209-035931-l0ksnz4r/results.json)
exposed a real keyboard issue: a Shift+Down press/release in one frame lost
Shift because content navigation read the frame's final modifiers. It now
processes each pressed key's own modifiers in event order. Two actual egui
[regressions fail before the fix](artifacts/finder-keyboard-regression/results.json);
the complete 14-test content module passes afterward, including Ctrl+A/Open,
plain arrows, multiple same-frame navigation events and editor/focus suppression.
The passing native run uses the identical fixture and fast selection input.

Finder and Tahoe Settings now apply their original shared hover rectangles to
all three window buttons. Hovering a gap reveals every glyph; inactive hover
does not activate the window. Individual click rectangles/actions are unchanged.
The [four native light/dark cases](artifacts/traffic-lights-ui/run-20261209-040711-a2dj7i66/results.json)
pass: gap/single-button glyphs match exactly, inactive-gap/active-gap pixels
match exactly, leaving restores the inactive pixels exactly, and native focus
does not change. Settings inactive fills use the source alpha over the sidebar;
they are not opaque neutral gray. The [fixture notes](tests/traffic_lights_ui.md)
retain the first failed run and its first-paint/color-oracle corrections.

All 256 ordinary tests, formatting, strict all-target Clippy and build pass.
No framework, shader, native window protocol or Genie timing changed in this
candidate. These targeted checks do not close the existing Genie pixel/timing
failures, other theme skins, missing-parent recovery, permanent deletion,
Empty Trash, general copy/move undo, or the overall 1:1 goal.

[The updated live preview](artifacts/undo-hover-candidates/41e1c3f638dc/live-preview.json)
is one `41e1c3f6` process with its main window, owned Dock and unmapped Genie
helper. Before replacement, all windows belonging to the previous process were
checked, including hidden windows: no Finder/Settings workflow was open. The
old process exited before the new one started; there is no automatic exit or
new log output. Automated inputs remain confined to the private test displays.

### Genie numerical isolation and Settings repeated lifecycle evidence

The [manual-bilinear experiment](artifacts/genie-manual-bilinear-prototype/README.md)
changes only source sampling in an artifact copy, retaining transforms, texture
bytes, clips, draw order, RGBA8 group/source-over and final group opacity. Under
the unchanged strict oracle, mid-minimize maximum error drops 3→2 codes and
pixels exceeding one code drop 420→291; the upward case drops 3→2 and 70→26.
Both remain failed. The experiment is not integrated and the original twelve
failures remain. Original `genio.rs` specifies LINEAR and premultiplied BGRA8
inputs; it does not specify DComposition's intermediate formats or rounding.
The oracle's per-draw half-up quantization is an explicit Linux numerical
model, not evidence of the original compositor's precise output bytes.

The earlier Settings [032436 probe audit](artifacts/dock-native-ui/run-20261209-032436-8mg5nlbi/analysis/preparation-probe-audit.json)
finds just one changed bracket field: `dock_above` false→true. The complete
readback is RGBA zero; the old 71.996ms probe span includes binding lookup,
native reads, copying, decoding and statistics. Their separate costs cannot be
recovered from that old record. The original strict UNKNOWN/FAIL is preserved.
The observer now caches XComposite bindings before motion, copies the actual
raw image, immediately reads the after-state, then decodes and hashes the owned
bytes. Its strict classification/tracking/aggregation/image-verification
functions are unchanged. Sixteen CPU tests pass, including a blocked decoder,
overwritten released XImage storage, real read-boundary state changes, failed
reads, nonzero RGB with zero alpha and the retained historical failure.

[Settings run042049](artifacts/dock-native-ui/run-20261209-042049-8302t9pl/results.json)
passes both full cycles on the current `41e1c3` application: 14 checks per cycle,
three distinct nonlinear shapes each, changed size/background and unchanged
native identities. Final main-content pixels match exactly at both sizes;
native Normal/raw-IsUnmapped brackets, Dock stacking and real click-through
pass. All 14 available alpha reads prove decoding occurs after the native
bracket. [The analysis](artifacts/dock-native-ui/run-20261209-042049-8302t9pl/analysis/acceptance.json)
binds original results and timing spans. This is isolated llvmpipe evidence;
earlier failed runs remain, and long-run smoothness, other platforms/window
managers, complete interaction scope and exact Windows rasterization remain
unproven. No production change or live-preview restart was needed this round.


### Settings green-button layout menu: scoped native acceptance

The [original Rust contract](artifacts/settings-green-menu-audit/source-contract.md)
remains the source authority for this work. Its Linux-status section is the
pre-implementation audit, not the current implementation status below. The
original Settings calls `comum::ampliacao::verde`; the original Rust Finder does
not expose this hover menu. This addition therefore belongs to Settings and
does not imply a new source-equivalent Finder feature or completion of the
full desktop/app goal.

The implementation now includes the exact 650 ms hover trigger, distinct
entry/expiry regions, leaving/button-down cancellation, source grid vectors,
hover captions and Alt palettes. Tahoe/Golden use the 264 × 218 DIP grid;
non-Liquid themes use the source ten-action plain menu. Both are independent
native windows placed in the actual monitor workarea, outside the Settings
client when required. The three-row full-screen submenu uses a separate native
window. The main grid opens/closes immediately; the plain/submenu renderer
reuses the source 50 ms off / 50 ms on blink followed by a 160 ms whole-menu
fade, with one action dispatch and input passing through during fade. The
scoped native input/action flow below passes. The later
[first-visible batch](#settings-menu-first-visible-content-acceptance) also
passes its five sampled content comparisons; neither establishes full material
or motion-timing parity.

Native input preparation creates each menu hidden, finds its exact PID/title
client, applies only the body rectangle to Shape INPUT, verifies identity,
physical size and the actual shape, then acknowledges display. The 24-DIP
shadow padding must never intercept the underlying green button. A separate
input worker publishes that acknowledgement without waiting for regional
background capture. It caches successful preparation for that opening so
background refresh cannot replace the empty input region used during fade.
Before the first focus event, the hidden/new popup may paint normally rather
than cancelling itself because initial native focus is false. These changes
retain the source's immediate main-panel behavior without adding an animation.
In historical candidate 36bd, input acknowledgement could expose a source-colored
fallback before the first valid captured backdrop. The later hidden-prepaint
gate below addresses this normal-path defect; explicit unavailable-material
fallback remains distinct from an ordinary pending capture. Body/client/capture geometry
shares one physical-pixel rounding path, including fractional scale. Regional
Composite capture includes actual Settings and Root content; main-menu
sampling excludes both menu hierarchies, while child sampling excludes only
the child and retains the parent behind it. The application uses source tint
parameters and blur adapters of 24 physical pixels for the grid and 16 for the
plain/submenu path. This is not a recovered Windows HostBackdropBrush kernel.

The source geometry model and actual X11 backend implement all 18 IDs:
`1, 2, 10–13, 20–23, 30–34, 40–42` (there is no ID 35). This includes fill,
center, halves, quarters, two/three/four-window arrangements and the three
full-screen choices; ID 40 performs native maximization, not exclusive full
screen. The backend reads monitor/workarea and visible frame geometry,
compensates native/client-shadow extents, restores maximized windows before
placement, applies real WM moves/resizes and reads back geometry/state before
reporting success. Constraints and rejected operations remain explicit errors.
Cross-window candidates follow eligible z-order. Shared-PID normal app windows
remain eligible while Root, Dock, menu/overlay and other excluded roles do not;
there is no blanket exclusion of the Linux preview's PID.

The final [backend run-5tv5lqaf](artifacts/window-layout-native/run-5tv5lqaf/results.json)
passes **96/96 checks across all 18 actions** using real private Xvfb/KWin
clients and an independent Python rectangle reference. Each action checks
context, backend result, independent native geometry, unchanged excluded or
unselected windows and original-target activation. Six additional checks cover
maximized starting state, restore-before-place, stale title/class rejection,
fixed-size constraints and insufficient eligible candidates. The probe SHA is
`ebab324b5734b9f043549b522c48f7a222033d11ad1aa305988894d50e8a19e6`;
[its notes](tests/window_layout_x11/README.md) retain earlier failures and scope.
This backend result is separate from the Settings menu UI acceptance.

The historical frozen [application candidate 36bd6963dc0b](artifacts/green-menu-candidates/36bd6963dc0b/manifest.json)
has SHA `36bd6963dc0bb9f11e740f0a520e4cfe303be34921a3876c5c0f0b6cefd123dd`.
Its 313 CPU tests pass, with one separate ignored test; formatting, strict
Clippy and build pass. The manifest binds source hashes and validation logs.
The layout backend remains SHA `5d776f0200f7c49572643c9540985202ceae4611fa353e5c79b5a17fd522998f`,
matching the 96-check backend run. Meaningful event regressions cover source
button-down activation, avoiding title dragging from a window-button press,
preserving the first action across discarded egui passes, focus acquisition
before menu cancellation, and using pointer-release Alt modifiers rather than
a later frame's modifier state. The [Alt batch regression](artifacts/green-menu-alt-batch/results.json)
retains the old Left-versus-TopLeft failure and passing real-egui input tests.

The [native UI run055031](artifacts/green-menu-ui/run-20261209-055031-pstczahc/results.json)
passes **all 14 checks** on that candidate. It verifies private real compositing,
a real fixture panel's published workarea, ordinary maximize/restore, the source
hover trigger and dimensions, first-mapped body INPUT, actual shadow
click-through, early-leave cancellation and button-down maximization without
release repetition or accidental dragging. Alt changes the caption/icon and
returns both regions with maximum pixel difference **0**. Native focus loss
closes the main menu; the child first appears after **0.520523 s**, below the
unchanged <650 ms gate, and Escape closes child and parent. The full-screen
submenu action actually maximizes/focuses Settings, with ordinary green press
restoring it; clicking the parent Left cell while the child is open only
cancels, without moving Settings.

The final two cases prove actual placement: the independent popup stays at its
screen location while the fixture moves Settings away, then a real menu click
places Settings in the left half of the WM workarea. Sequoia's plain menu
accepts keyboard Center and the native visible rectangle matches the source.
For the outside-target material check, the fixture explicitly moves its Root
window to cover the sample region and proves the relocated Settings WM frame
has no intersection with that region, including the blur margin. It requires
Root to be captured and Settings absent, then verifies the geometry did not
change during capture. Ordinary cases still require Settings, and child cases
require the main menu. Fresh byte-identical backdrops and the corresponding
material submission are required before exact raster comparisons; the original
Alt zero-difference and geometry/time thresholds are unchanged.

The **650 ms timer is a trigger threshold, not a guarantee of Linux first
visibility at 650 ms**. In run054515's [native events](artifacts/green-menu-ui/run-20261209-054515-vrqgvuz7/events.json)
and [application trace](artifacts/green-menu-ui/run-20261209-054515-vrqgvuz7/tahoe-app.log),
main-menu hover-to-visible was about **1.5–1.6 s** in this private
software-renderer environment. The trace's `context_ready` and `input_ready`
events are recorded when the UI consumes worker results; their stage intervals
include UI scheduling and are not isolated X11 worker execution times. The passing submenu bound does
not establish source-equivalent main-menu latency or hardware performance.
The later first-visible batch addresses the normal pending-capture fallback.
Source-equivalent opening latency and complete visual/motion parity remain
unproven; the historical timing above is not a new-candidate measurement.

All earlier failed results are retained:

| Run | Retained result and subsequent correction |
| --- | --- |
| [045901](artifacts/green-menu-ui/run-20261209-045901-zn4di1mp/results.json) | Bare private KWin had no published workarea. The fixture now creates a real top panel/strut and reads the WM result, without substituting screen dimensions or writing root properties. |
| [050551](artifacts/green-menu-ui/run-20261209-050551-a4jwlgvg/results.json) | First-map body input and shadow click-through passed, then a button-origin title drag broke reopening. Source-aligned button-down/drag fixes replaced the incorrect release-only expectation; this historical run stays failed. |
| [051813](artifacts/green-menu-ui/run-20261209-051813-41fjst5l/results.json) | Seven checks passed; Alt semantic state returned but caption exact-return found a one-code background transient. Fresh byte-stable background evidence was added without widening the pixel gate. |
| [053044](artifacts/green-menu-ui/run-20261209-053044-b3oaamdu/results.json) | Nine checks passed, including Alt exact return; the child cancelled before its initial native focus arrived and failed the first-map input gate. First-focus handling was corrected. |
| [053725](artifacts/green-menu-ui/run-20261209-053725-fy37xq_d/results.json) | Child input/focus survived, but 0.703 s opening exceeded the existing <650 ms bound. Input preparation was separated from the in-flight background worker. |
| [054515](artifacts/green-menu-ui/run-20261209-054515-vrqgvuz7/results.json) | Twelve checks passed. The outside-target fixture still demanded captured Settings after moving it outside the sample region. The explicit Root-backed case now proves nonintersection and checks the corresponding real captured ancestors. |
| [054835](artifacts/green-menu-ui/run-20261209-054835-i64q5jwa/results.json) | The centered Root window did not fully cover the outside-target sample region. The fixture now explicitly moves Root to `[0, 24]` and verifies full coverage and unchanged geometry before accepting Root-backed capture evidence. |

All native UI automation uses private namespaces, D-Bus, Xvfb/KWin and fixture
windows, never the user's `:0` desktop. See [the fixture contract](tests/green_menu_ui.md).
The menu acceptance is scoped to its tested themes/actions and does not replace
the independent all-action backend test or establish full native Wayland support.

### Historical 36bd green-menu candidate: Settings Genie acceptance and retained failures

The same `36bd6963` candidate's [two-cycle Settings regression](artifacts/dock-native-ui/run-20261209-054704-0su4z2nk/results.json)
is **FAIL**. Cycle 1 has three distinct curved silhouettes and 11 source/body
checks, including exact restored content, but its restore preparation evidence
contains a fully transparent frame whose `dock_above` value changes across
the native bracket. That sample remains UNKNOWN and is not exempted. Evidence
collection proceeds to cycle 2 under the existing failed-cycle rules; cycle 2
records only one distinct nonlinear shape and fails the unchanged minimum of
two. Sampling was already active before the actual yellow-button DOWN action;
this is not attributed to a fixture that started after mouse release.

The same-candidate [follow-up run055212](artifacts/dock-native-ui/run-20261209-055212-rr48i8q9/results.json)
also remains **FAIL**. Its [first cycle](artifacts/dock-native-ui/run-20261209-055212-rr48i8q9/cycle-01/results.json)
passes the nonlinear-shape and all 11 source/body checks, but minimize
preparation-layer/input evidence remains UNKNOWN and raises `AfterEvidenceFailure`.
Its [second cycle](artifacts/dock-native-ui/run-20261209-055212-rr48i8q9/cycle-02/results.json)
passes all 14 checks, including visible layering and actual ABOVE/input evidence;
that success does not erase cycle 1 or make the two-cycle run pass. The isolated
[control run055527](artifacts/dock-native-ui/run-20261209-055527-j5grbxn4/results.json)
against the earlier `41e1c3f6` binary subsequently passes both cycles. Original
failed results and all shape, timing, pixel and evidence gates remain unchanged.

The final same-production-binary [run060432](artifacts/dock-native-ui/run-20261209-060432-c2n27a1y/results.json)
passes both cycles, with **14 native checks per cycle** and **five restored-body
checks per cycle**. It reuses the same Root, Settings, Dock and Genie XIDs,
changes the hidden canary background, and resizes the actual source from
960 × 600 to 1000 × 640. The [first restored-body report](artifacts/dock-native-ui/run-20261209-060432-c2n27a1y/cycle-01/restored-body.json)
and [second restored-body report](artifacts/dock-native-ui/run-20261209-060432-c2n27a1y/cycle-02/restored-body.json)
both retain the actual last passive frame, bracket it with real Normal/unmapped
observations, and find **maximum RGB difference 0** in the fixed content ROI.
The same comparator rejects each real minimized-background negative control.
The result also confirms the owned native processes were reaped.

The fixture now offers a short atomic bracket only for a detected wrong-order
or missing-ABOVE diagnostic. Before any grab it verifies the actual connected
Unix socket peer against the display lock, UID, direct-child Xvfb PID/executable,
and local-only `-displayfd` invocation. Snapshot, actual native image read/owned
byte copy, and after-snapshot use the same connection; `finally` releases the
server before pixel decoding, hashes or PNG work. The original classifier and
same-XID first-map requirements are unchanged. Its [22 CPU tests](tests/test_dock_preparation.py)
cover guard rejection, exception cleanup, read ordering and strict retained
failures; [the fixture notes](tests/dock_native_ui.md) document the observation
contract. The tested harness SHA is
`c7526530d6a9014a5e1dabd6cf9d789f612110672903a02d2d8b32da5d9c0605`.

Crucially, all **14 preparation probes across run060432's four motion timelines**
record `server_grab.used = false`: there was no bad sample, so the atomic branch
was **not exercised natively**. This is a clean pass through the existing passive
judgments, not proof that atomic sampling repaired the old failures. A run that
does enter that branch temporarily pauses the private WM and cannot serve as an
unperturbed performance comparison. One clean run does not eliminate the earlier
software-renderer timing/silhouette instability, prove all native scenarios, or
establish frame-rate improvement.

This historical tested binary remains the last verified [single live preview](artifacts/green-menu-candidates/36bd6963dc0b/live-preview.json),
PID **3762965**, SHA `36bd6963dc0bb9f11e740f0a520e4cfe303be34921a3876c5c0f0b6cefd123dd`.
The previous process exited; only Root and Dock are visible and the pre-created
Genie window is unmapped. That verification read process/hash and X11 properties
only: no input, screenshots or timing tests ran on the user's `:0` desktop.
This batch has scoped functional acceptance; the full 1:1 goal remains open.

Remaining requirements also include source Settings ordinary maximize/restore
expansion (240 ms, with 300 ms fallback), source MacJanela animated-fill handling,
own-Dock workarea struts, and native multi-monitor/DPI coverage. Negative-coordinate,
fractional-DPI and partial-strut model tests are CPU evidence only. XWayland
reporting does not imply native Wayland window management; live Composite
sampling does not establish the Windows backdrop kernel, exact font/material
rasterization or hardware frame rates. Earlier desktop, Finder, Control Center
and Genie gaps all remain in scope.

### Settings menu first-visible content acceptance

The [frozen candidate c14e2229f627](artifacts/green-first-frame-candidates/c14e2229f627/manifest.json)
has SHA `c14e2229f62764e1b9fdc616f45560eae8251ae6fa02971e6f597ec59a4a3e9c`.
Its [native menu run070124](artifacts/green-menu-ui/run-20261209-070124-0t0s0r56/results.json)
passes **all 14 existing input/placement checks and all five first-visible
observations**. The child appeared in **0.550136 s**, below the unchanged
<650 ms gate. This completes this batch's recorded menu scope, not all native
regressions or the full 1:1 goal. The manifest's frozen pre-run status was
"awaiting native acceptance"; this later result supplies the menu evidence.

Normal opening now requires the verified body Shape INPUT and successful hidden
drawing of this generation's captured glass plus foreground before requesting
visibility. The completion callback follows the menu's meshes and composition;
the captured source is held through the first map. Pending capture is not
treated as unavailable material. Hidden preparation does not start the
submenu's selection/fade clock, and input suppression preserves normal
text/icon opacity, including while a child is open. Cancelling while owner
context/preparation is pending does not rearm the hover; cancelling a hidden
child removes both menus so a late acknowledgement cannot map them later.
These changes retain the source's immediate grid and existing plain-menu
animation rather than introducing a new reveal animation. GL completion by
itself is not a native presentation fence; the screen observations below are
the separate visible-content evidence.

The [passive fixture](tests/green_menu_ui.md#optional-first-observed-content-evidence)
arms its independent X11 observer before each opening input. It retains actual
composited-root image bytes with native identity/geometry/input brackets,
stops sampling before PNG encoding, and never substitutes a later favorable
frame. Each first sampled non-background frame matches its same-opening
stable material and caption ink with **maximum RGB difference 0**:

| Opening | First sampled content index | Material / ink maximum RGB difference |
| --- | ---: | ---: |
| [Tahoe cold](artifacts/green-menu-ui/run-20261209-070124-0t0s0r56/first-visible/tahoe-cold/results.json) | 4 | 0 / 0 |
| [Tahoe warm](artifacts/green-menu-ui/run-20261209-070124-0t0s0r56/first-visible/tahoe-warm/results.json) | 4 | 0 / 0 |
| [Tahoe child](artifacts/green-menu-ui/run-20261209-070124-0t0s0r56/first-visible/tahoe-child-cold/results.json) | 6 | 0 / 0 |
| [Tahoe changed position](artifacts/green-menu-ui/run-20261209-070124-0t0s0r56/first-visible/tahoe-position-change/results.json) | 6 | 0 / 0 |
| [Sequoia cold](artifacts/green-menu-ui/run-20261209-070124-0t0s0r56/first-visible/sequoia-cold/results.json) | 4 | 0 / 0 |

The corrected material mask excludes source divider rows y109/y194 and their
adjacent antialias bands by fixed coordinates. The original first-frame choice,
RGB0 threshold and 14 legacy gates are unchanged. The stable reference requires
fresh byte-identical background samples and the corresponding actual material
submission. This demonstrates sampled consistency within these five scenes,
not every physical scanout or an independent reconstruction of the Windows
kernel. A mismatch in another scene still needs state diagnosis: Settings
focus can change its sidebar selection and menu hover can change captions.
Unknown or changed native brackets cannot pass, and no pixel tolerance is
increased to hide those differences. The sampled region/reference contract
and [12 first-visible CPU tests](tests/test_green_menu_first_visible.py), plus
[seven readiness tests](tests/test_green_menu_capture.py), remain explicit.

Validation comprises **335 passing ordinary Rust tests** in the main
[build logs](artifacts/green-first-frame-build/run-20261209-070046/test.log),
plus two real Unix-socket write/readiness cases verified in the separately
authorized seven-test filtered run: **337 ordinary cases in total**, not 335
plus seven distinct cases. Two tests remain marked ignored in the ordinary
suite; the bounded CPU pixel timing case was separately executed successfully.
[Formatting](artifacts/green-first-frame-build/run-20261209-070046/fmt.log),
[strict Clippy](artifacts/green-first-frame-build/run-20261209-070046/clippy.log)
and [build](artifacts/green-first-frame-build/run-20261209-070046/build.log) pass.
The source X11 layout backend remains
`5d776f0200f7c49572643c9540985202ceae4611fa353e5c79b5a17fd522998f`,
so its earlier 18-action/96-check evidence remains associated with that code.

Two performance changes have bounded claims. Region-only background processing
and the common BGRA row path preserve the previous decoded/composed pixels;
the [paired CPU timing](artifacts/backdrop-row-cpu/run-20261209-064800/results.json)
uses fixed 456 × 410 buffers in a debug build and performs no X11/GPU/native
frame measurement. For input preparation, fixed 1 ms retry sleeps were replaced
by bounded `rustix` socket readiness while retaining the 2 s operation deadline,
identity checks and server-grab rules. The
[poll validation](artifacts/green-menu-deadline-poll/validation.json) preserves
the initial two sandbox EPERM failures and their authorized real-socket passes;
its timeout/EINTR tests do not establish hardware throughput. No menu latency
threshold was widened. The 650 ms source hover delay remains a trigger, not an
absolute first-map deadline, and historical 1.5–1.6 s main-menu observations
are not new-candidate timing claims.

First-frame and latency history remains available without replacing results:

| Run | Retained evidence |
| --- | --- |
| [36bd run063145](artifacts/green-menu-ui/run-20261209-063145-e498fito/results.json) | Legacy 14 checks passed; all five additional first-visible checks failed. Fixed-ROI [offline reanalysis](artifacts/green-first-visible-roi-reanalysis/offline-20261209-divider-mask/results.json) verifies original PNG hashes and classifies its three Tahoe grid first frames as source flat fallback with exact formula difference 0. Child/Sequoia remain mismatches; the old run is unchanged. |
| [f21 run064056](artifacts/green-menu-ui/run-20261209-064056-d5jaf_t3/results.json) | Cold first-visible RGB0 passed; warm first native bracket crossed geometry `[0,0]` to `[185,143]` and remains UNKNOWN. The child exceeded the unchanged <650 ms gate. The non-atomic geometry bracket does not itself prove a visible position defect. |
| [2cbed run064900](artifacts/green-menu-ui/run-20261209-064900-fby_sqb9/results.json) | All menu/first-visible checks passed, child 0.62754 s. This intermediate pass did not erase the next latency failure. |
| [717 run065317](artifacts/green-menu-ui/run-20261209-065317-3py2gnye/results.json) | Child roughly 0.72 s failed the original gate; input-worker observation was 361.671 ms. This motivated the bounded readiness change, not a larger timeout or a relaxed native acceptance bound. |
| [c14 run070124](artifacts/green-menu-ui/run-20261209-070124-0t0s0r56/results.json) | Final 14 legacy checks plus five exact first-visible observations pass; child 0.550136 s. Owned fixture processes were reaped. |

The same c14 binary's subsequent
[Settings Genie two-cycle run070254](artifacts/dock-native-ui/run-20261209-070254-prknosju/results.json)
**fails overall**. Cycle 1 passed all 14 checks; cycle 2 failed to produce two
distinct nonlinear funnel silhouettes (repeated screen samples do not count).
The [older-36bd control run070553](artifacts/dock-native-ui/run-20261209-070553-9uusamsb/results.json)
also fails: its first cycle retains an extra preparation/layering evidence
failure and its second fails the same distinct-curve gate. This establishes
that these observed failures can occur with the old binary; it does not prove
that every indirect scheduling effect of the new changes is absent.

The unchanged c14 [repeat run070811](artifacts/dock-native-ui/run-20261209-070811-2mg_rgup/results.json)
completes eleven base checks in both cycles, including distinct curved shapes,
restoration, exact opacity-lease recovery and restored-body checks. Both cycles
still fail the extra native preparation/layering evidence, so the overall run
remains failed. The complete source/overlay IDs are reused; owned fixture
processes were reaped. No thresholds or images were replaced between these
three runs. Their failures remain separate from the menu pass; candidate-wide
native acceptance is not claimed. See [candidate acceptance](artifacts/green-first-frame-candidates/c14e2229f627/acceptance.json).
The live preview remains the previously verified 36bd PID 3762965; c14 was
not promoted. The following verifier audit retains these failed records.
No input, image or timing test was run on the user's `:0` desktop for this batch.
All earlier full-scope gaps, including Settings maximize animation, native
multi-monitor/DPI/Wayland behavior, source rasterization and hardware FPS,
remain open.

### Genie native observation audit and retained curve failure

The missing legacy `/tmp/.X1-lock` prevented the original atomic diagnostic
from obtaining pixels. The guard now verifies the actual connected Unix stream
socket's kernel peer PID/UID, the direct-child Xvfb process and executable, and
its local-only `-displayfd` command. A present legacy lock must still match;
only absence is permitted. All identity work occurs before the same-connection
grab/read/after/ungrab sequence, with decoding and PNG work after release.
No production animation code, curve, duration or pixel threshold changed.

The subsequent [run071623](artifacts/dock-native-ui/run-20261209-071623-udz7fwbu/results.json)
recorded PASS and entered the missing-lock atomic branch twice. Independent
review identified a separate aggregation defect: cycle 1 restore at
**0.500648393 s** had an earlier `overlay_visible=false`, but its later atomic
bracket showed mapped windows with Dock below Genie. The entire surface was
clear, yet the recorded `first_mapping=false` means UNKNOWN under the unchanged
contract. The early visibility filter incorrectly omitted it. Its
[offline reanalysis](artifacts/genie-mapped-probe-audit/reanalysis.json) therefore
rejects cycle 1 and accepts cycle 2; it verifies and preserves every original
timeline/result SHA and does not rewrite first-mapping eligibility. The original
PASS is not accepted evidence for promoting this candidate.

The revised verifier reviews stable actual native order and every available
mapped probe endpoint, including changing brackets, independently of the earlier
visibility flag. Unknown fault observations now block acceptance there too.
New live observations can advance the existing mapping tracker when a later
same-XID, stable pair of actual IsViewable queries proves the transition.
This does not invent an unmapped observation, clear prior mappings/content,
reopen a closed preparation phase, or repair old traces retrospectively.
The strict classifier, same-XID tracker and image verifier remain unchanged.
[28 CPU cases](artifacts/genie-mapped-probe-audit/cpu-tests.log) pass, including
the old-visibility regression and changing-bracket negative cases. The frozen
native verifier SHA is
`882416c69ae172d061bf4e60f18a35988cec61d0167446e3a631de998cca51c7`.

The unchanged c14 production binary's corrected
[run072529](artifacts/dock-native-ui/run-20261209-072529-m2y42w38/results.json)
**still fails overall**. Cycle 1 passes all 14 checks with three distinct curved
shapes and no unresolved layering faults. Cycle 2 has only one distinct curved
shape; repeated screenshots are not additional shapes, so it fails before
restore. This run is not a full lifecycle acceptance or a stability result.
Both owned native and fixture process sets were reaped. No repeated run was
used to erase the failure, and no curve gate was relaxed.

The next work is to diagnose the retained cycle-2 frame progression and its
rendering costs. Private Xvfb/KWin/llvmpipe observations do not establish hardware
FPS or the reason for missing intermediate shapes by themselves. The single
live 36bd preview remains open; the current c14 candidate is not promoted.


### Dock confirmation wake policy and current 4ad2 acceptance

The [frozen 4ad2 candidate](artifacts/dock-confirmation-candidates/4ad2ea3b22b2/acceptance.json)
changes only Dock acknowledgement scheduling and its supporting tests relative
to c14. Every native readback remains queued and consumed. A successful update
requests a ROOT repaint only when its submitted request still needs the first
or rearmed stacking confirmation; request equality includes that requirement.
Pointer changes, connection state, retries and errors still wake ROOT. Existing
native reorder polling and source Genie curves/durations are unchanged. The
three additional Rust cases cover the actual submit/reply wake policy and
same-token rearming; this is not a new acknowledgement-epoch protocol.

The c14 [four-token diagnostic](artifacts/dock-native-ui/run-20261209-072941-x9s793sw/trace-analysis.md)
found repeated ROOT/immediate-Dock work between active animation paints. It
also retained substantial renderer cost and unassigned timing intervals. The
trace cannot identify GPU completion/presentation or establish hardware FPS.
An exact-pixel [Y-band scissor experiment](artifacts/genie-strip-y-scissor/REPORT.md)
was rejected: all 19 scene pairs matched, but active restore improved only about
0.5% at the median while its p95 increased. The source shader and the same
12/85 strict numerical failures remain unchanged; the experiment was not merged.

The first 4ad2 native run [074712](artifacts/dock-native-ui/run-20261209-074712-2gl8do37/timeout-result.json)
exceeded the existing 240-second limit. Its five owned private processes were
identified and cleaned; no completed application acceptance was inferred.
Read-only debugger attachment was denied by the OS, so its actual blocked
stack was not obtained. The retained [diagnosis](artifacts/pillow-atomic-guard/diagnosis.md)
and installed Pillow path identify a reachable cycle: Pillow holds Python's GIL
waiting for an X reply while another Python thread owns XGrabServer and needs
the GIL to ungrab. The [controlled real-X experiment](artifacts/pillow-atomic-guard/controlled-reproduction.md)
then reproduced that cycle and demonstrated the shared-lock fix. This does not
retroactively supply the missing 074712 stack. The initial experiment's class-
name typo and failed result are also retained.

The sampler now acquires one shared lock around Pillow capture and around the
complete same-connection grab/read/ungrab+sync bracket. Actual screenshot start
and finish timestamps exclude lock waiting; ordinary Xlib queries remain
independent. Decode/PNG work occurs after release. The outer fixture now owns a
separate process group, pins its unreaped leader identity, and cleans that group
on success, error or timeout. It writes separate outer-session evidence and
never converts a timeout into success. The original curve, timing, complete-RGBA,
first-mapping, input and native-order acceptance rules were not relaxed.
[41 sampler CPU cases](artifacts/genie-capture-gil-lock/cpu-tests.log) and
[five process-group watchdog cases](artifacts/pillow-atomic-guard/watchdog-cpu-tests.log)
pass, as does Python compilation.

The same frozen 4ad2 production executable subsequently passes the untraced
[080459 Settings native run](artifacts/dock-native-ui/run-20261209-080459-p8phm3bk/results.json):
three session checks and fourteen checks in each of two complete cycles.
Distinct nonlinear shapes number four and two, respectively. The actual Settings
size changes between cycles, while all native window IDs are reused. Both final
restored main-content regions match their source with maximum RGB error zero;
the actual minimized background fails the same comparator. Four initial native
wrong-order samples were retained and qualify only under the strict fully
transparent, noninteractive first-mapping exception. One unrelated changing-focus
bracket remains UNKNOWN, contributes no accepted content/preparation evidence,
and is not a native-order fault. The [independent audit](artifacts/dock-native-ui/run-20261209-080459-p8phm3bk/acceptance-audit.md)
confirms that the earlier unmapped-flag filtering error is absent and that
process cleanup completed without live members. Previous curve failures and the
071623 rejected false-positive remain intact.

The same binary passes the separate [080657 green-menu regression](artifacts/green-menu-ui/run-20261209-080657-7zgrq6v9/results.json):
all fourteen existing checks and five first-visible comparisons. Material/text
maximum RGB difference is zero for every required opening. Child-menu latency
is 0.480933 seconds, within the unchanged <650 ms gate. This is sampled first-
content evidence, not proof of every scanout or source-equivalent opening delay.
[Build checks](artifacts/dock-confirmation-wake/build-20261209-074626/results.json)
pass formatting, 338 executed Cargo tests, strict all-target Clippy and build.
Two unchanged socket tests retain their prior separate pass; two ignored tests
are not included in the executed count.

After checking all mapped and hidden preview-owned windows, the previous sole
live process 3762965 was stopped before launching the candidate. The
[current preview record](artifacts/dock-confirmation-candidates/4ad2ea3b22b2/live-preview.json)
identifies PID 4176496 and SHA
`4ad2ea3b22b2c99f21d446d965560919128c46653cab01c0947e7cce1ef64885`.
Only Root and Dock are mapped; the existing Genie window is hidden. No working
Settings/Finder window was interrupted. The preview stays open without an exit
timer. These live checks read only process/X11 properties; all automated input,
capture and rendering measurements used private displays.

This is scoped acceptance, not completion of the 1:1 goal or a smoothness/FPS
claim. The next documented source gap is Settings' ordinary 240 ms maximize/
restore effect; its [implementation plan](artifacts/settings-maximize-plan/implementation.md)
keeps the old snapshot unscaled and animates the clip. Menu action ID40 remains
direct native maximize. Rust/egui/Glow remains the framework. Native Wayland,
multiple monitors/DPI, the remaining applications and exact source rasterization
are still open.

### Ordinary Settings maximize and restore

A green button press or title-bar double click now uses the same Settings
transition. The old window content stays at physical pixel size while a
rounded clip moves and changes size over 240 ms. On expansion the texture
fills the new area with the dominant color at the old image's right and
bottom edges. The green-button layout menu still uses its existing native
placement actions. The transition runs with Genie disabled. Reduce Motion
and unprepared native surfaces use the ordinary WM operation.

On composited X11 the temporary surface preserves focus and input routing.
It stays below Dock and verifies its mapped backing image against separated
source regions before borrowing the real window's opacity. KWin can redirect
the WM frame instead of its client. The probe crops that frame using observed
ancestry and client coordinates. WM geometry determines the final clip.
After the real window is shown the snapshot fades and releases its texture.
Neither native backing reads nor Glow callback times measure display scanout.

The [1440 × 900 native run](artifacts/settings-zoom-ui/run-20261210-164102-naaf5ivc/results.json)
passed eight checks on the [frozen candidate](artifacts/settings-zoom-candidates/6b59b6f58782/manifest.json).
It verifies green button down before release, both green-button and title-bar
directions, at least one drawn intermediate frame per transition, same Settings
XID and focus, restored opacity and released lease, plus the direct Reduce
Motion path. The fixture uses private KWin with its own effects disabled and
software OpenGL. Formatting, strict Clippy, the build and 338 Cargo tests
pass. Two unchanged socket tests were filtered from this run.

Earlier attempts remain recorded in `artifacts/settings-zoom-ui/`. They
include a workarea placement mismatch, a KWin client-pixmap BadMatch, and
readback/animation deadlines. The candidate bounds first-frame preparation
separately from motion at 1.5 seconds, so cold opening latency may differ
from the Windows source. The 300 ms scale path is available when growth
cannot be prepared, with separate native validation pending. Native Wayland,
mixed density, other compositor configurations and pixel parity remain open.

The [previous menu run](artifacts/green-menu-ui/run-20261210-163804-39rwo05s/results.json)
caught a second green-button press being lost while the temporary snapshot
owned the Settings visuals. Settings now paints and handles window input when
it receives button or key events during that interval. The
[final candidate's menu regression](artifacts/green-menu-ui/run-20261210-163913-xi4whgfr/results.json)
passes all fourteen checks and five first-visible observations, including
the immediate second green press and the existing layout menu actions.
The same final candidate passes the separate zoom run above.

The candidate's first [Genie regression](artifacts/dock-native-ui/run-20261210-164138-g84mp1kc/results.json)
recorded an actual click that arrived after the overlay disappeared. The
[4ad2 control](artifacts/dock-native-ui/run-20261210-164329-zxedv79z/results.json) passed cycle one, then
failed extra stacking evidence in cycle two. The fixture now triggers on its
existing fast native read and uses a single real pointer/click command. It
requires the actual click to be between completed, stable mapped observations
for the same overlay. The earlier click stays failed under the stricter check.

The [new two-cycle run](artifacts/dock-native-ui/run-20261210-164534-orsd4e0l/results.json) confirms click-through
in both cycles. Cycle one passes. Cycle two recorded one distinct nonlinear
silhouette before minimize, below the existing threshold of two, and failed
before restore. The production Genie curve and renderer are unchanged. The
[acceptance record](artifacts/settings-zoom-candidates/6b59b6f58782/acceptance.json) keeps the failed
regression and the passing zoom/menu results separately. The existing
4ad2 live preview remains open.
