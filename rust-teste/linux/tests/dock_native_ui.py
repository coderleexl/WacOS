#!/usr/bin/env python3
"""Independent native Dock regression on an owned composited X11 desktop.

The existing Genie fixture supplies only the private desktop/process scaffold
and, for --scope genie, its unchanged lifecycle assertions. This file owns its
Dock assertions, screen captures and artifacts. Never connects to DISPLAY=:0.
"""
import argparse
import ctypes as C
import ctypes.util
from datetime import datetime
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time

import numpy as np
from PIL import Image
from scipy import signal

import genie_native_ui as fixture

PROJECT = Path(__file__).resolve().parents[1]
BASELINE = PROJECT / 'artifacts/genie-native-candidates/a6d1237f4e62/wacos-linux-preview'
SOURCE_X11 = fixture.X11
SOURCE_SCENE = fixture.native_scene
ALPHA_OUTPUT = None


class XImagePrefix(C.Structure):
    _fields_ = [('width', C.c_int), ('height', C.c_int), ('xoffset', C.c_int),
                ('format', C.c_int), ('data', C.c_void_p), ('byte_order', C.c_int),
                ('bitmap_unit', C.c_int), ('bitmap_bit_order', C.c_int),
                ('bitmap_pad', C.c_int), ('depth', C.c_int), ('bytes_per_line', C.c_int),
                ('bits_per_pixel', C.c_int), ('red_mask', C.c_ulong),
                ('green_mask', C.c_ulong), ('blue_mask', C.c_ulong)]


class XVisualPrefix(C.Structure):
    _fields_ = [('ext_data', C.c_void_p), ('visualid', C.c_ulong), ('visual_class', C.c_int),
                ('red_mask', C.c_ulong), ('green_mask', C.c_ulong), ('blue_mask', C.c_ulong)]


def save_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + '\n')


def validate_atomic_probe_owner(display, lock_pid, peer_pid, peer_uid, server_parent,
                                executable, command, own_pid, own_uid):
    """Fail closed before any server grab; DISPLAY or --isolated alone proves nothing."""
    number = display.removeprefix(':').removesuffix('.0')
    if display not in (':' + number, ':' + number + '.0') or not number.isdecimal() or int(number) == 0:
        raise RuntimeError('Atomic evidence requires a local nonzero private display')
    # -displayfd servers need not create the legacy /tmp/.Xn-lock file.
    # The connected Unix socket's kernel credentials identify the server;
    # a present lock is additional evidence and must never contradict it.
    if (peer_pid <= 0 or peer_uid != own_uid or server_parent != own_pid
            or (lock_pid is not None and (lock_pid <= 0 or peer_pid != lock_pid))):
        raise RuntimeError('X socket peer/lock/parent identity does not prove our owned server')
    if Path(executable).name != 'Xvfb' or not command or Path(command[0]).name != 'Xvfb':
        raise RuntimeError('Atomic evidence requires the actual Xvfb executable')
    if ('-displayfd' not in command or '-screen' not in command
            or not any(command[i:i + 2] == ['-nolisten', 'tcp'] for i in range(len(command) - 1))):
        raise RuntimeError('Xvfb is not the fixture displayfd/local-only server')
    return {'display': display, 'server_pid': peer_pid, 'peer_uid': peer_uid,
            'legacy_lock_pid': lock_pid, 'legacy_lock_present': lock_pid is not None,
            'server_parent': server_parent, 'executable': executable, 'command': command}


def classify_preparation(probe, first_mapping, content_seen):
    """Classify one bracketed real buffer read, never infer zero from no data."""
    before, after, pixels = (probe.get(key) for key in ('before', 'after', 'pixels'))
    unknown = {'classification': 'unknown', 'proves_content': False}
    if not before or not after or not pixels or not pixels.get('available'):
        return {**unknown, 'reason': 'Missing native bracket or actual RGBA read'}
    if probe.get('earlier_observation_changed'):
        return {**unknown, 'reason': 'Initial native fault observation changed before the RGBA bracket'}
    if not before.get('available') or not after.get('available') or before != after:
        return {**unknown, 'reason': 'Native mapping/geometry/protocol/focus changed across the read'}
    required = {'mapped', 'overlay_geometry', 'overlay_ancestor_geometry', 'overlay', 'overlay_ancestor',
                'dock_above', 'overlay_above', 'input_rectangles', 'focus', 'active'}
    if not required.issubset(before) or any(not isinstance(before[key], list) or len(before[key]) != 4
                                          for key in ('overlay_geometry', 'overlay_ancestor_geometry')):
        return {**unknown, 'reason': 'Native bracket has incomplete required fields'}
    if before['mapped'] != [True, True]:
        return {**unknown, 'reason': 'Both native windows were not mapped throughout the read'}
    source = pixels.get('source_drawable')
    expected_geometry = before['overlay_geometry'] if source == before['overlay'] else before['overlay_ancestor_geometry']
    if (source not in (before['overlay'], before['overlay_ancestor'])
            or pixels.get('client_geometry') != before['overlay_geometry']
            or pixels.get('source_geometry') != expected_geometry
            or pixels.get('full_surface_size') != expected_geometry[2:]
            or pixels.get('full_surface_max_rgba') is None
            or pixels.get('full_surface_nonzero_values') is None):
        return {**unknown, 'reason': 'RGBA read does not cover the same complete native surface'}
    clear = pixels['full_surface_max_rgba'] == [0, 0, 0, 0] and pixels['full_surface_nonzero_values'] == 0
    bad = not before['dock_above'] or not before['overlay_above']
    if before['input_rectangles'] or before['focus']['window'] == before['overlay'] or before['active'] == before['overlay']:
        return {'classification': 'input_violation', 'proves_content': not clear,
                'reason': 'Genie received input region or focus/activation'}
    if not clear:
        return {'classification': 'visible_bad' if bad else 'visible_good',
                'proves_content': True, 'reason': 'Actual surface contains nonzero RGBA'}
    if first_mapping and not content_seen:
        return {'classification': 'transparent_preparation', 'proves_content': False,
                'reason': 'First mapping only; complete RGBA zero and stable inactive empty-input bracket'}
    if content_seen:
        return {'classification': 'content_bad' if bad else 'content_good', 'proves_content': False,
                'reason': 'Content phase already observed; no preparation exemption remains'}
    return {**unknown, 'reason': 'No proven unmapped-to-first-mapping preparation boundary'}


def observe_genie_mapping(track, window, attributes):
    """Track real same-XID IsUnmapped -> IsViewable; absence proves nothing."""
    if window is None:
        return False
    if track.get('window') != window:
        previous_mapping = track.get('prior_mapping', False) or track.get('mapped_once', False)
        content_seen = track.get('content_seen', False)
        track.clear()
        track.update(window=window, saw_unmapped=False, mapped_once=False,
                     closed=False, content_seen=content_seen, prior_mapping=previous_mapping)
    state = attributes.get('map_state') if attributes else None
    if state == 0:  # X11 IsUnmapped. IsUnviewable/unknown is not equivalent.
        track['saw_unmapped'] = True
        if track['mapped_once']:
            track['closed'] = True
    elif state == 2:
        track['mapped_once'] = True
    return bool(state == 2 and track['saw_unmapped'] and not track['closed'] and not track['prior_mapping'])


def stable_mapped_order(order):
    return (order.get('mapped_before') == [True, True]
            and order.get('mapped_after') == [True, True]
            and order.get('stable_ancestors') is True)


def observe_genie_stable_order(track, window, order):
    """A later real IsViewable pair may follow an earlier IsUnmapped read.

    None means this query supplied no stable mapping evidence. It must never
    reset the same-XID/prior-mapping/closed history or create IsUnmapped proof.
    """
    if (window is None or not stable_mapped_order(order)
            or not isinstance(order.get('second_ancestor'), int)
            or order['second_ancestor'] <= 0):
        return None
    first = observe_genie_mapping(track, window, {'map_state': 2})
    return first and not track.get('content_seen', False)


def mapped_probe_endpoints(probe):
    # Keep even a changing bracket: its UNKNOWN fault still blocks acceptance.
    # This is selection for review, never eligibility for a clear exemption.
    return {name: part for name in ('before', 'after')
            if (part := (probe or {}).get(name) or {}).get('available')
            and isinstance(part.get('mapped'), list) and len(part['mapped']) == 2
            and part['mapped'][1] is True}


