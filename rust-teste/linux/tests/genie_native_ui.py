#!/usr/bin/env python3
"""Native Genie lifecycle/pixel regression on an owned, composited X11 display.

The compositor-only scope establishes a real _NET_WM_CM_Sn owner and KWin's
active OpenGL backend before any product test. A private D-Bus, XDG tree and
Xvfb are mandatory; inherited DISPLAY and device-control commands are never
used. Failure artifacts and the frozen executable hash are retained.
"""
import argparse
import ctypes as C
import ctypes.util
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
import threading
import traceback

import numpy as np
from PIL import Image, ImageDraw, ImageGrab
from scipy import ndimage, signal

import genie_restored_body

PROJECT = Path(__file__).resolve().parents[1]
# Xlib's error handler is process-global; keep its ctypes callback alive even
# after a per-sampler Display object is closed. Windows may disappear mid-query.
_X11_ERROR_HANDLER = C.CFUNCTYPE(C.c_int, C.c_void_p, C.c_void_p)(lambda *_: 0)
# Pillow 11.1's XCB grab holds the GIL while waiting on the server. A concurrent
# ctypes XGrabServer owner needs that GIL back to ungrab. Serialize only those
# two operations; ordinary ctypes native observations remain independent.
SCREEN_CAPTURE_LOCK = threading.Lock()


def capture_screen(*, xdisplay, timing=None):
    """Grab real pixels under the shared lock; never convert/encode while held."""
    timing = {} if timing is None else timing
    timing['lock_wait_started_monotonic'] = time.monotonic()
    SCREEN_CAPTURE_LOCK.acquire()
    timing['lock_acquired_monotonic'] = time.monotonic()
    try:
        timing['capture_started_monotonic'] = time.monotonic()
        try:
            return ImageGrab.grab(xdisplay=xdisplay)
        finally:
            timing['capture_finished_monotonic'] = time.monotonic()
    finally:
        SCREEN_CAPTURE_LOCK.release()
        timing['lock_released_monotonic'] = time.monotonic()


def capture_frame(xdisplay, origin):
    timing = {}
    picture = capture_screen(xdisplay=xdisplay, timing=timing)
    started = timing['capture_started_monotonic']
    finished = timing['capture_finished_monotonic']
    span = {'started_seconds': started - origin, 'finished_seconds': finished - origin,
            'duration_ms': (finished - started) * 1000,
            'lock_wait_ms': (timing['lock_acquired_monotonic']
                             - timing['lock_wait_started_monotonic']) * 1000,
            'capture_lock': timing}
    return finished - origin, picture.convert('RGB'), span


class AfterEvidenceFailure(AssertionError):
    """An extra post-cycle native evidence gate failed, after source completion."""


def ready_native_windows(wait, mapped, title_match):
    """Use the same successful observation for readiness and returned XIDs."""
    windows = None

    def ready():
        nonlocal windows
        observed = mapped()
        if ('WacOS Linux' in observed.values()
                and any(title_match in title for title in observed.values())):
            windows = observed
            return True
        return False

    wait(ready, 'Root and owned native application did not map', 20)
    return windows


def collect_cycle_evidence(core, verify_ids, after, observe_safety, capture_failure, result):
    """Only completed source cycles may continue collecting after an extra failure.

    Returning False retains a failed cycle; it must never be converted into an
    overall success. Source/identity/geometry/IO failures still propagate.
    """
    def failed(error):
        result['passed'] = False
        result['error'] = type(error).__name__ + ': ' + str(error)
        result['traceback'] = traceback.format_exc()
        capture_failure()

    try:
        core()
        assert result.get('passed') is True, 'Source cycle did not finish successfully'
        verify_ids()
        try:
            after()
        except AfterEvidenceFailure as error:
            safety = observe_safety()
            result['after_evidence_continuation'] = safety
            if not safety['allowed']:
                raise
            failed(error)
            result['continued_collection_after_failed_evidence'] = True
            return False
    except Exception as error:
        failed(error)
        raise
    return True


def finish_passive_sampling(frames_thread, frames_stop, native_threads, native_stop,
                            capture_spans, fast_samples, fast_thread, fast_progress,
                            timeout=5):
    """Close image collection before draining one genuinely subsequent state read.

    A state query that started before the final XGetImage returned is not a
    following bracket, even if that query itself finishes later. The native
    streams remain live until such a completed query exists or the deadline
    expires. No new image is requested and no earlier image is substituted.
    """
    deadline = time.monotonic() + timeout
    report = {'passed': False, 'timeout_seconds': timeout, 'errors': [],
              'frame_stop_requested_monotonic': time.monotonic(),
              'method': 'Stop/join image stream, drain completed native query starting after final capture, then stop/join native streams'}

    def remaining():
        return max(0, deadline - time.monotonic())

    try:
        frames_stop.set()
        frames_thread.join(timeout=remaining())
        report['frame_thread_joined'] = not frames_thread.is_alive()
        if frames_thread.is_alive():
            report['errors'].append('Independent screen sampler did not stop before deadline')
        elif fast_thread is not None:
            if not capture_spans:
                report['errors'].append('No final capture span to bracket')
            else:
                target = capture_spans[-1]['finished_seconds']
                report['last_capture_finished_seconds'] = target
                while True:
                    # Clear before checking the append-only list: an append
                    # between this check and wait still wakes the waiter.
                    fast_progress.clear()
                    after = next((sample for sample in reversed(fast_samples)
                                  if sample['read_started_seconds'] >= target
                                  and sample['read_finished_seconds'] >= sample['read_started_seconds']), None)
                    if after is not None:
                        report['completed_native_read_after_final_capture'] = dict(after)
                        break
                    if not fast_thread.is_alive():
                        report['errors'].append('Native sampler exited without a read after final capture')
                        break
                    if remaining() <= 0:
                        report['errors'].append('Timed out waiting for native read after final capture')
                        break
                    fast_progress.wait(timeout=remaining())
    finally:
        report['native_stop_requested_monotonic'] = time.monotonic()
        native_stop.set()
        for thread in native_threads:
            if thread is not None:
                thread.join(timeout=remaining())
                if thread.is_alive():
                    report['errors'].append('Native sampler did not stop before deadline')
    report['passed'] = not report['errors']
    return report


def stop(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=4)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


class XWindowAttributes(C.Structure):
    _fields_ = [(name, C.c_int) for name in ('x', 'y', 'width', 'height', 'border_width', 'depth')] + [
        ('visual', C.c_void_p), ('root', C.c_ulong), ('window_class', C.c_int),
        ('bit_gravity', C.c_int), ('win_gravity', C.c_int), ('backing_store', C.c_int),
        ('backing_planes', C.c_ulong), ('backing_pixel', C.c_ulong), ('save_under', C.c_int),
        ('colormap', C.c_ulong), ('map_installed', C.c_int), ('map_state', C.c_int),
        ('all_event_masks', C.c_long), ('your_event_mask', C.c_long),
        ('do_not_propagate_mask', C.c_long), ('override_redirect', C.c_int), ('screen', C.c_void_p)]


class XRectangle(C.Structure):
    _fields_ = [('x', C.c_short), ('y', C.c_short), ('width', C.c_ushort), ('height', C.c_ushort)]


