#!/usr/bin/env python3
"""CPU-only evidence contract tests; no X11 connection or application launch."""
import copy
import ctypes as C
import hashlib
import json
from pathlib import Path
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import genie_native_ui as fixture
from dock_native_ui import (DockObservation, XImagePrefix, classify_preparation,
                            observe_genie_mapping, observe_genie_stable_order,
                            summarize_native_stacking, SOURCE_X11, validate_atomic_probe_owner)

PROJECT = Path(__file__).resolve().parents[1]


def probe():
    snapshot = {
        'available': True, 'mapped': [True, True], 'overlay': 22,
        'overlay_ancestor': 23, 'overlay_geometry': [10, 20, 30, 40],
        'overlay_ancestor_geometry': [10, 20, 30, 40], 'dock_above': False,
        'overlay_above': False, 'input_rectangles': [],
        'focus': {'window': 8, 'available': True}, 'active': 8,
        'properties': {'type': 'utility'}, 'dock_attributes': {'map_state': 2}}
    return {'before': snapshot, 'after': copy.deepcopy(snapshot),
            'first_mapping': True, 'content_seen_before': False,
            'pixels': {'available': True, 'source_drawable': 23,
                       'client_geometry': [10, 20, 30, 40],
                       'source_geometry': [10, 20, 30, 40], 'full_surface_size': [30, 40],
                       'full_surface_max_rgba': [0, 0, 0, 0], 'full_surface_nonzero_values': 0}}


class CpuBufferObservation(DockObservation):
    """Only the X server boundary is substituted; actual read/copy/decode runs.

    The ctypes XImage contains real owned test bytes. Destroying the image
    overwrites that allocation, so a lazy borrowed read cannot pass unnoticed.
    No display/library initialization or native window is used by these tests.
    """
    def __init__(self, nonzero=False, fail_image=False, change_during_read=False):
        self.events = []
        self.native = copy.deepcopy(probe()['before'])
        self.native.update(overlay_geometry=[10, 20, 3, 2],
                           overlay_ancestor_geometry=[10, 20, 3, 2])
        self.display = None
        self.composite_error = None
        self.buffer = C.create_string_buffer(24)
        if nonzero:
            # Packed little-endian ARGB, red channel one, alpha zero.
            self.buffer[2] = b'\x01'
        self.image = XImagePrefix(width=3, height=2, data=C.addressof(self.buffer),
                                  byte_order=0, depth=32, bytes_per_line=12,
                                  bits_per_pixel=32, red_mask=0x00ff0000,
                                  green_mask=0x0000ff00, blue_mask=0x000000ff)
        self.composite = SimpleNamespace(XCompositeNameWindowPixmap=lambda *_: 123)
        self.lib = SimpleNamespace(XGetGeometry=self.geometry,
                                   XGetWindowAttributes=lambda *_: 0,
                                   XGetImage=self.get_image,
                                   XDestroyImage=self.destroy_image,
                                   XFreePixmap=lambda *_: self.events.append('free_pixmap'))
        self.fail_image = fail_image
        self.change_during_read = change_during_read
        self.snapshot_count = 0
        self.after_span = None
        self.decode_entered = None
        self.decode_release = None

    def root_geometry(self, _window):
        return [10, 20, 3, 2]

    def ancestor(self, _window):
        return 23

    def geometry(self, _display, _pixmap, _root, _x, _y, width, height, _border, depth):
        for pointer, value in ((width, 3), (height, 2), (depth, 32)):
            C.cast(pointer, C.POINTER(C.c_uint)).contents.value = value
        return 1

    def get_image(self, *_args):
        self.events.append('get_image')
        if self.change_during_read:
            self.native['dock_above'] = True
            self.events.append('stack_changed_during_read')
        return None if self.fail_image else C.pointer(self.image)

    def destroy_image(self, _image):
        self.events.append('destroy_image')
        C.memset(self.image.data, 0xee, 24)

    def preparation_snapshot(self, _dock, _overlay):
        started = time.monotonic()
        name = 'before' if self.snapshot_count == 0 else 'after'
        self.snapshot_count += 1
        self.events.append(name)
        snapshot = copy.deepcopy(self.native)
        span = {'started_monotonic': started, 'finished_monotonic': time.monotonic()}
        if name == 'after':
            self.after_span = span
        return snapshot, span

    def _decode_alpha(self, reading):
        self.events.append('decode_entered')
        if self.decode_entered is not None:
            self.decode_entered.set()
            if not self.decode_release.wait(3):
                raise RuntimeError('Test did not release the deliberately blocked decoder')
        result = super()._decode_alpha(reading)
        self.events.append('decode_finished')
        return result


