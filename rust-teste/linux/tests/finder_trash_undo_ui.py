#!/usr/bin/env python3
"""Native Delete/Ctrl+Z regression with real private GVfs Trash.

Only write/syntax-check until the root agent schedules a frozen-candidate run.
The passed Put Back fixture is imported for read-only utility functions only;
its flow is never executed or modified by this script.
"""
import argparse
from datetime import datetime, timezone
import importlib.util
import json
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import tempfile
import time
import traceback

import numpy as np
from PIL import Image, ImageGrab

from finder_trash_ui import inventory, ink, save, sha, stop

PROJECT = Path(__file__).resolve().parents[1]


def inside():
    fixture = Path('/fixture')
    assert os.environ.get('WACOS_TRASH_TEST_ROOT') == str(fixture)
    assert os.environ.get('HOME') == '/fixture/home'
    assert os.environ.get('GIO_USE_VFS') == 'gvfs'
    assert '/fixture/runtime/' in os.environ['DBUS_SESSION_BUS_ADDRESS']
    output = fixture / 'evidence'
    output.mkdir(exist_ok=True)
    captures = output / 'captures'
    captures.mkdir()
    result = {'passed': False, 'checks': {}, 'events': [],
              **json.loads((fixture / 'launch.json').read_text())}
    origin = time.monotonic()
    server = app = None
    display = None
    originals = fixture / 'originals'
    expected = {}
    stages = []

    def event(kind, **details):
        result['events'].append({'event': kind, 'seconds': time.monotonic() - origin,
                                 'utc': datetime.now(timezone.utc).isoformat(), **details})
        save(output / 'events.json', result['events'])

    def run(arguments, timeout=10, check=True):
        return subprocess.run(list(map(str, arguments)), capture_output=True, text=True,
                              timeout=timeout, check=check)

    def wait(predicate, message, timeout=12):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if app is not None and app.poll() is not None:
                raise AssertionError('Application exited: ' + message)
            value = predicate()
            if value:
                return value
            time.sleep(.08)
        raise AssertionError(message)

    def trash_rows():
        rows = json.loads(run(['/usr/bin/python3', __file__, '--inventory']).stdout)
        assert all(row['original_path'].startswith(str(originals) + '/') for row in rows), \
            'Refusing non-fixture Trash identity'
        return rows

    def trashed(path):
        return next((row for row in trash_rows() if row['original_path'] == str(path)), None)

    def restored(path):
        return path.is_file() and sha(path) == expected[str(path)] and trashed(path) is None

    def make(relative, payload):
        path = originals / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(payload)
        expected[str(path)] = sha(path)
        return path

    try:
        (output / 'mountinfo.txt').write_text(Path('/proc/self/mountinfo').read_text())
        save(output / 'isolation.json', {
            'mount_namespace': os.readlink('/proc/self/ns/mnt'),
            'pid_namespace': os.readlink('/proc/self/ns/pid'),
            'environment': {key: os.environ.get(key) for key in (
                'HOME', 'XDG_DATA_HOME', 'XDG_CONFIG_HOME', 'XDG_RUNTIME_DIR',
                'GIO_USE_VFS', 'DBUS_SESSION_BUS_ADDRESS', 'DBUS_SYSTEM_BUS_ADDRESS')}})
        mounted = run(['gio', 'mount', 'trash:///'], check=False)
        (output / 'gio-mount.log').write_text(mounted.stdout + mounted.stderr)
        assert trash_rows() == [], 'Fresh private GVfs Trash must be empty'

        single = make('single/alpha.txt', 'Single Delete and Undo must preserve these bytes.\n')
        make('single/z-survivor.txt', 'Unaffected single survivor.\n')
        multi_a = make('multi/a-member.txt', 'Batch member A.\n')
        multi_b = make('multi/b-member.txt', 'Batch member B.\n')
        survivor = make('multi/z-survivor.txt', 'Selection must remain on this survivor.\n')
        renamed_before = make('history/01-before.txt', 'Earlier rename survives a failed Trash undo.\n')
        renamed_after = renamed_before.with_name('01-after.txt')
        collision = make('history/10-conflict.txt', 'Original trashed collision bytes.\n')
        edit_deleted = make('editing/alpha.txt', 'Text undo must not consume this file history.\n')
        editor = make('editing/z-editor.txt', 'Rename editing fixture, never committed.\n')
        tab_deleted = make('tab-source/alpha.txt', 'Undo from another tab restores here without navigating.\n')
        make('tab-source/z-survivor.txt', 'Tab source survivor.\n')
        make('other/marker.txt', 'Destination tab must remain here.\n')
        window_deleted = make('window-source/alpha.txt', 'History is isolated per native Finder window.\n')
        make('window-source/z-survivor.txt', 'Native window survivor.\n')
        save(output / 'fixture-before.json', expected)

        config = fixture / 'config'
        (config / 'wacos-linux-preview').mkdir(exist_ok=True)
        save(config / 'wacos-linux-preview/state.json', {
            'dark': False, 'magnify': False, 'pins': [], 'control_layout': [],
            'preferences': {'appearance_source': 'light', 'genio': '0'}})
        (config / 'user-dirs.dirs').write_text(''.join(
            f'XDG_{name}_DIR="{originals}"\n' for name in
            ('DESKTOP', 'DOWNLOAD', 'DOCUMENTS', 'PICTURES', 'MUSIC', 'VIDEOS', 'PUBLICSHARE', 'TEMPLATES')))
        private_bin = fixture / 'bin'
        private_bin.mkdir(exist_ok=True)
        for name in ('nmcli', 'bluetoothctl', 'pactl', 'brightnessctl', 'xdg-open'):
            stub = private_bin / name
            stub.write_text('#!/bin/sh\nexit 2\n')
            stub.chmod(0o755)
        opener = private_bin / 'owned-opener'
        opener.write_text('#!/usr/bin/python3\nimport json,sys\n'
                          'with open("/fixture/evidence/unexpected-open.jsonl","a") as f:f.write(json.dumps(sys.argv)+"\\n")\n')
        opener.chmod(0o755)
        applications = fixture / 'data/applications'
        applications.mkdir(exist_ok=True)
        (applications / 'owned-opener.desktop').write_text(
            '[Desktop Entry]\nType=Application\nName=Owned test opener\nNoDisplay=true\n'
            'Exec=/fixture/bin/owned-opener %U\nMimeType=text/plain;inode/directory;\n')
        (config / 'mimeapps.list').write_text('[Default Applications]\ntext/plain=owned-opener.desktop;\ninode/directory=owned-opener.desktop;\n')
        os.environ.update(PATH='/fixture/bin:/usr/bin:/bin', LIBGL_ALWAYS_SOFTWARE='1',
                          XDG_SESSION_TYPE='x11', WINIT_X11_SCALE_FACTOR='1')
        Path('/tmp/.X11-unix').mkdir(exist_ok=True)
        zero_guard = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        zero_guard.bind('/tmp/.X11-unix/X0')
        reader, writer = os.pipe()
        with (output / 'xvfb.log').open('w') as log:
            server = subprocess.Popen(['Xvfb', '-displayfd', str(writer), '-screen', '0', '1280x800x24', '-nolisten', 'tcp'],
                                      pass_fds=(writer,), stdout=log, stderr=log)
        os.close(writer)
        try:
            assert select.select([reader], [], [], 5)[0], 'Owned Xvfb failed to report a display'
            number = os.read(reader, 64).decode().strip()
            assert number.isdigit() and int(number) != 0, 'Never use display :0'
            display = ':' + number
        finally:
            os.close(reader)
            zero_guard.close()
        os.environ['DISPLAY'] = display
        result['owned_display'] = display
        with (output / 'app.log').open('w') as log:
            app = subprocess.Popen(['/fixture/preview', '--finder', str(single.parent), '--appearance', 'light',
                                    '--capture-dir', str(captures), '--quit-after-ms', '240000'], stdout=log, stderr=log)

        def xdo(*arguments):
            return run(['xdotool', *arguments], timeout=5).stdout.strip()

        def windows():
            listed = run(['xdotool', 'search', '--onlyvisible', '--pid', app.pid], check=False)
            if listed.returncode:
                return {}
            try:
                return {wid: xdo('getwindowname', wid) for wid in listed.stdout.splitlines()}
            except subprocess.CalledProcessError:
                return {}

        def ready():
            current = windows()
            return current if 'WacOS Linux' in current.values() and any('Finder' in title for title in current.values()) else None
        ready_windows = wait(ready, 'Native Finder and root did not map', 25)
        child = next(wid for wid, title in ready_windows.items() if 'Finder' in title)
        result['window_ids'] = {'first_finder': child,
                               'root': next(wid for wid, title in ready_windows.items() if title == 'WacOS Linux')}
        tabs = 1

        def focus(wid=None):
            target = wid or child
            xdo('windowraise', target)
            xdo('windowfocus', '--sync', target)
            time.sleep(.12)

        def size(wid):
            xdo('windowsize', wid, 1060, 680)
            xdo('windowmove', wid, 100, 50)
            focus(wid)

        def key(value, wid=None):
            focus(wid)
            event('key', window=wid or child, key=value)
            xdo('key', '--clearmodifiers', value)
            time.sleep(.1)

        def type_ascii(value):
            assert value.isascii()
            event('type', text=value)
            xdo('type', '--clearmodifiers', '--delay', '2', value)

        def move(x, y, wid=None):
            xdo('mousemove', '--window', wid or child, x, y)
            time.sleep(.06)

        def row_top(index):
            # Ordinary folder: toolbar52 + optional tabs30 + List header28.
            # Unlike the Trash page, these fixtures have no Trash heading38.
            return 80 + (30 if tabs > 1 else 0) + index * 36

        def click_row(index):
            focus()
            move(340, row_top(index) + 18)
            event('click_row', row=index, position=[340, row_top(index) + 18])
            xdo('click', 1)
            time.sleep(.1)

        def blue(image, index):
            top = row_top(index)
            # Stay well to the right of the file icon and filename: an icon's
            # blue paint must not masquerade as a selected row background.
            pixels = np.asarray(image.crop((600, top + 3, 900, top + 33)))
            return int(((pixels[:, :, 2] > 150) & (pixels[:, :, 0] < 55) & (pixels[:, :, 1] < 145)).sum())

        def row_ink(image, index):
            top = row_top(index)
            return int(ink(image, (280, top + 6, 500, top + 30)).sum())

        def capture(label, wid=None):
            old = set(captures.glob('finder-*.png'))
            key('F12', wid)
            def complete():
                for path in sorted(set(captures.glob('finder-*.png')) - old):
                    try:
                        with Image.open(path) as image:
                            image.load()
                            if image.size == (1060, 680):
                                return path
                    except (OSError, SyntaxError):
                        pass
                return None
            source = wait(complete, 'Native capture did not complete: ' + label)
            target = output / f'{len(stages) + 1:02}-{label}.png'
            shutil.copy2(source, target)
            stages.append({'label': label, 'path': target.name, 'sha256': sha(target), 'window': wid or child})
            save(output / 'stages.json', stages)
            return Image.open(target).convert('RGB'), target

        def capture_until(label, predicate):
            def observed():
                image, path = capture(label)
                return (image, path) if predicate(image) else None
            return wait(observed, 'Required native pixels did not appear: ' + label)

        def goto(path):
            assert path.is_relative_to(originals)
            key('ctrl+l')
            key('ctrl+a')
            type_ascii(str(path))
            key('Return')
            wait(lambda: xdo('getwindowname', child).startswith(path.name + ' — '), 'Go to Folder did not reach owned fixture')
            key('ctrl+2')
            move(990, 580)

        def deleted(paths, label):
            key('Delete')
            wait(lambda: all(not p.exists() and trashed(p) is not None for p in paths), 'Delete did not reach real private Trash')
            save(output / (label + '-trash.json'), trash_rows())

        size(child)
        key('ctrl+2')
        move(990, 580)
        capture_until('single-ready', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) > 30)
        click_row(0)
        deleted([single], 'single-delete')
        capture_until('single-trashed', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) <= 5)
        key('ctrl+z')
        wait(lambda: restored(single), 'Single Ctrl+Z did not restore exact original bytes')
        capture_until('single-restored-selected', lambda image: blue(image, 0) > 1000 and blue(image, 1) < 50)
        result['checks']['single_delete_ctrl_z_restores_hash_and_selects_original'] = True

        goto(multi_a.parent)
        capture_until('multi-ready', lambda image: all(row_ink(image, i) > 30 for i in range(3)))
        click_row(0)
        key('shift+Down')
        capture_until('multi-two-selected', lambda image: blue(image, 0) > 1000 and blue(image, 1) > 1000 and blue(image, 2) < 50)
        deleted([multi_a, multi_b], 'multi-delete')
        capture_until('multi-survivor-only', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) <= 5)
        click_row(0)
        key('ctrl+z')
        wait(lambda: restored(multi_a) and restored(multi_b), 'One Ctrl+Z did not restore both members of the deletion')
        capture_until('multi-restored-survivor-remains-selected',
                      lambda image: blue(image, 0) < 50 and blue(image, 1) < 50 and blue(image, 2) > 1000)
        assert sha(survivor) == expected[str(survivor)]
        result['checks']['multi_delete_is_one_undo_and_preserves_survivor_selection'] = True

        goto(collision.parent)
        capture_until('history-ready', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) > 30)
        click_row(0)
        key('F2')
        key('ctrl+a')
        type_ascii(renamed_after.name)
        key('Return')
        wait(lambda: renamed_after.is_file() and not renamed_before.exists(), 'Earlier real rename failed')
        assert sha(renamed_after) == expected[str(renamed_before)]
        capture('history-renamed')
        click_row(1)
        deleted([collision], 'history-delete')
        capture_until('history-after-delete', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) <= 5)
        collision_row = trashed(collision)
        collision_trash = fixture / 'data/Trash/files' / collision_row['name']
        assert sha(collision_trash) == expected[str(collision)]
        collision.write_text('Different existing destination must never be overwritten.\n')
        occupied_hash = sha(collision)
        before_error, _ = capture('history-collision-present')
        footer = (440, 660, 1000, 676)
        previous_ink = int(ink(before_error, footer, 200).sum())
        key('ctrl+z')
        _, error_path = capture_until('history-undo-conflict-error',
            lambda image: int(ink(image, footer, 200).sum()) > previous_ink + 40)
        assert sha(collision) == occupied_hash and sha(collision_trash) == expected[str(collision)]
        assert trashed(collision)['uri'] == collision_row['uri']
        result['conflict_error_screenshot'] = error_path.name
        result['error_text_review'] = 'Inspect the native screenshot for 原始位置已存在，未覆盖; the pixel gate is not OCR'
        key('ctrl+z')
        wait(lambda: renamed_before.is_file() and not renamed_after.exists(), 'Failed Trash undo was not consumed; earlier rename remained inaccessible')
        assert sha(renamed_before) == expected[str(renamed_before)]
        assert sha(collision) == occupied_hash and sha(collision_trash) == expected[str(collision)]
        capture('history-older-rename-undone')
        result['checks']['conflict_preserves_both_files_and_consumes_only_the_trash_history_step'] = True

        goto(edit_deleted.parent)
        capture_until('editing-ready', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) > 30)
        click_row(0)
        deleted([edit_deleted], 'editing-delete')
        capture_until('editing-survivor-only', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) <= 5)
        click_row(0)
        key('F2')
        key('ctrl+a')
        type_ascii('uncommitted-name.txt')
        capture('editing-uncommitted-text')
        key('ctrl+z')
        capture('editing-text-undo-keeps-file-trashed')
        assert not edit_deleted.exists() and trashed(edit_deleted) is not None
        assert editor.is_file() and sha(editor) == expected[str(editor)]
        key('Escape')
        key('ctrl+z')
        wait(lambda: restored(edit_deleted), 'Text-field Ctrl+Z consumed the native file history')
        assert editor.is_file() and not (editor.parent / 'uncommitted-name.txt').exists()
        capture_until('editing-closed-file-undo-selected', lambda image: blue(image, 0) > 1000)
        result['checks']['editing_text_ctrl_z_does_not_consume_file_history'] = True

        goto(tab_deleted.parent)
        capture_until('tab-source-ready', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) > 30)
        click_row(0)
        deleted([tab_deleted], 'tab-delete')
        capture_until('tab-source-trashed', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) <= 5)
        key('ctrl+t')
        tabs = 2
        goto(originals / 'other')
        capture_until('other-tab-ready', lambda image: row_ink(image, 0) > 30)
        other_title = xdo('getwindowname', child)
        key('ctrl+z')
        wait(lambda: restored(tab_deleted), 'History was not shared across tabs of the same Finder')
        assert xdo('getwindowname', child) == other_title
        capture_until('other-tab-stays-put-without-forced-selection', lambda image: row_ink(image, 0) > 30 and blue(image, 0) < 50)
        result['checks']['shared_tab_history_restores_without_navigation_or_wrong_selection'] = True
        key('ctrl+w')
        tabs = 1

        goto(window_deleted.parent)
        capture_until('window-source-ready', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) > 30)
        click_row(0)
        deleted([window_deleted], 'window-delete')
        capture_until('first-window-trashed', lambda image: row_ink(image, 0) > 30 and row_ink(image, 1) <= 5)
        old_ids = set(windows())
        key('ctrl+n')
        def new_finder():
            return next((wid for wid, title in windows().items() if wid not in old_ids and 'Finder' in title), None)
        second = wait(new_finder, 'Second independent native Finder did not map')
        result['window_ids']['second_finder'] = second
        size(second)
        capture('second-window-before-empty-undo', second)
        key('ctrl+z', second)
        capture('second-window-empty-history', second)
        assert not window_deleted.exists() and trashed(window_deleted) is not None
        key('ctrl+z', child)
        wait(lambda: restored(window_deleted), 'Original native window lost its independent Undo history')
        capture_until('first-window-restores-own-history', lambda image: blue(image, 0) > 1000)
        result['checks']['native_finder_windows_keep_separate_undo_histories'] = True
        remaining = trash_rows()
        assert {row['original_path'] for row in remaining} == {str(collision)}, remaining
        assert sha(collision) == occupied_hash and sha(collision_trash) == expected[str(collision)]
        unexpected = output / 'unexpected-open.jsonl'
        assert not unexpected.exists() or not unexpected.read_text().strip(), 'A selection/edit action unexpectedly launched a file'
        result['checks']['all_unconflicted_files_restored_and_conflicting_trash_retained'] = True
        save(output / 'trash-after.json', remaining)
        result['passed'] = True
    except Exception as error:
        result['error'] = type(error).__name__ + ': ' + str(error)
        result['traceback'] = traceback.format_exc()
        if display:
            try:
                ImageGrab.grab(xdisplay=display).save(output / 'failure-screen.png')
            except Exception as capture_error:
                result['failure_capture_error'] = str(capture_error)
    finally:
        stop(app)
        stop(server)
        result['owned_application_and_xvfb_reaped'] = all(p is None or p.poll() is not None for p in (app, server))
        save(output / 'fixture-after.json', {str(path): sha(path) for path in originals.rglob('*') if path.is_file()})
        save(output / 'results.json', result)
    print(json.dumps({'passed': result['passed'], 'checks': result['checks'], 'error': result.get('error')}, ensure_ascii=False, indent=2))
    return 0 if result['passed'] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, default=PROJECT / 'target/debug/wacos-linux-preview')
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/finder-trash-undo-ui')
    parser.add_argument('--inside', action='store_true', help=argparse.SUPPRESS)
    parser.add_argument('--inventory', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.inventory:
        print(json.dumps(inventory(), ensure_ascii=False))
        return 0
    if args.inside:
        return inside()
    for tool in ('bwrap', 'dbus-run-session', 'Xvfb', 'xdotool', 'gio'):
        if shutil.which(tool) is None:
            parser.error('Missing required tool: ' + tool)
    args.output.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    script = Path(__file__).resolve()
    utility = script.with_name('finder_trash_ui.py')
    helper = script.with_name('finder_trash_restore.py')
    for source in (script, utility, helper):
        shutil.copy2(source, output / source.name)
    spec = importlib.util.spec_from_file_location('owned_trash_sandbox', output / helper.name)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    with tempfile.TemporaryDirectory(prefix='.owned-', dir=output) as temporary:
        fixture = Path(temporary)
        shutil.copy2(args.binary.resolve(), fixture / 'preview')
        for source in (script, utility):
            shutil.copy2(source, fixture / source.name)
        empty_project = fixture / 'empty-compiled-project'
        empty_project.mkdir()
        metadata = {'binary_sha256': sha(fixture / 'preview'), 'harness_sha256': sha(script),
                    'utility_sha256': sha(utility), 'sandbox_helper_sha256': sha(output / helper.name),
                    'scope': 'Native Delete/Ctrl+Z single, batch selection, conflict/history consumption, text focus, tabs and window isolation'}
        save(fixture / 'launch.json', metadata)
        command = module.sandbox_command(fixture, ['/usr/bin/python3', '/fixture/finder_trash_undo_ui.py', '--inside'],
            [(str(empty_project), str(PROJECT)), (str(PROJECT.parent.parent / 'icones'), str(PROJECT.parent.parent / 'icones'))])
        save(output / 'launch.json', {**metadata, 'command': command})
        with (output / 'sandbox.log').open('w') as log:
            try:
                completed = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, timeout=270)
                status = completed.returncode
            except subprocess.TimeoutExpired:
                status = 124
            finally:
                if (fixture / 'evidence').exists():
                    shutil.copytree(fixture / 'evidence', output, dirs_exist_ok=True)
        if not (output / 'results.json').exists():
            save(output / 'results.json', {**metadata, 'passed': False, 'sandbox_exit_code': status,
                                           'error': 'Isolation or process setup failed; inspect sandbox.log'})
    print(json.dumps({'output': str(output), 'exit_code': status}, indent=2))
    return status


if __name__ == '__main__':
    raise SystemExit(main())
