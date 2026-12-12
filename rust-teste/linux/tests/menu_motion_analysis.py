#!/usr/bin/env python3
"""Inspect a finder_ui owned-window clip for visible blink and fade transitions.

Usage: python3 tests/menu_motion_analysis.py artifacts/finder-ui/run-...
Reads only the recorded video and events. This is a visible-transition check,
not an application FPS benchmark or an exact 50/50/160-ms timing assertion.
"""
import argparse
import json
from pathlib import Path
import statistics
import subprocess


def frames(video, region):
    x, y, width, height = map(int, region)
    raw = subprocess.check_output(['ffmpeg', '-v', 'error', '-i', str(video),
                                   '-vf', f'crop={width}:{height}:{x}:{y}:exact=1',
                                   '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'])
    stride = width * height * 3
    assert len(raw) % stride == 0
    return [raw[i:i + stride] for i in range(0, len(raw), stride)]


def analyze(directory):
    events = json.loads((directory / 'events.json').read_text())
    start = next(i for i, event in enumerate(events) if event['event'] == 'menu_movie_started')
    geometry = next(event for event in reversed(events[:start])
                    if event['event'] == 'context_geometry' and event['shape'] == 'file')
    left, top, right, _bottom = geometry['rect']
    # Single ordinary file menu, source order: nine24-high rows and three
    # 11-high separators precede Copy; its top is menu.top+5+249.
    highlight_region = [int(left + 100), int(top + 5 + 249 + 4), int(right - left - 114), 16]
    tint_region = [int(right - 50), int(top + 30), 20, 8]
    video = directory / 'menu-motion.mp4'
    metadata = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-select_streams', 'v:0',
                                                 '-show_streams', '-of', 'json', str(video)], text=True))['streams'][0]
    numerator, denominator = map(int, metadata['avg_frame_rate'].split('/'))
    fps = numerator / denominator
    timestamp_metadata = json.loads(subprocess.check_output([
        'ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_frames',
        '-show_entries', 'frame=best_effort_timestamp_time', '-of', 'json', str(video)], text=True))
    timestamps = [float(frame['best_effort_timestamp_time']) for frame in timestamp_metadata['frames']]
    highlight = []
    for index, frame in enumerate(frames(video, highlight_region)):
        count = sum(frame[i + 2] > 150 and frame[i] < 55 and frame[i + 1] < 145
                    for i in range(0, len(frame), 3))
        highlight.append(count / (len(frame) / 3))
    transitions = []
    prior = None
    assert len(timestamps) == len(highlight), 'Decoded pixels and timestamp count differ'
    for index, ratio in enumerate(highlight):
        active = ratio > .5
        if active != prior:
            transitions.append({'frame': index, 'seconds': round(timestamps[index] - timestamps[0], 4), 'highlighted': active})
            prior = active
    states = [entry['highlighted'] for entry in transitions]
    visible_blink = states[:4] == [True, False, True, False]
    tint = [sum(frame) / len(frame) for frame in frames(video, tint_region)]
    initial, final = statistics.median(tint[:5]), statistics.median(tint[-5:])
    low, high = sorted((initial, final))
    # Ignore lossy-codec fluctuations smaller than half an RGB level and
    # endpoints. At least two visible intermediate colors must occur.
    intermediate = sorted(set(round(value * 2) / 2 for value in tint if low + 1 < value < high - 1))
    visible_fade = high - low > 3 and len(intermediate) >= 2
    report = {
        'video': video.name, 'encoded_average_fps': fps, 'encoded_frames': len(highlight),
        'time_source': 'Decoded frame best_effort_timestamp_time; not frame-index/FPS approximation',
        'highlight_region': highlight_region, 'tint_region': tint_region,
        'highlight_transitions': transitions, 'tint_initial_mean': initial, 'tint_final_mean': final,
        'intermediate_tint_levels': intermediate, 'visible_blink_sequence': visible_blink,
        'visible_intermediate_fade': visible_fade, 'passed': visible_blink and visible_fade,
        'scope': 'Visible highlighted/off/on/exit sequence and intermediate tint colors in this private clip. '
                 'Sampling FPS is not application throughput; no exact-duration or all-hardware claim.',
    }
    (directory / 'menu-motion-analysis.json').write_text(json.dumps(report, indent=2) + '\n')
    return report


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    report = analyze(parser.parse_args().directory)
    print(json.dumps(report, indent=2))
    raise SystemExit(0 if report['passed'] else 1)
