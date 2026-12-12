"""CPU-only classifier and passive sampler lifecycle regressions."""
import copy
import ctypes as C
import tempfile
import threading
import unittest
from unittest import mock

import numpy as np

import green_menu_first_visible as target
from dock_native_ui import XImagePrefix


class FirstContentTests(unittest.TestCase):
    geometry = [120, 80, 312, 266]

    def setUp(self):
        self.background = np.full((266, 312, 3), [30, 90, 150], dtype=np.uint8)
        self.reference = np.full_like(self.background, [214, 221, 232])
        self.reference[38:44, 60:90] = 20  # Explicit synthetic glyph pixels.
        self.native = {'window': 25, 'map_state': 2, 'geometry': self.geometry,
                       'input_rectangles': [[24, 24, 264, 218]]}
        self.source = {'passed': True, 'native_geometry': self.geometry}

    def frame(self, pixels):
        return {'before': copy.deepcopy(self.native), 'after': copy.deepcopy(self.native),
                'pixels': pixels.copy()}

    def check(self, frames, source=None):
        return target.compare_first(frames, self.background, self.reference, 'grid',
                                     self.geometry, self.source if source is None else source)

    def test_actual_content_matches_both_material_and_text(self):
        result = self.check([self.frame(self.reference)])
        self.assertTrue(result['passed'])
        self.assertEqual(result['first_frame_index'], 0)
        self.assertEqual(result['material_max_rgb_difference'], 0)
        self.assertEqual(result['ink_max_rgb_difference'], 0)

    def test_old_flat_first_frame_is_not_replaced_by_later_glass(self):
        flat = np.rint(np.array([245, 245, 246]) * (242 / 255)
                       + self.background * (13 / 255)).astype(np.uint8)
        flat[38:44, 60:90] = self.reference[38:44, 60:90]
        result = self.check([self.frame(flat), self.frame(self.reference)])
        self.assertFalse(result['passed'])
        self.assertEqual(result['classification'], 'flat_fallback')
        self.assertEqual(result['first_frame_index'], 0)

    def test_source_divider_and_adjacent_aa_are_not_material_samples(self):
        material, _, _ = target.masks_for('grid', [312, 266])
        for y in (109, 194):
            self.assertFalse(material[y - 1:y + 2].any())
            self.assertTrue(material[y - 2, 38:274].all())
            self.assertTrue(material[y + 2, 38:274].all())
        flat = np.rint(np.array([245, 245, 246]) * (242 / 255)
                       + self.background * (13 / 255)).astype(np.uint8)
        flat[38:44, 60:90] = self.reference[38:44, 60:90]
        # Foreground strokes are deliberately not flat material. A divider
        # must not prevent detection of the unchanged source fallback fill.
        for y in (109, 194):
            flat[y - 1:y + 2, 38:274] = 190
        result = self.check([self.frame(flat), self.frame(self.reference)])
        self.assertFalse(result['passed'])
        self.assertEqual(result['classification'], 'flat_fallback')
        self.assertEqual(result['first_frame_index'], 0)

    def test_absent_first_text_is_rejected_even_when_glass_matches(self):
        textless = self.reference.copy()
        textless[38:44, 60:90] = [214, 221, 232]
        result = self.check([self.frame(textless), self.frame(self.reference)])
        self.assertFalse(result['passed'])
        self.assertGreater(result['ink_max_rgb_difference'], 1)

    def test_exact_unchanged_background_is_not_mistaken_for_menu_content(self):
        result = self.check([self.frame(self.background), self.frame(self.reference)])
        self.assertTrue(result['passed'])
        self.assertEqual(result['unchanged_background_frame_indices'], [0])
        self.assertEqual(result['first_frame_index'], 1)

    def test_changed_first_native_bracket_is_unknown_not_skipped(self):
        frame = self.frame(self.reference)
        frame['after']['geometry'] = [121, 80, 312, 266]
        result = self.check([frame, self.frame(self.reference)])
        self.assertFalse(result['passed'])
        self.assertEqual(result['classification'], 'unknown')
        self.assertEqual(result['first_frame_index'], 0)

    def test_wrong_region_or_cpu_ready_alone_cannot_prove_reference(self):
        for source in ({'passed': False}, {'passed': True, 'native_geometry': [121, 80, 312, 266]}):
            with self.subTest(source=source):
                self.assertFalse(self.check([self.frame(self.reference)], source)['passed'])

    def test_indistinguishable_reference_remains_unknown(self):
        self.reference = np.rint(np.array([245, 245, 246]) * (242 / 255)
                                 + self.background * (13 / 255)).astype(np.uint8)
        self.reference[38:44, 60:90] = 20
        result = self.check([self.frame(self.reference)])
        self.assertFalse(result['passed'])
        self.assertEqual(result['classification'], 'unknown')

    def test_even_one_code_real_frame_difference_cannot_pass(self):
        material, _, _ = target.masks_for('grid', [312, 266])
        pixels = self.reference.copy()
        pixels[material] += 1
        self.assertFalse(self.check([self.frame(pixels)])['passed'])

    def test_transparent_but_unstable_first_observation_is_not_skipped(self):
        frame = self.frame(self.background)
        frame['after']['input_rectangles'] = []
        result = self.check([frame, self.frame(self.reference)])
        self.assertFalse(result['passed'])
        self.assertEqual(result['classification'], 'unknown')


