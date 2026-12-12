# Native transparent Dock regression

Run from `rust-teste/linux` with a **frozen** candidate that exposes a native
window titled `WacOS Dock`:

```sh
python3 tests/dock_native_ui.py --binary /absolute/frozen/wacos-linux-preview --scope basic
python3 tests/dock_native_ui.py --binary /absolute/frozen/wacos-linux-preview --scope genie
python3 tests/dock_native_ui.py --binary /absolute/frozen/wacos-linux-preview --scope genie-lifecycle
python3 tests/dock_native_ui.py --binary /absolute/frozen/wacos-linux-preview --scope geometry
python3 tests/dock_native_ui.py --binary /absolute/frozen/wacos-linux-preview --scope menu-action
python3 tests/dock_native_ui.py --binary /absolute/frozen/wacos-linux-preview --scope root-lifecycle
python3 tests/dock_native_ui.py --binary /absolute/frozen/wacos-linux-preview --scope genie --wm-effects
```

These are executable acceptance scopes, **not a claim that the current candidate
has passed them**. Each completed run records its own `results.json` and binary
SHA under `artifacts/dock-native-ui/run-*`. Retain failing runs when correcting
either production or fixture errors; do not turn a partial run into a full pass.

The two-cycle scope is implemented but awaits native validation. The shared
fixture now has one `run_cycle` function containing the original source
assertions; process startup and teardown happen once around it. Ordinary
`genie` still uses one cycle with the existing filenames and result keys.
`genie-lifecycle` writes independent `cycle-01/` and `cycle-02/` source images,
motion timelines, raw RGBA evidence, result/checks and binary hashes. Its
top-level result records the shared native IDs and references both cycle
results. It does not recreate the application or subject between cycles.

The lifecycle hook switches `ALPHA_OUTPUT` before each cycle, after the prior
sampling threads have joined and flushed their images. Each saved full-surface
image can therefore be independently reopened by that cycle's verifier.
The second cycle observes the canary's requested RGB on the actual compositor
screen; an IPC acknowledgement alone cannot pass. The subject is resized only
in Normal state, and its new actual geometry supplies the new source crop and
traffic-light coordinates. This does not claim support for changing a captured
subject's size while it is Iconic. No input or F12 forces refresh during motion.

The [CPU oracle comparison](../artifacts/genie-lifecycle-fixture/source-oracle-comparison.json)
checks that all 40 original native assertions remain in the shared cycle and
that `funnel_measure`, `thumbnail_match` and `thumbnail_error_at` are structurally
unchanged. This is preservation evidence, not a substitute for the pending
native lifecycle run. Any failed cycle retains its evidence and prevents an
overall pass; a second cycle cannot reuse the first cycle's passing checks.

## Isolation and actual observations

The script imports the private-desktop scaffold from `genie_native_ui.py` without
editing its environment or pixel/lifecycle thresholds. It runs a private D-Bus,
temporary XDG configuration and KWin, and an Xvfb display allocated with
`-displayfd`. It rejects display `:0`. The compositor selection owner,
`org.kde.kwin.Compositing.active`, OpenGL backend and software GL renderer must
all be verified. Native device commands and external openers are stubbed; all
Finder content is the existing owned temporary fixture. Processes are reaped.

`basic` uses a real **managed** Tk application covering the root desktop. Its
native click/key log proves input delivery; an override-redirect canary would
not establish the required stacking relationship with an ordinary application.
The X Shape input rectangles, WM input hints, actual window geometry, native
focus and `XQueryTree` ancestor stacking order are also recorded. Root-tree
order includes unmanaged Genie windows omitted by `_NET_CLIENT_LIST_STACKING`.

Captures use passive `XGetImage` through Pillow on the owned display. Root F12
is only a pre-motion render-readiness checkpoint and a check that the root no
longer draws the Dock. It cannot capture a separate native Dock. Never compare
the new root-only F12 image directly with an old entire-desktop screenshot.

## Scopes

| Scope | Required observations |
| --- | --- |
| `basic` | Same-environment static composed pixels against frozen `a6d1237f4e62…`; alpha visual and normal inactive input hint; root image has no second Dock; Dock above a covering managed app in both native stacking and opaque icon pixels; transparent blank delivers a real click; plate and item consume clicks; real Settings item click opens and focuses Settings; menu acquires temporary keyboard focus, Esc/outside consume dismissal, previous focus and input shape restored. |
| `genie` | All existing Finder/Settings Genie assertions, including same-XID minimize/restore, real thumbnail, nonlinear funnel, opacity lease restoration, transparent overlay and true click-through, 600 + 320 ms handoff; additionally visible/content-phase Genie remains below Dock with actual `ABOVE`, and Dock artwork remains visible in actual minimize and restore frames. Only independently proven transparent first-map preparation can be exempted under the contract below. Select Settings with `--application settings`. |
| `genie-lifecycle` | Two complete cycles in one process, reusing the actual root/subject/Dock/Genie XIDs. Before the first map, the same owned Genie XID must actually be observed `IsUnmapped` twice. Between cycles, while that overlay remains hidden, change the existing canary's background and verify actual screen pixels, then resize the Normal subject from 960 × 600 to 1000 × 640. Each cycle independently captures its source and repeats every original curve/pixel/input/time assertion plus the strict preparation/content contract. |
| `geometry` | Actual hover enlarges pixels in bottom/left/right placements; full off-center edge input reveals auto-hidden Dock and leaving hides it; native Dock canvas tracks root move and resize; old bottom edge has no stale Dock pixels. |
| `menu-action` | Real click on the visible Settings context menu's open row; actual native Settings receives focus and keeps both native input focus and WM active status for a passive one-second observation, rather than being overwritten by restoration of the previous canary focus; no click-through, and menu input region/focus hint return to normal. |
| `root-lifecycle` | Actual root Iconic/Normal state transitions retain the same native Dock XID; Dock unmaps while root is hidden, remaps at the restored canvas, and a real Settings icon click still works without click-through. A second cycle starts with a focused Dock menu and verifies focus/shape cleanup instead of reviving a stale full-canvas menu. Root must remain Iconic for a passive half-second observation; explicit minimize must not be undone by restoring stale menu focus. The WM may choose another app or PointerRoot; an actual canary click proves usable input afterward. |