class X11:
    """Read-only window/selection observations, without synthetic repaint input."""
    def __init__(self, display):
        assert display.startswith(':') and display.split('.')[0] != ':0', display
        self.lib = C.CDLL(ctypes.util.find_library('X11'))
        self.lib.XInitThreads()
        self.lib.XOpenDisplay.argtypes = [C.c_char_p]
        self.lib.XOpenDisplay.restype = C.c_void_p
        self.lib.XCloseDisplay.argtypes = [C.c_void_p]
        self.lib.XDefaultRootWindow.argtypes = [C.c_void_p]
        self.lib.XDefaultRootWindow.restype = C.c_ulong
        self.lib.XInternAtom.argtypes = [C.c_void_p, C.c_char_p, C.c_int]
        self.lib.XInternAtom.restype = C.c_ulong
        self.lib.XGetSelectionOwner.argtypes = [C.c_void_p, C.c_ulong]
        self.lib.XGetSelectionOwner.restype = C.c_ulong
        self.lib.XGetWindowProperty.argtypes = [C.c_void_p, C.c_ulong, C.c_ulong,
            C.c_long, C.c_long, C.c_int, C.c_ulong, C.POINTER(C.c_ulong),
            C.POINTER(C.c_int), C.POINTER(C.c_ulong), C.POINTER(C.c_ulong),
            C.POINTER(C.POINTER(C.c_ubyte))]
        self.lib.XGetWindowProperty.restype = C.c_int
        self.lib.XFree.argtypes = [C.c_void_p]
        self.lib.XGetWindowAttributes.argtypes = [C.c_void_p, C.c_ulong, C.POINTER(XWindowAttributes)]
        self.lib.XTranslateCoordinates.argtypes = [C.c_void_p, C.c_ulong, C.c_ulong, C.c_int, C.c_int,
                                                   C.POINTER(C.c_int), C.POINTER(C.c_int), C.POINTER(C.c_ulong)]
        self.lib.XQueryTree.argtypes = [C.c_void_p, C.c_ulong, C.POINTER(C.c_ulong), C.POINTER(C.c_ulong),
                                       C.POINTER(C.POINTER(C.c_ulong)), C.POINTER(C.c_uint)]
        self.shape = C.CDLL(ctypes.util.find_library('Xext'))
        self.shape.XShapeGetRectangles.argtypes = [C.c_void_p, C.c_ulong, C.c_int,
                                                  C.POINTER(C.c_int), C.POINTER(C.c_int)]
        self.shape.XShapeGetRectangles.restype = C.POINTER(XRectangle)
        self.lib.XSetErrorHandler(_X11_ERROR_HANDLER)
        self.display = self.lib.XOpenDisplay(display.encode())
        if not self.display:
            raise RuntimeError('Cannot open owned X11 display ' + display)
        self.root = self.lib.XDefaultRootWindow(self.display)
        self.atoms = {}

    def atom(self, name):
        if name not in self.atoms:
            self.atoms[name] = self.lib.XInternAtom(self.display, name.encode(), False)
        return self.atoms[name]

    def owner(self, name):
        return int(self.lib.XGetSelectionOwner(self.display, self.atom(name)))

    def property(self, window, name):
        actual_type, actual_format = C.c_ulong(), C.c_int()
        length, remaining = C.c_ulong(), C.c_ulong()
        data = C.POINTER(C.c_ubyte)()
        status = self.lib.XGetWindowProperty(self.display, int(window), self.atom(name),
            0, 4096, False, 0, C.byref(actual_type), C.byref(actual_format),
            C.byref(length), C.byref(remaining), C.byref(data))
        if status != 0 or not data:
            return None
        try:
            if actual_format.value == 32:
                values = C.cast(data, C.POINTER(C.c_ulong))
                return [int(values[i]) for i in range(length.value)]
            if actual_format.value == 8:
                return C.string_at(data, length.value).decode('utf-8', 'replace')
            return None
        finally:
            self.lib.XFree(data)

    def state(self, window):
        states = self.property(window, '_NET_WM_STATE') or []
        icccm = self.property(window, 'WM_STATE') or []
        active = self.property(self.root, '_NET_ACTIVE_WINDOW') or []
        return {'net_hidden': self.atom('_NET_WM_STATE_HIDDEN') in states,
                'wm_state': icccm[0] if icccm else None,
                'active_window': active[0] if active else None,
                'client_list': self.property(self.root, '_NET_CLIENT_LIST') or [],
                'opacity': self.property(window, '_NET_WM_WINDOW_OPACITY'),
                'opacity_lease': self.property(window, '_WACOS_GENIE_OPACITY_LEASE'),
                'pid': self.property(window, '_NET_WM_PID'),
                'title': self.property(window, '_NET_WM_NAME'),
                'root_geometry': self.root_geometry(window)}

    def attributes(self, window):
        value = XWindowAttributes()
        if not self.lib.XGetWindowAttributes(self.display, int(window), C.byref(value)):
            return None
        return {'map_state': value.map_state, 'width': value.width, 'height': value.height,
                'override_redirect': bool(value.override_redirect), 'depth': value.depth}

    def root_geometry(self, window):
        attributes = self.attributes(window)
        if attributes is None:
            return None
        x, y, child = C.c_int(), C.c_int(), C.c_ulong()
        if not self.lib.XTranslateCoordinates(self.display, int(window), self.root, 0, 0,
                                              C.byref(x), C.byref(y), C.byref(child)):
            return None
        return [x.value, y.value, attributes['width'], attributes['height']]

    def children(self, window):
        root, parent, count = C.c_ulong(), C.c_ulong(), C.c_uint()
        data = C.POINTER(C.c_ulong)()
        if not self.lib.XQueryTree(self.display, int(window), C.byref(root), C.byref(parent),
                                   C.byref(data), C.byref(count)):
            return []
        try:
            return [int(data[i]) for i in range(count.value)]
        finally:
            if data:
                self.lib.XFree(data)

    def named_windows(self, pid):
        # KWin reparents normal clients; tooltip overlays may remain root children.
        candidates = set(self.property(self.root, '_NET_CLIENT_LIST') or [])
        for parent in self.children(self.root):
            candidates.add(parent)
            candidates.update(self.children(parent))
        return {wid: self.property(wid, '_NET_WM_NAME') or self.property(wid, 'WM_NAME') or ''
                for wid in candidates if self.property(wid, '_NET_WM_PID') == [pid]}

    def input_rectangles(self, window):
        count, ordering = C.c_int(), C.c_int()
        data = self.shape.XShapeGetRectangles(self.display, int(window), 2,
                                             C.byref(count), C.byref(ordering))  # ShapeInput
        try:
            return [[data[i].x, data[i].y, data[i].width, data[i].height] for i in range(count.value)]
        finally:
            if data:
                self.lib.XFree(data)

    def close(self):
        if self.display:
            self.lib.XCloseDisplay(self.display)
            self.display = None


def thumbnail_match(desktop, source, widths=(43, 44, 45), badge=True):
    """Find the actual captured-window thumbnail; compare masked RGB, not an icon."""
    region = np.asarray(desktop.convert('RGB'), dtype=np.float64)[690:795]
    best = None
    # Source contract: a 48-point tile contains an aspect-preserving .92 image.
    for width in widths:
        height = round(width * source.height / source.width)
        template = np.asarray(source.resize((width, height), Image.Resampling.BILINEAR).convert('RGB'), dtype=np.float64)
        mask = np.ones((height, width), dtype=np.float64)
        mask[[0, -1], :] = 0
        mask[:, [0, -1]] = 0
        if source.mode == 'RGBA':
            mask *= np.asarray(source.resize((width, height), Image.Resampling.BILINEAR))[:, :, 3] > 240
        if badge:
            # Source badge is .40*48 points with .78 inside the screenshot;
            # plus one raster pixel for its boundary. The thumbnail is shorter
            # than the tile, so masking only its bottom third is insufficient.
            mask[max(0, height - 16):, max(0, width - 16):] = 0
        assert mask.sum() > 30, 'Insufficient real artwork pixels for template match'

        scores = np.zeros((region.shape[0] - height + 1, region.shape[1] - width + 1))
        for channel in range(3):
            pixels = region[:, :, channel]
            scores += signal.fftconvolve(pixels * pixels, mask[::-1, ::-1], mode='valid')
            scores -= 2 * signal.fftconvolve(pixels, (template[:, :, channel] * mask)[::-1, ::-1], mode='valid')
            scores += np.sum(template[:, :, channel] ** 2 * mask)
        y, x = np.unravel_index(np.argmin(scores), scores.shape)
        rmse = float(np.sqrt(max(0, scores[y, x]) / (3 * mask.sum())))
        candidate = {'rect': [int(x), int(y + 690), int(x + width), int(y + 690 + height)], 'rmse': rmse}
        if best is None or candidate['rmse'] < best['rmse']:
            best = candidate
    return best


