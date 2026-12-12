#!/usr/bin/env python3
"""Verify --live-backdrop in the actual eframe app using only a private Xvfb.

Run from any directory after building the main binary:
  python3 tests/backdrop_x11/integration.py
Requires Xvfb, libX11, xdotool, xprop and Pillow. Never uses the user's DISPLAY.
"""
import ctypes as c
import ctypes.util
import json
import os
from pathlib import Path
import re
import select
import socket
import subprocess
import tempfile
import time

from PIL import Image, ImageChops, ImageStat

PROJECT = Path(__file__).resolve().parents[2]
OUTPUT = PROJECT / "artifacts/backdrop-integration"
BINARY = PROJECT / "target/debug/wacos-linux-preview"


def main():
    OUTPUT.mkdir(parents=True, exist_ok=True)
    (OUTPUT / "results.json").unlink(missing_ok=True)
    x11 = c.CDLL(ctypes.util.find_library("X11"))
    signatures = {
        "XOpenDisplay": ([c.c_char_p], c.c_void_p),
        "XDefaultRootWindow": ([c.c_void_p], c.c_ulong),
        "XCreateSimpleWindow": ([c.c_void_p, c.c_ulong, c.c_int, c.c_int, c.c_uint, c.c_uint, c.c_uint, c.c_ulong, c.c_ulong], c.c_ulong),
        "XInternAtom": ([c.c_void_p, c.c_char_p, c.c_int], c.c_ulong),
        "XChangeProperty": ([c.c_void_p, c.c_ulong, c.c_ulong, c.c_ulong, c.c_int, c.c_int, c.POINTER(c.c_ubyte), c.c_int], c.c_int),
        "XMapWindow": ([c.c_void_p, c.c_ulong], c.c_int),
        "XMoveWindow": ([c.c_void_p, c.c_ulong, c.c_int, c.c_int], c.c_int),
        "XSetWindowBackground": ([c.c_void_p, c.c_ulong, c.c_ulong], c.c_int),
        "XClearArea": ([c.c_void_p, c.c_ulong, c.c_int, c.c_int, c.c_uint, c.c_uint, c.c_int], c.c_int),
        "XCreatePixmap": ([c.c_void_p, c.c_ulong, c.c_uint, c.c_uint, c.c_uint], c.c_ulong),
        "XCreateGC": ([c.c_void_p, c.c_ulong, c.c_ulong, c.c_void_p], c.c_void_p),
        "XSetForeground": ([c.c_void_p, c.c_void_p, c.c_ulong], c.c_int),
        "XFillRectangle": ([c.c_void_p, c.c_ulong, c.c_void_p, c.c_int, c.c_int, c.c_uint, c.c_uint], c.c_int),
        "XSync": ([c.c_void_p, c.c_int], c.c_int),
        "XCloseDisplay": ([c.c_void_p], c.c_int),
    }
    for name, (args, result) in signatures.items():
        function = getattr(x11, name)
        function.argtypes, function.restype = args, result

    with tempfile.TemporaryDirectory(prefix="wacos-live-backdrop-") as temporary:
        directory = Path(temporary)
        # Fail promptly in restricted sandboxes instead of letting Xvfb retry
        # thousands of display numbers when Unix socket creation is prohibited.
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
            probe.bind(str(directory / "socket-check"))
        reader, writer = os.pipe()
        display = app = None
        with (OUTPUT / "xvfb.log").open("w") as server_log, (OUTPUT / "app.log").open("w") as app_log:
            server = subprocess.Popen([
                "Xvfb", "-displayfd", str(writer), "-screen", "0", "1280x800x24",
                "+extension", "Composite", "+extension", "RENDER", "+extension", "SHAPE", "-nolisten", "tcp",
            ], pass_fds=(writer,), stdout=server_log, stderr=server_log)
            os.close(writer)
            try:
                if not select.select([reader], [], [], 5)[0]:
                    raise RuntimeError("Private Xvfb startup timeout")
                number = os.read(reader, 64).decode().strip()
                assert number.isdigit(), (OUTPUT / "xvfb.log").read_text()
                address = f":{number}"
                display = x11.XOpenDisplay(address.encode())
                assert display, "Cannot connect to the private fixture display"
                root = x11.XDefaultRootWindow(display)

                def atom(name):
                    return x11.XInternAtom(display, name.encode(), 0)

                def prop(window, name, kind, values):
                    data = (c.c_ulong * len(values))(*values)
                    x11.XChangeProperty(display, window, atom(name), atom(kind), 32, 0, c.cast(data, c.POINTER(c.c_ubyte)), len(values))

                # The base is a real wallpaper pixmap, never a screenshot.
                wallpaper = x11.XCreatePixmap(display, root, 1280, 800, 24)
                gc = x11.XCreateGC(display, wallpaper, 0, None)
                x11.XSetForeground(display, gc, 0x141E28)
                x11.XFillRectangle(display, wallpaper, gc, 0, 0, 1280, 800)
                prop(root, "_XROOTPMAP_ID", "PIXMAP", [wallpaper])
                fixtures = []
                for x, y, w, h, color in [(160, 500, 560, 300, 0xB82030), (580, 570, 600, 230, 0x1850D0)]:
                    window = x11.XCreateSimpleWindow(display, root, x, y, w, h, 0, 0, color)
                    prop(window, "_NET_WM_PID", "CARDINAL", [os.getpid()])
                    x11.XMapWindow(display, window)
                    fixtures.append(window)
                prop(root, "_NET_CLIENT_LIST_STACKING", "WINDOW", fixtures)
                prop(root, "_NET_CLIENT_LIST", "WINDOW", fixtures)
                x11.XSync(display, 0)
                env = dict(os.environ, DISPLAY=address, XDG_SESSION_TYPE="x11", WINIT_UNIX_BACKEND="x11", XDG_CONFIG_HOME=str(directory / "config"))
                env.pop("WAYLAND_DISPLAY", None)

                def run(*args, timeout=5):
                    return subprocess.check_output(args, env=env, text=True, timeout=timeout).strip()

                for path in OUTPUT.glob("capture-*.png"):
                    path.unlink()
                app = subprocess.Popen([
                    str(BINARY), "--live-backdrop", "--scene", "controls", "--appearance", "dark",
                    "--capture-dir", str(OUTPUT), "--quit-after-ms", "22000",
                ], env=env, stdout=app_log, stderr=app_log)
                window = int(run("xdotool", "search", "--sync", "--onlyvisible", "--name", "^WacOS Linux$", timeout=10).splitlines()[-1])
                run("xdotool", "windowmove", str(window), "0", "0")
                run("xdotool", "windowfocus", str(window))
                pid_text = run("xprop", "-id", str(window), "_NET_WM_PID")
                pid_match = re.search(r"=\s*(\d+)", pid_text)
                assert pid_match and int(pid_match.group(1)) == app.pid, pid_text
                # Repaint fixture backgrounds into redirected storage after the
                # app connects; all affected windows belong to this test.
                for fixture in fixtures:
                    x11.XClearArea(display, fixture, 0, 0, 0, 0, 0)
                x11.XSync(display, 0)
                time.sleep(1.4)

                def capture(index):
                    path = OUTPUT / f"capture-{index:03}.png"
                    run("xdotool", "windowfocus", "--sync", str(window))
                    focus = int(run("xdotool", "getwindowfocus"))
                    assert focus == window, (focus, window)
                    run("xdotool", "keydown", "F12")
                    time.sleep(0.15)
                    run("xdotool", "keyup", "F12")
                    deadline = time.monotonic() + 10
                    while True:
                        if app.poll() is not None:
                            raise RuntimeError(f"App exited unexpectedly ({app.returncode}): {(OUTPUT / 'app.log').read_text()}")
                        try:
                            with Image.open(path) as image:
                                result = image.convert("RGB").copy()
                            assert result.size == (1280, 800), result.size
                            return result
                        except (FileNotFoundError, OSError):
                            if time.monotonic() >= deadline:
                                raise RuntimeError(f"Screenshot timeout: {(OUTPUT / 'app.log').read_text()}")
                            time.sleep(0.03)

                first = capture(1)
                ready_lines = [line[len("BACKDROP_READY "):] for line in (OUTPUT / "app.log").read_text().splitlines() if line.startswith("BACKDROP_READY ")]
                assert ready_lines, "Main app did not report a valid accepted backdrop frame"
                ready = json.loads(ready_lines[0])
                assert window in ready["excluded"], ready
                assert all(fixture in ready["captured"] for fixture in fixtures), ready
                assert ready["has_client_content"] is True, ready
                # The app is opaque and above both fixture windows. Exact
                # fixture pixels in its image prove capture excludes itself.
                first_samples = {(300, 550): (184, 32, 48), (1100, 650): (24, 80, 208), (50, 400): (20, 30, 40)}
                for point, expected in first_samples.items():
                    assert first.getpixel(point) == expected, (point, expected, first.getpixel(point))
                assert app.poll() is None, "F12 unexpectedly closed the main app"
                # Change only the background fixture: the shell and glass
                # coordinates remain static, exposing stale cache/feedback bugs.
                x11.XSetWindowBackground(display, fixtures[1], 0x18D0A0)
                x11.XMoveWindow(display, fixtures[1], 700, 550)
                x11.XClearArea(display, fixtures[1], 0, 0, 0, 0, 0)
                x11.XSync(display, 0)
                time.sleep(1.0)
                second = capture(2)
                assert second.getpixel((1100, 650)) == (24, 208, 160)
                assert second.getpixel((620, 650)) == (184, 32, 48)
                dock_delta = ImageStat.Stat(ImageChops.difference(first, second).crop((400, 745, 900, 790))).mean
                assert sum(dock_delta) / 3 > 3, dock_delta
                # With the background now fixed, a later sample must remain
                # stable instead of accumulating another copy of glass/UI.
                time.sleep(1.0)
                third = capture(3)
                stable_delta = ImageStat.Stat(ImageChops.difference(second, third).crop((200, 500, 900, 700))).mean
                assert max(stable_delta) < 0.2, stable_delta
                # Theme changes must not replace the live texture with bundled
                # wallpaper while the worker's identical-frame cache is warm.
                run("xdotool", "mousemove", "--window", str(window), "996", "302", "click", "1")
                time.sleep(0.8)
                light = capture(4)
                state = json.loads((directory / "config/wacos-linux-preview/state.json").read_text())
                assert state["dark"] is False, "Appearance click did not actually switch the theme"
                live_samples = {(300, 550): (184, 32, 48), (1100, 650): (24, 208, 160), (50, 400): (20, 30, 40)}
                for point, expected in live_samples.items():
                    assert light.getpixel(point) == expected, ("appearance", point, expected, light.getpixel(point))
                # egui's inner_rect includes keyboard zoom. Native scale alone
                # would crop the wrong desktop area and visibly move the blocks.
                run("xdotool", "key", "--clearmodifiers", "ctrl+plus")
                time.sleep(0.8)
                zoomed = capture(5)
                zoom_ui_delta = ImageStat.Stat(ImageChops.difference(light, zoomed).crop((940, 40, 1260, 500))).mean
                assert sum(zoom_ui_delta) / 3 > 2, ("Zoom shortcut had no visible effect", zoom_ui_delta)
                for point, expected in live_samples.items():
                    assert zoomed.getpixel(point) == expected, ("zoom", point, expected, zoomed.getpixel(point))
                # Test edges too: solid interior samples alone could hide a
                # small offset or a wrongly rescaled capture.
                edge_samples = {(159, 530): (20, 30, 40), (160, 530): (184, 32, 48), (699, 650): (184, 32, 48), (700, 650): (24, 208, 160)}
                zoom_edge_error = 0
                for point, expected in edge_samples.items():
                    actual = zoomed.getpixel(point)
                    error = max(abs(a - b) for a, b in zip(actual, expected))
                    zoom_edge_error = max(zoom_edge_error, error)
                    # Fractional viewport coordinates can mix a few 8-bit
                    # levels at the edge; a one-pixel shift differs by >100.
                    assert error <= 3, ("zoom edge", point, expected, actual)
                exit_code = app.wait(timeout=24)
                assert exit_code == 0, (exit_code, (OUTPUT / "app.log").read_text())
                results = {
                    "environment": "Owned private Xvfb 1280x800x24; no real user windows accessed",
                    "app_pid": app.pid,
                    "app_window": window,
                    "app_net_wm_pid": int(pid_match.group(1)),
                    "accepted_backdrop": ready,
                    "fixture_windows": fixtures,
                    "own_window_exclusion": "Opaque foreground app displays exact pixels from windows behind it",
                    "first_clear_samples": [{"point": point, "rgb": expected} for point, expected in first_samples.items()],
                    "live_background_update": "Fixture move/color change updates clear and glass pixels",
                    "dock_mean_abs_rgb_delta": dock_delta,
                    "stable_background_mean_abs_rgb_delta": stable_delta,
                    "appearance_preserves_live_background": True,
                    "ctrl_plus_preserves_desktop_coordinates": True,
                    "zoom_controls_mean_abs_rgb_delta": zoom_ui_delta,
                    "zoom_edge_max_channel_error_255": zoom_edge_error,
                    "f12_keeps_app_running": True,
                    "timed_exit_code": exit_code,
                }
                (OUTPUT / "results.json").write_text(json.dumps(results, indent=2) + "\n")
                print(json.dumps(results, indent=2))
            finally:
                os.close(reader)
                if app is not None and app.poll() is None:
                    app.terminate()
                    try:
                        app.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        app.kill()
                        app.wait(timeout=2)
                if display:
                    x11.XCloseDisplay(display)
                server.terminate()
                server.wait(timeout=3)


if __name__ == "__main__":
    main()