`--scope protocol-probe` is a short diagnostic, not an acceptance replacement.
It opens owned Settings and captures actual Dock/Genie X properties before and
during preparation: named `_NET_WM_WINDOW_TYPE`, `_NET_WM_STATE`,
`WM_TRANSIENT_FOR`, `WM_HINTS`, actual root-tree order and passive alpha. Its
result explicitly marks `diagnostic_only: true`; successful data collection
does not mean that an animation passed.

For `basic`, the default baseline is
`artifacts/genie-native-candidates/a6d1237f4e62/wacos-linux-preview`
(SHA256 `a6d1237f4e62d67c43d8668fd6e88847c70ca567177847d8ff98a9f28d914ce9`).
The script freezes both executables into its temporary directory and records
their actual hashes. It runs them sequentially on the same private desktop
with pristine matching state, canvas, appearance and pointer position. The
bottom 120 physical pixels exclude the varying menubar clock. The strict
maximum RGB difference is one code value. This compares the final compositor
output and detects duplicate alpha composition without inventing a second
software compositor oracle. It does **not** prove cross-driver bit identity.

For `genie`, the original scene's sampler is extended by a read-only X11
observation subclass; no lifecycle or motion thresholds are weakened. Actual
screen icon matching is an additional visibility predicate, not pixel parity
for the full animation. Sampling timestamps are preserved and are not a
render-FPS benchmark. The default private KWin disables its own transition
effects to isolate WacOS; the separate prior Genie `--wm-effects` evidence
continues to have its documented scope.

Native window attributes and tree order are separate X11 queries. A window
can unmap between them. The observer therefore preserves mapping before/after
the tree query and checks that both ancestors are stable; an unmap/reparent
boundary is reported as unknown, not invented as a bad or good stacking order.
The historical mapped-only results below remain intact. Current acceptance
distinguishes a proven transparent first-map preparation buffer from actual
content, using the contract below; every visible/content-phase wrong order
still fails. Both directions require at least two verified content-phase native
samples. The geometry scope first explicitly exits
owned-root maximized/fullscreen state, because a WM may ignore resize requests
to a maximized window. It must then observe the requested root geometry before
the Dock's following geometry can be accepted.

The `geometry` image predicate measures non-canary pixels against the known
solid owned application and compares observed thickness/area before and after
hover. Fully revealed auto-hide must match the same-side stationary small Dock
capture within one RGB code; fully hidden must return to the initial hidden
capture within one code. An area threshold alone can stop at a transition
frame, so it is not used to accept either final state. Default click coordinates come from the source 48 pt three-item Tahoe
layout; the visual bounds are measured independently from the screen. These
checks currently cover 1× DPI, one 1280 × 800 X11 screen, Tahoe light appearance,
and the default pinned Finder/Settings/Trash set. Multi-monitor/DPI changes,
other themes, drag reorder/context submenu fidelity, rapid repeated/cancelled
window effects and arbitrary external X11/Wayland applications remain separate
acceptance work.

## Source focus contract

The Dock's own menu is `shell/src/dock.rs:2420` / `2693`, which shows and
foregrounds a temporary owner before `comum::ctxmenu::show_items`, then hides
it. `comum/src/ctxmenu.rs:2168` exits on owner focus loss, routes keyboard to the
menu, consumes outside left/middle clicks, and lets a right click in the same
owner retarget the menu. Its menubar-forwarding exception remains a separate
integration detail. `shell/src/menus.rs` is the different system-menu proxy
whose keyboard stays with a native HMENU; that proxy is not the Dock's menu
focus contract.

Normal Dock interaction must remain nonactivating. A temporary menu input/focus
lease must end on dismissal without restoring stale focus over an application
explicitly activated by a chosen action. Expanding the input region only while
the menu is open lets a real outside click cancel and be consumed, as upstream.

## Artifacts and failures

Each run retains logs, compositor information, initial state, both relevant
harness copies and hashes, screen PNGs, input events and native window evidence.
`basic` writes `static-baseline-comparison.json`; `geometry` writes
`geometry-observations.json`; `genie` writes native timelines and
`dock-over-genie-pixels.json` alongside the source lifecycle artifacts. Stable
wrong-order observations additionally read the compositor's existing redirected
Genie pixmap with `XCompositeNameWindowPixmap` / `XGetImage`, saving actual
alpha statistics and raw premultiplied RGBA PNGs. This does not request a paint,
and a missing read is unknown. It can distinguish a truly transparent initial
preparation buffer from an incorrectly stacked visible funnel; the native
stacking observation itself is always retained. KWin may redirect only the
outer WM frame: in that case the fixture reads that existing frame pixmap and
crops using the measured client/frame root geometry. It never changes window
redirection. Visual RGB masks come from the real source drawable; a pixmap
XImage can omit them. Basic
and geometry failures are captured before process cleanup, because a later
desktop screenshot alone would conceal the failing native state.

