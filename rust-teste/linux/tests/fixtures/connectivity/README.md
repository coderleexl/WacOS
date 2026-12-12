# Connectivity fixtures

These files are synthetic nmcli, bluetoothctl and pactl replies. The reserved
locally administered addresses and profile UUIDs are test identifiers. There are
no credentials or real network/device identifiers here.

`src/connectivity.rs` includes `tests.rs` as its unit tests. A private `Runner`
receives exact argument arrays and records read/action calls; it never executes
system commands. The fixture changes only its in-memory Wi-Fi/BlueZ/default-sink
state when an explicitly tested action is accepted. Unexpected commands panic,
including scans, pairing, trust, new Wi-Fi connections and moving audio streams.

Coverage includes escaped SSIDs/profile labels, JSON/Unicode descriptions,
unknown vs false states, missing services vs empty lists, saved-profile UUID
activation, credentials/pairing configuration errors, bluetoothctl failure with
exit zero, post-action confirmation, accepted-but-unconfirmed requests, malformed
input and exhausted deadlines. The existing system_status command-helper tests
cover process timeout/reaping and the 64 KiB output limit.

After exporting `pub mod connectivity;`, run:

```sh
cargo test --locked connectivity::tests
```

No test here controls a real device. Physical connection, pairing and audio
routing validation must remain separate from fixture evidence.

`cli.py` supplies strict process-level fake commands for
`python3 tests/control_center_details_ui.py` (run from `linux/` after building).
The UI test starts its own Xvfb and private D-Bus session, uses temporary
configuration, and points the system-bus address at a nonexistent socket. Its
PATH wrappers handle every nmcli/bluetoothctl/pactl call without forwarding any
command to an installed tool. Requirements are Xvfb, xdotool, dbus-run-session,
Python 3 and Pillow. Neither the inherited display nor the normal preview is used.

Fixtures include active Home, saved Work and an unknown secured Wi-Fi network;
paired connected/disconnected Bluetooth devices; and two audio outputs. The test
checks opening text labels causes no action, activating Work passes its exact
UUID/AP/interface, unknown credentials show a configuration message, Bluetooth
connect/disconnect targets the correct addresses, and default-sink selection
passes its exact name. Esc must return to the main grid. The action log must
contain exactly those four actions, with no radio changes, scans, pairing, trust
or moving existing audio streams.

After each action the test waits for a later inventory read and a UI frame, then
retries native F12 captures until the visible connected label or selected icon
matches. Audio must show the old output inactive and the new output blue;
Bluetooth must show the expected selected rows before the next click. Pending
captures are explicitly marked `awaiting-refresh` in `trace.json`; only matched
frames have `visual_state_verified: true`. `fixture-state.json` contains the exact
command log, and all evidence is saved under `artifacts/control-center-details/`.
