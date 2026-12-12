#!/usr/bin/env python3
"""Private-Xvfb regression for source Dock settings and the native Settings window.

Run after cargo build --locked: python3 tests/settings_dock_ui.py
Uses a fixed binary copy, temporary XDG state, and app-native F12 captures.
Never touches :0, the inherited user bus, or an existing desktop preview.
"""
import hashlib
import json
import os
import re
from pathlib import Path
import select
import shutil
import socket
import subprocess
import tempfile
import time

from PIL import Image, ImageChops, ImageStat


def difference(a, b, box):
    with Image.open(a) as left, Image.open(b) as right:
        delta = ImageChops.difference(left.convert("RGB").crop(box), right.convert("RGB").crop(box))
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
    out = root / "artifacts/settings-dock-ui"
    out.mkdir(parents=True, exist_ok=True)
    binary = root / "target/debug/wacos-linux-preview"
    if not binary.is_file():
        raise RuntimeError("Build first: cargo build --locked")
    for tool in ("Xvfb", "xdotool"):
        if not shutil.which(tool):
            raise RuntimeError(f"Missing {tool}")
    server = app = reader = None
    result = {"passed": False, "capture_method": "application --capture-dir / F12", "cases": []}
    try:
        with tempfile.TemporaryDirectory(prefix="wacos-settings-dock-") as temp:
            work = Path(temp)
            frozen = work / "wacos-linux-preview"
            shutil.copy2(binary, frozen)
            with frozen.open("rb") as stream:
                result["binary_sha256"] = hashlib.file_digest(stream, "sha256").hexdigest()
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
                probe.bind(str(work / "listener-probe"))
            for name in ("data", "system", "runtime", "config/wacos-linux-preview"):
                (work / name).mkdir(parents=True)
            (work / "runtime").chmod(0o700)
            config = work / "config/wacos-linux-preview/state.json"
            reader, writer = os.pipe()
            with (out / "xvfb.log").open("w") as xlog, (out / "app.log").open("w") as log:
                server = subprocess.Popen(["Xvfb", "-displayfd", str(writer), "-screen", "0", "1280x800x24", "-nolisten", "tcp"],
                                          pass_fds=(writer,), stdout=xlog, stderr=xlog)
                os.close(writer)
                if not select.select([reader], [], [], 8)[0]:
                    raise RuntimeError("Private Xvfb timed out")
                number = os.read(reader, 64).decode().strip()
                if not number.isdigit() or int(number) == 0:
                    raise RuntimeError(f"Refusing nonprivate display {number!r}")
                env = dict(os.environ, DISPLAY=f":{number}", XDG_SESSION_TYPE="x11", WINIT_UNIX_BACKEND="x11",
                           XDG_CONFIG_HOME=str(work / "config"), XDG_DATA_HOME=str(work / "data"),
                           XDG_DATA_DIRS=str(work / "system"), XDG_RUNTIME_DIR=str(work / "runtime"),
                           XDG_CURRENT_DESKTOP="WacOSTest", DBUS_SESSION_BUS_ADDRESS=f"unix:path={work / 'no-user-bus'}")
                env.pop("WAYLAND_DISPLAY", None)
                env.pop("XAUTHORITY", None)
                result["display"] = env["DISPLAY"]
                captures = {}
                root_window = None
                sequences = {"capture": 0, "settings": 0}

                def x(*args, timeout=5):
                    return subprocess.check_output(["xdotool", *args], env=env, text=True, timeout=timeout).strip()

                def windows(name):
                    # xdotool's legacy WM_NAME matching is not reliable for
                    # UTF-8 titles; getwindowname reads the modern property.
                    command = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(app.pid)],
                                             env=env, text=True, capture_output=True, timeout=5)
                    owned = command.stdout.strip().splitlines() if command.returncode == 0 else []
                    return [window for window in owned if re.search(name, x("getwindowname", window))]

                def wait_window(name):
                    deadline = time.monotonic() + 15
                    while True:
                        found = windows(name)
                        if found:
                            return found[-1]
                        if time.monotonic() > deadline:
                            raise RuntimeError(f"Owned window did not appear: {name}")
                        time.sleep(.1)

                def start(preferences=None, settings=False):
                    nonlocal app, root_window
                    if preferences is not None:
                        config.write_text(json.dumps({"pins": [], "dark": False, "magnify": False,
                                                      "reduce_motion": False, "preferences": preferences}) + "\n")
                    sequences.update(capture=0, settings=0)
                    args = [str(frozen), "--scene", "desktop", "--capture-dir", str(out), "--quit-after-ms", "90000"]
                    if settings:
                        args += ["--settings-page", settings if isinstance(settings, str) else "dock"]
                    app = subprocess.Popen(args, env=env, stdout=log, stderr=log)
                    root_window = x("search", "--all", "--sync", "--onlyvisible", "--pid", str(app.pid), "--name", "^WacOS Linux$", timeout=15).splitlines()[-1]
                    assert int(x("getwindowpid", root_window)) == app.pid
                    x("windowmove", root_window, "0", "0")
                    x("windowsize", root_window, "1280", "800")
                    x("mousemove", "200", "400")
                    time.sleep(1.6)
                    assert len(windows("^WacOS Linux$")) == 1, "Duplicate root previews"

                def snap(name, window=None, kind="capture", size=(1280, 800)):
                    window = window or root_window
                    sequences[kind] += 1
                    source = out / f"{kind}-{sequences[kind]:03}.png"
                    source.unlink(missing_ok=True)
                    x("windowfocus", window)
                    x("key", "F12")
                    deadline = time.monotonic() + 10
                    while True:
                        assert app.poll() is None, f"App exited while capturing {name}"
                        try:
                            with Image.open(source) as image:
                                assert image.size == size, image.size
                                image.verify()
                            break
                        except (OSError, SyntaxError):
                            if time.monotonic() > deadline:
                                raise RuntimeError(f"Capture timeout: {name}")
                            time.sleep(.03)
                    destination = out / f"{name}.png"
                    shutil.copyfile(source, destination)
                    captures[name] = destination
                    result["cases"].append(name)
                    return destination

                def quit_app():
                    x("windowfocus", root_window)
                    x("keydown", "ctrl")
                    x("key", "q")
                    time.sleep(.2)
                    x("keyup", "ctrl")
                    app.wait(timeout=6)
                    assert app.returncode == 0, (out / "app.log").read_text()

                fixtures = [
                    ("dock-disabled", {"ocultar": "desligado"}),
                    ("dock-tahoe-default", {}),
                    ("dock-configured", {"tamanho": "80", "dock_espaco": "12", "dock_margem": "20", "dock_raio": "100", "dock_cor": "destaque", "destaque": "verde", "dock_opacidade": "73", "dock_indicador": "traco", "dock_indicador_tamanho": "grande"}),
                    ("dock-items-hidden", {"dock_finder": "0", "dock_launchpad": "0", "dock_downloads": "0", "dock_separador": "0"}),
                    ("dock-left", {"dock_posicao": "esquerda", "tamanho": "64"}),
                    ("dock-right", {"dock_posicao": "direita", "tamanho": "64"}),
                    ("dock-sequoia", {"liquid_glass": "0", "golden_gate": "0", "leopard": "0"}),
                    ("dock-golden", {"liquid_glass": "1", "golden_gate": "1", "leopard": "0"}),
                    ("dock-leopard", {"liquid_glass": "0", "golden_gate": "0", "leopard": "1"}),
                ]
                for name, prefs in fixtures:
                    start(prefs)
                    snap(name)
                    quit_app()
                start({"ocultar": "1", "dock_barra_oculto": "1"})
                snap("dock-auto-hidden")
                x("mousemove", "640", "799")
                time.sleep(.65)
                snap("dock-auto-revealed")
                x("mousemove", "200", "400")
                time.sleep(.65)
                snap("dock-auto-hidden-again")
                quit_app()

                start({}, settings=True)
                settings_window = wait_window("系统设置")
                assert settings_window != root_window and int(x("getwindowpid", settings_window)) == app.pid
                assert len(windows("系统设置")) == 1 and len(windows("^WacOS Linux$")) == 1
                x("windowmove", settings_window, "20", "50")
                x("windowsize", settings_window, "801", "625")
                time.sleep(.4)
                snap("settings-dock-before", settings_window, "settings", (801, 625))
                snap("root-native-settings-open")

                def click(px, py):
                    x("windowraise", settings_window)
                    x("windowfocus", settings_window)
                    x("mousemove", "--window", settings_window, str(px), str(py))
                    x("click", "1")
                    time.sleep(.35)

                def saved(key, predicate):
                    deadline = time.monotonic() + 4
                    while True:
                        state = json.loads(config.read_text())
                        value = state.get("preferences", {}).get(key)
                        if predicate(value):
                            return state
                        if time.monotonic() > deadline:
                            raise AssertionError(f"Setting {key}: {value!r}; {state!r}")
                        time.sleep(.04)

                # Source Tahoe content x267..781; Dock title y58..76,
                # Size row y83..139 (default mark), Magnification y139..181.
                click(665, 104)
                saved("tamanho", lambda value: value is not None and 70 <= float(value) <= 120)
                x("mousemove", "200", "400")
                snap("root-ui-size-changed")
                click(750, 160)
                saved("ampliacao", lambda value: value == "1")
                snap("settings-size-magnify-on", settings_window, "settings", (801, 625))
                x("mousemove", "640", "790")
                time.sleep(.6)
                snap("root-ui-magnified")
                # Downloads is row 15 at y720. On the isolated Xvfb/XInput
                # path each synthetic wheel click produces two line events,
                # so four clicks move the 48-point source scroll by 384 points.
                x("windowraise", settings_window)
                x("windowfocus", settings_window)
                x("mousemove", "--window", settings_window, "730", "400")
                x("click", "--repeat", "4", "--delay", "100", "5")
                time.sleep(.7)
                snap("settings-downloads-row", settings_window, "settings", (801, 625))
                click(750, 336)
                state = saved("dock_downloads", lambda value: value == "0")
                (out / "state-after-settings-ui.json").write_text(json.dumps(state, ensure_ascii=False, indent=2) + "\n")
                x("mousemove", "200", "400")
                time.sleep(.5)
                snap("root-ui-downloads-hidden")
                # Native traffic light only closes Settings; root must survive.
                click(23, 25)
                time.sleep(.7)
                assert not windows("系统设置"), "Settings close did not close its own viewport"
                assert len(windows("^WacOS Linux$")) == 1 and app.poll() is None
                x("mousemove", "200", "400")
                time.sleep(.5)
                snap("root-settings-closed")
                quit_app()
                start()  # same temporary config: no fixture rewrite
                snap("root-restarted-persistent-dock")
                reloaded = json.loads(config.read_text())
                for key in ("tamanho", "ampliacao", "dock_downloads"):
                    assert reloaded["preferences"][key] == state["preferences"][key]
                quit_app()
                restore_fixture = {
                    "dock_espaco": "9", "dock_margem": "11", "dock_folga": "7", "dock_raio": "80", "dock_opacidade": "65",
                    "dock_cor": "escura", "dock_indicador": "traco", "dock_launchpad": "0", "dock_separador": "0",
                    "dock_separar_abertos": "0", "dock_rotulos": "0", "dock_finder": "0", "dock_downloads": "0",
                    "indicadores": "0", "animar_abertura": "0", "tamanho": "72", "ampliacao": "1",
                }
                start(restore_fixture, settings="personalizar_dock")
                settings_window = wait_window("系统设置")
                x("windowmove", settings_window, "20", "50")
                x("windowsize", settings_window, "801", "625")
                x("windowraise", settings_window)
                x("windowfocus", settings_window)
                x("mousemove", "--window", settings_window, "730", "400")
                x("click", "--repeat", "25", "--delay", "30", "5")
                time.sleep(.8)
                snap("settings-restore-defaults", settings_window, "settings", (801, 625))
                x("mousemove", "200", "400")
                snap("root-before-restore")
                click(730, 584)
                restored = saved("dock_cor", lambda value: value == "auto")
                prefs = restored["preferences"]
                for key in ("dock_espaco", "dock_margem", "dock_folga", "dock_raio", "dock_opacidade"):
                    assert prefs.get(key) == "", (key, prefs)
                assert prefs["dock_indicador"] == "ponto"
                for key in ("dock_launchpad", "dock_separador", "dock_separar_abertos", "dock_rotulos"):
                    assert prefs[key] == "1", (key, prefs)
                for key in ("dock_finder", "dock_downloads", "indicadores", "animar_abertura", "tamanho", "ampliacao"):
                    assert prefs[key] == restore_fixture[key], (key, prefs)
                (out / "state-after-source-restore.json").write_text(json.dumps(restored, ensure_ascii=False, indent=2) + "\n")
                x("mousemove", "200", "400")
                time.sleep(.4)
                snap("root-after-restore")
                quit_app()
                bottom = (0, 550, 1280, 800)
                metrics = {
                    "size_color_spacing_change": difference(captures["dock-tahoe-default"], captures["dock-configured"], bottom),
                    "item_visibility_change": difference(captures["dock-tahoe-default"], captures["dock-items-hidden"], bottom),
                    "left_dock_visible": difference(captures["dock-disabled"], captures["dock-left"], (0, 30, 160, 800)),
                    "right_dock_visible": difference(captures["dock-disabled"], captures["dock-right"], (1120, 30, 1280, 800)),
                    "leopard_shelf_differs": difference(captures["dock-tahoe-default"], captures["dock-leopard"], bottom),
                    "auto_edge_reveals": difference(captures["dock-auto-hidden"], captures["dock-auto-revealed"], bottom),
                    "auto_hides_again": difference(captures["dock-auto-hidden"], captures["dock-auto-hidden-again"], bottom),
                    "settings_size_updates_root": difference(captures["root-native-settings-open"], captures["root-ui-size-changed"], bottom),
                    "settings_magnify_updates_root": difference(captures["root-ui-size-changed"], captures["root-ui-magnified"], bottom),
                    "settings_downloads_updates_root": difference(captures["root-ui-size-changed"], captures["root-ui-downloads-hidden"], bottom),
                    "source_restore_updates_root": difference(captures["root-before-restore"], captures["root-after-restore"], bottom),
                    "restart_restores_same_dock": difference(captures["root-settings-closed"], captures["root-restarted-persistent-dock"], bottom),
                }
                for key, value in metrics.items():
                    if key in ("auto_hides_again", "restart_restores_same_dock"):
                        assert value < 1.0, metrics
                    else:
                        assert value > .2, metrics
                result.update(passed=True, mean_rgb_differences=metrics, native_settings_window=True,
                              one_root_window=True, native_settings_close_preserves_root=True,
                              ui_size_magnify_downloads_persisted=True, automatic_hide=True,
                              unsupported_smart_hide_not_claimed=True, exact_source_restore_scope=True)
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
