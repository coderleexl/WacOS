#!/usr/bin/env python3
"""Exercise real detail widgets against strict fake connectivity commands.

Creates private Xvfb and D-Bus sessions, a temporary config and a fake PATH.
Never connects to :0/system bus or changes a real device. Requires a built app,
Xvfb, xdotool, dbus-run-session and Pillow. F12 captures are app-native screenshots.
"""

import argparse
from datetime import datetime
import fcntl
import json
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile
import time
from PIL import Image, ImageChops, ImageStat


PROJECT = Path(__file__).resolve().parents[1]
HOME_UUID = "11111111-1111-1111-1111-111111111111"
WORK_UUID = "22222222-2222-2222-2222-222222222222"
BT_CONNECTED = "02:00:00:00:10:01"
BT_DISCONNECTED = "02:00:00:00:10:02"
HEADPHONES = "bluez_output.fixture-headphones"


def difference(left, right, region):
    with Image.open(left) as a, Image.open(right) as b:
        return sum(ImageStat.Stat(ImageChops.difference(a.convert("RGB").crop(region), b.convert("RGB").crop(region))).mean) / 3


def isolated(output):
    with tempfile.TemporaryDirectory(prefix="wacos-details-session-") as temporary:
        directory = Path(temporary)
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
            probe.bind(str(directory / "socket-check"))
        state_path = directory / "devices.json"
        state_path.write_text(json.dumps({
            "wifi": HOME_UUID, "bluetooth": {BT_CONNECTED: True, BT_DISCONNECTED: False},
            "sink": "alsa_output.fixture-speakers", "calls": [], "actions": [], "forbidden": [],
        }))
        fake_bin = directory / "bin"
        fake_bin.mkdir()
        fixture = PROJECT / "tests/fixtures/connectivity/cli.py"
        # Explicit interpreter wrappers work without relying on executable mode
        # or resolving symlink names through Python's __file__.
        for program in ("nmcli", "bluetoothctl", "pactl"):
            wrapper = fake_bin / program
            wrapper.write_text(f"#!{sys.executable}\nimport os,runpy\nos.environ['WACOS_CONNECTIVITY_PROGRAM']={program!r}\nrunpy.run_path({str(fixture)!r},run_name='__main__')\n")
            wrapper.chmod(0o755)
        brightness = fake_bin / "brightnessctl"
        brightness.write_text("#!/bin/sh\nexit 2\n")
        brightness.chmod(0o755)
        runtime = directory / "runtime"
        runtime.mkdir(mode=0o700)
        reader, writer = os.pipe()
        app = None
        with (output / "xvfb.log").open("w") as server_log:
            server = subprocess.Popen(["Xvfb", "-displayfd", str(writer), "-screen", "0", "1280x800x24", "-nolisten", "tcp"], pass_fds=(writer,), stdout=server_log, stderr=server_log)
            os.close(writer)
            try:
                assert select.select([reader], [], [], 5)[0], "Private Xvfb did not start"
                number = os.read(reader, 64).decode().strip()
                assert number.isdigit(), "Private Xvfb failed"
                environment = dict(os.environ, DISPLAY=f":{number}", XDG_SESSION_TYPE="x11",
                    XDG_CONFIG_HOME=str(directory / "config"), XDG_RUNTIME_DIR=str(runtime),
                    LIBGL_ALWAYS_SOFTWARE="1", WINIT_X11_SCALE_FACTOR="1", GIO_USE_VFS="local",
                    DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={directory / 'no-system-bus'}",
                    PATH=str(fake_bin) + ":" + os.environ.get("PATH", ""), WACOS_CONNECTIVITY_FIXTURE=str(state_path))
                environment.pop("WAYLAND_DISPLAY", None)
                with (output / "app.log").open("w") as app_log:
                    app = subprocess.Popen([str(PROJECT / "target/debug/wacos-linux-preview"), "--scene", "controls", "--appearance", "dark", "--capture-dir", str(output), "--quit-after-ms", "75000"], env=environment, stdout=app_log, stderr=app_log)

                    def xdo(*args):
                        return subprocess.check_output(["xdotool", *map(str, args)], env=environment, text=True, stderr=subprocess.DEVNULL, timeout=4).strip()

                    deadline = time.monotonic() + 5
                    window = None
                    while time.monotonic() < deadline:
                        try:
                            windows = xdo("search", "--onlyvisible", "--pid", app.pid).splitlines()
                            if windows:
                                window = windows[0]
                                break
                        except subprocess.CalledProcessError:
                            pass
                        time.sleep(0.1)
                    assert window, "Preview window did not map"
                    xdo("windowfocus", "--sync", window)
                    time.sleep(1.3)
                    sequence = 0
                    trace = []

                    def state():
                        with state_path.open() as file:
                            fcntl.flock(file, fcntl.LOCK_SH)
                            return json.load(file)

                    def wait_for(predicate, message):
                        deadline = time.monotonic() + 8
                        while time.monotonic() < deadline:
                            snapshot = state()
                            assert not snapshot["forbidden"], snapshot["forbidden"]
                            if predicate(snapshot):
                                time.sleep(0.35)  # At least one UI frame after the observed read.
                                return snapshot
                            time.sleep(0.08)
                        raise AssertionError(message + ": " + json.dumps(state(), ensure_ascii=False)[-3000:])

                    def after_action_read(snapshot, action, program, args):
                        # An action's own verification read is insufficient: the
                        # detail service refreshes its separate inventory next.
                        positions = [index for index, call in enumerate(snapshot["calls"]) if call == action]
                        return bool(positions) and any(
                            call == {"program": program, "args": args}
                            for call in snapshot["calls"][positions[-1] + 1:]
                        )

                    def click(x, y):
                        xdo("mousemove", "--window", window, x, y)
                        time.sleep(0.1)
                        xdo("click", "1")

                    def escape():
                        xdo("key", "--window", window, "Escape")
                        time.sleep(0.55)

                    def capture(name):
                        nonlocal sequence
                        sequence += 1
                        xdo("key", "--window", window, "F12")
                        image = output / f"capture-{sequence:03}.png"
                        deadline = time.monotonic() + 3
                        while time.monotonic() < deadline:
                            try:
                                with Image.open(image) as candidate:
                                    candidate.verify()
                                break
                            except (FileNotFoundError, OSError, SyntaxError):
                                time.sleep(0.04)
                        else:
                            raise AssertionError(f"Incomplete screenshot: {image}")
                        trace.append({"name": name, "file": image.name})
                        return image

                    def blue(image, y):
                        # Sample inside the circular row icon, outside its white
                        # glyph. Selected blue is (10, 133, 255); inactive glass
                        # inherits the purple wallpaper and has G < R here.
                        with Image.open(image) as screenshot:
                            red, green, blue_value = screenshot.convert("RGB").getpixel((980, y))
                        return green - red > 60 and blue_value > 180

                    def capture_when(name, predicate):
                        deadline = time.monotonic() + 6
                        while time.monotonic() < deadline:
                            image = capture(name)
                            if predicate(image):
                                trace[-1]["visual_state_verified"] = True
                                return image
                            trace[-1]["name"] += "-awaiting-refresh"
                            time.sleep(0.25)
                        raise AssertionError(f"Visible state did not refresh: {name}; last capture {image}")

                    wifi_action = {"program": "nmcli", "args": ["--wait", "3", "connection", "up", "uuid", WORK_UUID, "ifname", "wlan0", "ap", "02:00:00:00:00:02"]}
                    bluetooth_connect = {"program": "bluetoothctl", "args": ["--timeout", "3", "connect", BT_DISCONNECTED]}
                    bluetooth_disconnect = {"program": "bluetoothctl", "args": ["--timeout", "3", "disconnect", BT_CONNECTED]}
                    audio_action = {"program": "pactl", "args": ["set-default-sink", HEADPHONES]}

                    main = capture("main")
                    click(1040, 74)  # Wi-Fi text, not the radio circle.
                    wait_for(lambda s: any(c["program"] == "nmcli" and "UUID,TYPE,NAME" in c["args"] for c in s["calls"]), "Wi-Fi detail did not request profiles")
                    assert state()["actions"] == [], "Opening Wi-Fi details changed a device"
                    wifi = capture("wifi-detail")
                    assert difference(main, wifi, (964, 42, 1256, 320)) > 1.0
                    click(1100, 172)  # Saved Work row.
                    wait_for(lambda s: s["wifi"] == WORK_UUID and after_action_read(s, wifi_action, "nmcli", ["-t", "--escape", "yes", "-f", "UUID,TYPE,NAME", "connection", "show"]), "Saved Wi-Fi profile activation did not refresh the profile inventory")
                    connected = capture_when("wifi-work-connected", lambda image: difference(wifi, image, (1012, 105, 1100, 132)) > 1.0)
                    before = len(state()["actions"])
                    click(1100, 204)  # Unknown Secure, no saved profile.
                    time.sleep(1.0)
                    unknown = capture("wifi-needs-configuration")
                    assert len(state()["actions"]) == before, "An unknown secure network was connected automatically"
                    assert difference(connected, unknown, (380, 378, 900, 422)) > 0.5, "NeedsConfiguration message was not displayed"
                    click(640, 400)  # Dismiss the message; never click system settings.
                    escape()
                    returned = capture("escape-main")
                    assert difference(wifi, returned, (964, 42, 1256, 320)) > 1.0

                    click(1040, 150)  # Bluetooth text.
                    wait_for(lambda s: any(c["program"] == "bluetoothctl" and c["args"] == ["info", BT_DISCONNECTED] for c in s["calls"]), "Bluetooth detail did not read known devices")
                    capture_when("bluetooth-detail", lambda image: blue(image, 118) and not blue(image, 150))
                    click(1100, 150)  # Beta, paired but disconnected.
                    wait_for(lambda s: s["bluetooth"][BT_DISCONNECTED] and after_action_read(s, bluetooth_connect, "bluetoothctl", ["devices"]), "Bluetooth connect did not refresh known devices")
                    capture_when("bluetooth-connected", lambda image: blue(image, 118) and blue(image, 150))
                    click(1100, 118)  # Alpha, initially connected.
                    wait_for(lambda s: not s["bluetooth"][BT_CONNECTED] and after_action_read(s, bluetooth_disconnect, "bluetoothctl", ["devices"]), "Bluetooth disconnect did not refresh known devices")
                    capture_when("bluetooth-disconnected", lambda image: blue(image, 118) and not blue(image, 150))
                    escape()

                    click(1000, 440)  # Sound title, never the volume slider.
                    time.sleep(0.8)
                    capture_when("audio-outputs", lambda image: blue(image, 148) and not blue(image, 180))
                    click(1100, 180)  # Second sink row.
                    wait_for(lambda s: s["sink"] == HEADPHONES and after_action_read(s, audio_action, "pactl", ["--format=json", "list", "sinks"]), "Default audio output switch did not refresh the sink inventory")
                    capture_when("audio-headphones-default", lambda image: not blue(image, 148) and blue(image, 180))
                    escape()
                    capture("final-main")
                    final = state()
                    expected = [
                        wifi_action, bluetooth_connect, bluetooth_disconnect, audio_action,
                    ]
                    assert final["actions"] == expected, final["actions"]
                    assert not final["forbidden"], final["forbidden"]
                    assert app.poll() is None, "Preview exited unexpectedly"
                    (output / "fixture-state.json").write_text(json.dumps(final, ensure_ascii=False, indent=2))
                    (output / "trace.json").write_text(json.dumps(trace, ensure_ascii=False, indent=2))
                    print("PASS: details open without power changes; saved Wi-Fi/BT/default-sink actions match exactly and visible selection refreshes; unknown secure Wi-Fi requires configuration; Escape returns to the grid")
                    print("Evidence:", output)
            finally:
                os.close(reader)
                if app is not None and app.poll() is None:
                    app.terminate()
                    try:
                        app.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        app.kill(); app.wait(timeout=2)
                server.terminate(); server.wait(timeout=2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=PROJECT / "artifacts/control-center-details")
    parser.add_argument("--isolated", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.isolated:
        isolated(args.output)
        return
    args.output.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime("run-%Y%m%d-%H%M%S-"), dir=args.output.resolve()))
    subprocess.run(["dbus-run-session", "--", sys.executable, str(Path(__file__).resolve()), "--isolated", "--output", str(output)], check=True, timeout=85)


if __name__ == "__main__":
    main()