The shared `genie_native_ui.py` startup predicate waits for the exact root and
requested Finder/Settings title instead of assuming any two mapped windows
imply readiness. The additional Dock can satisfy that count too early.
Two optional observation paths are enabled by this Dock fixture; existing
standalone Genie invocations keep their default observation behavior:

- `fast_native_timing`: an independent X11 connection reads only subject
  `WM_STATE`/hidden, and overlay `ABOVE` between two MapState queries. It requests
  a 2 ms sleep and records actual query start/end spans. It performs no image,
  window-tree or alpha queries. Restore handoff uses the conservative span
  between the first observed Normal-state read end and the last mapped-overlay
  read start. The original 0.53 s handoff and 0.28 s settling thresholds remain.
- `independent_native_frames`: a separate thread requests passive captures at
  30 Hz, records actual capture start/end times, and retains RGB images in
  memory. PNG encoding starts only after observation stops. No synthetic frames
  or FPS performance claims are added. The nonlinear-fit threshold, variation
  threshold and requirement for two distinct curved shapes remain unchanged.

Both optional streams preserve the slower complete protocol observations.
Missing critical observations or thread failures cannot pass. Each motion now
records paired UTC/monotonic start/end anchors and a sampling manifest.
`genie_trace_merge.py RUN` can align opt-in `GENIE_TRACE` JSON lines with these
anchors and actual capture intervals. It rejects historical runs lacking an
explicit anchor, binds its inputs by SHA, reports clock drift and identical
captured pixel intervals, and remains diagnostic: CPU callback completion is
not proof of GPU completion or compositor presentation.

## First candidate evidence and retained failures

Candidate SHA256:
`7c8d13f721429368808e87fa77d32ae58e0f075a8a11e6a215f6de337006d672`.

| Run | Outcome and actual boundary |
| --- | --- |
| [`run-20261209-010906-t916z2xs`](../artifacts/dock-native-ui/run-20261209-010906-t916z2xs/results.json) | `basic` completed all 10 checks. Static composed 1280 × 120 region is **exactly identical** to a6 (max RGB 0, MAE 0). Opaque artwork above the covering managed app also differs by 0. Depth 32, input=false, bounded input shape, actual click delivery and menu focus/dismissal/release all passed. |
| [`run-20261209-010941-8h31fca0`](../artifacts/dock-native-ui/run-20261209-010941-8h31fca0/results.json) | Retained **failure**: all previous Genie lifecycle checks passed, but minimize has 23 actual native wrong-order observations. The visible funnel overlays the plate in `funnel-middle.png`. The last minimize and last restore attributes queries straddle unmap and lack a tree snapshot; they are unknown, not further proven inversions. Restore has 26 actual correct-order observations. The subsequent observer fix preserves this distinction; it does not alter this failed result. |
| [`run-20261209-011124-gmktm31c`](../artifacts/dock-native-ui/run-20261209-011124-gmktm31c/results.json) | Retained geometry precondition failure after bottom hover magnification passed. The requested root move/resize itself did not happen: both root and Dock still read 0,0,1280,800. This does not prove a Dock-following bug. The subsequent fixture explicitly clears the owned root's maximized/fullscreen state and records WM state before requesting movement. Other geometry cases did not run and are not counted as passed. |
| [`run-20261209-011524-ybodhjey`](../artifacts/dock-native-ui/run-20261209-011524-ybodhjey/results.json) | The corrected geometry precondition and then-current 8 checks passed: all three hover modes grow observed thickness from 62 to 123 pixels; real root/Dock move/resize to 110,70,1000,680 and old-edge clearing passed. All three off-center edges trigger reveal and subsequent hiding. **This run only establishes auto-hide triggering**, because its old area-based wait can stop mid-transition (bottom final 2863 pixels versus initial hidden bar 2130). Subsequent final-state checks use the stricter matching-raster condition above; no historical JSON is rewritten to imply that stronger acceptance. |