class ScreenCopyTests(unittest.TestCase):
    def test_owned_bytes_survive_ximage_destruction_and_real_masks_decode(self):
        data = (C.c_ubyte * 8)(30, 20, 10, 0, 60, 50, 40, 0)
        value = XImagePrefix(width=2, height=1, data=C.addressof(data), byte_order=0,
            depth=24, bytes_per_line=8, bits_per_pixel=32, red_mask=0xff0000,
            green_mask=0xff00, blue_mask=0xff)
        pointer = C.pointer(value)
        lib = mock.Mock()
        lib.XGetImage.return_value = pointer
        lib.XDestroyImage.side_effect = lambda _: C.memset(C.addressof(data), 0xff, 8)
        observer = mock.Mock(display=object(), root=10, lib=lib)
        reading = target.read_screen(observer, [0, 0, 2, 1])
        self.assertEqual(target.decode_screen(reading).tolist(), [[[10, 20, 30], [40, 50, 60]]])
        lib.XDestroyImage.assert_called_once_with(pointer)
        with self.assertRaises(AssertionError):
            target.read_screen(observer, [-1, 0, 2, 1])

    def test_stop_joins_in_flight_capture_and_encoding_only_follows_join(self):
        mapped, entered, release, closed = (threading.Event() for _ in range(4))

        class Observer:
            def __init__(self, display):
                self.display = display
            def attributes(self, _):
                return {'map_state': 2 if mapped.is_set() else 0}
            def named_windows(self, _):
                return {25: 'fixture'}
            def property(self, _, key):
                return [500] if key == '_NET_WM_PID' else 'fixture'
            def root_geometry(self, _):
                return [120, 80, 312, 266]
            def input_rectangles(self, _):
                return [[24, 24, 264, 218]]
            def close(self):
                closed.set()

        def screen(_, rectangle):
            if rectangle[2:] == [312, 266]:
                entered.set()
                self.assertTrue(release.wait(2))
            width, height = rectangle[2:]
            return {'raw': bytes(width * height * 4), 'width': width, 'height': height,
                    'bytes_per_line': width * 4, 'byte_order': 0,
                    'masks': [0xff0000, 0xff00, 0xff], 'started_monotonic': 1,
                    'finished_monotonic': 2}

        with tempfile.TemporaryDirectory() as directory, mock.patch.object(target, 'DockObservation', Observer), \
                mock.patch.object(target, 'read_screen', screen):
            recorder = target.PassiveFirstVisible(':77', 500, 'fixture', (312, 266), 'cpu', directory)
            self.assertTrue(recorder.armed.is_set())
            mapped.set()
            self.assertTrue(entered.wait(2))
            stopper = threading.Thread(target=recorder.stop)
            stopper.start()
            self.assertTrue(recorder.thread.is_alive())
            self.assertFalse(closed.is_set())
            release.set()
            stopper.join(2)
            self.assertFalse(stopper.is_alive())
            self.assertFalse(recorder.thread.is_alive())
            self.assertTrue(closed.is_set())
            self.assertEqual(len(recorder.samples), 1)
            result = recorder.finish()
            self.assertFalse(result['passed'], 'No stable reference cannot become a pass')


if __name__ == '__main__':
    unittest.main()
