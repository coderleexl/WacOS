#!/usr/bin/env python3
"""Source-derived Settings Tahoe material checks on an owned native Xvfb window.

Four explicit startup states, no real device commands, no live backdrop, and no
production shader/kernel used as the reference. See settings_sidebar_material.md.
"""
import argparse
from datetime import datetime
from functools import lru_cache
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import select
import shutil
import subprocess
import sys
import tempfile
import time

from PIL import Image, ImageChops, ImageStat

PROJECT = Path(__file__).resolve().parents[1]
REPOSITORY = PROJECT.parents[1]
REFERENCE_PATH = PROJECT / 'tests/glass_gpu/verify.py'
spec = importlib.util.spec_from_file_location('independent_glass_reference', REFERENCE_PATH)
independent = importlib.util.module_from_spec(spec)
spec.loader.exec_module(independent)
STATES = [('light', False, False), ('dark', True, False),
          ('reduced-light', False, True), ('reduced-dark', True, True)]
BODY_LIMIT = 1.25  # Existing independent native Gaussian/material fixture contract.
INNER_LIMIT = 1.5
OUTER_LIMIT = 1.25


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def wallpaper_path(dark):
    return REPOSITORY / 'icones/bloqueio' / ('tahoe-escuro.jpg' if dark else 'tahoe-claro.jpg')


@lru_cache(maxsize=4)
def backdrop(dark, width, height):
    with Image.open(wallpaper_path(dark)) as source:
        source = source.convert('RGB')
    scale = min(source.width / width, source.height / height)
    # comum/tahoe.rs::frost is sigma16 physical pixels. The test fixes ppp=1.
    return independent.mirror_blur(source, 16 * scale), scale


def body_reference(x, y, width, height, dark, reduced, *, sheen=True):
    blurred, scale = backdrop(dark, width, height)
    # Pixel centers, center-cover, and source texel centers; shader's FBO flip
    # restores the uploaded image orientation, so this reference stays top-down.
    sx = (x + .5) * scale + (blurred.width - width * scale) / 2 - .5
    sy = (y + .5) * scale + (blurred.height - height * scale) / 2 - .5
    rgb = independent.bilinear(blurred, sx, sy)
    luma = sum(c * weight for c, weight in zip(rgb, (.213, .715, .072)))
    rgb = [min(1, max(0, luma + 1.65 * (c - luma))) for c in rgb]
    face = (45, 45, 47) if dark else (242, 242, 244)
    alpha = (247 if reduced else 189 if dark else 181) / 255
    rgb = [c * (1-alpha) + f / 255 * alpha for c, f in zip(rgb, face)]
    overlay = .10 if dark else .18
    rgb = [c * (1-overlay) + (0 if dark else overlay) for c in rgb]
    if sheen:
        reflection = .03 if dark else .10
        rgb = [c * (1-reflection) + reflection for c in rgb]
    return [c * 255 for c in rgb]


def rim_alpha(local_x, local_y, width, height, dark):
    # Original panel() gradient runs along the panel's actual diagonal.
    t = max(0, min(1, (local_x * width + local_y * height) / (width**2 + height**2)))
    stops = (.34, .08, .05, .22) if dark else (.95, .45, .35, .80)
    for left, right, a, b in [(0, .25, stops[0], stops[1]),
                              (.25, .75, stops[1], stops[2]),
                              (.75, 1, stops[2], stops[3])]:
        if t <= right:
            return a + (b-a) * (t-left) / (right-left)
    raise AssertionError(t)