Further candidate evidence (full hashes are in each run's `results.json`):

| Run | Outcome and boundary |
| --- | --- |
| [`run-20261209-012405-4iknnv9e`](../artifacts/dock-native-ui/run-20261209-012405-4iknnv9e/results.json), bd8dd | Retained Genie failure: stack verification did not succeed, so first content presentation timed out and ordinary minimization followed. The original canary assertion says “intercepted,” but the event log proves **no probe click was sent**: mapped overlay and Iconic state never coincided in the needed interval. This is animation non-presentation, not evidence of click interception. Direct client-pixmap reads were unavailable under KWin; later frame-crop diagnostics resolve that observation limitation. |
| [`run-20261209-012537-a0ohk17v`](../artifacts/dock-native-ui/run-20261209-012537-a0ohk17v/results.json), bd8dd | `menu-action` completed all 4 checks. The real context menu row opened Settings, its native input focus and WM active status remained correct for the recorded second, and input/focus policies were released without leaking a canary click. |
| [`run-20261209-012637-puke2utp`](../artifacts/dock-native-ui/run-20261209-012637-puke2utp/results.json), bd8dd | Strict geometry run incomplete after 3 checks due to a **fixture** `NoneType` error. A second mapped-window query lost a temporarily unmapped Dock after the readiness query had found it. The fixture now retains the same successful readiness snapshot rather than discarding its real XID. No product failure or complete geometry pass is inferred. |
| [`run-20261209-012759-kn0qvy97`](../artifacts/dock-native-ui/run-20261209-012759-kn0qvy97/results.json), de391 | Retained Genie non-presentation failure after stack-gate timeout. All 35 actual wrong-order frame/client alpha reads succeeded and were **entirely transparent** (max alpha 0, zero nonzero-alpha pixels). This prevents a false claim of visible content occlusion during preparation, but the requested animation still did not present. The same no-click-attempt distinction applies to the legacy assertion wording. |
| [`run-20261209-013136-fimxgjz4`](../artifacts/dock-native-ui/run-20261209-013136-fimxgjz4/native-protocol-probe.json), de391 | Diagnostic confirms Dock type `DOCK` with empty state, while Genie is `UTILITY` with `ABOVE` and `STAYS_ON_TOP`; both have input=false and no transient parent. Dock lacks the intended above state both before Genie and throughout the three preparation snapshots. All three client-cropped buffers have alpha 0. **Data collection passed; animation acceptance did not.** |

These candidate records do not establish completion of all acceptance scopes
or the full 1:1 port. Subsequent candidate evidence must identify its own hash
and results, while keeping the failures above.

## Later behavior and observation evidence

Candidate `c675ece4a8335534d2e3c5ac20b3356ea50d10034578147d6aea8c6b8cd97425`:

| Run | Outcome and boundary |
| --- | --- |
| [`013532-tqpvvn_t`](../artifacts/dock-native-ui/run-20261209-013532-tqpvvn_t/results.json) | The then-current 11 Genie checks passed, including 23 minimize and 22 restore stable Dock-over-Genie observations. Subsequent property review found restore Genie lacked `ABOVE` in all 23 mapped samples. This run does **not** establish Genie above arbitrary apps; the additional actual-state assertion is now required. |
| [`013626-02q_4ubi`](../artifacts/dock-native-ui/run-20261209-013626-02q_4ubi/results.json) | All 4 root-lifecycle checks passed: the same Dock XID survived both cycles, including an open menu whose previous focus was Root, without reversing explicit root minimization. |
| [`013654-oxhoco8_`](../artifacts/dock-native-ui/run-20261209-013654-oxhoco8_/results.json) | All 10 basic checks passed; static composed pixels again equal a6 exactly. |
| [`013746-8d2dob4s`](../artifacts/dock-native-ui/run-20261209-013746-8d2dob4s/results.json) | All 4 menu-action checks passed. |
| [`013831-06piqdkr`](../artifacts/dock-native-ui/run-20261209-013831-06piqdkr/results.json) | All 8 strict geometry checks passed. Bottom/left/right revealed and hidden final images each differ from their stationary references by **0** RGB codes. This is final-state evidence; the earlier 7c8 triggering evidence is not substituted for it. |

Candidate `44f506ebebf88bd531b36d4ec7ef931984a95d17f4fae0b13a87eff17ceb9fa8`
replays the Genie above request on every actual overlay remap. Its following
Finder runs remain failures, not completed acceptance:

| Run | Outcome and observation boundary |
| --- | --- |
| [`014059-1jwsi8ew`](../artifacts/dock-native-ui/run-20261209-014059-1jwsi8ew/results.json) | Coarse restore sampling reported 0.252125 s below the unchanged 0.28 s settling gate. The actual event interval is bounded by [0.252125, 0.346399] s and contains the source 0.320 s value. It cannot prove a short product hold. This prompted the independent fast native-state stream, not a product-duration change. |
| [`014646-mgs_2jb1`](../artifacts/dock-native-ui/run-20261209-014646-mgs_2jb1/results.json) | Fast native stream captured 615 samples, but the still-coupled screenshot stream had a 79 ms gap and only one distinct qualifying funnel shape. The original shape requirement failed. This prompted independent image capture, without relaxing the shape oracle. |
| [`015112-5gei48jb`](../artifacts/dock-native-ui/run-20261209-015112-5gei48jb/results.json) | Independent image capture still failed with only one distinct qualifying curved shape. The 76 captures have median 33.37 ms and maximum 47.08 ms return intervals; 575 fast native observations have median 0.671 ms and maximum 14.919 ms query spans. Actual RGB in the window region is identical across frames 30–33 (1.015778–1.112832 s), then identical again across frames 34–36 (1.144152–1.210081 s). This establishes displayed plateaus, but cannot by itself distinguish missing draw, GPU completion, or presentation delay. Restore was not reached. |

The last run's [stream analysis](../artifacts/dock-native-ui/run-20261209-015112-5gei48jb/observation-stream-analysis.json)
and [VFR video/provenance](../artifacts/dock-native-ui/run-20261209-015112-5gei48jb/media/README.md)
preserve the failure. The video contains all 76 actual frames with their original
intervals rounded to 1 µs; it adds no intermediate images and is a lossy review
copy, not the pixel oracle. No exact UTC anchor existed in that historical run.
The next diagnostic run must use the explicit new anchors to align production
CPU traces. The private compositor fixture and these observations do not prove
general external-window, multi-monitor, Wayland or full 1:1 completion.

## Transparent first-map preparation contract

This is a strict **Linux adaptation and evidence rule**, following the visible
requirement that **animation cannot cover the Dock and an invisible preparation
window cannot intercept input**. It is not a literal Windows preparation API or
a claim that the source maps an empty window before preparing every animation.
In source commit `8b73e39882c0303e0f8c410b923d132970007551`,
[`genio.rs`](../../shell/src/genio.rs) creates hidden tool windows (lines 203–241,
1138–1177). Its default composition path uses a static snapshot bridge while
minimizing (414–454), commits prepared animation content (731), then shows the
animation window and raises Dock (750–752). After `DwmFlush`, it removes the
bridge (753–757). Restore starts with global opacity zero (713–723). Thus a
mapped window alone does not prove visible content, but the all-zero, same-XID
exception below is the Linux verifier's conservative proof requirement.

The existing **600 + 320 ms** gates target the default `composicao` engine:
580 ms animation (`DURATION`, line 33), a 20 ms end-timer allowance (761), then
real-window restoration behind the final snapshot and a 320 ms settling hold
(132–151, 788–799). The legacy engine differs: it restores at roughly 40% of the
animation and holds the final snapshot for 260 ms (845–856, 879–884). These are
distinct source paths, not interchangeable timing contracts. Source calls
`dock::raise()` after showing the animation (752, 1085), expressing the visible
layering requirement; separate Win32 calls do not prove atomic ordering at
every intermediate instant. No pixel, curve, image-count or timing gate changes.

Only the first mapping following an actual **same-XID `IsUnmapped` (0)**
observation is eligible. An absent name/XID, failed attribute read or
`IsUnviewable` state does not prove that transition. A newly discovered XID
already mapped is explicitly unknown, and an old XID's unmapped observation
cannot qualify a different window. Remapping later in the same motion cannot
start another preparation exemption.
While preparing, the observer reads the existing redirected full 32-bit surface
until it observes nonzero pixels. From that point onward it permanently enters
the content phase for that motion; a later clear image cannot regain an
exemption. Each preparation read is surrounded by native snapshots that must
match exactly: XIDs, client/frame geometry and ancestors, mapping and relative
order, window type and above state, input region, native focus and WM active
window. A change between the earlier fault observation and this bracket also
invalidates the attempted exemption. Ordinary screen/fast-state and correctly
ordered preparation sampling remain passive, without a server grab or synthetic
paint. A detected strict layering fault can use the protected atomic diagnostic
described below; that path must not be described as purely passive.

A preparation exemption additionally requires:

- The **entire** actual client/frame pixmap has RGBA `[0,0,0,0]` everywhere.
  Alpha zero alone is insufficient because nonzero premultiplied RGB can affect
  composition. A cropped clear region cannot stand in for a complete surface.
- Both bracket snapshots have empty input regions and neither native focus nor
  WM active status belongs to Genie.
- The read covers the identical drawable/geometry observed by the bracket.
  Missing buffers/protocol fields or changing mapping/geometry/focus become
  `unknown`; they never mean transparent and do not count as accepted content.

Unknown fault observations block full acceptance. Other boundary observations
remain explicitly unknown and contribute no passing samples. Actual nonzero
content with wrong order or missing above state fails. Any input interception
or activation fails even if the buffer is clear. Raw wrong-order and missing
above timestamps, exemption timestamps, content evidence and unknowns are all
retained separately, including whether the old mapped-only gate would pass.

Raw RGBA evidence stays in bounded memory during sampling. PNG encoding happens
only when that observer stops; after both motions the verifier reopens every
saved full-surface image and checks dimensions, decoded pixel SHA256, maxima
and nonzero counts against the live read. This avoids adding PNG encoding work
to the measured preparation interval. The independent screen and fast-state
streams remain separate from these slower full native brackets.

The observer resolves its XComposite library and native function signatures once
at connection initialization. Each bracket then contains only the necessary
native drawable/geometry queries, `XGetImage`, and a copy into owned raw bytes.
The **after native snapshot runs immediately after that copy**, before releasing
the XImage/pixmap and before NumPy RGBA decoding, maxima, nonzero counts, SHA256,
or evidence-image bookkeeping. The same after-snapshot also runs on failed
reads, which remain unavailable/unknown. The bracket still requires exact
before/after equality and the identical complete surface; no ordering, alpha,
input, timing, or curve threshold changes.

`pixels` records `xgetimage_started_monotonic`,
`xgetimage_returned_monotonic`, `rawcopy_finished_monotonic`, and
`decode_started_monotonic`/`decode_finished_monotonic` when those stages occur.
The existing `before_span`/`after_span` bound the actual native snapshots.
`finished_monotonic` remains the end of pixel postprocessing, **not** the end
of the native bracket. These clocks separate server read/copy time from CPU
postprocessing; neither is an application render-FPS measurement.

This observation-only change follows the retained Settings failure
[`032436-8mg5nlbi`](../artifacts/dock-native-ui/run-20261209-032436-8mg5nlbi/results.json).
Its initial wrong-order sample is real. The complete 964 × 728 WM-frame read is
RGBA zero, but its bracket changes `dock_above` from false to true during a
71.996 ms read-plus-postprocessing interval. That sample **remains UNKNOWN and
the original run remains FAIL**. The interval cannot establish when the layer
change occurred relative to the pixel read. Moving postprocessing outside future
brackets improves attribution without converting this old evidence to a pass;
fresh native validation is still required.

CPU-only checks run with:

```sh
python3 tests/test_dock_preparation.py
```

They cover nonzero RGB with zero alpha, incomplete/changed brackets, first-map
eligibility, no exemption after content, input interference and missing above
with correct Dock order. They also read the retained 7c8 visible wrong-order
and c675 restore-missing-above timelines and prove that missing newer evidence
cannot reclassify them as accepted. These are **offline negative controls**, not
new native runs: 7c8 predates full map bracketing and therefore remains unknown
under the newer evidence contract. Fresh runs of both old frozen executables
using this exact fixture are recorded below as native negative controls. No
historical JSON, pixels or pass/fail result is overwritten.

Five additional CPU checks run the actual read/copy/bracket/decode implementation
with only the X server boundary replaced by a ctypes-backed image. They assert
exact event ordering while deliberately blocking the decoder on an event (no
sleep-based success), overwrite the released XImage allocation to prove the
owned copy survives, and require a state change during the read to remain
UNKNOWN. They also cover failed-read cleanup, nonzero RGB with zero alpha, and
preservation of the retained `032436` UNKNOWN/FAIL. All 16 CPU checks pass; these
are control-flow/byte-decoding tests, not a new compositor or GPU run.

The initial CPU implementation incorrectly treated "no overlay XID found" as
unmapped. This was found during read-only review and corrected before native
contract acceptance. The frozen `66eb0316…` harness run remains diagnostic only;
its results do not validate the corrected same-XID tracker. Three additional
tests exercise the actual runtime tracking helper through absence, changed XID,
failed query, IsUnviewable, first map, content and remap sequences.

### Fresh native negative controls

Both runs use corrected harness SHA256
`1110ecacbaefab6c040b5643ffe54095ab15606b4aad57dbc31f9d86e33f7a88`,
with diagnostic tracing off and owned processes reaped. Both complete the original
9 minimize/restore assertions; neither passes the additional content contract.
The [evidence index](../artifacts/dock-preparation-contract/native-negative-controls.json)
binds binaries, harness, timelines, results and representative full RGBA PNGs:

| Frozen negative control | Actual new evidence |
| --- | --- |
| 7c8, [`021549-5lwex5lb`](../artifacts/dock-native-ui/run-20261209-021549-5lwex5lb/results.json) | Minimize has 8 stable wrong-order samples. **6 have matching complete native brackets and nonzero real RGBA**, classified `visible_bad`; 2 have changing evidence and remain unresolved unknowns. No transparent exemption is awarded. The first representative full surface has 2,805,866 nonzero channel values. |
| c675, [`021649-x6am874f`](../artifacts/dock-native-ui/run-20261209-021649-x6am874f/results.json) | Restore has 8 stable mapped samples without actual `ABOVE`. **7 have matching complete brackets and nonzero real RGBA**, classified `visible_bad`; 1 remains unknown. No transparent exemption is awarded. The saved restore assessment rejects the contract; the process's first raised assertion is an earlier minimize unknown fault, and is not misreported as the restore assertion having run. |

The 11 CPU tests and these native negatives establish that the preparation
classification does not hide the two known real rendering/layering faults.
They do **not** establish that a newer candidate passes the contract. Missing
same-XID unmapped evidence and changing brackets still cannot become a pass.

### Aligned diagnostic candidate

[`run-20261209-020030-2pnjf2qc`](../artifacts/dock-native-ui/run-20261209-020030-2pnjf2qc/results.json)
uses trace-only candidate
`a7759dcb49faa1327a0425d9fc96c6ae10c2a8f257895af4af1d94604cd60ab4`.
It retains **overall failure**: the original 9 lifecycle/pixel checks completed,
but minimize has one stable mapped wrong-order observation and restore has one
stable mapped observation lacking `ABOVE`. The former has an actual zero-alpha
pixmap read after its tree observation, but no surrounding protocol bracket;
the latter has no corresponding pixmap read. Neither is retroactively counted
as passed or silently removed. The source-frame assertions found two distinct
curved shapes this time; a single diagnostic observation does not establish
smoothness or remove the earlier failures.

The [trace/frame correspondence](../artifacts/dock-native-ui/run-20261209-020030-2pnjf2qc/trace-frame-correspondence.json)
binds 253 actual CPU trace records and 73 minimize / 66 restore screenshots.
UTC/monotonic anchor drift is −256 ns and 0 ns respectively (anchor read brackets
under 1.3 µs). The [reproducible diagnostic summary](../artifacts/dock-native-ui/run-20261209-020030-2pnjf2qc/trace-diagnostic-summary.json)
is generated by the adjacent `analyze_trace.py`:

- Minimize's cold first paint has a 121.33 ms CPU wall span; the product starts
  the motion clock afterward. Active samples at elapsed 20.38 and 74.65 ms have
  47.85 and 38.58 ms paint spans. There is then a **121.532 ms gap from one paint
  return to the next paint entry**, with no Genie draw callback in that interval.
  This is evidence of a scheduling gap in addition to renderer call cost; it
  does not attribute the uninstrumented interval to a particular root/WM task.
- Restore active paint calls have median 31.991 ms, maximum 66.688 ms CPU wall
  spans; their begin-to-begin interval reaches 97.716 ms. CPU wall duration can
  include driver work or waiting and is not a GPU fence or display-present time.
- Independent screenshots retain repeated actual pixel regions while these
  events occur. A CPU paint returning does not establish that the compositor
  has presented those pixels; the diagnostic explicitly keeps that distinction.

No original acceptance gate or historical result was rewritten for this
diagnosis. The injected trace makes this a diagnostic candidate, not a new live
release or a substitute for noninstrumented acceptance.


### Final restored body after the overlay disappears

The `genie` and `genie-lifecycle` Dock scopes additionally run
[`genie_restored_body.py`](genie_restored_body.py) for each completed restore.
The original standalone Genie fixture keeps its sampling contract; it does not
claim this extra gate without Dock's explicit `verify_restore_body` flag.
No new F12, exposure, click, wait, or capture is added during restoration.

The oracle compares `source-window.png` with the **last** actual passive restore
frame, and requires `restored.png` to be that same image. Its fixed client-local
body rectangle is `[260, 64, width - 24, height - 32]`: the main-content interior,
excluding the sidebar, toolbar, footer, rounded border and Dock tooltip. The
measured owned-canary rectangle plus a fixed 16 px shadow margin must not overlap
this region. Every RGB channel must differ by at most **1 code**. The real
`minimized.png` is evaluated with the same comparator and must be rejected; WM
NormalState with desktop pixels therefore cannot satisfy the content gate.
This is a content-preservation test, not an oracle for every source UI detail.

The nearest native reads before and after the final XGetImage, and all enclosed
reads, must identify the same overlay XID, actual NormalState/nonhidden subject,
and **raw `MapState == 0` on both overlay attribute reads**. Missing brackets,
failed attribute queries, IsUnviewable, changing identity, or a final frame
without a later read are failures. The test never substitutes an earlier frame.
Each cycle retains its own `restored-body.json`, images, SHA256 values and native
brackets. The complete prior source, curve, timing, opacity and input gates are
unchanged.

CPU baseline evidence is in
[`artifacts/genie-restored-body`](../artifacts/genie-restored-body/README.md):
Settings 2578 and Finder 820 each have 340,704 body pixels with **exactly zero**
restored/source difference. Their real minimized backgrounds have mean absolute
RGB errors 62.229 and 88.254. These historical streams only stored non-viewable
booleans, so their explicitly labelled offline reports do **not** claim the new
raw-IsUnmapped native bracket. The old Finder run remains failed overall. Four
CPU tests cover blank content despite NormalState, unavailable/changed native
states, refusing an earlier favourable frame, and legacy-evidence limitations.


### Retaining failed evidence while collecting the second cycle

Startup retains the single mapped-window snapshot containing both root and
subject. A later query cannot invalidate the XIDs used after readiness.
In `genie-lifecycle`, a fully completed source cycle may continue collecting the
next cycle when only its additional `verify_genie_evidence` assertion fails.
The failed cycle keeps its error, traceback, screenshots, native evidence and
`passed=false`. Geometry and identity failures are not eligible. Fresh native
observations must first prove the same subject Normal/nonhidden and the same
owned overlay actually IsUnmapped; all source failures still abort immediately.
Any retained cycle failure forces the final process/result to FAIL even if the
next cycle succeeds. This adds evidence, not an exemption for a changing
preparation bracket or any other failed gate. See the
[CPU tests, frozen hashes and precise control-flow contract](../artifacts/genie-cycle-collection/README.md).

### Settings two-cycle acceptance with the raw-read bracket

[Run042049](../artifacts/dock-native-ui/run-20261209-042049-8302t9pl/results.json)
uses frozen application `41e1c3f638dc` and fixture `270594c7490b`. Both Settings
cycles pass all 14 checks, preserving root/subject/Dock/overlay identities while
the subject changes from 960×600 to 1000×640 and the hidden canary changes color.
Each cycle contains three distinct nonlinear silhouettes. The final passive
restored main-content regions match the originals exactly (340,704 and 389,504
pixels), with complete Normal/raw-IsUnmapped brackets and rejected real
minimized-background controls. No visible-layer/input violation or unresolved
fault occurs in either direction. This does not reclassify older failures.

All 14 available alpha reads finish raw copying before the after-state query,
and finish that query before decoding. The [analysis](../artifacts/dock-native-ui/run-20261209-042049-8302t9pl/analysis/acceptance.json)
records the individual spans and input hashes: native bracket median/max
21.295/53.457ms, with separate decode median/max 71.590/80.117ms. These include
scheduling and software-renderer contention; they do not measure pure decoding
cost or application FPS. No additional sleeps, alpha exemptions, pixel
threshold changes or substituted final frames were used.

### Atomic native evidence for a strict preparation fault

The later [055212 Settings run](../artifacts/dock-native-ui/run-20261209-055212-rr48i8q9/results.json)
retains its cycle-1 failure. Its sole minimize fault has a complete zero-RGBA
964×728 WM frame, but `dock_above` changes from false to true between the native
snapshots. It remains **UNKNOWN**, not a demonstrated visible wrong-order
surface and not a pass. The first snapshot occurs at 0.665786–0.692688 s, raw
read/copy at 0.692695–0.699109 s, and the second snapshot at
0.699131–0.708167 s. The first Genie paint begins later, at 0.818906 s.

New runs use a short `XGrabServer` scope only when an actual native observation
reports wrong order or missing `ABOVE`. The owner-proof correction obtains the
actual Xlib connection fd through `XConnectionNumber`,
then derives the server PID and UID from that Unix socket's **SO_PEERCRED**.
Before grabbing, it verifies the local nonzero display, the peer UID, and that
PID's actual `/proc` executable, parent PID and startup command. The process must
be the current fixture's direct-child `Xvfb`, launched with `-displayfd` and
`-nolisten tcp`. If the traditional display lock exists, its PID must match the
independently identified peer; an absent legacy lock does not erase the socket
and process ownership proof. A conflicting lock, unverifiable identity, name,
environment marker or `--isolated` alone cannot authorize the operation; guard
failure produces unavailable evidence. No new native pass is claimed for this
guard correction here.

The same Xlib connection performs grab+sync, the complete native before
snapshot, existing redirected full-frame `XGetImage` and owned-byte copy, and
the complete after snapshot. `finally` ungrabs and syncs, including failed
reads and snapshot exceptions. Native resource cleanup uses that connection;
NumPy, statistics, hashes and PNG buffering run only after release. There is
no WM wait, second X connection, compositor redirection, GL call or repaint
request inside the scope. Each probe records its guard identity and acquisition
and release timestamps. Ordinary screen, fast-state and correctly ordered
preparation samples remain unchanged.

All full-frame zero, identity, geometry, exact before/after, input, focus,
first-mapping and content-phase requirements remain intact. A fault that
changes before acquisition still remains UNKNOWN. Nonzero wrong-order pixels
still fail. Earlier results are not reclassified. The grab temporarily delays
other clients, including the WM; these new evidence runs must **not** be used
as timing/performance comparisons with the earlier passive-only runs. Motion
duration, curve tests, screen-frame counts and their thresholds are unchanged.

The previously recorded
`PYTHONPATH=tests python3 -m unittest test_dock_preparation -v` run passed 22 CPU
tests. Its six added tests check server authorization, exact same-connection
ordering, a queued external stack change applied only after release, preserved
nonzero/failed-read failures, acquisition/before/after exception cleanup, and
the ordinary sampling path never grabbing. They use real ctypes pixel bytes
without an X server; they do not establish native acceptance of the later
socket-derived ownership correction. Actual native validation remains a
separate step. An atomic hold delays other clients, including the WM, so it
cannot support an unperturbed passive FPS or timing comparison.

### Review every later mapped observation; retain historical first-map evidence

Fixture `882416c69ae172d061bf4e60f18a35988cec61d0167446e3a631de998cca51c7`
has [28 passing CPU checks](../artifacts/genie-mapped-probe-audit/cpu-tests.log).
Its aggregation no longer discards evidence just because the earlier outer
`overlay_visible` read was false. Every stable mapped relative-order observation
is reviewed, as is any available mapped endpoint returned by
`mapped_probe_endpoints`. A changed before/after bracket remains reviewable
evidence of an UNKNOWN fault, never an automatic transparent exemption. This
also retains mapped input/activation and missing-ABOVE faults that the earlier
outer visibility filter could omit. The strict classifier, complete-pixmap
validation and acceptance thresholds are unchanged.

For new observations only, a subsequent real ordering query that verifies the
same overlay IsViewable at both endpoints updates the ongoing first-mapping
tracker. It preserves the existing same-XID, actual prior IsUnmapped,
closed/prior-mapping and content-seen history; it neither invents an unmapped
observation nor clears that history. Both the earlier attribute read and the
later mapping source are retained. Historical `first_mapping=false` records
are not backfilled with a newly inferred true value.

[Run071623's original result](../artifacts/dock-native-ui/run-20261209-071623-udz7fwbu/results.json)
said PASS. The separate [offline reanalysis](../artifacts/genie-mapped-probe-audit/reanalysis.json)
retains the original result/timeline SHA256 values and now finds **cycle 1 FAIL,
cycle 2 PASS**. Cycle 1 restore includes 17 later native-evidence samples versus
16 initially visible samples; its fault at 0.500648393 s retains the original
false first-mapping flag and therefore remains UNKNOWN, blocking acceptance.
The original files and result are not overwritten, and this reanalysis is not
a new native run.

That historical run actually entered the socket-owned atomic branch twice with
the traditional display lock absent. Cycle 2 minimize supplies a valid complete
transparent-preparation observation; cycle 1 restore still cannot qualify
because its retained first-mapping evidence is false. This proves those two
guard/branch executions, not overall native acceptance or correction of the
earlier UNKNOWN. The new private run with the revised fixture is pending; no
new native pass is claimed here. Atomic holds can affect WM scheduling, so
neither these branch executions nor the CPU checks establish passive FPS or
performance improvement.

### Shared Pillow/atomic-probe mutex and independent session watchdog

Every fixture Pillow screenshot now goes through `fixture.capture_screen`,
using the same `fixture.SCREEN_CAPTURE_LOCK` as the atomic native probe. The
probe acquires that mutex **before** `XGrabServer` and retains it through the
complete native before/read/after bracket, `XUngrabServer` and its final XSync.
The screenshot path holds it only for the actual `ImageGrab.grab` call. This
prevents Pillow's GIL-held XCB reply wait from overlapping a grabbed server
whose Python/ctypes owner needs the GIL to release it. Ordinary ctypes/Xlib
state queries remain independent; decoding, RGB conversion, statistics and PNG
encoding stay outside the lock.

Capture start, finish and duration now delimit the actual Pillow call **after
lock acquisition**. Lock contention is recorded separately as `lock_wait_ms`
and the absolute `capture_lock` timestamps. The probe retains its native grab
timestamps and adds mutex timestamps. A waiting screenshot is not labelled as
an earlier completed frame. The 30 Hz scheduling formula, final-frame shutdown
policy, full-RGBA checks, mapped-evidence review, first-map restrictions and
curve/timing thresholds have not changed. Atomic probes still perturb other
X clients; these runs do not establish passive rendering FPS.

The [shared-lock validation](../artifacts/genie-capture-gil-lock/validation.json)
and [CPU log](../artifacts/genie-capture-gil-lock/cpu-tests.log) record **41
passing CPU tests**, including synchronization, exception cleanup and capture
timestamp cases. Before/after source hashes and static contract checks are
retained there. The separate [080437 real private-Xvfb reproduction](../artifacts/pillow-atomic-guard/run-20261209-080437/results.json)
forced the overlap: the unguarded worker stopped after `server_grab_confirmed`
and `capture_entering`, then timed out after six seconds; the guarded worker
released the grab, returned a real 320x240 screenshot with RGB `[23,49,79]`, and
exited 0. That script uses a painted private root and explicitly records
`diagnostic_only`; its unavailable root/root alpha evidence is not passed off
as Genie content or layering evidence. It reproduces the lock mechanism, not
the unavailable runtime stacks of the earlier 074712 hang.

The outer Dock launcher now calls [run_owned_session](owned_native_session.md)
with the existing **240-second** limit. It creates a new session/process group,
retains its unreaped leader as an identity anchor, and finally cleans only that
owned group on normal exit, timeout or exception. `outer-session.json` records
the original wait outcome and cleanup actions separately; inner `results.json`
is never manufactured or overwritten, and a cleaned-up timeout remains a
failure. [Five process-lifecycle CPU tests](../artifacts/pillow-atomic-guard/watchdog-cpu-tests.log)
passed. Both workers in the controlled reproduction also recorded complete
cleanup with no remaining live group members. These helper checks and the
controlled reproduction **do not constitute a new native Genie PASS**; native
animation and strict preparation/layering acceptance remain separate.