class RawReadBracket(unittest.TestCase):
    def test_delayed_decode_cannot_extend_native_bracket_or_borrow_destroyed_bytes(self):
        observer = CpuBufferObservation()
        observer.decode_entered = threading.Event()
        observer.decode_release = threading.Event()
        completed = threading.Event()
        outcome, failures = [], []

        def run():
            try:
                outcome.append(observer.preparation_probe(11, 22))
            except BaseException as error:
                failures.append(error)
            finally:
                completed.set()

        worker = threading.Thread(target=run)
        worker.start()
        try:
            self.assertTrue(observer.decode_entered.wait(2))
            # No timed sleep: decoding is blocked until this thread proves the
            # after-snapshot and resource release have already happened.
            self.assertEqual(observer.events, ['before', 'get_image', 'after',
                                               'destroy_image', 'free_pixmap', 'decode_entered'])
            self.assertEqual(observer.snapshot_count, 2)
            self.assertIsNotNone(observer.after_span)
            bracket_finished = observer.after_span['finished_monotonic']
            self.assertFalse(completed.is_set())
            # A subsequent real state change in this stand-in native boundary
            # cannot retroactively alter the already captured after-snapshot.
            observer.native['dock_above'] = True
            release_time = time.monotonic()
        finally:
            observer.decode_release.set()
            worker.join(3)
        self.assertFalse(worker.is_alive())
        self.assertEqual(failures, [])
        evidence = outcome[0]
        self.assertEqual(evidence['before'], evidence['after'])
        pixels = evidence['pixels']
        self.assertEqual(pixels['full_surface_pixels_sha256'], hashlib.sha256(bytes(24)).hexdigest())
        self.assertEqual(pixels['full_surface_max_rgba'], [0, 0, 0, 0])
        self.assertEqual(classify_preparation(evidence, True, False)['classification'], 'transparent_preparation')
        self.assertLessEqual(pixels['xgetimage_started_monotonic'], pixels['xgetimage_returned_monotonic'])
        self.assertLessEqual(pixels['xgetimage_returned_monotonic'], pixels['rawcopy_finished_monotonic'])
        self.assertLessEqual(pixels['rawcopy_finished_monotonic'], evidence['after_span']['started_monotonic'])
        self.assertLessEqual(bracket_finished, release_time)
        self.assertLessEqual(release_time, pixels['decode_started_monotonic'])
        self.assertLessEqual(pixels['decode_started_monotonic'], pixels['decode_finished_monotonic'])

    def test_actual_read_boundary_stack_change_stays_unknown(self):
        observer = CpuBufferObservation(change_during_read=True)
        evidence = observer.preparation_probe(11, 22)
        self.assertEqual(observer.events, ['before', 'get_image', 'stack_changed_during_read',
                                           'after', 'destroy_image', 'free_pixmap',
                                           'decode_entered', 'decode_finished'])
        self.assertFalse(evidence['before']['dock_above'])
        self.assertTrue(evidence['after']['dock_above'])
        self.assertEqual(evidence['pixels']['full_surface_nonzero_values'], 0)
        self.assertEqual(classify_preparation(evidence, True, False)['classification'], 'unknown')

    def test_failed_native_read_still_brackets_and_releases_without_inventing_zero(self):
        observer = CpuBufferObservation(fail_image=True)
        evidence = observer.preparation_probe(11, 22)
        self.assertEqual(observer.events, ['before', 'get_image', 'after', 'free_pixmap',
                                           'decode_entered', 'decode_finished'])
        self.assertFalse(evidence['pixels']['available'])
        self.assertNotIn('full_surface_max_rgba', evidence['pixels'])
        self.assertEqual(classify_preparation(evidence, True, False)['classification'], 'unknown')

    def test_frozen_nonzero_rgb_with_zero_alpha_still_fails(self):
        observer = CpuBufferObservation(nonzero=True)
        evidence = observer.preparation_probe(11, 22)
        self.assertEqual(observer.events, ['before', 'get_image', 'after', 'destroy_image',
                                           'free_pixmap', 'decode_entered', 'decode_finished'])
        self.assertEqual(evidence['pixels']['full_surface_max_rgba'], [1, 0, 0, 0])
        self.assertEqual(evidence['pixels']['full_surface_nonzero_values'], 1)
        self.assertEqual(classify_preparation(evidence, True, False)['classification'], 'visible_bad')

    def test_032436_changed_bracket_retains_original_unknown_failure(self):
        path = PROJECT / 'artifacts/dock-native-ui/run-20261209-032436-8mg5nlbi/minimize-timeline.json'
        before_hash = hashlib.sha256(path.read_bytes()).hexdigest()
        timeline = json.loads(path.read_text())
        changed = [sample for sample in timeline['samples']
                   if (sample.get('genie_preparation_probe') or {}).get('before', {}).get('dock_above') is False
                   and (sample.get('genie_preparation_probe') or {}).get('after', {}).get('dock_above') is True]
        self.assertEqual(len(changed), 1)
        evidence = changed[0]['genie_preparation_probe']
        self.assertEqual(evidence['pixels']['full_surface_max_rgba'], [0, 0, 0, 0])
        self.assertEqual(classify_preparation(evidence, True, False)['classification'], 'unknown')
        checked = summarize_native_stacking(timeline)
        self.assertIn(changed[0]['seconds'], checked['unresolved_fault_seconds'])
        self.assertFalse(checked['accepted_visible_content_and_input_contract'])
        self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), before_hash)