def metrics(actual_path, dark, reduced, output):
    with Image.open(actual_path) as source:
        actual = source.convert('RGB')
    with Image.open(output/'settings-001.png') as source:
        initial = source.convert('RGB')
    input_delta = ImageChops.difference(initial, actual)
    search_change = sum(ImageStat.Stat(input_delta.crop((43,55,220,79))).mean) / 3
    account_change = sum(ImageStat.Stat(input_delta.crop((14,96,229,138))).mean) / 3
    width, height = actual.size
    assert (width, height) == (801, 625), actual.size
    panel = (7, 7, 246, math.floor(height-7))
    left, top, right, bottom = panel
    body_points = [(x, y) for y in range(112, bottom-18, 7)
                   for x in range(left+18, right-18, 7)]
    body_errors, missing_sheen_errors, flat_errors = [], [], []
    flat = [round(c * 255) for c in ((.16, .16, .18) if dark else (.93, .93, .95))]
    reference = Image.new('RGB', actual.size, (255, 0, 255))
    mask = Image.new('RGB', actual.size, (0, 0, 0))
    for x, y in body_points:
        expected = body_reference(x, y, width, height, dark, reduced)
        no_sheen = body_reference(x, y, width, height, dark, reduced, sheen=False)
        observed = actual.getpixel((x, y))
        body_errors.extend(abs(a-b) for a, b in zip(observed, expected))
        missing_sheen_errors.extend(abs(a-b) for a, b in zip(observed, no_sheen))
        flat_errors.extend(abs(a-b) for a, b in zip(observed, flat))
        reference.putpixel((x, y), tuple(round(c) for c in expected))
        mask.putpixel((x, y), (0, 220, 0))
    # Straight edges only: source squircle corners and window corners excluded.
    # Left/right y>=112 avoids traffic lights and the search-field shadow.
    edges = ([(left, y, (left-1, y), (left-3, y)) for y in range(112, bottom-40, 9)]
             + [(right-1, y, (right, y), (right+3, y)) for y in range(112, bottom-40, 9)]
             + [(x, top, (x, top-1), (x, top-3)) for x in range(88, right-40, 9)]
             + [(x, bottom-1, (x, bottom), (x, bottom+3)) for x in range(48, right-40, 9)])
    inner_errors, outer_errors, missing_inner_errors, missing_outer_errors = [], [], [], []
    for x, y, outside, background in edges:
        base = body_reference(x, y, width, height, dark, reduced)
        alpha = rim_alpha(x+.5-left, y+.5-top, right-left, bottom-top, dark)
        expected = [c * (1-alpha) + 255 * alpha for c in base]
        observed = actual.getpixel((x, y))
        inner_errors.extend(abs(a-b) for a, b in zip(observed, expected))
        missing_inner_errors.extend(abs(a-b) for a, b in zip(observed, base))
        # The opaque content behind the outside stroke is constant locally;
        # sample it three pixels beyond the panel rather than assume its tint.
        base_outside = actual.getpixel(background)
        expected_outside = [c * (1-(.40 if dark else .08)) for c in base_outside]
        observed_outside = actual.getpixel(outside)
        outer_errors.extend(abs(a-b) for a, b in zip(observed_outside, expected_outside))
        missing_outer_errors.extend(abs(a-b) for a, b in zip(observed_outside, base_outside))
        reference.putpixel((x, y), tuple(round(c) for c in expected))
        reference.putpixel(outside, tuple(round(c) for c in expected_outside))
        mask.putpixel((x, y), (0, 100, 255)); mask.putpixel(outside, (255, 140, 0))
    reference.save(output/'reference-samples.png'); mask.save(output/'sample-mask.png')
    mean = lambda values: sum(values) / len(values)
    result = {'body_mae':mean(body_errors), 'inner_rim_mae':mean(inner_errors),
              'outer_rim_mae':mean(outer_errors), 'body_sample_pixels':len(body_points),
              'rim_sample_pairs':len(edges), 'without_sheen_mae':mean(missing_sheen_errors),
              'without_inner_rim_mae':mean(missing_inner_errors),
              'without_outer_rim_mae':mean(missing_outer_errors),
              'old_plain_reduce_mae':mean(flat_errors), 'panel':list(panel),
              'search_field_change_mae':search_change,'account_removal_change_mae':account_change,
              'source_sigma':16 * min(1920/width,1080/height),
              'limits':{'body':BODY_LIMIT,'inner_rim':INNER_LIMIT,'outer_rim':OUTER_LIMIT}}
    checks = {'search_input_visible':search_change > 2,
              'account_removed_by_filter':account_change > .5,
              'source_body':result['body_mae'] < BODY_LIMIT,
              'source_inner_rim':result['inner_rim_mae'] < INNER_LIMIT,
              'source_outer_rim':result['outer_rim_mae'] < OUTER_LIMIT,
              'sheen_is_present':result['body_mae'] + .5 < result['without_sheen_mae'],
              'inner_rim_is_present':result['inner_rim_mae'] + 1 < result['without_inner_rim_mae'],
              'outer_rim_is_present':result['outer_rim_mae'] + 1 < result['without_outer_rim_mae']}
    if reduced:
        checks['reduced_keeps_native_material'] = result['body_mae'] + 2 < result['old_plain_reduce_mae']
    result['checks'] = checks
    result['passed'] = all(checks.values())
    (output/'metrics.json').write_text(json.dumps(result,indent=2)+'\n')
    return result


