#!/usr/bin/env python3
"""Control Center interaction test in private Xvfb and D-Bus sessions.

Requires a built preview, Xvfb, xdotool, dbus-run-session and Python GIO bindings.
The MPRIS fixture owns the only controlled player. brightnessctl is replaced by
a logger that refuses writes; networking/audio/Bluetooth tools are disabled.
No real media, brightness, network or Bluetooth setting is changed.
"""

import argparse
from datetime import datetime
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile
import time


PROJECT = Path(__file__).resolve().parents[1]
PNG_END = b"IEND\xaeB`\x82"


def backlight_fixture():
    """Read-only geometry input; no backlight write is ever issued by the test."""
    devices = []
    for directory in Path("/sys/class/backlight").glob("*"):
        try:
            maximum = int((directory / "max_brightness").read_text())
            current_file = directory / "actual_brightness"
            if not current_file.exists():
                current_file = directory / "brightness"
            current = int(current_file.read_text())
            if maximum > 0 and 0 <= current <= maximum:
                devices.append((directory.name, current / maximum))
        except (OSError, ValueError):
            pass
    return devices[0] if len(devices) == 1 else None


def isolated_ui(captures):
    with tempfile.TemporaryDirectory(prefix="wacos-controls-session-") as temporary:
        directory = Path(temporary)
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
            probe.bind(str(directory / "socket-check"))
        runtime = directory / "runtime"
        runtime.mkdir(mode=0o700)
        fake_bin = directory / "bin"
        fake_bin.mkdir()
        write_log = directory / "brightness-actions"
        brightnessctl = fake_bin / "brightnessctl"
        brightnessctl.write_text(
            '#!/bin/sh\nprintf \'%s\\n\' "$*" >> "$WACOS_FAKE_BRIGHTNESS_LOG"\n'
            "printf 'Permission denied\\n' >&2\nexit 1\n"
        )
        brightnessctl.chmod(0o755)
        for program in ("nmcli", "bluetoothctl", "pactl"):
            stub = fake_bin / program
            stub.write_text("#!/bin/sh\nprintf 'Unavailable in isolated UI fixture\\n' >&2\nexit 1\n")
            stub.chmod(0o755)
        reader, writer = os.pipe()
        app = None
        with (directory / "xvfb.log").open("w") as server_log:
            server = subprocess.Popen(
                ["Xvfb", "-displayfd", str(writer), "-screen", "0", "1280x800x24", "-nolisten", "tcp"],
                pass_fds=(writer,), stdout=server_log, stderr=server_log,
            )
            os.close(writer)
            try:
                if not select.select([reader], [], [], 5)[0]:
                    raise RuntimeError("Private Xvfb did not start")
                number = os.read(reader, 64).decode().strip()
                if not number.isdigit():
                    raise RuntimeError("Private Xvfb could not create a display")
                environment = dict(
                    os.environ, DISPLAY=f":{number}", XDG_SESSION_TYPE="x11",
                    XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(directory / "config"),
                    LIBGL_ALWAYS_SOFTWARE="1", WINIT_X11_SCALE_FACTOR="1", GIO_USE_VFS="local",
                    PATH=str(fake_bin) + ":" + os.environ.get("PATH", ""),
                    WACOS_FAKE_BRIGHTNESS_LOG=str(write_log),
                )
                environment.pop("WAYLAND_DISPLAY", None)
                with (directory / "app.log").open("w") as app_log:
                    app = subprocess.Popen(
                        [str(PROJECT / "target/debug/wacos-linux-preview"), "--scene", "controls",
                         "--appearance", "dark", "--capture-dir", str(captures), "--quit-after-ms", "25000"],
                        env=environment, stdout=app_log, stderr=app_log,
                    )

                    def xdo(*arguments):
                        return subprocess.run(
                            ["xdotool", *map(str, arguments)], env=environment, text=True,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=3, check=True,
                        ).stdout

                    deadline = time.monotonic() + 5
                    window = None
                    while time.monotonic() < deadline:
                        try:
                            windows = xdo("search", "--onlyvisible", "--pid", app.pid).strip().splitlines()
                            if windows:
                                window = windows[0]
                                break
                        except subprocess.CalledProcessError:
                            pass
                        time.sleep(0.1)
                    if not window:
                        raise RuntimeError("Preview window did not map: " + (directory / "app.log").read_text()[-2000:])
                    xdo("windowfocus", "--sync", window)
                    time.sleep(1.5)
                    geometry = dict(line.split("=", 1) for line in xdo("getwindowgeometry", "--shell", window).splitlines() if "=" in line)
                    width = int(geometry["WIDTH"])
                    sequence = 0

                    def capture():
                        nonlocal sequence
                        sequence += 1
                        xdo("key", "--window", window, "F12")
                        image = captures / f"capture-{sequence:03}.png"
                        deadline = time.monotonic() + 2
                        while time.monotonic() < deadline:
                            if image.exists() and image.read_bytes().endswith(PNG_END):
                                return
                            time.sleep(0.05)
                        raise RuntimeError(f"Screenshot did not finish writing: {image}")

                    capture()  # Playing, title and artist from the fake MPRIS service.
                    xdo("mousemove", "--window", window, width - 94, 160, "click", "1")
                    time.sleep(1.0)
                    capture()  # Paused.
                    xdo("mousemove", "--window", window, width - 58, 160, "click", "1")
                    time.sleep(1.0)
                    capture()  # Next Fixture title.

                    hardware = backlight_fixture()
                    if hardware:
                        device, actual = hardware
                        initial_x = round(width - 270 + actual * 194)
                        draft_x = round(width - 270 + (0.35 if actual > 0.5 else 0.65) * 194)
                        xdo("mousemove", "--window", window, initial_x, 389)
                        time.sleep(0.2)  # Hit testing needs the pointer's hover frame.
                        xdo("mousedown", "1")
                        time.sleep(0.2)
                        xdo("mousemove", "--window", window, draft_x, 389)
                        time.sleep(0.4)
                        assert not write_log.exists(), "Brightness submitted while the pointer was still held"
                        capture()  # Draft and pressed 20×16 lens enlarged by 1.25.
                        xdo("mouseup", "1")
                        time.sleep(1.0)
                        assert write_log.exists(), "Release did not submit the brightness action"
                        calls = write_log.read_text().splitlines()
                        assert len(calls) == 1 and f"--class backlight --device {device} set " in calls[0], calls
                        capture()  # Read-back value and human-readable denial message.
                        brightness_result = "PASS: no write while held; exactly one rejected fake write on release"
                    else:
                        brightness_result = "SKIP: brightness UI needs exactly one readable backlight (sysfs fixture unit tests still apply)"
                    assert app.poll() is None, "Preview exited unexpectedly"
                    (captures / "RESULT.txt").write_text(
                        "Media: private fixture must observe exactly PlayPause, Next; parent fixture validates this.\n"
                        f"Brightness: {brightness_result}\n"
                        "No user's display or playback was controlled. brightnessctl was a refusing test double.\n"
                    )
                    print(brightness_result)
                    print("Control Center UI evidence:", captures)
            finally:
                os.close(reader)
                if app is not None and app.poll() is None:
                    app.terminate()
                    try:
                        app.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        app.kill()
                        app.wait(timeout=2)
                server.terminate()
                server.wait(timeout=2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=PROJECT / "artifacts/control-center-services")
    parser.add_argument("--isolated", action="store_true", help=argparse.SUPPRESS)
    arguments = parser.parse_args()
    if arguments.isolated:
        isolated_ui(arguments.output)
        return
    arguments.output.mkdir(parents=True, exist_ok=True)
    run = Path(tempfile.mkdtemp(prefix=datetime.now().strftime("run-%Y%m%d-%H%M%S-"), dir=arguments.output.resolve()))
    with tempfile.TemporaryDirectory(prefix="wacos-controls-driver-") as temporary:
        driver = Path(temporary) / "driver"
        command = [sys.executable, str(Path(__file__).resolve()), "--isolated", "--output", str(run)]
        driver.write_text(f"#!{sys.executable}\nimport os\nos.execv({sys.executable!r}, {command!r})\n")
        driver.chmod(0o755)
        subprocess.run(
            ["dbus-run-session", "--", sys.executable, str(PROJECT / "tests/media_mpris_fixture.py"), "--isolated-binary", str(driver)],
            check=True, timeout=40,
        )


if __name__ == "__main__":
    main()
