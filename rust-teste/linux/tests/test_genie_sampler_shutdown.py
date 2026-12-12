#!/usr/bin/env python3
"""Deterministic CPU thread interleavings; no X server, GPU, or image capture."""
import threading
import time
import unittest

from genie_native_ui import finish_passive_sampling


class PassiveSamplerShutdown(unittest.TestCase):
    def test_old_shared_stop_can_end_native_before_inflight_capture_returns(self):
        stop = threading.Event()
        capture_returned = threading.Event()
        spans, reads = [], [{'read_started_seconds': 1.0, 'read_finished_seconds': 1.1}]

        def inflight_capture():
            stop.wait()
            spans.append({'started_seconds': 1.05, 'finished_seconds': 1.2})
            capture_returned.set()

        def native():
            stop.wait()
            # This is the old while-not-shared-stop path: no following read.

        frames = threading.Thread(target=inflight_capture)
        states = threading.Thread(target=native)
        frames.start()
        states.start()
        stop.set()
        frames.join(1)
        states.join(1)
        self.assertTrue(capture_returned.is_set())
        self.assertFalse(any(r['read_started_seconds'] >= spans[-1]['finished_seconds'] for r in reads))

    def test_inflight_native_read_is_insufficient_then_real_later_read_finishes(self):
        frame_stop, native_stop, progress = threading.Event(), threading.Event(), threading.Event()
        frame_returned, stale_returned, allow_fresh = threading.Event(), threading.Event(), threading.Event()
        completed = threading.Event()
        spans, reads, reports = [], [], []
        initial_read = time.monotonic()

        def frames():
            frame_stop.wait()
            spans.append({'started_seconds': initial_read, 'finished_seconds': time.monotonic()})
            frame_returned.set()

        def native():
            frame_returned.wait()
            reads.append({'read_started_seconds': initial_read,
                          'read_finished_seconds': time.monotonic()})
            progress.set()
            stale_returned.set()
            allow_fresh.wait()
            start = time.monotonic()
            reads.append({'read_started_seconds': start, 'read_finished_seconds': time.monotonic()})
            progress.set()
            native_stop.wait()

        frames_thread = threading.Thread(target=frames, daemon=True)
        native_thread = threading.Thread(target=native, daemon=True)
        frames_thread.start()
        native_thread.start()

        def finish():
            reports.append(finish_passive_sampling(
                frames_thread, frame_stop, (native_thread,), native_stop,
                spans, reads, native_thread, progress, timeout=1))
            completed.set()

        finisher = threading.Thread(target=finish, daemon=True)
        finisher.start()
        try:
            self.assertTrue(stale_returned.wait(.5))
            self.assertFalse(completed.is_set())
            self.assertFalse(native_stop.is_set())
            self.assertLess(reads[0]['read_started_seconds'], spans[-1]['finished_seconds'])
            self.assertGreaterEqual(reads[0]['read_finished_seconds'], spans[-1]['finished_seconds'])
            allow_fresh.set()
            self.assertTrue(completed.wait(.5))
            self.assertTrue(reports[0]['passed'], reports)
            self.assertEqual(reports[0]['completed_native_read_after_final_capture'], reads[-1])
            self.assertGreaterEqual(reads[-1]['read_started_seconds'], spans[-1]['finished_seconds'])
            self.assertFalse(frames_thread.is_alive())
            self.assertFalse(native_thread.is_alive())
        finally:
            allow_fresh.set()
            native_stop.set()
            frames_thread.join(1)
            native_thread.join(1)
            finisher.join(1)

    def test_missing_post_capture_read_times_out_without_substituting_frame(self):
        frame_stop, native_stop, progress = threading.Event(), threading.Event(), threading.Event()
        spans = [{'started_seconds': 1.0, 'finished_seconds': 1.1},
                 {'started_seconds': 2.0, 'finished_seconds': 2.1}]
        reads = [{'read_started_seconds': 1.2, 'read_finished_seconds': 1.3}]
        frames = threading.Thread(target=frame_stop.wait, daemon=True)
        native = threading.Thread(target=native_stop.wait, daemon=True)
        frames.start()
        native.start()
        start = time.monotonic()
        report = finish_passive_sampling(frames, frame_stop, (native,), native_stop,
                                         spans, reads, native, progress, timeout=.02)
        native.join(1)
        self.assertFalse(report['passed'])
        self.assertTrue(any('Timed out waiting' in reason for reason in report['errors']))
        self.assertEqual(report['last_capture_finished_seconds'], 2.1)
        self.assertNotIn('completed_native_read_after_final_capture', report)
        self.assertTrue(native_stop.is_set())
        self.assertLess(time.monotonic() - start, .5)

    def test_dead_native_or_unfinished_capture_cannot_pass(self):
        frame_stop, native_stop, progress = threading.Event(), threading.Event(), threading.Event()
        frames = threading.Thread(target=frame_stop.wait)
        native = threading.Thread(target=lambda: None)
        frames.start()
        native.start()
        native.join()
        report = finish_passive_sampling(frames, frame_stop, (native,), native_stop,
                                         [{'finished_seconds': 2.0}], [], native, progress, timeout=.1)
        self.assertFalse(report['passed'])
        self.assertTrue(any('exited without' in reason for reason in report['errors']))
        release_capture = threading.Event()
        frames = threading.Thread(target=release_capture.wait, daemon=True)
        frames.start()
        try:
            report = finish_passive_sampling(frames, threading.Event(), (), threading.Event(),
                                             [], [], None, progress, timeout=.02)
            self.assertFalse(report['passed'])
            self.assertFalse(report['frame_thread_joined'])
        finally:
            release_capture.set()
            frames.join(1)


if __name__ == '__main__':
    unittest.main()