def thumbnail_error_at(desktop, source, rect):
    width, height = rect[2] - rect[0], rect[3] - rect[1]
    expected = np.asarray(source.resize((width, height), Image.Resampling.BILINEAR).convert('RGB'), dtype=float)
    actual = np.asarray(desktop.crop(rect).convert('RGB'), dtype=float)
    mask = np.ones((height, width), dtype=bool)
    mask[[0, -1], :] = False
    mask[:, [0, -1]] = False
    mask[max(0, height - 16):, max(0, width - 16):] = False
    return float(np.sqrt(np.mean((actual[mask] - expected[mask]) ** 2)))


def funnel_measure(picture, background, source_rect):
    """Independent silhouette test: reject a translated/scaled rectangle or trapezoid.

    No production Genie sampling or constants are used. Width variation and a
    least-squares residual of the actual screen edges expose a bent funnel.
    Rounded corners/top chrome are discarded. This is a shape predicate, not
    an assertion that the whole source pixel pipeline already has parity.
    """
    image = np.asarray(picture.convert('RGB'), dtype=np.int16)
    back = np.asarray(background.convert('RGB'), dtype=np.int16)
    mask = np.max(np.abs(image - back), axis=2) > 24
    mask[:45] = False
    mask[690:] = False  # Dock appearance is a separate assertion.
    mask = ndimage.binary_opening(mask, structure=np.ones((3, 3), dtype=bool))
    labels, count = ndimage.label(mask)
    if not count:
        return {'curved': False, 'pixels': 0}
    sizes = np.bincount(labels.ravel())
    sizes[0] = 0
    component = labels == sizes.argmax()
    ys, xs = np.nonzero(component)
    if len(xs) < 1500:
        return {'curved': False, 'pixels': len(xs)}
    top, bottom = int(ys.min()), int(ys.max())
    margin = max(5, (bottom - top) // 10)
    rows, lefts, rights = [], [], []
    for y in range(top + margin, bottom - margin + 1):
        occupied = np.flatnonzero(component[y])
        if len(occupied) >= 20:
            rows.append(y)
            lefts.append(int(occupied[0]))
            rights.append(int(occupied[-1]))
    if len(rows) < 30:
        return {'curved': False, 'pixels': len(xs), 'rows': len(rows)}
    y = np.asarray(rows, dtype=np.float64)
    left, right = np.asarray(lefts), np.asarray(rights)
    residuals = [float(np.sqrt(np.mean((edge - np.polyval(np.polyfit(y, edge, 1), y)) ** 2)))
                 for edge in (left, right)]
    variation = float(np.percentile(right - left, 90) - np.percentile(right - left, 10))
    curved = max(residuals) > 3.5 and variation > (source_rect[2] - source_rect[0]) * .15
    return {'curved': bool(curved), 'pixels': len(xs), 'rows': len(rows),
            'bounds': [int(xs.min()), top, int(xs.max()) + 1, bottom + 1],
            'edge_linear_fit_rmse': residuals, 'width_p90_minus_p10': variation}


def native_scene(args, directory, output, env, observation, event, wait, app_log, result):
    """One real native window: yellow -> WM Iconic -> real Dock image -> same XID."""
    result['native_sampling_manifest'] = {
        'independent_fast_state': bool(getattr(args, 'fast_native_timing', False)),
        'fast_state_requested_sleep_seconds': .002,
        'independent_screen_thread': bool(getattr(args, 'independent_native_frames', False)),
        'screen_requested_interval_seconds': 1 / 30,
        'png_encoding_after_sampling': True,
        'screen_timestamps_are_capture_return_not_render_times': True,
        'timing_gate_minimum_handoff_seconds': .53,
        'timing_gate_minimum_settle_seconds': .28,
        'curve_gate_distinct_shapes': 2,
        'curve_gate_linear_edge_rms_pixels': 3.5}
    binary = directory / 'preview'
    shutil.copy2(args.binary, binary)
    with binary.open('rb') as stream:
        result['binary_sha256'] = hashlib.file_digest(stream, 'sha256').hexdigest()
    (output / 'binary-sha256.txt').write_text(result['binary_sha256'] + '\n')
    fixture = directory / 'fixture'
    picture = Image.new('RGB', (600, 400), '#e8edf3')
    draw = ImageDraw.Draw(picture)
    for row in range(8):
        for col in range(12):
            draw.rectangle((col * 50, row * 50, col * 50 + 49, row * 50 + 49),
                           fill=('#c52b3e', '#2379be', '#46a066', '#edb23b')[(row + col) % 4])
    draw.rectangle((180, 120, 420, 280), fill='#f8f9fc', outline='#22345a', width=8)
    draw.text((215, 190), 'OWNED FINDER', fill='#15243d')
    picture.save(fixture / 'owned-colour-grid.png')
    captures = output / 'captures'
    captures.mkdir()
    canary_log = output / 'click-canary.jsonl'
    canary_command = directory / 'canary-command.json'
    canary_ack = directory / 'canary-ack.json'
    canary_script = directory / 'canary.py'
    canary_script.write_text('import json,sys,time,tkinter as t\nfrom pathlib import Path\n'
                            'w=t.Tk(); w.title("Owned Genie click canary"); w.overrideredirect(True)\n'
                            'w.geometry("140x36+145+150"); w.configure(bg="#bd5c93")\n'
                            'def click(e):\n'
                            ' with open(sys.argv[1],"a") as f: f.write(json.dumps({"time":time.monotonic(),"x":e.x_root,"y":e.y_root})+"\\n")\n'
                            'last=None\n'
                            'def commands():\n'
                            ' global last\n'
                            ' try:\n'
                            '  value=json.loads(Path(sys.argv[2]).read_text())\n'
                            '  if value!=last:\n'
                            '   w.configure(bg=value["colour"]); w.update_idletasks(); last=value\n'
                            '   Path(sys.argv[3]).write_text(json.dumps({"command":value,"time":time.monotonic()}))\n'
                            ' except (FileNotFoundError,json.JSONDecodeError): pass\n'
                            ' w.after(25,commands)\n'
                            'w.bind("<ButtonPress-1>",click)\n'
                            'if len(sys.argv)>2: commands()\n'
                            'w.mainloop()\n')
    canary_arguments = [sys.executable, str(canary_script), str(canary_log)]
    if getattr(args, 'native_cycle_count', 1) > 1:
        canary_arguments.extend([str(canary_command), str(canary_ack)])
    canary = subprocess.Popen(canary_arguments, env=env,
                              stdout=app_log, stderr=app_log)
    arguments = ['--finder', str(fixture)] if args.application == 'finder' else ['--settings']
    app = subprocess.Popen([str(binary), *arguments, '--capture-dir', str(captures), '--quit-after-ms', '150000'],
                           env=env, stdout=app_log, stderr=app_log)
    try:
        def xdo(*values):
            return subprocess.check_output(['xdotool', *map(str, values)], env=env, text=True,
                                           stderr=subprocess.DEVNULL, timeout=5).strip()

        def mapped():
            return {wid: title for wid, title in observation.named_windows(app.pid).items()
                    if (observation.attributes(wid) or {}).get('map_state') == 2}

        title_match = 'Finder' if args.application == 'finder' else '系统设置'
        windows = ready_native_windows(wait, mapped, title_match)
        root = next(wid for wid, title in windows.items() if title == 'WacOS Linux')
        child = next(wid for wid, title in windows.items() if title_match in title)
        result['window_ids'] = {'root': root, 'subject': child, 'initial_title': windows[child]}
        xdo('windowsize', root, 1280, 800)
        xdo('windowmove', root, 0, 0)
        xdo('windowsize', child, 960, 600)
        xdo('windowmove', child, 100, 65)
        canary_id = xdo('search', '--name', '^Owned Genie click canary$').splitlines()[0]
        xdo('windowraise', canary_id)
        xdo('windowraise', child)
        xdo('windowactivate', '--sync', child)
        def run_cycle(output, result):
            """Reuse the existing source assertions, capture fresh source per cycle."""
            result['window_ids']['click_canary'] = int(canary_id)
            if result.get('cycle_index', 1) > 1:
                xdo('windowactivate', '--sync', child)
            time.sleep(.7)
            # Wait for an application-generated native capture only BEFORE motion.
            # Every transition sample below is passive; there are no F12 refreshes.
            captures_before = set(captures.glob('*.png'))
            xdo('key', '--clearmodifiers', 'F12')
            wait(lambda: bool(set(captures.glob('*.png')) - captures_before), 'Native child first render did not complete', 12)
            time.sleep(.25)
            if args.application == 'finder' and result.get('cycle_index', 1) == 1:
                xdo('mousemove', '--window', child, 277, 108)
                xdo('click', 1)
                time.sleep(.15)
                xdo('key', '--clearmodifiers', 'ctrl+4')
                time.sleep(.7)
            xdo('mousemove', 1210, 675)
            time.sleep(.25)
            # The click canary is a separate override-redirect window, never part
            # of the subject screenshot. Hide it only while taking the independent
            # source reference, then map it back for the real pass-through action.
            xdo('windowunmap', canary_id)
            time.sleep(.12)
            before = capture_screen(xdisplay=env['DISPLAY']).convert('RGB')
            xdo('windowmap', canary_id)
            before.save(output / 'before.png')
            geometry = dict(line.split('=', 1) for line in xdo('getwindowgeometry', '--shell', child).splitlines())
            x, y, width, height = (int(geometry[key]) for key in ('X', 'Y', 'WIDTH', 'HEIGHT'))
            source_rect = [x, y, x + width, y + height]
            result['source_rect'] = source_rect
            source = before.crop(source_rect)
            source.save(output / 'source-window.png')
            if args.application == 'finder':
                pixels = np.asarray(source, dtype=np.int16)
                fixture_colours = np.array([[197, 43, 62], [35, 121, 190], [70, 160, 102], [237, 178, 59]], dtype=np.int16)
                colour_pixels = np.zeros(pixels.shape[:2], dtype=bool)
                for colour in fixture_colours:
                    colour_pixels |= np.max(np.abs(pixels - colour), axis=2) < 22
                result['fixture_gallery_colour_pixels'] = int(colour_pixels.sum())
                assert colour_pixels.sum() > 15000, 'Real Finder gallery fixture image has not rendered'
            initial_state = observation.state(child)
            result['initial_window_state'] = initial_state
            assert initial_state['wm_state'] == 1, 'Subject not initially NormalState'
            assert initial_state['opacity_lease'] is None, 'Unexpected initial opacity lease'
            canary_geometry = observation.root_geometry(int(canary_id))
            assert canary_geometry, 'Owned canary geometry unavailable'
            probe_point = [canary_geometry[0] + 30, canary_geometry[1] + 17]
            yellow_local = [49, 26] if args.application == 'finder' else [46, 25]
            result['input_targets'] = {'yellow_local': yellow_local,
                                       'yellow_screen': [x + yellow_local[0], y + yellow_local[1]],
                                       'canary_screen': probe_point}
            fast_timelines = {}

            def verify_restored_body(label):
                # Dock's native scopes already use the independent image/native
                # streams needed to bracket the final frame. Keep the original
                # standalone fixture's sampling contract unchanged.
                if not getattr(args, 'verify_restore_body', False):
                    return
                cx, cy, cw, ch = canary_geometry
                evidence = genie_restored_body.assess(
                    output, source_rect, [cx, cy, cx + cw, cy + ch], label)
                (output / 'restored-body.json').write_text(json.dumps(evidence, indent=2) + '\n')
                result['restored_body'] = evidence
                assert evidence['passed'], 'Final passive restored body failed: ' + str(evidence['checks'])
                result['checks']['restored_body_matches_source_after_snapshot_disappears'] = True

            def motion(label, action, seconds, click_probe=False):
                samples, frames = [], []
                fast_samples = []
                ready, finished = threading.Event(), threading.Event()
                frames_finished = threading.Event()
                fast_progress = threading.Event()
                fast_ready = threading.Event()
                frames_ready = threading.Event()
                fast_enabled = bool(getattr(args, 'fast_native_timing', False))
                independent_frames = bool(getattr(args, 'independent_native_frames', False))
                capture_spans = []
                overlay_window = None
                started = time.monotonic()
                def clock_anchor():
                    before = time.monotonic_ns()
                    utc = time.time_ns()
                    after = time.monotonic_ns()
                    return {'monotonic_before_ns': before, 'utc_unix_ns': utc,
                            'monotonic_after_ns': after}
                clock_start = clock_anchor()
                result.setdefault('motion_origins', {})[label] = started
                failure = []

                def sample():
                    nonlocal overlay_window
                    local = X11(env['DISPLAY'])
                    try:
                        next_frame = 0.0
                        while not finished.is_set():
                            elapsed = time.monotonic() - started
                            names = local.named_windows(app.pid)
                            overlay = next((wid for wid, title in names.items() if title == 'WacOS Genie'), None)
                            if overlay is not None:
                                overlay_window = overlay
                            attributes = local.attributes(overlay) if overlay else None
                            visible = attributes is not None and attributes['map_state'] == 2
                            state = local.state(child)
                            state.update({'seconds': elapsed, 'overlay': overlay, 'overlay_visible': visible,
                                          'overlay_attributes': attributes})
                            if visible:
                                state['overlay_input_rectangles'] = local.input_rectangles(overlay)
                            samples.append(state)
                            if not independent_frames and elapsed >= next_frame:
                                picture = capture_screen(xdisplay=env['DISPLAY']).convert('RGB')
                                frames.append((time.monotonic() - started, picture))
                                next_frame = elapsed + 1 / 30
                            ready.set()
                            time.sleep(.008)
                    except Exception as error:
                        failure.append(str(error))
                        ready.set()
                    finally:
                        local.close()

                def sample_frames():
                    # Screen reads have their own clock; slow tree/protocol queries
                    # must not decide whether an intermediate image is captured.
                    # Keep raw images in memory and encode only after motion ends.
                    next_capture = time.monotonic()
                    try:
                        while not frames_finished.is_set():
                            delay = next_capture - time.monotonic()
                            if delay > 0 and frames_finished.wait(delay):
                                break
                            elapsed, picture, span = capture_frame(env['DISPLAY'], started)
                            capture_finished = started + elapsed
                            frames.append((elapsed, picture))
                            capture_spans.append(span)
                            frames_ready.set()
                            next_capture = max(next_capture + 1 / 30, capture_finished)
                    except Exception as error:
                        failure.append('independent screen sampler: ' + str(error))
                        frames_ready.set()

                def sample_fast():
                    # Dedicated connection and only native state queries: no tree
                    # traversal, screenshot, PNG write, material or alpha probe.
                    local = X11(env['DISPLAY'])
                    hidden = local.atom('_NET_WM_STATE_HIDDEN')
                    above = local.atom('_NET_WM_STATE_ABOVE')
                    try:
                        while not finished.is_set():
                            read_started = time.monotonic()
                            overlay = overlay_window
                            before = local.attributes(overlay) if overlay else None
                            wm_read_started = time.monotonic()
                            wm = local.property(child, 'WM_STATE') or []
                            wm_observed = time.monotonic()
                            states = local.property(child, '_NET_WM_STATE') or []
                            overlay_states = local.property(overlay, '_NET_WM_STATE') if overlay else None
                            after = local.attributes(overlay) if overlay else None
                            read_finished = time.monotonic()
                            mapped_before = bool(before and before['map_state'] == 2)
                            mapped_after = bool(after and after['map_state'] == 2)
                            fast_samples.append({
                                'seconds': wm_observed - started,
                                'read_started_seconds': read_started - started,
                                'wm_read_started_seconds': wm_read_started - started,
                                'read_finished_seconds': read_finished - started,
                                'query_span_ms': (read_finished - read_started) * 1000,
                                'wm_state': wm[0] if wm else None,
                                'net_hidden': hidden in states,
                                'overlay': overlay, 'overlay_mapped_before': mapped_before,
                                'overlay_mapped_after': mapped_after,
                                'overlay_map_state_before': before['map_state'] if before else None,
                                'overlay_map_state_after': after['map_state'] if after else None,
                                'overlay_visible': mapped_before and mapped_after,
                                'overlay_state_available': overlay_states is not None,
                                'overlay_native_above': above in (overlay_states or [])})
                            fast_ready.set()
                            fast_progress.set()
                            time.sleep(.002)
                    except Exception as error:
                        failure.append('fast native state sampler: ' + str(error))
                        fast_ready.set()
                    finally:
                        local.close()
                        fast_progress.set()

                thread = threading.Thread(target=sample, daemon=True)
                fast_thread = threading.Thread(target=sample_fast, daemon=True) if fast_enabled else None
                frames_thread = threading.Thread(target=sample_frames, daemon=True) if independent_frames else None
                thread.start()
                if fast_thread:
                    fast_thread.start()
                if frames_thread:
                    frames_thread.start()
                try:
                    assert ready.wait(5), 'Passive sampler did not start'
                    if fast_thread:
                        assert fast_ready.wait(5), 'Fast native state sampler did not start'
                    if frames_thread:
                        assert frames_ready.wait(5), 'Independent screen sampler did not start'
                    event(label + '_action', subject=child)
                    action()
                    action_time = time.monotonic() - started
                    if click_probe:
                        deadline = time.monotonic() + 5
                        while time.monotonic() < deadline:
                            stream = fast_samples if fast_enabled else samples
                            sample = stream[-1] if stream else None
                            if sample and sample['overlay_visible'] and sample['wm_state'] == 3:
                                dispatch = time.monotonic()
                                xdo('mousemove', *probe_point, 'click', 1)
                                event('click_through_overlay', position=probe_point, overlay=sample['overlay'],
                                      stream='fast' if fast_enabled else 'combined',
                                      dispatch_monotonic=dispatch, return_monotonic=time.monotonic())
                                break
                            time.sleep(.002 if fast_enabled else .01)
                    time.sleep(seconds)
                finally:
                    if frames_thread:
                        shutdown = finish_passive_sampling(
                            frames_thread, frames_finished, (thread, fast_thread), finished,
                            capture_spans, fast_samples, fast_thread, fast_progress)
                        (output / (label + '-sampler-shutdown.json')).write_text(json.dumps(shutdown, indent=2) + '\n')
                    else:
                        # Preserve the standalone fixture's original combined
                        # image/native sampling lifecycle when not opted in.
                        finished.set()
                        thread.join(timeout=5)
                        if fast_thread:
                            fast_thread.join(timeout=5)
                clock_end = clock_anchor()
                assert not thread.is_alive(), 'Passive sampler failed to stop'
                assert fast_thread is None or not fast_thread.is_alive(), 'Fast native state sampler failed to stop'
                assert frames_thread is None or not frames_thread.is_alive(), 'Independent screen sampler failed to stop'
                assert frames_thread is None or shutdown['passed'], shutdown
                assert not failure, failure
                if fast_thread:
                    assert len(fast_samples) >= 10, 'Fast native sampler did not collect a usable event timeline'
                    fast_timelines[label] = fast_samples
                frame_dir = output / label
                frame_dir.mkdir()
                for index, (elapsed, picture) in enumerate(frames):
                    picture.save(frame_dir / f'frame-{index:03}.png')
                trace = {'monotonic_origin': started, 'action_seconds': action_time, 'samples': samples,
                         'clock_anchor_start': clock_start, 'clock_anchor_end': clock_end,
                         'frames': [{'seconds': elapsed, 'path': str((frame_dir / f'frame-{index:03}.png').relative_to(output))}
                                    for index, (elapsed, _) in enumerate(frames)],
                         'capture': 'Pillow XGetImage; target 30 Hz, actual timestamps recorded; not a render-FPS measurement'}
                if fast_thread:
                    trace['fast_timing_samples'] = fast_samples
                    trace['fast_timing_method'] = 'Independent X11 connection; WM_STATE/hidden, overlay ABOVE between two MapState reads; 2ms requested sleep, measured query spans'
                if frames_thread:
                    trace['capture_spans'] = capture_spans
                    trace['sampler_shutdown'] = shutdown
                    trace['capture'] = 'Independent Pillow XGetImage thread, target30Hz; measured timestamps/spans, raw frames retained in memory and PNG encoding only after sampling; no inserted frames or render-FPS claim'
                (output / (label + '-timeline.json')).write_text(json.dumps(trace, indent=2) + '\n')
                return samples, frames

            def yellow():
                xdo('windowactivate', '--sync', child)
                xdo('mousemove', '--window', child, *yellow_local)
                xdo('click', 1)

            minimized_samples, minimized_frames = motion('minimize', yellow, 1.4, click_probe=not args.disabled)
            final_state = observation.state(child)
            assert final_state['wm_state'] == 3 and final_state['net_hidden'], final_state
            assert child in final_state['client_list'], 'Subject was destroyed instead of minimized'
            result['checks']['yellow_minimizes_same_native_xid'] = True
            desktop = capture_screen(xdisplay=env['DISPLAY']).convert('RGB')
            desktop.save(output / 'minimized.png')
            visible = [sample for sample in minimized_samples if sample['overlay_visible']]
            if args.disabled:
                assert not visible, 'genio=0 still presented an animation overlay'
                result['checks']['disabled_has_no_overlay'] = True
                matched = thumbnail_match(desktop, source)
                matched['before_rmse_at_same_rect'] = thumbnail_error_at(before, source, matched['rect'])
                result['thumbnail'] = matched
                assert matched['rmse'] < 26, 'Disabled mode lost the real captured thumbnail: ' + str(matched)
                assert matched['before_rmse_at_same_rect'] - matched['rmse'] > 8, 'Disabled thumbnail is indistinguishable from the old Dock'
                result['checks']['disabled_keeps_actual_thumbnail'] = True
                r = matched['rect']
                def fallback_restore():
                    xdo('mousemove', round((r[0] + r[2]) / 2), round((r[1] + r[3]) / 2))
                    xdo('click', 1)
                fallback_samples, fallback_frames = motion('restore-disabled', fallback_restore, 1.0)
                returned = observation.state(child)
                assert returned['wm_state'] == 1 and not returned['net_hidden'], returned
                assert child in returned['client_list'], 'Disabled restore recreated the native window'
                assert not any(sample['overlay_visible'] for sample in fallback_samples), 'Disabled restore used an overlay'
                assert returned['opacity'] == initial_state['opacity'] and returned['opacity_lease'] is None, returned
                result['checks']['disabled_dock_thumbnail_restores_same_xid_without_overlay'] = True
                fallback_frames[-1][1].save(output / 'restored.png')
                result['final_window_state'] = returned
                verify_restored_body('restore-disabled')
                result['passed'] = True
                return
            assert visible, 'No actual native Genie overlay appeared'
            assert all(sample['active_window'] != sample['overlay'] for sample in visible), 'Overlay stole native focus'
            assert all(not sample['overlay_input_rectangles'] for sample in visible), 'Overlay has a non-empty input region'
            assert canary_log.exists() and canary_log.read_text().strip(), 'Real click was intercepted by the overlay'
            canary_events = [json.loads(line) for line in canary_log.read_text().splitlines()]
            result['click_canary_events'] = canary_events
            origin = result['motion_origins']['minimize']
            if 'minimize' in fast_timelines:
                def click_bracket(click):
                    received = click['time'] - origin
                    if [click['x'], click['y']] != list(probe_point):
                        return None
                    stream = fast_timelines['minimize']
                    before = next((s for s in reversed(stream) if s['read_finished_seconds'] <= received), None)
                    after = next((s for s in stream if s['read_started_seconds'] >= received), None)
                    if (before and after and before['overlay'] == after['overlay'] == visible[0]['overlay']
                            and before['overlay_visible'] and after['overlay_visible']):
                        return {'received_seconds': received, 'before': before, 'after': after}
                    return None
                evidence = [bracket for click in canary_events if (bracket := click_bracket(click))]
                assert evidence, 'Actual canary click lacks completed mapped observations on both sides'
                result['click_through_native_brackets'] = evidence
            else:
                assert any(visible[0]['seconds'] <= click['time'] - origin <= visible[-1]['seconds']
                           for click in canary_events), 'Canary received a click only after the overlay was gone'
            result['checks']['overlay_nonactivating_and_real_click_passes_through'] = True
            assert any(sample['opacity'] == [0] and sample['opacity_lease'] is not None for sample in visible), 'No owned temporary zero-opacity lease observed'
            assert final_state['opacity'] == initial_state['opacity'] and final_state['opacity_lease'] is None, final_state
            result['checks']['minimize_temporary_opacity_lease_restored_exactly'] = True
            assert not minimized_samples[-1]['overlay_visible'], 'Minimize left a visible snapshot overlay'
            matched = thumbnail_match(desktop, source)
            matched['before_rmse_at_same_rect'] = thumbnail_error_at(before, source, matched['rect'])
            result['thumbnail'] = matched
            assert matched['rmse'] < 26, 'Dock does not contain the captured subject window: ' + str(matched)
            assert matched['before_rmse_at_same_rect'] - matched['rmse'] > 8, 'Thumbnail is indistinguishable from the old Dock'
            result['checks']['dock_thumbnail_matches_actual_window'] = True
            measures = []
            for elapsed, frame in minimized_frames:
                states = [sample for sample in minimized_samples if sample['seconds'] <= elapsed]
                if states and states[-1]['wm_state'] == 3 and states[-1]['overlay_visible']:
                    measures.append({'seconds': elapsed, **funnel_measure(frame, desktop, source_rect)})
            result['funnel_frames'] = measures
            # A single anomalous raster is insufficient: require two curved stages.
            curved = [value for value in measures if value['curved']]
            distinct = {(tuple(value['bounds']), value['pixels']) for value in curved}
            result['distinct_curved_shapes'] = len(distinct)
            assert len(distinct) >= 2, 'No two distinct nonlinear funnel silhouettes (repeated screen samples do not count)'
            result['checks']['actual_pixels_form_nonlinear_funnel'] = True
            best = max(curved, key=lambda value: max(value['edge_linear_fit_rmse']))
            nearest = min(minimized_frames, key=lambda value: abs(value[0] - best['seconds']))
            nearest[1].save(output / 'funnel-middle.png')
            r = matched['rect']

            def restore():
                # Real click on the matched screenshot, no WM activation shortcut.
                xdo('mousemove', round((r[0] + r[2]) / 2), round((r[1] + r[3]) / 2))
                xdo('click', 1)

            restore_samples, restore_frames = motion('restore', restore, 2.0)
            returned = observation.state(child)
            assert returned['wm_state'] == 1 and not returned['net_hidden'], returned
            assert child in returned['client_list'], 'Restore recreated the subject under a different XID'
            result['checks']['dock_restores_same_native_xid'] = True
            overlay_visible = [sample for sample in restore_samples if sample['overlay_visible']]
            assert overlay_visible, 'Restore skipped the reverse animation'
            timing_samples = fast_timelines.get('restore', restore_samples)
            timing_visible = [sample for sample in timing_samples if sample['overlay_visible']]
            assert timing_visible, 'Native timing stream did not observe a mapped restore overlay'
            first_overlay = timing_visible[0]['seconds']
            first_normal = next(sample['seconds'] for sample in timing_samples
                                if sample['seconds'] >= first_overlay and sample['wm_state'] == 1)
            # In fast mode the final confirmed map read happened after read-start,
            # whereas NormalState was already true by its recorded WM read-end.
            # Using these endpoints gives a conservative observed settle interval.
            last_overlay = timing_visible[-1].get('read_started_seconds', timing_visible[-1]['seconds'])
            result['restore_handoff'] = {'overlay_to_normal_seconds': first_normal - first_overlay,
                                         'normal_to_last_visible_overlay_seconds': last_overlay - first_normal,
                                         'source_end_ms': 600, 'source_settle_ms': 320,
                                         'timing_stream': 'independent-fast-native' if 'restore' in fast_timelines else 'original-full-observer',
                                         'timing_samples': len(timing_samples),
                                         'maximum_query_span_ms': max((sample.get('query_span_ms', 0) for sample in timing_samples), default=0),
                                         'observation': 'X11 map/WM state sampling; compositor/frame presentation adds uncertainty'}
            assert first_normal - first_overlay >= .53, 'Real window restored before the source 600ms handoff'
            assert last_overlay - first_normal >= .28, 'Restore snapshot did not cover the source 320ms settle'
            assert not restore_samples[-1]['overlay_visible'], 'Restore left a visible snapshot overlay'
            assert all(sample['active_window'] != sample['overlay'] for sample in overlay_visible), 'Restore overlay stole focus'
            result['checks']['restore_handoff_settle_and_snapshot_cleanup'] = True
            restore_frames[-1][1].save(output / 'restored.png')
            assert returned['opacity'] == initial_state['opacity'] and returned['opacity_lease'] is None, returned
            result['checks']['restore_opacity_lease_restored_exactly'] = True
            result['final_window_state'] = returned
            verify_restored_body('restore')
            result['passed'] = True

        cycle_count = int(getattr(args, 'native_cycle_count', 1))
        assert cycle_count in (1, 2), 'Fixture supports one ordinary or two lifecycle cycles'
        if cycle_count == 1:
            run_cycle(output, result)
            return
        assert not args.disabled, 'Repeated native lifecycle scope requires enabled motion'
        hook = getattr(args, 'native_cycle_hook', None)
        assert hook is not None, 'Repeated lifecycle scope requires an explicit owned-desktop hook'
        hidden_candidates = []
        def hidden_ready():
            names = observation.named_windows(app.pid)
            ids = [wid for wid, title in names.items() if title == 'WacOS Genie'
                   and (observation.attributes(wid) or {}).get('map_state') == 0]
            hidden_candidates.append(ids)
            return len(ids) == 1 and len(hidden_candidates) >= 2 and hidden_candidates[-2] == ids
        wait(hidden_ready, 'Same owned Genie XID was not actually observed IsUnmapped before the first cycle', 20)
        overlay = hidden_candidates[-1][0]
        names = observation.named_windows(app.pid)
        dock_ids = [wid for wid, title in names.items() if title == 'WacOS Dock']
        assert len(dock_ids) == 1, 'Expected one owned native Dock'
        ids = {'root': root, 'subject': child, 'overlay': overlay, 'dock': dock_ids[0], 'canary': int(canary_id)}
        result['lifecycle_native_ids'] = ids
        result['hidden_overlay_readiness'] = {'observed_xid': overlay, 'successive_actual_map_state': [0, 0]}
        result['cycles'] = []
        for cycle_index in range(cycle_count):
            cycle_output = output / f'cycle-{cycle_index + 1:02}'
            cycle_output.mkdir()
            cycle_result = {'passed': False, 'checks': {}, 'cycle_index': cycle_index + 1,
                            'window_ids': dict(result['window_ids']),
                            'binary_sha256': result['binary_sha256'], 'native_sampling_manifest': result['native_sampling_manifest']}
            cycle_result.update({key: result[key] for key in ('harness_sha256', 'isolation_harness_sha256') if key in result})
            cycle_result['session_manifest'] = '../results.json'
            (cycle_output / 'binary-sha256.txt').write_text(result['binary_sha256'] + '\n')
            result['cycles'].append({'directory': cycle_output.name, 'result': cycle_result})
            session = {'index': cycle_index, 'output': cycle_output, 'result': cycle_result,
                       'ids': ids, 'app_pid': app.pid, 'xdo': xdo, 'wait': wait,
                       'observation': observation, 'event': event, 'env': env,
                       'canary_command': canary_command, 'canary_ack': canary_ack}
            def core():
                hook('before', session)
                run_cycle(cycle_output, cycle_result)

            def verify_ids():
                names = observation.named_windows(app.pid)
                assert all(wid in names for key, wid in ids.items() if key != 'canary'), 'A native application window was recreated'
                assert observation.attributes(overlay)['map_state'] == 0, 'Overlay did not return to IsUnmapped'
                observed = set()
                for phase in ('minimize', 'restore'):
                    timeline = json.loads((cycle_output / (phase + '-timeline.json')).read_text())
                    observed.update(s['overlay'] for s in timeline['samples'] if s.get('overlay') is not None)
                assert observed == {overlay}, 'Motion used a different native overlay XID'
                cycle_result['reused_native_ids'] = dict(ids)

            def observe_safety():
                subject = observation.state(child)
                attributes = observation.attributes(overlay)
                overlay_pid = observation.property(overlay, '_NET_WM_PID')
                overlay_title = observation.property(overlay, '_NET_WM_NAME')
                allowed = (subject['wm_state'] == 1 and not subject['net_hidden']
                           and child in subject['client_list']
                           and (attributes or {}).get('map_state') == 0
                           and overlay_pid == [app.pid] and overlay_title == 'WacOS Genie')
                return {'allowed': allowed, 'subject': subject, 'overlay_xid': overlay,
                        'overlay_attributes': attributes, 'overlay_pid': overlay_pid,
                        'overlay_title': overlay_title,
                        'reason': 'Source cycle and identities completed; fresh same-subject Normal/nonhidden and owned same-overlay IsUnmapped required'}

            def capture_failure():
                try:
                    capture_screen(xdisplay=env['DISPLAY']).save(cycle_output / 'failure-before-cleanup.png')
                    cycle_result['failure_native_state'] = observation.state(child)
                except Exception as capture_error:
                    cycle_result['failure_capture_error'] = str(capture_error)

            try:
                collect_cycle_evidence(core, verify_ids, lambda: hook('after', session),
                                       observe_safety, capture_failure, cycle_result)
            finally:
                (cycle_output / 'results.json').write_text(json.dumps(cycle_result, ensure_ascii=False, indent=2) + '\n')
        result['checks']['two_cycles_reuse_actual_root_subject_dock_and_overlay_xids'] = True
        failed_cycles = [cycle['result']['cycle_index'] for cycle in result['cycles'] if not cycle['result']['passed']]
        assert not failed_cycles, 'Completed native cycles retained failed extra evidence: ' + str(failed_cycles)
        result['passed'] = True
    finally:
        stop(app)
        stop(canary)
        result['native_processes_reaped'] = app.poll() is not None and canary.poll() is not None


def isolated(args):
    output = args.output
    result = {'passed': False, 'scope': 'compositor-only' if args.compositor_only else args.application,
              'genio_enabled': not args.disabled, 'wm_default_effects': args.wm_effects,
              'events': [], 'checks': {}, 'capture_method': 'passive owned X11 framebuffer'}
    shutil.copy2(Path(__file__), output / 'harness.py')
    result['harness_sha256'] = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    (output / 'harness-sha256.txt').write_text(result['harness_sha256'] + '\n')
    server = wm = app = None
    observation = None
    started = time.monotonic()

    def event(kind, **detail):
        result['events'].append({'event': kind, 'seconds': round(time.monotonic() - started, 6),
                                'utc': datetime.now(timezone.utc).isoformat(), **detail})
        (output / 'events.json').write_text(json.dumps(result['events'], ensure_ascii=False, indent=2) + '\n')

    def wait(predicate, message, timeout=15):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if predicate():
                return
            time.sleep(.05)
        raise AssertionError(message)

    try:
        with tempfile.TemporaryDirectory(prefix='wacos-genie-native-') as name:
            directory = Path(name)
            config, data, runtime = (directory / key for key in ('config', 'data', 'runtime'))
            runtime.mkdir(mode=0o700)
            (config / 'wacos-linux-preview').mkdir(parents=True)
            (data / 'applications').mkdir(parents=True)
            (directory / 'system').mkdir()
            fixture = directory / 'fixture'
            fixture.mkdir()
            # KWin's own minimize/restore effects are off: only WacOS may supply
            # the transition under test. Compositing itself MUST stay enabled.
            wm_config = ('[Compositing]\nEnabled=true\nBackend=OpenGL\nOpenGLIsUnsafe=false\nGLCore=false\n'
                         '[Windows]\nFocusPolicy=ClickToFocus\n')
            if not args.wm_effects:
                wm_config += ('[Plugins]\nmagiclampEnabled=false\nsquashEnabled=false\nfadeEnabled=false\n'
                              'fadingpopupsEnabled=false\nslidingpopupsEnabled=false\ntranslucencyEnabled=false\n'
                              'blurEnabled=false\nscissorEnabled=false\n')
                (config / 'kdeglobals').write_text('[KDE]\nAnimationDurationFactor=0\n')
                (output / 'fixture-kdeglobals').write_text('[KDE]\nAnimationDurationFactor=0\n')
            (config / 'kwinrc').write_text(wm_config)
            (output / 'fixture-kwinrc').write_text(wm_config)
            state = {'dark': False, 'magnify': False, 'reduce_motion': False,
                     'pins': ['wacos-finder.desktop', 'wacos-settings.desktop'],
                     'preferences': {'appearance_source': 'light', 'genio': '0' if args.disabled else '1',
                                     'dock_minimizar_no_icone': '0', 'dock_rotulos': '0',
                                     'dock_launchpad': '0', 'dock_downloads': '0', 'tamanho': '48'}}
            (config / 'wacos-linux-preview/state.json').write_text(json.dumps(state))
            (output / 'initial-state.json').write_text(json.dumps(state, indent=2) + '\n')
            (config / 'user-dirs.dirs').write_text(''.join(
                f'XDG_{key}_DIR="{fixture}"\n'
                for key in ('DESKTOP', 'DOWNLOAD', 'DOCUMENTS', 'PICTURES', 'MUSIC', 'VIDEOS')))
            fake_bin = directory / 'bin'
            fake_bin.mkdir()
            for program in ('nmcli', 'bluetoothctl', 'pactl', 'brightnessctl', 'xdg-open', 'deepin-terminal'):
                path = fake_bin / program
                path.write_text('#!/bin/sh\nexit 2\n')
                path.chmod(0o755)
            reader, writer = os.pipe()
            with (output / 'xvfb.log').open('w') as xvfb_log, (output / 'wm.log').open('w') as wm_log, (output / 'app.log').open('w') as app_log:
                server_command = ['Xvfb', '-displayfd', str(writer), '-screen', '0', '1280x800x24',
                                  '+extension', 'GLX', '+extension', 'COMPOSITE', '-nolisten', 'tcp']
                server = subprocess.Popen(server_command, pass_fds=(writer,), stdout=xvfb_log, stderr=xvfb_log)
                os.close(writer)
                try:
                    assert select.select([reader], [], [], 5)[0], 'Private Xvfb did not start'
                    number = os.read(reader, 64).decode().strip()
                finally:
                    os.close(reader)
                assert number.isdigit() and int(number) != 0, 'Refusing non-owned or :0 display'
                env = dict(os.environ, DISPLAY=':' + number, XDG_CONFIG_HOME=str(config),
                           XDG_DATA_HOME=str(data), XDG_DATA_DIRS=str(directory / 'system'),
                           XDG_CACHE_HOME=str(directory / 'cache'), XDG_RUNTIME_DIR=str(runtime),
                           XDG_SESSION_TYPE='x11', GIO_USE_VFS='local', GIO_USE_VOLUME_MONITOR='unix',
                           GSETTINGS_SCHEMA_DIR='/usr/share/glib-2.0/schemas',
                           DBUS_SYSTEM_BUS_ADDRESS='unix:path=' + str(runtime / 'no-system-bus'),
                           LIBGL_ALWAYS_SOFTWARE='1', WINIT_X11_SCALE_FACTOR='1', KWIN_COMPOSE='O2',
                           KWIN_OPENGL_INTERFACE='glx', QT_QPA_PLATFORM='xcb', QT_QUICK_BACKEND='software',
                           PATH=str(fake_bin) + ':' + os.environ.get('PATH', ''))
                env.pop('WAYLAND_DISPLAY', None)
                env.pop('XAUTHORITY', None)
                result['environment'] = {'display': env['DISPLAY'], 'temporary_xdg': True,
                    'private_dbus': True, 'owned_wm': True, 'software_gl': True,
                    'KWIN_COMPOSE': env['KWIN_COMPOSE'], 'xvfb_command': server_command}
                observation = X11(env['DISPLAY'])
                wm_command = ['kwin_x11', '--replace']
                wm = subprocess.Popen(wm_command, env=env, stdout=wm_log, stderr=wm_log)
                event('start_compositor', pid=wm.pid, command=wm_command)
                wait(lambda: bool(observation.property(observation.root, '_NET_SUPPORTING_WM_CHECK')),
                     'Private KWin did not advertise its WM check')
                wait(lambda: observation.owner('_NET_WM_CM_S0') != 0,
                     'Real X11 compositor selection _NET_WM_CM_S0 has no owner')
                owner = observation.owner('_NET_WM_CM_S0')
                support = subprocess.check_output(['gdbus', 'call', '--session', '--dest', 'org.kde.KWin',
                    '--object-path', '/KWin', '--method', 'org.kde.KWin.supportInformation'],
                    env=env, text=True, stderr=subprocess.STDOUT, timeout=15)
                (output / 'kwin-support.txt').write_text(support)
                active = subprocess.check_output(['gdbus', 'call', '--session', '--dest', 'org.kde.KWin',
                    '--object-path', '/Compositor', '--method', 'org.freedesktop.DBus.Properties.Get',
                    'org.kde.kwin.Compositing', 'active'], env=env, text=True,
                    stderr=subprocess.STDOUT, timeout=5)
                glx = subprocess.check_output(['glxinfo', '-B'], env=env, text=True,
                                              stderr=subprocess.STDOUT, timeout=15)
                (output / 'glxinfo.txt').write_text(glx)
                result['compositor'] = {'selection': '_NET_WM_CM_S0', 'owner': owner,
                    'owner_name': observation.property(owner, '_NET_WM_NAME'), 'dbus_active': active.strip(),
                    'support_file': 'kwin-support.txt', 'glxinfo_file': 'glxinfo.txt'}
                assert '<true>' in active, 'KWin compositing is not active: ' + active
                assert 'Compositing Type: OpenGL' in support, 'KWin did not choose OpenGL compositing'
                assert 'llvmpipe' in glx.lower() or 'softpipe' in glx.lower(), 'Expected isolated software OpenGL'
                result['checks']['real_compositor_selection_and_active_opengl'] = True
                event('compositor_verified', **result['compositor'])
                if not args.compositor_only:
                    native_scene(args, directory, output, env, observation, event, wait, app_log, result)
                result['passed'] = True
    except Exception as error:
        result['error'] = f'{type(error).__name__}: {error}'
        result['traceback'] = traceback.format_exc()
        if observation is not None:
            try:
                capture_screen(xdisplay=env['DISPLAY']).save(output / 'failure.png')
            except Exception as capture_error:
                result['failure_capture_error'] = str(capture_error)
    finally:
        stop(app)
        stop(wm)
        if observation:
            observation.close()
        stop(server)
        result['owned_processes_reaped'] = all(p is None or p.poll() is not None for p in (app, wm, server))
        (output / 'results.json').write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n')
    print(json.dumps({'output': str(output), 'passed': result['passed'],
                      'checks': result['checks'], 'error': result.get('error')}, ensure_ascii=False, indent=2))
    return 0 if result['passed'] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, default=PROJECT / 'target/debug/wacos-linux-preview')
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/genie-native-ui')
    parser.add_argument('--compositor-only', action='store_true')
    parser.add_argument('--application', choices=('finder', 'settings'), default='finder')
    parser.add_argument('--disabled', action='store_true', help='Verify genio=0 native fallback')
    parser.add_argument('--wm-effects', action='store_true',
                        help='Retain private KWin default plugins and animation duration; never use host config')
    parser.add_argument('--isolated', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.isolated:
        return isolated(args)
    for tool in ('Xvfb', 'kwin_x11', 'xdotool', 'xprop', 'wmctrl', 'gdbus', 'glxinfo', 'dbus-run-session'):
        if shutil.which(tool) is None:
            parser.error('Missing required tool: ' + tool)
    args.output.mkdir(parents=True, exist_ok=True)
    args.output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    bus = args.output / 'dbus-session.conf'
    bus.write_text('<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context="default"><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>')
    command = ['dbus-run-session', '--config-file', str(bus), '--', sys.executable, str(Path(__file__).resolve()),
               '--isolated', '--output', str(args.output), '--binary', str(args.binary.resolve()),
               '--application', args.application]
    if args.compositor_only:
        command.append('--compositor-only')
    if args.disabled:
        command.append('--disabled')
    if args.wm_effects:
        command.append('--wm-effects')
    return subprocess.run(command, timeout=180).returncode


if __name__ == '__main__':
    raise SystemExit(main())
