#!/usr/bin/env python3
"""Exercise the native Finder on an owned Xvfb and private D-Bus.

Build first. Requires Xvfb, xdotool, dbus-run-session, Pillow and Tkinter. Every file
mutation targets a temporary fixture on the same filesystem as a private
XDG_DATA_HOME; GIO Trash is verified there, with no permanent-delete fallback.
The inherited HOME/display/system bus are never used for test actions. The
binary is copied and hashed before launch so concurrent builds cannot alter it.
"""
import argparse
from datetime import datetime, timezone
import hashlib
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
from urllib.parse import unquote

from PIL import Image, ImageChops, ImageDraw, ImageGrab, ImageStat

PROJECT = Path(__file__).resolve().parents[1]


def image_delta(left, right, region):
    with Image.open(left) as a, Image.open(right) as b:
        delta = ImageChops.difference(a.convert('RGB').crop(region), b.convert('RGB').crop(region))
        return sum(ImageStat.Stat(delta).mean) / 3


def file_hash(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def pixel_count(path, region, predicate):
    with Image.open(path) as image:
        return sum(predicate(pixel) for pixel in image.convert('RGB').crop(region).getdata())


def make_fixture(directory):
    fixture = directory / 'fixture'
    fixture.mkdir()
    for name in ('00-alpha', '01-beta', '02-many'):
        (fixture / name).mkdir()
    for index in range(64):
        (fixture / '02-many' / f'row-{index:03}.txt').write_text(f'Owned Finder scroll fixture {index}\n')
    source = fixture / 'document-source.txt'
    source.write_text('WacOS Finder isolated UI fixture\n' + ''.join(f'Line {i:03}: text preview content\n' for i in range(120)))
    (fixture / '.hidden-fixture.txt').write_text('Hidden fixture; no user data.\n')
    (fixture / '中文 文件.txt').write_text('独立测试目录。\n')
    picture = Image.new('RGB', (640, 420), '#f2f0e8')
    draw = ImageDraw.Draw(picture)
    colors = ('#d94848', '#2870c4', '#51a65d', '#e6af35')
    for y in range(0, 420, 35):
        for x in range(0, 640, 40):
            draw.rectangle((x, y, x + 39, y + 34), fill=colors[(x // 40 + y // 35) % 4])
    draw.ellipse((190, 80, 450, 340), fill='#fbf8ef', outline='#302c42', width=8)
    draw.text((290, 200), 'Finder', fill='#302c42')
    picture.save(fixture / 'image-preview.png')
    return fixture


def make_navigation_fixture(fixture):
    root = fixture / 'navigation'
    for name in ('alpha one', 'alpha two', '中文 空格', '.hidden-dir', 'visible',
                 'long list', 'rename views', '新建文件夹', '新建文件夹 2'):
        (root / name).mkdir(parents=True)
    (root / 'probe.txt').write_text('This selected file must survive clicks behind Go to Folder.\n')
    (root / '中文 空格/目标 文件.txt').write_text('Unicode and space path fixture.\n')
    (root / '.hidden-dir/marker.txt').write_text('Explicit hidden folder target.\n')
    (root / 'visible/marker.txt').write_text('Visible target.\n')
    (root / '新建文件夹/keep.txt').write_text('Existing base folder must not be replaced.\n')
    (root / '新建文件夹 2/keep.txt').write_text('Existing numbered folder must not be replaced.\n')
    for index in range(120):
        (root / 'long list' / f'item-{index:03}.txt').write_text(f'Offscreen target {index}.\n')
    (root / 'rename views/folder.with.dots').mkdir()
    (root / 'rename views/collision-target').mkdir()
    (root / 'rename views/collision-target/keep.txt').write_text('Rename collision must not overwrite this directory.\n')
    return root


def make_context_fixture(fixture):
    root = fixture / 'context-actions'
    for view in ('icons', 'list', 'columns', 'gallery'):
        directory = root / ('view-' + view)
        directory.mkdir(parents=True)
        (directory / 'source.txt').write_text(''.join(f'Context menu {view} preview line {n:03}.\n' for n in range(80)))
    for name in ('source', 'destination', 'move-destination', 'multi', 'multi-destination', 'undo', 'folder-actions/target', 'sort'):
        (root / name).mkdir(parents=True)
    (root / 'source/menu-source.txt').write_text('Actual context Copy/Cut/Paste file fixture.\n')
    (root / 'source/.hidden-context.txt').write_text('Hidden context-menu fixture.\n')
    for name in ('a.txt', 'b.txt', 'c.txt'):
        (root / 'multi' / name).write_text('Multi-selection context fixture ' + name + '\n')
    (root / 'sort/a-small.txt').write_text('x')
    (root / 'sort/z-large.txt').write_text('Large sort fixture.\n' * 500)
    (root / 'undo/original.txt').write_text('Rename undo must preserve this content.\n')
    (root / 'undo/trash-barrier.txt').write_text('An unsupported Trash undo blocks older rename history.\n')
    return root


def manifest(directory):
    return {
        str(path.relative_to(directory)): {'size': path.stat().st_size, 'sha256': file_hash(path)}
        for path in sorted(directory.rglob('*')) if path.is_file()
    }


def run_isolated(output, smoke=False, file_actions=False, visual_only=False, appearance='light', record=False, navigation=False, dock_return=False, direct_pointer=True, binary_source=None, context_actions=False, context_stage="all", lifecycle=False):
    if record and shutil.which('ffmpeg') is None:
        raise RuntimeError('--record requires ffmpeg')
    # Keep fixture, private data dir and real HOME on the same filesystem. GIO
    # then uses the private XDG Trash instead of a mount-local .Trash directory.
    with tempfile.TemporaryDirectory(prefix='.fixture-', dir=output) as temporary:
        directory = Path(temporary)
        assert directory.stat().st_dev == Path.home().stat().st_dev, 'Run artifacts on the HOME filesystem for isolated GIO Trash'
        # Unix sockets are checked in a short owned path; the fixture path may
        # exceed sockaddr_un length without affecting any file operation.
        with tempfile.TemporaryDirectory(prefix='wacos-finder-runtime-') as runtime_name:
            runtime = Path(runtime_name)
            runtime.chmod(0o700)
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
                probe.bind(str(runtime / 'socket-check'))
            binary = directory / 'wacos-linux-preview'
            shutil.copy2(binary_source or PROJECT / 'target/debug/wacos-linux-preview', binary)
            binary_sha256 = file_hash(binary)
            (output / 'binary-sha256.txt').write_text(binary_sha256 + '\n')
            fixture = make_fixture(directory)
            navigation_root = make_navigation_fixture(fixture) if navigation else None
            context_root = make_context_fixture(fixture) if context_actions else None
            (output / 'fixture-before.json').write_text(json.dumps(manifest(fixture), ensure_ascii=False, indent=2))
            config, data, cache = (directory / name for name in ('config', 'data', 'cache'))
            for path in (config, data, cache):
                path.mkdir()
            state_path = config / 'wacos-linux-preview/state.json'
            state_path.parent.mkdir()
            state_path.write_text(json.dumps({
                'dark': appearance == 'dark', 'magnify': False, 'reduce_motion': False,
                'pins': [], 'control_layout': [], 'future_owner': {'finder_fixture': True},
                'preferences': {'appearance_source': appearance},
            }))
            # If the UI enumerates standard user directories, point those at
            # owned folders, while deliberately preserving the real HOME value.
            (config / 'user-dirs.dirs').write_text(''.join(
                f'XDG_{name}_DIR="{fixture}"\n'
                for name in ('DESKTOP', 'DOWNLOAD', 'DOCUMENTS', 'PICTURES', 'MUSIC', 'VIDEOS', 'PUBLICSHARE', 'TEMPLATES')
            ))
            fake_bin = directory / 'bin'
            fake_bin.mkdir()
            for program in ('nmcli', 'bluetoothctl', 'pactl', 'brightnessctl', 'xdg-open'):
                stub = fake_bin / program
                stub.write_text('#!/bin/sh\nexit 2\n')
                stub.chmod(0o755)
            terminal_log = output / 'terminal-calls.jsonl'
            terminal_stub = fake_bin / 'deepin-terminal'
            terminal_stub.write_text('#!/usr/bin/python3\nimport json,os,sys\n'
                                    'with open(os.environ["WACOS_TEST_TERMINAL_LOG"],"a") as out:\n'
                                    ' out.write(json.dumps({"argv":sys.argv,"cwd":os.getcwd()})+"\\n")\n')
            terminal_stub.chmod(0o755)
            # GIO default launches bypass xdg-open. Register an owned handler
            # so an unintended activation cannot start a host file application.
            opener_log = output / 'opener-calls.jsonl'
            opener_stub = fake_bin / 'finder-open-stub'
            opener_stub.write_text('#!/usr/bin/python3\nimport json,os,sys\n'
                                  'with open(os.environ["WACOS_TEST_OPEN_LOG"],"a") as out:\n'
                                  ' out.write(json.dumps({"argv":sys.argv,"cwd":os.getcwd()})+"\\n")\n')
            opener_stub.chmod(0o755)
            applications = data / 'applications'
            applications.mkdir()
            mime_types = ('text/plain', 'image/png', 'image/jpeg', 'image/x-icon', 'application/octet-stream', 'inode/directory')
            (applications / 'owned-finder-opener.desktop').write_text(
                '[Desktop Entry]\nType=Application\nName=Owned Finder test opener\nNoDisplay=true\n'
                f'Exec="{opener_stub}" %U\nMimeType={";".join(mime_types)};\n')
            (config / 'mimeapps.list').write_text('[Default Applications]\n' + ''.join(
                kind + '=owned-finder-opener.desktop;\n' for kind in mime_types))
            reader, writer = os.pipe()
            app = None
            clipboard_owner = None
            recorder = recorder_log = recording = recording_started = None
            trace, events, checks = [], [], {}
            started = time.monotonic()
            capture_dir = output / 'captures'
            capture_dir.mkdir()
            with (output / 'xvfb.log').open('w') as server_log, (output / 'app.log').open('w') as app_log:
                server = subprocess.Popen(
                    ['Xvfb', '-displayfd', str(writer), '-screen', '0', '1280x800x24', '-nolisten', 'tcp'],
                    pass_fds=(writer,), stdout=server_log, stderr=server_log,
                )
                os.close(writer)
                try:
                    assert select.select([reader], [], [], 5)[0], 'Private Xvfb did not start'
                    number = os.read(reader, 64).decode().strip()
                    assert number.isdigit() and int(number) != 0, 'Test must use its own non-:0 display'
                    environment = dict(
                        os.environ, DISPLAY=f':{number}', XDG_SESSION_TYPE='x11',
                        XDG_CONFIG_HOME=str(config), XDG_DATA_HOME=str(data), XDG_CACHE_HOME=str(cache),
                        XDG_RUNTIME_DIR=str(runtime), GIO_USE_VFS='local', GIO_USE_VOLUME_MONITOR='unix',
                        LIBGL_ALWAYS_SOFTWARE='1', WINIT_X11_SCALE_FACTOR='1',
                        DBUS_SYSTEM_BUS_ADDRESS=f'unix:path={runtime / "no-system-bus"}',
                        PATH=str(fake_bin) + ':' + os.environ.get('PATH', ''),
                        WACOS_TEST_TERMINAL_LOG=str(terminal_log),
                        WACOS_TEST_OPEN_LOG=str(opener_log),
                        WACOS_TEST_NAV_DIR=str(navigation_root or fixture),
                    )
                    environment.pop('WAYLAND_DISPLAY', None)
                    environment.pop('XAUTHORITY', None)
                    app = subprocess.Popen(
                        [str(binary), '--finder', str(fixture), '--capture-dir', str(capture_dir), '--quit-after-ms',
                         '360000' if context_actions and context_stage == 'all' else '240000'],
                        env=environment, stdout=app_log, stderr=app_log,
                    )

                    def event(kind, **details):
                        events.append({'event': kind, 'seconds': round(time.monotonic() - started, 4),
                                       'time_utc': datetime.now(timezone.utc).isoformat(timespec='milliseconds'),
                                       'video_seconds': round(time.monotonic() - recording_started, 4) if recording_started is not None and recorder is not None else None, **details})
                        (output / 'events.json').write_text(json.dumps(events, ensure_ascii=False, indent=2))

                    def xdo(*args):
                        return subprocess.check_output(['xdotool', *map(str, args)], env=environment,
                                                       text=True, stderr=subprocess.DEVNULL, timeout=5).strip()

                    def windows():
                        try:
                            ids = xdo('search', '--onlyvisible', '--pid', app.pid).splitlines()
                            return {wid: xdo('getwindowname', wid) for wid in ids}
                        except subprocess.CalledProcessError:
                            return {}

                    def finder_windows():
                        return {wid: name for wid, name in windows().items() if 'Finder' in name}

                    def wait_for(predicate, message, timeout=10):
                        deadline = time.monotonic() + timeout
                        while time.monotonic() < deadline:
                            if app.poll() is not None:
                                raise AssertionError('Preview exited: ' + (output / 'app.log').read_text()[-3500:])
                            if predicate():
                                return
                            time.sleep(.08)
                        raise AssertionError(message)

                    wait_for(lambda: len(windows()) >= 2 and len(finder_windows()) == 1, 'Native Finder and root did not map')
                    child = next(iter(finder_windows()))
                    root = next(wid for wid in windows() if wid != child)

                    def focus(wid):
                        xdo('windowraise', wid)
                        xdo('windowfocus', '--sync', wid)
                        time.sleep(.12)

                    def key(name, wid=None):
                        wid = child if wid is None else wid
                        focus(wid)
                        event('key', window=wid, key=name)
                        xdo('key', '--clearmodifiers', name)
                        time.sleep(.1)

                    def click(x, y, wid=None):
                        wid = child if wid is None else wid
                        focus(wid)
                        if wid == root and not direct_pointer:
                            # winit's X11 Enter updates egui's position without
                            # its shared cursor cache; a warp to the previous
                            # target can then be deduplicated. Two positions
                            # model continuous movement and refresh both.
                            xdo('mousemove', '--window', wid, x - 1, y - 1)
                            time.sleep(.1)
                            event('root_pointer_motion', window=wid, x=x - 1, y=y - 1,
                                  actual=xdo('getmouselocation', '--shell'))
                        xdo('mousemove', '--window', wid, x, y)
                        time.sleep(.05)
                        if wid == root:
                            event('root_pointer_motion', window=wid, x=x, y=y,
                                  actual=xdo('getmouselocation', '--shell'),
                                  mode='direct-single' if direct_pointer else 'continuous-two-position')
                        event('click', window=wid, x=x, y=y)
                        if wid == root:
                            xdo('mousedown', '1')
                            time.sleep(.15)
                            xdo('mouseup', '1')
                        else:
                            xdo('click', '1')
                        time.sleep(.1)

                    def type_text(text):
                        nonlocal clipboard_owner
                        event('type', text=text)
                        if text.isascii():
                            xdo('type', '--clearmodifiers', '--delay', '2', text)
                            return
                        # XTEST's temporary keymap does not reliably deliver
                        # CJK through winit. Own UTF-8 CLIPBOARD on this private
                        # X server and exercise the application's real Paste.
                        if clipboard_owner is not None:
                            clipboard_owner.terminate()
                            clipboard_owner.wait(timeout=3)
                        clipboard_owner = subprocess.Popen(
                            [sys.executable, '-c',
                             'import json,sys,tkinter; root=tkinter.Tk(); root.withdraw(); '
                             'root.clipboard_clear(); root.clipboard_append(json.loads(sys.stdin.readline())); '
                             'root.update(); print("ready",flush=True); root.mainloop()'],
                            env=environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=app_log, text=True,
                        )
                        clipboard_owner.stdin.write(json.dumps(text) + '\n')
                        clipboard_owner.stdin.flush()
                        assert select.select([clipboard_owner.stdout], [], [], 3)[0], 'Private UTF-8 clipboard owner did not start'
                        assert clipboard_owner.stdout.readline().strip() == 'ready'
                        event('unicode_clipboard_paste', text=text)
                        xdo('key', '--clearmodifiers', 'ctrl+v')
                        time.sleep(.2)

                    def capture(name, wid=None):
                        wid = child if wid is None else wid
                        before = set(capture_dir.glob('*.png'))
                        key('F12', wid)
                        deadline = time.monotonic() + 10
                        while time.monotonic() < deadline:
                            new = sorted(set(capture_dir.glob('*.png')) - before)
                            for image in new:
                                try:
                                    with Image.open(image) as candidate:
                                        candidate.verify()
                                except (FileNotFoundError, OSError, SyntaxError):
                                    continue
                                trace.append({'name': name, 'file': str(image.relative_to(output)),
                                              'seconds': round(time.monotonic() - started, 4), 'window': wid})
                                (output / 'trace.json').write_text(json.dumps(trace, ensure_ascii=False, indent=2))
                                return image
                            time.sleep(.05)
                        raise AssertionError('Native capture did not complete: ' + name)

                    def goto(path):
                        assert path.is_relative_to(fixture), 'Navigation outside owned fixture is forbidden'
                        key('ctrl+l')
                        key('ctrl+a')
                        type_text(str(path))
                        key('Return')
                        time.sleep(.7)
                        # Title is an independent observable when the frame
                        # advertises its current folder. No parser/test hook.
                        if ' — ' in xdo('getwindowname', child):
                            wait_for(lambda: path.name in xdo('getwindowname', child), 'Go to Folder title did not update')

                    def capture_when(name, predicate):
                        deadline = time.monotonic() + 10
                        while time.monotonic() < deadline:
                            frame = capture(name)
                            if predicate(frame):
                                trace[-1]['visual_state_verified'] = True
                                (output / 'trace.json').write_text(json.dumps(trace, ensure_ascii=False, indent=2))
                                return frame
                            trace[-1]['name'] += '-awaiting-content'
                            time.sleep(.3)
                        raise AssertionError('Preview content did not become visible: ' + name)

                    def menu_paste(name):
                        # Located from the actual F12 popup image at 1060x680:
                        # ellipsis center=(983,26), Paste row center=(930,196).
                        # Keep the popup capture as evidence of the clicked row.
                        click(width - 77, 26)
                        time.sleep(.25)
                        capture(name + '-menu-open')
                        click(width - 130, 196)

                    def select_name(prefix):
                        # Click blank space to focus content, then let the
                        # original 900 ms typeahead sequence expire.
                        click(990, 580)
                        time.sleep(1)
                        type_text(prefix)
                        time.sleep(.2)

                    def lifecycle_scenario():
                        # Raw screen reads send no F12/input/repaint request. This
                        # catches async updates accidentally depending on root UI.
                        location = fixture / 'independent-windows'
                        location.mkdir()
                        (location / 'base.txt').write_text('Owned lifecycle baseline.\n')
                        goto(location)
                        key('ctrl+2')
                        key('ctrl+n')
                        wait_for(lambda: len(finder_windows()) == 2, 'Second independent Finder did not map')
                        second = next(wid for wid in finder_windows() if wid != child)
                        key('ctrl+2', second)
                        for wid, x in [(child, 0), (second, 640)]:
                            xdo('windowsize', wid, 640, 600)
                            xdo('windowmove', wid, x, 160)
                        time.sleep(.5)
                        capture('lifecycle-first-native', child)
                        capture('lifecycle-second-native', second)
                        # Keep root menubar visible without raising it over the
                        # two children. No pointer/key input follows these reads.
                        xdo('mousemove', 1270, 790)
                        time.sleep(.25)
                        regions = [(225, 250, 630, 400), (865, 250, 1270, 400)]
                        def screen(name):
                            image = ImageGrab.grab(xdisplay=environment['DISPLAY']).convert('RGB')
                            image.save(output / (name + '.png'))
                            return image
                        def delta_images(a, b, region):
                            return sum(ImageStat.Stat(ImageChops.difference(a.crop(region), b.crop(region))).mean) / 3
                        def wait_screen(name, predicate, timeout=3):
                            start = time.monotonic()
                            while time.monotonic() - start < timeout:
                                current = ImageGrab.grab(xdisplay=environment['DISPLAY']).convert('RGB')
                                if predicate(current):
                                    current.save(output / (name + '.png'))
                                    event('passive_frame_changed', name=name, elapsed=round(time.monotonic() - start, 4))
                                    return current
                                time.sleep(.04)
                            current.save(output / (name + '-failed.png'))
                            raise AssertionError('No passive native update: ' + name)
                        before = screen('lifecycle-before-external-create')
                        marker = location / 'wake-marker.txt'
                        marker.write_text('External change must wake both native views.\n')
                        event('external_fixture_create_without_input', path=str(marker))
                        wait_screen('lifecycle-both-watchers', lambda image:
                            all(delta_images(before, image, r) > .12 for r in regions))
                        checks['two_native_watchers_repaint_without_input'] = True
                        # Display menu coordinates follow the actual root popup;
                        # capture the owned screen so failure remains inspectable.
                        xdo('windowfocus', '--sync', root)
                        xdo('mousemove', '--window', root, 234, 15)
                        xdo('click', '1')
                        time.sleep(.25)
                        screen('lifecycle-appearance-menu')
                        xdo('mousemove', '--window', root, 260, 118)
                        xdo('click', '1')
                        event('root_appearance_menu_action', window=root, x=260, y=118)
                        expected_dark = appearance != 'dark'
                        wait_for(lambda: json.loads(state_path.read_text()).get('dark') == expected_dark,
                                 'Root appearance action did not persist')
                        bodies = [(350, 410, 610, 640), (990, 410, 1250, 640)]
                        def matches_appearance(image):
                            means = [sum(ImageStat.Stat(image.crop(r)).mean) / 3 for r in bodies]
                            return all(v < 100 if expected_dark else v > 180 for v in means)
                        # A fresh appearance recompiles/materializes each window's
                        # full-resolution frost. This is readiness, not a motion
                        # gate; elapsed time remains recorded for optimization.
                        wait_screen('lifecycle-both-appearance-updated', matches_appearance, timeout=10)
                        checks['root_appearance_wakes_both_native_views'] = True
                        click(26, 26, child)
                        wait_for(lambda: len(finder_windows()) == 1 and second in finder_windows(),
                                 'Closing first Finder affected the other native window')
                        before_remove = screen('lifecycle-before-external-remove')
                        marker.unlink()
                        event('external_fixture_remove_without_input', path=str(marker))
                        wait_screen('lifecycle-surviving-watcher', lambda image:
                            delta_images(before_remove, image, regions[1]) > .12)
                        checks['surviving_native_window_keeps_watcher'] = True
                        key('ctrl+w', second)
                        wait_for(lambda: not finder_windows() and root in windows() and app.poll() is None,
                                 'Closing the last Finder closed or stalled the desktop')
                        capture('lifecycle-root-after-last-close', root)
                        checks['deferred_native_close_keeps_root_alive'] = True
                        (output / 'lifecycle-evidence.json').write_text(json.dumps({
                            'windows': [child, second], 'root': root,
                            'watcher_regions': regions, 'theme_regions': bodies,
                            'passive_capture': 'ImageGrab of owned Xvfb; no F12 or input while awaiting update',
                            'expected_dark_after_root_action': expected_dark,
                            'remaining_files': sorted(path.name for path in location.iterdir()),
                        }, indent=2))
                        print('PASS: independent native window lifecycle, watchers and appearance', flush=True)

                    def dock_return_scenario():
                        # XDG_DOWNLOAD_DIR is the owned fixture. Click the
                        # actual root Dock Downloads icon (located from its
                        # native F12 image), never a system file manager.
                        click(990, 580)  # Establish body keyboard focus before opening a modal.
                        goto(fixture / '00-alpha')
                        key('ctrl+l')
                        type_text(str(fixture / '00-alpha/invalid-pending-location'))
                        capture('dock-return-pending-go-to')
                        capture('dock-downloads-before-go-to-return', root)
                        click(677, 766, root)
                        event('dock_navigation_expected', stage='go-to-return', expected='fixture — Finder',
                              actual=xdo('getwindowname', child), pointer=xdo('getmouselocation', '--shell'))
                        wait_for(lambda: xdo('getwindowname', child).startswith('fixture — '), 'Dock Downloads did not navigate the existing Finder')
                        assert len(finder_windows()) == 1
                        time.sleep(.5)
                        capture('dock-return-cleared-go-to')
                        # No content click/Escape that could hide a stale
                        # modal: typeahead + F2 must work immediately.
                        type_text('image-preview')
                        key('F2')
                        key('ctrl+a')
                        type_text('image-root-return.png')
                        key('Return')
                        wait_for(lambda: (fixture / 'image-root-return.png').is_file(), 'Dock return retained Go to Folder or stale text focus')
                        checks['root_dock_downloads_clears_go_to_and_focus'] = True
                        probe = fixture / '00-alpha/inline-original.txt'
                        probe.write_text('Owned Dock return rename probe.\n')
                        original_hash = file_hash(probe)
                        goto(fixture / '00-alpha')
                        select_name('inline-original')
                        key('F2')
                        key('ctrl+a')
                        type_text('discarded-inline.txt')
                        capture('dock-return-pending-inline')
                        assert probe.is_file(), 'Rename committed before leaving the child'
                        capture('dock-downloads-before-inline-return', root)
                        event('inline_probe_after_root_focus', exists=probe.exists())
                        assert probe.is_file(), 'Focusing root committed the pending inline rename'
                        click(677, 766, root)
                        event('dock_navigation_expected', stage='inline-return', expected='fixture — Finder',
                              actual=xdo('getwindowname', child), pointer=xdo('getmouselocation', '--shell'))
                        wait_for(lambda: xdo('getwindowname', child).startswith('fixture — '), 'Second Dock Downloads did not reuse the Finder')
                        time.sleep(.4)
                        event('inline_probe_after_dock_click', exists=probe.exists())
                        capture('dock-return-inline-before-enter')
                        assert probe.is_file(), 'Dock click committed a stale inline rename before Return'
                        key('Return')
                        time.sleep(.5)
                        capture('dock-return-cleared-inline')
                        assert probe.is_file() and file_hash(probe) == original_hash
                        assert not (fixture / '00-alpha/discarded-inline.txt').exists(), 'Dock return committed a stale inline rename'
                        assert len(finder_windows()) == 1
                        checks['root_dock_downloads_clears_go_to_inline_and_focus'] = True

                    def context_scenario():
                        directory = context_root
                        assert directory is not None
                        menus = {
                            'file': ['open', 'open-with', None, 'trash', None, 'info', 'rename', 'compress', 'duplicate', 'alias', 'preview', None, 'copy', 'copy-path', 'share', None, 'dots', 'tags', None, 'quick-actions'],
                            'multi': ['open', 'open-with', None, 'trash', None, 'info', 'compress', 'duplicate', 'alias', None, 'copy', 'copy-path', 'share', None, 'dots', 'tags', None, 'quick-actions'],
                            'folder': ['open', 'new-tab', 'personalize', 'add-dock', None, 'trash', None, 'info', 'rename', 'compress', 'duplicate', 'alias', 'preview', None, 'copy', 'copy-path', 'share', None, 'dots', 'tags', None, 'quick-actions'],
                            'blank': ['new-folder', 'new-file', None, 'info', 'copy-path', None, 'paste', None, 'sort', 'view-options', 'hidden', 'terminal', None, 'quick-actions'],
                        }
                        latest_popup = [None]

                        def row_height(row):
                            return 11 if row is None else (22 if row == 'dots' else 24)

                        def menu_right_edge(frame, left, top, popup_height):
                            # Source widths are measured with the application's
                            # actual proportional font, never fixed at 274. Find
                            # the long vertical card edge in the permitted
                            # 190..380 DIP interval. A missing menu has no
                            # persistent edge and must fail before a row click.
                            with Image.open(frame) as bitmap:
                                bitmap = bitmap.convert('RGB')
                                ys = list(range(int(top + 16), int(top + popup_height - 16), 9))
                                candidates = []
                                for extent in range(189, 382):
                                    right = int(left + extent)
                                    if right + 3 >= bitmap.width:
                                        continue
                                    differences = [sum(abs(a - b) for a, b in zip(
                                        bitmap.getpixel((right - 2, y)), bitmap.getpixel((right + 2, y)))) / 3 for y in ys]
                                    score = statistics.median(differences)
                                    candidates.append((score, extent))
                                score, extent = max(candidates)
                                event('context_measured_width', width=extent, edge_median=score,
                                      strongest=sorted(candidates, reverse=True)[:6])
                                assert score > 2, ('Context card has no persistent right edge', frame.name, score)
                                # Raster antialiasing may put the strongest edge
                                # one physical pixel beyond the logical bounds.
                                assert 189 <= extent <= 381
                                return left + extent

                        def popup(x, y, shape, label):
                            focus(child)
                            xdo('mousemove', '--window', child, x, y)
                            time.sleep(.08)
                            event('context_click', window=child, x=x, y=y, shape=shape)
                            xdo('click', '3')
                            time.sleep(.25)
                            frame = capture(label + '-menu')
                            latest_popup[0] = frame
                            # Original Tahoe metrics: pad5, row24, sep11, dots22.
                            # All scenario roots are safely left of right-380;
                            # Gallery flips above its bottom-edge anchor.
                            popup_height = 10 + sum(row_height(row) for row in menus[shape])
                            top = y + 1 if y + 1 + popup_height <= height else y - popup_height
                            left = x + 1
                            assert left + 380 <= width, 'Scenario must permit the full dynamic root width'
                            right = menu_right_edge(frame, left, top, popup_height)
                            event('context_geometry', shape=shape, anchor=[x, y],
                                  rect=[left, top, right, top + popup_height], capture=frame.name)
                            body = (int(left + 10), int(top + 8), int(right - 10), int(top + popup_height - 8))
                            ink = pixel_count(frame, body, lambda p: min(p) > 110 if appearance == 'dark' else max(p) < 225)
                            assert ink > 100, ('Context popup text missing', shape, frame.name, ink)
                            return left, top, shape, right

                        def open_sort(menu, label):
                            left, top, _shape, right = menu
                            offset = sum(row_height(item) for item in menus['blank'][:menus['blank'].index('sort')])
                            sort_y = top + 17 + offset
                            xdo('mousemove', '--window', child, left + 70, sort_y)
                            time.sleep(.3)  # source hover opening threshold is 140ms
                            frame = capture(label)
                            # All five short Sort labels measure below the
                            # source minimum190; its checked-column starts26.
                            sub_left = right - 3 if right - 3 + 190 <= width else left - 190 + 3
                            sub_top = min(sort_y - 17, height - 130)
                            region = (int(sub_left + 8), int(sub_top + 8), int(sub_left + 178), int(sub_top + 122))
                            delta = image_delta(latest_popup[0], frame, region)
                            assert delta > 1, ('Sort submenu did not render', region, delta)
                            event('context_submenu_geometry', rect=[sub_left, sub_top, sub_left + 190, sub_top + 130],
                                  parent_row_center=sort_y, changed_region_mean=delta)
                            return sub_left, sub_top

                        def choose(menu, action):
                            left, top, shape, _right = menu
                            rows = menus[shape]
                            index = rows.index(action)
                            offset = sum(row_height(row) for row in rows[:index])
                            event('context_action_click', action=action, shape=shape)
                            click(left + 70, top + 5 + row_height(action) / 2 + offset)
                            time.sleep(.25)

                        def rename_selected(name):
                            key('F2')
                            key('ctrl+a')
                            type_text(name)
                            key('Return')
                            time.sleep(.35)

                        def blue_in_row(frame, menu, action):
                            left, top, shape, right = menu
                            index = menus[shape].index(action)
                            y = top + 5 + sum(row_height(row) for row in menus[shape][:index])
                            return pixel_count(frame, (int(left + 7), int(y + 3), int(right - 7), int(y + 21)),
                                               lambda p: p[2] > 150 and p[0] < 55 and p[1] < 145)

                        def menu_input_scenario():
                            goto(directory / 'view-icons')
                            key('ctrl+1')
                            baseline = capture('menu-input-unselected-baseline')
                            menu = popup(600, 200, 'blank', 'menu-input-keyboard')
                            key('Up')
                            frame = capture('menu-keyboard-wrap-to-terminal')
                            assert blue_in_row(frame, menu, 'terminal') > 300, 'Up did not wrap past disabled Quick Actions'
                            key('Down')
                            assert blue_in_row(capture('menu-keyboard-wrap-to-new-folder'), menu, 'new-folder') > 300
                            key('Up')
                            key('Up')
                            key('Up')
                            parent_sort = capture('menu-keyboard-sort-parent')
                            assert blue_in_row(parent_sort, menu, 'sort') > 300, 'Keyboard failed to skip disabled View Options'
                            key('Right')
                            sub_frame = capture('menu-keyboard-sort-child')
                            sort_offset = sum(row_height(row) for row in menus['blank'][:menus['blank'].index('sort')])
                            sort_top = menu[1] + sort_offset
                            sub_left = menu[3] - 3 if menu[3] - 3 + 190 <= width else menu[0] - 190 + 3
                            child_region = (int(sub_left + 8), int(sort_top + 8), int(sub_left + 178), int(sort_top + 122))
                            assert image_delta(parent_sort, sub_frame, child_region) > 1
                            for _ in range(4):
                                key('Down')
                            wrapped = capture('menu-keyboard-child-skips-disabled-created')
                            assert pixel_count(wrapped, (int(sub_left + 7), int(sort_top + 8), int(sub_left + 183), int(sort_top + 26)),
                                               lambda p: p[2] > 150 and p[0] < 55 and p[1] < 145) > 300
                            key('Escape')
                            time.sleep(.2)
                            parent_back = capture('menu-escape-child-keeps-parent')
                            assert blue_in_row(parent_back, menu, 'sort') > 300
                            assert image_delta(parent_back, parent_sort, child_region) < .3, 'Escape did not remove only the child'
                            key('ctrl+l')  # source modal consumes unrelated shortcuts
                            key('Escape')
                            time.sleep(.3)
                            closed = capture('menu-escape-root-no-go-to')
                            assert image_delta(baseline, closed, (350, 8, 760, 190)) < .3, 'Menu leaked Ctrl+L into Go to Folder'
                            checks['menu_keyboard_wrap_disabled_skip_submenu_escape_and_shortcut_capture'] = True

                            menu = popup(600, 200, 'blank', 'menu-input-outside')
                            click(287, 108)
                            time.sleep(.3)
                            outside = capture('menu-outside-click-consumed')
                            footer = (230, height - 26, width - 100, height - 5)
                            assert image_delta(baseline, outside, footer) < .3, 'Outside dismissal selected the underlying file'
                            key('F2')
                            after_f2 = capture('menu-outside-no-hidden-rename')
                            assert image_delta(outside, after_f2, (230, 70, 380, 180)) < .3, 'Outside click leaked into a file selection/editor'
                            key('Escape')
                            popup(287, 108, 'file', 'menu-retarget-from-item')
                            reopened = popup(600, 200, 'blank', 'menu-retarget-to-blank')
                            assert reopened[0:3] == (601, 201, 'blank')
                            key('Escape')
                            time.sleep(.3)
                            checks['menu_outside_primary_consumed_and_secondary_retargets'] = True

                            # Optional short source-animation evidence on only
                            # this owned child; no inherited display capture.
                            menu = popup(287, 108, 'file', 'menu-blink-copy')
                            movie = None
                            movie_log = None
                            movie_started = None
                            try:
                                index = menus['file'].index('copy')
                                copy_y = menu[1] + 17 + sum(row_height(row) for row in menus['file'][:index])
                                xdo('mousemove', '--window', child, menu[0] + 70, copy_y)
                                hovered = capture_when('menu-copy-hover-before-recording', lambda frame:
                                    blue_in_row(frame, menu, 'copy') > 300)
                                event('menu_movie_precondition', hover_capture=hovered.name,
                                      note='Actual highlighted row must be visible before recording the blink')
                                if shutil.which('ffmpeg') and shutil.which('ffprobe'):
                                    geometry = dict(line.split('=', 1) for line in xdo('getwindowgeometry', '--shell', child).splitlines() if '=' in line)
                                    movie_log = (output / 'menu-motion-ffmpeg.log').open('w')
                                    command = ['ffmpeg', '-hide_banner', '-loglevel', 'error', '-y', '-f', 'x11grab', '-framerate', '60',
                                               '-video_size', f'{width}x{height}', '-i', environment['DISPLAY'] + '+' + geometry['X'] + ',' + geometry['Y'],
                                               '-an', '-c:v', 'libx264', '-preset', 'ultrafast', '-crf', '18', '-pix_fmt', 'yuv420p', str(output / 'menu-motion.mp4')]
                                    movie = subprocess.Popen(command, env=environment, stdin=subprocess.PIPE, stdout=movie_log, stderr=movie_log)
                                    movie_started = time.monotonic()
                                    event('menu_movie_started', command=command, region=[int(geometry['X']), int(geometry['Y']), width, height])
                                    time.sleep(.3)
                                time.sleep(.25)
                                event('menu_movie_choose_copy', elapsed=time.monotonic() - movie_started if movie_started else None)
                                xdo('click', '1')
                                time.sleep(.8)
                                capture('menu-copy-blink-fade-complete')
                            finally:
                                try:
                                    if movie is not None:
                                        try:
                                            movie.communicate(input=b'q\n', timeout=8)
                                        except subprocess.TimeoutExpired:
                                            movie.kill()
                                            movie.wait(timeout=3)
                                            raise AssertionError('Owned menu recorder did not stop')
                                        assert movie.returncode == 0, 'Owned menu animation recording failed'
                                        subprocess.run(['ffmpeg', '-v', 'error', '-i', str(output / 'menu-motion.mp4'), '-f', 'null', '-'], check=True, timeout=10)
                                        probe = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-show_streams', '-show_format', '-of', 'json', str(output / 'menu-motion.mp4')], text=True, timeout=10))
                                        (output / 'menu-motion.json').write_text(json.dumps({
                                            'binary_sha256': binary_sha256, 'display': environment['DISPLAY'],
                                            'window': child, 'app_pid': app.pid, 'command': command,
                                            'region': [int(geometry['X']), int(geometry['Y']), width, height],
                                            'decode_verified': True, 'ffprobe': probe,
                                        }, indent=2))
                                        event('menu_movie_complete', decode_verified=True)
                                finally:
                                    if movie_log is not None:
                                        movie_log.close()
                            goto(directory / 'destination')
                            key('ctrl+l')
                            key('ctrl+v')
                            key('Return')
                            wait_for(lambda: xdo('getwindowname', child).startswith('view-icons — '), 'Menu Copy did not publish the real file URI or release keyboard input')
                            time.sleep(.4)
                            capture('menu-fade-releases-input-file-selected')
                            key('F2')
                            editor = capture('menu-action-copied-file-and-released-editor')
                            assert image_delta(baseline, editor, (235, 70, 390, 190)) > .1, 'Copy/input release did not expose the actual selected file'
                            key('Escape')
                            checks['menu_copy_action_and_subsequent_input'] = True

                        source_hash = file_hash(directory / 'source/menu-source.txt')
                        original_hash = file_hash(directory / 'undo/original.txt')
                        if context_stage in ('all', 'input'):
                            menu_input_scenario()
                        if context_stage in ('all', 'actions'):
                            # Start with an empty undo history. Source pops an undo
                            # record when submitted, even if its rename later fails.
                            undo_dir = directory / 'undo'
                            original = undo_dir / 'original.txt'
                            original_hash = file_hash(original)
                            goto(undo_dir)
                            key('ctrl+1')
                            select_name('original')
                            rename_selected('renamed.txt')
                            wait_for(lambda: (undo_dir / 'renamed.txt').exists(), 'Undo setup rename failed')
                            capture('undo-rename-complete')
                            key('ctrl+z')
                            wait_for(original.exists, 'Ctrl+Z did not restore the previous name')
                            assert file_hash(original) == original_hash
                            capture('undo-restores-name')
                            select_name('original')
                            rename_selected('collision-now.txt')
                            wait_for(lambda: (undo_dir / 'collision-now.txt').exists(), 'Collision setup rename failed')
                            original.write_text('Owned collision blocker, must never be replaced.\n')
                            blocker_hash = file_hash(original)
                            time.sleep(.4)
                            before_collision = capture('undo-before-collision')
                            key('ctrl+z')
                            time.sleep(.6)
                            after_collision = capture('undo-collision-visible')
                            assert file_hash(original) == blocker_hash
                            assert file_hash(undo_dir / 'collision-now.txt') == original_hash
                            assert image_delta(before_collision, after_collision, (220, height - 27, width - 20, height - 2)) > .05
                            original.unlink()
                            time.sleep(.3)
                            key('ctrl+z')
                            time.sleep(.5)
                            assert not original.exists() and (undo_dir / 'collision-now.txt').exists(), 'Failed undo was incorrectly retained for retry'
                            checks['rename_undo_no_overwrite_and_failed_record_consumed'] = True

                            select_name('collision-now')
                            rename_selected('barrier-base.txt')
                            wait_for(lambda: (undo_dir / 'barrier-base.txt').exists(), 'Trash barrier setup rename failed')
                            select_name('trash-barrier')
                            choose(popup(389, 108, 'file', 'context-trash'), 'trash')
                            wait_for(lambda: not (undo_dir / 'trash-barrier.txt').exists(), 'Context Trash did not reach the filesystem')
                            wait_for(lambda: (data / 'Trash/files').exists(), 'Trash did not use the private data directory')
                            key('ctrl+z')
                            time.sleep(.5)
                            capture('undo-trash-barrier')
                            assert (undo_dir / 'barrier-base.txt').exists() and not (undo_dir / 'collision-now.txt').exists(), 'Unsupported Trash undo skipped to an older rename'
                            assert not (undo_dir / 'trash-barrier.txt').exists()
                            checks['context_trash_and_unsupported_restore_barrier'] = True

                            positions = [('icons', 287, 108), ('list', 300, 98), ('columns', 300, 68), ('gallery', 275, 596)]
                            for index, (view, x, y) in enumerate(positions, 1):
                                view_dir = directory / ('view-' + view)
                                goto(view_dir)
                                key(f'ctrl+{index}')
                                time.sleep(.3)
                                choose(popup(x, y, 'file', 'context-' + view), 'rename')
                                key('ctrl+a')
                                type_text('via-menu-' + view + '.txt')
                                capture('context-inline-' + view)
                                key('Return')
                                wait_for(lambda: (view_dir / ('via-menu-' + view + '.txt')).exists(), 'Context Rename did not work in ' + view)
                            checks['four_views_actual_context_rename'] = True

                            goto(directory / 'view-icons')
                            key('ctrl+1')
                            choose(popup(287, 108, 'file', 'context-preview'), 'preview')
                            capture_when('context-quick-look-loaded', lambda frame:
                                pixel_count(frame, (180, 145, 710, 450), lambda p:
                                    min(p) > 180 if appearance == 'dark' else max(p) < 120) > 1200)
                            key('Escape')
                            time.sleep(.3)
                            checks['context_quick_look_actual_text'] = True

                            goto(directory / 'source')
                            source = directory / 'source/menu-source.txt'
                            source_hash = file_hash(source)
                            opened = popup(287, 108, 'file', 'context-unavailable-info')
                            before_disabled = manifest(directory / 'source')
                            choose(opened, 'info')
                            capture('context-unavailable-item-no-action')
                            assert manifest(directory / 'source') == before_disabled
                            # The disabled item must leave the popup open. Copy is
                            # clicked in that same popup, with no reopening fallback.
                            choose(opened, 'copy')
                            goto(directory / 'destination')
                            choose(popup(600, 200, 'blank', 'context-paste'), 'paste')
                            copied = directory / 'destination/menu-source.txt'
                            wait_for(copied.exists, 'Actual context Copy/blank Paste did not create the file')
                            assert file_hash(copied) == source_hash and source.exists()
                            copy_mtime = copied.stat().st_mtime_ns
                            choose(popup(600, 200, 'blank', 'context-paste-collision'), 'paste')
                            time.sleep(.5)
                            capture('context-paste-collision-preserves-file')
                            assert copied.stat().st_mtime_ns == copy_mtime and file_hash(copied) == source_hash
                            select_name('menu-source')
                            key('ctrl+x')
                            goto(directory / 'move-destination')
                            choose(popup(600, 200, 'blank', 'context-paste-cut'), 'paste')
                            moved = directory / 'move-destination/menu-source.txt'
                            wait_for(lambda: moved.exists() and not copied.exists(), 'Ctrl+X/context Paste did not move the file')
                            assert file_hash(moved) == source_hash and source.exists()
                            checks['context_disabled_copy_paste_collision_and_cut_move'] = True

                        elif context_stage == 'selection':
                            goto(directory / 'destination')
                            choose(popup(600, 200, 'blank', 'context-selection-setup'), 'copy-path')

                        if context_stage in ('all', 'selection'):
                            goto(directory / 'multi')
                            click(287, 108)
                            event('modifier_click', modifier='ctrl', x=389, y=108)
                            xdo('keydown', 'ctrl')
                            xdo('mousemove', '--window', child, 389, 108)
                            xdo('click', '1')
                            xdo('keyup', 'ctrl')
                            time.sleep(.2)
                            assert not opener_log.exists(), 'Ctrl-click multi-selection incorrectly launched a file'
                            choose(popup(287, 108, 'multi', 'context-preserve-two-selected'), 'copy')
                            goto(directory / 'multi-destination')
                            choose(popup(600, 200, 'blank', 'context-paste-two-selected'), 'paste')
                            wait_for(lambda: len(list((directory / 'multi-destination').iterdir())) == 2, 'Right-click on selected file lost multi-selection')
                            assert sorted(p.name for p in (directory / 'multi-destination').iterdir()) == ['a.txt', 'b.txt']
                            goto(directory / 'multi')
                            click(287, 108)
                            event('rapid_different_item_click', x=389, y=108)
                            xdo('mousemove', '--window', child, 389, 108)
                            xdo('click', '1')
                            time.sleep(.2)
                            assert not opener_log.exists(), 'Fast clicks on different items incorrectly launched a file'
                            choose(popup(491, 108, 'file', 'context-replace-with-unselected'), 'copy')
                            goto(directory / 'destination')
                            choose(popup(600, 200, 'blank', 'context-paste-replaced-selection'), 'paste')
                            wait_for(lambda: (directory / 'destination/c.txt').exists(), 'Right-click did not replace selection with the clicked file')
                            assert not (directory / 'destination/a.txt').exists() and not (directory / 'destination/b.txt').exists()
                            choose(popup(600, 200, 'blank', 'context-new-folder'), 'new-folder')
                            wait_for(lambda: (directory / 'destination/新建文件夹').is_dir(), 'Blank context New Folder did not create before editing')
                            time.sleep(.5)
                            type_text('context-created')
                            key('Return')
                            wait_for(lambda: (directory / 'destination/context-created').is_dir(), 'Context New Folder inline rename failed')
                            checks['context_selection_preservation_replacement_and_blank_create'] = True

                            goto(directory / 'folder-actions')
                            choose(popup(287, 108, 'folder', 'context-open-directory'), 'open')
                            wait_for(lambda: xdo('getwindowname', child).startswith('target — '), 'Context Open did not navigate the fixture directory')
                            goto(directory / 'folder-actions')
                            choose(popup(287, 108, 'folder', 'context-open-new-tab'), 'new-tab')
                            wait_for(lambda: xdo('getwindowname', child).startswith('target — '), 'Context New Tab did not open the directory')
                            capture('context-directory-new-tab')
                            key('ctrl+w')
                            wait_for(lambda: xdo('getwindowname', child).startswith('folder-actions — '), 'Context New Tab did not retain the original tab')
                            time.sleep(.6)
                            event('same_item_double_click', x=287, y=108, delay_ms=80)
                            xdo('mousemove', '--window', child, 287, 108)
                            xdo('click', '--repeat', '2', '--delay', '80', '1')
                            wait_for(lambda: xdo('getwindowname', child).startswith('target — '), 'Legitimate double-click on one directory no longer opens it')
                            capture('same-item-double-click-opens-directory')
                            checks['context_directory_open_and_new_tab'] = True
                            checks['rapid_distinct_item_clicks_do_not_launch_and_same_item_double_click_opens'] = True
                        if context_stage in ('all', 'extras'):
                            sort_dir = directory / 'sort'
                            small_hash = file_hash(sort_dir / 'a-small.txt')
                            large_hash = file_hash(sort_dir / 'z-large.txt')
                            goto(sort_dir)
                            key('ctrl+1')
                            for label, expected_hash, expected_original in (
                                ('descending', large_hash, 'z-large.txt'),
                                ('ascending', small_hash, 'a-small.txt'),
                            ):
                                opened = popup(600, 200, 'blank', 'context-sort-' + label)
                                sub_left, sub_top = open_sort(opened, 'context-sort-submenu-' + label)
                                event('context_submenu_click', action='sort-size', direction=label)
                                click(sub_left + 45, sub_top + 17 + 24)
                                time.sleep(.4)
                                capture('context-sort-readback-' + label)
                                click(287, 108)
                                rename_selected('size-' + label + '-proof.txt')
                                result = sort_dir / ('size-' + label + '-proof.txt')
                                wait_for(result.exists, 'Sort submenu did not expose a selectable first file')
                                assert file_hash(result) == expected_hash and not (sort_dir / expected_original).exists(), 'Size sort order did not match actual file sizes'
                            checks['context_sort_real_size_descending_and_ascending'] = True
                            opened = popup(600, 200, 'blank', 'context-sort-reset-name')
                            sub_left, sub_top = open_sort(opened, 'context-sort-name-submenu')
                            click(sub_left + 45, sub_top + 17)
                            time.sleep(.3)
                            goto(directory / 'source')
                            before_hidden = capture('context-hidden-before-toggle')
                            choose(popup(600, 200, 'blank', 'context-show-hidden'), 'hidden')
                            time.sleep(.4)
                            after_hidden = capture('context-hidden-after-toggle')
                            assert image_delta(before_hidden, after_hidden, (230, 70, 600, 180)) > .2
                            select_name('.hidden-context')
                            rename_selected('revealed-hidden.txt')
                            wait_for(lambda: (directory / 'source/revealed-hidden.txt').exists(), 'Context Hidden did not expose the real hidden entry')
                            assert (directory / 'source/menu-source.txt').exists()

                            choose(popup(600, 200, 'blank', 'context-copy-folder-path'), 'copy-path')
                            goto(directory)
                            key('ctrl+l')
                            key('ctrl+v')
                            key('Return')
                            wait_for(lambda: xdo('getwindowname', child).startswith('source — '), 'Blank Copy Path did not publish the actual folder path')
                            choose(popup(287, 108, 'file', 'context-copy-file-path'), 'copy-path')
                            goto(directory)
                            key('ctrl+l')
                            key('ctrl+v')
                            key('Return')
                            wait_for(lambda: xdo('getwindowname', child).startswith('source — '), 'File Copy Path did not publish the actual file path')
                            rename_selected('path-copied-proof.txt')
                            wait_for(lambda: (directory / 'source/path-copied-proof.txt').exists(), 'Copied file path did not select its actual file')
                            assert file_hash(directory / 'source/path-copied-proof.txt') == source_hash
                            choose(popup(600, 200, 'blank', 'context-terminal'), 'terminal')
                            wait_for(terminal_log.exists, 'Context Terminal did not reach the private stub')
                            terminal = json.loads(terminal_log.read_text().splitlines()[-1])
                            expected = str(directory / 'source')
                            assert terminal['cwd'] == expected and terminal['argv'][1:] == ['--work-directory', expected], terminal
                            capture('context-terminal-stub-only')
                            checks['context_hidden_real_paths_and_owned_terminal'] = True
                        (output / 'context-evidence.json').write_text(json.dumps({
                            'source_hash': source_hash, 'undo_original_hash': original_hash,
                            'private_trash': manifest(data / 'Trash'),
                            'fixture': manifest(directory),
                        }, ensure_ascii=False, indent=2))
                        assert not opener_log.exists(), 'Context fixture unexpectedly activated an external file handler'
                        print(f'PASS: context menu {context_stage} regression', flush=True)

                    def navigation_scenario():
                        nav = navigation_root
                        assert nav is not None
                        title = lambda: xdo('getwindowname', child)
                        expect_title = lambda name: wait_for(lambda: title().startswith(name + ' — '), 'Folder title did not become ' + name)
                        blue = lambda p: p[2] > p[0] + 45 and p[2] > p[1] + 25

                        def open_go(value='', shortcut='ctrl+l'):
                            key(shortcut)
                            if value:
                                type_text(str(value))

                        def wait_suggestions(name, row=0):
                            return capture_when(name, lambda frame:
                                pixel_count(frame, (315, 77 + row * 22, 735, 95 + row * 22), blue) > 1000)

                        def submit(value, expected, name):
                            open_go(value)
                            time.sleep(.3)
                            key('Return')
                            expect_title(expected)
                            time.sleep(.35)
                            return capture(name)

                        goto(nav)
                        open_go(shortcut='ctrl+shift+g')
                        empty = capture('go-to-opens-empty')
                        region = (318, 12, 712, 36)
                        ink = pixel_count(empty, region, lambda p:
                            min(p) > 180 if appearance == 'dark' else max(p) < 100)
                        assert ink < 50, ('Go to Folder opened with actual text', ink)
                        assert pixel_count(empty, region, blue) < 50, 'Go to Folder opened with a selected path'
                        before_names = sorted(p.name for p in nav.iterdir())
                        key('ctrl+w')
                        assert child in windows() and len(finder_windows()) == 1
                        key('ctrl+shift+n')
                        key('ctrl+t')
                        assert child in windows() and len(finder_windows()) == 1
                        tab_guard = capture('go-to-tab-shortcut-consumed')
                        assert image_delta(empty, tab_guard, (770, 52, 1040, 82)) < .1, 'Modal Ctrl+T changed the underlying tab strip'
                        assert sorted(p.name for p in nav.iterdir()) == before_names
                        key('Escape')
                        after_modal = capture('go-to-shortcuts-consumed')
                        assert title().startswith(nav.name + ' — ')
                        checks['go_to_empty_and_modal_shortcuts'] = True

                        prefix = str(nav / 'alpha')
                        open_go(prefix)
                        wait_suggestions('go-to-two-suggestions')
                        key('Down')
                        wait_suggestions('go-to-down-second-row', 1)
                        key('Up')
                        wait_suggestions('go-to-up-first-row')
                        key('Return')
                        wait_for(lambda: any(title().startswith(n + ' — ') for n in ('alpha one', 'alpha two')), 'Suggestion Enter did not navigate')
                        first_name = title().split(' — ')[0]
                        capture('go-to-enter-first-suggestion')
                        goto(nav)
                        open_go(prefix)
                        wait_suggestions('go-to-tab-suggestions')
                        key('Down')
                        key('Tab')
                        time.sleep(.3)
                        capture('go-to-tab-completed-directory')
                        key('Return')
                        second_name = 'alpha two' if first_name == 'alpha one' else 'alpha one'
                        expect_title(second_name)
                        capture('go-to-tab-enter-second-directory')
                        checks['suggestion_up_down_tab_enter'] = True

                        goto(nav)
                        open_go(str(nav / '中文'))
                        wait_suggestions('go-to-unicode-space-suggestion')
                        click(500, 87)
                        expect_title('中文 空格')
                        capture('go-to-click-unicode-directory')
                        submit(nav / '中文 空格/目标 文件.txt', '中文 空格', 'go-to-file-selected')
                        key('F2')
                        key('ctrl+a')
                        type_text('verified unicode.txt')
                        key('Return')
                        wait_for(lambda: (nav / '中文 空格/verified unicode.txt').is_file(), 'Go to file did not select the actual file for rename')
                        assert not (nav / '中文 空格/目标 文件.txt').exists()
                        checks['unicode_space_and_file_target_selection'] = True

                        goto(nav)
                        open_go(str(nav / '.hidden-dir'))
                        time.sleep(.5)
                        hidden = capture('go-to-hidden-target-not-suggested')
                        assert pixel_count(hidden, (315, 77, 735, 182), blue) < 50
                        key('Return')
                        expect_title('.hidden-dir')
                        capture('go-to-explicit-hidden-directory')
                        goto(nav)
                        open_go(str(nav / 'missing/no-such-folder'))
                        key('Return')
                        time.sleep(.5)
                        expect_title(nav.name)
                        capture('go-to-invalid-stays-in-sheet')
                        key('ctrl+a')
                        type_text(str(nav / 'visible'))
                        key('Return')
                        expect_title('visible')
                        key('alt+Left')
                        expect_title(nav.name)
                        checks['hidden_filter_explicit_target_and_invalid_history'] = True

                        select_name('probe')
                        capture('go-to-ghost-probe-selected')
                        open_go()
                        click(287, 108)  # Outside the sheet; over the first directory's icon.
                        time.sleep(.25)
                        capture('go-to-outside-cancel-no-ghost')
                        key('F2')
                        key('ctrl+a')
                        type_text('ghost-verified.txt')
                        key('Return')
                        wait_for(lambda: (nav / 'ghost-verified.txt').is_file(), 'Outside cancellation changed the underlying selected item')
                        assert (nav / 'alpha one').is_dir() and (nav / 'alpha two').is_dir()
                        checks['outside_cancel_consumes_underlying_click'] = True

                        submit(nav / 'long list/item-119.txt', 'long list', 'go-to-offscreen-file-revealed')
                        key('F2')
                        key('ctrl+a')
                        type_text('last-target-verified.txt')
                        capture('go-to-offscreen-file-inline')
                        key('Return')
                        wait_for(lambda: (nav / 'long list/last-target-verified.txt').is_file(), 'Offscreen file target was not selected')
                        key('ctrl+shift+n')
                        created = nav / 'long list/新建文件夹'
                        wait_for(created.is_dir, 'New folder was not created before editing')
                        time.sleep(.6)
                        capture('new-folder-revealed-after-bottom-scroll')
                        type_text('new-after-scroll')
                        key('Return')
                        wait_for(lambda: (nav / 'long list/new-after-scroll').is_dir(), 'New folder did not receive inline rename focus after reveal')
                        assert not created.exists()
                        assert (nav / 'long list/last-target-verified.txt').is_file()
                        checks['offscreen_file_and_new_folder_reveal'] = True

                        goto(nav)
                        key('ctrl+shift+n')
                        wait_for(lambda: (nav / '新建文件夹 3').is_dir(), 'Numbered new folder did not avoid existing names')
                        time.sleep(.6)
                        capture('new-folder-numbered-three-inline')
                        key('Escape')
                        assert (nav / '新建文件夹 3').is_dir(), 'Cancelling inline rename removed the created folder'
                        assert (nav / '新建文件夹/keep.txt').read_text().startswith('Existing base')
                        assert (nav / '新建文件夹 2/keep.txt').read_text().startswith('Existing numbered')
                        key('ctrl+shift+n')
                        wait_for(lambda: (nav / '新建文件夹 4').is_dir(), 'Next unused name after cancellation was wrong')
                        time.sleep(.6)
                        type_text('created unique')
                        key('Return')
                        wait_for(lambda: (nav / 'created unique').is_dir(), 'Immediate new folder inline rename failed')
                        checks['new_folder_numbering_and_cancel_retains_directory'] = True

                        goto(nav / 'rename views')
                        key('ctrl+2')
                        select_name('folder.with')
                        key('F2')
                        type_text('renamed-folder')  # No Ctrl+A: directories must select their full name.
                        key('Return')
                        wait_for(lambda: (nav / 'rename views/renamed-folder').is_dir(), 'Folder containing dots did not select its complete name')
                        assert not (nav / 'rename views/renamed-folder.dots').exists()
                        key('F2')
                        type_text('collision-target')
                        key('Return')
                        time.sleep(.8)
                        capture('rename-collision-keeps-inline-and-selection')
                        assert (nav / 'rename views/renamed-folder').is_dir()
                        assert (nav / 'rename views/collision-target/keep.txt').read_text().startswith('Rename collision')
                        # Failed rename must keep its text selected/focused;
                        # replacing it can succeed without reopening the editor.
                        type_text('collision-recovered')
                        key('Return')
                        wait_for(lambda: (nav / 'rename views/collision-recovered').is_dir(), 'Rename collision did not keep the editor and selected source')
                        assert not (nav / 'rename views/renamed-folder').exists()
                        assert (nav / 'rename views/collision-target/keep.txt').is_file()
                        checks['rename_collision_preserves_editor_selection_and_destination'] = True
                        for index, view in enumerate(('icons', 'list', 'columns', 'gallery'), 1):
                            key(f'ctrl+{index}')
                            key('ctrl+shift+n')
                            pending = nav / 'rename views/新建文件夹'
                            wait_for(pending.is_dir, 'New directory did not appear in ' + view)
                            time.sleep(.6)
                            capture('new-folder-inline-' + view)
                            type_text('created-' + view)
                            key('Return')
                            wait_for(lambda: (nav / 'rename views' / ('created-' + view)).is_dir(), 'Inline new-folder rename failed in ' + view)
                            assert not pending.exists()
                        checks['dotted_folder_full_name_and_four_view_inline_rename'] = True

                        goto(nav / '中文 空格')
                        open_go('cmd')
                        key('Return')
                        wait_for(terminal_log.exists, 'Terminal alias did not reach the private stub')
                        terminal = json.loads(terminal_log.read_text().splitlines()[-1])
                        expected = str(nav / '中文 空格')
                        assert terminal['cwd'] == expected, terminal
                        assert terminal['argv'][1:] == ['--work-directory', expected], terminal
                        assert Path(terminal['argv'][0]) == terminal_stub
                        capture('go-to-terminal-alias-stub-only')
                        checks['terminal_alias_owned_stub_argv_and_cwd'] = True
                        (output / 'navigation-evidence.json').write_text(json.dumps({
                            'suggestion_first': first_name, 'suggestion_second': second_name,
                            'empty_input_ink_pixels': ink, 'terminal': terminal,
                            'directories': sorted(str(p.relative_to(nav)) for p in nav.rglob('*') if p.is_dir()),
                        }, ensure_ascii=False, indent=2))
                        print('PASS: Go to Folder suggestions/targets/modality and immediate inline new folders', flush=True)

                    def record_motion():
                        nonlocal recorder, recorder_log, recording, recording_started
                        # Record only this process's child on this owned Xvfb.
                        assert environment['DISPLAY'] != ':0' and server.poll() is None
                        assert int(xdo('getwindowpid', child)) == app.pid
                        goto(fixture / '02-many')
                        key('ctrl+1')
                        time.sleep(.4)
                        geometry = dict(line.split('=', 1) for line in xdo('getwindowgeometry', '--shell', child).splitlines())
                        x, y, width, height = (int(geometry[key]) for key in ('X', 'Y', 'WIDTH', 'HEIGHT'))
                        assert x >= 0 and y >= 0 and x + width <= 1280 and y + height <= 800
                        path = output / 'finder-motion.mp4'
                        recorder_log = (output / 'recording.log').open('w')
                        command = [
                            'ffmpeg', '-hide_banner', '-loglevel', 'warning', '-y',
                            '-f', 'x11grab', '-draw_mouse', '0', '-framerate', '30',
                            '-video_size', f'{width}x{height}', '-i', f'{environment["DISPLAY"]}+{x},{y}',
                            '-an', '-vf', 'pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0:black',
                            '-c:v', 'libx264', '-preset', 'veryfast', '-crf', '18',
                            '-pix_fmt', 'yuv420p', '-movflags', '+faststart', str(path),
                        ]
                        recording_started = time.monotonic()
                        recorder = subprocess.Popen(command, env=environment, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=recorder_log)
                        recording = {'file': path.name, 'display': environment['DISPLAY'], 'window': child, 'owner_pid': app.pid,
                                     'region': {'x': x, 'y': y, 'width': width, 'height': height}, 'fps': 30,
                                     'binary_sha256': binary_sha256, 'command': command,
                                     'time_origin': 'video_seconds is monotonic host time since encoder launch, including startup latency'}
                        event('recording-start')
                        wait_for(lambda: path.exists() and path.stat().st_size > 0, 'Recorder did not open private child window')
                        time.sleep(.3)
                        focus(child)
                        xdo('mousemove', '--window', child, 900, 450)
                        event('motion-wheel-down', notches=4)
                        xdo('click', '--repeat', '4', '--delay', '90', '5')
                        time.sleep(.7)
                        event('motion-wheel-up', notches=3)
                        xdo('click', '--repeat', '3', '--delay', '90', '4')
                        time.sleep(.5)
                        key('alt+Left')
                        time.sleep(.5)
                        select_name('image-preview')
                        key('space')
                        capture_when('motion-image-ready', lambda frame:
                            sum(1 for p in Image.open(frame).convert('RGB').crop((300, 180, 760, 550)).getdata()
                                if max(p) - min(p) > 80) > 10000)
                        xdo('mousemove', '--window', child, 530, 350)
                        event('motion-image-zoom', notches=3)
                        xdo('click', '--repeat', '3', '--delay', '90', '4')
                        time.sleep(.6)
                        event('motion-image-pan', start=[530, 350], end=[570, 380])
                        xdo('mousedown', '1')
                        for index in range(1, 9):
                            xdo('mousemove', '--window', child, 530 + index * 5, 350 + index * 4)
                            time.sleep(.03)
                        xdo('mouseup', '1')
                        time.sleep(.5)
                        key('Escape')
                        time.sleep(max(.5, 13.0 - (time.monotonic() - recording_started)))
                        event('recording-stop')
                        recorder.communicate(input=b'q\n', timeout=10)
                        assert recorder.returncode == 0, (output / 'recording.log').read_text()
                        recording['host_duration_seconds'] = round(time.monotonic() - recording_started, 4)
                        recording['bytes'] = path.stat().st_size
                        assert recording['bytes'] > 1024
                        probe = subprocess.check_output(['ffprobe', '-v', 'error', '-show_entries',
                            'format=duration:stream=codec_name,width,height,avg_frame_rate,nb_frames', '-of', 'json', str(path)], text=True, timeout=10)
                        recording['video_metadata'] = json.loads(probe)
                        subprocess.run(['ffmpeg', '-v', 'error', '-i', str(path), '-f', 'null', '-'], check=True, timeout=20,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                        recording['decode_verified'] = True
                        (output / 'recording.json').write_text(json.dumps(recording, indent=2))
                        recorder = None
                        recorder_log.close()
                        recorder_log = None
                        checks['owned_child_motion_recording'] = True
                        (output / 'RECORDING.md').write_text(
                            '# Finder motion recording\n\n'
                            'Reproduce with `python3 tests/finder_ui.py --smoke --record --appearance dark`. '
                            'The H.264 recording captures only the test-owned Finder window on its private Xvfb, at 30 fps. '
                            'It shows smooth file scrolling, Quick Look opening, real image zoom/pan and closing. '
                            'No user desktop is captured. Encoder command, child PID, rectangle and executable hash are in `recording.json`; '
                            '`events.json` gives input times relative to encoder launch (including startup latency). '
                            'The complete MP4 was decoded after recording to verify it is not corrupt.\n')
                        # Restore the initial folder/view so existing regressions keep their preconditions.
                        goto(fixture)
                        key('ctrl+1')
                        key('Escape')
                        time.sleep(.3)

                    time.sleep(1)
                    first = capture('native-finder-icons')
                    with Image.open(first) as frame:
                        width, height = frame.size
                    assert width >= 1000 and height >= 600, (width, height)
                    assert 'GL_INVALID' not in (output / 'app.log').read_text()
                    checks['native_finder_and_root'] = True
                    event('native_windows', display=environment['DISPLAY'], windows=windows(), size=[width, height])
                    print('PASS: independent native Finder maps and produces its own GL capture', flush=True)
                    if record:
                        record_motion()
                    if smoke:
                        key('ctrl+2')
                        time.sleep(.3)
                        capture('native-list-header-material')
                        key('ctrl+1')
                        click(width - 77, 26)
                        time.sleep(.3)
                        capture('native-actions-menu')
                        key('Escape')
                    if navigation:
                        navigation_scenario()
                    if dock_return:
                        dock_return_scenario()
                    if context_actions:
                        context_scenario()
                    if lifecycle:
                        lifecycle_scenario()
                    if not smoke and not navigation and not dock_return and not context_actions and not lifecycle:
                        if not file_actions:
                            watched = fixture / 'watcher-added.txt'
                            watched.write_text('Created externally by the owned fixture harness.\n')
                            event('external_fixture_create', path=str(watched))
                            before_watch = first
                            first = capture_when('external-create-auto-refresh', lambda frame:
                                image_delta(before_watch, frame, (220, 80, width - 20, 240)) > .15)
                            checks['external_create_without_reload_pixel_delta'] = image_delta(before_watch, first, (220, 80, width - 20, 240))
                            views = {'icons': first}
                            for shortcut, name in (('ctrl+2', 'list'), ('ctrl+3', 'columns'), ('ctrl+4', 'gallery')):
                                key(shortcut)
                                time.sleep(.45)
                                views[name] = capture('view-' + name)
                                delta = image_delta(first, views[name], (220, 90, width - 20, height - 60))
                                assert delta > 1, (name, delta)
                                checks['view_' + name + '_pixel_delta'] = delta
                            key('ctrl+1')
                            time.sleep(.3)
                            icons_again = capture('view-icons-restored')
                            checks['icons_restore_pixel_delta'] = image_delta(first, icons_again, (220, 100, width - 20, height - 60))

                            key('ctrl+t')
                            time.sleep(.3)
                            tabs = capture('two-tabs')
                            assert len(finder_windows()) == 1
                            assert image_delta(icons_again, tabs, (210, 52, width, 84)) > 1
                            key('ctrl+2')
                            time.sleep(.3)
                            tab_list = capture('second-tab-list')
                            key('ctrl+shift+Tab')
                            time.sleep(.3)
                            tab_icons = capture('first-tab-icons-retained')
                            assert image_delta(tab_list, tab_icons, (220, 120, width - 20, height - 60)) > 1
                            key('ctrl+Tab')
                            time.sleep(.3)
                            tab_list_again = capture('second-tab-list-restored')
                            checks['tab_view_restore_pixel_delta'] = image_delta(tab_list, tab_list_again, (220, 120, width - 20, height - 60))
                            assert checks['tab_view_restore_pixel_delta'] < .75
                            key('ctrl+w')
                            time.sleep(.3)
                            assert len(finder_windows()) == 1 and app.poll() is None
                            capture('last-tab-remains')
                            key('ctrl+n')
                            wait_for(lambda: len(finder_windows()) == 2, 'New Finder native window did not map')
                            second = next(wid for wid in finder_windows() if wid != child)
                            capture('second-native-window', second)
                            click(26, 26, second)
                            wait_for(lambda: len(finder_windows()) == 1, 'Red light did not close only the second Finder')
                            assert child in windows() and root in windows()
                            checks['tabs_and_native_window_lifecycle'] = True

                            goto(fixture / '02-many')
                            many = capture('many-files-before-scroll')
                            event('wheel', window=child, x=700, y=410, button=5, repeat=3)
                            xdo('mousemove', '--window', child, 700, 410)
                            xdo('click', '--repeat', '3', '--delay', '80', '5')
                            time.sleep(.8)
                            scrolled = capture('many-files-after-scroll')
                            delta = image_delta(many, scrolled, (220, 90, width - 20, height - 60))
                            assert delta > 1, delta
                            checks['content_scroll_pixel_delta'] = delta
                            key('alt+Left')
                            wait_for(lambda: xdo('getwindowname', child).startswith(fixture.name + ' — '), 'Back did not restore the fixture folder')
                            capture('history-back')
                            key('alt+Right')
                            wait_for(lambda: xdo('getwindowname', child).startswith('02-many — '), 'Forward did not restore the many-files folder')
                            capture('history-forward')
                            checks['history_back_forward'] = True
                            goto(fixture)

                            select_name('document-source')
                            selected = capture('text-selected')
                            key('space')
                            time.sleep(.6)
                            text_preview = capture_when('quick-look-text', lambda frame:
                                pixel_count(frame, (178, 114, 880, 520), lambda p:
                                    min(p) > 180 if appearance == 'dark' else max(p) < 110) > 1500)
                            delta = image_delta(selected, text_preview, (260, 120, 800, 580))
                            assert delta > 2, delta
                            checks['quick_look_text_pixel_delta'] = delta
                            event('wheel', window=child, x=530, y=350, button=5, repeat=1)
                            xdo('mousemove', '--window', child, 530, 350)
                            xdo('click', '5')
                            time.sleep(.3)
                            text_scrolled = capture('quick-look-text-scrolled')
                            checks['quick_look_text_scroll_pixel_delta'] = image_delta(text_preview, text_scrolled, (178, 114, 880, 520))
                            assert checks['quick_look_text_scroll_pixel_delta'] > .1
                            key('Escape')
                            time.sleep(.3)
                            select_name('image-preview')
                            before_image = capture('image-selected')
                            key('space')
                            time.sleep(.7)
                            image_preview = capture_when('quick-look-image', lambda frame:
                                pixel_count(frame, (300, 150, 760, 550), lambda p: max(p) - min(p) > 70 and min(p) < 180) > 10000)
                            delta = image_delta(before_image, image_preview, (260, 120, 800, 580))
                            assert delta > 2, delta
                            checks['quick_look_image_pixel_delta'] = delta
                            event('wheel', window=child, x=530, y=350, button=4, repeat=3)
                            xdo('mousemove', '--window', child, 530, 350)
                            xdo('click', '--repeat', '3', '--delay', '60', '4')
                            time.sleep(.35)
                            zoomed = capture('quick-look-image-zoom')
                            checks['quick_look_zoom_pixel_delta'] = image_delta(image_preview, zoomed, (300, 150, 760, 550))
                            assert checks['quick_look_zoom_pixel_delta'] > 1, checks['quick_look_zoom_pixel_delta']
                            event('drag', window=child, start=[530, 350], end=[570, 380])
                            xdo('mousemove', '--window', child, 530, 350)
                            xdo('mousedown', '1')
                            time.sleep(.1)
                            xdo('mousemove', '--window', child, 550, 365)
                            time.sleep(.1)
                            xdo('mousemove', '--window', child, 570, 380)
                            time.sleep(.1)
                            xdo('mouseup', '1')
                            time.sleep(.3)
                            panned = capture('quick-look-image-panned')
                            checks['quick_look_pan_pixel_delta'] = image_delta(zoomed, panned, (300, 150, 760, 550))
                            assert checks['quick_look_pan_pixel_delta'] > .15, checks['quick_look_pan_pixel_delta']
                            key('Escape')
                            time.sleep(.3)

                        if not visual_only:
                            key('ctrl+shift+n')
                            wait_for(lambda: (fixture / '新建文件夹').is_dir(), 'New folder was not created before inline rename')
                            time.sleep(.6)
                            capture('new-folder-created-inline')
                            key('ctrl+a')
                            type_text('created-ui')
                            capture('new-folder-inline-rename')
                            key('Return')
                            wait_for(lambda: (fixture / 'created-ui').is_dir(), 'Create folder did not reach filesystem')
                            time.sleep(.5)
                            capture('folder-created')
                            select_name('document-source')
                            key('F2')
                            key('ctrl+a')
                            type_text('document-renamed.txt')
                            capture('rename-edit')
                            key('Return')
                            renamed = fixture / 'document-renamed.txt'
                            wait_for(lambda: renamed.exists() and not (fixture / 'document-source.txt').exists(), 'Rename did not reach filesystem')
                            source_hash = file_hash(renamed)
                            time.sleep(.5)
                            capture('file-renamed')
                            select_name('document-renamed')
                            capture('copy-source-selected')
                            key('ctrl+c')
                            capture('copy-clipboard-status')
                            goto(fixture / '00-alpha')
                            capture('copy-destination-before-paste')
                            menu_paste('copy-via-menu')
                            copied = fixture / '00-alpha/document-renamed.txt'
                            wait_for(copied.exists, 'Menu Paste did not reach destination')
                            assert renamed.exists() and file_hash(copied) == source_hash
                            checks['native_menu_paste_real_clipboard_readback'] = True
                            time.sleep(.6)
                            copy_readback = capture('copy-readback')
                            before_collision = copied.stat().st_mtime_ns
                            key('ctrl+v')
                            time.sleep(.8)
                            collision = capture('copy-collision-visible')
                            assert image_delta(copy_readback, collision, (220, height - 29, width - 15, height - 2)) > .05, 'Collision error did not visibly replace completion status'
                            assert file_hash(copied) == source_hash and copied.stat().st_mtime_ns == before_collision
                            assert sorted(path.name for path in copied.parent.iterdir()) == ['document-renamed.txt']
                            key('Escape')
                            goto(fixture / '01-beta')
                            key('ctrl+l')
                            key('ctrl+a')
                            type_text('ordinary fixture clipboard text')
                            key('ctrl+a')
                            key('ctrl+c')
                            capture('ordinary-text-copied-from-input')
                            key('Escape')
                            time.sleep(.2)
                            empty_before_paste = capture('empty-destination-after-text-copy')
                            key('ctrl+v')
                            time.sleep(.7)
                            rejected_text = capture('ordinary-text-keyboard-paste-rejected')
                            assert not any((fixture / '01-beta').iterdir()), 'Plain text pasted stale internal file selection'
                            assert image_delta(empty_before_paste, rejected_text, (220, height - 29, width - 15, height - 2)) > .05, 'Plain-text rejection did not visibly report its reason'
                            menu_paste('ordinary-text-menu-paste')
                            time.sleep(.7)
                            capture('ordinary-text-menu-paste-rejected')
                            assert not any((fixture / '01-beta').iterdir()), 'Menu Paste ignored changed native clipboard payload'
                            assert file_hash(renamed) == source_hash and file_hash(copied) == source_hash
                            checks['ordinary_text_cannot_paste_stale_files'] = True
                            goto(fixture / '00-alpha')
                            select_name('document-renamed')
                            key('ctrl+x')
                            goto(fixture / '01-beta')
                            key('ctrl+v')
                            moved = fixture / '01-beta/document-renamed.txt'
                            wait_for(lambda: moved.exists() and not copied.exists(), 'Move did not reach destination')
                            assert file_hash(moved) == source_hash and file_hash(renamed) == source_hash
                            time.sleep(.6)
                            capture('move-readback')
                            select_name('document-renamed')
                            key('Delete')
                            trash_files, trash_info = data / 'Trash/files', data / 'Trash/info'
                            wait_for(lambda: not moved.exists() and trash_files.exists() and any(trash_files.iterdir()), 'GIO did not move the fixture into private XDG Trash')
                            trashed = list(trash_files.iterdir())
                            assert len(trashed) == 1 and file_hash(trashed[0]) == source_hash
                            infos = list(trash_info.glob('*.trashinfo'))
                            assert len(infos) == 1
                            original_path = next(line[5:] for line in infos[0].read_text().splitlines() if line.startswith('Path='))
                            assert unquote(original_path) == str(moved), original_path
                            time.sleep(.6)
                            capture('trash-readback')
                            (output / 'trash-evidence.json').write_text(json.dumps({
                                'data_home': str(data), 'source': str(moved),
                                'trashed_file': str(trashed[0]), 'sha256': file_hash(trashed[0]),
                                'trashinfo': infos[0].read_text(),
                            }, indent=2))
                            checks['create_rename_copy_collision_move_private_trash'] = True
                            dock_return_scenario()
                            goto(fixture)
                            capture('fixture-final')
                            click(26, 26)
                            wait_for(lambda: not finder_windows(), 'Final Finder close did not remove its viewport')
                            assert root in windows() and app.poll() is None
                            capture('root-survives-finder-close', root)
                            checks['root_survives_finder_close'] = True
                            print('PASS: ' + ('Fixture file operations, real menu Paste and native clipboard replacement'
                                  if file_actions else 'Finder views, tabs/windows, previews and fixture-only file operations'), flush=True)

                    (output / 'fixture-after.json').write_text(json.dumps(manifest(fixture), ensure_ascii=False, indent=2))
                    (output / 'state-final.json').write_text(state_path.read_text())
                    (output / 'results.json').write_text(json.dumps({
                        'status': 'passed', 'scope': 'lifecycle' if lifecycle else 'context-actions' if context_actions else 'dock-return' if dock_return else 'navigation' if navigation else 'smoke' if smoke else 'file-actions' if file_actions else 'visual' if visual_only else 'full',
                        'appearance': appearance, 'recording': recording, 'context_stage': context_stage if context_actions else None,
                        'menu_recording': 'menu-motion.json' if (output / 'menu-motion.json').is_file() else None,
                        'root_pointer_mode': 'direct-single' if direct_pointer else 'continuous-two-position',
                        'binary_sha256': binary_sha256, 'checks': checks, 'screenshots': len(trace),
                        'owned_display': environment['DISPLAY'], 'fixture_removed_after_run': True,
                    }, ensure_ascii=False, indent=2))
                    (output / 'README.md').write_text(
                        '# Finder isolated UI evidence\n\n'
                        'Reproduce with `cargo build` then `python3 tests/finder_ui.py` from the Linux project. '
                        'Use `--smoke` for native-window capture, `--navigation` for source Go to Folder and immediate inline new-folder semantics, `--file-actions` for mutation checks, `--dock-return` for root Dock reuse only, '
                        '`--lifecycle` for two independent native windows, passive watcher updates, root appearance synchronization and close cleanup, '
                        '`--context-actions` for context menus and rename Undo (`--context-stage actions`, `selection`, `extras` or `input` isolates those subsets), '
                        'or `--visual-only --appearance dark` for the dark view/preview regression. Direct single pointer motion is the default; `--continuous-pointer` is only the old diagnostic workaround. '
                        'Add `--record` for a 13-second owned-window motion clip; `--smoke --record` skips file mutations. '
                        'The context `input`/`all` scopes automatically record `menu-motion.mp4` when ffmpeg is installed: '
                        'only the known Finder child rectangle on the owned Xvfb, 60 fps. `menu-motion.json` records the exact capture command, '
                        'rectangle, frozen build, ffprobe metadata and full-decode check; `events.json` marks Copy selection and elapsed video time.\n\n'
                        f'Frozen executable SHA256: `{binary_sha256}`. The run owned Xvfb `{environment["DISPLAY"]}`, '
                        'a private D-Bus session, configuration/cache/data directories, and all fixture files. '
                        'Hardware commands were rejecting stubs; the system bus address was nonexistent. '
                        'GIO MIME defaults pointed at a private opener stub, and terminal commands used an owned logging stub. '
                        'HOME was preserved, and no test navigation or action targeted it.\n\n'
                        'F12 screenshots were generated by the application in its own native viewports; '
                        '`trace.json` maps them to steps and `events.json` records timed input. '
                        '`fixture-before.json`, `fixture-after.json`, and `trash-evidence.json` (mutation runs) '
                        'record actual filesystem results. Temporary fixtures and private Trash are removed at exit. '
                        'These checks cover the recorded interactions, not the full original Finder fidelity ledger.\n'
                    )
                    print('Evidence:', output, flush=True)
                except BaseException as error:
                    (output / 'fixture-failure.json').write_text(json.dumps(manifest(fixture), ensure_ascii=False, indent=2))
                    (output / 'failure.json').write_text(json.dumps({'error': str(error), 'checks': checks,
                                                                   'root_pointer_mode': 'direct-single' if direct_pointer else 'continuous-two-position',
                                                                   'binary_sha256': binary_sha256}, indent=2))
                    if 'environment' in locals():
                        try:
                            ImageGrab.grab(xdisplay=environment['DISPLAY']).save(output / 'failure-private-display.png')
                            if 'windows' in locals():
                                (output / 'failure-windows.json').write_text(json.dumps(windows(), ensure_ascii=False, indent=2))
                        except Exception:
                            pass
                    raise
                finally:
                    if recorder is not None and recorder.poll() is None:
                        try:
                            recorder.communicate(input=b'q\n', timeout=5)
                        except subprocess.TimeoutExpired:
                            recorder.kill()
                            recorder.wait(timeout=3)
                    if recorder_log is not None:
                        recorder_log.close()
                    if clipboard_owner is not None:
                        clipboard_owner.terminate()
                        clipboard_owner.wait(timeout=3)
                    os.close(reader)
                    if app is not None and app.poll() is None:
                        app.terminate()
                        try:
                            app.wait(timeout=3)
                        except subprocess.TimeoutExpired:
                            app.kill()
                            app.wait(timeout=3)
                    server.terminate()
                    server.wait(timeout=3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/finder-ui')
    parser.add_argument('--binary', type=Path, help='Freeze this executable instead of the current build')
    scopes = parser.add_mutually_exclusive_group()
    scopes.add_argument('--smoke', action='store_true')
    scopes.add_argument('--file-actions', action='store_true', help='Run fixture mutation checks without the view/preview steps')
    scopes.add_argument('--visual-only', action='store_true', help='Run views/navigation/previews without fixture file mutations')
    scopes.add_argument('--navigation', action='store_true', help='Run source Go to Folder and immediate inline new-folder semantics')
    scopes.add_argument('--dock-return', action='store_true', help='Run only root Dock reuse and transient-editor cleanup')
    scopes.add_argument('--lifecycle', action='store_true', help='Verify two independent Finder windows, passive watcher updates, root appearance synchronization and close cleanup')
    scopes.add_argument('--context-actions', action='store_true', help='Run real content context menus and source rename undo semantics')
    parser.add_argument('--direct-pointer', dest='direct_pointer', action='store_true', default=True,
                        help='Use one direct root motion to the repeated Dock target (default); no intermediate-point workaround')
    parser.add_argument('--continuous-pointer', dest='direct_pointer', action='store_false',
                        help='Historical diagnostic only: move through a neighboring point before root clicks')
    parser.add_argument('--context-stage', choices=('all', 'actions', 'selection', 'extras', 'input'), default='all', help='Complete context flow, or isolate file actions/undo, selection, extra actions, or source menu input/motion')
    parser.add_argument('--record', action='store_true', help='Record only the owned Finder child on its private Xvfb')
    parser.add_argument('--appearance', choices=('light', 'dark'), default='light')
    parser.add_argument('--isolated', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.isolated:
        run_isolated(args.output, args.smoke, args.file_actions, args.visual_only, args.appearance, args.record, args.navigation, args.dock_return, args.direct_pointer, args.binary, args.context_actions, args.context_stage, args.lifecycle)
        return
    args.output.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    # Do not load the host's session service directories. A plain dbus-run-session
    # can activate GVfs helpers with the daemon's inherited runtime environment,
    # even though the application itself has isolated XDG/system-bus values.
    bus_config = output / 'dbus-session.conf'
    bus_config.write_text('''<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow own="*"/>
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
  </policy>
</busconfig>
''')
    command = ['dbus-run-session', '--config-file', str(bus_config), '--', sys.executable, str(Path(__file__).resolve()), '--isolated', '--output', str(output)]
    if args.smoke:
        command.append('--smoke')
    if args.file_actions:
        command.append('--file-actions')
    if args.visual_only:
        command.append('--visual-only')
    if args.navigation:
        command.append('--navigation')
    if args.dock_return:
        command.append('--dock-return')
    if args.lifecycle:
        command.append('--lifecycle')
    if args.context_actions:
        command.append('--context-actions')
    if args.direct_pointer:
        command.append('--direct-pointer')
    else:
        command.append('--continuous-pointer')
    if args.binary:
        command.extend(['--binary', str(args.binary.resolve())])
    if args.record:
        command.append('--record')
    command.extend(['--appearance', args.appearance, '--context-stage', args.context_stage])
    subprocess.run(command, check=True, timeout=420 if args.context_actions and args.context_stage == 'all' else 300)


if __name__ == '__main__':
    main()
