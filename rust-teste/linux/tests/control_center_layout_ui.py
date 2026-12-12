#!/usr/bin/env python3
"""Exercise real Control Center editing with isolated XDG state and Xvfb.

After cargo build --locked, run: python3 tests/control_center_layout_ui.py
Requires Xvfb, xdotool and Pillow. Screenshots use the application's F12 path.
Only this script's child processes are stopped; the inherited display, :0,
user config, session bus and scripts/preview.py are never used.
"""
import json
import hashlib
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import tempfile
import time

from PIL import Image, ImageChops, ImageStat


DEFAULT = [
    "wifi", "tocando", "bluetooth", "airdrop", "organizador", "espelhar",
    "escuro", "captura", "foco", "tela", "som",
]
CONTROL_REGION = (956, 34, 1264, 530)
GALLERY_REGION = (338, 34, 938, 554)


def difference(left, right, region):
    with Image.open(left) as a, Image.open(right) as b:
        delta = ImageChops.difference(a.convert("RGB").crop(region), b.convert("RGB").crop(region))
        return sum(ImageStat.Stat(delta).mean) / 3


def stop_owned(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=2)


def main():
    root = Path(__file__).resolve().parents[1]
    binary = root / "target/debug/wacos-linux-preview"
    if not binary.is_file():
        raise RuntimeError("Build the application first: cargo build --locked")
    for tool in ("Xvfb", "xdotool", "touch"):
        if not shutil.which(tool):
            raise RuntimeError(f"Missing test tool: {tool}")
    out = root / "artifacts/control-center-layout-ui"
    out.mkdir(parents=True, exist_ok=True)
    trace = []
    result = {"passed": False, "trace": trace, "capture_method": "application --capture-dir / F12"}
    server = app = None
    reader = None
    started = time.monotonic()
    try:
        with tempfile.TemporaryDirectory(prefix="wacos-control-layout-") as temporary:
            directory = Path(temporary)
            # A concurrent cargo build must not change the restart half of the
            # test. Assets are resolved using the compiled manifest directory.
            frozen_binary = directory / "wacos-linux-preview"
            shutil.copy2(binary, frozen_binary)
            with frozen_binary.open("rb") as executable:
                result["binary_sha256"] = hashlib.file_digest(executable, "sha256").hexdigest()
            # Fail promptly in sandboxes which prohibit local X11 listeners.
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
                probe.bind(str(directory / "socket-check"))
            applications = directory / "data/applications"
            applications.mkdir(parents=True)
            (directory / "system").mkdir()
            (directory / "runtime").mkdir(mode=0o700)
            (directory / "bin").mkdir()
            for name in ("nmcli", "bluetoothctl", "pactl", "brightnessctl"):
                stub = directory / "bin" / name
                stub.write_text("#!/bin/sh\nexit 2\n")
                stub.chmod(0o755)
            marker = directory / "unexpected-launch"
            fixture = applications / "fixture.desktop"
            fixture.write_text(
                '[Desktop Entry]\nType=Application\nName=Fixture App\n'
                f'Exec="{shutil.which("touch")}" "{marker}"\nCategories=Utility;\n'
            )
            config = directory / "config/wacos-linux-preview/state.json"
            config.parent.mkdir(parents=True)
            config.write_text(json.dumps({
                "pins": [], "dark": False, "magnify": False, "reduce_motion": False,
                "app_order": ["fixture.desktop"], "hidden_apps": [],
            }) + "\n")
            reader, writer = os.pipe()
            with (out / "xvfb.log").open("w") as server_log, (out / "app.log").open("w") as app_log:
                server = subprocess.Popen(
                    ["Xvfb", "-displayfd", str(writer), "-screen", "0", "1280x800x24", "-nolisten", "tcp"],
                    pass_fds=(writer,), stdout=server_log, stderr=server_log,
                )
                os.close(writer)
                if not select.select([reader], [], [], 8)[0]:
                    raise RuntimeError("Private Xvfb startup timeout")
                number = os.read(reader, 64).decode().strip()
                if not number.isdigit() or int(number) == 0:
                    raise RuntimeError(f"Refusing invalid or non-private display: {number!r}")
                env = dict(
                    os.environ, DISPLAY=f":{number}", XDG_SESSION_TYPE="x11", WINIT_UNIX_BACKEND="x11",
                    XDG_CONFIG_HOME=str(directory / "config"), XDG_DATA_HOME=str(directory / "data"),
                    XDG_DATA_DIRS=str(directory / "system"), XDG_CURRENT_DESKTOP="WacOSTest",
                    XDG_RUNTIME_DIR=str(directory / "runtime"),
                    DBUS_SESSION_BUS_ADDRESS=f"unix:path={directory / 'no-user-session-bus'}",
                    DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={directory / 'no-system-bus'}",
                    PATH=str(directory / "bin") + ":" + os.environ.get("PATH", ""),
                )
                env.pop("WAYLAND_DISPLAY", None)
                env.pop("XAUTHORITY", None)
                result["environment"] = {"display": env["DISPLAY"], "size": [1280, 800], "temporary_xdg": True}

                def x(*arguments, timeout=5):
                    return subprocess.check_output(["xdotool", *arguments], env=env, text=True, timeout=timeout).strip()

                capture_sequence = 0
                window = None

                def start_app():
                    nonlocal app, window, capture_sequence
                    capture_sequence = 0
                    app = subprocess.Popen(
                        [str(frozen_binary), "--scene", "controls", "--appearance", "light",
                         "--capture-dir", str(out), "--quit-after-ms", "60000"],
                        env=env, stdout=app_log, stderr=app_log,
                    )
                    window = x("search", "--sync", "--onlyvisible", "--pid", str(app.pid), "--name", "^WacOS Linux$", timeout=12).splitlines()[-1]
                    assert int(x("getwindowpid", window)) == app.pid
                    x("windowmove", window, "0", "0")
                    x("windowsize", window, "1280", "800")
                    x("windowfocus", window)
                    x("mousemove", "--window", window, "200", "700")
                    time.sleep(1.6)

                def snap(name):
                    nonlocal capture_sequence
                    capture_sequence += 1
                    capture = out / f"capture-{capture_sequence:03}.png"
                    capture.unlink(missing_ok=True)
                    x("key", "F12")
                    deadline = time.monotonic() + 8
                    while True:
                        assert app.poll() is None, "Application exited during native capture"
                        try:
                            with Image.open(capture) as image:
                                assert image.size == (1280, 800), image.size
                                image.verify()
                            break
                        except (FileNotFoundError, OSError, SyntaxError):
                            if time.monotonic() >= deadline:
                                raise RuntimeError(f"Native capture timed out: {name}")
                            time.sleep(.03)
                    destination = out / f"{name}.png"
                    shutil.copyfile(capture, destination)
                    trace.append({"at_seconds": round(time.monotonic()-started, 3), "capture": destination.name})
                    return destination

                def click(px, py):
                    x("mousemove", "--window", window, str(px), str(py))
                    x("click", "1")
                    time.sleep(.25)

                def saved_state(name, expected):
                    deadline = time.monotonic() + 3
                    while True:
                        state = json.loads(config.read_text())
                        if state.get("control_layout") == expected:
                            break
                        if time.monotonic() >= deadline:
                            raise AssertionError(f"{name}: expected {expected!r}; got {state!r}")
                        time.sleep(.03)
                    assert state["pins"] == [] and state["app_order"] == ["fixture.desktop"]
                    assert state["hidden_apps"] == [] and not state["magnify"]
                    (out / f"{name}.json").write_text(json.dumps(state, ensure_ascii=False, indent=2) + "\n")
                    return state

                def quit_app():
                    # Keep Ctrl held for a frame so the synthetic chord isn't
                    # collapsed to an unmodified Q in one input event batch.
                    x("keydown", "ctrl")
                    x("key", "q")
                    time.sleep(.2)
                    x("keyup", "ctrl")
                    app.wait(timeout=5)
                    assert app.returncode == 0, (out / "app.log").read_text()

                start_app()
                baseline = snap("controls-default")
                # panel=(956,34), default edit pill=(1054,498,112,24).
                click(1110, 510)
                editing = snap("controls-editing")
                # Original removal dot: slot.left/top + 26*.29 + 2.
                click(974, 52)
                remaining = [item for item in DEFAULT if item != "wifi"]
                saved_state("state-after-remove", remaining)
                snap("controls-wifi-removed")

                # Gallery=(338,34,600,520), query box=(356,52,156,28).
                click(420, 66)
                x("type", "--clearmodifiers", "--delay", "100", "Wi")
                time.sleep(.3)
                searched = snap("gallery-search-wifi")
                # One matching connectivity item; icon center=(590.5,112).
                click(590, 112)
                added = remaining + ["wifi"]
                saved_state("state-after-gallery-add", added)
                added_image = snap("controls-wifi-added")

                # A short press/release must not leave captured drag state;
                # moving the pointer afterwards must leave the layout still.
                click(1186, 302)
                x("mousemove", "--window", window, "1186", "150")
                time.sleep(.3)
                ghost_check = snap("controls-click-then-move")
                saved_state("state-after-click-move", added)

                # First-free packing backfills Wi-Fi into (160,236,140,64).
                # Drop at (160,84)'s center: after media and Bluetooth.
                x("mousemove", "--window", window, "1186", "302")
                x("mousedown", "1")
                time.sleep(.08)
                x("mousemove", "--window", window, "1186", "150")
                time.sleep(.3)
                snap("controls-drag-preview")
                x("mouseup", "1")
                time.sleep(.3)
                reordered = remaining[:2] + ["wifi"] + remaining[2:]
                final_state = saved_state("state-after-reorder", reordered)
                reordered_image = snap("controls-reordered-editing")

                # First Escape exits editing (gallery disappears), preserving
                # the panel and saved order. The next Escape closes the panel.
                x("key", "Escape")
                x("mousemove", "--window", window, "200", "700")
                time.sleep(.6)
                escaped_edit = snap("controls-escape-edit")
                assert json.loads(config.read_text()) == final_state
                # Source gal_show resets query/category/scroll each time.
                click(1110, 510)
                reopened_gallery = snap("gallery-reopened-reset")
                x("key", "Escape")
                x("mousemove", "--window", window, "200", "700")
                time.sleep(.3)
                x("key", "Escape")
                time.sleep(.6)
                escaped_panel = snap("controls-escape-panel")
                quit_app()

                start_app()
                reloaded = snap("controls-reloaded-layout")
                assert json.loads(config.read_text()) == final_state
                # Wi-Fi's label opens its detail; the separate icon toggle is
                # deliberately avoided. No real user bus exists in this test.
                click(1205, 150)
                time.sleep(.6)
                detail = snap("controls-wifi-detail")
                x("key", "Escape")
                x("mousemove", "--window", window, "200", "700")
                time.sleep(.6)
                escaped_detail = snap("controls-escape-detail")
                metrics = {
                    "editing_opens_gallery": difference(baseline, editing, GALLERY_REGION),
                    "escape_edit_hides_gallery": difference(reordered_image, escaped_edit, GALLERY_REGION),
                    "escape_panel_hides_controls": difference(escaped_edit, escaped_panel, CONTROL_REGION),
                    "persisted_reorder_changes_original": difference(baseline, reloaded, CONTROL_REGION),
                    "restart_restores_saved_layout": difference(escaped_edit, reloaded, CONTROL_REGION),
                    "detail_expands_module": difference(reloaded, detail, CONTROL_REGION),
                    "escape_detail_retains_controls": difference(reloaded, escaped_detail, CONTROL_REGION),
                    "click_move_does_not_drag": difference(added_image, ghost_check, CONTROL_REGION),
                    "reopening_edit_clears_query": difference(searched, reopened_gallery, (380, 52, 512, 80)),
                    "reopening_edit_restores_gallery": difference(searched, reopened_gallery, GALLERY_REGION),
                }
                for name in ("editing_opens_gallery", "escape_edit_hides_gallery", "escape_panel_hides_controls",
                             "persisted_reorder_changes_original", "detail_expands_module"):
                    assert metrics[name] > .5, metrics
                assert metrics["restart_restores_saved_layout"] < 3.0, metrics
                assert metrics["escape_detail_retains_controls"] < 3.0, metrics
                assert metrics["click_move_does_not_drag"] < 3.0, metrics
                assert metrics["reopening_edit_clears_query"] > .1, metrics
                assert metrics["reopening_edit_restores_gallery"] > .5, metrics
                assert not marker.exists(), "Editing unexpectedly launched a fixture app"
                assert fixture.is_file()
                quit_app()
                result.update(
                    passed=True, exit_code=app.returncode, mean_rgb_differences=metrics,
                    deleted=True, gallery_search_add=True, reordered=True, restart_persisted=True,
                    escape_edit_before_panel=True, escape_detail_before_panel=True,
                    unrelated_settings_preserved=True, unexpected_application_launch=False,
                    no_ghost_drag_after_click=True, reopening_edit_resets_filter=True,
                    final_layout=reordered,
                )
    except Exception as error:
        result["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        stop_owned(app)
        stop_owned(server)
        if reader is not None:
            os.close(reader)
        (out / "results.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
