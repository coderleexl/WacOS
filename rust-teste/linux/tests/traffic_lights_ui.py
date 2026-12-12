#!/usr/bin/env python3
"""Source shared-hover behavior in real Finder and Settings native windows.

Uses private mount/PID namespaces, D-Bus, Xvfb and KWin. Screenshots read the
owned display without sending F12: focusing an inactive window to capture it
would invalidate the no-focus-steal check. No window-button actions are sent.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import traceback

import numpy as np
from PIL import ImageGrab

PROJECT = Path(__file__).resolve().parents[1]


def save(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + '\n')


def sha(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def stop(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=4)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


def circle_points(center, inner=0.0, outer=4.8):
    cx, cy = center
    radius = int(np.ceil(outer)) + 1
    return [(x, y) for y in range(int(cy) - radius, int(cy) + radius + 1)
            for x in range(int(cx) - radius, int(cx) + radius + 1)
            if inner ** 2 <= (x + .5 - cx) ** 2 + (y + .5 - cy) ** 2 <= outer ** 2]


def inner_pixels(image, centers):
    # Fully covered circle pixels, excluding backdrop/ring AA.
    return [np.array([image[y, x] for x, y in circle_points(center)]) for center in centers]


def active_colors(name):
    # Existing production fill constants and color()'s truncating u8 conversion.
    # This identifies a completed native paint, not source antialiasing parity.
    return ([[255, 95, 87], [255, 189, 46], [40, 201, 64]] if name == 'finder'
            else [[255, 95, 86], [253, 187, 45], [40, 199, 64]])


def active_ready(image, centers, name):
    errors = [int(np.abs(p - rgb).max()) for p, rgb in zip(inner_pixels(image, centers), active_colors(name))]
    return {'passed': max(errors) == 0, 'max_source_fill_delta': errors}


def inactive_ready(image, active_image, centers, name, appearance):
    """Check the source inactive fill over an unchanged, measured backdrop.

    Settings uses black alpha40/255 or white alpha45/255, not opaque grey.
    On this controlled smooth wallpaper patch, the surrounding 9..10px annulus
    brackets the underlying background. Every inner pixel must fit its channel
    envelope after source-over; one code permits input/final RGBA8 rounding.
    This also rejects the dark glyph strokes. Record the background envelope
    so a future changed fixture cannot silently become a vague chroma test.
    """
    metrics = []
    for center, pixels, rgb in zip(centers, inner_pixels(image, centers), active_colors(name)):
        ring = circle_points(center, 9.0, 10.0)
        background = np.array([image[y, x] for x, y in ring])
        original_background = np.array([active_image[y, x] for x, y in ring])
        background_delta = int(np.abs(background - original_background).max())
        if name == 'finder':
            neutral = 83 if appearance == 'dark' else 199
            low = high = np.full(3, neutral, dtype=float)
            quantization = 0
            alpha8 = 255
        else:
            alpha8 = 45 if appearance == 'dark' else 40
            foreground = 255 if appearance == 'dark' else 0
            low = background.min(axis=0) * (1 - alpha8 / 255) + foreground * alpha8 / 255
            high = background.max(axis=0) * (1 - alpha8 / 255) + foreground * alpha8 / 255
            quantization = 1
        within = bool(np.all(pixels >= low - quantization) and np.all(pixels <= high + quantization))
        lost_color = bool(np.all(np.max(np.abs(pixels - rgb), axis=1) > 1))
        metrics.append({'passed': background_delta == 0 and within and lost_color,
                        'background_vs_active_max_delta': background_delta,
                        'background_min': background.min(axis=0).tolist(),
                        'background_max': background.max(axis=0).tolist(),
                        'source_alpha8': alpha8, 'predicted_low': low.tolist(), 'predicted_high': high.tolist(),
                        'rounding_codes': quantization, 'observed_median': np.median(pixels, axis=0).tolist(),
                        'all_pixels_within_source_composite_bounds': within,
                        'all_pixels_lost_active_color': lost_color})
    return {'passed': all(m['passed'] for m in metrics), 'lights': metrics}


def inside():
    root = Path('/fixture')
    assert os.environ.get('WACOS_TRASH_TEST_ROOT') == str(root)
    assert os.environ.get('HOME') == '/fixture/home'
    assert '/fixture/runtime/' in os.environ['DBUS_SESSION_BUS_ADDRESS']
    output = root / 'evidence'
    output.mkdir()
    result = {'passed': False, 'cases': {}, 'events': [],
              'capture_method': 'Pillow X11 readback of owned display, cropped to actual client geometry',
              **json.loads((root / 'launch.json').read_text())}
    server = wm = app = None
    display = None
    zero_guard = None
    started = time.monotonic()

    def event(kind, **fields):
        result['events'].append({'event': kind, 'seconds': time.monotonic() - started,
                                 'utc': datetime.now(timezone.utc).isoformat(), **fields})
        save(output / 'events.json', result['events'])

    def run(*argv):
        return subprocess.check_output(list(map(str, argv)), text=True, stderr=subprocess.DEVNULL, timeout=8).strip()

    def xdo(*argv):
        return run('xdotool', *argv)

    def wait(predicate, message, timeout=12):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if app is not None and app.poll() is not None:
                raise AssertionError('Application exited: ' + message)
            value = predicate()
            if value:
                return value
            time.sleep(.06)
        raise AssertionError(message)

    def active_window():
        return int(run('xprop', '-root', '_NET_ACTIVE_WINDOW').rsplit(' ', 1)[-1], 16)

    def geometry(wid):
        fields = dict(line.split('=', 1) for line in xdo('getwindowgeometry', '--shell', wid).splitlines())
        return {key: int(fields[key]) for key in ('X', 'Y', 'WIDTH', 'HEIGHT')}

    def state():
        return {'active': active_window(), 'input_focus': int(xdo('getwindowfocus'))}

    def capture(wid, label, readiness=None):
        deadline = time.monotonic() + 12
        observations = []
        while True:
            before = geometry(wid)
            focus_before = state()
            screen = ImageGrab.grab(xdisplay=display)
            after = geometry(wid)
            focus_after = state()
            assert before == after, 'Window moved during capture'
            assert focus_before == focus_after, 'Focus changed during capture'
            x, y, w, h = (before[key] for key in ('X', 'Y', 'WIDTH', 'HEIGHT'))
            assert x >= 0 and y >= 0 and x + w <= screen.width and y + h <= screen.height
            image = screen.crop((x, y, x + w, y + h)).convert('RGB')
            pixels = np.asarray(image).astype(np.int16)
            if readiness is None:
                break
            observed = readiness(pixels)
            observations.append({'seconds': time.monotonic() - started, **observed})
            if observed['passed'] or time.monotonic() >= deadline:
                break
            if app.poll() is not None:
                raise AssertionError('Application exited before native paint readiness')
            time.sleep(.06)
        path = output / (label + '.png')
        image.save(path)
        event('capture', path=path.name, sha256=sha(path), geometry=before, focus=focus_after,
              readiness=observations)
        assert not observations or observations[-1]['passed'], 'Native source-color readiness failed: ' + label
        return pixels

    def compare(left, right):
        return [int(np.abs(a - b).max()) for a, b in zip(left, right)]

    try:
        config = root / 'config'
        (config / 'wacos-linux-preview').mkdir()
        (config / 'kwinrc').write_text('[Compositing]\nEnabled=false\n[Windows]\nFocusPolicy=ClickToFocus\n')
        (root / 'originals/probe.txt').write_text('Owned hover fixture; never opened.\n')
        (config / 'user-dirs.dirs').write_text(''.join(
            f'XDG_{key}_DIR="/fixture/originals"\n' for key in
            ('DESKTOP', 'DOWNLOAD', 'DOCUMENTS', 'PICTURES', 'MUSIC', 'VIDEOS', 'PUBLICSHARE', 'TEMPLATES')))
        fake_bin = root / 'bin'
        fake_bin.mkdir()
        for command in ('nmcli', 'bluetoothctl', 'pactl', 'brightnessctl', 'xdg-open'):
            path = fake_bin / command
            path.write_text('#!/bin/sh\nexit 2\n')
            path.chmod(0o755)
        (root / 'system').mkdir()
        os.environ.update(PATH='/fixture/bin:/usr/bin:/bin', GIO_USE_VFS='local',
                          XDG_DATA_DIRS='/fixture/system', LIBGL_ALWAYS_SOFTWARE='1',
                          XDG_SESSION_TYPE='x11', WINIT_X11_SCALE_FACTOR='1',
                          KWIN_COMPOSE='N', QT_QPA_PLATFORM='xcb')
        Path('/tmp/.X11-unix').mkdir(exist_ok=True)
        zero_guard = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        zero_guard.bind('/tmp/.X11-unix/X0')
        reader, writer = os.pipe()
        with (output / 'xvfb.log').open('w') as log:
            server = subprocess.Popen(['Xvfb', '-displayfd', str(writer), '-screen', '0', '1280x800x24', '-nolisten', 'tcp'],
                                      pass_fds=(writer,), stdout=log, stderr=log)
        os.close(writer)
        try:
            assert select.select([reader], [], [], 5)[0], 'Private Xvfb did not start'
            number = os.read(reader, 64).decode().strip()
            assert number.isdigit() and int(number) != 0, 'Refusing display :0'
            display = ':' + number
        finally:
            os.close(reader)
            zero_guard.close()
        os.environ['DISPLAY'] = display
        result['owned_display'] = display
        with (output / 'wm.log').open('w') as log:
            wm = subprocess.Popen(['kwin_x11', '--replace'], stdout=log, stderr=log)
        wait(lambda: 'WINDOW' in run('xprop', '-root', '_NET_SUPPORTING_WM_CHECK'), 'Owned KWin did not start')

        for appearance in ('light', 'dark'):
            save(config / 'wacos-linux-preview/state.json', {
                'dark': appearance == 'dark', 'magnify': False, 'pins': [],
                'preferences': {'appearance_source': appearance, 'genio': '0'}})
            with (output / (appearance + '-app.log')).open('w') as log:
                app = subprocess.Popen(['/fixture/preview', '--finder', '/fixture/originals', '--settings',
                                        '--appearance', appearance, '--quit-after-ms', '120000'], stdout=log, stderr=log)

            def mapped():
                try:
                    names = {int(w): xdo('getwindowname', w) for w in xdo('search', '--onlyvisible', '--pid', app.pid).splitlines()}
                    if 'WacOS Linux' in names.values() and any('Finder' in n for n in names.values()) and any('系统设置' in n for n in names.values()):
                        return names
                except subprocess.CalledProcessError:
                    pass
                return None
            names = wait(mapped, 'Root/Finder/Settings did not map', 25)
            root_id = next(w for w, name in names.items() if name == 'WacOS Linux')
            targets = [('finder', next(w for w, n in names.items() if 'Finder' in n),
                        [(26, 26.3), (49, 26.3), (72, 26.3)], (37, 26)),
                       ('settings', next(w for w, n in names.items() if '系统设置' in n),
                        [(23, 25), (46, 25), (69, 25)], (34, 25))]

            for name, wid, centers, gap in targets:
                label = appearance + '-' + name
                case = {'passed': False, 'window': wid, 'gap': gap, 'centers': centers}
                result['cases'][label] = case
                try:
                    xdo('windowactivate', '--sync', wid)
                    wait(lambda: active_window() == wid, label + ' did not become active')
                    xdo('windowmove', wid, 110, 55)
                    # Let the WM acknowledge geometry before coordinate-based input.
                    wait(lambda: geometry(wid)['X'] == 110 and geometry(wid)['Y'] == 55,
                         label + ' geometry did not settle')
                    xdo('mousemove', '--window', wid, 140, 100)
                    plain_image = capture(wid, label + '-active-plain', lambda image: active_ready(image, centers, name))
                    plain = inner_pixels(plain_image, centers)
                    xdo('mousemove', '--window', wid, *gap)
                    time.sleep(.3)
                    glyphs = inner_pixels(capture(wid, label + '-active-gap'), centers)
                    darkened = [int(((a - b).mean(axis=1) > 15).sum()) for a, b in zip(plain, glyphs)]
                    case['glyph_darkened_pixels'] = darkened
                    assert all(n >= 3 for n in darkened), 'Gap did not show glyphs in every light'
                    xdo('mousemove', '--window', wid, centers[0][0], int(centers[0][1]))
                    time.sleep(.3)
                    button = inner_pixels(capture(wid, label + '-active-single-button'), centers)
                    case['single_button_vs_gap_max_channel_delta'] = compare(button, glyphs)
                    assert max(case['single_button_vs_gap_max_channel_delta']) == 0

                    xdo('windowactivate', '--sync', root_id)
                    wait(lambda: active_window() == root_id, 'Root did not retain focus')
                    xdo('windowraise', wid)  # Raise only; never activate the subject.
                    xdo('mousemove', '--window', wid, 140, 100)
                    time.sleep(.35)
                    before = state()
                    assert before['active'] == root_id
                    inactive_image = capture(wid, label + '-inactive-plain',
                                             lambda image: inactive_ready(image, plain_image, centers, name, appearance))
                    inactive = inner_pixels(inactive_image, centers)
                    case['inactive_source_composite'] = inactive_ready(inactive_image, plain_image, centers, name, appearance)
                    assert case['inactive_source_composite']['passed']
                    xdo('mousemove', '--window', wid, *gap)
                    time.sleep(.35)
                    inactive_glyphs = inner_pixels(capture(wid, label + '-inactive-gap'), centers)
                    case['inactive_gap_vs_active_gap_max_channel_delta'] = compare(inactive_glyphs, glyphs)
                    assert max(case['inactive_gap_vs_active_gap_max_channel_delta']) == 0, 'Inactive hover did not restore all three colors/glyphs'
                    assert state() == before, 'Hover stole native active/input focus'
                    xdo('mousemove', 1240, 780)  # Actual native PointerGone/leave.
                    time.sleep(.35)
                    leave = inner_pixels(capture(wid, label + '-inactive-leave'), centers)
                    case['leave_vs_inactive_plain_max_channel_delta'] = compare(leave, inactive)
                    assert max(case['leave_vs_inactive_plain_max_channel_delta']) == 0, 'Glyph/color state remained after leaving the native window'
                    assert state() == before, 'Pointer leave changed focus'
                    case['focus_before_after'] = [before, state()]
                    case['passed'] = True
                except Exception as error:
                    case['error'] = type(error).__name__ + ': ' + str(error)
                    case['traceback'] = traceback.format_exc()
                    ImageGrab.grab(xdisplay=display).save(output / (label + '-failure-screen.png'))
            stop(app)
            app = None
        result['passed'] = len(result['cases']) == 4 and all(c['passed'] for c in result['cases'].values())
    except Exception as error:
        result['error'] = type(error).__name__ + ': ' + str(error)
        result['traceback'] = traceback.format_exc()
    finally:
        stop(app)
        stop(wm)
        stop(server)
        if zero_guard is not None:
            zero_guard.close()
        result['owned_processes_reaped'] = all(p is None or p.poll() is not None for p in (app, wm, server))
        save(output / 'results.json', result)
    return 0 if result['passed'] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, default=PROJECT / 'target/debug/wacos-linux-preview')
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/traffic-lights-ui')
    parser.add_argument('--inside', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.inside:
        return inside()
    for command in ('bwrap', 'dbus-run-session', 'Xvfb', 'kwin_x11', 'xdotool', 'xprop'):
        if shutil.which(command) is None:
            parser.error('Missing required tool: ' + command)
    args.output.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    script = Path(__file__).resolve()
    helper = script.with_name('finder_trash_restore.py')
    shutil.copy2(script, output / script.name)
    shutil.copy2(helper, output / helper.name)
    spec = importlib.util.spec_from_file_location('owned_sandbox', output / helper.name)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    with tempfile.TemporaryDirectory(prefix='.owned-', dir=output) as temporary:
        fixture = Path(temporary)
        shutil.copy2(args.binary.resolve(), fixture / 'preview')
        shutil.copy2(script, fixture / script.name)
        empty_project = fixture / 'empty-compiled-project'
        empty_project.mkdir()
        metadata = {'binary_sha256': sha(fixture / 'preview'), 'harness_sha256': sha(script),
                    'sandbox_helper_sha256': sha(output / helper.name),
                    'scope': 'Tahoe Finder/Settings shared traffic-light hover; Light and Dark; native focus preservation'}
        save(fixture / 'launch.json', metadata)
        command = module.sandbox_command(fixture, ['/usr/bin/python3', '/fixture/traffic_lights_ui.py', '--inside'],
            [(str(empty_project), str(PROJECT)), (str(PROJECT.parent.parent / 'icones'), str(PROJECT.parent.parent / 'icones'))])
        save(output / 'launch.json', {**metadata, 'command': command})
        with (output / 'sandbox.log').open('w') as log:
            try:
                status = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, timeout=180).returncode
            except subprocess.TimeoutExpired:
                status = 124
            finally:
                if (fixture / 'evidence').exists():
                    shutil.copytree(fixture / 'evidence', output, dirs_exist_ok=True)
        if not (output / 'results.json').exists():
            save(output / 'results.json', {**metadata, 'passed': False, 'exit_code': status,
                                           'error': 'Sandbox/setup failed before native results; see sandbox.log'})
    print(json.dumps({'output': str(output), 'exit_code': status}, indent=2))
    return status


if __name__ == '__main__':
    raise SystemExit(main())