def summarize_native_stacking(trace):
    visible = [s for s in trace['samples'] if s.get('overlay_visible')]
    stable = [s for s in trace['samples'] if stable_mapped_order(s.get('dock_over_genie', {}))]
    reviewed = [s for s in trace['samples'] if stable_mapped_order(s.get('dock_over_genie', {}))
                or mapped_probe_endpoints(s.get('genie_preparation_probe'))]
    outer_stable = [s for s in visible if stable_mapped_order(s.get('dock_over_genie', {}))]
    raw_bad, raw_missing, exempt, unknown, unresolved, content, failures = ([] for _ in range(7))
    content_evidence_seen = False
    probe_sources, late_native = [], []
    mapped = all((s.get('dock_attributes') or {}).get('map_state') == 2 for s in visible)
    for sample in reviewed:
        timestamp = sample['seconds']
        order = sample.get('dock_over_genie', {})
        order_stable = stable_mapped_order(order)
        probe = sample.get('genie_preparation_probe')
        endpoints = mapped_probe_endpoints(probe)
        if endpoints:
            probe_sources.append({'seconds': timestamp, 'endpoints': list(endpoints)})
        if not sample.get('overlay_visible'):
            late_native.append({'seconds': timestamp, 'stable_order': order_stable,
                                'probe_endpoints': list(endpoints)})
        bad_order = ((order_stable and order.get('first_above_second') is False)
                     or any(part.get('dock_above') is False for part in endpoints.values()))
        missing_above = ((order_stable and '_NET_WM_STATE_ABOVE' not in
                          sample.get('overlay_protocol', {}).get('state_names', []))
                         or any(part.get('overlay_above') is False for part in endpoints.values()))
        native_input_fault = any(part.get('input_rectangles')
                                 or (part.get('overlay') is not None and (
                                     (part.get('focus') or {}).get('window') == part['overlay']
                                     or part.get('active') == part['overlay']))
                                 for part in endpoints.values())
        if any(part['mapped'][0] is not True for part in endpoints.values()):
            mapped = False
        if bad_order:
            raw_bad.append(timestamp)
        if missing_above:
            raw_missing.append(timestamp)
        # Recompute from actual retained evidence rather than trust a cached
        # verdict. Historical missing probes cannot create an exemption.
        observed = sample.get('genie_visibility_classification', {}).get('classification', 'unknown')
        if probe:
            observed = classify_preparation(probe, probe.get('first_mapping', False),
                                             probe.get('content_seen_before', True))['classification']
            pixels = probe.get('pixels') or {}
            if pixels.get('available') and pixels.get('full_surface_nonzero_values', 0) > 0:
                content_evidence_seen = True
        elif observed != 'content_good' or not content_evidence_seen:
            # Only a continued content phase may rely on an earlier actual
            # pixel read. A cached verdict alone is never new pixel evidence.
            observed = 'unknown'
        if observed == 'transparent_preparation':
            exempt.append(timestamp)
        elif observed in ('visible_bad', 'content_bad', 'input_violation'):
            failures.append(timestamp)
        elif observed in ('visible_good', 'content_good') and not (bad_order or missing_above):
            content.append(timestamp)
        else:
            unknown.append(timestamp)
            if bad_order or missing_above or native_input_fault:
                unresolved.append(timestamp)
    accepted = len(content) >= 2 and not failures and not unresolved and mapped
    return {'initial_visible_samples': len(visible), 'stable_mapped_samples': len(stable),
            'native_evidence_reviewed_samples': len(reviewed),
            'mapped_probe_sources': probe_sources, 'outer_unmapped_native_evidence': late_native,
            'unstable_map_or_reparent_boundary_seconds': [s['seconds'] for s in visible
                                                         if not stable_mapped_order(s.get('dock_over_genie', {}))],
            'wrong_order_seconds': raw_bad, 'overlay_missing_native_above_seconds': raw_missing,
            'transparent_preparation_seconds': exempt, 'verified_content_seconds': content,
            'unknown_seconds': unknown, 'unresolved_fault_seconds': unresolved,
            'visible_or_content_phase_violation_seconds': failures, 'dock_mapped_throughout': mapped,
            'accepted_visible_content_and_input_contract': accepted,
            'historical_mapped_only_gate_would_pass': len(outer_stable) >= 2 and all(
                s['dock_over_genie']['first_above_second'] and '_NET_WM_STATE_ABOVE' in
                s.get('overlay_protocol', {}).get('state_names', []) for s in outer_stable) and mapped}


def verify_probe_images(trace, output):
    """After sampling/PNG flush, bind claimed zero/nonzero to retained pixels."""
    for sample in trace['samples']:
        pixels = (sample.get('genie_preparation_probe') or {}).get('pixels') or {}
        if not pixels.get('available'):
            continue
        path = (output / pixels['full_surface_rgba_path']).resolve()
        assert path.is_relative_to(output.resolve()), 'Probe evidence escaped the owned run'
        rgba = np.asarray(Image.open(path).convert('RGBA'))
        assert [rgba.shape[1], rgba.shape[0]] == pixels['full_surface_size'], 'Probe image dimensions differ'
        assert hashlib.sha256(rgba.tobytes()).hexdigest() == pixels['full_surface_pixels_sha256'], 'Probe pixel SHA differs'
        assert rgba.max(axis=(0, 1)).tolist() == pixels['full_surface_max_rgba'], 'Probe maximum differs from actual saved pixels'
        assert int(np.count_nonzero(rgba)) == pixels['full_surface_nonzero_values'], 'Probe nonzero count differs'