def stop(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try: process.wait(timeout=3)
        except subprocess.TimeoutExpired: process.kill(); process.wait(timeout=3)


def run_isolated(args):
    output = args.output
    with tempfile.TemporaryDirectory(prefix='wacos-settings-material-') as temporary:
        temporary = Path(temporary)
        binary = temporary/'wacos-linux-preview'
        shutil.copy2(args.binary, binary)
        binary_hash = sha(binary)
        (output/'binary-sha256.txt').write_text(binary_hash+'\n')
        runtime = temporary/'runtime'; runtime.mkdir(mode=0o700)
        fake_bin = temporary/'bin'; fake_bin.mkdir()
        for program in ('nmcli','bluetoothctl','pactl','brightnessctl'):
            stub=fake_bin/program; stub.write_text('#!/bin/sh\nexit 2\n'); stub.chmod(0o755)
        reader, writer = os.pipe()
        server = app = None
        try:
            with (output/'xvfb.log').open('w') as log:
                server = subprocess.Popen(['Xvfb','-displayfd',str(writer),'-screen','0','1280x800x24','-nolisten','tcp'],
                                          pass_fds=(writer,),stdout=log,stderr=log)
            os.close(writer); writer=None
            assert select.select([reader],[],[],5)[0], 'Owned Xvfb did not start'
            display = os.read(reader,64).decode().strip()
            assert display.isdigit() and int(display) != 0, 'Never use the real :0 display'
            env = dict(os.environ, DISPLAY=f':{display}', XDG_SESSION_TYPE='x11',
                       XDG_RUNTIME_DIR=str(runtime), LIBGL_ALWAYS_SOFTWARE='1',
                       WINIT_X11_SCALE_FACTOR='1', GIO_USE_VFS='local',
                       DBUS_SYSTEM_BUS_ADDRESS=f'unix:path={temporary}/no-system-bus',
                       PATH=str(fake_bin)+':'+os.environ.get('PATH',''))
            env.pop('WAYLAND_DISPLAY',None)
            results={}; trace=[]
            for name, dark, reduced in STATES:
                if args.state and name != args.state:
                    continue
                case=output/name; case.mkdir()
                config=temporary/name/'config'; state=config/'wacos-linux-preview/state.json'
                state.parent.mkdir(parents=True)
                initial={'dark':dark,'magnify':False,'reduce_motion':False,'pins':[], 'control_layout':[],
                         'preferences':{'appearance_source':'dark' if dark else 'light',
                                        'reduzir_transparencia':'1' if reduced else '0'}}
                state.write_text(json.dumps(initial)); (case/'initial-state.json').write_text(json.dumps(initial,indent=2))
                case_env=dict(env,XDG_CONFIG_HOME=str(config))
                with (case/'app.log').open('w') as log:
                    app=subprocess.Popen([str(binary),'--settings-page','aparencia','--capture-dir',str(case),
                                          '--quit-after-ms','60000'],env=case_env,stdout=log,stderr=log)
                def xdo(*command):
                    return subprocess.check_output(['xdotool',*map(str,command)],env=case_env,text=True,
                                                   stderr=subprocess.DEVNULL,timeout=4).strip()
                def wait(predicate, label, timeout=12):
                    deadline=time.monotonic()+timeout
                    while time.monotonic()<deadline:
                        assert app.poll() is None, f'Application exited: {case / "app.log"}'
                        result=predicate()
                        if result:return result
                        time.sleep(.08)
                    raise AssertionError(label)
                def find_child():
                    try:
                        for window in xdo('search','--onlyvisible','--pid',app.pid).splitlines():
                            if '系统设置' in xdo('getwindowname',window):return window
                    except subprocess.CalledProcessError:pass
                child=wait(find_child,'Native Settings did not map')
                xdo('windowraise',child); xdo('windowfocus','--sync',child)
                def capture(number):
                    path=case/f'settings-{number:03}.png'
                    xdo('key','F12')
                    def complete():
                        try:
                            with Image.open(path) as image:image.verify()
                            return True
                        except (FileNotFoundError,OSError,SyntaxError):return False
                    wait(complete,'Native Settings screenshot did not complete')
                    return path
                # Mapping precedes the first egui frame. Wait for an actual
                # native draw before clicking its registered search widget.
                capture(1)
                # A real unmatched search removes account/list paint, leaving
                # the sidebar material unobstructed below y112 for the oracle.
                xdo('windowraise',child); xdo('windowfocus','--sync',child); time.sleep(.2)
                xdo('mousemove','--window',child,125,66); time.sleep(.08); xdo('click','1')
                time.sleep(.3)
                trace.append({'state':name,'action':'search_input_target','focus':xdo('getwindowfocus'),
                              'pointer':xdo('getmouselocation','--shell'),
                              'geometry':xdo('getwindowgeometry','--shell',child)})
                xdo('key','ctrl+a'); xdo('type','--window',child,'--clearmodifiers','zzzz_no_material_rows_8472')
                xdo('mousemove','--window',child,780,600)
                trace.append({'state':name,'window':child,'action':'filter_sidebar','query':'zzzz_no_material_rows_8472'})
                # First capture is retained as input evidence. The second is a
                # separate UI event after query processing, avoiding same-frame
                # list painting before the search TextEdit applies its changes.
                capture(2); actual=capture(3)
                (case/'observed-state.json').write_text(state.read_text())
                stop(app); app=None
                results[name]=metrics(actual,dark,reduced,case)
                (output/'trace.json').write_text(json.dumps(trace,indent=2)+'\n')
            report={'status':'passed' if all(r['passed'] for r in results.values()) else 'failed',
                    'binary_sha256':binary_hash,'owned_display':f':{display}', 'states':results,
                    'harness_sha256':sha(__file__),
                    'reference':{'algorithm':'Independent Pillow mirrored Gaussian + source-derived material/straight rims',
                                 'sha256':sha(REFERENCE_PATH)},
                    'wallpapers':{str(wallpaper_path(d)):sha(wallpaper_path(d)) for d in (False,True)},
                    'scope':'Native Settings startup material in four states at ppp1; full-height straight rims, no font/corner/HostBackdrop identity claim'}
            (output/'results.json').write_text(json.dumps(report,indent=2)+'\n')
            assert report['status']=='passed', f'Sidebar material mismatch; see {output / "results.json"}'
            print(f'PASS: {len(results)} native Settings sidebar materials and source rims:',output)
        finally:
            if writer is not None:os.close(writer)
            os.close(reader); stop(app); stop(server)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',type=Path,default=PROJECT/'target/debug/wacos-linux-preview')
    parser.add_argument('--output',type=Path,default=PROJECT/'artifacts/settings-sidebar-material')
    parser.add_argument('--isolated',action='store_true',help=argparse.SUPPRESS)
    parser.add_argument('--state',choices=[state[0] for state in STATES],help='Single diagnostic state; default runs all four')
    args=parser.parse_args()
    if args.isolated:
        run_isolated(args); return
    args.output.mkdir(parents=True,exist_ok=True)
    output=Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'),dir=args.output.resolve()))
    command=['dbus-run-session','--',sys.executable,str(Path(__file__).resolve()),'--isolated',
             '--binary',str(args.binary.resolve()),'--output',str(output)]
    if args.state:command.extend(['--state',args.state])
    subprocess.run(command,check=True,timeout=300)


if __name__=='__main__':
    main()