class CpuAtomicObservation(CpuBufferObservation):
    def __init__(self, **kwargs):
        super().__init__(**kwargs)
        self.display = object()
        self.grabbed = False
        self.pending_stack_change = False
        self.lib.XGrabServer = self.grab_server
        self.lib.XUngrabServer = self.ungrab_server
        self.lib.XSync = self.sync

    def _atomic_probe_owner(self):
        self.events.append('guard')
        return {'display': ':77', 'server_pid': 123, 'cpu_test': True}

    def grab_server(self, display):
        assert display is self.display and not self.grabbed
        self.events.append('grab')
        self.grabbed = True

    def ungrab_server(self, display):
        assert display is self.display and self.grabbed
        self.events.append('ungrab')
        self.grabbed = False
        if self.pending_stack_change:
            self.native['dock_above'] = True
            self.events.append('queued_stack_change_applied')

    def sync(self, display, discard):
        assert display is self.display and discard is False
        self.events.append('sync')

    def get_image(self, *args):
        if self.change_during_read and self.grabbed:
            self.events.append('external_stack_change_queued')
            self.pending_stack_change = True
            self.change_during_read = False
        return super().get_image(*args)

    def _decode_alpha(self, reading):
        assert not self.grabbed, 'Decoding must never hold the X server'
        return super()._decode_alpha(reading)


class AtomicReadBracket(unittest.TestCase):
    def test_only_actual_owned_nonzero_local_xvfb_is_authorized(self):
        values = dict(display=':77', lock_pid=321, peer_pid=321, peer_uid=1000,
                      server_parent=456, executable='/usr/bin/Xvfb',
                      command=['Xvfb', '-displayfd', '4', '-screen', '0', '1280x800x24',
                               '-nolisten', 'tcp'], own_pid=456, own_uid=1000)
        self.assertEqual(validate_atomic_probe_owner(**values)['server_pid'], 321)
        no_lock = {**values, 'lock_pid': None}
        actual = validate_atomic_probe_owner(**no_lock)
        self.assertEqual(actual['server_pid'], 321)
        self.assertFalse(actual['legacy_lock_present'])
        for change in ({'peer_pid': 0}, {'peer_pid': -1}, {'peer_uid': 0},
                       {'server_parent': 900}, {'display': ':0'},
                       {'executable': '/usr/bin/Xorg'}, {'command': ['Xvfb', ':77']}):
            with self.subTest(lockless_change=change), self.assertRaises(RuntimeError):
                validate_atomic_probe_owner(**{**no_lock, **change})
        for change in ({'display': ':0'}, {'display': ':0.0'}, {'display': 'localhost:77'},
                       {'display': ':00'}, {'peer_pid': 900}, {'peer_uid': 0},
                       {'lock_pid': 0}, {'server_parent': 900}, {'executable': '/usr/bin/Xorg'},
                       {'command': ['Xvfb', ':77']}, {'command': ['Xorg', '-displayfd', '4',
                                                                '-screen', '0', '-nolisten', 'tcp']}):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                validate_atomic_probe_owner(**{**values, **change})

    def test_stack_change_waits_until_after_snapshot_and_decode_runs_ungrabbed(self):
        observer = CpuAtomicObservation(change_during_read=True)
        evidence = observer.preparation_probe(11, 22, atomic=True)
        self.assertEqual(observer.events, ['guard', 'grab', 'sync', 'before',
            'external_stack_change_queued', 'get_image', 'after', 'destroy_image', 'free_pixmap',
            'ungrab', 'queued_stack_change_applied', 'sync', 'decode_entered', 'decode_finished'])
        self.assertFalse(observer.grabbed)
        self.assertTrue(observer.native['dock_above'])
        self.assertFalse(evidence['before']['dock_above'])
        self.assertEqual(evidence['before'], evidence['after'])
        self.assertEqual(evidence['pixels']['full_surface_pixels_sha256'], hashlib.sha256(bytes(24)).hexdigest())
        self.assertEqual(classify_preparation(evidence, True, False)['classification'], 'transparent_preparation')
        self.assertLessEqual(evidence['server_grab']['acquired_monotonic'], evidence['before_span']['started_monotonic'])
        self.assertLessEqual(evidence['after_span']['finished_monotonic'], evidence['server_grab']['release_started_monotonic'])
        self.assertLessEqual(evidence['server_grab']['released_monotonic'], evidence['pixels']['decode_started_monotonic'])

    def test_nonzero_and_failed_image_keep_original_strict_classification(self):
        for kwargs, expected in [({'nonzero': True}, 'visible_bad'), ({'fail_image': True}, 'unknown')]:
            with self.subTest(kwargs=kwargs):
                observer = CpuAtomicObservation(**kwargs)
                evidence = observer.preparation_probe(11, 22, atomic=True)
                self.assertFalse(observer.grabbed)
                self.assertEqual(classify_preparation(evidence, True, False)['classification'], expected)
                self.assertLess(observer.events.index('after'), observer.events.index('ungrab'))
                self.assertLess(observer.events.index('ungrab'), observer.events.index('decode_entered'))

    def test_before_after_and_acquisition_exceptions_always_release_same_connection(self):
        for failing in ('before', 'after', 'acquisition'):
            with self.subTest(failing=failing):
                observer = CpuAtomicObservation()
                snapshot = observer.preparation_snapshot

                def fail_snapshot(*args):
                    if observer.snapshot_count == (0 if failing == 'before' else 1):
                        raise RuntimeError('deliberate ' + failing)
                    return snapshot(*args)

                if failing == 'acquisition':
                    original_sync = observer.sync

                    def fail_sync(*args):
                        original_sync(*args)
                        if observer.grabbed:
                            raise RuntimeError('deliberate acquisition')

                    observer.lib.XSync = fail_sync
                else:
                    observer.preparation_snapshot = fail_snapshot
                with self.assertRaisesRegex(RuntimeError, 'deliberate'):
                    observer.preparation_probe(11, 22, atomic=True)
                unlocked = fixture.SCREEN_CAPTURE_LOCK.acquire(blocking=False)
                if unlocked:
                    fixture.SCREEN_CAPTURE_LOCK.release()
                self.assertTrue(unlocked, 'exception must release the shared capture lock')
                self.assertFalse(observer.grabbed)
                self.assertEqual(observer.events[-2:], ['ungrab', 'sync'])
                self.assertNotIn('decode_entered', observer.events)
                if failing == 'after':
                    self.assertIn('destroy_image', observer.events)
                    self.assertIn('free_pixmap', observer.events)

    def test_failed_ownership_guard_does_not_grab_or_read(self):
        observer = CpuAtomicObservation()

        def reject():
            raise RuntimeError('not our private Xvfb')

        observer._atomic_probe_owner = reject
        evidence = observer.preparation_probe(11, 22, atomic=True)
        self.assertEqual(observer.events, [])
        self.assertFalse(evidence['server_grab']['used'])
        self.assertEqual(classify_preparation(evidence, True, False)['classification'], 'unknown')
        self.assertEqual(classify_preparation(evidence, True, False)['reason'],
                         'Missing native bracket or actual RGBA read')

    def test_ordinary_preparation_sampling_never_grabs_server(self):
        observer = CpuAtomicObservation()
        # Ordinary ctypes observations remain independent of screen capture.
        result, finished = [], threading.Event()

        def read():
            result.append(observer.preparation_probe(11, 22))
            finished.set()

        with fixture.SCREEN_CAPTURE_LOCK:
            thread = threading.Thread(target=read, daemon=True)
            thread.start()
            completed_while_locked = finished.wait(1)
        thread.join(timeout=1)
        self.assertTrue(completed_while_locked, 'ordinary queries must not wait on the capture lock')
        self.assertFalse(thread.is_alive())
        evidence = result[0]
        self.assertFalse(evidence['server_grab']['used'])
        self.assertNotIn('guard', observer.events)
        self.assertNotIn('grab', observer.events)


