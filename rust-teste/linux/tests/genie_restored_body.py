#!/usr/bin/env python3
"""CPU-only restore-body oracle for the last real, passive native screenshot.

This checks content after the snapshot has gone; it does not prove that every
intermediate frame was painted, or turn an otherwise failed run into a pass.
"""
import argparse
import hashlib
import json
from pathlib import Path

import numpy as np
from PIL import Image


MAX_RGB_DIFFERENCE = 1


def _hash(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _difference(actual, expected):
    difference = np.abs(actual.astype(np.int16) - expected.astype(np.int16))
    return {
        'max_rgb': difference.max(axis=(0, 1)).tolist(),
        'mean_absolute_rgb': float(difference.mean()),
        'pixels': int(difference.shape[0] * difference.shape[1]),
        'different_pixels': int(np.any(difference != 0, axis=2).sum()),
        'pixels_exceeding_one_code': int(np.any(difference > MAX_RGB_DIFFERENCE, axis=2).sum()),
        'matches_source': bool(difference.max() <= MAX_RGB_DIFFERENCE),
    }


def passive_bracket(trace, legacy_map_flags=False):
    """Do not substitute a convenient earlier frame when final evidence is absent."""
    spans = trace.get('capture_spans', [])
    frames = trace.get('frames', [])
    samples = trace.get('fast_timing_samples', [])
    if not spans or len(spans) != len(frames) or not samples:
        return {'passed': False, 'reason': 'Missing final capture span or independent native stream'}
    span = spans[-1]
    if span['finished_seconds'] != frames[-1]['seconds']:
        return {'passed': False, 'reason': 'Final frame and capture span do not identify the same read'}
    before = [s for s in samples if s['read_finished_seconds'] <= span['started_seconds']]
    after = [s for s in samples if s['read_started_seconds'] >= span['finished_seconds']]
    if not before or not after:
        return {'passed': False, 'capture_span': span, 'reason': 'Final passive frame lacks both native brackets'}
    left = max(before, key=lambda s: s['read_finished_seconds'])
    right = min(after, key=lambda s: s['read_started_seconds'])
    enclosed = [s for s in samples
                if left['read_started_seconds'] <= s['read_started_seconds'] <= right['read_started_seconds']]
    raw_map_states = all('overlay_map_state_before' in s and 'overlay_map_state_after' in s for s in enclosed)
    stable = all(s.get('wm_state') == 1 and s.get('net_hidden') is False
                 and s.get('overlay_mapped_before') is False
                 and s.get('overlay_mapped_after') is False
                 and s.get('overlay_state_available') is True
                 and s.get('overlay') is not None
                 and s.get('overlay') == left.get('overlay') for s in enclosed)
    if raw_map_states:
        stable &= all(s['overlay_map_state_before'] == 0 and s['overlay_map_state_after'] == 0 for s in enclosed)
    elif not legacy_map_flags:
        stable = False
    return {'passed': stable, 'capture_span': span, 'before': left, 'after': right,
            'enclosed_native_samples': len(enclosed),
            'raw_is_unmapped_zero_proven': raw_map_states and stable,
            'legacy_non_viewable_flags_only': not raw_map_states,
            'method': 'Nearest completed native read before and next started read after the final XGetImage; all enclosed reads checked'}


def assess(output, source_rect, canary_rect, label='restore', legacy_map_flags=False):
    output = Path(output)
    trace_path = output / (label + '-timeline.json')
    trace = json.loads(trace_path.read_text())
    paths = {name: output / name for name in ('source-window.png', 'restored.png', 'minimized.png')}
    paths['timeline'] = trace_path
    paths['final_passive_frame'] = output / trace['frames'][-1]['path']
    images = {name: np.asarray(Image.open(path).convert('RGB')) for name, path in paths.items()
              if name != 'timeline'}
    source = images['source-window.png']
    height, width = source.shape[:2]
    x, y, right, bottom = source_rect
    if [right - x, bottom - y] != [width, height] or width <= 284 or height <= 96:
        raise ValueError('Source image/geometry cannot support the fixed content ROI')
    local = [260, 64, width - 24, height - 32]
    screen = [x + local[0], y + local[1], x + local[2], y + local[3]]
    if any(v < 0 for v in source_rect):
        raise ValueError('Source rectangle is outside the captured screen')
    for name in ('restored.png', 'minimized.png'):
        if images[name].shape[0] < bottom or images[name].shape[1] < right:
            raise ValueError('Passive screen does not contain the source client rectangle')
    expected = source[local[1]:local[3], local[0]:local[2]]
    actual = images['restored.png'][screen[1]:screen[3], screen[0]:screen[2]]
    negative = images['minimized.png'][screen[1]:screen[3], screen[0]:screen[2]]
    restored = _difference(actual, expected)
    minimized = _difference(negative, expected)
    # The owned canary has a compositor shadow: exclude its measured rect plus
    # a fixed 16-pixel safety margin, not pixels chosen according to their error.
    cx1, cy1, cx2, cy2 = canary_rect
    overlaps = not (cx2 + 16 <= screen[0] or cx1 - 16 >= screen[2]
                    or cy2 + 16 <= screen[1] or cy1 - 16 >= screen[3])
    bracket = passive_bracket(trace, legacy_map_flags)
    checks = {
        'restored_is_last_passive_frame': bool(np.array_equal(images['restored.png'], images['final_passive_frame'])),
        ('last_passive_frame_bracketed_by_legacy_nonviewable_flags' if legacy_map_flags
         else 'last_passive_frame_bracketed_by_normal_unmapped'): bracket['passed'],
        'fixed_body_mask_excludes_actual_canary_and_shadow': not overlaps,
        'body_matches_pre_minimize_source_within_one_code': restored['matches_source'],
        'real_minimized_background_is_rejected_by_same_comparator': not minimized['matches_source'],
    }
    return {'passed': all(checks.values()), 'checks': checks,
            'native_gate_eligible': not legacy_map_flags,
            'oracle_sha256': _hash(Path(__file__)),
            'files': {name: {'path': str(path.relative_to(output)), 'sha256': _hash(path)} for name, path in paths.items()},
            'source_rect': source_rect, 'local_body_roi': local, 'screen_body_roi': screen,
            'actual_canary_rect': canary_rect, 'canary_shadow_margin': 16,
            'max_allowed_rgb_difference': MAX_RGB_DIFFERENCE,
            'restored_body': restored, 'minimized_negative_control': minimized,
            'passive_native_bracket': bracket,
            'scope': 'Fixed main-content interior only; no sidebar, toolbar, rounded edge, footer or tooltip assertion; no new capture or input'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run-dir', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--canary-rect', type=int, nargs=4, required=True)
    parser.add_argument('--legacy-map-flags', action='store_true',
                        help='Offline historical evidence only: retain non-viewable booleans without claiming raw IsUnmapped proof; never used by native gate')
    args = parser.parse_args()
    original = json.loads((args.run_dir / 'results.json').read_text())
    report = assess(args.run_dir, original['source_rect'], args.canary_rect,
                    legacy_map_flags=args.legacy_map_flags)
    report.update(original_run_passed=original['passed'], original_binary_sha256=original['binary_sha256'],
                  original_results_sha256=_hash(args.run_dir / 'results.json'),
                  run_directory=str(args.run_dir.resolve()), analysis_only=True)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps({'output': str(args.output), 'passed': report['passed'], 'checks': report['checks']}, indent=2))
    return 0 if report['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
