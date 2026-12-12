#!/usr/bin/env python3
"""Capture native Settings pages in light/dark on a private Xvfb.

Build first, then python3 tests/settings_render_ui.py. This deliberately uses
the application's F12 capture, never the user's display or a root screenshot.
The resulting PNGs are visual review evidence, not a claim of pixel equivalence.
"""
import argparse
from datetime import datetime
import hashlib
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

from PIL import Image, ImageChops, ImageStat

PROJECT = Path(__file__).resolve().parents[1]
PAGES = ('aparencia', 'dock', 'central', 'transparencia', 'personalizar_dock')


def stop(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


def isolated(output, pages, theme):
    golden = theme == 'golden'
    size = (740, 690) if golden else (801, 625)
    sidebar = 231 if golden else 247
    flags = {'liquid_glass': '1', 'golden_gate': '1'} if golden else {}
    content_box = (sidebar + (21 if golden else 20), 65 if golden else 58, size[0] - 20, size[1] - 20)
    parked_pointer = (size[0] - 21, size[1] - 15)
    evidence = {'passed': False, 'captures': [], 'theme': 'Golden Gate' if golden else 'Tahoe',
                'theme_flags': flags,
                'expected_geometry': {'window': list(size), 'sidebar_width': sidebar,
                                      'sidebar_band': 102 if golden else 85, 'content_band': 62},
                'capture_method': 'application native Settings viewport / F12'}
    with tempfile.TemporaryDirectory(prefix='wacos-settings-render-') as temporary:
        directory = Path(temporary)
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
            probe.bind(str(directory / 'socket-check'))
        executable = directory / 'wacos-linux-preview'
        shutil.copy2(PROJECT / 'target/debug/wacos-linux-preview', executable)
        with executable.open('rb') as binary:
            evidence['binary_sha256'] = hashlib.file_digest(binary, 'sha256').hexdigest()
        for name in ('runtime', 'data/applications', 'system', 'bin', 'config/wacos-linux-preview'):
            (directory / name).mkdir(parents=True, exist_ok=True)
        (directory / 'runtime').chmod(0o700)
        for program in ('nmcli', 'bluetoothctl', 'pactl', 'brightnessctl'):
            stub = directory / 'bin' / program
            stub.write_text('#!/bin/sh\nexit 2\n')
            stub.chmod(0o755)
        reader, writer = os.pipe()
        app = server = None
        try:
            with (output / 'xvfb.log').open('w') as log:
                server = subprocess.Popen(
                    ['Xvfb', '-displayfd', str(writer), '-screen', '0', '1280x800x24', '-nolisten', 'tcp'],
                    pass_fds=(writer,), stdout=log, stderr=log)
            os.close(writer)
            assert select.select([reader], [], [], 8)[0], 'Private Xvfb startup timed out'
            display = os.read(reader, 64).decode().strip()
            assert display.isdigit() and int(display) != 0, 'Refusing non-private display'
            env = dict(os.environ, DISPLAY=f':{display}', XDG_SESSION_TYPE='x11',
                       XDG_CONFIG_HOME=str(directory / 'config'),
                       XDG_DATA_HOME=str(directory / 'data'), XDG_DATA_DIRS=str(directory / 'system'),
                       XDG_RUNTIME_DIR=str(directory / 'runtime'), LIBGL_ALWAYS_SOFTWARE='1',
                       WINIT_X11_SCALE_FACTOR='1', WINIT_UNIX_BACKEND='x11', GIO_USE_VFS='local',
                       DBUS_SYSTEM_BUS_ADDRESS=f'unix:path={directory / "no-system-bus"}',
                       PATH=str(directory / 'bin') + ':' + os.environ.get('PATH', ''))
            env.pop('WAYLAND_DISPLAY', None)
            env.pop('XAUTHORITY', None)
            evidence['environment'] = {'display': env['DISPLAY'], 'size': [1280, 800], 'private_xdg': True}

            def xdo(*args):
                return subprocess.check_output(['xdotool', *map(str, args)], env=env, text=True,
                                               stderr=subprocess.DEVNULL, timeout=5).strip()

            state = directory / 'config/wacos-linux-preview/state.json'
            for dark in (False, True):
                for page in pages:
                    name = page + ('-dark' if dark else '-light')
                    folder = output / name
                    folder.mkdir()
                    state.write_text(json.dumps({'pins': [], 'dark': dark, 'magnify': False,
                                                 'preferences': {'appearance_source': 'dark' if dark else 'light', **flags}}))
                    with (folder / 'app.log').open('w') as log:
                        app = subprocess.Popen([str(executable), '--settings-page', page, '--capture-dir',
                                                str(folder), '--quit-after-ms', '20000'], env=env,
                                               stdout=log, stderr=log)
                    deadline = time.monotonic() + 8
                    child = None
                    while time.monotonic() < deadline:
                        assert app.poll() is None, (folder / 'app.log').read_text()
                        try:
                            ids = xdo('search', '--onlyvisible', '--pid', app.pid).splitlines()
                            child = next((wid for wid in ids if '系统设置' in xdo('getwindowname', wid)), None)
                        except subprocess.CalledProcessError:
                            pass
                        if child:
                            break
                        time.sleep(.05)
                    assert child, 'Settings viewport did not map'
                    assert int(xdo('getwindowpid', child)) == app.pid
                    time.sleep(.7)
                    # The root maps after the immediate child on some X11
                    # backends; input focus alone does not put the child above
                    # it on an Xvfb without a window manager.
                    xdo('windowraise', child)
                    xdo('windowfocus', '--sync', child)
                    xdo('mousemove', '--window', child, *parked_pointer)
                    time.sleep(.15)
                    for index, position in enumerate(('top', 'bottom'), 1):
                        if position == 'bottom':
                            xdo('windowraise', child)
                            xdo('windowfocus', '--sync', child)
                            xdo('mousemove', '--window', child, size[0] - 71, 400)
                            time.sleep(.15)
                            location = xdo('getmouselocation', '--shell')
                            pointer_window = dict(line.split('=', 1) for line in location.splitlines())['WINDOW']
                            assert pointer_window == child, f'Wheel would target {pointer_window}, expected child {child}'
                            xdo('click', '--repeat', 35, '--delay', 12, '5')
                            xdo('mousemove', '--window', child, *parked_pointer)
                            time.sleep(.6)
                        xdo('windowfocus', '--sync', child)
                        xdo('keydown', 'F12')
                        time.sleep(.08)
                        xdo('keyup', 'F12')
                        image = folder / f'settings-{index:03}.png'
                        deadline = time.monotonic() + 5
                        while time.monotonic() < deadline:
                            assert app.poll() is None, 'Application exited during native capture'
                            try:
                                with Image.open(image) as candidate:
                                    assert candidate.size == size, candidate.size
                                    candidate.verify()
                                if golden and position == 'top':
                                    # Reopen after verify: loading pixels closes
                                    # Pillow's PNG stream and prevents verify.
                                    with Image.open(image) as pixels:
                                        side_color = (43, 41, 40) if dark else (236, 235, 236)
                                        content_color = (29, 28, 29) if dark else (255, 255, 255)
                                        assert pixels.getpixel((sidebar - 1, 20))[:3] == side_color
                                        assert pixels.getpixel((sidebar + 1, 20))[:3] == content_color
                                    evidence['sidebar_edge_verified_from_pixels'] = True
                                break
                            except (FileNotFoundError, OSError, SyntaxError):
                                time.sleep(.03)
                        else:
                            raise AssertionError(f'Native capture timed out: {name}/{position}')
                        destination = folder / f'{position}.png'
                        shutil.copy2(image, destination)
                        evidence['captures'].append({'page': page, 'dark': dark, 'position': position,
                                                     'file': str(destination.relative_to(output)), 'size': list(size)})
                    with Image.open(folder / 'top.png') as top, Image.open(folder / 'bottom.png') as bottom:
                        delta = ImageChops.difference(top.convert('RGB').crop(content_box),
                                                     bottom.convert('RGB').crop(content_box))
                        mean = sum(ImageStat.Stat(delta).mean) / 3
                        assert mean > 1.0, f'{name}: wheel did not change visible content ({mean})'
                    stop(app)
                    print('Captured', name, flush=True)
            evidence['passed'] = True
        finally:
            stop(app)
            stop(server)
            os.close(reader)
            (output / 'results.json').write_text(json.dumps(evidence, ensure_ascii=False, indent=2) + '\n')
    print('Evidence:', output, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/settings-render-ui')
    parser.add_argument('--pages', nargs='+', choices=PAGES, default=PAGES,
                        help='Limit a follow-up rendering check; default captures all five pages')
    parser.add_argument('--theme', choices=('tahoe', 'golden'), default='tahoe',
                        help='Temporary source theme fixture; default Tahoe is unchanged')
    parser.add_argument('--isolated', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.isolated:
        isolated(args.output, args.pages, args.theme)
        return
    args.output.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    subprocess.run(['dbus-run-session', '--', sys.executable, str(Path(__file__).resolve()),
                    '--isolated', '--output', str(output), '--theme', args.theme,
                    '--pages', *args.pages], check=True, timeout=180)


if __name__ == '__main__':
    main()
