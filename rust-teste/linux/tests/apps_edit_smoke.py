#!/usr/bin/env python3
"""Verify Apps editing in an owned Xvfb using temporary XDG apps/settings.

Run after cargo build --locked: python3 tests/apps_edit_smoke.py
Requires Xvfb, xdotool and Pillow. Never uses the inherited DISPLAY or :0,
scripts/preview.py, or an existing preview. All screenshots use app F12 capture.
"""
import json
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import tempfile
import time

from PIL import Image, ImageChops, ImageStat


def difference(left, right):
    region = (275, 288, 1005, 700)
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
    out = root / "artifacts/apps-edit-smoke"
    out.mkdir(parents=True, exist_ok=True)
    trace = []
    result = {"passed": False, "trace": trace, "capture_method": "application --capture-dir / F12"}
    server = app = None
    reader = None
    started = time.monotonic()
    try:
        with tempfile.TemporaryDirectory(prefix="wacos-apps-edit-") as temporary:
            directory = Path(temporary)
            # Fail promptly in sandboxes that prohibit local listeners.
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
                probe.bind(str(directory / "socket-check"))
            applications = directory / "data/applications"
            applications.mkdir(parents=True)
            (directory / "system").mkdir()
            (directory / "runtime").mkdir(mode=0o700)
            config = directory / "config/wacos-linux-preview/state.json"
            config.parent.mkdir(parents=True)
            config.write_text(json.dumps({"pins": [], "dark": False, "magnify": False, "reduce_motion": False}) + "\n")
            marker = directory / "unexpected-launch"
            for index in range(42):
                (applications / f"app{index:02}.desktop").write_text(
                    f'[Desktop Entry]\nType=Application\nName=App {index:02}\n'
                    f'Exec="{shutil.which("touch")}" "{marker}"\nCategories=Utility;\n'
                )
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
                )
                env.pop("WAYLAND_DISPLAY", None)
                env.pop("XAUTHORITY", None)
                result["environment"] = {"display": env["DISPLAY"], "size": [1280, 800], "temporary_xdg": True, "fixture_apps": 42}

                def x(*arguments, timeout=5):
                    return subprocess.check_output(["xdotool", *arguments], env=env, text=True, timeout=timeout).strip()

                app = subprocess.Popen(
                    [str(binary), "--scene", "apps", "--appearance", "light", "--capture-dir", str(out), "--quit-after-ms", "60000"],
                    env=env, stdout=app_log, stderr=app_log,
                )
                window = x("search", "--sync", "--onlyvisible", "--pid", str(app.pid), "--name", "^WacOS Linux$", timeout=12).splitlines()[-1]
                assert int(x("getwindowpid", window)) == app.pid
                x("windowmove", window, "0", "0")
                x("windowsize", window, "1280", "800")
                x("windowfocus", window)
                time.sleep(1.6)

                def snap(name):
                    capture = out / f"capture-{len(trace)+1:03}.png"
                    capture.unlink(missing_ok=True)
                    # F12 must leave the primary pointer held for the hold image.
                    x("key", "F12")
                    deadline = time.monotonic() + 8
                    while True:
                        assert app.poll() is None, "Application exited during native capture"
                        try:
                            with Image.open(capture) as image:
                                assert image.size == (1280, 800), image.size
                                image.verify()
                            break
                        except (FileNotFoundError, OSError):
                            if time.monotonic() >= deadline:
                                raise RuntimeError(f"Native capture timed out: {name}")
                            time.sleep(.03)
                    destination = out / f"{name}.png"
                    shutil.copyfile(capture, destination)
                    trace.append({"at_seconds": round(time.monotonic()-started, 3), "capture": destination.name})
                    return destination

                def saved_state(name):
                    state = json.loads(config.read_text())
                    (out / f"{name}.json").write_text(json.dumps(state, ensure_ascii=False, indent=2) + "\n")
                    return state

                baseline = snap("apps-before-edit")
                x("mousemove", "--window", window, "323", "330")
                x("mousedown", "1")
                time.sleep(.75)
                held = snap("apps-held-editing")
                x("mousemove", "--window", window, "640", "330")
                time.sleep(.35)
                x("mouseup", "1")
                time.sleep(.4)
                snap("apps-reordered")
                expected = [f"app{index:02}.desktop" for index in (1, 2, 3, 0, *range(4, 42))]
                reordered = saved_state("state-after-reorder")
                assert reordered["app_order"] == expected, reordered
                assert reordered["hidden_apps"] == [] and reordered["pins"] == [], reordered
                # App00 is now in column four; its wobbling X is near (608,300).
                x("mousemove", "--window", window, "608", "300")
                x("click", "1")
                time.sleep(.3)
                hidden = snap("apps-hidden")
                hidden_state = saved_state("state-after-hide")
                assert hidden_state["hidden_apps"] == ["app00.desktop"], hidden_state
                assert hidden_state["app_order"] == expected, hidden_state
                assert len(list(applications.glob("*.desktop"))) == 42
                assert (applications / "app00.desktop").is_file()
                x("key", "Escape")
                time.sleep(.25)
                escaped = snap("apps-escaped-editing")
                assert json.loads(config.read_text()) == hidden_state
                assert not marker.exists(), "Editing unexpectedly activated a fixture app"
                metrics = {
                    "hold_changes_grid": difference(baseline, held),
                    "escape_removes_edit_decoration": difference(hidden, escaped),
                    "escape_retains_apps_grid": difference(baseline, escaped),
                }
                assert metrics["hold_changes_grid"] > .3, metrics
                assert metrics["escape_removes_edit_decoration"] > .3, metrics
                assert metrics["escape_retains_apps_grid"] < 8.0, metrics
                # Keep the modifier down through an application frame; a fast
                # synthetic chord can press and release Ctrl in the same batch.
                x("keydown", "ctrl")
                x("key", "q")
                time.sleep(.2)
                x("keyup", "ctrl")
                app.wait(timeout=5)
                assert app.returncode == 0, (out / "app.log").read_text()
                result.update(passed=True, exit_code=app.returncode, mean_rgb_differences=metrics,
                              order_persisted=True, hide_persisted=True, desktop_entries_unchanged=True,
                              unexpected_application_launch=False)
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
