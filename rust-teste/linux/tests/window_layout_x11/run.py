#!/usr/bin/env python3
"""Independent owned Xvfb/KWin execution/readback of all original layout IDs.

Does not capture screenshots or run GL. Never uses inherited DISPLAY, HOME,
D-Bus or user configuration. Building the probe does not run this fixture.
"""
import argparse
import ctypes as C
import ctypes.util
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

PROJECT = Path(__file__).resolve().parents[2]


def sha(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def stop(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


def wait(predicate, label, timeout=5):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if predicate():
            return
        time.sleep(.025)
    raise AssertionError(label)


class X11:
    def __init__(self, display):
        assert display.startswith(':') and display.split('.')[0] != ':0'
        self.x = C.CDLL(ctypes.util.find_library('X11'))
        signatures = {
            'XOpenDisplay': ([C.c_char_p], C.c_void_p),
            'XDefaultRootWindow': ([C.c_void_p], C.c_ulong),
            'XInternAtom': ([C.c_void_p, C.c_char_p, C.c_int], C.c_ulong),
            'XCreateSimpleWindow': ([C.c_void_p, C.c_ulong, C.c_int, C.c_int, C.c_uint, C.c_uint, C.c_uint, C.c_ulong, C.c_ulong], C.c_ulong),
            'XChangeProperty': ([C.c_void_p, C.c_ulong, C.c_ulong, C.c_ulong, C.c_int, C.c_int, C.POINTER(C.c_ubyte), C.c_int], C.c_int),
            'XGetWindowProperty': ([C.c_void_p, C.c_ulong, C.c_ulong, C.c_long, C.c_long, C.c_int, C.c_ulong, C.POINTER(C.c_ulong), C.POINTER(C.c_int), C.POINTER(C.c_ulong), C.POINTER(C.c_ulong), C.POINTER(C.POINTER(C.c_ubyte))], C.c_int),
            'XGetGeometry': ([C.c_void_p, C.c_ulong, C.POINTER(C.c_ulong), C.POINTER(C.c_int), C.POINTER(C.c_int), C.POINTER(C.c_uint), C.POINTER(C.c_uint), C.POINTER(C.c_uint), C.POINTER(C.c_uint)], C.c_int),
            'XTranslateCoordinates': ([C.c_void_p, C.c_ulong, C.c_ulong, C.c_int, C.c_int, C.POINTER(C.c_int), C.POINTER(C.c_int), C.POINTER(C.c_ulong)], C.c_int),
            'XMapWindow': ([C.c_void_p, C.c_ulong], C.c_int),
            'XUnmapWindow': ([C.c_void_p, C.c_ulong], C.c_int),
            'XSync': ([C.c_void_p, C.c_int], C.c_int),
            'XFree': ([C.c_void_p], C.c_int),
            'XCloseDisplay': ([C.c_void_p], C.c_int),
        }
        for name, (args, result) in signatures.items():
            method = getattr(self.x, name)
            method.argtypes, method.restype = args, result
        self.d = self.x.XOpenDisplay(display.encode())
        assert self.d, 'owned display connection failed'
        self.root = self.x.XDefaultRootWindow(self.d)

    def atom(self, name):
        return self.x.XInternAtom(self.d, name.encode(), 0)

    def set(self, window, name, kind, value):
        if isinstance(value, bytes):
            data, width = (C.c_ubyte * len(value)).from_buffer_copy(value), 8
        else:
            data, width = (C.c_ulong * len(value))(*value), 32
        self.x.XChangeProperty(self.d, window, self.atom(name), self.atom(kind), width, 0,
                               C.cast(data, C.POINTER(C.c_ubyte)), len(value))
        self.x.XSync(self.d, 0)

    def get(self, window, name):
        kind, width, length, remaining = C.c_ulong(), C.c_int(), C.c_ulong(), C.c_ulong()
        data = C.POINTER(C.c_ubyte)()
        assert self.x.XGetWindowProperty(self.d, window, self.atom(name), 0, 4096, 0, 0,
                                        C.byref(kind), C.byref(width), C.byref(length), C.byref(remaining), C.byref(data)) == 0
        if not data:
            return []
        try:
            assert remaining.value == 0
            if width.value == 32:
                return list(C.cast(data, C.POINTER(C.c_ulong))[:length.value])
            return C.string_at(data, length.value)
        finally:
            self.x.XFree(data)

    def client(self, window):
        root, x, y = C.c_ulong(), C.c_int(), C.c_int()
        w, h, border, depth = (C.c_uint() for _ in range(4))
        assert self.x.XGetGeometry(self.d, window, C.byref(root), C.byref(x), C.byref(y),
                                   C.byref(w), C.byref(h), C.byref(border), C.byref(depth))
        child = C.c_ulong()
        assert self.x.XTranslateCoordinates(self.d, window, self.root, 0, 0, C.byref(x), C.byref(y), C.byref(child))
        return [x.value, y.value, x.value + w.value, y.value + h.value]

    def visible(self, window):
        l, t, r, b = self.client(window)
        f = self.get(window, '_NET_FRAME_EXTENTS') or [0] * 4
        c = self.get(window, '_GTK_FRAME_EXTENTS') or [0] * 4
        return [l - f[0] + c[0], t - f[2] + c[2], r + f[1] - c[1], b + f[3] - c[3]]

    def create(self, name, index, type_='NORMAL', transient=None, fixed=False, pid=None):
        window = self.x.XCreateSimpleWindow(self.d, self.root, 120 + index * 30, 100 + index * 25, 360, 240, 0, 0, 0x426580)
        self.set(window, 'WM_CLASS', 'STRING', b'layout-fixture\0WacOSLayoutFixture\0')
        self.set(window, '_NET_WM_NAME', 'UTF8_STRING', name.encode())
        self.set(window, 'WM_NAME', 'STRING', name.encode())
        self.set(window, '_NET_WM_PID', 'CARDINAL', [pid or os.getpid()])
        self.set(window, '_NET_WM_WINDOW_TYPE', 'ATOM', [self.atom('_NET_WM_WINDOW_TYPE_' + type_)])
        self.set(window, 'WM_HINTS', 'WM_HINTS', [1, 1, 0, 0, 0, 0, 0, 0, 0])
        if transient:
            self.set(window, 'WM_TRANSIENT_FOR', 'WINDOW', [transient])
        if fixed:
            self.set(window, 'WM_NORMAL_HINTS', 'WM_SIZE_HINTS', [48, 0, 0, 0, 0, 360, 240, 360, 240] + [0] * 9)
        self.x.XMapWindow(self.d, window)
        self.x.XSync(self.d, 0)
        return window


def expected(action, work, monitor, current):
    # Independent transcription of verde.rs::executar; no production geometry
    # result is used as the expected rectangle.
    l, t, r, b = work
    cx, cy = int((l + r) / 2), int((t + b) / 2)
    left, right = [l, t, cx, b], [cx, t, r, b]
    tl, tr, bl, br = [l, t, cx, cy], [cx, t, r, cy], [l, cy, cx, b], [cx, cy, r, b]
    cases = {1: [work], 10: [left], 11: [right], 12: [[l, t, r, cy]], 13: [[l, cy, r, b]],
             20: [tl], 21: [tr], 22: [bl], 23: [br], 30: [left, right], 31: [left, tr, br],
             32: [tl, tr, bl, br], 33: [right, left], 34: [right, tl, bl], 40: [work],
             41: [[monitor[0], t, cx, b]], 42: [[cx, t, monitor[2], b]]}
    if action == 2:
        w, h = min(current[2] - current[0], r - l), min(current[3] - current[1], b - t)
        x, y = cx - w // 2, cy - h // 2
        return [[x, y, x + w, y + h]]
    return cases[action]


def inside(args):
    output = args.output
    result = {'passed': False, 'checks': [], 'events': [], 'native_execution': True,
              'binary_sha256': sha(args.binary), 'source_sha256': sha(PROJECT / 'src/window_layout_x11.rs')}
    processes, logs, x = [], [], None
    try:
        with tempfile.TemporaryDirectory(prefix='layout-native-') as name:
            temporary = Path(name)
            config, runtime = temporary / 'config', temporary / 'runtime'
            config.mkdir()
            runtime.mkdir(mode=0o700)
            (config / 'kwinrc').write_text('[Compositing]\nEnabled=false\n[Windows]\nFocusPolicy=ClickToFocus\n')
            env = dict(os.environ, XDG_CONFIG_HOME=str(config), XDG_RUNTIME_DIR=str(runtime),
                       XDG_CACHE_HOME=str(temporary / 'cache'), XDG_DATA_HOME=str(temporary / 'data'),
                       XDG_DATA_DIRS=str(temporary / 'empty'), XDG_SESSION_TYPE='x11',
                       KWIN_COMPOSE='N', QT_QPA_PLATFORM='xcb', WACOS_LAYOUT_TEST_PRIVATE='1',
                       DBUS_SYSTEM_BUS_ADDRESS='unix:path=' + str(runtime / 'no-system-bus'))
            for key in ('DISPLAY', 'WAYLAND_DISPLAY', 'XAUTHORITY'):
                env.pop(key, None)
            rd, wr = os.pipe()
            log = (output / 'xvfb.log').open('w'); logs.append(log)
            processes.append(subprocess.Popen(['Xvfb', '-displayfd', str(wr), '-screen', '0', '1280x800x24', '-nolisten', 'tcp'],
                                               pass_fds=(wr,), env=env, stdout=log, stderr=log))
            os.close(wr)
            try:
                assert select.select([rd], [], [], 5)[0], 'private Xvfb startup timed out'
                number = os.read(rd, 64).decode().strip()
            finally:
                os.close(rd)
            assert number.isdigit() and int(number) != 0
            env['DISPLAY'] = ':' + number
            result['display'] = env['DISPLAY']
            x = X11(env['DISPLAY'])
            log = (output / 'kwin.log').open('w'); logs.append(log)
            processes.append(subprocess.Popen(['kwin_x11', '--replace'], env=env, stdout=log, stderr=log))
            wait(lambda: bool(x.get(x.root, '_NET_SUPPORTING_WM_CHECK')), 'owned KWin did not initialize')
            log = (output / 'probe.log').open('w'); logs.append(log)
            probe = subprocess.Popen([str(args.binary)], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True)
            processes.append(probe)

            def request(value):
                probe.stdin.write(json.dumps(value) + '\n'); probe.stdin.flush()
                assert select.select([probe.stdout], [], [], 14)[0], 'probe response deadline'
                response = json.loads(probe.stdout.readline())
                result['events'].append({'request': value, 'response': response, 'time': time.monotonic()})
                return response

            def check(name, condition, detail=None):
                result['checks'].append({'name': name, 'passed': bool(condition), 'detail': detail})
                assert condition, name + ': ' + repr(detail)

            def xdo(*values):
                return subprocess.check_output(['xdotool', *map(str, values)], env=env, text=True, timeout=5).strip()

            normal = [x.create('layout-' + str(i), i, pid=probe.pid if i == 1 else None)
                      for i in range(4)]
            # normal[1] shares the backend PID exactly, like the built-in Finder.
            # Role windows use that same PID; filtering must distinguish them.
            target = normal[0]
            utility = x.create('utility-excluded', 5, 'UTILITY')
            transient = x.create('transient-excluded', 6, transient=target)
            hidden = x.create('minimized-excluded', 7)
            role = x.create('WacOS Linux', 8, pid=probe.pid)
            dock = x.create('strut-fixture', 9, 'DOCK')
            x.set(dock, '_NET_WM_STRUT_PARTIAL', 'CARDINAL', [0, 0, 24, 0, 0, 0, 0, 0, 0, 1279, 0, 0])
            wait(lambda: len(x.get(x.root, '_NET_CLIENT_LIST')) >= 9, 'fixture clients not managed')
            xdo('windowminimize', hidden)
            wait(lambda: (x.get(hidden, 'WM_STATE') or [0])[0] == 3, 'fixture did not minimize')
            wait(lambda: x.get(x.root, '_NET_WORKAREA')[:4] == [0, 24, 1280, 776], 'actual strut workarea not published')
            excluded = [utility, transient, hidden, role, dock]
            work, monitor = [0, 24, 1280, 800], [0, 0, 1280, 800]

            def query(window=target, title='layout-0', pid=os.getpid()):
                l, t, r, b = x.client(window)
                return request({'command': 'context', 'pid': pid, 'title': title,
                                'left': l, 'top': t, 'right': r, 'bottom': b,
                                'pointer_x': l + 65, 'pointer_y': t + 15})

            def reset():
                for index, window in enumerate(normal):
                    subprocess.run(['wmctrl', '-ir', hex(window), '-b', 'remove,maximized_vert,maximized_horz'], env=env, check=True, timeout=5)
                    xdo('windowsize', window, 360, 240)
                    xdo('windowmove', window, 120 + index * 50, 100 + index * 35)
                    xdo('windowraise', window)
                time.sleep(.15)

            for action in [1, 2, 10, 11, 12, 13, 20, 21, 22, 23, 30, 31, 32, 33, 34, 40, 41, 42]:
                reset()
                before = {wid: x.visible(wid) for wid in normal + excluded}
                stack = x.get(x.root, '_NET_CLIENT_LIST_STACKING')
                candidates = [wid for wid in reversed(stack) if wid in normal and wid != target]
                positions = expected(action, work, monitor, before[target])
                expected_ids = [target] + candidates[:len(positions) - 1]
                q = query()
                check(f'action-{action}-context', q.get('ok') and q['context']['target_workarea'] == work, q)
                response = request({'command': 'execute', 'action': action})
                check(f'action-{action}-result', response.get('ok') and response['outcome']['success'], response)
                actual = {wid: x.visible(wid) for wid in normal + excluded}
                check(f'action-{action}-independent-placement',
                      [actual[wid] for wid in expected_ids] == positions, {'ids': expected_ids, 'actual': actual, 'expected': positions})
                check(f'action-{action}-excluded-and-unselected',
                      all(actual[wid] == before[wid] for wid in before if wid not in expected_ids), actual)
                check(f'action-{action}-target-active', x.get(x.root, '_NET_ACTIVE_WINDOW') == [target])

            # A maximized starting window must be restored before half placement.
            reset(); query(); response = request({'command': 'execute', 'action': 40})
            check('maximize-seed', response.get('ok') and response['outcome']['success'])
            query(); response = request({'command': 'execute', 'action': 10})
            check('unmaximize-before-place', response.get('ok') and response['outcome']['success']
                  and x.visible(target) == [0, 24, 640, 800]
                  and x.atom('_NET_WM_STATE_MAXIMIZED_HORZ') not in x.get(target, '_NET_WM_STATE'), response)

            # Identity must fail *before* mutation, not merely report readback.
            reset(); query(); before = {wid: x.visible(wid) for wid in normal}
            x.set(target, '_NET_WM_NAME', 'UTF8_STRING', b'changed-between-context-and-click')
            response = request({'command': 'execute', 'action': 32})
            check('stale-title-rejected-no-move', not response.get('ok') and all(x.visible(wid) == value for wid, value in before.items()), response)
            x.set(target, '_NET_WM_NAME', 'UTF8_STRING', b'layout-0')
            query(); x.set(target, 'WM_CLASS', 'STRING', b'changed\0DifferentClass\0')
            response = request({'command': 'execute', 'action': 10})
            check('stale-class-rejected-no-move', not response.get('ok') and x.visible(target) == before[target], response)
            x.set(target, 'WM_CLASS', 'STRING', b'layout-fixture\0WacOSLayoutFixture\0')

            fixed = x.create('fixed-size', 10, fixed=True)
            wait(lambda: fixed in x.get(x.root, '_NET_CLIENT_LIST'), 'fixed client not managed')
            query(fixed, 'fixed-size'); response = request({'command': 'execute', 'action': 10})
            check('constraint-never-fake-success', response.get('ok') and not response['outcome']['success']
                  and response['outcome']['placements'][0]['error']
                  and response['outcome']['placements'][0]['observed'] == x.visible(fixed), response)
            x.x.XUnmapWindow(x.d, fixed)
            for window in normal[2:]:
                x.x.XUnmapWindow(x.d, window)
            x.x.XSync(x.d, 0)
            wait(lambda: all(w not in x.get(x.root, '_NET_CLIENT_LIST') for w in normal[2:]), 'candidate withdrawal did not settle')
            query(); response = request({'command': 'execute', 'action': 32})
            check('candidate-shortage-preserves-source-slots', response.get('ok') and response['outcome']['success']
                  and len(response['outcome']['placements']) == 2
                  and x.visible(target) == [0, 24, 640, 412] and x.visible(normal[1]) == [640, 24, 1280, 412], response)
            result['passed'] = True
    except Exception as error:
        result['error'] = str(error)
    finally:
        if x is not None:
            x.x.XCloseDisplay(x.d)
        for process in reversed(processes):
            stop(process)
        for log in logs:
            log.close()
        (output / 'results.json').write_text(json.dumps(result, indent=2, ensure_ascii=False))
    print(json.dumps({'passed': result['passed'], 'checks': len(result['checks']), 'output': str(output)}))
    return 0 if result['passed'] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, default=PROJECT / 'artifacts/window-layout-x11-build/debug/window-layout-probe')
    parser.add_argument('--output', type=Path)
    parser.add_argument('--inside', action='store_true')
    args = parser.parse_args()
    if args.inside:
        return inside(args)
    output_base = PROJECT / 'artifacts/window-layout-native'
    output_base.mkdir(parents=True, exist_ok=True)
    args.output = (args.output or Path(tempfile.mkdtemp(prefix='run-', dir=output_base))).resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    frozen = args.output / 'window-layout-probe'
    shutil.copy2(args.binary, frozen)
    with tempfile.TemporaryDirectory(prefix='layout-private-home-') as name:
        private = Path(name)
        runtime = private / 'runtime'
        runtime.mkdir(mode=0o700)
        for directory in ('config', 'data', 'cache', 'empty-services'):
            (private / directory).mkdir()
        # No standard_session_servicedirs/include: no desktop portals, GVfs,
        # notification daemon, user systemd, or other host service activation.
        bus_config = private / 'bus.conf'
        bus_config.write_text('<busconfig><type>session</type>'
            f'<listen>unix:tmpdir={runtime}</listen><auth>EXTERNAL</auth>'
            '<policy context="default"><allow send_destination="*"/>'
            '<allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
        shutil.copy2(bus_config, args.output / 'private-bus.conf')
        env = dict(os.environ, HOME=name, XDG_CONFIG_HOME=str(Path(name) / 'config'),
                   XDG_DATA_HOME=str(private / 'data'), XDG_CACHE_HOME=str(private / 'cache'),
                   XDG_DATA_DIRS=str(private / 'empty-services'), XDG_RUNTIME_DIR=str(runtime),
                   DBUS_SYSTEM_BUS_ADDRESS='unix:path=' + str(runtime / 'no-system-bus'))
        for key in ('DISPLAY', 'WAYLAND_DISPLAY', 'DBUS_SESSION_BUS_ADDRESS', 'XAUTHORITY',
                    'DBUS_STARTER_ADDRESS', 'DBUS_STARTER_BUS_TYPE', 'SESSION_MANAGER'):
            env.pop(key, None)
        return subprocess.call(['dbus-run-session', '--config-file=' + str(bus_config), '--',
                                sys.executable, str(Path(__file__).resolve()),
                                '--inside', '--binary', str(frozen), '--output', str(args.output)], env=env)


if __name__ == '__main__':
    raise SystemExit(main())
