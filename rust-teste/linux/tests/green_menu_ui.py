#!/usr/bin/env python3
"""Real Settings green-menu input/geometry checks on an owned X11 desktop.

Never builds, touches DISPLAY=:0, or uses the caller's session bus/HOME. The
private namespace/desktop scaffold follows traffic_lights_ui; observations use
DockObservation from dock_native_ui. Pixels are real X11 screen reads, not F12
repaints. Alt checks establish changed/restored source regions, not pixel parity.
"""
import argparse
import ctypes as C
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
from PIL import ImageGrab

from traffic_lights_ui import active_ready, save, sha, stop
from dock_native_ui import DockObservation
from green_menu_first_visible import PassiveFirstVisible

PROJECT = Path(__file__).resolve().parents[1]
MAIN = 'WacOS Layout Menu'
SUB = 'WacOS Layout Fullscreen'
SCREEN = (1920, 1080)
SHADOW = 24
GREEN = (69, 25)
HELPERS = ('traffic_lights_ui.py', 'dock_native_ui.py', 'genie_native_ui.py',
           'genie_restored_body.py', 'finder_trash_restore.py', 'green_menu_first_visible.py')


def stable_capture_submission(rows, *, key, since_utc_us, native_geometry,
                              included_ancestor, excluded_ancestor, blur_physical,
                              absent_ancestors=()):
    """Require fresh, byte-identical actual backdrops and their real upload.

    stable_count is measured by the product worker with whole-RGBA equality;
    this gate neither substitutes image tolerances nor infers presentation from
    a CPU timestamp. A late material submission from a changed/older sequence
    cannot satisfy the current capture's readiness.
    """
    expected_size = [native_geometry[2] + 144, native_geometry[3] + 144]
    expected_origin = [native_geometry[0] - 72, native_geometry[1] - 72]
    fresh = [row for row in rows if row.get('key') == key and row.get('utc_us', 0) >= since_utc_us]
    consecutive = []
    for row in fresh:
        if row.get('kind') != 'LAYOUT_BACKDROP':
            continue
        count = row.get('stable_count')
        valid = (row.get('ok') is True and type(count) is int and count >= 0
                 and row.get('size') == expected_size and row.get('origin') == expected_origin
                 and included_ancestor in row.get('captured_windows', [])
                 and included_ancestor not in row.get('excluded_windows', [])
                 and not any(window in row.get('captured_windows', []) for window in absent_ancestors)
                 and excluded_ancestor in row.get('excluded_windows', []))
        if not valid:
            consecutive = []
            continue
        if consecutive:
            if row['utc_us'] <= consecutive[-1]['utc_us']:
                consecutive = []
                continue
            if count != consecutive[-1]['stable_count'] + 1:
                consecutive = []
        consecutive.append(row)
    # Require at least three genuinely new sample timestamps and two trailing
    # counts >=2 increasing by one. Old high counts alone are not readiness.
    qualified = next((index for index in range(2, len(consecutive))
                      if consecutive[index - 1]['stable_count'] >= 2
                      and consecutive[index]['stable_count'] >= 2), None)
    if qualified is None:
        return None
    uploaded_samples = {row['utc_us']: row for row in consecutive[qualified:]}
    row = next((row for row in reversed(fresh) if row.get('kind') == 'LAYOUT_MATERIAL'), None)
    if (row is not None and row.get('ok') is True
            and row.get('source_size') == expected_size and row.get('blur_physical') == blur_physical
            and row.get('opacity') == 1.0 and row.get('backdrop_utc_us') in uploaded_samples
            and row['utc_us'] >= row['backdrop_utc_us']):
        return {'fresh_samples': consecutive, 'qualified_sample_utc_us': consecutive[qualified]['utc_us'],
                'uploaded_sample': uploaded_samples[row['backdrop_utc_us']], 'submitted': row}
    return None


class WorkareaPanel:
    """A real fixture-owned dock; only KWin may publish the root workarea.

    This XID belongs to the observation connection and Python PID, not the
    application under test. Its client properties are set before mapping, as
    in window_layout_x11/run.py. No root property is written by this helper.
    """
    title = 'Green menu fixture workarea panel'
    wm_class = 'green-menu-panel\0GreenMenuFixturePanel\0'

    def __init__(self, observer):
        self.observer = observer
        self.window = None
        signatures = {
            'XCreateSimpleWindow': ([C.c_void_p, C.c_ulong, C.c_int, C.c_int, C.c_uint,
                                    C.c_uint, C.c_uint, C.c_ulong, C.c_ulong], C.c_ulong),
            'XChangeProperty': ([C.c_void_p, C.c_ulong, C.c_ulong, C.c_ulong, C.c_int,
                                C.c_int, C.POINTER(C.c_ubyte), C.c_int], C.c_int),
            'XMapWindow': ([C.c_void_p, C.c_ulong], C.c_int),
            'XDestroyWindow': ([C.c_void_p, C.c_ulong], C.c_int),
            'XSync': ([C.c_void_p, C.c_int], C.c_int),
        }
        for name, (arguments, returns) in signatures.items():
            method = getattr(observer.lib, name)
            method.argtypes, method.restype = arguments, returns
        try:
            self.window = int(observer.lib.XCreateSimpleWindow(
                observer.display, observer.root, 0, 0, SCREEN[0], 24, 0, 0, 0x202630))
            assert self.window and self.window != observer.root, 'Could not create owned fixture panel'
            self._set('WM_CLASS', 'STRING', self.wm_class.encode())
            self._set('_NET_WM_NAME', 'UTF8_STRING', self.title.encode())
            self._set('WM_NAME', 'STRING', self.title.encode())
            self._set('_NET_WM_PID', 'CARDINAL', [os.getpid()])
            self._set('_NET_WM_WINDOW_TYPE', 'ATOM', [observer.atom('_NET_WM_WINDOW_TYPE_DOCK')])
            self._set('_NET_WM_DESKTOP', 'CARDINAL', [0xffffffff])
            # InputHint false: this setup client must never take menu/app focus.
            self._set('WM_HINTS', 'WM_HINTS', [1, 0, 0, 0, 0, 0, 0, 0, 0])
            self._set('WM_NORMAL_HINTS', 'WM_SIZE_HINTS',
                      [48, 0, 0, 0, 0, SCREEN[0], 24, SCREEN[0], 24] + [0] * 9)
            self._set('_NET_WM_STRUT', 'CARDINAL', [0, 0, 24, 0])
            self._set('_NET_WM_STRUT_PARTIAL', 'CARDINAL',
                      [0, 0, 24, 0, 0, 0, 0, 0, 0, SCREEN[0] - 1, 0, 0])
            observer.lib.XMapWindow(observer.display, self.window)
            observer.lib.XSync(observer.display, 0)
        except BaseException:
            self.close()
            raise

    def _set(self, name, kind, value):
        x = self.observer
        assert self.window and self.window != x.root
        if isinstance(value, bytes):
            data, width = (C.c_ubyte * len(value)).from_buffer_copy(value), 8
        else:
            # Xlib format=32 consumes native unsigned longs, including on LP64.
            data, width = (C.c_ulong * len(value))(*value), 32
        x.lib.XChangeProperty(x.display, self.window, x.atom(name), x.atom(kind),
                              width, 0, C.cast(data, C.POINTER(C.c_ubyte)), len(value))

    def close(self):
        if self.window:
            # This XID was created on this still-open connection and has not
            # previously been destroyed. XCloseDisplay is the final fallback.
            self.observer.lib.XDestroyWindow(self.observer.display, self.window)
            self.observer.lib.XSync(self.observer.display, 0)
            self.window = None


