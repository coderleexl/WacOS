# Window-layout backend probe

This CLI includes the actual `src/window_layout_x11.rs` and pure source geometry.
It does not start a server, compositor or application. Run it **only** inside an
owned Xvfb + KWin/X11 session with `WACOS_LAYOUT_TEST_PRIVATE=1`. It rejects `:0`.
No native test has been executed merely by building this fixture.

```sh
cargo test --offline --manifest-path tests/window_layout_x11/Cargo.toml
cargo build --offline --manifest-path tests/window_layout_x11/Cargo.toml
```

The automated native runner is prepared, but must be scheduled separately from
other native/GPU runs. It creates its own Xvfb, non-compositing KWin, D-Bus session,
temporary HOME/XDG and protocol fixture windows. It checks all 18 actions with an
independent Python transcription, reads geometry/state through Xlib, and tests
same-PID normal windows, skipped roles/types, maximized restoration, constraints,
candidate shortage and stale title/class rejection. It never attaches to `:0`.

```sh
python3 tests/window_layout_x11/run.py \
  --binary artifacts/window-layout-x11-build/debug/window-layout-probe
```

Results and the frozen binary are placed under `artifacts/window-layout-native`.
The initial CPU/build record is `artifacts/window-layout-x11-build/manifest.json`.

## Recorded validation

- The first native run, `artifacts/window-layout-native/run-3te4awih`, failed at
  context creation because the private HOME had no `.Xauthority`. This failure
  remains intact. The backend now follows x11rb's normal connection behavior:
  if reading the authority file fails, submit empty authentication and let the
  actual X server accept or reject it; no server access policy is changed.
- The runner now starts D-Bus with an explicit private configuration **without
  service activation directories**, after setting private runtime/HOME/XDG. It
  cannot auto-activate host portal services or reach the user's system bus.
- `artifacts/window-layout-native/run-20_qvmtd/results.json` passed all **96**
  checks with probe SHA256
  `59561b4024610181b4c18b493b691fb8d5c5afe1f46e511fbc0da7b85568f755`.
  This covers all 18 actions, actual WM geometry/focus, same-backend-PID normal
  clients versus excluded roles, strut workarea, constraints, stale identity and
  insufficient candidates. It does not establish native multi-monitor behavior
  or native-Wayland support; partial-strut/negative-monitor cases have separate
  CPU tests.
- A subsequent final-readback guard rejects geometry or maximize state that
  changed after the successful wait condition. The final guarded binary passed
  all **96 checks** in
  [run-5tv5lqaf/results.json](../../artifacts/window-layout-native/run-5tv5lqaf/results.json):
  probe SHA256 `ebab324b5734b9f043549b522c48f7a222033d11ad1aa305988894d50e8a19e6`,
  backend SHA256 `5d776f0200f7c49572643c9540985202ceae4611fa353e5c79b5a17fd522998f`.
  The independent check covers IDs **1, 2, 10, 11, 12, 13, 20, 21, 22, 23,
  30, 31, 32, 33, 34, 40, 41, 42**, with five checks per action: context workarea,
  result, actual Xlib geometry, unchanged excluded/unselected windows and actual
  original-target activation. Every successful placement records
  `observed == requested`, `error == null`, and the expected maximize state.
  The other six checks verify maximized starting state, restoration before
  placement, stale title/class rejection, fixed-size constraints and too few
  eligible candidates. This is the final native result for the backend; it does
  not substitute for the separate Settings menu UI/input tests.

In that final run, `layout-1` has the probe/backend PID **3494118** and is retained
as the fourth window in action 32, then the sole additional candidate in the
shortage case. The `WacOS Linux` role has that same PID and remains excluded.
The fixed-size case truthfully returns `success:false` and an explicit WM action
restriction; its actual `[416,341,778,583]` frame is preserved instead of claiming
the requested `[0,24,640,800]`. The test verifies the independent readback matches
that reported observation. No exception or relaxed geometry threshold is used.

The executable reads newline-delimited JSON and flushes one response per request.
All rectangle coordinates are **physical root pixels, left/top/right/bottom**.

```json
{"command":"context","pid":123,"title":"fixture A","left":100,"top":100,"right":700,"bottom":500,"pointer_x":160,"pointer_y":120}
{"command":"execute","action":30}
{"command":"quit"}
```

`context` only queries. `execute` rechecks the saved identity and actual working
area, then moves real windows and checks results. The split permits deterministic
stale-identity tests: change title/WM_CLASS/PID or destroy the owned client between
the two requests, and require rejection with no unrelated client movement.

The recorded native fixture uses four normal clients, utility/transient/minimized
clients, an excluded root role, a strut-owning Dock and a fixed-size client. Its
single monitor is 1280×800, with a real top strut yielding `[0,24,1280,800]` as the
workarea. It checks actual KWin frame compensation. GTK client-shadow offsets,
negative monitor coordinates and partial multi-monitor struts currently have CPU
coverage, not a claim of native multi-monitor or GTK-application validation.

The backend uses local X11 Unix sockets and RandR 1.3+ (1.5 monitor objects when
available). XWayland is reported as `XWaylandOnly`, never native-Wayland control.
The reply/flush/setup stream has an operation deadline; WM confirmation waits
are separately bounded. No external window image, user file, or screenshot is
read. Context identity is exact XID/PID/title/raw WM_CLASS/client-leader, not an
unforgeable or permanent XID-generation receipt.
