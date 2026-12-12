"""CPU checks for live-backdrop screenshot readiness; no X server or GL."""
import copy
import unittest

from green_menu_ui import stable_capture_submission


class CaptureReadinessTests(unittest.TestCase):
    geometry = [180, 143, 312, 266]

    @staticmethod
    def backdrop(timestamp, stable_count):
        return {'kind': 'LAYOUT_BACKDROP', 'key': 0, 'ok': True, 'utc_us': timestamp,
                'origin': [108, 71], 'size': [456, 410], 'stable_count': stable_count,
                'captured_windows': [10], 'excluded_windows': [20]}

    @staticmethod
    def material(timestamp, source):
        return {'kind': 'LAYOUT_MATERIAL', 'key': 0, 'ok': True, 'utc_us': timestamp,
                'backdrop_utc_us': source, 'source_size': [456, 410],
                'blur_physical': 24.0, 'opacity': 1.0}

    def proof(self, rows, since=100):
        return stable_capture_submission(rows, key=0, since_utc_us=since,
            native_geometry=self.geometry, included_ancestor=10, excluded_ancestor=20,
            blur_physical=24.0)

    def sequence(self):
        return [self.backdrop(110 + index * 10, index) for index in range(4)]

    def test_three_fresh_samples_are_required_even_when_old_count_is_high(self):
        rows = [self.backdrop(80, 8), self.backdrop(90, 9), self.backdrop(110, 10),
                self.material(115, 110)]
        self.assertIsNone(self.proof(rows))
        rows.extend([self.backdrop(120, 11), self.material(125, 120)])
        self.assertIsNone(self.proof(rows))
        rows.extend([self.backdrop(130, 12), self.material(135, 130)])
        self.assertEqual(self.proof(rows)['uploaded_sample']['utc_us'], 130)

    def test_two_trailing_byte_equal_counts_and_matching_upload_are_required(self):
        rows = self.sequence()
        self.assertIsNone(self.proof(rows[:3] + [self.material(135, 130)]))
        self.assertIsNone(self.proof(rows + [self.material(145, 130)]),
                          'an upload predating the qualified sample is not ready')
        proof = self.proof(rows + [self.material(145, 140)])
        self.assertEqual(proof['qualified_sample_utc_us'], 140)
        self.assertEqual(proof['uploaded_sample']['stable_count'], 3)
        later = rows + [self.backdrop(150, 4), self.material(155, 150)]
        self.assertEqual(self.proof(later)['uploaded_sample']['utc_us'], 150)

    def test_changed_background_rejects_late_material_from_old_stable_sequence(self):
        rows = self.sequence() + [self.material(145, 140), self.backdrop(150, 0),
                                  self.material(155, 140)]
        self.assertIsNone(self.proof(rows))
        rows.extend([self.backdrop(160, 1), self.backdrop(170, 2), self.backdrop(180, 3)])
        self.assertIsNone(self.proof(rows), 'fresh CPU source alone is not a GL submission')
        rows.append(self.material(185, 180))
        self.assertEqual(self.proof(rows)['uploaded_sample']['utc_us'], 180)

    def test_latest_backdrop_or_material_failure_never_reuses_old_success(self):
        ready = self.sequence() + [self.material(145, 140)]
        self.assertIsNotNone(self.proof(ready))
        for kind in ['LAYOUT_BACKDROP', 'LAYOUT_MATERIAL']:
            rows = ready + [{'kind': kind, 'key': 0, 'ok': False, 'utc_us': 150, 'error': 'fixture error'}]
            self.assertIsNone(self.proof(rows), kind)

    def test_duplicate_sample_or_material_lines_do_not_count_as_new_backdrops(self):
        rows = [self.backdrop(110, 10), self.backdrop(120, 11)]
        rows.extend([self.material(125 + i, 120) for i in range(20)])
        self.assertIsNone(self.proof(rows))
        rows = [self.backdrop(110, 10), self.backdrop(110, 11), self.backdrop(110, 12),
                self.material(115, 110)]
        self.assertIsNone(self.proof(rows))

    def test_wrong_region_identity_or_shader_settings_cannot_satisfy_readiness(self):
        ready = self.sequence() + [self.material(145, 140)]
        for change in [
            {'origin': [109, 71]}, {'size': [455, 410]}, {'captured_windows': [11]},
            {'excluded_windows': [10, 20]}, {'excluded_windows': []}, {'ok': False},
        ]:
            rows = copy.deepcopy(ready)
            rows[-2].update(change)
            self.assertIsNone(self.proof(rows), change)
        for change in [
            {'source_size': [312, 266]}, {'blur_physical': 16.0}, {'opacity': .5},
            {'backdrop_utc_us': 80}, {'utc_us': 139},
        ]:
            rows = copy.deepcopy(ready)
            rows[-1].update(change)
            self.assertIsNone(self.proof(rows), change)

    def test_moved_target_requires_the_explicit_root_backdrop_and_target_absence(self):
        rows = self.sequence() + [self.material(145, 140)]
        def moved_target_proof(records):
            return stable_capture_submission(records, key=0, since_utc_us=100,
                native_geometry=self.geometry, included_ancestor=30, excluded_ancestor=20,
                absent_ancestors=(10,), blur_physical=24.0)
        self.assertIsNone(moved_target_proof(rows), 'old Settings inclusion cannot prove Root capture')
        for row in rows:
            if row['kind'] == 'LAYOUT_BACKDROP':
                row['captured_windows'] = [30]
        proof = moved_target_proof(rows)
        self.assertIsNotNone(proof)
        self.assertEqual(proof['uploaded_sample']['captured_windows'], [30])
        self.assertIsNone(moved_target_proof(rows[-3:]), 'explicit Root must still have three fresh samples')
        rows[-2]['captured_windows'] = [30, 10]
        self.assertIsNone(moved_target_proof(rows), 'a target unexpectedly recaptured is a failure')


if __name__ == '__main__':
    unittest.main()