def inside():
    global SCREEN
    root = Path('/fixture')
    assert os.environ.get('WACOS_TRASH_TEST_ROOT') == str(root)
    assert os.environ.get('HOME') == '/fixture/home'
    assert '/fixture/runtime/' in os.environ['DBUS_SESSION_BUS_ADDRESS']
    output = root / 'evidence'
    output.mkdir()
    result = {'passed': False, 'checks': {}, 'events': [], 'captures': [],
              **json.loads((root / 'launch.json').read_text())}
    if result.get('zoom_motion_enabled'):
        SCREEN = (1440, 900)
    server = wm = app = x = panel = None
    display = None
    zero_guard = None
    epoch = time.monotonic()
    settings = root_window = None
    app_log = None
    first_visible = None
    opening_counts = {}

    def arm_first_visible(title, size, label, kind):
        nonlocal first_visible
        assert first_visible is None, 'Previous first-visible stream was not finalized'
        first_visible = PassiveFirstVisible(display, app.pid, title, size, label,
            output / 'first-visible' / label, kind=kind)
        event('first_visible_armed', label=label, title=title,
              before_input=True, observer='independent X11 connection')

    def finish_first_visible(reference=None, native=None, source_ready=None):
        nonlocal first_visible
        if first_visible is None:
            return None
        recorder, first_visible = first_visible, None
        evidence = recorder.finish(reference, native, source_ready)
        result.setdefault('first_visible_openings', []).append({
            'label': recorder.label, 'passed': evidence['passed'],
            'path': 'first-visible/' + recorder.label + '/results.json',
            'comparison': evidence['comparison']})
        event('first_visible_complete', **result['first_visible_openings'][-1])
        return evidence

    def event(kind, **data):
        result['events'].append({'event': kind, 'seconds': time.monotonic() - epoch,
                                 'utc': datetime.now(timezone.utc).isoformat(), **data})
        save(output / 'events.json', result['events'])

    def run(*args):
        return subprocess.check_output(list(map(str, args)), text=True,
                                       stderr=subprocess.DEVNULL, timeout=8).strip()

    def xdo(*args):
        assert display and display != ':0' and os.environ.get('DISPLAY') == display
        before = time.monotonic()
        value = run('xdotool', *args)
        event('input', command=list(map(str, args)), started=before - epoch,
              finished=time.monotonic() - epoch)
        return value

    def wait(predicate, message, timeout=12):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if app is not None and app.poll() is not None:
                raise AssertionError('Application exited: ' + message)
            answer = predicate()
            if answer:
                return answer
            time.sleep(.03)
        raise AssertionError(message)

    def owned(wid):
        assert x.property(wid, '_NET_WM_PID') == [app.pid], 'Refusing mutation of unowned XID'
        return wid

    def geometry(wid):
        rect = x.root_geometry(wid)
        assert rect is not None, 'Native geometry unavailable'
        return rect

    def mapped():
        return {wid: title for wid, title in x.named_windows(app.pid).items()
                if (x.attributes(wid) or {}).get('map_state') == 2}

    def menus():
        return {title: wid for wid, title in mapped().items() if title in (MAIN, SUB)}

    def focus():
        return {'active': (x.property(x.root, '_NET_ACTIVE_WINDOW') or [None])[0],
                'input': x.input_focus()}

    def pointer():
        values = dict(line.split('=', 1) for line in run('xdotool', 'getmouselocation', '--shell').splitlines())
        return {key: int(values[key]) for key in ('X', 'Y', 'SCREEN', 'WINDOW')}

    def move(wid, local):
        owned(wid)
        rect = geometry(wid)
        point = [rect[0] + int(local[0]), rect[1] + int(local[1])]
        before = time.monotonic()
        xdo('mousemove', *point)
        after = time.monotonic()
        observed = pointer()
        assert [observed['X'], observed['Y']] == point, 'X server pointer did not reach requested point'
        event('pointer_verified', window=wid, geometry=rect, local=list(local),
              root=observed, before=before - epoch, after=after - epoch)
        return before, after

    def activate(wid):
        xdo('windowactivate', '--sync', owned(wid))
        wait(lambda: focus()['input']['window'] == wid, 'Owned target did not receive input focus')

    def key(wid, *keys):
        owned(wid)
        assert focus()['input']['window'] == wid, 'Keyboard target is not the real focused owned window'
        xdo('key', *keys)

    def no_menus_until(deadline, label, observation_boundary=None):
        samples = []
        while time.monotonic() < deadline:
            before = time.monotonic()
            observed = menus()
            after = time.monotonic()
            eligible = observation_boundary is None or after <= observation_boundary
            samples.append({'start': before - epoch, 'end': after - epoch, 'menus': observed,
                            'within_observation_boundary': eligible})
            # An X query spanning the real 650ms boundary cannot prove an early
            # map. Preserve that sample without classifying its late reply as
            # early; open_menu still requires >=3 complete pre-boundary reads.
            if eligible:
                assert not observed, label + ': menu mapped during forbidden interval'
            time.sleep(.02)
        event('absence_samples', label=label, samples=samples)
        assert samples, 'No actual native observation before deadline'
        return samples

    def wait_menu(title, native_size, timeout=8):
        def ready():
            wid = menus().get(title)
            if wid is None:
                return None
            rect = geometry(wid)
            if rect[2:] != list(native_size):
                return None
            return wid
        wid = wait(ready, title + ' did not map with exact source dimensions', timeout)
        assert x.property(wid, '_NET_WM_PID') == [app.pid]
        # Production must install/read back this body-only ShapeInput before
        # making the transparent native client visible. Inspect the first
        # mapped observation; do not wait for an initially unsafe shape to heal.
        expected_input = [[SHADOW, SHADOW, native_size[0] - 2 * SHADOW,
                           native_size[1] - 2 * SHADOW]]
        actual_input = x.input_rectangles(wid)
        event('menu_mapped', title=title, window=wid, geometry=geometry(wid),
              protocol=x.protocol(wid), focus=focus(), input_rectangles=actual_input,
              expected_input_rectangles=expected_input)
        assert actual_input == expected_input, 'Mapped menu input includes shadow or differs from source body'
        return wid

    def no_menus(message):
        wait(lambda: not menus(), message, 5)
        event('menus_closed', reason=message, focus=focus())

    def screen_crop(wid):
        before, focus_before = geometry(wid), focus()
        picture = ImageGrab.grab(xdisplay=display).convert('RGB')
        after, focus_after = geometry(wid), focus()
        if before != after or focus_before != focus_after:
            return None
        left, top, width, height = before
        assert 0 <= left and 0 <= top and left + width <= SCREEN[0] and top + height <= SCREEN[1]
        image = picture.crop((left, top, left + width, top + height))
        return image, before, focus_after

    def capture(wid, name, predicate=None, stable_rect=None, *, included_client=None, absent_clients=()):
        started_utc_us = time.time_ns() // 1000
        title = mapped().get(wid)
        source_ready = None
        if title in (MAIN, SUB):
            source_ready = stable_material_evidence(wid, name, title, started_utc_us,
                                                   included_client, absent_clients)
        deadline = time.monotonic() + 12
        previous = None
        observations = []
        while time.monotonic() < deadline:
            captured = screen_crop(wid)
            if captured is None:
                continue
            image, rect, focused = captured
            pixels = np.asarray(image).astype(np.int16)
            ready = predicate(pixels) if predicate else True
            crop = pixels if stable_rect is None else pixels[stable_rect[1]:stable_rect[3], stable_rect[0]:stable_rect[2]]
            stable = previous is not None and previous.shape == crop.shape and np.array_equal(previous, crop)
            observations.append({'seconds': time.monotonic() - epoch, 'ready': bool(ready), 'stable': stable})
            if ready and stable:
                # Stop independent native/image sampling before ANY PNG work.
                # Its first observed frame is retained even if it fails; this
                # new scope does not turn a later stable frame into first-frame
                # evidence or interrupt the existing fourteen checks.
                if first_visible is not None and title == first_visible.title:
                    finish_first_visible(pixels, rect, source_ready)
                path = output / (name + '.png')
                image.save(path)
                record = {'name': name, 'path': path.name, 'sha256': sha(path), 'window': wid,
                          'geometry': rect, 'focus': focused, 'readiness': observations,
                          'started_utc_us': started_utc_us, 'source_readiness': source_ready}
                result['captures'].append(record)
                event('capture', **record)
                return pixels
            previous = crop.copy() if ready else None
            time.sleep(.06)
        raise AssertionError('Native content did not reach stable ready pixels: ' + name)

    def layout_trace_rows(key, since_utc_us):
        rows = []
        # splitlines(keepends=True) avoids counting an in-progress final write
        # as a complete worker sample. Raw application logs remain unchanged.
        for line_number, line in enumerate(app_log.read_text(errors='replace').splitlines(keepends=True), 1):
            if not line.endswith('\n'):
                continue
            for prefix in ('LAYOUT_BACKDROP ', 'LAYOUT_MATERIAL '):
                if line.startswith(prefix):
                    row = json.loads(line[len(prefix):])
                    if row.get('key') == key and row.get('utc_us', 0) >= since_utc_us:
                        rows.append({'kind': prefix.strip(), 'line': line_number, **row})
        return rows

    def stable_material_evidence(wid, name, title, since_utc_us, included_client=None, absent_clients=()):
        key = int(title == SUB)
        native = geometry(wid)
        if included_client is None:
            included_client = menus().get(MAIN) if key else settings
        assert included_client is not None
        included_ancestor, excluded_ancestor = x.ancestor(included_client), x.ancestor(wid)
        assert included_ancestor and excluded_ancestor
        absent_ancestors = [x.ancestor(client) for client in absent_clients]
        assert all(absent_ancestors)
        assert included_ancestor not in absent_ancestors
        blur_physical = 24.0 if key == 0 and native[2:] == [312, 266] else 16.0
        evidence = {'capture': name, 'key': key, 'since_utc_us': since_utc_us,
                    'native_geometry': native, 'included_client': included_client,
                    'included_ancestor': included_ancestor, 'absent_clients': list(absent_clients),
                    'absent_ancestors': absent_ancestors,
                    'excluded_ancestor': excluded_ancestor, 'blur_physical': blur_physical,
                    'passed': False, 'records': []}
        def ready():
            assert geometry(wid) == native, 'Menu moved while waiting for source readiness'
            rows = layout_trace_rows(key, since_utc_us)
            evidence['records'] = rows
            proof = stable_capture_submission(rows, key=key, since_utc_us=since_utc_us,
                native_geometry=native, included_ancestor=included_ancestor,
                excluded_ancestor=excluded_ancestor, blur_physical=blur_physical,
                absent_ancestors=absent_ancestors)
            if proof is None:
                return False
            evidence.update(passed=True, proof=proof, ready_utc_us=time.time_ns() // 1000)
            return True
        try:
            wait(ready, 'No three fresh stable backdrops and matching material upload before capture ' + name)
        finally:
            result.setdefault('capture_source_readiness', []).append(evidence)
            event('capture_source_readiness', **evidence)
            save(output / 'results.json', result)
        return evidence

    def material_evidence(key, wid, since_utc_us, included_client, blur_physical):
        native = geometry(wid)
        included_ancestor, excluded_ancestor = x.ancestor(included_client), x.ancestor(wid)
        assert included_ancestor and excluded_ancestor
        expected_size = [native[2] + 144, native[3] + 144]
        evidence = {'key': key, 'since_utc_us': since_utc_us, 'native_geometry': native,
                    'included_client': included_client, 'included_ancestor': included_ancestor,
                    'excluded_ancestor': excluded_ancestor, 'expected_source_size': expected_size,
                    'blur_physical': blur_physical, 'passed': False, 'records': []}
        def ready():
            rows = layout_trace_rows(key, since_utc_us)
            evidence['records'] = rows
            backdrops = [row for row in rows if row['kind'] == 'LAYOUT_BACKDROP' and row.get('ok') is True
                         and row.get('size') == expected_size
                         and included_ancestor in row.get('captured_windows', [])
                         and included_ancestor not in row.get('excluded_windows', [])
                         and excluded_ancestor in row.get('excluded_windows', [])]
            if not backdrops:
                return False
            materials = [row for row in rows if row['kind'] == 'LAYOUT_MATERIAL' and row.get('ok') is True
                         and row.get('source_size') == expected_size and row.get('blur_physical') == blur_physical
                         and row.get('utc_us', 0) >= backdrops[0]['utc_us'] and row.get('opacity') == 1.0]
            if not materials:
                return False
            evidence.update(passed=True, captured=backdrops[0], submitted=materials[0])
            return True
        try:
            wait(ready, 'No successful fresh real-window backdrop and material submission for menu key ' + str(key))
        finally:
            result.setdefault('layout_material_evidence', []).append(evidence)
            event('layout_material_evidence', **evidence)
            save(output / 'results.json', result)

    def maximize_state():
        states = set(x.property(settings, '_NET_WM_STATE') or [])
        return all(x.atom(name) in states for name in
                   ('_NET_WM_STATE_MAXIMIZED_HORZ', '_NET_WM_STATE_MAXIMIZED_VERT'))

    def click(wid, point):
        move(wid, point)
        xdo('mousedown', '1')
        time.sleep(.06)
        xdo('mouseup', '1')

    def open_menu(theme='tahoe', observe_delay=False, first_visible_case=None):
        activate(settings)
        move(settings, (150, 100))
        no_menus('Previous menu did not close')
        size = (312, 266) if theme == 'tahoe' else (238, 296)
        opening_counts[theme] = opening_counts.get(theme, 0) + 1
        sample_first = result.get('first_visible_enabled') and (
            opening_counts[theme] <= 2 or first_visible_case is not None)
        if sample_first:
            label = first_visible_case or f'{theme}-' + ('cold' if opening_counts[theme] == 1 else 'warm')
            arm_first_visible(MAIN, size, label, 'grid' if theme == 'tahoe' else 'plain')
        start_utc_us = time.time_ns() // 1000
        sent_before, sent_after = move(settings, GREEN)
        if observe_delay:
            assert sent_after - sent_before < .20, 'Input delivery too slow to establish the pre-650ms interval'
            samples = no_menus_until(sent_before + .60, 'before_650ms', sent_before + .650)
            proven = [s for s in samples if s['end'] <= sent_before - epoch + .650]
            assert len(proven) >= 3, 'Insufficient actual native observations before 650ms'
        wid = wait_menu(MAIN, size)
        seen = time.monotonic()
        assert seen - sent_before >= .650, 'Menu observed before original 650ms delay'
        wait(lambda: focus()['input']['window'] == wid, 'Main native menu never acquired keyboard focus')
        event('hover_open', theme=theme, input_start=sent_before - epoch,
              input_return=sent_after - epoch, mapped_observed=seen - epoch,
              latency_seconds=seen - sent_before, start_utc_us=start_utc_us)
        material_evidence(0, wid, start_utc_us, settings, 24.0 if theme == 'tahoe' else 16.0)
        if sample_first:
            # No pointer/key changes between first-frame stream and reference.
            capture(wid, 'first-visible-reference-' + label,
                    stable_rect=(24, 24, size[0] - 24, size[1] - 24))
        return wid

    def close_escape(wid):
        key(wid, 'Escape')
        no_menus('Escape did not close all owned layout menus')

    def workarea(require_usable=True, label='application'):
        # Preserve the real WM evidence BEFORE applying the fixture's size
        # precondition. Do not replace a missing/narrow workarea with SCREEN.
        started = time.monotonic()
        raw_desktop = x.property(x.root, '_NET_CURRENT_DESKTOP')
        desktop = (raw_desktop or [0])[0]
        all_areas = x.property(x.root, '_NET_WORKAREA')
        area = (all_areas or [])[desktop * 4:desktop * 4 + 4]
        clients = x.property(x.root, '_NET_CLIENT_LIST') or []
        owned_names = x.named_windows(app.pid) if app is not None else {}
        candidates = set(clients) | set(owned_names)
        # Include unmanaged native surfaces and their reparenting frames;
        # _NET_CLIENT_LIST alone need not contain every real mapped surface.
        for parent in x.children(x.root):
            candidates.add(parent)
            candidates.update(x.children(parent))
        windows, struts, application_windows = [], [], []
        for wid in sorted(candidates):
            attrs = x.attributes(wid)
            if not attrs or (attrs['map_state'] != 2 and wid not in owned_names):
                continue
            ancestor = x.ancestor(wid)
            partial = x.property(wid, '_NET_WM_STRUT_PARTIAL')
            legacy = x.property(wid, '_NET_WM_STRUT')
            entry = {
                'window': wid, 'pid': x.property(wid, '_NET_WM_PID'),
                'title': x.property(wid, '_NET_WM_NAME') or x.property(wid, 'WM_NAME'),
                'attributes': attrs, 'client_geometry': x.root_geometry(wid),
                'ancestor': ancestor,
                'ancestor_geometry': x.root_geometry(ancestor) if ancestor else None,
                'desktop': x.property(wid, '_NET_WM_DESKTOP'),
                'type_atoms': x.property(wid, '_NET_WM_WINDOW_TYPE'),
                'frame_extents': x.property(wid, '_NET_FRAME_EXTENTS'),
                'csd_extents': x.property(wid, '_GTK_FRAME_EXTENTS'),
                'strut_partial': partial, 'strut': legacy,
            }
            if wid in owned_names:
                application_windows.append(entry)
            if attrs['map_state'] == 2:
                windows.append(entry)
                if partial is not None or legacy is not None:
                    struts.append({**entry, 'values': partial or legacy})
        observation = {
            'label': label,
            'started': started - epoch, 'finished': time.monotonic() - epoch,
            'root_xid': x.root, 'root_geometry': x.root_geometry(x.root),
            'raw_current_desktop': raw_desktop, 'raw_workareas': all_areas,
            'desktop': desktop, 'area': area, 'raw_client_list': clients,
            'mapped_struts': struts, 'mapped_windows': windows,
            'application_windows': application_windows, 'screen': list(SCREEN),
        }
        result.setdefault('workarea_observations', []).append(observation)
        event('workarea_observation', **observation)
        save(output / 'results.json', result)
        if require_usable:
            assert len(area) == 4 and area[2] >= 1360 and area[3] >= 840, 'Workarea cannot fit Settings halves/minimum'
        return observation

    def visible_geometry(wid):
        client = geometry(wid)
        frame = x.property(wid, '_NET_FRAME_EXTENTS') or [0, 0, 0, 0]
        csd = x.property(wid, '_GTK_FRAME_EXTENTS') or [0, 0, 0, 0]
        assert len(frame) == len(csd) == 4
        left, right, top, bottom = [a - b for a, b in zip(frame, csd)]
        return {'client': client, 'frame_extents': frame, 'csd_extents': csd,
                'visible': [client[0] - left, client[1] - top,
                            client[2] + left + right, client[3] + top + bottom]}

    def target_rect(expected, label):
        observed = wait(lambda: (g if (g := visible_geometry(settings))['visible'] == expected else None),
                        label + ': native WM readback differs from source placement', 10)
        assert geometry(settings)[2] >= 680 and geometry(settings)[3] >= 420
        event('placement_readback', label=label, expected=expected, actual=observed, focus=focus())
        return observed

    def record_check(name, data=True):
        result['checks'][name] = data
        save(output / 'results.json', result)

    def launch(theme, *, reduced=False):
        nonlocal app, settings, root_window, app_log
        preferences = {'appearance_source': 'light', 'genio': '0', 'dock_launchpad': '0',
                       'dock_downloads': '0', 'dock_rotulos': '0', 'tamanho': '48',
                       'settings_window_width': '800', 'settings_window_height': '600',
                       'liquid_glass': '1' if theme == 'tahoe' else '0',
                       'golden_gate': '0', 'leopard': '0'}
        save(root / 'config/wacos-linux-preview/state.json',
             {'dark': False, 'magnify': False, 'pins': [], 'preferences': preferences,
              'reduce_motion': reduced})
        app_log = output / (theme + '-app.log')
        zoom_motion = result.get('zoom_motion_enabled')
        trace_env = {'WACOS_ZOOM_TRACE': '1', 'WACOS_DOCK_TRACE': '1'} if zoom_motion else {}
        with app_log.open('w') as log:
            app = subprocess.Popen(['/fixture/preview', '--settings', '--appearance', 'light',
                                    '--quit-after-ms', '180000'], stdout=log, stderr=log,
                                   env={**os.environ, 'WACOS_LAYOUT_TRACE': '1', **trace_env})
        def ready():
            names = mapped()
            return names if 'WacOS Linux' in names.values() and any('系统设置' in n for n in names.values()) else None
        names = wait(ready, 'Root and Settings did not map', 25)
        root_window = next(w for w, name in names.items() if name == 'WacOS Linux')
        settings = next(w for w, name in names.items() if '系统设置' in name)
        activate(settings)
        xdo('windowsize', '--sync', owned(settings), '800', '600')
        xdo('windowmove', '--sync', owned(settings), '180', '120')
        wait(lambda: geometry(settings) == [180, 120, 800, 600], 'Settings geometry not acknowledged')
        move(settings, (150, 100))
        capture(settings, theme + '-settings-ready',
                lambda image: active_ready(image, [(23, 25), (46, 25), (69, 25)], 'settings')['passed'],
                (10, 12, 82, 38))
        event('application_ready', theme=theme, pid=app.pid, settings=settings, root=root_window,
              geometry=geometry(settings), workarea=workarea())

    try:
        config = root / 'config'
        (config / 'wacos-linux-preview').mkdir()
        wm_config = ('[Compositing]\nEnabled=true\nBackend=OpenGL\nOpenGLIsUnsafe=false\nGLCore=false\n'
                     '[Windows]\nFocusPolicy=ClickToFocus\n[Plugins]\nmagiclampEnabled=false\n'
                     'squashEnabled=false\nfadeEnabled=false\nfadingpopupsEnabled=false\n'
                     'slidingpopupsEnabled=false\ntranslucencyEnabled=false\nblurEnabled=false\n')
        (config / 'kwinrc').write_text(wm_config)
        (config / 'kdeglobals').write_text('[KDE]\nAnimationDurationFactor=0\n')
        (output / 'fixture-kwinrc').write_text(wm_config)
        (config / 'user-dirs.dirs').write_text(''.join(
            f'XDG_{name}_DIR="/fixture/originals"\n' for name in
            ('DESKTOP', 'DOWNLOAD', 'DOCUMENTS', 'PICTURES', 'MUSIC', 'VIDEOS')))
        fake_bin = root / 'bin'
        fake_bin.mkdir()
        for name in ('nmcli', 'bluetoothctl', 'pactl', 'brightnessctl', 'xdg-open', 'deepin-terminal'):
            file = fake_bin / name
            file.write_text('#!/bin/sh\nexit 2\n')
            file.chmod(0o755)
        (root / 'system').mkdir()
        # KWin's GL initialization needs schemas even though application data
        # discovery stays isolated. /usr is read-only in sandbox_command; this
        # does not expose a host session bus or enable any D-Bus service dirs.
        schema_directory = '/usr/share/glib-2.0/schemas'
        assert (Path(schema_directory) / 'gschemas.compiled').is_file(), 'Read-only GSettings schemas unavailable'
        result['gsettings_schema_dir'] = schema_directory
        os.environ.update(PATH='/fixture/bin:/usr/bin:/bin', GIO_USE_VFS='local',
                          GSETTINGS_SCHEMA_DIR=schema_directory,
                          XDG_DATA_DIRS='/fixture/system', LIBGL_ALWAYS_SOFTWARE='1',
                          XDG_SESSION_TYPE='x11', WINIT_X11_SCALE_FACTOR='1', KWIN_COMPOSE='O2',
                          KWIN_OPENGL_INTERFACE='glx', QT_QPA_PLATFORM='xcb', QT_QUICK_BACKEND='software',
                          GTK_USE_PORTAL='0', QT_NO_XDG_DESKTOP_PORTAL='1')
        Path('/tmp/.X11-unix').mkdir(exist_ok=True)
        zero_guard = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        zero_guard.bind('/tmp/.X11-unix/X0')
        reader, writer = os.pipe()
        with (output / 'xvfb.log').open('w') as log:
            server = subprocess.Popen(['Xvfb', '-displayfd', str(writer), '-screen', '0',
                                       f'{SCREEN[0]}x{SCREEN[1]}x24', '+extension', 'GLX',
                                       '+extension', 'COMPOSITE', '-nolisten', 'tcp'],
                                      pass_fds=(writer,), stdout=log, stderr=log)
        os.close(writer)
        try:
            assert select.select([reader], [], [], 5)[0], 'Private Xvfb startup failed'
            number = os.read(reader, 64).decode().strip()
            assert number.isdigit() and int(number) != 0, 'Refusing display :0'
            display = ':' + number
        finally:
            os.close(reader)
            zero_guard.close()
            zero_guard = None
        os.environ['DISPLAY'] = display
        result['owned_display'] = display
        x = DockObservation(display)
        with (output / 'wm.log').open('w') as log:
            wm = subprocess.Popen(['kwin_x11', '--replace'], stdout=log, stderr=log)
        wait(lambda: bool(x.property(x.root, '_NET_SUPPORTING_WM_CHECK')), 'Owned KWin not ready')
        wait(lambda: x.owner('_NET_WM_CM_S0') != 0, 'Real compositing selection missing')
        support = run('gdbus', 'call', '--session', '--dest', 'org.kde.KWin', '--object-path', '/KWin',
                      '--method', 'org.kde.KWin.supportInformation')
        (output / 'kwin-support.txt').write_text(support)
        assert 'Compositing Type: OpenGL' in support
        glx = run('glxinfo', '-B')
        (output / 'glxinfo.txt').write_text(glx)
        assert 'llvmpipe' in glx.lower() or 'softpipe' in glx.lower()
        record_check(f'private_composited_{SCREEN[0]}x{SCREEN[1]}_desktop',
                     {'owner': x.owner('_NET_WM_CM_S0'), 'screen': SCREEN})

        # Bare private KWin may not publish _NET_WORKAREA until a real strut
        # client exists. Retain that raw state before adding the test panel.
        workarea(require_usable=False, label='before_fixture_panel')
        panel = WorkareaPanel(x)
        result['fixture_panel'] = {'window': panel.window, 'pid': os.getpid(),
                                   'title': panel.title, 'class': panel.wm_class,
                                   'publication_observations': []}
        expected_area = [0, 24, SCREEN[0], SCREEN[1] - 24]
        expected_strut = [0, 0, 24, 0, 0, 0, 0, 0, 0, SCREEN[0] - 1, 0, 0]
        def panel_ready():
            desktop = x.property(x.root, '_NET_CURRENT_DESKTOP')
            areas = x.property(x.root, '_NET_WORKAREA')
            state = {'raw_current_desktop': desktop, 'raw_workareas': areas,
                     'attributes': x.attributes(panel.window),
                     'geometry': x.root_geometry(panel.window),
                     'strut_partial': x.property(panel.window, '_NET_WM_STRUT_PARTIAL'),
                     'managed': panel.window in (x.property(x.root, '_NET_CLIENT_LIST') or [])}
            observations = result['fixture_panel']['publication_observations']
            if not observations or observations[-1]['state'] != state:
                observations.append({'seconds': time.monotonic() - epoch, 'state': state})
                event('fixture_panel_publication', **observations[-1])
                save(output / 'results.json', result)
            index = desktop[0] if desktop else 0
            area = (areas or [])[index * 4:index * 4 + 4]
            return (state['managed'] and (state['attributes'] or {}).get('map_state') == 2
                    and state['geometry'] == [0, 0, SCREEN[0], 24]
                    and state['strut_partial'] == expected_strut and area == expected_area)
        wait(panel_ready, 'KWin did not publish the workarea from the real fixture panel strut')
        assert x.property(panel.window, '_NET_WM_PID') == [os.getpid()]
        assert x.property(panel.window, 'WM_CLASS') == panel.wm_class
        assert focus()['active'] != panel.window and focus()['input']['window'] != panel.window
        published = workarea(label='after_fixture_panel')
        assert published['area'] == expected_area
        record_check('real_panel_strut_publishes_workarea',
                     {'window': panel.window, 'pid': os.getpid(), 'class': panel.wm_class,
                      'geometry': x.root_geometry(panel.window), 'strut_partial': expected_strut,
                      'published_workarea': published, 'focus': focus()})

        def zooms():
            return [wid for wid, title in mapped().items() if title == 'WacOS Zoom']

        def settled():
            return not zooms() and not x.property(settings, '_WACOS_GENIE_OPACITY_LEASE') and (
                x.property(settings, '_NET_WM_WINDOW_OPACITY') == original_opacity)

        def verify_motion(label, expected):
            # Native state alone can also pass when the product falls back.
            # Require proof that this operation drew the actual snapshot.
            def started():
                lines = [line.split(maxsplit=3) for line in app_log.read_text().splitlines()
                         if line.startswith('ZOOM ')]
                operations = [line[1] for line in lines if line[2] == 'requested']
                if len(operations) < expected:
                    return []
                return [line for line in lines if line[1] == operations[expected - 1]]
            def started_result():
                lines = started()
                return lines if any(line[2] in ('motion_started', 'fallback') for line in lines) else None
            lines = wait(started_result, label + ': no motion result')
            assert any(line[2:] == ['planned_ms', '240'] for line in lines), lines
            assert any(line[2] == 'motion_started' for line in lines), lines
            assert not any(line[2] == 'fallback' for line in lines), lines
            assert not [title for title in x.named_windows(app.pid).values() if title == 'WacOS Genie'], (
                'Genie was disabled for this run')
            assert focus()['input']['window'] == settings
            wait(settled, label + ': overlay or opacity lease was not retired')
            lines = started()
            assert any(line[2] == 'motion_sample_ms' and 0 < float(line[3]) < 240 for line in lines), lines
            assert any(line[2] == 'fade_ms' and float(line[3]) >= 240 for line in lines), lines
            assert not any(line[2] == 'fallback' for line in lines), lines
            record_check(label, {'same_settings_xid': owned(settings), 'geometry': geometry(settings),
                                 'focused': focus(), 'trace': lines})


        launch('tahoe')
        assert app.pid != os.getpid(), 'Fixture panel must not share application PID'
        original = geometry(settings)
        original_opacity = x.property(settings, '_NET_WM_WINDOW_OPACITY')
        if result.get('zoom_motion_enabled'):
            move(settings, GREEN)
            xdo('mousedown', '1')
            try:
                wait(maximize_state, 'Green button did not maximize before release')
            finally:
                xdo('mouseup', '1')
        else:
            click(settings, GREEN)
            wait(maximize_state, 'Ordinary green click did not maximize')
        capture(settings, 'tahoe-green-click-maximized', stable_rect=(10, 12, 82, 38))
        if result.get('zoom_motion_enabled'):
            verify_motion('green_down_maximizes_with_snapshot', 1)
        click(settings, GREEN)
        wait(lambda: not maximize_state() and geometry(settings) == original,
             'Second ordinary green click did not restore native geometry')
        move(settings, (150, 100))
        capture(settings, 'tahoe-green-click-restored', stable_rect=(10, 12, 82, 38))
        assert not menus()
        record_check('ordinary_green_click_maximize_restore', {'restored': geometry(settings)})

        if result.get('zoom_motion_enabled'):
            verify_motion('second_green_down_restores_with_snapshot', 2)
            for target in (True, False):
                move(settings, (500, 20))
                xdo('click', '--repeat', '2', '--delay', '40', '1')
                wait(lambda: maximize_state() == target and (target or geometry(settings) == original),
                     'Title double click did not change actual maximize state')
                verify_motion('title_double_click_' + ('maximizes' if target else 'restores'), 3 if target else 4)
            stop(app)
            app = None
            (output / 'tahoe-app.log').rename(output / 'tahoe-zoom-motion.log')
            launch('tahoe', reduced=True)
            reduced_original = geometry(settings)
            for target in (True, False):
                click(settings, GREEN)
                wait(lambda: maximize_state() == target and (target or geometry(settings) == reduced_original),
                     'Reduce Motion did not preserve native window action')
            assert all(title != 'WacOS Zoom' for title in x.named_windows(app.pid).values())
            assert 'ZOOM ' not in app_log.read_text()
            record_check('reduced_motion_uses_real_window_directly', {'restored': geometry(settings)})
            result['passed'] = True
            return 0

        main = open_menu(observe_delay=True)
        move(main, (SHADOW + 40, SHADOW + 54))
        normal_test = lambda pixels: bool(np.all(pixels[SHADOW + 56:SHADOW + 60, SHADOW + 29:SHADOW + 36] == [0, 99, 224]))
        alt_test = lambda pixels: bool(np.all(np.any(pixels[SHADOW + 56:SHADOW + 60, SHADOW + 29:SHADOW + 36] != [0, 99, 224], axis=2)))
        roi = (SHADOW + 14, SHADOW + 6, SHADOW + 251, SHADOW + 76)
        normal = capture(main, 'tahoe-main-normal', normal_test, roi)
        assert geometry(main)[2:] == [312, 266]
        main_geometry = geometry(main)
        close_escape(main)
        record_check('main_delay_dimensions_and_escape', {'native': main_geometry, 'body': [264, 218], 'shadow': 24,
                     'input_rectangles': [[24, 24, 264, 218]]})

        main = open_menu()
        main_geometry = geometry(main)
        settings_geometry = geometry(settings)
        green_screen = [settings_geometry[0] + GREEN[0], settings_geometry[1] + GREEN[1]]
        local_green = [green_screen[0] - main_geometry[0], green_screen[1] - main_geometry[1]]
        assert 0 <= local_green[0] < main_geometry[2] and 0 <= local_green[1] < main_geometry[3], 'Green is not under native menu shadow in this fixture'
        assert not (24 <= local_green[0] < 288 and 24 <= local_green[1] < 242), 'Planned shadow test point is inside the menu body'
        # No windowactivate here: the physical click itself must pass through
        # the native shadow to Settings and retain the original green action.
        click(settings, GREEN)
        wait(maximize_state, 'Native shadow swallowed the ordinary green click')
        no_menus('Shadow click did not dismiss the main menu after target activation')
        capture(settings, 'tahoe-shadow-click-maximized', stable_rect=(10, 12, 82, 38))
        click(settings, GREEN)
        wait(lambda: not maximize_state() and geometry(settings) == settings_geometry,
             'Shadow-click follow-up green action did not restore original geometry')
        move(settings, (150, 100))
        record_check('native_shadow_click_reaches_green_and_closes_menu',
                     {'main_geometry': main_geometry, 'green_root': green_screen,
                      'green_menu_local': local_green, 'input_rectangles': [[24, 24, 264, 218]],
                      'settings_restored': geometry(settings)})

        activate(settings)
        move(settings, (150, 100))
        before, _ = move(settings, GREEN)
        no_menus_until(before + .20, 'leave_cancel_before')
        move(settings, (150, 100))
        no_menus_until(before + 1.05, 'leave_cancel_after_deadline')
        record_check('early_leave_cancels_650ms_open')

        before_press_geometry = geometry(settings)
        press_workarea = workarea()['area']
        before, _ = move(settings, GREEN)
        no_menus_until(before + .20, 'press_cancel_before')
        xdo('mousedown', '1')
        try:
            # Original WM_LBUTTONDOWN -> click -> H::Light executes now, before
            # any mouseup. Keep the real button held during the readback.
            def maximized_while_held():
                assert not menus(), 'Pressed green still opened the hover menu'
                return maximize_state() and visible_geometry(settings)['visible'] == press_workarea
            no_menus_until(before + .90, 'pressed_green_does_not_open')
            wait(maximized_while_held, 'Green DOWN did not maximize before release')
            maximized_geometry = geometry(settings)
            event('green_down_maximized_before_up', geometry=maximized_geometry, focus=focus())
            move(settings, (150, 100))
            assert geometry(settings) == maximized_geometry, 'Moving a held green press started title dragging'
        finally:
            xdo('mouseup', '1')
        wait(lambda: maximize_state() and geometry(settings) == maximized_geometry,
             'Release outside green repeated activation or moved the native window')
        capture(settings, 'tahoe-green-down-release-outside', stable_rect=(10, 12, 82, 38))
        assert maximize_state() and geometry(settings) == maximized_geometry
        assert not menus()
        click(settings, GREEN)
        wait(lambda: not maximize_state() and geometry(settings) == before_press_geometry,
             'Explicit next green press did not restore the original native geometry')
        move(settings, (150, 100))
        capture(settings, 'tahoe-green-down-restored', stable_rect=(10, 12, 82, 38))
        record_check('green_down_maximizes_cancels_hover_and_release_does_not_repeat_or_drag',
                     {'before': before_press_geometry, 'held': maximized_geometry,
                      'restored': geometry(settings)})

        main = open_menu()
        move(main, (SHADOW + 40, SHADOW + 54))
        normal = capture(main, 'tahoe-alt-before', normal_test, roi)
        assert focus()['input']['window'] == main
        xdo('keydown', 'Alt_L')
        try:
            alternate = capture(main, 'tahoe-alt-held', alt_test, roi)
        finally:
            xdo('keyup', 'Alt_L')
        restored = capture(main, 'tahoe-alt-released', normal_test, roi)
        caption = (slice(SHADOW + 6, SHADOW + 30), slice(SHADOW + 14, SHADOW + 251))
        icon = (slice(SHADOW + 42, SHADOW + 66), slice(SHADOW + 23, SHADOW + 57))
        differences = {}
        for name, region in [('caption', caption), ('first_icon', icon)]:
            differences[name] = {'changed_pixels': int(np.any(normal[region] != alternate[region], axis=2).sum()),
                                 'restored_max_code_delta': int(np.abs(normal[region] - restored[region]).max())}
            assert differences[name]['changed_pixels'] > 0, 'Alt did not change ' + name
            assert differences[name]['restored_max_code_delta'] == 0, 'Alt release did not restore ' + name
        record_check('alt_icon_and_caption_change_and_exact_return', differences)
        activate(root_window)
        no_menus('External focus did not dismiss main panel')
        record_check('external_native_focus_closes_main')

        main = open_menu()
        if result.get('first_visible_enabled'):
            arm_first_visible(SUB, (238, 130), 'tahoe-child-cold', 'child')
        sub_start_utc_us = time.time_ns() // 1000
        started, _ = move(main, (SHADOW + 40, SHADOW + 194))
        sub = wait_menu(SUB, (238, 130))
        latency = time.monotonic() - started
        assert latency < .650, 'Full-screen row incorrectly waited another 650ms'
        assert menus().get(MAIN) == main
        wait(lambda: focus()['input']['window'] == sub, 'Full-screen submenu did not receive keyboard focus')
        material_evidence(1, sub, sub_start_utc_us, main, 16.0)
        capture(sub, 'tahoe-fullscreen-submenu', stable_rect=(24, 24, 214, 106))
        event('fullscreen_submenu_open', latency_seconds=latency, parent=main, child=sub)
        close_escape(sub)
        record_check('fullscreen_hover_native_submenu_and_escape_closes_parent',
                     {'native': [238, 130], 'body': [190, 82],
                      'input_rectangles': [[24, 24, 190, 82]], 'observed_latency_seconds': latency})

        main = open_menu()
        sub_start_utc_us = time.time_ns() // 1000
        move(main, (SHADOW + 40, SHADOW + 194))
        sub = wait_menu(SUB, (238, 130))
        wait(lambda: focus()['input']['window'] == sub, 'Action submenu did not receive keyboard focus')
        material_evidence(1, sub, sub_start_utc_us, main, 16.0)
        fullscreen_original = geometry(settings)
        key(sub, 'Down', 'Return')
        # This covers the generic context-menu blink/action/fade dispatch into
        # the real backend, not just an Escape-only submenu lifetime.
        wait(lambda: maximize_state() and focus()['input']['window'] == settings,
             'Fullscreen submenu action did not maximize/focus the real Settings window')
        no_menus('Fullscreen submenu action did not close child and parent')
        area = workarea()['area']
        fullscreen_actual = target_rect(area, 'fullscreen_submenu_entire_screen')
        capture(settings, 'tahoe-fullscreen-submenu-action', stable_rect=(10, 12, 82, 38))
        click(settings, GREEN)
        wait(lambda: not maximize_state() and geometry(settings) == fullscreen_original,
             'Ordinary green did not restore geometry after fullscreen submenu action')
        move(settings, (150, 100))
        capture(settings, 'tahoe-fullscreen-submenu-action-restored', stable_rect=(10, 12, 82, 38))
        record_check('fullscreen_submenu_action_maximizes_focuses_then_green_restores',
                     {'before': fullscreen_original, 'maximized': fullscreen_actual,
                      'restored': geometry(settings)})

        main = open_menu()
        move(main, (SHADOW + 40, SHADOW + 194))
        sub = wait_menu(SUB, (238, 130))
        wait(lambda: focus()['input']['window'] == sub, 'Second submenu did not acquire focus')
        untouched = visible_geometry(settings)
        # The source nested popup consumes this outside click. The parent icon
        # must not turn the same gesture into a window-layout operation.
        click(main, (SHADOW + 40, SHADOW + 54))
        no_menus('Clicking the disabled parent did not dismiss both menus')
        assert visible_geometry(settings) == untouched, 'Parent click leaked a Left layout action'
        capture(settings, 'tahoe-submenu-parent-click-cancelled', stable_rect=(10, 12, 82, 38))
        main = open_menu()
        # A fresh successful open also proves the menu coordinator is no longer
        # busy with a pending layout worker; do not rely on a short sleep alone.
        assert visible_geometry(settings) == untouched, 'Window changed before the next interactive opening'
        record_check('submenu_parent_click_only_cancels_without_layout',
                     {'unchanged_geometry': untouched, 'fresh_main': main})
        popup_before = geometry(main)
        xdo('windowmove', '--sync', owned(settings), '1080', '120')
        wait(lambda: geometry(settings)[:2] == [1080, 120], 'Owned Settings did not move out from behind menu')
        assert geometry(main) == popup_before, 'Popup followed target content instead of retaining native screen placement'
        local = (SHADOW + 40, SHADOW + 54)
        point = [popup_before[0] + local[0], popup_before[1] + local[1]]
        target = geometry(settings)
        assert not (target[0] <= point[0] < target[0] + target[2] and target[1] <= point[1] < target[1] + target[3])
        # KWin initially centers the owned desktop preview at [320,140],
        # leaving the left part of this menu over the X server's base. Place
        # that fixture-owned backdrop explicitly, then verify real geometry;
        # keep the popup's screen position and native focus unchanged.
        root_before = geometry(root_window)
        xdo('windowmove', '--sync', owned(root_window), '0', '24')
        wait(lambda: geometry(root_window)[:2] == [0, 24],
             'Owned Root did not move behind the complete menu sampling region')
        assert geometry(main) == popup_before
        assert focus()['input']['window'] == main
        # Unlike other main-menu captures, Settings has really moved away.
        # Validate the entire sampled native client plus 72px blur margin,
        # including WM frames, before requiring Root as its actual backdrop.
        sampled = [popup_before[0] - 72, popup_before[1] - 72,
                   popup_before[2] + 144, popup_before[3] + 144]
        settings_ancestor = x.ancestor(settings)
        root_ancestor = x.ancestor(root_window)
        assert settings_ancestor and root_ancestor
        settings_frame = geometry(settings_ancestor)
        root_backing = geometry(root_window)
        root_frame = geometry(root_ancestor)
        assert (settings_frame[0] + settings_frame[2] <= sampled[0]
                or sampled[0] + sampled[2] <= settings_frame[0]
                or settings_frame[1] + settings_frame[3] <= sampled[1]
                or sampled[1] + sampled[3] <= settings_frame[1]), 'Settings WM frame still intersects the sampled blur region'
        assert (root_backing[0] <= sampled[0] and root_backing[1] <= sampled[1]
                and root_backing[0] + root_backing[2] >= sampled[0] + sampled[2]
                and root_backing[1] + root_backing[3] >= sampled[1] + sampled[3]), 'Actual Root client does not cover the entire sampled blur region'
        event('outside_target_backdrop_geometry', sampled_region=sampled,
              settings_client=target, settings_ancestor=settings_ancestor, settings_frame=settings_frame,
              root_before=root_before, root_client=root_backing,
              root_ancestor=root_ancestor, root_frame=root_frame)
        move(main, local)
        capture(main, 'tahoe-native-menu-outside-target', normal_test, roi,
                included_client=root_window, absent_clients=(settings,))
        assert geometry(settings) == target and geometry(settings_ancestor) == settings_frame
        assert geometry(root_window) == root_backing and geometry(root_ancestor) == root_frame
        area = workarea()
        wx, wy, ww, wh = area['area']
        click(main, local)
        actual = target_rect([wx, wy, ww // 2, wh], 'source_Left')
        no_menus('Grid layout action did not close native menu')
        capture(settings, 'tahoe-left-result', stable_rect=(10, 12, 82, 38))
        record_check('native_menu_outside_target_and_left_geometry', {'workarea': area, 'actual': actual,
                     'menu_geometry_before_target_move': popup_before, 'outside_target_click': point})
        if result.get('first_visible_enabled'):
            # Reuse the real Left placement, not an invented sampling origin.
            main = open_menu(first_visible_case='tahoe-position-change')
            close_escape(main)
        stop(app)
        event('application_reaped', theme='tahoe', pid=app.pid, exit_code=app.returncode)
        app = None

        launch('sequoia')
        main = open_menu(theme='sequoia', observe_delay=True)
        capture(main, 'sequoia-plain-menu', stable_rect=(24, 24, 214, 272))
        assert geometry(main)[2:] == [238, 296]
        area = workarea()
        wx, wy, ww, wh = area['area']
        before = visible_geometry(settings)['visible']
        key(main, 'Down', 'Down', 'Return')
        actual = target_rect([wx + ww // 2 - before[2] // 2, wy + wh // 2 - before[3] // 2,
                              before[2], before[3]], 'plain_Center')
        no_menus('Plain context menu did not finish source blink/fade')
        capture(settings, 'sequoia-center-result', stable_rect=(10, 12, 82, 38))
        record_check('sequoia_plain_menu_dimensions_and_keyboard_center', {'native': [238, 296],
                     'body': [190, 248], 'input_rectangles': [[24, 24, 190, 248]],
                     'source_rows': 10, 'separators': 2, 'actual': actual, 'workarea': area})
        if result.get('first_visible_enabled'):
            records = result.get('first_visible_openings', [])
            required = {'tahoe-cold', 'tahoe-warm', 'tahoe-child-cold',
                        'tahoe-position-change', 'sequoia-cold'}
            result['first_visible_acceptance'] = {
                'passed': {r['label'] for r in records} == required and all(r['passed'] for r in records),
                'required_openings': sorted(required), 'observed_openings': records,
                'old_fourteen_checks_passed': len(result['checks']) == 14 and all(result['checks'].values())}
            assert result['first_visible_acceptance']['passed'], 'Additional first-visible evidence failed or was UNKNOWN'
        result['passed'] = True
    except Exception as error:
        result['error'] = type(error).__name__ + ': ' + str(error)
        result['traceback'] = traceback.format_exc()
        try:
            finish_first_visible()
        except Exception as observation_error:
            result['first_visible_cleanup_error'] = str(observation_error)
        if display and display != ':0' and server is not None and server.poll() is None:
            try:
                path = output / 'failure-screen.png'
                ImageGrab.grab(xdisplay=display).save(path)
                result['failure_screen_sha256'] = sha(path)
                event('failure_native_state', focus=focus() if x else None,
                      pointer=pointer(), windows=mapped() if app and x else {})
            except Exception as capture_error:
                result['failure_capture_error'] = str(capture_error)
    finally:
        if first_visible is not None:
            try:
                finish_first_visible()
            except Exception as observation_error:
                result['first_visible_cleanup_error'] = str(observation_error)
        stop(app)
        if panel is not None:
            panel.close()
            result['fixture_panel_destroyed'] = panel.window is None
        if x is not None:
            x.close()
        stop(wm)
        stop(server)
        if zero_guard is not None:
            zero_guard.close()
        result['owned_processes_reaped'] = all(process is None or process.poll() is not None for process in (app, wm, server))
        save(output / 'results.json', result)
    return 0 if result['passed'] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True, help='Already built executable; never builds')
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/green-menu-ui')
    parser.add_argument('--first-visible', action='store_true',
                        help='Add passive first-observed material/text checks; preserves the original 14 gates')
    parser.add_argument('--zoom-motion', action='store_true', help='Verify ordinary Settings zoom in isolation')
    parser.add_argument('--inside', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.inside:
        return inside()
    for command in ('bwrap', 'dbus-run-session', 'Xvfb', 'kwin_x11', 'xdotool', 'xprop', 'gdbus', 'glxinfo'):
        if shutil.which(command) is None:
            parser.error('Missing required tool: ' + command)
    binary = args.binary.resolve(strict=True)
    args.output.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    script = Path(__file__).resolve()
    helper = script.with_name('finder_trash_restore.py')
    spec = importlib.util.spec_from_file_location('owned_sandbox', helper)
    sandbox = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(sandbox)
    with tempfile.TemporaryDirectory(prefix='.owned-', dir=output) as temporary:
        fixture = Path(temporary)
        shutil.copy2(binary, fixture / 'preview')
        files = [script] + [script.with_name(name) for name in HELPERS]
        for file in files:
            shutil.copy2(file, fixture / file.name)
            shutil.copy2(file, output / file.name)
        empty = fixture / 'empty-compiled-project'
        empty.mkdir()
        metadata = {'binary_sha256': sha(fixture / 'preview'), 'harness_sha256': sha(script),
                    'helper_sha256': {file.name: sha(file) for file in files[1:]},
                    'scope': 'Settings green-menu native input, source dimensions and actual WM placement; Tahoe/Sequoia',
                    'not_claimed': 'No full pixel/material parity, no FPS measurement, no hardware-desktop performance claim'}
        metadata['first_visible_enabled'] = args.first_visible
        if args.zoom_motion:
            metadata['zoom_motion_enabled'] = True
            metadata['scope'] = 'Settings ordinary maximum and restore snapshot motion'
        save(fixture / 'launch.json', metadata)
        command = sandbox.sandbox_command(fixture,
            ['/usr/bin/python3', '/fixture/green_menu_ui.py', '--inside', '--binary', '/fixture/preview'],
            [(str(empty), str(PROJECT)),
             (str(PROJECT.parent.parent / 'icones'), str(PROJECT.parent.parent / 'icones'))])
        # This UI fixture needs no GVfs/D-Bus-activated services. Keep the
        # helper's private bus/socket policy, but remove its service directory:
        # /usr service files must not start portals or document mount helpers.
        session = fixture / 'session.conf'
        bus_config = session.read_text().replace('<servicedir>/usr/share/dbus-1/services</servicedir>', '')
        assert '<servicedir>' not in bus_config and '<standard_session_servicedirs' not in bus_config
        session.write_text(bus_config)
        shutil.copy2(session, output / 'session.conf')
        metadata['dbus_service_activation'] = 'disabled: no service directories'
        metadata['session_config_sha256'] = sha(session)
        save(fixture / 'launch.json', metadata)
        save(output / 'launch.json', {**metadata, 'command': command})
        with (output / 'sandbox.log').open('w') as log:
            try:
                status = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, timeout=300).returncode
            except subprocess.TimeoutExpired:
                status = 124
            finally:
                if (fixture / 'evidence').exists():
                    shutil.copytree(fixture / 'evidence', output, dirs_exist_ok=True)
        if not (output / 'results.json').exists():
            save(output / 'results.json', {**metadata, 'passed': False, 'exit_code': status,
                                           'error': 'Sandbox/setup failed; see sandbox.log'})
    print(json.dumps({'output': str(output), 'exit_code': status}, indent=2))
    return status


if __name__ == '__main__':
    raise SystemExit(main())
