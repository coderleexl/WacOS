#!/usr/bin/env python3
"""Exercise native Settings scroll scenes on a private Xvfb and D-Bus.

Build first. This copies the executable, records its SHA256, rejects hardware
commands, and uses a fresh configuration. Requires Pillow, Xvfb and xdotool.
Pixel comparisons verify changing scene content and stable foreground ink; they
are not a claim of pixel equality with Windows' Direct2D Gaussian kernel.
Use --record to also capture the owned Settings window with ffmpeg at 30 fps;
the output README and timed traces identify the captured region and operations.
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
import subprocess
import sys
import tempfile
import time

from PIL import Image, ImageChops, ImageGrab, ImageStat

PROJECT = Path(__file__).resolve().parents[1]


def difference(left, right, region):
    with Image.open(left) as a, Image.open(right) as b:
        delta = ImageChops.difference(a.convert('RGB').crop(region), b.convert('RGB').crop(region))
        return sum(ImageStat.Stat(delta).mean) / 3


def stable_dark_ink(left, right, region):
    """Count opaque dark glyph cores, avoiding variable antialiased edges."""
    with Image.open(left) as a, Image.open(right) as b:
        pixels = list(zip(a.convert('RGB').crop(region).getdata(), b.convert('RGB').crop(region).getdata()))
    cores = [(before, after) for before, after in pixels if max(before) < 75]
    assert len(cores) >= 10, ('No reference foreground ink in', region)
    return sum(max(abs(x-y) for x, y in zip(before, after)) <= 12 for before, after in cores) / len(cores)


def stable_colored_ink(left, right, region):
    """Compare saturated opaque light centers, not their changing backdrop."""
    with Image.open(left) as a, Image.open(right) as b:
        pixels = list(zip(a.convert('RGB').crop(region).getdata(), b.convert('RGB').crop(region).getdata()))
    cores = [(before, after) for before, after in pixels if max(before) > 150 and max(before) - min(before) > 150]
    assert len(cores) >= 10, ('No reference colored foreground ink in', region)
    return sum(max(abs(x-y) for x, y in zip(before, after)) <= 5 for before, after in cores) / len(cores)


def run_isolated(output, record=False):
    if record and shutil.which('ffmpeg') is None:
        raise RuntimeError('--record requires ffmpeg')
    with tempfile.TemporaryDirectory(prefix='wacos-settings-scroll-') as temporary:
        directory = Path(temporary)
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
            probe.bind(str(directory / 'socket-check'))
        binary = directory / 'wacos-linux-preview'
        shutil.copy2(PROJECT / 'target/debug/wacos-linux-preview', binary)
        with binary.open('rb') as frozen:
            binary_sha256 = hashlib.file_digest(frozen, 'sha256').hexdigest()
        (output / 'binary-sha256.txt').write_text(binary_sha256 + '\n')
        runtime = directory / 'runtime'
        runtime.mkdir(mode=0o700)
        state_path = directory / 'config/wacos-linux-preview/state.json'
        state_path.parent.mkdir(parents=True)
        initial = {
            'dark': False, 'magnify': False, 'reduce_motion': False,
            'pins': [], 'control_layout': [], 'future_owner': {'keep': ['scroll', 7]},
            'preferences': {'appearance_source': 'light', 'ampliacao': '0', 'test_unknown': 'keep'},
        }
        state_path.write_text(json.dumps(initial))
        fake_bin = directory / 'bin'
        fake_bin.mkdir()
        for program in ('nmcli', 'bluetoothctl', 'pactl', 'brightnessctl'):
            stub = fake_bin / program
            stub.write_text('#!/bin/sh\nexit 2\n')
            stub.chmod(0o755)
        reader, writer = os.pipe()
        app = None
        recorder = None
        recorder_log = None
        recording = None
        recording_started = None
        with (output / 'xvfb.log').open('w') as server_log, (output / 'app.log').open('w') as app_log:
            server = subprocess.Popen(
                ['Xvfb', '-displayfd', str(writer), '-screen', '0', '1280x800x24', '-nolisten', 'tcp'],
                pass_fds=(writer,), stdout=server_log, stderr=server_log,
            )
            os.close(writer)
            try:
                assert select.select([reader], [], [], 5)[0], 'Private Xvfb did not start'
                number = os.read(reader, 64).decode().strip()
                assert number.isdigit()
                assert int(number) != 0, 'The private test must never use display :0'
                environment = dict(
                    os.environ, DISPLAY=f':{number}', XDG_SESSION_TYPE='x11',
                    XDG_CONFIG_HOME=str(directory / 'config'), XDG_RUNTIME_DIR=str(runtime),
                    LIBGL_ALWAYS_SOFTWARE='1', WINIT_X11_SCALE_FACTOR='1', GIO_USE_VFS='local',
                    DBUS_SYSTEM_BUS_ADDRESS=f'unix:path={directory / "no-system-bus"}',
                    PATH=str(fake_bin) + ':' + os.environ.get('PATH', ''),
                )
                environment.pop('WAYLAND_DISPLAY', None)
                trace, checks, events = [], {}, []
                started = time.monotonic()
                capture_dir, sequence = output / 'dock', 0
                capture_dir.mkdir()

                def timestamp():
                    now = time.monotonic()
                    return {
                        'time_utc': datetime.now(timezone.utc).isoformat(timespec='milliseconds'),
                        'test_seconds': round(now - started, 4),
                        # This is elapsed host time from ffmpeg launch, not a
                        # frame-exact PTS. The README explains startup offset.
                        'video_seconds': round(now - recording_started, 4)
                        if recorder is not None and recording_started is not None else None,
                    }

                def event(kind, **details):
                    events.append({'event': kind, **timestamp(), **details})
                    (output / 'events.json').write_text(json.dumps(events, ensure_ascii=False, indent=2))

                def xdo(*args):
                    return subprocess.check_output(
                        ['xdotool', *map(str, args)], env=environment, text=True,
                        stderr=subprocess.DEVNULL, timeout=4,
                    ).strip()

                def windows():
                    try:
                        return {xdo('getwindowname', wid): wid for wid in xdo('search', '--onlyvisible', '--pid', app.pid).splitlines()}
                    except subprocess.CalledProcessError:
                        return {}

                def wait_for(predicate, message, timeout=10):
                    deadline = time.monotonic() + timeout
                    while time.monotonic() < deadline:
                        if app.poll() is not None:
                            raise AssertionError('Preview exited: ' + (output / 'app.log').read_text())
                        if predicate():
                            return
                        time.sleep(.08)
                    raise AssertionError(message + '; ' + (output / 'app.log').read_text()[-2500:])

                def launch(page):
                    nonlocal app
                    app = subprocess.Popen(
                        [str(binary), '--settings-page', page, '--capture-dir', str(capture_dir), '--quit-after-ms', '120000'],
                        env=environment, stdout=app_log, stderr=app_log,
                    )
                    wait_for(lambda: len(windows()) == 2 and any('系统设置' in name for name in windows()), 'Native Settings did not map')
                    child = next(wid for name, wid in windows().items() if '系统设置' in name)
                    xdo('windowraise', child)
                    xdo('windowfocus', '--sync', child)
                    time.sleep(.8)
                    event('window-ready', page=page, window=child, pid=app.pid)
                    return child

                def start_recording():
                    nonlocal recorder, recorder_log, recording, recording_started
                    assert int(number) != 0 and server.poll() is None
                    assert int(xdo('getwindowpid', child)) == app.pid, 'Recorder window is not owned by the test process'
                    geometry = dict(line.split('=', 1) for line in xdo('getwindowgeometry', '--shell', child).splitlines())
                    x, y, width, height = (int(geometry[key]) for key in ('X', 'Y', 'WIDTH', 'HEIGHT'))
                    assert x >= 0 and y >= 0 and x + width <= 1280 and y + height <= 800
                    path = output / 'settings-scroll.mp4'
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
                    recording = {
                        'file': path.name, 'display': environment['DISPLAY'],
                        'window': child, 'owner_pid': app.pid,
                        'region': {'x': x, 'y': y, 'width': width, 'height': height},
                        'fps': 30, 'binary_sha256': binary_sha256, 'command': command,
                        'time_origin': 'video_seconds is monotonic host time since ffmpeg launch; encoder startup creates a small PTS offset',
                    }
                    event('recording-start', **{key: recording[key] for key in ('file', 'display', 'window', 'region')})
                    # Start the first interaction only after the encoder has
                    # opened the owned X11 input and written its MP4 header.
                    deadline = time.monotonic() + 5
                    while time.monotonic() < deadline:
                        if recorder.poll() is not None:
                            raise AssertionError('Recorder exited: ' + (output / 'recording.log').read_text())
                        if path.exists() and path.stat().st_size > 0:
                            break
                        time.sleep(.05)
                    else:
                        raise AssertionError('Recorder did not open its private X11 input')
                    time.sleep(.3)

                def stop_recording():
                    nonlocal recorder, recorder_log
                    if recorder is None:
                        return
                    event('recording-stop')
                    if recorder.poll() is None:
                        recorder.communicate(input=b'q\n', timeout=10)
                    assert recorder.returncode == 0, (output / 'recording.log').read_text()
                    recording['host_duration_seconds'] = round(time.monotonic() - recording_started, 4)
                    recording['bytes'] = (output / recording['file']).stat().st_size
                    assert recording['bytes'] > 1024, 'Recording is empty'
                    if shutil.which('ffprobe') is not None:
                        probe = subprocess.check_output([
                            'ffprobe', '-v', 'error', '-show_entries',
                            'format=duration:stream=codec_name,width,height,avg_frame_rate,nb_frames',
                            '-of', 'json', str(output / recording['file']),
                        ], text=True, timeout=10)
                        recording['video_metadata'] = json.loads(probe)
                        (output / 'video-probe.json').write_text(probe)
                    subprocess.run([
                        'ffmpeg', '-v', 'error', '-i', str(output / recording['file']), '-f', 'null', '-',
                    ], check=True, timeout=20, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                    recording['decode_verified'] = True
                    (output / 'recording.json').write_text(json.dumps(recording, indent=2))
                    recorder = None
                    recorder_log.close()
                    recorder_log = None
                    (output / 'README.md').write_text(
                        '# Settings scroll recording\n\n'
                        'Video: [settings-scroll.mp4](settings-scroll.mp4). '
                        'The same run also retains eleven native PNG captures and pixel/input assertions in [results.json](results.json).\n\n'
                        f'Frozen binary SHA256: `{binary_sha256}`.\n\n'
                        'Capture uses ffmpeg x11grab at 30 fps, H.264 CRF 18, with the pointer hidden. '
                        f'Only the owned Settings child window `{child}` on private Xvfb `{environment["DISPLAY"]}` '
                        f'is captured: x={recording["region"]["x"]}, y={recording["region"]["y"]}, '
                        f'width={recording["region"]["width"]}, height={recording["region"]["height"]}; '
                        'the complete command is recorded in [recording.json](recording.json). '
                        'The 801×625 client is padded with one black pixel at the right and bottom for YUV420. '
                        'Recording stops before this window is closed or restarted. No inherited display or real system bus is used.\n\n'
                        'The MP4 is decoded completely after recording to detect corrupt output. '
                        'When ffprobe is available, [video-probe.json](video-probe.json) contains its actual duration, frame count, codec, and dimensions.\n\n'
                        '[events.json](events.json) records each content/sidebar wheel event, click, and recording boundary. '
                        '[trace.json](trace.json) records each native screenshot. Both contain UTC, test elapsed seconds, '
                        'and elapsed host seconds from recorder launch (`video_seconds`). '
                        'These approximate video positions include ffmpeg startup latency; they are not frame-exact PTS. '
                        'Entries with null video_seconds are outside the Dock recording.\n\n'
                        'Replay the existing test and recording from `rust-teste/linux`:\n\n'
                        '```sh\npython3 tests/settings_scroll_ui.py --record\n```\n\n'
                        'The test preserves its existing scope: content/side scroll bands, sharp title/lights, '
                        'visible versus obscured input, sidebar restoration, and a working popup. '
                        'This video demonstrates the Linux implementation, not pixel parity with a Direct2D reference.\n'
                    )

                def move(x, y):
                    xdo('mousemove', '--window', child, x, y)

                def click(x, y):
                    move(x, y)
                    time.sleep(.08)
                    event('click', x=x, y=y)
                    xdo('click', '1')
                    time.sleep(.35)

                def wheel(x, y, count=1, upward=False):
                    move(x, y)
                    event('wheel', area='sidebar' if x < 247 else 'content', x=x, y=y, count=count, direction='up' if upward else 'down')
                    xdo('click', '--repeat', count, '--delay', '100', '4' if upward else '5')
                    move(795, 620)
                    time.sleep(1)

                def capture(name):
                    nonlocal sequence
                    sequence += 1
                    move(795, 620)
                    time.sleep(.12)
                    xdo('key', 'F12')
                    path = capture_dir / f'settings-{sequence:03}.png'
                    deadline = time.monotonic() + 10
                    while time.monotonic() < deadline:
                        try:
                            with Image.open(path) as image:
                                image.verify()
                            break
                        except (FileNotFoundError, OSError, SyntaxError):
                            time.sleep(.05)
                    else:
                        ImageGrab.grab(xdisplay=environment['DISPLAY']).save(output / 'failure-private-display.png')
                        raise AssertionError('Native screenshot did not complete: ' + str(path))
                    trace.append({'name': name, 'file': str(path.relative_to(output)), **timestamp()})
                    (output / 'trace.json').write_text(json.dumps(trace, ensure_ascii=False, indent=2))
                    return path

                def state():
                    return json.loads(state_path.read_text())

                child = launch('dock')
                if record:
                    start_recording()
                first = capture('dock-rest')
                assert Image.open(first).size == (801, 625)
                wheel(700, 400)
                one = capture('content-scroll-one-notch')
                checks['content_band_difference'] = difference(first, one, (335, 0, 780, 62))
                assert checks['content_band_difference'] > .08, 'Content under the toolbar did not affect its scroll band'
                checks['toolbar_ink_stable_fraction'] = stable_dark_ink(first, one, (330, 16, 500, 36))
                assert checks['toolbar_ink_stable_fraction'] > .85, 'Foreground toolbar ink moved or became blurred'
                # X11's wheel button is delivered by this eframe backend as
                # two line units, so each event moves 96 logical pixels.
                # First prove the magnification row now at y=64 still works.
                click(750, 64)
                wait_for(lambda: state().get('preferences', {}).get('ampliacao') == '1', 'Visible row below the toolbar was incorrectly blocked')
                capture('visible-row-below-toolbar-responds')
                click(750, 64)
                wait_for(lambda: state().get('preferences', {}).get('ampliacao') == '0', 'Magnification fixture did not reset')
                checks['visible_content_below_toolbar_responds'] = True
                wheel(700, 400, 4)
                capture('content-scroll-five-wheel-events')
                before = state()
                # Indicators is an enabled toggle at original y=510. With
                # 480 pixels of scroll its row is y=9..51, entirely behind
                # the 52-DIP toolbar, and its toggle center is y=30.
                click(750, 30)
                capture('toolbar-blank-click')
                assert state() == before, 'A content control behind the toolbar accepted input'
                checks['covered_content_click_inert'] = True

                before_side = capture('sidebar-before-scroll')
                wheel(110, 400)
                side = capture('sidebar-scroll-account-under-search')
                checks['sidebar_band_difference'] = difference(before_side, side, (70, 8, 230, 92))
                assert checks['sidebar_band_difference'] > .08, 'Sidebar account/list did not contribute to the scroll-edge scene'
                checks['traffic_lights_ink_stable_fraction'] = stable_colored_ink(before_side, side, (15, 19, 78, 30))
                assert checks['traffic_lights_ink_stable_fraction'] > .95, 'Window traffic lights were included in the moving scene'
                checks['sidebar_body_difference'] = difference(before_side, side, (10, 96, 235, 600))
                assert checks['sidebar_body_difference'] > 2, 'Sidebar did not scroll'
                wheel(110, 400, upward=True)
                restored = capture('sidebar-restored')
                checks['sidebar_restore_difference'] = difference(before_side, restored, (8, 8, 238, 600))
                assert checks['sidebar_restore_difference'] < .8, 'Sidebar scene retained old pixels after returning to its initial offset'

                stop_recording()
                app.terminate()
                app.wait(timeout=3)
                capture_dir = output / 'central'
                capture_dir.mkdir()
                sequence = 0
                child = launch('central')
                central = capture('control-center-rest')
                click(740, 119)
                popup = capture('wifi-popup-outside-scene')
                checks['popup_difference'] = difference(central, popup, (570, 138, 785, 208))
                assert checks['popup_difference'] > 1, 'Popup did not render above the settings scene'
                click(710, 184)
                wait_for(lambda: state().get('preferences', {}).get('barra_wifi') == '0', 'Unblurred popup did not accept its option')
                capture('wifi-popup-option-applied')
                checks['popup_selection_applied'] = True
                saved = state()
                assert saved['pins'] == [] and saved['control_layout'] == []
                assert saved['future_owner'] == initial['future_owner']
                assert saved['preferences']['test_unknown'] == 'keep'
                assert saved['preferences']['ampliacao'] == '0'
                app_log.flush()
                log = (output / 'app.log').read_text()
                assert 'GL error' not in log and 'panicked' not in log, log
                (output / 'state-final.json').write_text(json.dumps(saved, ensure_ascii=False, indent=2))
                (output / 'results.json').write_text(json.dumps({
                    'status': 'passed', 'binary_sha256': binary_sha256,
                    'scope': 'Tahoe Settings content/sidebar scroll scene; fixed chrome; clipped input; popup overlay',
                    'native_screenshots': len(trace), 'checks': checks,
                    'recording': recording,
                    'limitations': 'No Windows reference capture; shader mask/Gaussian numerical validation is separate. Scale 1 only.',
                }, indent=2))
                print('PASS:', json.dumps(checks), flush=True)
                print('Evidence:', output, flush=True)
            finally:
                os.close(reader)
                if recorder is not None and recorder.poll() is None:
                    try:
                        recorder.communicate(input=b'q\n', timeout=5)
                    except subprocess.TimeoutExpired:
                        recorder.kill()
                        recorder.wait(timeout=3)
                if recorder_log is not None:
                    recorder_log.close()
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
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/settings-scroll-ui')
    parser.add_argument('--record', action='store_true', help='Record only the owned Settings window on the private Xvfb using ffmpeg')
    parser.add_argument('--isolated', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.isolated:
        run_isolated(args.output, args.record)
        return
    args.output.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    command = [
        'dbus-run-session', '--', sys.executable, str(Path(__file__).resolve()), '--isolated', '--output', str(output),
    ]
    if args.record:
        command.append('--record')
    subprocess.run(command, check=True, timeout=180)


if __name__ == '__main__':
    main()
