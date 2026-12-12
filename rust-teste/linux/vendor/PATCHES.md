# Local dependency patches

## winit 0.30.13 — X11 Enter/motion cursor cache

The main Linux workspace overrides crates.io `winit` with
`vendor/winit-0.30.13` through `[patch.crates-io]`. The version stays **0.30.13**;
eframe 0.33.3, egui-winit 0.33.3 and glutin-winit 0.5.0 all resolve to this same
package. The independent GPU/capture fixture workspaces have their own
manifests and are not changed by this workspace-local patch.

### Provenance and inventory

- Published package: [winit 0.30.13 crate archive](https://static.crates.io/crates/winit/winit-0.30.13.crate).
- Archive SHA256: `a6755fa58a9f8350bd1e472d4c3fcc25f824ec358933bba33306d0b63df5978d`, matching the former crates.io checksum in this workspace's lockfile.
- Packaged VCS commit: `e9809ef54b18499bb4f2cac945719ecc2a61061b`, as recorded in the retained `.cargo_vcs_info.json`.
- License: Apache-2.0; the complete original `LICENSE` is retained.
- All **217 published files** are present, including original manifests, package lockfile, examples, tests and documentation. The cursor patch changes `src/platform_impl/linux/x11/event_processor.rs`; the passive-tool-surface fixes below change `src/platform_impl/linux/x11/window.rs` and add the pure policy helper `initial_surface.rs` alongside it.
- Registry extraction marker `.cargo-ok` was omitted; it is not part of the published archive. A registry checksum stamp is not used for this modified path dependency. The global registry/cache was read only.
- Original `event_processor.rs` SHA256: `eefe47e789dae7cd56f3579eb292935d6237c886d486688ed2649b2aa6a76237`.
- Patched `event_processor.rs` SHA256: `364dfa71201aa45f2008cbe542e9d4756fa6ee2960e5ec3a36efb8e88914e251`.

The main `Cargo.lock` retains every package/version/dependency edge. Its only
package change is removal of winit's registry source/checksum, because winit now
resolves to this local path. Offline Cargo initially reselected an unrelated
Windows-only `winapi-util` dependency edge; that edge was restored before
validation so this patch carries no unrelated resolution change.

### Failure and minimal change

The original `xinput2_mouse_enter` emits `CursorEntered`, then a synthetic
`CursorMoved` using the Enter event's coordinates, without updating the window's
`cursor_pos`. `xinput2_mouse_motion` deduplicates later motion against that cache.
After leaving and raising a window, a single motion back to its earlier position
can therefore be suppressed even though consumers last received a different
position from Enter. egui-winit then attaches that stale position to button
events, so the visually targeted Dock item is not hit.

The patch updates the same per-window cache to the exact coordinates about to
be emitted. It keeps the existing live-window check, event order and coordinate
units. The existing shared-state mutex protects the assignment and is released
before either event callback. There is no new unsafe code, platform API,
background task or synthetic pointer event. Windows, macOS and Wayland code,
Cargo features and package dependencies are unchanged. The later passive-surface fix
below is independent of this cursor-cache correction.

```diff
@@ -1209,7 +1209,14 @@ impl EventProcessor {
             }
         }

-        if self.window_exists(window) {
+        if self
+            .with_window(window, |window| {
+                // Keep XI_Motion deduplication in sync with the CursorMoved
+                // event emitted below, including enters without prior motion.
+                window.shared_state_lock().cursor_pos = Some((event.event_x, event.event_y));
+            })
+            .is_some()
+        {
             let position = PhysicalPosition::new(event.event_x, event.event_y);
```

This is a local correction, not an upstream release or framework upgrade. When
updating winit later, compare its Enter/motion bookkeeping and remove this
override only after the same native regression passes without it.

### Validation

```sh
cd rust-teste/linux
cargo build --locked --offline
cargo clippy --locked --offline --all-targets -- -D warnings
cargo tree --locked --offline -i winit@0.30.13
python3 tests/finder_ui.py --dock-return --direct-pointer
```

The behavior test uses an owned Xvfb, isolated configuration and private files.
It deliberately uses a **single** pointer motion to the target after raising
the root window, with no intermediate movement workaround. It exercises both
GoTo and inline-rename return through the real root Dock, checks the physical
pointer position and verifies that the pending rename did not alter its file.
No test connects to the user's display or modifies the normal preview.

The frozen unpatched application
`8c824cd237cbb5fc21e6a11bd5b7623e74c21affeac87ab6228389f34869866a`
failed this exact route in
`artifacts/finder-ui/run-20261208-194311-f5p1qn3j/`: X11 reported the pointer at
`(677,766)` on the root window, but Finder remained in `00-alpha` after the
second Dock click. The patched application
`41d40c1d9cb666a28723eba93fc7291713241163a30cf031a4c7e7bd942a12bc`
passed the same route, including both Dock returns and preservation of the
pending rename's source file, in
`artifacts/finder-ui/run-20261208-194534-r8eeg4t3/results.json` (eight captures).
The independent comparison in
`artifacts/finder-ui/pointer-cache-comparison-20261208.json` confirms identical
single-motion input: each of the two root clicks uses only `(677,766)`, with
matching X-server pointer coordinates and no intermediate movement. The locked
offline build, all-target strict Clippy and single-version dependency tree also
passed for this candidate.

## winit 0.30.13 — non-activating X11 tool surfaces

The first native Genie overlay used `active=false`, type `Tooltip`, and an empty
input shape. In its first actual composited X11 run, it nevertheless became
`_NET_ACTIVE_WINDOW`: X11's window creation path does not implement `active`,
and KWin did not infer a no-focus policy from the window type alone. Mouse
passthrough succeeded, so it did not establish keyboard-focus safety.

Before mapping an **inactive Tooltip, Dock or Utility**, `window.rs` now sets the
ICCCM `WM_HINTS` input field to false. The exact condition is `!active` and at
least one requested X11 window type matching `Tooltip | Dock | Utility`. Active
windows and all other window types retain their existing focus behavior. The implementation does not focus a previous window afterwards,
which would still allow a transient focus steal. It does not change global WM
settings or introduce a replacement window backend.

- Published `window.rs` SHA256: `caa0e303e2d1956020b1c27ead24dbe9c45fa73559ab38fea9a71d5e111ba8c7`.
- Focus-only patched SHA256: `42c2e0c5a2be2e476f28c22ac4153a76bc4f2cc9bbb11cd68c140826b1679d66`; the later initialization patch has its own hashes below.
- Historical Tooltip-only SHA256: `dd019ba72dfea6ad8f4d305df517625f83e10cc99f16df3364581e72922836f3`.
- [Historical Tooltip-only minimal patch](../artifacts/genie-native-candidates/a6d1237f4e62/winit-passive-tooltip.patch).
- Retained failure: `artifacts/genie-native-ui/run-20261209-003407-21hgngao/`,
  executable `576bbe67ea42ad210b4fee4c5dad041f193a1cf88d009c2c4a44a69762af27bf`.
  Its passive timeline observed the overlay taking focus at 0.4186 s while its
  input shape was empty. The corrected Finder run
  `artifacts/genie-native-ui/run-20261209-003919-kycej9gq/` and Settings run
  `run-20261209-004023-94h09bc9/` both keep the overlay out of
  `_NET_ACTIVE_WINDOW` throughout minimize and restore. Each overlay is depth
  32 with an empty input shape, and a real click reaches the separate underlying
  test canary. The exact frozen executable is `a6d1237f4e62…`; ordinary native
  windows still restore and take focus correctly. These are actual X11 results,
  not claims inferred from compilation or unit tests.

The application also requests transparency on the ROOT viewport because eframe
selects one shared Glow configuration from that viewport. An opaque ROOT config
made transparent child corners and the Genie background black even under an
active compositor. That application-level setting is separate from this patch.

### Independent Dock and Utility extension

The permanent transparent Dock uses an inactive `Dock` viewport. Its default
no-input hint prevents mapping or ordinary plate clicks from stealing keyboard
focus; the application's X11 owner temporarily enables focus for an open Dock
menu and restores that lease afterwards. This patch sets only the initial hint,
not an unconditional lifetime ban on focus. The [7c8 basic native result](../artifacts/dock-native-ui/run-20261209-010906-t916z2xs/results.json)
verifies the depth-32 surface, initial `WM_HINTS.input=false`, actual underlying
application clicks, menu focus/return, and exact composed pixels against the
prior root-drawn Dock.

The first Dock/Genie integration still failed its [relative stacking check](../artifacts/dock-native-ui/run-20261209-010941-8h31fca0/results.json).
The later [bd8 candidate](../artifacts/dock-native-ui/run-20261209-012405-4iknnv9e/results.json)
waited for an actual Dock-above-overlay acknowledgement before drawing its first
snapshot, but KWin's Tooltip popup layer remained above the managed Dock layer.
The gate therefore withheld animation content and timed out into native fallback;
that run is retained as a failure. The application now requests inactive
`Utility` for the Genie tool surface, corresponding to the original dedicated
tool window; the initial no-focus condition includes that type as well.

The [de391 candidate manifest](../artifacts/dock-native-candidates/de3912c259c9/manifest.json)
records the current source hash and 238 application tests, formatting, strict
all-target Clippy and build passes. Its [Utility/Dock native run](../artifacts/dock-native-ui/run-20261209-012759-kn0qvy97/results.json)
also timed out before presenting animation content. Thirty-five actual RGBA
readbacks during the wrong stacking order all had zero alpha; the first-content
gate protected the screen but the desired animation did not run. Utility alone
therefore does not establish correct sibling ordering. This does not alter
winit's package version, Wayland behavior,
the rendering framework or the Genie GPU shader. The older Tooltip-only native
passes above establish their recorded scope, not the new Utility ordering.


A later [native protocol probe](../artifacts/dock-native-ui/run-20261209-013136-fimxgjz4/native-protocol-probe.json)
separates initial no-focus hints from stacking: the actual mapped Utility window
had ABOVE state, but Dock did not. The application-level [c675 candidate](../artifacts/dock-native-candidates/c675ece4a833/manifest.json)
therefore verifies mapped Dock ABOVE readback before relative restacking. It
passes 243 tests, formatting, strict Clippy and build. The subsequent
[Genie/Dock native test](../artifacts/dock-native-ui/run-20261209-013532-tqpvvn_t/results.json)
passes 11 checks, including both relative stacking and nonactivation; the
[ROOT lifecycle test](../artifacts/dock-native-ui/run-20261209-013626-02q_4ubi/results.json)
passes four checks. This change does not add another vendor patch: the `window.rs` hash and
inactive `Tooltip | Dock | Utility` condition above were unchanged at that checkpoint.


The `c675` native Genie pass above covers relative Dock ordering. Its retained
[protocol review](../artifacts/dock-native-ui/run-20261209-013532-tqpvvn_t/overlay-topmost-review.json)
subsequently found that the animation surface lost ABOVE on restore. The next
[44f506 application candidate](../artifacts/dock-native-candidates/44f506ebebf8/manifest.json)
reapplies the level after each map and requires actual ABOVE readback for both
surfaces before allowing animation content. Later native results and the next
initialization correction are recorded below; that application-level change did
not itself modify the vendor source or initial-focus condition.

## winit 0.30.13 — transparent tool surface initialization

The [820 Settings run](../artifacts/dock-native-ui/run-20261209-022306-ykjeuc8t/results.json)
read a nontransparent initial redirected WM-frame surface while the Genie
client lacked ABOVE. The full before/after native bracket was unchanged. This
is retained as a failure; it is not proof that the user saw a flash or that only
the client background caused the entire frame image.

The X11 creation path previously specified no background, and requested its
level through an asynchronous client message after mapping. The patch defines
pixel-zero background only when the actual visual is 32-bit TrueColor with
unused RGB bits, transparency is requested, and the window is an inactive
Tooltip, Dock or Utility. It also clears that owned client before mapping.
This does not clear a GLX backbuffer or the WM-owned frame; actual native
readback remains necessary. Ordinary windows retain their existing paths.

For these surfaces the requested level is retained. Before first mapping, or
after actual withdrawal, the initial `_NET_WM_STATE` property merges ABOVE/BELOW
with the existing unrelated atoms. Withdrawal requires actual Unmapped state
and an absent WM_STATE property or a valid two-item Withdrawn value. Existing
empty, short, oversized, Normal and Iconic state properties do not authorize
direct rewriting. Managed windows continue to use client messages, and a mapped
request is retained to handle asynchronous WM withdrawal races. The application
still verifies actual state and relative Dock stacking before drawing content.

- `window.rs` SHA256: `2bd79501d3a6c604c29e3e8a6c439410fd6aed2d95424ad528ffa4cd16732f56`.
- Added `initial_surface.rs` SHA256: `f7fe238c96c037189b326db6d5ccb0dddebe65deaa9701a36f9a46fd3e0fbfe6`.
- [Four pure policy tests](../artifacts/native-initialization/policy-validation.json) cover scope, malformed/managed states and preserving unrelated atoms.
- [Application candidate](../artifacts/dock-native-candidates/2578e38df6a5/manifest.json): 245 application tests, formatting, strict all-target Clippy and build pass. These checks do not substitute for native first-map/repeated-map acceptance.

Separately, the application now registers the hidden 1×1 Genie viewport when
the effect is enabled, matching upstream `genio::create`/`comp_init`, and retains
it across later disabling/restoring. This adds no visible window or animation
clock. A headless coordinator check verifies its viewport output; actual native
identity and invisibility belong to the integration checks.