class SharedCaptureLock(unittest.TestCase):
    def run_thread(self, action, results, failures):
        def run():
            try:
                results.append(action())
            except BaseException as error:
                failures.append(error)
        thread = threading.Thread(target=run, daemon=True)
        thread.start()
        return thread

    def assert_joined(self, threads, failures):
        for thread in threads:
            thread.join(timeout=2)
            self.assertFalse(thread.is_alive(), 'CPU capture worker failed to finish')
        self.assertEqual(failures, [])

    def test_atomic_bracket_excludes_pillow_until_native_ungrab_and_sync(self):
        observer = CpuAtomicObservation()
        read_entered, release_read, screenshot_called = (threading.Event() for _ in range(3))
        original_read = observer.lib.XGetImage
        evidence, images, failures, timing = [], [], [], {}

        def blocked_read(*args):
            self.assertTrue(fixture.SCREEN_CAPTURE_LOCK.locked())
            read_entered.set()
            self.assertTrue(release_read.wait(2), 'CPU test read was not released')
            return original_read(*args)

        def grab(**_kwargs):
            self.assertFalse(observer.grabbed)
            self.assertEqual(observer.events[observer.events.index('ungrab') + 1], 'sync')
            screenshot_called.set()
            return fixture.Image.new('RGB', (1, 1))

        observer.lib.XGetImage = blocked_read
        threads = []
        with patch.object(fixture.ImageGrab, 'grab', side_effect=grab):
            try:
                threads.append(self.run_thread(
                    lambda: observer.preparation_probe(11, 22, atomic=True), evidence, failures))
                self.assertTrue(read_entered.wait(1))
                threads.append(self.run_thread(
                    lambda: fixture.capture_screen(xdisplay=':77', timing=timing), images, failures))
                self.assertFalse(screenshot_called.wait(.05), 'Pillow entered during an atomic read')
            finally:
                release_read.set()
                self.assert_joined(threads, failures)
        self.assertEqual(len(images), 1)
        self.assertLess(timing['lock_wait_started_monotonic'],
                        evidence[0]['server_grab']['released_monotonic'])
        self.assertLessEqual(evidence[0]['server_grab']['released_monotonic'],
                             timing['capture_started_monotonic'])
        self.assertLessEqual(evidence[0]['server_grab']['capture_lock_acquired_monotonic'],
                             evidence[0]['server_grab']['request_started_monotonic'])

    def test_pillow_in_progress_delays_atomic_acquisition_not_native_bracket(self):
        observer = CpuAtomicObservation()
        entered, release, guard_entered = (threading.Event() for _ in range(3))
        evidence, images, failures, timing = [], [], [], {}
        original_guard = observer._atomic_probe_owner

        def guard():
            value = original_guard()
            guard_entered.set()
            return value

        def grab(**_kwargs):
            entered.set()
            self.assertTrue(release.wait(2))
            return fixture.Image.new('RGB', (1, 1))

        observer._atomic_probe_owner = guard
        threads = []
        with patch.object(fixture.ImageGrab, 'grab', side_effect=grab):
            try:
                threads.append(self.run_thread(
                    lambda: fixture.capture_screen(xdisplay=':77', timing=timing), images, failures))
                self.assertTrue(entered.wait(1))
                threads.append(self.run_thread(
                    lambda: observer.preparation_probe(11, 22, atomic=True), evidence, failures))
                self.assertTrue(guard_entered.wait(1))
                self.assertNotIn('grab', observer.events)
            finally:
                release.set()
                self.assert_joined(threads, failures)
        native = evidence[0]['server_grab']
        self.assertLessEqual(timing['capture_finished_monotonic'], native['request_started_monotonic'])
        self.assertLessEqual(native['capture_lock_acquired_monotonic'], native['request_started_monotonic'])
        self.assertEqual(evidence[0]['before'], evidence[0]['after'])

    def test_frame_timestamp_excludes_wait_and_conversion_is_outside_lock(self):
        entered, attempt = threading.Event(), threading.Event()
        results, failures = [], []
        origin = time.monotonic()

        class Picture:
            def convert(self, mode):
                self_test.assertEqual(mode, 'RGB')
                self_test.assertFalse(fixture.SCREEN_CAPTURE_LOCK.locked())
                return self

        self_test = self
        def grab(**_kwargs):
            entered.set()
            return Picture()

        def capture():
            attempt.set()
            return fixture.capture_frame(':77', origin)

        with patch.object(fixture.ImageGrab, 'grab', side_effect=grab):
            with fixture.SCREEN_CAPTURE_LOCK:
                thread = self.run_thread(capture, results, failures)
                self.assertTrue(attempt.wait(1))
                self.assertFalse(entered.wait(.05))
                release_started = time.monotonic()
            self.assert_joined([thread], failures)
        elapsed, _image, span = results[0]
        timing = span['capture_lock']
        self.assertLess(timing['lock_wait_started_monotonic'], release_started)
        self.assertLessEqual(release_started, timing['capture_started_monotonic'])
        self.assertEqual(span['started_seconds'], timing['capture_started_monotonic'] - origin)
        self.assertEqual(elapsed, timing['capture_finished_monotonic'] - origin)
        self.assertEqual(span['duration_ms'],
                         (timing['capture_finished_monotonic'] - timing['capture_started_monotonic']) * 1000)
        self.assertGreater(span['lock_wait_ms'], 0)

    def test_pillow_error_releases_lock_and_records_failed_call_end(self):
        timing = {}
        with patch.object(fixture.ImageGrab, 'grab', side_effect=RuntimeError('capture failed')):
            with self.assertRaisesRegex(RuntimeError, 'capture failed'):
                fixture.capture_screen(xdisplay=':77', timing=timing)
        self.assertFalse(fixture.SCREEN_CAPTURE_LOCK.locked())
        self.assertLessEqual(timing['capture_started_monotonic'], timing['capture_finished_monotonic'])
        self.assertLessEqual(timing['capture_finished_monotonic'], timing['lock_released_monotonic'])

    def test_release_sync_error_still_releases_shared_capture_lock(self):
        observer = CpuAtomicObservation()
        original_sync = observer.lib.XSync

        def sync(*args):
            original_sync(*args)
            if not observer.grabbed:
                raise RuntimeError('deliberate release sync')

        observer.lib.XSync = sync
        with self.assertRaisesRegex(RuntimeError, 'deliberate release sync'):
            observer.preparation_probe(11, 22, atomic=True)
        self.assertFalse(observer.grabbed)
        self.assertFalse(fixture.SCREEN_CAPTURE_LOCK.locked())
        self.assertNotIn('decode_entered', observer.events)


