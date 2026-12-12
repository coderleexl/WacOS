#!/usr/bin/env python3
"""Native Finder Put Back: private mount/PID namespaces, GVfs bus and Xvfb.

Only fixture-owned files may be restored. This uses the shared headless GIO
sandbox, never GIO_USE_VFS=local or the user's existing GVfs/session/display.
Build separately; the root agent schedules actual GPU/native runs.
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
import statistics
import subprocess
import sys
import tempfile
import time
import traceback

import numpy as np
from PIL import Image, ImageGrab

PROJECT = Path(__file__).resolve().parents[1]


def save(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + '\n')


def sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def inventory():
    """Read real top-level GVfs identities; never infer originals from names."""
    import gi
    gi.require_version('Gio', '2.0')
    from gi.repository import Gio
    root = Gio.File.new_for_uri('trash:///')
    iterator = root.enumerate_children('standard::name,standard::display-name,standard::type,trash::orig-path',
                                      Gio.FileQueryInfoFlags.NOFOLLOW_SYMLINKS, None)
    rows = []
    try:
        while (info := iterator.next_file(None)) is not None:
            rows.append({'name': info.get_name(), 'display_name': info.get_display_name(),
                         'uri': root.get_child(info.get_name()).get_uri(),
                         'original_path': info.get_attribute_byte_string('trash::orig-path'),
                         'file_type': int(info.get_file_type())})
    finally:
        iterator.close(None)
    return rows


def stop(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=4)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


def ink(image, region, threshold=180):
    pixels = np.asarray(image.convert('RGB').crop(region))
    return np.max(pixels, axis=2) < threshold


def inside():
    root = Path('/fixture')
    assert os.environ.get('WACOS_TRASH_TEST_ROOT') == str(root)
    assert os.environ.get('HOME') == '/fixture/home'
    assert os.environ.get('GIO_USE_VFS') == 'gvfs'
    assert '/fixture/runtime/' in os.environ['DBUS_SESSION_BUS_ADDRESS']
    output = root / 'evidence'
    output.mkdir(exist_ok=True)
    result = {'passed': False, 'checks': {}, 'events': [],
              **json.loads((root / 'launch.json').read_text())}
    started = time.monotonic()
    server = app = None
    display = None
    stage_index = 0
    captures = output / 'captures'
    captures.mkdir()

    def event(kind, **fields):
        result['events'].append({'event': kind, 'seconds': time.monotonic() - started,
                                 'utc': datetime.now(timezone.utc).isoformat(), **fields})
        save(output / 'events.json', result['events'])

    def run(argv, timeout=10, check=True):
        completed = subprocess.run(list(map(str, argv)), capture_output=True, text=True,
                                   timeout=timeout, check=check)
        return completed

    def read_trash():
        rows = json.loads(run(['/usr/bin/python3', __file__, '--inventory']).stdout)
        assert all(row['original_path'].startswith('/fixture/originals/') for row in rows), \
            'Private GVfs exposed a non-fixture original; refusing all UI mutations'
        return rows

    def wait(predicate, message, timeout=12):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if app is not None and app.poll() is not None:
                raise AssertionError('Native application exited before ' + message)
            value = predicate()
            if value:
                return value
            time.sleep(.08)
        raise AssertionError(message)

    try:
        save(output / 'isolation.json', {
            'environment': {key: os.environ.get(key) for key in (
                'HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_RUNTIME_DIR',
                'DBUS_SESSION_BUS_ADDRESS', 'DBUS_SYSTEM_BUS_ADDRESS', 'GIO_USE_VFS', 'GIO_USE_VOLUME_MONITOR')},
            'mount_namespace': os.readlink('/proc/self/ns/mnt'),
            'pid_namespace': os.readlink('/proc/self/ns/pid'),
            'host_home_and_tmp_not_mounted': True})
        (output / 'mountinfo.txt').write_text(Path('/proc/self/mountinfo').read_text())
        original = root / 'originals'
        restore = original / '00-restore.txt'
        collision = original / '10-collision.txt'
        restore.write_text('Native Put Back must preserve these actual bytes.\n')
        collision.write_text('Original trashed content; never overwrite or discard it.\n')
        restore_hash, trashed_collision_hash = sha(restore), sha(collision)
        run(['gio', 'trash', '--', restore, collision])
        assert not restore.exists() and not collision.exists()
        mounted = run(['gio', 'mount', 'trash:///'], check=False)
        (output / 'gio-mount.log').write_text(mounted.stdout + mounted.stderr)
        rows = read_trash()  # Actual URI support, not a local Trash-folder substitute.
        assert len(rows) == 2 and {row['original_path'] for row in rows} == {str(restore), str(collision)}, rows
        expected = {row['original_path']: row for row in rows}
        trash_paths = {path: root / 'data/Trash/files' / row['name'] for path, row in expected.items()}
        assert sha(trash_paths[str(restore)]) == restore_hash
        assert sha(trash_paths[str(collision)]) == trashed_collision_hash
        collision.write_text('Existing destination belongs to a different file; must survive.\n')
        destination_hash = sha(collision)
        save(output / 'trash-before.json', rows)
        result['owned_files'] = {
            'restore': {'original': str(restore), 'trash': str(trash_paths[str(restore)]), 'sha256': restore_hash},
            'collision': {'original': str(collision), 'trash': str(trash_paths[str(collision)]),
                          'trashed_sha256': trashed_collision_hash, 'existing_sha256': destination_hash}}
        save(output / 'fixture-before.json', result['owned_files'])
        result['checks']['actual_private_gvfs_trash_contains_only_owned_entries'] = True

        config = root / 'config'
        (config / 'wacos-linux-preview').mkdir(exist_ok=True)
        save(config / 'wacos-linux-preview/state.json', {
            'dark': False, 'magnify': False, 'pins': [], 'control_layout': [],
            'preferences': {'appearance_source': 'light', 'genio': '0'}})
        (config / 'user-dirs.dirs').write_text(''.join(
            f'XDG_{name}_DIR="{original}"\n' for name in
            ('DESKTOP', 'DOWNLOAD', 'DOCUMENTS', 'PICTURES', 'MUSIC', 'VIDEOS', 'PUBLICSHARE', 'TEMPLATES')))
        private_bin = root / 'bin'
        private_bin.mkdir(exist_ok=True)
        for name in ('nmcli', 'bluetoothctl', 'pactl', 'brightnessctl', 'xdg-open'):
            stub = private_bin / name
            stub.write_text('#!/bin/sh\nexit 2\n')
            stub.chmod(0o755)
        opener = private_bin / 'owned-opener'
        opener.write_text('#!/usr/bin/python3\nimport json,sys\n'
                          'with open("/fixture/evidence/unexpected-open.jsonl","a") as f: f.write(json.dumps(sys.argv)+"\\n")\n')
        opener.chmod(0o755)
        applications = root / 'data/applications'
        applications.mkdir(exist_ok=True)
        (applications / 'owned-opener.desktop').write_text(
            '[Desktop Entry]\nType=Application\nName=Owned test opener\nNoDisplay=true\n'
            'Exec=/fixture/bin/owned-opener %U\nMimeType=text/plain;inode/directory;\n')
        (config / 'mimeapps.list').write_text('[Default Applications]\ntext/plain=owned-opener.desktop;\ninode/directory=owned-opener.desktop;\n')
        os.environ.update(PATH='/fixture/bin:/usr/bin:/bin', LIBGL_ALWAYS_SOFTWARE='1',
                          XDG_SESSION_TYPE='x11', WINIT_X11_SCALE_FACTOR='1')
        # Reserve only the namespace-private filesystem socket numbered zero.
        # Never connect to the host's display, even if its abstract socket exists.
        Path('/tmp/.X11-unix').mkdir(exist_ok=True)
        zero_guard = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        zero_guard.bind('/tmp/.X11-unix/X0')
        reader, writer = os.pipe()
        with (output / 'xvfb.log').open('w') as log:
            server = subprocess.Popen(['Xvfb', '-displayfd', str(writer), '-screen', '0', '1280x800x24', '-nolisten', 'tcp'],
                                      pass_fds=(writer,), stdout=log, stderr=log)
        os.close(writer)
        try:
            assert select.select([reader], [], [], 5)[0], 'Owned Xvfb did not report its display'
            number = os.read(reader, 64).decode().strip()
            assert number.isdigit() and int(number) != 0, 'Refusing display :0 even inside the private mount namespace'
            display = ':' + number
        finally:
            os.close(reader)
            zero_guard.close()
        os.environ['DISPLAY'] = display
        result['owned_display'] = display
        result['display_is_private_mount_namespace'] = True
        with (output / 'app.log').open('w') as log:
            app = subprocess.Popen(['/fixture/preview', '--finder', 'trash:///', '--appearance', 'light',
                                    '--capture-dir', str(captures), '--quit-after-ms', '120000'], stdout=log, stderr=log)

        def xdo(*values):
            return run(['xdotool', *values], timeout=5).stdout.strip()

        ready_windows = None
        def ready():
            nonlocal ready_windows
            found = run(['xdotool', 'search', '--onlyvisible', '--pid', app.pid], check=False)
            if found.returncode:
                return False
            try:
                windows = {wid: xdo('getwindowname', wid) for wid in found.stdout.splitlines()}
            except subprocess.CalledProcessError:
                return False
            if 'WacOS Linux' in windows.values() and any('Finder' in title for title in windows.values()):
                ready_windows = windows
                return True
            return False
        wait(ready, 'Root and native Trash Finder did not map', 25)
        child = next(wid for wid, title in ready_windows.items() if 'Finder' in title)
        result['window_ids'] = {'finder': child, 'root': next(wid for wid, title in ready_windows.items() if title == 'WacOS Linux')}
        xdo('windowsize', child, 1060, 680)
        xdo('windowmove', child, 100, 50)
        xdo('windowraise', child)
        xdo('windowfocus', '--sync', child)
        time.sleep(.2)
        trash_title = xdo('getwindowname', child)

        def key(value):
            event('key', key=value, window=child)
            xdo('key', '--clearmodifiers', value)
            time.sleep(.1)

        def move(x, y):
            xdo('mousemove', '--window', child, x, y)
            time.sleep(.06)

        def capture(label):
            nonlocal stage_index
            old = set(captures.glob('finder-*.png'))
            key('F12')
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
            path = wait(complete, 'Native Finder capture did not finish: ' + label)
            stage_index += 1
            stable = output / f'{stage_index:02}-{label}.png'
            shutil.copy2(path, stable)
            event('capture', label=label, path=stable.name, sha256=sha(stable))
            return Image.open(stable).convert('RGB'), stable

        def capture_until(label, predicate):
            def observed():
                image, path = capture(label)
                return (image, path) if predicate(image) else None
            return wait(observed, label + ' did not reach its required pixels')

        key('ctrl+2')
        move(990, 580)
        # Trash has its own 38-DIP heading below the 52-DIP toolbar
        # (finder_window.rs), followed by the 28-DIP list header.
        row1, row2 = (300, 124, 480, 148), (300, 160, 480, 184)
        initial, _ = capture_until('trash-two-entries', lambda image: ink(image, row1).sum() > 30 and ink(image, row2).sum() > 30)
        collision_name_mask = ink(initial, row2)

        def put_back(label):
            # Toolbar52 + Trash heading38 + list header28 + half-row18.
            anchor = (340, 136)
            move(*anchor)
            event('right_click_owned_trash_item', anchor=anchor)
            xdo('click', 3)
            time.sleep(.2)
            menu, menu_path = capture(label + '-menu')
            left, top, height = anchor[0] + 1, anchor[1] + 1, 152
            scores = []
            for width in range(189, 382):
                right = left + width
                differences = [sum(abs(a - b) for a, b in zip(menu.getpixel((right - 2, y)), menu.getpixel((right + 2, y)))) / 3
                               for y in range(top + 16, top + height - 16, 9)]
                scores.append((statistics.median(differences), width))
            score, width = max(scores)
            assert score > 2, 'The real context card did not render; refusing a blind row click'
            move(left + 70, top + 17)
            hovered, _ = capture(label + '-first-item-hover')
            pixels = np.asarray(hovered.crop((left + 8, top + 7, left + width - 8, top + 27)))
            blue = (pixels[:, :, 2] > 150) & (pixels[:, :, 0] < 55) & (pixels[:, :, 1] < 145)
            assert int(blue.sum()) > 300, 'Top-level Put Back is not enabled/highlighted'
            event('put_back_first_context_item', anchor=anchor, menu_rect=[left, top, left + width, top + height],
                  menu_screenshot=menu_path.name, observed_right_edge_score=score)
            xdo('click', 1)
            move(990, 580)

        put_back('restore-success')
        wait(lambda: restore.is_file() and sha(restore) == restore_hash, 'Put Back did not restore original bytes at the actual original path')
        wait(lambda: len(read_trash()) == 1, 'Real GVfs Trash still contains the restored entry')
        assert not trash_paths[str(restore)].exists()
        result['checks']['context_first_item_restores_original_path_and_hash'] = True

        def refreshed(image):
            now = ink(image, row1)
            union = int(np.logical_or(now, collision_name_mask).sum())
            overlap = int(np.logical_and(now, collision_name_mask).sum()) / max(1, union)
            return overlap >= .90 and int(ink(image, row2).sum()) <= 5
        refreshed_image, refreshed_path = capture_until('trash-refreshed-one-entry', refreshed)
        assert xdo('getwindowname', child) == trash_title, 'Put Back unexpectedly navigated away from Trash'
        result['checks']['trash_stays_open_and_actual_remaining_row_moves_up'] = True
        save(output / 'trash-after-success.json', read_trash())

        footer = (440, 660, 1000, 676)
        old_footer_ink = int(ink(refreshed_image, footer, 200).sum())
        put_back('restore-conflict')
        error_image, error_path = capture_until('conflict-visible-error',
            lambda image: int(ink(image, footer, 200).sum()) > old_footer_ink + 40)
        remaining = read_trash()
        assert len(remaining) == 1 and remaining[0]['uri'] == expected[str(collision)]['uri'], remaining
        assert sha(collision) == destination_hash
        assert sha(trash_paths[str(collision)]) == trashed_collision_hash
        assert xdo('getwindowname', child) == trash_title
        result['checks']['conflict_preserves_existing_destination_and_original_trash_bytes'] = True
        result['checks']['conflict_displays_extended_status_text_in_native_window'] = True
        result['error_visual_evidence'] = {
            'screenshot': error_path.name, 'region': footer,
            'before_ink_pixels': old_footer_ink, 'after_ink_pixels': int(ink(error_image, footer, 200).sum()),
            'expected_prefix_for_human_review': '原始位置已存在，未覆盖：',
            'limitation': 'Pixel assertion proves changed extended status text, not OCR of exact error wording; inspect the retained native screenshot'}
        save(output / 'filesystem-readback.json', {
            'restored_path': str(restore), 'restored_sha256': sha(restore), 'expected_restored_sha256': restore_hash,
            'existing_destination': str(collision), 'existing_sha256': sha(collision), 'expected_existing_sha256': destination_hash,
            'remaining_trash': remaining, 'remaining_trash_sha256': sha(trash_paths[str(collision)]),
            'expected_trash_sha256': trashed_collision_hash, 'refreshed_screenshot': refreshed_path.name})
        unexpected = output / 'unexpected-open.jsonl'
        assert not unexpected.exists() or not unexpected.read_text().strip(), 'Right-click unexpectedly activated a file'
        result['checks']['context_did_not_launch_file_opener'] = True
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
        final_files = {}
        for item in result.get('owned_files', {}).values():
            for key in ('original', 'trash'):
                path = Path(item[key])
                final_files[str(path)] = {'exists': path.exists(), 'sha256': sha(path) if path.is_file() else None}
        save(output / 'fixture-after.json', final_files)
        save(output / 'results.json', result)
    print(json.dumps({'passed': result['passed'], 'checks': result['checks'], 'error': result.get('error')}, ensure_ascii=False, indent=2))
    return 0 if result['passed'] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, default=PROJECT / 'target/debug/wacos-linux-preview')
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/finder-trash-ui')
    parser.add_argument('--inside', action='store_true', help=argparse.SUPPRESS)
    parser.add_argument('--inventory', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.inventory:
        print(json.dumps(inventory(), ensure_ascii=False))
        return 0
    if args.inside:
        return inside()
    for command in ('bwrap', 'dbus-run-session', 'Xvfb', 'xdotool', 'gio'):
        if shutil.which(command) is None:
            parser.error('Missing required tool: ' + command)
    args.output.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    script = Path(__file__).resolve()
    helper = script.with_name('finder_trash_restore.py')
    shutil.copy2(script, output / 'finder_trash_ui.py')
    shutil.copy2(helper, output / 'finder_trash_restore.py')
    spec = importlib.util.spec_from_file_location('owned_trash_sandbox', output / helper.name)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    with tempfile.TemporaryDirectory(prefix='.owned-', dir=output) as temporary:
        fixture = Path(temporary)
        shutil.copy2(args.binary.resolve(), fixture / 'preview')
        shutil.copy2(script, fixture / script.name)
        # Satisfy the compiled asset(path)'s ../.. traversal without exposing
        # the checkout or the user's HOME/Trash inside the namespace.
        empty_project = fixture / 'empty-compiled-project'
        empty_project.mkdir()
        metadata = {'binary_sha256': sha(fixture / 'preview'), 'harness_sha256': sha(script),
                    'sandbox_helper_sha256': sha(output / helper.name),
                    'scope': 'Native top-level Trash context Put Back success, refresh and no-overwrite conflict'}
        save(fixture / 'launch.json', metadata)
        command = module.sandbox_command(fixture, ['/usr/bin/python3', '/fixture/finder_trash_ui.py', '--inside'],
            [(str(empty_project), str(PROJECT)), (str(PROJECT.parent.parent / 'icones'), str(PROJECT.parent.parent / 'icones'))])
        save(output / 'launch.json', {**metadata, 'command': command})
        with (output / 'sandbox.log').open('w') as log:
            try:
                completed = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, timeout=150)
                status = completed.returncode
            except subprocess.TimeoutExpired:
                status = 124
            finally:
                if (fixture / 'evidence').exists():
                    shutil.copytree(fixture / 'evidence', output, dirs_exist_ok=True)
        if not (output / 'results.json').exists():
            save(output / 'results.json', {**metadata, 'passed': False, 'sandbox_exit_code': status,
                                           'error': 'Isolation or process setup failed before native results; inspect sandbox.log'})
    print(json.dumps({'output': str(output), 'exit_code': status}, indent=2))
    return status


if __name__ == '__main__':
    raise SystemExit(main())
