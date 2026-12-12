#!/usr/bin/env python3
"""Real X11 input regressions for Apps and native title bars on a private display.

Requires Xvfb, kwin_x11, xdotool, xprop, dbus-run-session and Pillow. All apps
are owned .desktop stubs. A private KWin handles actual maximize/restore. The
binary is frozen and hashed; inherited DISPLAY, system bus and XDG data are
never used. A failed baseline still records every independent case.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import subprocess
import sys
import tempfile
import time

from PIL import Image, ImageGrab

PROJECT = Path(__file__).resolve().parents[1]


def stop(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=4)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


def isolated(args):
    output = args.output
    result = {'passed': False, 'cases': {}, 'trace': [], 'events': [],
              'capture_method': 'application native F12', 'wm': 'owned kwin_x11'}
    server = wm = app = None
    started = time.monotonic()
    try:
        with tempfile.TemporaryDirectory(prefix='wacos-native-pointer-') as name:
            directory = Path(name)
            binary = directory / 'preview'
            shutil.copy2(args.binary, binary)
            result['binary_sha256'] = hashlib.file_digest(binary.open('rb'), 'sha256').hexdigest()
            (output / 'binary-sha256.txt').write_text(result['binary_sha256'] + '\n')
            config, data, runtime = (directory / key for key in ('config', 'data', 'runtime'))
            runtime.mkdir(mode=0o700)
            (config / 'wacos-linux-preview').mkdir(parents=True)
            (data / 'applications').mkdir(parents=True)
            (directory / 'system').mkdir()
            (directory / 'fixture').mkdir()
            (directory / 'fixture/probe.txt').write_text('Owned native pointer fixture.\n')
            (config / 'kwinrc').write_text('[Compositing]\nEnabled=false\n[Windows]\nFocusPolicy=ClickToFocus\n')
            state = {'dark': False, 'magnify': False, 'reduce_motion': False, 'pins': [],
                     'preferences': {'appearance_source': 'light'},
                     'app_order': [f'app{i:02}.desktop' for i in range(42)]}
            (config / 'wacos-linux-preview/state.json').write_text(json.dumps(state))
            fake_bin = directory / 'bin'
            fake_bin.mkdir()
            for program in ('nmcli', 'bluetoothctl', 'pactl', 'brightnessctl', 'xdg-open'):
                path = fake_bin / program
                path.write_text('#!/bin/sh\nexit 2\n')
                path.chmod(0o755)
            launcher = fake_bin / 'owned-app'
            launcher.write_text('#!/usr/bin/python3\nimport json,os,sys\n'
                                'with open(os.environ["WACOS_TEST_LAUNCH_LOG"],"a") as f:\n'
                                ' f.write(json.dumps({"argv":sys.argv,"cwd":os.getcwd()})+"\\n")\n')
            launcher.chmod(0o755)
            for i in range(42):
                (data / 'applications' / f'app{i:02}.desktop').write_text(
                    '[Desktop Entry]\nType=Application\n' + f'Name=App {i:02}\nExec="{launcher}" {i}\nCategories=Utility;\n')
            (config / 'user-dirs.dirs').write_text(''.join(
                f'XDG_{key}_DIR="{directory / "fixture"}"\n'
                for key in ('DESKTOP', 'DOWNLOAD', 'DOCUMENTS', 'PICTURES', 'MUSIC', 'VIDEOS')))
            captures = output / 'captures'
            captures.mkdir()
            launch_log = output / 'launches.jsonl'
            reader, writer = os.pipe()
            with (output / 'xvfb.log').open('w') as xvfb_log, (output / 'wm.log').open('w') as wm_log, (output / 'app.log').open('w') as app_log:
                server = subprocess.Popen(['Xvfb', '-displayfd', str(writer), '-screen', '0', '1280x800x24', '-nolisten', 'tcp'],
                                          pass_fds=(writer,), stdout=xvfb_log, stderr=xvfb_log)
                os.close(writer)
                try:
                    assert select.select([reader], [], [], 5)[0], 'Private Xvfb did not start'
                    number = os.read(reader, 64).decode().strip()
                finally:
                    os.close(reader)
                assert number.isdigit() and int(number) != 0
                env = dict(os.environ, DISPLAY=':' + number, XDG_CONFIG_HOME=str(config),
                           XDG_DATA_HOME=str(data), XDG_DATA_DIRS=str(directory / 'system'),
                           XDG_CACHE_HOME=str(directory / 'cache'), XDG_RUNTIME_DIR=str(runtime),
                           XDG_SESSION_TYPE='x11', GIO_USE_VFS='local', GIO_USE_VOLUME_MONITOR='unix',
                           DBUS_SYSTEM_BUS_ADDRESS='unix:path=' + str(runtime / 'no-system-bus'),
                           LIBGL_ALWAYS_SOFTWARE='1', WINIT_X11_SCALE_FACTOR='1', KWIN_COMPOSE='N',
                           QT_QPA_PLATFORM='xcb', WACOS_TEST_LAUNCH_LOG=str(launch_log),
                           PATH=str(fake_bin) + ':' + os.environ.get('PATH', ''))
                env.pop('WAYLAND_DISPLAY', None)
                env.pop('XAUTHORITY', None)
                result['environment'] = {'display': env['DISPLAY'], 'temporary_xdg': True,
                                         'fixture_apps': 42, 'owned_wm': True}

                def event(kind, **detail):
                    result['events'].append({'event': kind, 'seconds': round(time.monotonic() - started, 4),
                                             'utc': datetime.now(timezone.utc).isoformat(), **detail})
                    (output / 'events.json').write_text(json.dumps(result['events'], ensure_ascii=False, indent=2))

                def xdo(*values):
                    return subprocess.check_output(['xdotool', *map(str, values)], env=env,
                                                   text=True, stderr=subprocess.DEVNULL, timeout=5).strip()

                def prop(wid, key):
                    return subprocess.check_output(['xprop', '-id', str(wid), key], env=env, text=True, timeout=5).strip()

                def wait(predicate, message, timeout=10):
                    end = time.monotonic() + timeout
                    while time.monotonic() < end:
                        if predicate():
                            return
                        time.sleep(.05)
                    raise AssertionError(message)

                wm = subprocess.Popen(['kwin_x11', '--replace'], env=env, stdout=wm_log, stderr=wm_log)
                wait(lambda: 'WINDOW' in subprocess.check_output(['xprop', '-root', '_NET_SUPPORTING_WM_CHECK'], env=env, text=True), 'Private KWin did not map')
                app = subprocess.Popen([str(binary), '--finder', str(directory / 'fixture'), '--settings',
                                        '--capture-dir', str(captures), '--quit-after-ms', '180000'],
                                       env=env, stdout=app_log, stderr=app_log)

                def windows():
                    try:
                        return {wid: xdo('getwindowname', wid) for wid in xdo('search', '--onlyvisible', '--pid', app.pid).splitlines()}
                    except subprocess.CalledProcessError:
                        return {}

                wait(lambda: len(windows()) >= 3, 'Root/Finder/Settings did not map')
                mapped = windows()
                root = next(wid for wid, title in mapped.items() if title == 'WacOS Linux')
                finder = next(wid for wid, title in mapped.items() if 'Finder' in title)
                settings = next(wid for wid, title in mapped.items() if '系统设置' in title)
                xdo('windowsize', root, 1280, 800)
                xdo('windowmove', root, 0, 0)

                def focus(wid):
                    xdo('windowactivate', '--sync', wid)
                    time.sleep(.12)

                def key(wid, name):
                    focus(wid)
                    event('key', window=wid, key=name)
                    xdo('key', '--clearmodifiers', name)
                    time.sleep(.12)

                def click(wid, x, y):
                    xdo('mousemove', '--window', wid, x, y)
                    event('click', window=wid, x=x, y=y)
                    xdo('click', '1')

                def capture(wid, name):
                    before = set(captures.glob('*.png'))
                    key(wid, 'F12')
                    deadline = time.monotonic() + 8
                    while time.monotonic() < deadline:
                        for path in sorted(set(captures.glob('*.png')) - before):
                            try:
                                with Image.open(path) as picture:
                                    picture.verify()
                            except (FileNotFoundError, OSError, SyntaxError):
                                continue
                            result['trace'].append({'name': name, 'file': str(path.relative_to(output)),
                                                    'seconds': round(time.monotonic() - started, 3)})
                            (output / 'trace.json').write_text(json.dumps(result['trace'], indent=2))
                            return path
                        time.sleep(.04)
                    raise AssertionError('Native capture failed: ' + name)

                def maximized(wid):
                    return '_NET_WM_STATE_MAXIMIZED_HORZ' in prop(wid, '_NET_WM_STATE')

                def reset_window(wid):
                    subprocess.run(['wmctrl', '-ir', wid, '-b', 'remove,maximized_vert,maximized_horz'], env=env, check=True)
                    wait(lambda: not maximized(wid), 'Could not restore owned child')
                    focus(wid)
                    time.sleep(.4)

                def case(name, action):
                    try:
                        action()
                        result['cases'][name] = {'passed': True}
                    except Exception as error:
                        result['cases'][name] = {'passed': False, 'error': str(error)}
                        ImageGrab.grab(xdisplay=env['DISPLAY']).save(output / (name + '-failure.png'))
                    event('case_result', name=name, result=result['cases'][name])

                if args.geometry_only:
                    result['capture_method'] = 'passive X11 geometry queries; private-display PNG on failure only'
                    result['geometry_samples'] = []

                    def geometry(wid, stage):
                        values = dict(line.split('=', 1) for line in
                                      xdo('getwindowgeometry', '--shell', wid).splitlines())
                        actual = tuple(int(values[key]) for key in ('X', 'Y', 'WIDTH', 'HEIGHT'))
                        sample = {'seconds': round(time.monotonic() - started, 4),
                                  'stage': stage, 'window': wid, 'geometry': actual}
                        result['geometry_samples'].append(sample)
                        (output / 'geometry-samples.json').write_text(
                            json.dumps(result['geometry_samples'], indent=2) + '\n')
                        return actual

                    def stable_geometry(wid, target, stage):
                        # Initial mapping/configure events may still be in flight. Once
                        # the target is reached, even one observed bounce is a failure.
                        wait(lambda: geometry(wid, stage + '-ready') == target,
                             f'{stage}: geometry never reached {target}')
                        event('geometry_target_reached', stage=stage, window=wid, target=target)
                        end = time.monotonic() + 1.0
                        while time.monotonic() < end:
                            actual = geometry(wid, stage + '-passive')
                            assert actual == target, f'{stage}: geometry bounced from {target} to {actual}'
                            assert app.poll() is None, 'Preview exited during passive geometry observation'
                            time.sleep(.04)
                        event('geometry_passive_stable', stage=stage, window=wid, target=target,
                              observation_seconds=1.0, repaint_input=False)

                    def geometry_sequence():
                        # The fixture starts with the source Tahoe 801x625 geometry;
                        # centered on 1280x800, with the source 20px upward offset.
                        initial = (240, 68, 801, 625)
                        stable_geometry(settings, initial, 'initial')
                        target = (80, 90, 900, 650)
                        event('native_move_resize', window=settings, target=target)
                        xdo('windowmove', settings, target[0], target[1])
                        xdo('windowsize', settings, target[2], target[3])
                        stable_geometry(settings, target, 'moved-resized')
                        state_path = config / 'wacos-linux-preview/state.json'

                        def size_saved():
                            actual = geometry(settings, 'persist-wait')
                            assert actual == target, f'Geometry bounced while waiting for persistence: {actual}'
                            try:
                                saved = json.loads(state_path.read_text())
                            except (FileNotFoundError, json.JSONDecodeError):
                                return False
                            preferences = saved.get('preferences', {})
                            if (preferences.get('settings_window_width'),
                                    preferences.get('settings_window_height')) != ('900', '650'):
                                return False
                            (output / 'state-after-resize.json').write_text(
                                json.dumps(saved, ensure_ascii=False, indent=2) + '\n')
                            return True

                        wait(size_saved, 'Settings did not persist the observed 900x650 size')
                        event('geometry_size_persisted', width=900, height=650)
                        key(settings, 'ctrl+w')
                        wait(lambda: not any('系统设置' in title for title in windows().values()),
                             'Settings did not close')
                        assert app.poll() is None and root in windows(), 'Closing Settings closed the root'
                        event('settings_closed_root_alive', root=root)
                        focus(root)
                        click(root, 80, 14)
                        time.sleep(.2)
                        click(root, 110, 75)
                        wait(lambda: any('系统设置' in title for title in windows().values()),
                             'Root WacOS menu did not reopen Settings')
                        reopened = next(wid for wid, title in windows().items() if '系统设置' in title)
                        event('settings_reopened', previous_window=settings, window=reopened, root=root)
                        stable_geometry(reopened, target, 'reopened')
                        assert app.poll() is None and root in windows(), 'Root did not survive Settings reopening'

                    case('settings_geometry_stable_move_resize_and_reopen', geometry_sequence)

                for name, wid, content in ([] if args.geometry_only else
                                          [('finder', finder, (990, 580)), ('settings', settings, (790, 600))]):
                    def title_negative(wid=wid, content=content, name=name):
                        reset_window(wid)
                        capture(wid, name + '-before-title-pair')
                        time.sleep(.4)
                        click(wid, *content)
                        time.sleep(.12)
                        click(wid, 120, 22)
                        time.sleep(.35)
                        observed = {'state': prop(wid, '_NET_WM_STATE'), 'geometry': xdo('getwindowgeometry', '--shell', wid)}
                        event('title_negative_observation', target=name, **observed)
                        capture(wid, name + '-after-content-title')
                        assert not maximized(wid), 'Content click then first title click incorrectly maximized: ' + observed['state']
                    case(name + '_content_then_title_does_not_maximize', title_negative)

                    def title_distance(wid=wid, name=name):
                        reset_window(wid)
                        click(wid, 120, 22)
                        time.sleep(.12)
                        click(wid, 190, 22)
                        time.sleep(.3)
                        capture(wid, name + '-after-distant-title-clicks')
                        assert not maximized(wid), 'Two distant title positions incorrectly maximized'
                    case(name + '_distant_titles_do_not_maximize', title_distance)

                    def title_positive(wid=wid, name=name):
                        reset_window(wid)
                        xdo('mousemove', '--window', wid, 120, 22)
                        event('genuine_title_double_click', target=name, delay_ms=100)
                        xdo('click', '--repeat', 2, '--delay', 100, '1')
                        wait(lambda: maximized(wid), 'Genuine same-position title double click did not maximize')
                        capture(wid, name + '-genuine-double-maximized')
                        time.sleep(.4)
                        xdo('mousemove', '--window', wid, 120, 22)
                        xdo('click', '--repeat', 2, '--delay', 100, '1')
                        wait(lambda: not maximized(wid), 'Genuine title double click did not restore')
                        capture(wid, name + '-genuine-double-restored')
                    case(name + '_same_title_double_maximizes_and_restores', title_positive)

                def launches():
                    return [json.loads(line) for line in launch_log.read_text().splitlines()] if launch_log.exists() else []

                for mode in (() if args.geometry_only else ('grid', 'list')):
                    def apps_sequence(mode=mode):
                        key(root, 'ctrl+1')
                        time.sleep(.8)
                        if mode == 'list':
                            click(root, 987, 213)
                            time.sleep(.5)
                        capture(root, 'apps-' + mode + '-before')
                        before = len(launches())
                        time.sleep(.4)
                        a, b = ((428, 330), (534, 330)) if mode == 'grid' else ((500, 346), (500, 382))
                        click(root, *a)
                        time.sleep(.12)
                        click(root, *b)
                        time.sleep(.25)
                        capture(root, 'apps-' + mode + '-different-items')
                        assert len(launches()) == before, 'First click on a different unselected app launched it: ' + str(launches()[before:])
                        time.sleep(.4)
                        click(root, *b)
                        wait(lambda: len(launches()) == before + 1, 'Clicking the now-selected app did not launch')
                        assert launches()[-1]['argv'][1] == '2', launches()[-1]
                        capture(root, 'apps-' + mode + '-selected-launch')
                        time.sleep(.4)
                    case('apps_' + mode + '_different_item_then_selected_launch', apps_sequence)
                    # Whether the negative passed or launched, end at desktop.
                    key(root, 'Escape')
                    time.sleep(.4)
                result['launches'] = launches()
                result['passed'] = all(value['passed'] for value in result['cases'].values())
                result['windows'] = windows()
                if not result['passed']:
                    raise AssertionError('One or more native pointer cases failed')
    except Exception as error:
        result['error'] = str(error)
    finally:
        stop(app)
        stop(wm)
        stop(server)
        (output / 'results.json').write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n')
    print(json.dumps({'output': str(output), 'passed': result['passed'], 'cases': result['cases'], 'error': result.get('error')}, ensure_ascii=False, indent=2))
    return 0 if result['passed'] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, default=PROJECT / 'target/debug/wacos-linux-preview')
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/native-pointer-ui')
    parser.add_argument('--geometry-only', action='store_true',
                        help='Only verify passive Settings geometry, move/resize persistence, and reopening')
    parser.add_argument('--isolated', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.isolated:
        return isolated(args)
    args.output.mkdir(parents=True, exist_ok=True)
    args.output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    bus = args.output / 'dbus-session.conf'
    bus.write_text('<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context="default"><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>')
    command = ['dbus-run-session', '--config-file', str(bus), '--', sys.executable, str(Path(__file__).resolve()),
               '--isolated', '--output', str(args.output), '--binary', str(args.binary.resolve())]
    if args.geometry_only:
        command.append('--geometry-only')
    return subprocess.run(command, timeout=200).returncode


if __name__ == '__main__':
    raise SystemExit(main())
