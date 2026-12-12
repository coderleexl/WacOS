#!/usr/bin/env python3
"""CPU regressions for final-content evidence; no display or application used."""
import json
from pathlib import Path
import tempfile
import unittest

from PIL import Image, ImageDraw

from genie_restored_body import assess, passive_bracket


def trace():
    def sample(start, end):
        return {'read_started_seconds': start, 'read_finished_seconds': end,
                'wm_state': 1, 'net_hidden': False, 'overlay': 22,
                'overlay_mapped_before': False, 'overlay_mapped_after': False,
                'overlay_map_state_before': 0, 'overlay_map_state_after': 0,
                'overlay_state_available': True}
    return {'frames': [{'seconds': 2.1, 'path': 'restore/frame-000.png'}],
            'capture_spans': [{'started_seconds': 2.0, 'finished_seconds': 2.1}],
            'fast_timing_samples': [sample(1.9, 1.91), sample(2.03, 2.04), sample(2.2, 2.21)]}


class RestoredBody(unittest.TestCase):
    def test_raw_unknown_unviewable_or_changed_xid_cannot_claim_unmapped(self):
        self.assertTrue(passive_bracket(trace())['passed'])
        for value in (None, 1, 2):
            invalid = trace()
            invalid['fast_timing_samples'][1]['overlay_map_state_after'] = value
            self.assertFalse(passive_bracket(invalid)['passed'])
        invalid = trace()
        invalid['fast_timing_samples'][1]['overlay'] = 23
        self.assertFalse(passive_bracket(invalid)['passed'])

    def test_final_frame_cannot_fall_back_to_earlier_bracket(self):
        invalid = trace()
        invalid['frames'].append({'seconds': 3.1, 'path': 'restore/frame-001.png'})
        invalid['capture_spans'].append({'started_seconds': 3.0, 'finished_seconds': 3.1})
        self.assertFalse(passive_bracket(invalid)['passed'])

    def test_legacy_boolean_evidence_is_explicitly_not_native_proof(self):
        old = trace()
        for sample in old['fast_timing_samples']:
            del sample['overlay_map_state_before']
            del sample['overlay_map_state_after']
        self.assertFalse(passive_bracket(old)['passed'])
        historical = passive_bracket(old, legacy_map_flags=True)
        self.assertTrue(historical['passed'])
        self.assertFalse(historical['raw_is_unmapped_zero_proven'])

    def test_actual_pixels_and_blank_negative_are_separate_from_wm_normal(self):
        with tempfile.TemporaryDirectory() as directory:
            p = Path(directory)
            (p / 'restore').mkdir()
            (p / 'restore-timeline.json').write_text(json.dumps(trace()))
            source = Image.new('RGB', (500, 300), (240, 240, 240))
            draw = ImageDraw.Draw(source)
            draw.rectangle((280, 80, 400, 200), fill=(10, 70, 130))
            draw.text((280, 220), 'Actual restored content', fill=(0, 0, 0))
            source.save(p / 'source-window.png')
            desktop = Image.new('RGB', (640, 480), (30, 60, 90))
            desktop.save(p / 'minimized.png')
            restored = desktop.copy()
            restored.paste(source, (20, 30))
            # Genuine separate canary is outside the body; it must not poison a
            # correct content result or silently enlarge the content tolerance.
            ImageDraw.Draw(restored).rectangle((40, 60, 180, 96), fill=(190, 90, 150))
            restored.save(p / 'restored.png')
            restored.save(p / 'restore/frame-000.png')
            accepted = assess(p, [20, 30, 520, 330], [40, 60, 180, 96])
            self.assertTrue(accepted['passed'])
            desktop.save(p / 'restored.png')
            desktop.save(p / 'restore/frame-000.png')
            rejected = assess(p, [20, 30, 520, 330], [40, 60, 180, 96])
            self.assertTrue(rejected['checks']['last_passive_frame_bracketed_by_normal_unmapped'])
            self.assertFalse(rejected['checks']['body_matches_pre_minimize_source_within_one_code'])
            self.assertFalse(rejected['passed'])


if __name__ == '__main__':
    unittest.main()
