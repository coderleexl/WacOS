#!/usr/bin/env python3
"""Offline correspondence of actual screen captures, native state and CPU trace.

Requires recorded UTC/monotonic anchors. Never opens X11 or runs a renderer.
CPU callback completion is not treated as GPU completion or presentation.
"""
import argparse
import bisect
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path

from PIL import Image


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_events(path, prefix, utc_field):
    events = []
    for number, line in enumerate(path.read_text(errors='replace').splitlines(), 1):
        if prefix not in line:
            continue
        payload = line.split(prefix, 1)[1].lstrip(': ')
        if not payload.startswith('{'):
            raise ValueError(f'{path}:{number}: trace payload must be a JSON object')
        event = json.loads(payload)
        if utc_field not in event or not isinstance(event[utc_field], (int, float)):
            raise ValueError(f'{path}:{number}: missing numeric UTC microseconds field {utc_field}')
        events.append({'utc_us': event[utc_field], 'line': number, 'raw': event})
    if not events:
        raise ValueError(f'No {prefix} JSON trace records in {path}')
    return sorted(events, key=lambda item: item['utc_us'])


def anchor_offset(anchor):
    midpoint = (anchor['monotonic_before_ns'] + anchor['monotonic_after_ns']) / 2
    return anchor['utc_unix_ns'] - midpoint


def summarize_timeline(path, events, crop):
    trace = json.loads(path.read_text())
    start, end = trace.get('clock_anchor_start'), trace.get('clock_anchor_end')
    if start is None or end is None:
        raise ValueError(f'{path} lacks explicit UTC/monotonic clock anchors; no guessed alignment is permitted')
    offset = anchor_offset(start)
    offset_drift = anchor_offset(end) - offset
    origin_ns = trace['monotonic_origin'] * 1_000_000_000
    def utc_us(seconds):
        return (origin_ns + seconds * 1_000_000_000 + offset) / 1000
    event_times = [event['utc_us'] for event in events]
    fast = trace.get('fast_timing_samples', [])
    fast_times = [sample['seconds'] for sample in fast]
    spans = trace.get('capture_spans', [])
    rows = []
    previous = utc_us(0)
    for index, frame in enumerate(trace['frames']):
        finished = utc_us(frame['seconds'])
        span = spans[index] if index < len(spans) else None
        file = path.parent / frame['path']
        picture = Image.open(file).convert('RGB')
        if crop:
            picture = picture.crop(crop)
        pixels_hash = hashlib.sha256(picture.tobytes()).hexdigest()
        native_index = bisect.bisect_right(fast_times, frame['seconds']) - 1
        row = {
            'frame': frame['path'], 'file_sha256': digest(file),
            'capture_return_seconds': frame['seconds'], 'capture_return_utc_us': finished,
            'capture_return_utc': datetime.fromtimestamp(finished / 1_000_000, timezone.utc).isoformat(),
            'capture_started_utc_us': utc_us(span['started_seconds']) if span else None,
            'capture_duration_ms': span['duration_ms'] if span else None,
            'pixel_region': list(crop) if crop else [0, 0, picture.width, picture.height],
            'pixel_region_sha256': pixels_hash,
            'cpu_events_since_previous_capture': events[bisect.bisect_right(event_times, previous):
                                                       bisect.bisect_right(event_times, finished)],
            'last_fast_native_observation': fast[native_index] if native_index >= 0 else None,
            'first_fast_native_observation_after': fast[native_index + 1] if native_index + 1 < len(fast) else None,
        }
        rows.append(row)
        previous = finished
    held = []
    begin = 0
    for index in range(1, len(rows) + 1):
        if index < len(rows) and rows[index]['pixel_region_sha256'] == rows[begin]['pixel_region_sha256']:
            continue
        if index - begin >= 2:
            held.append({'first_frame': rows[begin]['frame'], 'last_frame': rows[index - 1]['frame'],
                         'count': index - begin, 'region': rows[begin]['pixel_region'],
                         'pixel_region_sha256': rows[begin]['pixel_region_sha256'],
                         'observed_equal_capture_return_span_ms':
                             (rows[index - 1]['capture_return_seconds'] - rows[begin]['capture_return_seconds']) * 1000})
        begin = index
    return {
        'timeline': str(path), 'timeline_sha256': digest(path),
        'clock_anchor_start': start, 'clock_anchor_end': end,
        'utc_minus_monotonic_offset_drift_ns': offset_drift,
        'anchor_bracket_ns': max(start['monotonic_after_ns'] - start['monotonic_before_ns'],
                                 end['monotonic_after_ns'] - end['monotonic_before_ns']),
        'clock_alignment_verified_within_two_ms': abs(offset_drift) <= 2_000_000,
        'frames': rows, 'consecutive_equal_observed_regions': held,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('run', type=Path)
    parser.add_argument('--log', type=Path)
    parser.add_argument('--prefix', default='GENIE_TRACE')
    parser.add_argument('--utc-field', default='utc_us')
    parser.add_argument('--crop', nargs=4, type=int, metavar=('LEFT', 'TOP', 'RIGHT', 'BOTTOM'))
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    log = args.log or args.run / 'app.log'
    output = args.output or args.run / 'trace-frame-correspondence.json'
    events = read_events(log, args.prefix, args.utc_field)
    timelines = sorted(args.run.glob('*-timeline.json'))
    if not timelines:
        parser.error('No motion timelines in the run directory')
    result = {
        'diagnostic_only': True,
        'scope': 'Actual CPU trace vs captured framebuffer/native observations; no GPU-completion or presentation assertion',
        'script_sha256': digest(Path(__file__)), 'app_log_sha256': digest(log),
        'native_sha256': (args.run / 'binary-sha256.txt').read_text().strip(),
        'trace_prefix': args.prefix, 'trace_utc_microseconds_field': args.utc_field,
        'cpu_events': events,
        'timelines': [summarize_timeline(path, events, args.crop) for path in timelines],
    }
    output.write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n')
    print(json.dumps({'output': str(output), 'cpu_event_count': len(events),
                      'timeline_count': len(timelines), 'diagnostic_only': True}, indent=2))


if __name__ == '__main__':
    main()
