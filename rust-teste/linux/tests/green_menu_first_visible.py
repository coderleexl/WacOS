"""Passive first-observed-content evidence; no repaint, input, or server grab.

This is a same-opening material/foreground consistency check, not a recovered
Windows compositor oracle. A sampled stream cannot prove unobserved scanouts.
"""
import ctypes as C
import hashlib
import json
import re
import threading
import time
from pathlib import Path

import numpy as np
from PIL import Image

from dock_native_ui import DockObservation


def decode_screen(reading):
    rows = np.frombuffer(reading['raw'], dtype=np.uint8).reshape(
        reading['height'], reading['bytes_per_line'])
    words = rows[:, :reading['width'] * 4].copy().view(
        '<u4' if reading['byte_order'] == 0 else '>u4').reshape(reading['height'], reading['width'])
    channels = []
    for mask in reading['masks']:
        assert mask > 0
        shift = (mask & -mask).bit_length() - 1
        channels.append((((words & mask) >> shift).astype(np.uint64) * 255 //
                         (mask >> shift)).astype(np.uint8))
    return np.stack(channels, axis=2)


def read_screen(observer, rectangle):
    """Actual composited root pixels, copied before XDestroyImage; no decoding."""
    left, top, width, height = rectangle
    assert min(left, top) >= 0 and 0 < width <= 1920 and 0 < height <= 1080
    assert left + width <= 1920 and top + height <= 1080
    started, utc = time.monotonic(), time.time_ns() // 1000
    image = observer.lib.XGetImage(observer.display, observer.root, left, top, width, height,
                                   C.c_ulong(-1).value, 2)
    try:
        if not image or image.contents.bits_per_pixel != 32:
            raise RuntimeError('Composited root read did not return packed 32-bit pixels')
        value = image.contents
        masks = [int(value.red_mask), int(value.green_mask), int(value.blue_mask)]
        if not all(masks):
            raise RuntimeError('Composited root read omitted actual RGB masks')
        raw = C.string_at(value.data, value.bytes_per_line * value.height)
        return {'started_monotonic': started, 'finished_monotonic': time.monotonic(),
                'started_utc_us': utc, 'finished_utc_us': time.time_ns() // 1000,
                'rectangle': list(rectangle), 'width': value.width, 'height': value.height,
                'bytes_per_line': value.bytes_per_line, 'byte_order': value.byte_order,
                'masks': masks, 'raw': raw}
    finally:
        if image:
            observer.lib.XDestroyImage(image)


def masks_for(kind, size):
    width, height = size
    material = np.zeros((height, width), dtype=bool)
    text = np.zeros_like(material)
    # Native client includes the source 24px shadow. Rectangles deliberately
    # exclude corners/rim, icons, dividers and the Fullscreen hover row.
    if kind == 'grid':
        assert size == [312, 266]
        # verde::paint draws one-physical-pixel dividers at body y=85/170;
        # the 24px native shadow offset puts them at y=109/194. Exclude
        # each source row AND one adjacent pixel on either side for AA.
        # These are fixed source-coordinate masks, never selected from images.
        material_rects = [(38, 104, 274, 108), (38, 111, 274, 113),
                          (38, 190, 274, 193), (38, 196, 274, 201)]
        text_rects = [(38, 30, 274, 54), (38, 115, 274, 139)]
    else:
        assert width == 238 and height in (130, 296)
        material_rects = [(168, 32, 198, 44), (168, 59, 198, 66)]
        text_rects = [(38, 30, 150, 51)]
    for left, top, right, bottom in material_rects:
        material[top:bottom, left:right] = True
    for left, top, right, bottom in text_rects:
        text[top:bottom, left:right] = True
    return material, text, {'material': material_rects, 'text': text_rects}