class DockObservation(SOURCE_X11):
    """Add actual root-tree order, including unmanaged Genie/Dock windows."""
    def __init__(self, display):
        super().__init__(display)
        self.display_name = display
        # Resolve/bind once, before any motion/native observation bracket.
        self.composite = None
        self.composite_error = None
        try:
            library = ctypes.util.find_library('Xcomposite')
            if not library:
                raise RuntimeError('Xcomposite library unavailable')
            self.composite = C.CDLL(library)
            self.composite.XCompositeNameWindowPixmap.argtypes = [C.c_void_p, C.c_ulong]
            self.composite.XCompositeNameWindowPixmap.restype = C.c_ulong
        except Exception as error:
            self.composite_error = str(error)
        self.lib.XGetGeometry.argtypes = [C.c_void_p, C.c_ulong, C.POINTER(C.c_ulong),
            C.POINTER(C.c_int), C.POINTER(C.c_int), C.POINTER(C.c_uint),
            C.POINTER(C.c_uint), C.POINTER(C.c_uint), C.POINTER(C.c_uint)]
        self.lib.XGetImage.argtypes = [C.c_void_p, C.c_ulong, C.c_int, C.c_int,
                                       C.c_uint, C.c_uint, C.c_ulong, C.c_int]
        self.lib.XGetImage.restype = C.POINTER(XImagePrefix)
        self.lib.XDestroyImage.argtypes = [C.POINTER(XImagePrefix)]
        self.lib.XFreePixmap.argtypes = [C.c_void_p, C.c_ulong]
        self.lib.XConnectionNumber.argtypes = [C.c_void_p]
        self.lib.XConnectionNumber.restype = C.c_int
        self.lib.XGrabServer.argtypes = [C.c_void_p]
        self.lib.XUngrabServer.argtypes = [C.c_void_p]
        self.lib.XSync.argtypes = [C.c_void_p, C.c_int]

    def atom_names(self, values):
        self.lib.XGetAtomName.argtypes = [C.c_void_p, C.c_ulong]
        self.lib.XGetAtomName.restype = C.c_void_p
        cache = self.__dict__.setdefault('atom_name_cache', {})
        for atom in values:
            if atom not in cache:
                data = self.lib.XGetAtomName(self.display, atom)
                try:
                    cache[atom] = C.string_at(data).decode('utf-8', 'replace') if data else None
                finally:
                    if data:
                        self.lib.XFree(data)
        return [cache[atom] for atom in values]

    def protocol(self, window):
        types = self.property(window, '_NET_WM_WINDOW_TYPE') or []
        states = self.property(window, '_NET_WM_STATE') or []
        return {'type_atoms': types, 'type_names': self.atom_names(types),
                'state_atoms': states, 'state_names': self.atom_names(states),
                'transient_for': self.property(window, 'WM_TRANSIENT_FOR'),
                'wm_hints': self.property(window, 'WM_HINTS')}

    def input_focus(self):
        self.lib.XGetInputFocus.argtypes = [C.c_void_p, C.POINTER(C.c_ulong), C.POINTER(C.c_int)]
        focus, revert = C.c_ulong(), C.c_int()
        status = self.lib.XGetInputFocus(self.display, C.byref(focus), C.byref(revert))
        return {'window': int(focus.value), 'revert_to': int(revert.value), 'available': bool(status)}

    def checked_property(self, window, name):
        """Distinguish an absent property from a failed native query."""
        kind, fmt, count, remaining = C.c_ulong(), C.c_int(), C.c_ulong(), C.c_ulong()
        data = C.POINTER(C.c_ubyte)()
        status = self.lib.XGetWindowProperty(self.display, int(window), self.atom(name),
            0, 4096, False, 0, C.byref(kind), C.byref(fmt), C.byref(count),
            C.byref(remaining), C.byref(data))
        try:
            if status or remaining.value or (count.value and not data):
                return {'available': False}
            value = None
            if kind.value and fmt.value == 32:
                words = C.cast(data, C.POINTER(C.c_ulong))
                value = [int(words[i]) for i in range(count.value)]
            elif kind.value and fmt.value == 8:
                value = C.string_at(data, count.value).decode('utf-8', 'replace')
            elif kind.value:
                return {'available': False}
            return {'available': True, 'present': bool(kind.value), 'value': value}
        finally:
            if data:
                self.lib.XFree(data)

    def preparation_snapshot(self, dock, overlay):
        """Same fields before/after a passive buffer read; no server grab."""
        started = time.monotonic()
        dock_attrs, overlay_attrs = self.attributes(dock), self.attributes(overlay)
        a, b = self.ancestor(dock), self.ancestor(overlay)
        order = self.children(self.root)
        properties = {name: self.checked_property(overlay, name) for name in
                      ('_NET_WM_WINDOW_TYPE', '_NET_WM_STATE', '_NET_WM_PID', '_NET_WM_NAME', 'WM_HINTS', 'WM_TRANSIENT_FOR')}
        dock_properties = {name: self.checked_property(dock, name) for name in
                           ('_NET_WM_WINDOW_TYPE', '_NET_WM_STATE', '_NET_WM_PID')}
        active = self.checked_property(self.root, '_NET_ACTIVE_WINDOW')
        count, ordering = C.c_int(-1), C.c_int()
        data = self.shape.XShapeGetRectangles(self.display, int(overlay), 2, C.byref(count), C.byref(ordering))
        try:
            if count.value > 0 and not data:
                count.value = -1
            rectangles = [[data[i].x, data[i].y, data[i].width, data[i].height] for i in range(max(0, count.value))]
        finally:
            if data:
                self.lib.XFree(data)
        snapshot = {'dock': dock, 'overlay': overlay, 'dock_attributes': dock_attrs,
                    'overlay_attributes': overlay_attrs, 'dock_ancestor': a, 'overlay_ancestor': b,
                    'dock_geometry': self.root_geometry(dock), 'overlay_geometry': self.root_geometry(overlay),
                    'overlay_ancestor_geometry': self.root_geometry(b) if b else None,
                    'mapped': [bool(v and v['map_state'] == 2) for v in (dock_attrs, overlay_attrs)],
                    'dock_above': a in order and b in order and order.index(a) > order.index(b),
                    'overlay_above': self.atom('_NET_WM_STATE_ABOVE') in (properties['_NET_WM_STATE'].get('value') or []),
                    'properties': properties, 'dock_properties': dock_properties,
                    'input_rectangles': rectangles, 'focus': self.input_focus(),
                    'active': (active.get('value') or [None])[0]}
        snapshot['available'] = bool(dock_attrs and overlay_attrs and a and b and a in order and b in order
            and all(v['available'] for v in (*properties.values(), *dock_properties.values(), active))
            and snapshot['overlay_geometry'] and snapshot['overlay_ancestor_geometry']
            and properties['_NET_WM_WINDOW_TYPE'].get('value') and count.value >= 0
            and snapshot['focus']['available'])
        return snapshot, {'started_monotonic': started, 'finished_monotonic': time.monotonic()}

    def close(self):
        # Sampling has stopped before its connection is closed. No PNG encoding
        # belongs inside the live motion observation/alpha-read interval.
        try:
            for path, pixels in self.__dict__.pop('pending_alpha_images', []):
                path.parent.mkdir(exist_ok=True)
                Image.fromarray(pixels, 'RGBA').save(path)
        finally:
            super().close()

    def _read_alpha(self, window, after_read=None):
        """Copy the existing redirected buffer; never redirect/request paint.

        after_read brackets only native queries/XGetImage/the owned raw copy.
        It runs before cleanup and all NumPy decoding, statistics or hashes,
        including failed-read paths (which remain unavailable, never zero).
        """
        timings = {'started_monotonic': time.monotonic()}
        pixmap, image = 0, None
        try:
            if self.composite is None:
                return {**timings, 'available': False, 'reason': self.composite_error}
            # KWin redirects root-level frames, not necessarily each client.
            # Try the client first; otherwise read the existing WM frame pixmap
            # and crop the actual client rectangle. Never redirect a window or
            # alter the compositor to make a diagnostic read succeed.
            client_geometry = self.root_geometry(window)
            source, source_geometry, visual_masks = None, None, None
            attempts = []
            for candidate in dict.fromkeys([window, self.ancestor(window)]):
                if candidate is None:
                    continue
                pixmap = self.composite.XCompositeNameWindowPixmap(self.display, candidate)
                root, x, y = C.c_ulong(), C.c_int(), C.c_int()
                width, height, border, depth = (C.c_uint() for _ in range(4))
                ok = self.lib.XGetGeometry(self.display, pixmap, C.byref(root), C.byref(x), C.byref(y),
                                           C.byref(width), C.byref(height), C.byref(border), C.byref(depth))
                attempts.append({'drawable': candidate, 'geometry_ok': bool(ok), 'depth': depth.value})
                if ok and depth.value == 32 and width.value and height.value:
                    source, source_geometry = candidate, self.root_geometry(candidate)
                    attributes = fixture.XWindowAttributes()
                    if self.lib.XGetWindowAttributes(self.display, candidate, C.byref(attributes)) and attributes.visual:
                        visual = C.cast(attributes.visual, C.POINTER(XVisualPrefix)).contents
                        visual_masks = [visual.red_mask, visual.green_mask, visual.blue_mask]
                    break
                self.lib.XFreePixmap(self.display, pixmap)
                pixmap = 0
            if source is None:
                return {**timings, 'available': False, 'reason': 'No readable redirected depth-32 client or frame pixmap', 'attempts': attempts}
            if width.value * height.value > 1280 * 800 * 4:
                return {**timings, 'available': False, 'reason': 'Unexpectedly large fixture pixmap'}
            timings['xgetimage_started_monotonic'] = time.monotonic()
            image = self.lib.XGetImage(self.display, pixmap, 0, 0, width, height,
                                       C.c_ulong(-1).value, 2)
            timings['xgetimage_returned_monotonic'] = time.monotonic()
            if not image or image.contents.bits_per_pixel != 32:
                return {**timings, 'available': False, 'reason': 'XGetImage did not return packed 32-bit pixels'}
            value = image.contents
            masks = [value.red_mask, value.green_mask, value.blue_mask]
            # XGetImage of a pixmap may not carry Visual masks in its XImage.
            if not all(masks):
                masks = visual_masks
            if not masks or not all(masks):
                return {**timings, 'available': False, 'reason': 'No actual source visual RGB masks'}
            alpha_mask = (~(masks[0] | masks[1] | masks[2])) & 0xffffffff
            if not alpha_mask:
                return {**timings, 'available': False, 'reason': 'No alpha bits outside RGB masks'}
            raw = C.string_at(value.data, value.bytes_per_line * value.height)
            timings['rawcopy_finished_monotonic'] = time.monotonic()
            return {**timings, 'available': True, 'window': window, 'depth': value.depth,
                    'source_drawable': source, 'client_geometry': client_geometry,
                    'source_geometry': source_geometry, 'source_visual_masks': masks,
                    'alpha_mask': alpha_mask, 'width': value.width, 'height': value.height,
                    'bytes_per_line': value.bytes_per_line, 'byte_order': value.byte_order,
                    'raw': raw}
        except Exception as error:
            return {**timings, 'available': False, 'reason': str(error)}
        finally:
            try:
                if after_read is not None:
                    after_read()
            finally:
                if image:
                    self.lib.XDestroyImage(image)
                if pixmap:
                    self.lib.XFreePixmap(self.display, pixmap)

    def _decode_alpha(self, reading):
        """Decode frozen owned bytes after the native after-snapshot is complete."""
        timings = {key: value for key, value in reading.items() if key.endswith('_monotonic')}
        timings['decode_started_monotonic'] = time.monotonic()
        try:
            if not reading['available']:
                return {**reading, **timings, 'decode_finished_monotonic': time.monotonic(),
                        'finished_monotonic': time.monotonic()}
            window = reading['window']
            width, height = reading['width'], reading['height']
            source, source_geometry = reading['source_drawable'], reading['source_geometry']
            client_geometry, masks = reading['client_geometry'], reading['source_visual_masks']
            rows = np.frombuffer(reading['raw'], dtype=np.uint8).reshape(height, reading['bytes_per_line'])
            pixels = rows[:, :width * 4].copy().view('<u4' if reading['byte_order'] == 0 else '>u4').reshape(height, width)
            channels = []
            for mask in (*masks, reading['alpha_mask']):
                shift = (mask & -mask).bit_length() - 1
                maximum = mask >> shift
                channels.append((((pixels & mask) >> shift).astype(np.uint32) * 255 // maximum).astype(np.uint8))
            full_rgba = np.stack(channels, axis=2)
            if client_geometry is None or source_geometry is None:
                return {**timings, 'available': False, 'reason': 'Client/frame geometry changed during alpha read'}
            left, top = client_geometry[0] - source_geometry[0], client_geometry[1] - source_geometry[1]
            right, bottom = left + client_geometry[2], top + client_geometry[3]
            if left < 0 or top < 0 or right > width or bottom > height:
                return {**timings, 'available': False, 'reason': 'Client rectangle outside the actual frame pixmap',
                        'client_geometry': client_geometry, 'source_geometry': source_geometry}
            rgba = full_rgba[top:bottom, left:right]
            path = None
            full_path = None
            if ALPHA_OUTPUT is not None:
                directory = ALPHA_OUTPUT / 'wrong-order-alpha'
                file = directory / f'{window}-{time.monotonic_ns()}.png'
                full_file = file.with_name(file.stem + '-full.png')
                pending = self.__dict__.setdefault('pending_alpha_images', [])
                if sum(p.nbytes for _, p in pending) + full_rgba.nbytes + rgba.nbytes > 128 * 1024 * 1024:
                    return {**timings, 'available': False, 'reason': 'Bounded passive evidence buffer exhausted'}
                pending.extend([(file, rgba), (full_file, full_rgba)])
                path = str(file.relative_to(ALPHA_OUTPUT))
                full_path = str(full_file.relative_to(ALPHA_OUTPUT))
            result = {**timings, 'available': True, 'window': window, 'depth': reading['depth'],
                    'source_drawable': source, 'source_kind': 'client' if source == window else 'wm-frame-cropped-to-client',
                    'client_geometry': client_geometry, 'source_geometry': source_geometry,
                    'source_visual_masks': masks, 'size': [rgba.shape[1], rgba.shape[0]],
                    'maximum_alpha': int(rgba[:, :, 3].max()),
                    'nonzero_alpha_pixels': int(np.count_nonzero(rgba[:, :, 3])),
                    'full_surface_size': [full_rgba.shape[1], full_rgba.shape[0]],
                    'full_surface_max_rgba': full_rgba.max(axis=(0, 1)).tolist(),
                    'full_surface_nonzero_values': int(np.count_nonzero(full_rgba)),
                    'full_surface_pixels_sha256': hashlib.sha256(full_rgba.tobytes()).hexdigest(),
                    'full_surface_rgba_path': full_path,
                    'raw_premultiplied_rgba_path': path}
            result['decode_finished_monotonic'] = time.monotonic()
            result['finished_monotonic'] = result['decode_finished_monotonic']
            return result
        except Exception as error:
            return {**timings, 'available': False, 'reason': str(error),
                    'decode_finished_monotonic': time.monotonic(), 'finished_monotonic': time.monotonic()}

    def alpha_probe(self, window):
        """Standalone real-buffer read; preparation classification uses the bracket below."""
        return self._decode_alpha(self._read_alpha(window))

    def _atomic_probe_owner(self):
        # All /proc, lock-file and socket inspection happens BEFORE the grab.
        # The scaffold owns a direct-child Xvfb; verify the actual connected
        # Unix socket as well, rather than trusting an environment marker.
        display = self.display_name
        number = display.removeprefix(':').removesuffix('.0')
        if display not in (':' + number, ':' + number + '.0') or not number.isdecimal() or int(number) == 0:
            raise RuntimeError('Refusing atomic evidence outside a local nonzero private display')
        fd = self.lib.XConnectionNumber(self.display)
        with socket.fromfd(fd, socket.AF_UNIX, socket.SOCK_STREAM) as connection:
            if (connection.getsockopt(socket.SOL_SOCKET, socket.SO_DOMAIN) != socket.AF_UNIX
                    or connection.getsockopt(socket.SOL_SOCKET, socket.SO_TYPE) != socket.SOCK_STREAM):
                raise RuntimeError('Atomic evidence requires the actual connected Unix stream socket')
            peer_pid, peer_uid, _ = struct.unpack('3i', connection.getsockopt(
                socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize('3i')))
        if peer_pid <= 0:
            raise RuntimeError('X socket did not supply an actual server PID')
        process = Path('/proc') / str(peer_pid)
        status = dict(line.split(':', 1) for line in (process / 'status').read_text().splitlines())
        executable = str((process / 'exe').resolve(strict=True))
        command = [part.decode() for part in (process / 'cmdline').read_bytes().split(b'\0') if part]
        try:
            lock_pid = int(Path('/tmp/.X' + number + '-lock').read_text().strip())
        except FileNotFoundError:
            lock_pid = None
        return validate_atomic_probe_owner(display, lock_pid, peer_pid, peer_uid,
            int(status['PPid']), executable, command, os.getpid(), os.getuid())

    def preparation_probe(self, dock, overlay, *, atomic=False):
        bracket = {}
        grab = {'used': False}
        if atomic:
            try:
                grab['owner'] = self._atomic_probe_owner()
            except Exception as error:
                return {'before': {}, 'after': {}, 'server_grab': {**grab, 'error': str(error)},
                        'pixels': {'available': False, 'reason': 'Private server guard failed: ' + str(error)}}

        def after_read():
            bracket['after'], bracket['after_span'] = self.preparation_snapshot(dock, overlay)

        capture_lock_acquired = False
        try:
            if atomic:
                grab['capture_lock_wait_started_monotonic'] = time.monotonic()
                fixture.SCREEN_CAPTURE_LOCK.acquire()
                capture_lock_acquired = True
                grab['capture_lock_acquired_monotonic'] = time.monotonic()
                grab['request_started_monotonic'] = time.monotonic()
                # Set before calling so even a Python/ctypes exception attempts
                # release. All callbacks below use this SAME Xlib connection.
                grab['used'] = True
                self.lib.XGrabServer(self.display)
                self.lib.XSync(self.display, False)
                grab['acquired_monotonic'] = time.monotonic()
            bracket['before'], bracket['before_span'] = self.preparation_snapshot(dock, overlay)
            reading = self._read_alpha(overlay, after_read)
        finally:
            try:
                if grab['used']:
                    grab['release_started_monotonic'] = time.monotonic()
                    try:
                        self.lib.XUngrabServer(self.display)
                    finally:
                        self.lib.XSync(self.display, False)
                    grab['released_monotonic'] = time.monotonic()
            finally:
                if capture_lock_acquired:
                    fixture.SCREEN_CAPTURE_LOCK.release()
                    grab['capture_lock_released_monotonic'] = time.monotonic()
        bracket['server_grab'] = grab
        # NumPy, full-surface statistics, SHA and deferred PNG buffering happen
        # only AFTER ungrab+sync. No waits, cross-connection calls or rendering
        # are allowed in the native bracket above.
        bracket['pixels'] = self._decode_alpha(reading)
        return bracket

    def ancestor(self, window):
        for _ in range(16):
            root, parent, count = C.c_ulong(), C.c_ulong(), C.c_uint()
            data = C.POINTER(C.c_ulong)()
            ok = self.lib.XQueryTree(self.display, int(window), C.byref(root),
                                    C.byref(parent), C.byref(data), C.byref(count))
            if data:
                self.lib.XFree(data)
            if not ok:
                return None
            if parent.value == self.root:
                return int(window)
            if not parent.value:
                return None
            window = parent.value
        return None

    def stacking(self, first, second):
        a, b = self.ancestor(first), self.ancestor(second)
        before = [self.attributes(first), self.attributes(second)]
        order = self.children(self.root)  # XQueryTree is bottom-to-top.
        after = [self.attributes(first), self.attributes(second)]
        after_ancestors = [self.ancestor(first), self.ancestor(second)]
        return {'root_tree': order, 'first_ancestor': a, 'second_ancestor': b,
                'mapped_before': [bool(value and value['map_state'] == 2) for value in before],
                'mapped_after': [bool(value and value['map_state'] == 2) for value in after],
                'stable_ancestors': [a, b] == after_ancestors,
                'first_above_second': a in order and b in order and order.index(a) > order.index(b)}

    def state(self, window):
        state = super().state(window)
        state['net_wm_state_atoms'] = self.property(window, '_NET_WM_STATE') or []
        pid = state['pid']
        names = self.named_windows(pid[0]) if pid else {}
        dock = next((wid for wid, title in names.items() if title == 'WacOS Dock'), None)
        overlay = next((wid for wid, title in names.items() if title == 'WacOS Genie'), None)
        track = self.__dict__.setdefault('preparation_track', {'content_seen': False})
        mapping_attributes = self.attributes(overlay) if overlay else None
        first_mapping = observe_genie_mapping(track, overlay, mapping_attributes)
        mapping_source = 'attributes'
        state['genie_mapping_observations'] = [{'source': mapping_source, 'window': overlay,
            'map_state': (mapping_attributes or {}).get('map_state'), 'first_mapping': first_mapping}]
        state['genie_preparation_track'] = dict(track)
        state['dock'] = dock
        state['dock_attributes'] = self.attributes(dock) if dock else None
        if dock:
            state['dock_geometry'] = self.root_geometry(dock)
            state['dock_protocol'] = self.protocol(dock)
        if overlay:
            state['overlay_protocol'] = self.protocol(overlay)
        if dock and overlay:
            state['dock_over_genie'] = self.stacking(dock, overlay)
            order = state['dock_over_genie']
            stable = stable_mapped_order(order)
            later_mapping = observe_genie_stable_order(track, overlay, order)
            if later_mapping is not None:
                first_mapping = later_mapping
                mapping_source = 'dock_over_genie.mapped_before_after'
                state['genie_mapping_observations'].append({'source': mapping_source,
                    'window': overlay, 'map_state': 2, 'first_mapping': first_mapping,
                    'overlay_ancestor': order['second_ancestor']})
            bad = not order['first_above_second'] or '_NET_WM_STATE_ABOVE' not in state['overlay_protocol']['state_names']
            if stable and (not track['content_seen'] or bad):
                # Only a strict native wrong-order/missing-ABOVE diagnostic
                # freezes the private server. Ordinary sampling stays passive.
                probe = self.preparation_probe(dock, overlay, atomic=bad)
                before, pixels = probe['before'], probe['pixels']
                initial_changed = bool(bad and before.get('available') and (
                    before.get('dock_above') != order['first_above_second']
                    or before.get('overlay_above') != ('_NET_WM_STATE_ABOVE' in state['overlay_protocol']['state_names'])
                    or before.get('dock_ancestor') != order['first_ancestor']
                    or before.get('overlay_ancestor') != order['second_ancestor']))
                probe.update(earlier_observation_changed=initial_changed,
                             first_mapping=first_mapping, first_mapping_source=mapping_source,
                             content_seen_before=track['content_seen'])
                classification = classify_preparation(probe, first_mapping, track['content_seen'])
                state['genie_preparation_probe'] = probe
                state['genie_visibility_classification'] = classification
                if bad:
                    state['wrong_order_overlay_alpha'] = pixels
                # Even an unstable bracket showing nonzero pixels permanently
                # ends the preparation exemption. Never clear this on zero.
                if pixels.get('full_surface_nonzero_values', 0) > 0:
                    track['content_seen'] = True
            elif stable and track['content_seen']:
                state['genie_visibility_classification'] = {
                    'classification': 'content_bad' if bad else 'content_good',
                    'proves_content': False, 'reason': 'Content previously observed; no exemption'}
            else:
                state['genie_visibility_classification'] = {
                    'classification': 'unknown', 'proves_content': False,
                    'reason': 'Unmapped or changing native map/ancestor boundary'}
        state['genie_preparation_track'] = dict(track)
        return state


def image_difference(first, second, rect):
    a = np.asarray(first.convert('RGB').crop(rect), dtype=np.int16)
    b = np.asarray(second.convert('RGB').crop(rect), dtype=np.int16)
    delta = np.abs(a - b)
    return {'rect': list(rect), 'max_rgb': delta.max(axis=(0, 1)).tolist(),
            'maximum': int(delta.max()), 'mean': float(delta.mean()),
            'pixels_over_1': int(np.count_nonzero(delta.max(axis=2) > 1)),
            'pixels_over_8': int(np.count_nonzero(delta.max(axis=2) > 8))}


def inside(rectangles, point):
    return any(x <= point[0] < x + w and y <= point[1] < y + h for x, y, w, h in rectangles)


class Desktop:
    def __init__(self, directory, output, env, observation, event, wait, log, result):
        self.directory, self.output, self.env = directory, output, env
        self.x, self.event, self.wait, self.log, self.result = observation, event, wait, log, result
        self.app = self.canary = None
        self.root = self.dock = self.canary_id = None
        self.canary_log = output / 'canary-events.jsonl'
        self.capture_dir = None

    def xdo(self, *values):
        return subprocess.check_output(['xdotool', *map(str, values)], env=self.env,
                                       text=True, stderr=subprocess.DEVNULL, timeout=6).strip()

    def mapped(self):
        return {wid: title for wid, title in self.x.named_windows(self.app.pid).items()
                if (self.x.attributes(wid) or {}).get('map_state') == 2}

    def screen(self, name):
        picture = fixture.capture_screen(xdisplay=self.env['DISPLAY']).convert('RGB')
        picture.save(self.output / (name + '.png'))
        self.event('passive_screen', file=name + '.png')
        return picture

    def configure(self, position='bottom', hide=False, magnify=False):
        state = {'dark': False, 'magnify': magnify, 'reduce_motion': False,
                 'pins': ['wacos-finder.desktop', 'wacos-settings.desktop'],
                 'preferences': {'appearance_source': 'light', 'genio': '1',
                                 'dock_minimizar_no_icone': '0', 'dock_rotulos': '0',
                                 'dock_launchpad': '0', 'dock_downloads': '0', 'tamanho': '48',
                                 'ampliacao': '1' if magnify else '0', 'ampliacao_tamanho': '128',
                                 'dock_posicao': {'bottom': 'baixo', 'left': 'esquerda', 'right': 'direita'}[position],
                                 'ocultar': '1' if hide else '0', 'dock_barra_oculto': '1'}}
        path = Path(self.env['XDG_CONFIG_HOME']) / 'wacos-linux-preview/state.json'
        save_json(path, state)
        save_json(self.output / f'state-{position}-hide{int(hide)}-magnify{int(magnify)}.json', state)

    def launch(self, path, label, native_dock=True):
        fixture.stop(self.app)
        binary = self.directory / ('preview-' + label)
        shutil.copy2(path, binary)
        digest = hashlib.sha256(binary.read_bytes()).hexdigest()
        self.result.setdefault('binaries', {})[label] = {'source': str(path), 'sha256': digest}
        if native_dock:
            self.result['binary_sha256'] = digest
        self.capture_dir = self.output / ('captures-' + label)
        self.capture_dir.mkdir()
        self.app = subprocess.Popen([str(binary), '--capture-dir', str(self.capture_dir),
                                     '--quit-after-ms', '150000'], env=self.env,
                                    stdout=self.log, stderr=self.log)
        self.event('launch', label=label, pid=self.app.pid, sha256=digest)
        names = {}
        def ready():
            nonlocal names
            observed = self.mapped()
            if 'WacOS Linux' in observed.values() and (not native_dock or 'WacOS Dock' in observed.values()):
                names = observed
                return True
            return False
        self.wait(ready, label + ': expected native windows did not map', 20)
        self.root = next(wid for wid, title in names.items() if title == 'WacOS Linux')
        self.dock = next((wid for wid, title in names.items() if title == 'WacOS Dock'), None)
        self.xdo('windowsize', self.root, 1280, 800)
        self.xdo('windowmove', self.root, 0, 0)
        self.xdo('windowactivate', '--sync', self.root)
        self.xdo('mousemove', 1100, 400)
        self.wait(lambda: self.x.root_geometry(self.root) == [0, 0, 1280, 800],
                  'Root canvas did not acquire the requested physical geometry')
        if native_dock:
            self.wait(lambda: self.x.root_geometry(self.dock) == self.x.root_geometry(self.root),
                      'Dock native canvas does not match actual root geometry')
        time.sleep(.6)
        self.root_capture(label)
        time.sleep(.25)
        self.result.setdefault('windows', {})[label] = {
            'root': self.root, 'dock': self.dock, 'names': self.mapped(),
            'root_geometry': self.x.root_geometry(self.root),
            'dock_geometry': self.x.root_geometry(self.dock) if self.dock else None}
        return self.screen(label + '-desktop')

    def root_capture(self, label):
        before = set(self.capture_dir.glob('capture-*.png'))
        self.xdo('windowactivate', '--sync', self.root)
        self.xdo('key', '--clearmodifiers', 'F12')
        def complete():
            new = set(self.capture_dir.glob('capture-*.png')) - before
            if not new:
                return False
            try:
                with Image.open(max(new)) as image:
                    image.verify()
                return True
            except (OSError, SyntaxError):
                return False
        self.wait(complete, 'Root F12 render not ready: ' + label, 15)
        self.event('root_render_ready', label=label)
        return Image.open(max(set(self.capture_dir.glob('capture-*.png')) - before)).convert('RGB')

    def start_canary(self):
        path = self.directory / 'dock-canary.py'
        path.write_text('import json,sys,time,tkinter as t\n'
                        'w=t.Tk(); w.title("Owned Dock canary"); w.geometry("1280x800+0+0")\n'
                        'w.configure(bg="#164c58")\n'
                        'def event(e):\n'
                        ' with open(sys.argv[1],"a") as f: f.write(json.dumps({"time":time.monotonic(),"kind":e.type.name,"x":getattr(e,"x_root",None),"y":getattr(e,"y_root",None),"key":getattr(e,"keysym",None)})+"\\n")\n'
                        'w.bind("<ButtonPress>",event); w.bind("<KeyPress>",event); w.mainloop()\n')
        self.canary = subprocess.Popen([sys.executable, str(path), str(self.canary_log)], env=self.env,
                                       stdout=self.log, stderr=self.log)
        def find():
            return [wid for wid in self.x.property(self.x.root, '_NET_CLIENT_LIST') or []
                    if self.x.property(wid, '_NET_WM_NAME') == 'Owned Dock canary']
        self.wait(lambda: bool(find()), 'Managed owned click canary did not map')
        self.canary_id = find()[0]
        subprocess.run(['xprop', '-id', str(self.canary_id), '-f', '_MOTIF_WM_HINTS', '32c',
                        '-set', '_MOTIF_WM_HINTS', '2, 0, 0, 0, 0'], env=self.env,
                       check=True, stdout=subprocess.DEVNULL, timeout=5)
        self.xdo('windowsize', self.canary_id, 1280, 800)
        self.xdo('windowmove', self.canary_id, 0, 0)
        self.raise_canary()
        self.wait(lambda: self.x.root_geometry(self.canary_id) == [0, 0, 1280, 800],
                  'Managed canary geometry does not cover root')
        self.result['canary'] = {'xid': self.canary_id, 'pid': self.canary.pid,
                                 'geometry': self.x.root_geometry(self.canary_id),
                                 'attributes': self.x.attributes(self.canary_id)}
        assert not self.x.attributes(self.canary_id)['override_redirect'], 'Canary must be a managed application'

    def raise_canary(self):
        self.xdo('windowraise', self.canary_id)
        self.xdo('windowactivate', '--sync', self.canary_id)
        self.wait(lambda: self.x.property(self.x.root, '_NET_ACTIVE_WINDOW') == [self.canary_id],
                  'Canary did not gain real native focus')
        time.sleep(.15)

    def clicks(self):
        return [json.loads(line) for line in self.canary_log.read_text().splitlines()] if self.canary_log.exists() else []

    def click(self, x, y, button=1):
        self.event('real_pointer_click', point=[x, y], button=button)
        self.xdo('mousemove', x, y)
        time.sleep(.08)
        self.xdo('click', button)

    def shape(self):
        return self.x.input_rectangles(self.dock)

    def nonfocus_hint(self):
        hints = self.x.property(self.dock, 'WM_HINTS') or []
        return len(hints) >= 2 and hints[0] & 1 and hints[1] == 0

    def close(self):
        fixture.stop(self.app)
        fixture.stop(self.canary)
        self.result['native_processes_reaped'] = all(p is None or p.poll() is not None for p in (self.app, self.canary))


def basic(args, desktop):
    d, result = desktop, desktop.result
    d.configure()
    baseline = d.launch(args.baseline, 'baseline-a6', native_dock=False)
    fixture.stop(d.app)
    d.configure()  # Reset only after the baseline has finished saving state.
    actual = d.launch(args.binary, 'candidate')
    region = (0, 680, 1280, 800)
    comparison = image_difference(actual, baseline, region)
    result['static_baseline_comparison'] = comparison
    save_json(d.output / 'static-baseline-comparison.json', comparison)
    assert comparison['maximum'] <= 1, 'Native Dock changed the old composited Dock raster: ' + str(comparison)
    result['checks']['static_composited_pixels_match_a6_within_one_code'] = True
    root_image = Image.open(max(d.capture_dir.glob('capture-*.png'))).convert('RGB')
    root_delta = image_difference(actual, root_image, region)
    result['root_without_dock'] = root_delta
    assert root_delta['pixels_over_8'] > 1500, 'Root still contains Dock, or the separate Dock is not rendered'
    result['checks']['dock_drawn_once_in_separate_alpha_surface'] = True
    attributes = d.x.attributes(d.dock)
    hints = d.x.property(d.dock, 'WM_HINTS') or []
    shape = d.shape()
    result['initial_dock'] = {'attributes': attributes, 'wm_hints': hints, 'shape': shape}
    assert attributes['depth'] == 32, 'Dock lacks a real alpha visual'
    assert len(hints) >= 2 and hints[0] & 1 and hints[1] == 0, 'Normal Dock advertises keyboard input'
    assert shape and not inside(shape, (100, 100)) and inside(shape, (628, 764)), shape
    result['checks']['alpha_visual_nonfocus_hint_and_bounded_input_shape'] = True
    d.start_canary()
    over = d.screen('dock-over-managed-app')
    stacking = d.x.stacking(d.dock, d.canary_id)
    result['over_canary_stacking'] = stacking
    assert stacking['first_above_second'], stacking
    # Core Settings artwork is opaque. The plate itself may legitimately show
    # a different backdrop; do not compare it with a wallpaper reference here.
    icon_delta = image_difference(over, actual, (616, 752, 640, 776))
    result['over_canary_icon_comparison'] = icon_delta
    assert icon_delta['maximum'] <= 1, 'The owned foreground application covers the Dock icon: ' + str(icon_delta)
    assert np.max(np.abs(np.asarray(over)[100, 100].astype(int) - [22, 76, 88])) <= 1
    result['checks']['dock_above_covering_managed_app_in_stack_and_pixels'] = True
    count = len(d.clicks())
    d.click(100, 100)
    d.wait(lambda: len(d.clicks()) == count + 1, 'Transparent Dock blank did not pass real click to canary')
    assert d.clicks()[-1]['x'] == 100 and d.clicks()[-1]['y'] == 100
    result['checks']['transparent_blank_real_click_reaches_underlying_app'] = True
    count = len(d.clicks())
    d.click(666, 776)  # Source separator gap, inside the visible plate.
    time.sleep(.2)
    assert len(d.clicks()) == count, 'Dock plate let the covering app receive its click'
    result['checks']['plate_click_is_not_delivered_to_underlying_app'] = True
    d.click(628, 764)
    d.wait(lambda: any('系统设置' in title for title in d.mapped().values()),
           'Actual Settings Dock click did not open the native Settings window')
    settings = next(wid for wid, title in d.mapped().items() if '系统设置' in title)
    assert len(d.clicks()) == count, 'Item click also reached the underlying app'
    d.wait(lambda: d.x.property(d.x.root, '_NET_ACTIVE_WINDOW') == [settings],
           'Dock application click did not focus the application')
    d.screen('settings-opened-by-real-dock-click')
    result['checks']['item_click_opens_and_focuses_application_without_click_through'] = True
    d.xdo('key', '--clearmodifiers', 'ctrl+w')
    d.wait(lambda: not any('系统设置' in title for title in d.mapped().values()), 'Settings did not close')
    d.raise_canary()
    for close_with in ('escape', 'outside'):
        count = len(d.clicks())
        previous_focus = d.x.input_focus()
        d.click(628, 764, 3)
        d.wait(lambda: inside(d.shape(), (100, 100)), 'Open context menu did not cover outside-cancel region')
        d.wait(lambda: d.x.input_focus()['window'] == d.dock,
               'Dock menu did not acquire temporary native keyboard focus')
        result.setdefault('menu_focus', {})[close_with] = {
            'previous': previous_focus, 'menu': d.x.input_focus(),
            'wm_active_during_menu': d.x.property(d.x.root, '_NET_ACTIVE_WINDOW')}
        d.screen('menu-open-' + close_with)
        if close_with == 'escape':
            d.xdo('key', '--clearmodifiers', 'Escape')
        else:
            d.click(100, 100)
        d.wait(lambda: not inside(d.shape(), (100, 100)), 'Closed menu retained a full-canvas input region')
        d.wait(lambda: d.x.input_focus()['window'] == previous_focus['window'],
               'Closed Dock menu did not restore previous native application focus')
        d.wait(d.nonfocus_hint, 'Closed Dock menu did not restore its normal nonfocus hint')
        assert len(d.clicks()) == count, 'Menu dismissal leaked key/click to the previous app'
    result['checks']['menu_temporarily_focuses_then_escape_or_outside_consumes_and_restores'] = True
    d.click(100, 100)
    d.wait(lambda: len(d.clicks()) == count + 1, 'Outside cancellation did not release the input region')
    result['checks']['closed_menu_releases_click_through_region'] = True


def edge_pixels(picture, position, geometry=(0, 0, 1280, 800)):
    """Visible pixels against the independently owned solid canary, no app code."""
    x, y, width, height = geometry
    if position == 'bottom':
        rect = (x, y + height - 190, x + width, y + height)
    elif position == 'left':
        rect = (x, y, x + 190, y + height)
    else:
        rect = (x + width - 190, y, x + width, y + height)
    image = np.asarray(picture.convert('RGB').crop(rect), dtype=np.int16)
    mask = np.max(np.abs(image - np.array([22, 76, 88])), axis=2) > 8
    ys, xs = np.nonzero(mask)
    return {'pixels': int(mask.sum()), 'region': rect,
            'bounds': [int(xs.min() + rect[0]), int(ys.min() + rect[1]),
                       int(xs.max() + rect[0] + 1), int(ys.max() + rect[1] + 1)] if len(xs) else None,
            'thickness': int(ys.max() - ys.min() + 1) if position == 'bottom' and len(xs)
                         else int(xs.max() - xs.min() + 1) if len(xs) else 0}


def menu_action(args, desktop):
    """A menu action must not restore old focus over the app it just opened."""
    d, result = desktop, desktop.result
    d.configure()
    d.launch(args.binary, 'menu-action')
    d.start_canary()
    count = len(d.clicks())
    d.click(628, 764, 3)
    d.wait(lambda: inside(d.shape(), (100, 100)), 'Context menu did not open its outside-dismiss region')
    d.wait(lambda: d.x.input_focus()['window'] == d.dock, 'Context menu did not obtain actual keyboard focus')
    # Actual first-candidate screenshot locates the two-row popup at x628/y711.
    # Require its visible light top row before clicking; a missing popup cannot
    # be mistaken for an item activation by reusing a blind coordinate.
    def popup_painted():
        color = fixture.capture_screen(xdisplay=d.env['DISPLAY']).convert('RGB').getpixel((680, 718))
        return min(color) > 180 and max(color) - min(color) < 35
    d.wait(popup_painted, 'The actual Dock context menu top row has not painted')
    d.screen('menu-action-open')
    d.click(666, 727)  # Actual visible "打开新窗口" row; no keyboard shortcut.
    d.wait(lambda: any('系统设置' in title for title in d.mapped().values()),
           'Context menu action did not open native Settings')
    settings = next(wid for wid, title in d.mapped().items() if '系统设置' in title)
    d.wait(lambda: d.x.property(d.x.root, '_NET_ACTIVE_WINDOW') == [settings]
           and d.x.input_focus()['window'] == settings, 'Menu action did not focus the resulting Settings window')
    samples = []
    started = time.monotonic()
    while time.monotonic() - started < 1.0:
        samples.append({'seconds': time.monotonic() - started,
                        'wm_active': d.x.property(d.x.root, '_NET_ACTIVE_WINDOW'),
                        'input_focus': d.x.input_focus()})
        time.sleep(.02)
    save_json(d.output / 'menu-action-focus-timeline.json', samples)
    assert all(sample['wm_active'] == [settings] and sample['input_focus']['window'] == settings for sample in samples), \
        'Closing the action menu restored stale focus over its newly opened application'
    assert len(d.clicks()) == count, 'Context action click leaked to the previous app'
    d.wait(lambda: not inside(d.shape(), (100, 100)), 'Context action left the outside-dismiss input region active')
    d.wait(d.nonfocus_hint, 'Context action left the Dock accepting keyboard focus')
    d.screen('menu-action-settings-focused')
    result['checks']['real_menu_action_opens_application_without_click_through'] = True
    result['checks']['menu_action_does_not_restore_old_focus_over_new_application'] = True
    result['checks']['menu_action_releases_outside_dismiss_region'] = True


def protocol_probe(args, desktop):
    """Short diagnostic: actual native layering protocol, not full acceptance."""
    d, result = desktop, desktop.result
    result['diagnostic_only'] = True
    d.configure()
    d.launch(args.binary, 'protocol-probe')
    observations = []
    def snapshot(label, overlay=None):
        windows = {'root': d.root, 'dock': d.dock}
        if overlay:
            windows['genie'] = overlay
        record = {'label': label, 'monotonic': time.monotonic(), 'windows': {}}
        for role, window in windows.items():
            output = subprocess.check_output(['xprop', '-id', str(window), '_NET_WM_WINDOW_TYPE',
                '_NET_WM_STATE', 'WM_TRANSIENT_FOR', 'WM_HINTS'], env=d.env, text=True,
                stderr=subprocess.STDOUT, timeout=5)
            (d.output / f'{label}-{role}-xprop.txt').write_text(output)
            record['windows'][role] = {'xid': window, 'attributes': d.x.attributes(window),
                                       'geometry': d.x.root_geometry(window), 'protocol': d.x.protocol(window),
                                       'xprop': output}
        if overlay:
            record['dock_over_genie'] = d.x.stacking(d.dock, overlay)
            record['genie_alpha'] = d.x.alpha_probe(overlay)
        observations.append(record)
        save_json(d.output / 'native-protocol-probe.json', observations)
        d.screen(label)
    snapshot('before-genie')
    d.click(628, 764)
    d.wait(lambda: any('系统设置' in title for title in d.mapped().values()), 'Settings did not open for protocol probe')
    settings = next(wid for wid, title in d.mapped().items() if '系统设置' in title)
    d.xdo('windowactivate', '--sync', settings)
    d.xdo('key', '--clearmodifiers', 'F12')
    d.wait(lambda: bool(list(d.capture_dir.glob('settings-*.png'))), 'Settings renderer not ready for protocol probe')
    time.sleep(.2)
    d.xdo('mousemove', '--window', settings, 46, 25)
    d.xdo('click', 1)
    d.wait(lambda: 'WacOS Genie' in d.mapped().values(), 'Genie did not map during protocol probe', 8)
    overlay = next(wid for wid, title in d.mapped().items() if title == 'WacOS Genie')
    for number in range(3):
        snapshot('genie-prepare-' + str(number), overlay)
        time.sleep(.15)
    result['checks']['diagnostic_captured_actual_type_state_transient_hints_and_alpha'] = True
    result['native_protocol_probe'] = observations


def root_lifecycle(args, desktop):
    """Hide/reveal the real root without destroying its native Dock viewport."""
    d, result = desktop, desktop.result
    d.configure()
    initial = d.launch(args.binary, 'root-lifecycle')
    original_dock = d.dock
    original_geometry = d.x.root_geometry(d.root)
    d.start_canary()
    records = []
    result['root_lifecycle'] = records
    def record(label):
        records.append({'label': label, 'monotonic': time.monotonic(),
                        'root_state': d.x.state(d.root), 'dock_attributes': d.x.attributes(original_dock),
                        'dock_geometry': d.x.root_geometry(original_dock),
                        'dock_input': d.x.input_rectangles(original_dock),
                        'native_focus': d.x.input_focus(), 'dock_protocol': d.x.protocol(original_dock)})
        save_json(d.output / 'root-lifecycle-observations.json', records)
    for menu in (False, True):
        label = 'menu-open' if menu else 'normal'
        d.raise_canary()
        if menu:
            # This is the important stale-focus case: the menu's previous
            # owner is the exact Root the user then explicitly minimizes.
            d.xdo('windowactivate', '--sync', d.root)
            d.wait(lambda: d.x.input_focus()['window'] == d.root, 'Root did not obtain pre-menu input focus')
        previous_focus = d.x.input_focus()
        if menu:
            d.click(628, 764, 3)
            d.wait(lambda: inside(d.shape(), (100, 100)) and d.x.input_focus()['window'] == d.dock,
                   'Lifecycle menu did not acquire its input/focus lease')
            d.screen('root-before-minimize-menu-open')
        record(label + '-before-minimize')
        d.event('minimize_owned_root', root=d.root, dock=original_dock, with_menu=menu,
                focus_before_menu=previous_focus)
        d.xdo('windowminimize', d.root)
        d.wait(lambda: d.x.state(d.root)['wm_state'] == 3, 'Actual root did not enter native IconicState')
        def dock_hidden_but_alive():
            attributes = d.x.attributes(original_dock)
            return attributes is not None and attributes['map_state'] != 2
        d.wait(dock_hidden_but_alive, 'Root minimize did not retain the same unmapped Dock XID')
        d.wait(lambda: d.x.input_focus()['window'] not in (d.root, original_dock),
               'Hidden root/Dock retained input focus')
        # Explicit minimize is stronger than a menu's previous-focus lease:
        # restoring a previous Root focus would immediately undo minimization.
        # Leave the WM free to choose another application (or PointerRoot),
        # require Root to stay Iconic, then prove input by a real canary click.
        settled = []
        started = time.monotonic()
        while time.monotonic() - started < .5:
            settled.append({'seconds': time.monotonic() - started,
                            'root_wm_state': d.x.state(d.root)['wm_state'],
                            'dock_attributes': d.x.attributes(original_dock),
                            'input_focus': d.x.input_focus()})
            time.sleep(.02)
        save_json(d.output / ('root-iconic-stability-' + label + '.json'), settled)
        assert all(sample['root_wm_state'] == 3 and sample['dock_attributes'] is not None
                   and sample['dock_attributes']['map_state'] != 2
                   and sample['input_focus']['window'] not in (d.root, original_dock)
                   for sample in settled), 'Menu focus cleanup undid the explicit root minimize intent'
        record(label + '-root-iconic-dock-hidden')
        hidden = d.screen('root-iconic-' + label)
        delta = np.max(np.abs(np.asarray(hidden, dtype=np.int16) - [22, 76, 88]))
        assert delta <= 1, 'Hidden Dock/root left visible pixels over the owned covering app'
        before_click = len(d.clicks())
        d.click(100, 100)
        d.wait(lambda: len(d.clicks()) == before_click + 1, 'Hidden Dock retained an effective input region')
        d.event('restore_owned_root', root=d.root, original_dock=original_dock, with_menu=menu)
        d.xdo('windowactivate', '--sync', d.root)
        d.wait(lambda: d.x.state(d.root)['wm_state'] == 1, 'Actual root did not return to NormalState')
        d.wait(lambda: (d.x.attributes(original_dock) or {}).get('map_state') == 2,
               'Root restore did not remap the original Dock XID')
        d.wait(lambda: d.x.root_geometry(d.root) == original_geometry
               and d.x.root_geometry(original_dock) == original_geometry,
               'Root/Dock geometry did not restore together')
        dock_ids = [wid for wid, title in d.mapped().items() if title == 'WacOS Dock']
        assert dock_ids == [original_dock], 'Restoration replaced or duplicated the Dock native window: ' + str(dock_ids)
        d.wait(lambda: not inside(d.shape(), (100, 100)) and inside(d.shape(), (628, 764))
               and d.nonfocus_hint(), 'Restored Dock did not recover the normal bounded input/focus policy')
        d.raise_canary()
        restored = d.screen('root-restored-' + label)
        core = image_difference(restored, initial, (616, 752, 640, 776))
        assert core['maximum'] <= 1, 'Restored Dock art is missing or covered: ' + str(core)
        record(label + '-restored-same-dock')
        before_click = len(d.clicks())
        d.click(628, 764)
        d.wait(lambda: any('系统设置' in title for title in d.mapped().values()),
               'Restored original Dock no longer delivers its actual Settings item action')
        settings = next(wid for wid, title in d.mapped().items() if '系统设置' in title)
        d.wait(lambda: d.x.input_focus()['window'] == settings, 'Restored Dock action did not focus its application')
        assert len(d.clicks()) == before_click, 'Restored Dock icon leaked its click through to canary'
        d.screen('restored-dock-action-' + label)
        d.xdo('key', '--clearmodifiers', 'ctrl+w')
        d.wait(lambda: not any('系统设置' in title for title in d.mapped().values()), 'Fixture Settings did not close')
        result['checks']['root_minimize_restore_same_dock_xid_and_input_' + label] = True
    result['checks']['root_minimize_closes_menu_without_stale_focus_or_fullscreen_shape'] = True


def geometry(args, desktop):
    d, result = desktop, desktop.result
    results = {}
    result['geometry'] = results
    # Click locations are the source's default 48 pt, three-item Tahoe layout
    # (slot51, separator23.232, padding6; side axis reserves30). Pixel bounds
    # below are observed from the managed canary, never generated by that math.
    centers = {'bottom': (628, 764), 'left': (36, 403), 'right': (1244, 403)}
    edges = {'bottom': (80, 799), 'left': (0, 80), 'right': (1279, 80)}
    for position in centers:
        fixture.stop(d.app)
        d.configure(position, magnify=True)
        d.launch(args.binary, 'magnify-' + position)
        if d.canary is None:
            d.start_canary()
        else:
            d.raise_canary()
        d.xdo('mousemove', 1100, 400)
        time.sleep(.4)
        small_picture = d.screen(position + '-small')
        initial = edge_pixels(small_picture, position)
        d.xdo('mousemove', *centers[position])
        time.sleep(.5)
        enlarged = edge_pixels(d.screen(position + '-magnified'), position)
        assert initial['pixels'] > 1500, (position, initial)
        assert enlarged['thickness'] >= initial['thickness'] + 35, (position, initial, enlarged)
        assert enlarged['pixels'] > initial['pixels'] * 1.5, (position, initial, enlarged)
        assert inside(d.shape(), centers[position]), (position, d.shape())
        results[position] = {'small': initial, 'magnified': enlarged, 'shape': d.shape()}
        result['checks'][position + '_real_hover_magnifies_visible_dock'] = True
        d.xdo('mousemove', 1100, 400)
        time.sleep(.4)
        if position == 'bottom':
            target = [110, 70, 1000, 680]
            # KWin can auto-maximize a borderless window initially equal to the
            # screen. A ConfigureRequest alone is then legitimately ignored.
            # First perform the user's unmaximize operation on this owned root.
            result['root_before_move'] = d.x.state(d.root)
            result['root_before_move']['maximized_fullscreen_state_names'] = [
                name for name in ('_NET_WM_STATE_MAXIMIZED_HORZ', '_NET_WM_STATE_MAXIMIZED_VERT', '_NET_WM_STATE_FULLSCREEN')
                if d.x.atom(name) in result['root_before_move']['net_wm_state_atoms']]
            for remove in ('maximized_vert,maximized_horz', 'fullscreen'):
                subprocess.run(['wmctrl', '-ir', str(d.root), '-b', 'remove,' + remove],
                               env=d.env, check=True, timeout=5)
            blocking = {d.x.atom(name) for name in ('_NET_WM_STATE_MAXIMIZED_HORZ',
                        '_NET_WM_STATE_MAXIMIZED_VERT', '_NET_WM_STATE_FULLSCREEN')}
            d.wait(lambda: not blocking.intersection(d.x.property(d.root, '_NET_WM_STATE') or []),
                   'Owned root did not exit maximized/fullscreen state')
            d.event('unmaximize_then_move_root', target=target,
                    before=result['root_before_move'], current=d.x.state(d.root))
            d.xdo('windowsize', d.root, *target[2:])
            d.xdo('windowmove', d.root, *target[:2])
            d.wait(lambda: d.x.root_geometry(d.root) == target and d.x.root_geometry(d.dock) == target,
                   'Native Dock did not follow the moved/resized root physical canvas')
            d.raise_canary()
            time.sleep(.4)
            moved = d.screen('root-moved-resized-dock')
            measure = edge_pixels(moved, 'bottom', target)
            assert measure['pixels'] > 1500 and measure['bounds'][3] <= 750, measure
            # The previous bottom edge must no longer paint or intercept.
            old = np.asarray(moved.crop((0, 760, 1280, 800)), dtype=np.int16)
            assert np.max(np.abs(old - [22, 76, 88])) <= 1, 'Old Dock pixels remained after root geometry changed'
            results[position]['moved_resized'] = {'geometry': target, 'pixels': measure, 'shape': d.shape()}
            result['checks']['native_dock_tracks_root_move_resize_and_clears_old_edge'] = True
        fixture.stop(d.app)
        d.configure(position, hide=True)
        d.launch(args.binary, 'autohide-' + position)
        d.raise_canary()
        d.xdo('mousemove', 1100, 400)
        time.sleep(.55)
        hidden_picture = d.screen(position + '-hidden')
        hidden = edge_pixels(hidden_picture, position)
        shape = d.shape()
        assert inside(shape, edges[position]), (position, 'Full source edge trigger missing', shape)
        d.xdo('mousemove', *edges[position])
        def revealed():
            image = fixture.capture_screen(xdisplay=d.env['DISPLAY']).convert('RGB')
            return image_difference(image, small_picture, initial['region'])['maximum'] <= 1
        d.wait(revealed, position + ': off-center edge entry did not reach the fully revealed Dock raster', 5)
        shown_picture = d.screen(position + '-revealed-offcenter-edge')
        shown = edge_pixels(shown_picture, position)
        assert shown['pixels'] > max(2500, hidden['pixels'] * 2), (position, hidden, shown)
        d.xdo('mousemove', 1100, 400)
        def hidden_again():
            image = fixture.capture_screen(xdisplay=d.env['DISPLAY']).convert('RGB')
            return image_difference(image, hidden_picture, hidden['region'])['maximum'] <= 1
        d.wait(hidden_again, position + ': Dock did not return to its original hidden raster after pointer exit', 5)
        final_picture = d.screen(position + '-hidden-again')
        final = edge_pixels(final_picture, position)
        results[position]['autohide'] = {'hidden': hidden, 'revealed': shown, 'final': final,
                                        'edge_point': edges[position], 'hidden_input_shape': shape,
                                        'revealed_reference': image_difference(shown_picture, small_picture, initial['region']),
                                        'hidden_reference': image_difference(final_picture, hidden_picture, hidden['region'])}
        result['checks'][position + '_whole_edge_reveals_then_pointer_exit_hides'] = True
        save_json(d.output / 'geometry-observations.json', results)


def icon_match(frame, template):
    """Locate a fixed opaque Settings-icon core without assuming animated x."""
    image = np.asarray(frame.convert('RGB'), dtype=float)[700:795]
    ref = np.asarray(template.convert('RGB'), dtype=float)
    h, w = ref.shape[:2]
    cost = np.zeros((image.shape[0] - h + 1, image.shape[1] - w + 1))
    for channel in range(3):
        actual, expected = image[:, :, channel], ref[:, :, channel]
        cost += signal.correlate(actual * actual, np.ones((h, w)), mode='valid', method='fft')
        cost -= 2 * signal.correlate(actual, expected, mode='valid', method='fft')
        cost += np.sum(expected * expected)
    row, col = np.unravel_index(np.argmin(cost), cost.shape)
    return {'rmse': float(np.sqrt(max(0, cost[row, col]) / (h * w * 3))),
            'rect': [int(col), int(row + 700), int(col + w), int(row + 700 + h)]}


def verify_genie_evidence(output, result):
    """Same native layering/pixel contract for ordinary and repeated cycles."""
    result['passed'] = False  # Additional assertions below must also complete.
    before = Image.open(output / 'before.png').convert('RGB')
    template = before.crop((612, 748, 644, 780))
    image_checks = {}
    stacking_checks = {}
    for phase in ('minimize', 'restore'):
        trace = json.loads((output / (phase + '-timeline.json')).read_text())
        verify_probe_images(trace, output)
        stacking_checks[phase] = summarize_native_stacking(trace)
        checks = []
        for frame in trace['frames']:
            preceding = [sample for sample in trace['samples'] if sample['seconds'] <= frame['seconds']]
            if preceding and preceding[-1]['overlay_visible']:
                measured = icon_match(Image.open(output / frame['path']), template)
                checks.append({'seconds': frame['seconds'], 'path': frame['path'], **measured})
        image_checks[phase] = checks
        save_json(output / 'dock-over-genie-pixels.json', image_checks)
    save_json(output / 'dock-over-genie-pixels.json', image_checks)
    save_json(output / 'dock-over-genie-stacking.json', stacking_checks)
    result['dock_stacking'] = stacking_checks
    result['preparation_contract'] = {
        'version': 1, 'derivation': 'Visible content must remain below Dock; preparation may be fully transparent and noninteractive',
        'exemption': 'First mapping only, actual entire RGBA zero, equal complete pre/post native brackets, empty input and no focus/activation',
        'unknown': 'Never counts as passed content or exempt preparation; unresolved fault observations block acceptance',
        'pixel_and_timing_gates': 'Unchanged', 'historical_results': 'Retained without rewriting'}
    for phase in ('minimize', 'restore'):
        check = stacking_checks[phase]
        assert check['accepted_visible_content_and_input_contract'], \
            phase + ': Visible Genie layering/input failed or preparation fault has insufficient evidence'
        assert len(image_checks[phase]) >= 2 and all(measure['rmse'] < 8 for measure in image_checks[phase]), \
            phase + ': Opaque Dock icon disappeared/was covered during actual animation'
    result['checks']['dock_stays_mapped_above_visible_genie_for_both_directions'] = True
    result['checks']['dock_opaque_art_visible_in_actual_minimize_and_restore_frames'] = True
    result['checks']['visible_genie_native_above_and_preparation_evidence_for_both_directions'] = True
    result['passed'] = True


def lifecycle_cycle_hook(stage, session):
    """Owned canary/geometry interventions only while the same overlay is hidden."""
    global ALPHA_OUTPUT
    output, result = session['output'], session['result']
    ids, x, wait, xdo = session['ids'], session['observation'], session['wait'], session['xdo']
    ALPHA_OUTPUT = output
    if stage == 'after':
        expected = [100, 65, 960, 600] if session['index'] == 0 else [100, 65, 1000, 640]
        assert x.root_geometry(ids['subject']) == expected, 'Restored subject geometry differs from this cycle source'
        assert result['source_rect'] == [expected[0], expected[1], expected[0] + expected[2], expected[1] + expected[3]], \
            'This cycle reused an old source rectangle'
        result['checks']['cycle_source_and_restored_geometry_match_actual_size'] = True
        try:
            verify_genie_evidence(output, result)
        except AssertionError as error:
            raise fixture.AfterEvidenceFailure(str(error)) from error
        return

    assert stage == 'before'
    hidden_samples = []
    def hidden():
        value = {'seconds': time.monotonic(), 'attributes': x.attributes(ids['overlay']),
                 'title': x.property(ids['overlay'], '_NET_WM_NAME'),
                 'pid': x.property(ids['overlay'], '_NET_WM_PID')}
        hidden_samples.append(value)
        return len(hidden_samples) >= 2 and all(
            (s['attributes'] or {}).get('map_state') == 0 and s['title'] == 'WacOS Genie'
            and s['pid'] == [session['app_pid']] for s in hidden_samples[-2:])
    wait(hidden, 'Original overlay XID did not become stably IsUnmapped')
    assert x.state(ids['subject'])['wm_state'] == 1, 'Resize interlude must begin with Normal subject'
    interlude = {'hidden_overlay_observations': hidden_samples[-2:], 'ids': dict(ids),
                 'subject_geometry_before': x.root_geometry(ids['subject'])}
    if session['index'] == 1:
        command = {'sequence': 2, 'colour': '#2aa577'}
        save_json(session['canary_command'], command)
        def acknowledged():
            try:
                return json.loads(session['canary_ack'].read_text()).get('command') == command
            except (FileNotFoundError, json.JSONDecodeError):
                return False
        wait(acknowledged, 'Owned canary did not acknowledge its colour change')
        interlude['canary_command_ack'] = json.loads(session['canary_ack'].read_text())
        expected_rgb = np.array([42, 165, 119], dtype=np.uint8)
    else:
        expected_rgb = np.array([189, 92, 147], dtype=np.uint8)
    canary_geometry = x.root_geometry(ids['canary'])
    assert canary_geometry is not None, 'Original canary window disappeared'
    # Raising our existing override-redirect probe does not activate another
    # app; it makes the requested background change observable, not just ACKed.
    xdo('windowraise', ids['canary'])
    left, top, width, height = canary_geometry
    core = [left + 15, top + 10, left + width - 15, top + height - 10]
    observed_picture = None
    colour_samples = []
    def colour_presented():
        nonlocal observed_picture
        observed_picture = fixture.capture_screen(xdisplay=session['env']['DISPLAY']).convert('RGB')
        pixels = np.asarray(observed_picture.crop(core))
        difference = np.abs(pixels.astype(np.int16) - expected_rgb)
        colour_samples.append({'seconds': time.monotonic(), 'maximum_rgb_error': int(difference.max())})
        return int(difference.max()) == 0
    wait(colour_presented, 'Canary colour was acknowledged but not actually present on the owned screen')
    observed_picture.save(output / 'interlude-canary-colour.png')
    assert (x.attributes(ids['overlay']) or {}).get('map_state') == 0, 'Overlay mapped during the hidden colour interlude'
    interlude.update(canary_geometry=canary_geometry, canary_sample_rect=core,
                     expected_canary_rgb=expected_rgb.tolist(), colour_observations=colour_samples)
    if session['index'] == 1:
        xdo('windowsize', ids['subject'], 1000, 640)
        xdo('windowmove', ids['subject'], 100, 65)
        wait(lambda: x.root_geometry(ids['subject']) == [100, 65, 1000, 640],
             'Owned Normal subject did not acquire the second-cycle geometry')
        assert x.state(ids['subject'])['wm_state'] == 1, 'Geometry change unexpectedly minimized the subject'
    interlude['subject_geometry_after'] = x.root_geometry(ids['subject'])
    interlude['overlay_attributes_after'] = x.attributes(ids['overlay'])
    assert interlude['overlay_attributes_after']['map_state'] == 0, 'Resize mapped the hidden overlay'
    save_json(output / 'hidden-interlude.json', interlude)
    result['hidden_interlude'] = interlude
    result['checks']['same_hidden_overlay_and_actual_canary_colour'] = True
    session['event']('native_cycle_begin', cycle=session['index'] + 1, ids=ids,
                     geometry=interlude['subject_geometry_after'], canary_rgb=expected_rgb.tolist())


def genie(args, directory, output, env, observation, event, wait, log, result):
    args.fast_native_timing = True
    args.independent_native_frames = True
    args.verify_restore_body = True
    if args.scope == 'genie-lifecycle':
        args.native_cycle_count = 2
        args.native_cycle_hook = lifecycle_cycle_hook
    SOURCE_SCENE(args, directory, output, env, observation, event, wait, log, result)
    if args.scope == 'genie-lifecycle':
        assert len(result['cycles']) == 2 and all(c['result']['passed'] for c in result['cycles']), \
            'Both independent lifecycle cycles must complete every source and Dock assertion'
        result['checks']['two_complete_cycles_with_new_source_geometry_and_hidden_canary_colour'] = True
    else:
        verify_genie_evidence(output, result)


def scene(args, directory, output, env, observation, event, wait, log, result):
    global ALPHA_OUTPUT
    ALPHA_OUTPUT = output
    # Retain the imported isolation harness as well as this independent test.
    shutil.copy2(fixture.__file__, output / 'isolation-harness.py')
    shutil.copy2(fixture.genie_restored_body.__file__, output / 'genie_restored_body.py')
    shutil.copy2(__file__, output / 'harness.py')
    result['harness_sha256'] = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    (output / 'harness-sha256.txt').write_text(result['harness_sha256'] + '\n')
    result['isolation_harness_sha256'] = hashlib.sha256(Path(fixture.__file__).read_bytes()).hexdigest()
    result['scope'] = args.scope
    result['wrong_order_alpha_observation'] = {
        'mode': 'owned-Xvfb-only short atomic native bracket',
        'scope': 'strict wrong-order or missing-ABOVE preparation diagnostics only',
        'same_connection': True, 'decode_and_png_after_ungrab': True,
        'ordinary_screen_and_fast_state_threads_unchanged': True,
        'timing_not_directly_comparable_to_passive_only_runs': True}
    if args.scope in ('genie', 'genie-lifecycle'):
        result['application'] = args.application
    if args.scope in ('genie', 'genie-lifecycle'):
        genie(args, directory, output, env, observation, event, wait, log, result)
        return
    desktop = Desktop(directory, output, env, observation, event, wait, log, result)
    try:
        if args.scope == 'geometry':
            geometry(args, desktop)
        elif args.scope == 'menu-action':
            menu_action(args, desktop)
        elif args.scope == 'protocol-probe':
            protocol_probe(args, desktop)
        elif args.scope == 'root-lifecycle':
            root_lifecycle(args, desktop)
        else:
            basic(args, desktop)
    except Exception:
        # The common scaffold catches failures after this scope's processes
        # are reaped; save evidence here while their native windows still exist.
        try:
            desktop.screen('failure-before-cleanup')
            save_json(output / 'failure-native-state.json', {
                'names': desktop.mapped() if desktop.app else {},
                'root': observation.state(desktop.root) if desktop.root else None,
                'dock': observation.state(desktop.dock) if desktop.dock else None,
                'shape': desktop.shape() if desktop.dock else None,
                'canary_events': desktop.clicks()})
        except Exception as error:
            result['pre_cleanup_capture_error'] = str(error)
        raise
    finally:
        if desktop.app:
            result['final_native_windows'] = observation.named_windows(desktop.app.pid)
        desktop.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, default=PROJECT / 'target/debug/wacos-linux-preview')
    parser.add_argument('--baseline', type=Path, default=BASELINE)
    parser.add_argument('--output', type=Path, default=PROJECT / 'artifacts/dock-native-ui')
    parser.add_argument('--scope', choices=('basic', 'genie', 'genie-lifecycle', 'geometry', 'menu-action', 'protocol-probe', 'root-lifecycle'), default='basic')
    parser.add_argument('--application', choices=('finder', 'settings'), default='finder',
                        help='Native subject for the Genie scope')
    parser.add_argument('--wm-effects', action='store_true',
                        help='Keep private KWin default effects; never use host WM configuration')
    parser.add_argument('--isolated', action='store_true', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.isolated:
        args.disabled, args.compositor_only = False, False
        fixture.X11 = DockObservation
        fixture.native_scene = scene
        return fixture.isolated(args)
    for tool in ('Xvfb', 'kwin_x11', 'xdotool', 'xprop', 'wmctrl', 'gdbus', 'glxinfo', 'dbus-run-session'):
        if shutil.which(tool) is None:
            parser.error('Missing required tool: ' + tool)
    if not args.binary.is_file() or (args.scope == 'basic' and not args.baseline.is_file()):
        parser.error('Frozen candidate and, for basic scope, frozen baseline must exist')
    args.output.mkdir(parents=True, exist_ok=True)
    args.output = Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'), dir=args.output.resolve()))
    bus = args.output / 'dbus-session.conf'
    bus.write_text('<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context="default"><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>')
    command = ['dbus-run-session', '--config-file', str(bus), '--', sys.executable, str(Path(__file__).resolve()),
               '--isolated', '--output', str(args.output), '--binary', str(args.binary.resolve()),
               '--baseline', str(args.baseline.resolve()), '--scope', args.scope,
               '--application', args.application]
    if args.wm_effects:
        command.append('--wm-effects')
    from owned_native_session import run_owned_session
    return run_owned_session(command, report_path=args.output / 'outer-session.json', timeout=240)


if __name__ == '__main__':
    raise SystemExit(main())
