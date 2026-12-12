#!/usr/bin/env python3
"""Exercise MPRIS reads/actions on a fake player inside a private session bus.

Build the Linux crate first. Requires dbus-run-session, Python GIO bindings and
rustc. No user player is contacted or controlled.
"""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading


NAME = "org.mpris.MediaPlayer2.WacOSFixture"
OBJECT = "/org/mpris/MediaPlayer2"
XML = """<node>
<interface name="org.mpris.MediaPlayer2">
  <property name="Identity" type="s" access="read"/>
  <property name="DesktopEntry" type="s" access="read"/>
</interface>
<interface name="org.mpris.MediaPlayer2.Player">
  <method name="PlayPause"/><method name="Play"/><method name="Pause"/>
  <method name="Next"/><method name="Previous"/>
  <property name="PlaybackStatus" type="s" access="read"/>
  <property name="Metadata" type="a{sv}" access="read"/>
  <property name="CanControl" type="b" access="read"/>
  <property name="CanPlay" type="b" access="read"/>
  <property name="CanPause" type="b" access="read"/>
  <property name="CanGoNext" type="b" access="read"/>
  <property name="CanGoPrevious" type="b" access="read"/>
</interface></node>"""


def serve(binary):
    from gi.repository import Gio, GLib

    connection = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    connection.set_exit_on_close(False)
    connection.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName", GLib.Variant("(su)", (NAME, 0)), None, Gio.DBusCallFlags.NONE, 1000, None)
    state = {"playback": "Playing", "title": "你好 — Fixture", "actions": []}

    def method(_connection, _sender, _path, _interface, name, _parameters, invocation):
        state["actions"].append(name)
        if name == "PlayPause":
            state["playback"] = "Paused" if state["playback"] == "Playing" else "Playing"
        elif name == "Next":
            state["title"] = "Next Fixture"
        invocation.return_value(GLib.Variant("()", ()))

    def property_value(_connection, _sender, _path, _interface, name):
        values = {
            "Identity": GLib.Variant("s", "WacOS Fixture Player"),
            "DesktopEntry": GLib.Variant("s", "wacos-fixture-player"),
            "PlaybackStatus": GLib.Variant("s", state["playback"]),
            "Metadata": GLib.Variant("a{sv}", {
                "xesam:title": GLib.Variant("s", state["title"]),
                "xesam:artist": GLib.Variant("as", ["Fixture Artist", "Second Artist"]),
                "mpris:artUrl": GLib.Variant("s", "file:///tmp/fixture%20cover.png"),
            }),
            "CanControl": GLib.Variant("b", True),
            "CanPlay": GLib.Variant("b", True),
            "CanPause": GLib.Variant("b", True),
            "CanGoNext": GLib.Variant("b", True),
            "CanGoPrevious": GLib.Variant("b", False),
        }
        return values[name]

    interfaces = Gio.DBusNodeInfo.new_for_xml(XML)
    registrations = [connection.register_object(OBJECT, interface, method, property_value, None) for interface in interfaces.interfaces]
    loop = GLib.MainLoop()
    worker = threading.Thread(target=loop.run, daemon=True)
    worker.start()
    try:
        subprocess.run([binary], check=True, timeout=30)
        assert state["actions"] == ["PlayPause", "Next"], state["actions"]
        print("Private MPRIS fixture passed; only fake-player PlayPause/Next were invoked")
    finally:
        for registration in registrations:
            connection.unregister_object(registration)
        connection.close_sync(None)
        loop.quit()
        worker.join(timeout=2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rustc", default=shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc"))
    parser.add_argument("--isolated-binary")
    args = parser.parse_args()
    if args.isolated_binary:
        serve(args.isolated_binary)
        return
    project = Path(__file__).resolve().parents[1]
    deps = project / "target/debug/deps"
    libraries = list(deps.glob("libgio-*.rlib"))
    if not libraries:
        raise RuntimeError("Build the Linux crate first so the existing GIO dependency is available")
    gio = max(libraries, key=lambda path: path.stat().st_mtime)
    with tempfile.TemporaryDirectory(prefix="wacos-mpris-fixture-") as temporary:
        directory = Path(temporary)
        source = directory / "fixture.rs"
        source.write_text(
            "#![allow(dead_code)]\n"
            f"#[path = {json.dumps(str(project / 'src/media.rs'))}] mod media;\n"
            r'''
use media::{MediaAction, MediaStatus, PlaybackState};
fn main() {
    let name = "org.mpris.MediaPlayer2.WacOSFixture";
    let status = MediaStatus::request_preferred(Some(name.into()))
        .recv_timeout(std::time::Duration::from_secs(4)).unwrap();
    assert!(status.available, "{:?}", status.unavailable);
    assert!(!status.partial, "{:?}", status.unavailable);
    let player = status.player.unwrap();
    assert_eq!(player.identity, "WacOS Fixture Player");
    assert_eq!(player.desktop_entry.as_deref(), Some("wacos-fixture-player"));
    assert_eq!(player.title, "你好 — Fixture");
    assert_eq!(player.artists, ["Fixture Artist", "Second Artist"]);
    assert_eq!(player.cover_path, Some("/tmp/fixture cover.png".into()));
    assert_eq!(player.playback, Some(PlaybackState::Playing));
    media::request_action(name.into(), MediaAction::PlayPause)
        .recv_timeout(std::time::Duration::from_secs(4)).unwrap().unwrap();
    assert_eq!(MediaStatus::read_preferred(Some(name)).player.unwrap().playback, Some(PlaybackState::Paused));
    media::perform(name, MediaAction::Next).unwrap();
    assert_eq!(MediaStatus::read_preferred(Some(name)).player.unwrap().title, "Next Fixture");
    assert!(media::perform(name, MediaAction::Previous).is_err());
    assert!(media::perform("org.mpris.MediaPlayer2.WacOSFixtureMissing", MediaAction::PlayPause).is_err());
    println!("MPRIS snapshot/action assertions passed, including unsupported and disappeared player errors");
}
'''
        )
        binary = directory / "fixture"
        subprocess.run([args.rustc, "--edition", "2021", str(source), "-L", f"dependency={deps}", "--extern", f"gio={gio}", "-o", str(binary)], check=True)
        subprocess.run(["dbus-run-session", "--", sys.executable, str(Path(__file__).resolve()), "--isolated-binary", str(binary)], check=True, timeout=20)


if __name__ == "__main__":
    main()