def compare_first(frames, background, reference, kind, expected_geometry, source_ready):
    """Never substitute a later favorable content frame for the first one.

    Exactly unchanged material AND text ROIs mean no observed menu content.
    A changed/unbracketed frame is UNKNOWN, not skipped. First-versus-stable
    real pixels must be exact. The separate mathematical flat-source-over
    classifier permits one UNORM8 code; it cannot make a mismatch pass.
    """
    size = list(reference.shape[1::-1])
    material, text, regions = masks_for(kind, size)
    inspected = np.zeros_like(material)
    inspected[28:-28, 28:-28] = True  # Include icons/other content when finding the first changed frame.
    stable = reference.astype(np.int16)
    backing = background.astype(np.int16)
    first = None
    transparent = []
    expected_input = [[24, 24, size[0] - 48, size[1] - 48]]
    for index, record in enumerate(frames):
        pixels = record['pixels'].astype(np.int16)
        if pixels.shape != reference.shape:
            return {'passed': False, 'classification': 'unknown', 'reason': 'First mapped frame has wrong size',
                    'first_frame_index': index, 'regions': regions}
        before, after = record['before'], record['after']
        if (before != after or before.get('map_state') != 2
                or before.get('geometry') != expected_geometry
                or before.get('input_rectangles') != expected_input):
            return {'passed': False, 'classification': 'unknown',
                    'reason': 'Earliest observed frame native identity/geometry/input bracket is unstable',
                    'first_frame_index': index, 'regions': regions}
        if np.array_equal(pixels[inspected], backing[inspected]):
            transparent.append(index)
            continue
        first = (index, record, pixels)
        break
    result = {'passed': False, 'classification': 'unknown', 'regions': regions,
              'unchanged_background_frame_indices': transparent, 'max_allowed_rgb_difference': 0,
              'claim': 'first sampled non-background content versus the same opening stable actual material',
              'not_claimed': 'unsampled scanouts, Windows kernel parity, native or hardware FPS'}
    if first is None:
        return {**result, 'reason': 'No sampled visible menu content'}
    index, record, pixels = first
    result['first_frame_index'] = index
    if not source_ready or not source_ready.get('passed'):
        return {**result, 'reason': 'Stable reference lacks fresh corresponding real-backdrop/material proof'}
    if source_ready.get('native_geometry') != expected_geometry:
        return {**result, 'reason': 'Stable material belongs to a different native region'}
    # Reference-derived ink positions are used only to establish foreground
    # presence/consistency. They do not assert particular font rasterization.
    threshold = float(np.median(stable[material])) - 50
    ink = text & (stable.max(axis=2) < threshold)
    result['stable_ink_pixels'] = int(ink.sum())
    if ink.sum() < 12:
        return {**result, 'reason': 'Stable reference has insufficient distinguishable text ink'}
    material_error = np.abs(pixels[material] - stable[material])
    ink_error = np.abs(pixels[ink] - stable[ink])
    result.update(material_max_rgb_difference=int(material_error.max()),
                  ink_max_rgb_difference=int(ink_error.max()),
                  material_different_pixels=int(np.any(material_error, axis=1).sum()),
                  ink_different_pixels=int(np.any(ink_error, axis=1).sum()))
    if kind == 'grid':
        # Existing light grid fallback uses Color32(245,245,246,242). Allow
        # one code for UNORM8 compositing; do not fit a color to captured data.
        # Color32 first stores premultiplied UNORM8 channels: (233,233,233).
        # This is a fixed source-color calculation, not a sampled/fitted tint.
        premultiplied = np.rint(np.array([245, 245, 246]) * (242 / 255))
        fallback = np.rint(premultiplied + backing * (13 / 255)).astype(np.int16)
        first_flat = np.abs(pixels[material] - fallback[material])
        stable_flat = np.abs(stable[material] - fallback[material])
        result['fallback'] = {'source_rgba': [245, 245, 246, 242],
                              'premultiplied_rgb': premultiplied.astype(int).tolist(),
                              'first_max_difference': int(first_flat.max()),
                              'stable_max_difference': int(stable_flat.max()),
                              'stable_pixels_separated_by_more_than_two_codes':
                                  int((stable_flat.max(axis=1) > 2).sum())}
        if (stable_flat.max(axis=1) > 2).sum() < 32:
            return {**result, 'reason': 'Actual reference cannot distinguish glass from flat fallback'}
        if first_flat.max() <= 1:
            return {**result, 'classification': 'flat_fallback',
                    'reason': 'First sampled material matches source flat fallback over real pre-open pixels'}
    if material_error.max() != 0 or ink_error.max() != 0:
        return {**result, 'classification': 'content_mismatch',
                'reason': 'First sampled material/text differs from same-opening stable real content'}
    return {**result, 'passed': True, 'classification': 'first_observed_content_matches',
            'reason': 'Material and text independently match actual stable content exactly'}