class PreparationEvidence(unittest.TestCase):
    def test_actual_tracking_requires_same_xid_observed_unmapped(self):
        tracking = {}
        self.assertFalse(observe_genie_mapping(tracking, None, None))
        first = observe_genie_mapping(tracking, 22, {'map_state': 2})
        self.assertFalse(first)
        self.assertEqual(classify_preparation(probe(), first, False)['classification'], 'unknown')
        # Late unmap/remap is not the original first-map preparation.
        self.assertFalse(observe_genie_mapping(tracking, 22, {'map_state': 0}))
        self.assertFalse(observe_genie_mapping(tracking, 22, {'map_state': 2}))

    def test_tracking_rejects_other_xid_missing_query_and_unviewable(self):
        tracking = {}
        self.assertFalse(observe_genie_mapping(tracking, 21, {'map_state': 0}))
        self.assertFalse(observe_genie_mapping(tracking, 22, {'map_state': 2}))
        for unknown in (None, {}, {'map_state': 1}):
            tracking = {}
            self.assertFalse(observe_genie_mapping(tracking, 22, unknown))
            self.assertFalse(observe_genie_mapping(tracking, 22, {'map_state': 2}))

    def test_tracking_allows_only_actual_first_mapping_and_preserves_content(self):
        tracking = {}
        self.assertFalse(observe_genie_mapping(tracking, 22, {'map_state': 0}))
        self.assertTrue(observe_genie_mapping(tracking, 22, {'map_state': 2}))
        tracking['content_seen'] = True
        eligible = observe_genie_mapping(tracking, 22, {'map_state': 2})
        self.assertEqual(classify_preparation(probe(), eligible, tracking['content_seen'])['classification'], 'content_bad')
        # A second native XID in one motion cannot start another exemption.
        self.assertFalse(observe_genie_mapping(tracking, 23, {'map_state': 0}))
        self.assertFalse(observe_genie_mapping(tracking, 23, {'map_state': 2}))
        self.assertTrue(tracking['content_seen'])

    def test_later_stable_viewable_query_retains_strict_first_mapping_history(self):
        order = {'mapped_before': [True, True], 'mapped_after': [True, True],
                 'stable_ancestors': True, 'second_ancestor': 23}
        track = {}
        self.assertFalse(observe_genie_mapping(track, 22, {'map_state': 0}))
        for change in ({'mapped_before': [True, False]}, {'mapped_after': [True, False]},
                       {'stable_ancestors': False}, {'second_ancestor': None}):
            self.assertIsNone(observe_genie_stable_order(track, 22, {**order, **change}))
            self.assertFalse(track['mapped_once'])
        self.assertTrue(observe_genie_stable_order(track, 22, order))
        self.assertTrue(track['mapped_once'])
        # A real remap, a changed XID, or already observed content cannot open
        # a fresh preparation exemption even with a stable native mapping.
        observe_genie_mapping(track, 22, {'map_state': 0})
        self.assertFalse(observe_genie_stable_order(track, 22, order))
        self.assertFalse(observe_genie_stable_order({}, 22, order))
        track = {}
        observe_genie_mapping(track, 21, {'map_state': 0})
        self.assertFalse(observe_genie_stable_order(track, 22, order))
        track = {}
        observe_genie_mapping(track, 22, {'map_state': 0})
        track['content_seen'] = True
        self.assertFalse(observe_genie_stable_order(track, 22, order))

    def test_state_records_later_actual_mapping_without_rewriting_outer_observation(self):
        events = []
        evidence = probe()
        for part in (evidence['before'], evidence['after']):
            part.update(dock_ancestor=12, overlay_above=True)
        class Observer(DockObservation):
            def __init__(self):
                pass
            def property(self, *_):
                return []
            def named_windows(self, _):
                return {11: 'WacOS Dock', 22: 'WacOS Genie'}
            def attributes(self, window):
                events.append(('attributes', window))
                return {'map_state': 0 if window == 22 else 2}
            def root_geometry(self, _):
                return [0, 0, 100, 100]
            def protocol(self, _):
                return {'state_names': ['_NET_WM_STATE_ABOVE']}
            def stacking(self, dock, overlay):
                events.append(('stacking', dock, overlay))
                return {'mapped_before': [True, True], 'mapped_after': [True, True],
                        'stable_ancestors': True, 'first_ancestor': 12,
                        'second_ancestor': 23, 'first_above_second': False}
            def preparation_probe(self, dock, overlay, *, atomic):
                events.append(('probe', dock, overlay, atomic))
                return copy.deepcopy(evidence)
        with patch.object(SOURCE_X11, 'state', return_value={'pid': [123], 'overlay_visible': False}):
            actual = Observer().state(44)
        self.assertEqual(events, [('attributes', 22), ('attributes', 11),
                                  ('stacking', 11, 22), ('probe', 11, 22, True)])
        self.assertFalse(actual['overlay_visible'])
        self.assertEqual([v['map_state'] for v in actual['genie_mapping_observations']], [0, 2])
        self.assertEqual([v['first_mapping'] for v in actual['genie_mapping_observations']], [False, True])
        self.assertEqual(actual['genie_preparation_probe']['first_mapping_source'],
                         'dock_over_genie.mapped_before_after')
        self.assertEqual(actual['genie_visibility_classification']['classification'], 'transparent_preparation')
        self.assertTrue(actual['genie_preparation_track']['mapped_once'])

    def test_mapped_probe_fault_cannot_hide_behind_old_outer_unmapped_or_changed_order(self):
        for changed_endpoint in ('neither', 'before', 'after'):
            evidence = probe()
            evidence['first_mapping'] = False
            if changed_endpoint != 'neither':
                evidence[changed_endpoint]['mapped'] = [True, False]
            sample = {'seconds': .5, 'overlay_visible': False,
                      'dock_over_genie': {'mapped_before': [True, False], 'mapped_after': [True, True],
                                         'stable_ancestors': False, 'first_above_second': False},
                      'genie_preparation_probe': evidence}
            checked = summarize_native_stacking({'samples': [sample]})
            self.assertEqual(checked['initial_visible_samples'], 0)
            self.assertEqual(checked['unknown_seconds'], [.5])
            self.assertEqual(checked['unresolved_fault_seconds'], [.5])
            self.assertEqual(checked['transparent_preparation_seconds'], [])
            self.assertFalse(checked['accepted_visible_content_and_input_contract'])
            self.assertEqual(checked['outer_unmapped_native_evidence'][0]['seconds'], .5)
            expected = ['before', 'after'] if changed_endpoint == 'neither' else [
                part for part in ('before', 'after') if part != changed_endpoint]
            self.assertEqual(checked['mapped_probe_sources'][0]['endpoints'], expected)

    def test_changed_mapped_input_fault_is_unknown_and_blocks_acceptance(self):
        evidence = probe()
        for part in (evidence['before'], evidence['after']):
            part.update(dock_above=True, overlay_above=True)
        evidence['before']['input_rectangles'] = [[0, 0, 30, 40]]
        checked = summarize_native_stacking({'samples': [{'seconds': .5, 'overlay_visible': False,
                                                         'genie_preparation_probe': evidence}]})
        self.assertEqual(checked['unknown_seconds'], [.5])
        self.assertEqual(checked['unresolved_fault_seconds'], [.5])
        self.assertFalse(checked['accepted_visible_content_and_input_contract'])

    def test_cached_visible_verdict_without_pixels_cannot_create_content_proof(self):
        sample = {'overlay_visible': False,
                  'dock_over_genie': {'mapped_before': [True, True], 'mapped_after': [True, True],
                                     'stable_ancestors': True, 'first_above_second': True},
                  'overlay_protocol': {'state_names': ['_NET_WM_STATE_ABOVE']},
                  'genie_visibility_classification': {'classification': 'visible_good'}}
        checked = summarize_native_stacking({'samples': [{**sample, 'seconds': i} for i in (1, 2)]})
        self.assertEqual(checked['verified_content_seconds'], [])
        self.assertFalse(checked['accepted_visible_content_and_input_contract'])

    def test_071623_old_unknown_fault_remains_false_without_rewriting_first_mapping(self):
        run = PROJECT / 'artifacts/dock-native-ui/run-20261209-071623-udz7fwbu'
        before = {p: hashlib.sha256(p.read_bytes()).hexdigest()
                  for p in run.rglob('*') if p.name.endswith('timeline.json') or p.name == 'results.json'}
        accepted = []
        for cycle in ('cycle-01', 'cycle-02'):
            phases = [summarize_native_stacking(json.loads((run / cycle / f'{phase}-timeline.json').read_text()))
                      for phase in ('minimize', 'restore')]
            accepted.append(all(phase['accepted_visible_content_and_input_contract'] for phase in phases))
            if cycle == 'cycle-01':
                self.assertIn(.5006483932957053, phases[1]['unresolved_fault_seconds'])
                self.assertIn(.5006483932957053, phases[1]['unknown_seconds'])
        self.assertEqual(accepted, [False, True])
        trace = json.loads((run / 'cycle-01/restore-timeline.json').read_text())
        failed = next(s for s in trace['samples'] if s['seconds'] == .5006483932957053)
        self.assertFalse(failed['overlay_visible'])
        self.assertFalse(failed['genie_preparation_probe']['first_mapping'])
        self.assertEqual(before, {p: hashlib.sha256(p.read_bytes()).hexdigest() for p in before})

    def test_phase_accepts_only_proven_clear_then_correct_actual_content(self):
        clear = probe()
        drawn = probe()
        for side in ('before', 'after'):
            drawn[side]['dock_above'] = drawn[side]['overlay_above'] = True
        drawn['pixels'].update(full_surface_max_rgba=[20, 30, 40, 255], full_surface_nonzero_values=100)
        def sample(seconds, evidence):
            native = evidence['before']
            return {'seconds': seconds, 'overlay_visible': True,
                    'dock_attributes': {'map_state': 2},
                    'dock_over_genie': {'mapped_before': [True, True], 'mapped_after': [True, True],
                                       'stable_ancestors': True, 'first_above_second': native['dock_above']},
                    'overlay_protocol': {'state_names': ['_NET_WM_STATE_ABOVE'] if native['overlay_above'] else []},
                    'genie_preparation_probe': evidence}
        trace = {'samples': [sample(.1, clear), sample(.2, drawn), sample(.3, drawn)]}
        accepted = summarize_native_stacking(trace)
        self.assertTrue(accepted['accepted_visible_content_and_input_contract'])
        self.assertFalse(accepted['historical_mapped_only_gate_would_pass'])
        self.assertEqual(accepted['transparent_preparation_seconds'], [.1])
        # Removing proof cannot preserve that accepted outcome.
        trace['samples'][0]['genie_preparation_probe']['pixels'] = {'available': False}
        missing = summarize_native_stacking(trace)
        self.assertFalse(missing['accepted_visible_content_and_input_contract'])
        self.assertEqual(missing['unresolved_fault_seconds'], [.1])

    def test_only_complete_clear_inactive_first_map_exempts(self):
        self.assertEqual(classify_preparation(probe(), True, False)['classification'], 'transparent_preparation')
        self.assertEqual(classify_preparation(probe(), False, False)['classification'], 'unknown')
        self.assertEqual(classify_preparation(probe(), True, True)['classification'], 'content_bad')

    def test_alpha_zero_without_rgb_zero_is_visible_bad(self):
        for rgba in ([1, 0, 0, 0], [0, 0, 0, 1], [160, 70, 40, 200]):
            p = probe()
            p['pixels'].update(full_surface_max_rgba=rgba, full_surface_nonzero_values=1)
            self.assertEqual(classify_preparation(p, True, False)['classification'], 'visible_bad')

    def test_every_bracket_change_is_unknown(self):
        base = probe()
        for key in base['after']:
            p = copy.deepcopy(base)
            p['after'][key] = None
            with self.subTest(key=key):
                self.assertEqual(classify_preparation(p, True, False)['classification'], 'unknown')
        p = probe()
        p['earlier_observation_changed'] = True
        self.assertEqual(classify_preparation(p, True, False)['classification'], 'unknown')

    def test_missing_or_partial_surface_never_means_clear(self):
        for mutation in ({'available': False}, {'full_surface_max_rgba': None},
                         {'full_surface_nonzero_values': None}, {'full_surface_size': [20, 40]},
                         {'source_geometry': [11, 20, 30, 40]}, {'source_drawable': 99}):
            p = probe()
            p['pixels'].update(mutation)
            self.assertEqual(classify_preparation(p, True, False)['classification'], 'unknown')

    def test_transparent_input_interference_still_fails(self):
        for key, value in [('input_rectangles', [[0, 0, 30, 40]]),
                           ('focus', {'window': 22, 'available': True}), ('active', 22)]:
            p = probe()
            p['before'][key] = p['after'][key] = value
            self.assertEqual(classify_preparation(p, True, False)['classification'], 'input_violation')

    def test_visible_missing_above_still_fails_even_dock_order_correct(self):
        p = probe()
        p['before']['dock_above'] = p['after']['dock_above'] = True
        p['pixels'].update(full_surface_max_rgba=[20, 30, 40, 255], full_surface_nonzero_values=100)
        self.assertEqual(classify_preparation(p, True, False)['classification'], 'visible_bad')

    def test_retained_real_failures_cannot_be_reclassified_as_pass(self):
        cases = [
            ('run-20261209-010941-8h31fca0', 'minimize', 'wrong_order_seconds'),
            ('run-20261209-013532-tqpvvn_t', 'restore', 'overlay_missing_native_above_seconds')]
        for run, phase, issue in cases:
            with self.subTest(run=run):
                path = PROJECT / 'artifacts/dock-native-ui' / run / f'{phase}-timeline.json'
                original_hash = hashlib.sha256(path.read_bytes()).hexdigest()
                trace = json.loads(path.read_text())
                checked = summarize_native_stacking(trace)
                if run.startswith('run-20261209-010941'):
                    # This first historical observer predates map bracketing.
                    # Its genuine wrong orders must not become transparent
                    # exemptions just because later evidence is missing.
                    self.assertGreater(sum(s.get('dock_over_genie', {}).get('first_above_second') is False
                                           for s in trace['samples'] if s['overlay_visible']), 0)
                    self.assertGreater(len(checked['unstable_map_or_reparent_boundary_seconds']), 0)
                else:
                    self.assertGreater(len(checked[issue]), 0)
                    self.assertGreater(len(checked['unresolved_fault_seconds']), 0)
                self.assertFalse(checked['accepted_visible_content_and_input_contract'])
                self.assertEqual(checked['transparent_preparation_seconds'], [])
                self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), original_hash)


if __name__ == '__main__':
    unittest.main()