class PassiveFirstVisible:
    """One independent observer connection per opening, armed before input."""
    def __init__(self, display, pid, title, size, label, output, *, kind='grid'):
        if not re.fullmatch(r':[1-9][0-9]*(?:\.0)?', display):
            raise ValueError('First-visible sampler requires a nonzero private local display')
        self.display, self.pid, self.title = display, pid, title
        self.size, self.label, self.output, self.kind = list(size), label, Path(output), kind
        self.armed, self.stop_requested = threading.Event(), threading.Event()
        self.samples, self.states = [], []
        self.baseline = None
        self.error = None
        self.thread = threading.Thread(target=self._sample, name='green-first-visible', daemon=True)
        self.thread.start()
        if not self.armed.wait(5):
            self.stop()
            raise AssertionError('First-visible observer did not arm: ' + str(self.error))
        if self.error:
            self.stop()
            raise AssertionError(self.error)

    def _sample(self):
        observer = None
        try:
            observer = DockObservation(self.display)
            known = None

            def snapshot():
                nonlocal known
                if known is None or not observer.attributes(known):
                    matches = [wid for wid, title in observer.named_windows(self.pid).items()
                               if title == self.title]
                    if len(matches) > 1:
                        raise RuntimeError('First-visible menu identity is ambiguous')
                    known = matches[0] if matches else None
                if known is None:
                    return {'window': None, 'map_state': None}
                attributes = observer.attributes(known)
                if not attributes:
                    known = None
                    return {'window': None, 'map_state': None}
                pid = observer.property(known, '_NET_WM_PID')
                title = observer.property(known, '_NET_WM_NAME')
                if pid != [self.pid] or title != self.title:
                    raise RuntimeError('First-visible native identity changed')
                return {'window': known, 'pid': pid, 'title': title,
                        'map_state': attributes['map_state'], 'geometry': observer.root_geometry(known),
                        'input_rectangles': observer.input_rectangles(known)}

            before = snapshot()
            baseline = read_screen(observer, [0, 0, 1920, 1080])
            after = snapshot()
            if before.get('map_state') == 2 or after.get('map_state') == 2:
                raise RuntimeError('Sampler was not armed before the menu mapped')
            self.baseline = {'before': before, 'after': after, 'reading': baseline}
            self.armed.set()
            deadline = time.monotonic() + 12
            while not self.stop_requested.is_set() and time.monotonic() < deadline:
                begun = time.monotonic()
                before = snapshot()
                self.states.append({'monotonic': begun, 'native': before})
                if before.get('map_state') == 2:
                    rectangle = before.get('geometry')
                    if not rectangle or rectangle[2:] != self.size:
                        raise RuntimeError('First mapped menu has unexpected native geometry')
                    reading = read_screen(observer, rectangle)
                    after = snapshot()
                    self.samples.append({'before': before, 'after': after, 'reading': reading})
                    if len(self.samples) >= 180:
                        break  # Bounded in-memory images; never overwrite early frames.
                self.stop_requested.wait(max(0, 1 / 60 - (time.monotonic() - begun)))
        except BaseException as error:
            self.error = type(error).__name__ + ': ' + str(error)
        finally:
            self.armed.set()
            if observer is not None:
                observer.close()

    def stop(self):
        self.stop_requested.set()
        self.thread.join(5)
        if self.thread.is_alive():
            raise AssertionError('First-visible observer failed to stop; evidence incomplete')

    def finish(self, reference=None, geometry=None, source_ready=None):
        self.stop()
        self.output.mkdir(parents=True, exist_ok=True)
        result = {'passed': False, 'label': self.label, 'title': self.title, 'kind': self.kind,
                  'display': self.display, 'application_pid': self.pid, 'samples': [],
                  'native_states': self.states, 'error': self.error,
                  'method': 'independent XGetImage of composited root; no input/repaint/grab; PNG after join',
                  'requested_sample_period_seconds': 1 / 60,
                  'scope': 'first observed content; unobserved scanouts and hardware FPS are not proven'}

        def retain(name, pixels):
            path = self.output / name
            Image.fromarray(pixels.astype(np.uint8), 'RGB').save(path)
            return {'path': name, 'sha256': hashlib.sha256(path.read_bytes()).hexdigest()}

        decoded = []
        for index, sample in enumerate(self.samples):
            pixels = decode_screen(sample['reading'])
            metadata = {k: v for k, v in sample['reading'].items() if k != 'raw'}
            result['samples'].append({'before': sample['before'], 'after': sample['after'],
                'capture': metadata, **retain(f'frame-{index:03}.png', pixels)})
            decoded.append({**sample, 'pixels': pixels})
        if self.baseline is not None:
            background = decode_screen(self.baseline['reading'])
            result['baseline'] = {'before': self.baseline['before'], 'after': self.baseline['after'],
                'capture': {k: v for k, v in self.baseline['reading'].items() if k != 'raw'},
                **retain('pre-open-screen.png', background)}
        if reference is not None and geometry is not None and self.baseline is not None and not self.error:
            left, top, width, height = geometry
            background = background[top:top + height, left:left + width]
            result['reference'] = {**retain('stable-reference.png', reference),
                                   'native_geometry': geometry, 'source_readiness': source_ready}
            result['comparison'] = compare_first(decoded, background, reference, self.kind,
                                                  geometry, source_ready)
            result['passed'] = result['comparison']['passed']
        else:
            result['comparison'] = {'passed': False, 'classification': 'unknown',
                                    'reason': self.error or 'No stable reference before test termination'}
        starts = [s['reading']['started_monotonic'] for s in self.samples]
        result['actual_capture_start_gaps_seconds'] = [b - a for a, b in zip(starts, starts[1:])]
        (self.output / 'results.json').write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n')
        return result
