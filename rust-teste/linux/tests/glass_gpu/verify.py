#!/usr/bin/env python3
"""Actual GPU glass/frost checks on an owned Xvfb, never the user's display."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import tempfile
import time

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageStat

PROJECT = Path(__file__).resolve().parents[2]
SHELL_MODES = ["full", "nodisp", "lowref", "highblur", "background", "pan", "cover", "update", "hidpi"]
NATIVE_MODES = ["native_light", "native_dark", "native_reduced", "native_knobs",
                "native_hidpi", "native_edge", "native_cover", "native_pan", "native_update", "native_mixed"]
MENU_MODES = ["menu_background", "menu_background_update", "menu_background_resize",
              "menu_background_hidpi", "menu_light", "menu_dark", "menu_update",
              "menu_hidpi", "menu_half", "menu_nested", "menu_resize"]
ROI_MODES = ["menu_edges", "menu_edges_hidpi", "menu_move", "menu_move_hidpi"]


def shell_checks(out):
    images = {mode: Image.open(out / f"{mode}.png").convert("RGB") for mode in SHELL_MODES}
    metrics = {}
    for mode in ["nodisp", "lowref", "highblur", "background", "pan", "update"]:
        delta = ImageChops.difference(images["full"], images[mode]).crop((60, 80, 360, 280))
        metrics[mode] = {"mean_abs_rgb_delta": ImageStat.Stat(delta).mean, "changed_bbox": delta.getbbox()}
        assert delta.getbbox(), f"{mode} has no effect on glass"
    assert metrics["nodisp"]["mean_abs_rgb_delta"][1] == 0.0, "Chromatic switch must not change green"

    samples = []
    for x, y in [(0, 0), (30, 10), (10, 350), (770, 350), (400, 40)]:
        red = 220 if (x // 25 + y // 25) % 2 == 0 else 65
        expected = (red, int(x / 800 * 255), int(y / 400 * 255))
        actual = images["background"].getpixel((x, y))
        assert actual == expected, (x, y, expected, actual)
        samples.append({"x": x, "y": y, "expected": expected, "actual": actual})
    metrics["background_identity_samples"] = samples
    for x, y in [(10, 350), (400, 40)]:
        assert images["pan"].getpixel((x, y)) == images["background"].getpixel((x + 40, y + 10))
        px = images["background"].getpixel((x, y))
        assert images["update"].getpixel((x, y)) == (px[0], 255 - px[1], px[2])
        sx = x + 400  # center-cover a 1600x400 image inside the 800x400 canvas
        red = 220 if (sx // 25 + y // 25) % 2 == 0 else 65
        expected = (red, int(sx / 1600 * 255), int(y / 400 * 255))
        assert images["cover"].getpixel((x, y)) == expected
    metrics["pan_coordinates"] = "Exact +40 px X and +10 px Y for pan [0.05, 0.025] at 800x400; outside glass samples verified."
    metrics["cover_coordinates"] = "1600x400 source centered in 800x400 canvas: source X = canvas X + 400, Y unchanged."
    metrics["background_update"] = "A new background is uploaded on frame 2; clear samples match exactly and glass changes."
    assert images["hidpi"].size == (1600, 800)
    for x, y in [(10, 350), (400, 40), (59, 200), (150, 79)]:
        # A physical output pixel has its center at +0.5. At 2x density, the
        # corresponding source coordinate is n-0.25, with bilinear image sampling.
        sx, sy = x - 0.25, y - 0.25
        ix, iy = math.floor(sx), math.floor(sy)
        fx, fy = sx - ix, sy - iy
        expected = []
        for channel in range(3):
            a = images["background"].getpixel((ix, iy))[channel]
            b = images["background"].getpixel((ix + 1, iy))[channel]
            c = images["background"].getpixel((ix, iy + 1))[channel]
            d = images["background"].getpixel((ix + 1, iy + 1))[channel]
            expected.append(round((a * (1-fx) + b * fx) * (1-fy) + (c * (1-fx) + d * fx) * fy))
        actual = images["hidpi"].getpixel((2 * x, 2 * y))
        assert max(abs(a - b) for a, b in zip(actual, expected)) <= 1, (x, y, expected, actual)
    metrics["hidpi_coordinates"] = "2x UI density renders at 1600x800; clear samples and samples immediately outside logical glass bounds match bilinear source sampling within 1/255."
    return metrics


def mean_delta(left, right, box=None):
    delta = ImageChops.difference(left, right)
    return sum(ImageStat.Stat(delta.crop(box) if box else delta).mean) / 3


def mirror_blur(source, sigma):
    # Independent Pillow Gaussian with symmetric input extension. D2D HARD
    # preserves output bounds while mirroring the *input*, not clamping it.
    pad = math.ceil(4 * sigma + 1)
    vertical = Image.new("RGB", (source.width, source.height + 2 * pad))
    vertical.paste(source, (0, pad))
    vertical.paste(source.crop((0, 0, source.width, pad)).transpose(Image.Transpose.FLIP_TOP_BOTTOM), (0, 0))
    vertical.paste(source.crop((0, source.height - pad, source.width, source.height)).transpose(Image.Transpose.FLIP_TOP_BOTTOM), (0, source.height + pad))
    padded = Image.new("RGB", (source.width + 2 * pad, vertical.height))
    padded.paste(vertical, (pad, 0))
    padded.paste(vertical.crop((0, 0, pad, vertical.height)).transpose(Image.Transpose.FLIP_LEFT_RIGHT), (0, 0))
    padded.paste(vertical.crop((source.width - pad, 0, source.width, vertical.height)).transpose(Image.Transpose.FLIP_LEFT_RIGHT), (source.width + pad, 0))
    return padded.filter(ImageFilter.GaussianBlur(sigma)).crop((pad, pad, source.width + pad, source.height + pad))


def backdrop(width=800, changed=False):
    source = Image.new("RGB", (width, 400))
    pixels = source.load()
    for y in range(400):
        for x in range(width):
            green = int(x / width * 255)
            pixels[x, y] = (220 if (x // 25 + y // 25) % 2 == 0 else 65,
                            255 - green if changed else green, int(y / 400 * 255))
    return source


def bilinear(image, x, y):
    ix, iy = math.floor(x), math.floor(y)
    fx, fy = x - ix, y - iy
    points = [image.getpixel((min(image.width - 1, max(0, u)), min(image.height - 1, max(0, v))))
              for u, v in [(ix, iy), (ix + 1, iy), (ix, iy + 1), (ix + 1, iy + 1)]]
    return [((points[0][c] * (1-fx) + points[1][c] * fx) * (1-fy)
             + (points[2][c] * (1-fx) + points[3][c] * fx) * fy) / 255 for c in range(3)]


def diagonal_alpha(x, y, dark):
    # Original brush endpoints are panel top-left -> bottom-right; this is a
    # geometric projection, not the average of normalized x/y coordinates.
    t = min(1, max(0, (x * 300 + y * 200) / (300**2 + 200**2)))
    stops = (.34, .08, .05, .22) if dark else (.95, .45, .35, .80)
    if t < .25:
        return stops[0] + (stops[1] - stops[0]) * t / .25
    if t < .75:
        return stops[1] + (stops[2] - stops[1]) * (t - .25) / .5
    return stops[2] + (stops[3] - stops[2]) * (t - .75) / .25


def native_reference(mode, *, mirrored=True, sigma_override=None):
    density = 2 if mode == "native_hidpi" else 1
    source = backdrop(1600 if mode == "native_cover" else 800, mode == "native_update")
    if mode == "native_edge":
        pixels = source.load()
        for y in range(source.height):
            for x in range(source.width):
                value = 235 if (x // 4) % 2 == 0 else 20
                pixels[x, y] = (value, value, value)
    # Composition frost's 16 is physical pixels. There is no effect DPI scale
    # in source; at 2x output the 800px source uses sigma 8 (16 output pixels).
    sigma = 16 / density if sigma_override is None else sigma_override
    blurred = mirror_blur(source, sigma) if mirrored else source.filter(ImageFilter.GaussianBlur(sigma))
    dark = mode == "native_dark"
    face = (45, 45, 47) if dark else (242, 242, 244)
    alpha = (247 if mode == "native_reduced" else 189 if dark else 181) / 255
    overlay, sheen = (.10, .03) if dark else (.18, .10)
    x0, y0 = (0, 0) if mode == "native_edge" else (60, 80)
    result = Image.new("RGB", (800 * density, 400 * density))
    output = result.load()
    for py in range(y0 * density, (y0 + 200) * density):
        sy = (py + .5) / density - .5 + (10 if mode == "native_pan" else 0)
        for px in range(x0 * density, (x0 + 300) * density):
            sx = (px + .5) / density - .5 + (400 if mode == "native_cover" else 40 if mode == "native_pan" else 0)
            color = bilinear(blurred, sx, sy)
            luma = sum(c * w for c, w in zip(color, (.213, .715, .072)))
            color = [min(1, max(0, luma + (c - luma) * 1.65)) for c in color]
            color = [c * (1-alpha) + f / 255 * alpha for c, f in zip(color, face)]
            color = [c * (1-overlay) + (0 if dark else overlay) for c in color]
            color = [c * (1-sheen) + sheen for c in color]
            output[px, py] = tuple(round(min(1, max(0, c)) * 255) for c in color)
    return result


def native_checks(out):
    images = {mode: Image.open(out / f"{mode}.png").convert("RGB") for mode in NATIVE_MODES}
    metrics = {}
    references = {}
    for mode, actual in images.items():
        reference = native_reference(mode)
        references[mode] = reference
        reference.save(out / f"reference-{mode}.png")
        density = 2 if mode == "native_hidpi" else 1
        box = (3, 3, 297, 197) if mode == "native_edge" else (82, 102, 338, 258)
        box = tuple(v * density for v in box)
        error = mean_delta(actual, reference, box)
        metrics[f"{mode}_source_color_mae"] = error
        assert error < 1.25, (mode, error, "frost/face/overlay/sheen composition")
    assert images["native_hidpi"].size == (1600, 800)
    metrics["native_ignores_shell_optical_parameters"] = mean_delta(images["native_light"], images["native_knobs"])
    assert metrics["native_ignores_shell_optical_parameters"] == 0
    shell_only = Image.open(out / "mixed_shell.png").convert("RGB")
    metrics["native_and_shell_same_sigma_cache_isolation"] = mean_delta(images["native_mixed"], shell_only, (450, 0, 750, 200))
    assert metrics["native_and_shell_same_sigma_cache_isolation"] == 0
    edge_box = (3, 40, 17, 160)
    mirror_error = mean_delta(images["native_edge"], references["native_edge"], edge_box)
    clamp_error = mean_delta(images["native_edge"], native_reference("native_edge", mirrored=False), edge_box)
    metrics["native_hard_mirror_mae"] = mirror_error
    metrics["native_wrong_clamp_mae"] = clamp_error
    assert mirror_error < clamp_error * .6, (mirror_error, clamp_error)
    hidpi_box = (164, 204, 676, 516)
    physical_error = mean_delta(images["native_hidpi"], references["native_hidpi"], hidpi_box)
    logical_error = mean_delta(images["native_hidpi"], native_reference("native_hidpi", sigma_override=16), hidpi_box)
    metrics["native_hidpi_wrong_32px_blur_mae"] = logical_error
    assert physical_error < logical_error * .5, (physical_error, logical_error)
    # Straight segments isolate source one-DIP inner/outer strokes from the
    # separate continuous-corner tessellation/rasterization question.
    background = Image.open(out / "background.png").convert("RGB")
    for mode, dark in [("native_light", False), ("native_dark", True)]:
        inner_errors, outer_errors = [], []
        for x, y, local_x, local_y, outside in [
            (x, 80, x + .5 - 60, .5, (x, 79)) for x in range(90, 331, 10)
        ] + [
            (x, 279, x + .5 - 60, 199.5, (x, 280)) for x in range(90, 331, 10)
        ]:
            alpha = diagonal_alpha(local_x, local_y, dark)
            expected = [c * (1-alpha) + 255 * alpha for c in references[mode].getpixel((x, y))]
            inner_errors.extend(abs(c - e) for c, e in zip(images[mode].getpixel((x, y)), expected))
            expected = [c * (1 - (.40 if dark else .08)) for c in background.getpixel(outside)]
            outer_errors.extend(abs(c - e) for c, e in zip(images[mode].getpixel(outside), expected))
        metrics[f"{mode}_diagonal_inner_rim_mae"] = sum(inner_errors) / len(inner_errors)
        metrics[f"{mode}_outside_dark_stroke_mae"] = sum(outer_errors) / len(outer_errors)
        assert metrics[f"{mode}_diagonal_inner_rim_mae"] < 1.5
        assert metrics[f"{mode}_outside_dark_stroke_mae"] < 1.25
    return metrics


def stop_owned(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


def menu_body_reference(background, dark=False, sigma=16):
    # Independent Pillow convolution of the already painted framebuffer. The
    # 16-physical-pixel Gaussian is a Linux adapter, not the undocumented
    # Windows HostBackdropBrush kernel used by the original context menu.
    blurred = mirror_blur(background, sigma)
    face = (.165, .165, .172) if dark else (.96, .96, .965)
    alpha = .85 if dark else .77
    return Image.merge("RGB", [channel.point([round(v * (1-alpha) + f * 255 * alpha)
                                             for v in range(256)])
                               for channel, f in zip(blurred.split(), face)])


def menu_shadow_reference(size, dark, density=1, *, sigma=None, offset=None):
    # Independent area mask + Pillow convolution, rather than reproducing the
    # GLSL's 48 quadrature samples. Shadow geometry/sigma/offset are source DIP.
    scale = 4 * density
    mask = Image.new("L", (size[0] * 4, size[1] * 4))
    dy = (4 if dark else 2) if offset is None else offset
    ImageDraw.Draw(mask).rounded_rectangle((60*scale, (80+dy)*scale,
                                           360*scale-1, (280+dy)*scale-1),
                                          radius=12*scale, fill=255)
    mask = mask.resize(size, Image.Resampling.LANCZOS)
    spread = (7.5 if dark else 6.5) if sigma is None else sigma
    return mask.filter(ImageFilter.GaussianBlur(spread*density))


def menu_rim_pixel(body, x, y, dark, density=1):
    # Source comum/vidro.rs::borda, sampled only on straight top/bottom edges.
    lx, ly = (x+.5)/density-60, (y+.5)/density-80
    distance = min(lx, 300-lx, ly, 200-ly)
    def stroke(inset):
        return min(1, max(0, .5 + (.5-abs(distance-inset))*density))
    def fade(t):
        t = min(1, max(0, t))
        return 1 + (.28-1)*t/.45 if t <= .45 else .28*(1-(t-.45)/.55)
    span = 100 + 300*.18
    light = fade((lx+ly)/span)
    back = fade((500-lx-ly)/span)
    gain = .75 if dark else .95
    color = [c*(1-(.30 if dark else .10)*stroke(.5)) for c in body.getpixel((x,y))]
    for inset, alpha in [(1, .85), (2, .10)]:
        for weight, gradient in [(.42, light), (.20, back)]:
            amount = alpha*weight*gain*gradient*stroke(inset)
            color = [c*(1-amount)+255*amount for c in color]
    amount = (.16 if dark else .22)*stroke(1)
    return [c*(1-amount)+255*amount for c in color]


def menu_checks(out):
    images = {mode: Image.open(out / f"{mode}.png").convert("RGB") for mode in MENU_MODES}
    metrics, references = {}, {}
    backgrounds = {"menu_light": "menu_background", "menu_dark": "menu_background",
                   "menu_update": "menu_background_update", "menu_resize": "menu_background_resize",
                   "menu_hidpi": "menu_background_hidpi"}
    for mode, source in backgrounds.items():
        density = 2 if mode == "menu_hidpi" else 1
        actual, background = images[mode], images[source]
        assert actual.size == background.size
        reference = menu_body_reference(background, mode == "menu_dark")
        reference.save(out / f"reference-{mode}.png")
        references[mode] = reference
        box = tuple(v*density for v in (82, 102, 338, 258))
        error = mean_delta(actual, reference, box)
        metrics[f"{mode}_body_mae"] = error
        assert error < 1.25, (mode, error, "captured body/face composition")
        # A vertically reversed capture and a blank/static wallpaper are both
        # plausible regressions; the real colored bars must distinguish them.
        reversed_error = mean_delta(actual, menu_body_reference(background.transpose(Image.Transpose.FLIP_TOP_BOTTOM), mode == "menu_dark"), box)
        metrics[f"{mode}_wrong_vertical_flip_mae"] = reversed_error
        assert error < reversed_error*.4, (mode, error, reversed_error)
    assert images["menu_resize"].size == (1000, 500)
    assert images["menu_hidpi"].size == (1600, 800)
    box = (82, 102, 338, 258)
    wallpaper = Image.open(out / "background.png").convert("RGB")
    static_error = mean_delta(images["menu_light"], menu_body_reference(wallpaper), box)
    metrics["wrong_static_wallpaper_body_mae"] = static_error
    assert metrics["menu_light_body_mae"] < static_error*.25
    metrics["updated_body_delta"] = mean_delta(images["menu_light"], images["menu_update"], box)
    stale_error = mean_delta(images["menu_update"], references["menu_light"], box)
    metrics["wrong_stale_capture_body_mae"] = stale_error
    assert metrics["updated_body_delta"] > 5 and metrics["menu_update_body_mae"] < stale_error*.25
    wrong_scale = mean_delta(images["menu_hidpi"], menu_body_reference(images["menu_background_hidpi"], sigma=32), (164, 204, 676, 516))
    metrics["wrong_hidpi_32px_blur_mae"] = wrong_scale
    assert metrics["menu_hidpi_body_mae"] < wrong_scale*.5
    mixed = Image.blend(images["menu_background"], images["menu_light"], .5)
    metrics["half_opacity_whole_card_mae"] = mean_delta(images["menu_half"], mixed, (36, 56, 384, 304))
    assert metrics["half_opacity_whole_card_mae"] < .65
    # The child must blur the framebuffer AFTER its parent was painted. Using
    # the separately captured full parent also includes its rim and shadow.
    nested = menu_body_reference(images["menu_light"])
    nested.save(out / "reference-menu_nested.png")
    metrics["nested_child_body_mae"] = mean_delta(images["menu_nested"], nested, (272, 162, 528, 318))
    metrics["nested_wrong_parent_omitted_mae"] = mean_delta(images["menu_nested"], references["menu_light"], (272, 162, 338, 258))
    assert metrics["nested_child_body_mae"] < 1.25
    assert metrics["nested_child_body_mae"] < metrics["nested_wrong_parent_omitted_mae"]*.25
    # Areas left of the child callback must retain the full parent's result.
    metrics["nested_uncovered_parent_mae"] = mean_delta(images["menu_nested"], images["menu_light"], (82, 102, 218, 258))
    assert metrics["nested_uncovered_parent_mae"] == 0
    for mode, dark, density in [("menu_light", False, 1), ("menu_dark", True, 1), ("menu_hidpi", False, 2)]:
        actual, background = images[mode], images[backgrounds[mode]]
        shadow = menu_shadow_reference(actual.size, dark, density)
        # Exterior strips include top/bottom and corners, but exclude rim/body.
        points = [(x*density, y*density) for y in list(range(58, 79, 2))+list(range(281, 303, 2))
                  for x in range(42, 379, 5)]
        def shadow_error(mask):
            errors = []
            for point in points:
                alpha = mask.getpixel(point)/255*(.29 if dark else .39)
                errors.extend(abs(a-b*(1-alpha)) for a,b in zip(actual.getpixel(point), background.getpixel(point)))
            return sum(errors)/len(errors)
        metrics[f"{mode}_source_shadow_mae"] = shadow_error(shadow)
        metrics[f"{mode}_wrong_shadow_offset_mae"] = shadow_error(menu_shadow_reference(actual.size, dark, density, offset=0))
        metrics[f"{mode}_wrong_shadow_sigma_mae"] = shadow_error(menu_shadow_reference(actual.size, dark, density, sigma=2))
        assert metrics[f"{mode}_source_shadow_mae"] < 1.25
        assert metrics[f"{mode}_source_shadow_mae"] < metrics[f"{mode}_wrong_shadow_offset_mae"]*.65
        assert metrics[f"{mode}_source_shadow_mae"] < metrics[f"{mode}_wrong_shadow_sigma_mae"]*.5
        errors = []
        for x in range(90*density, 330*density, 7*density):
            for y in list(range(80*density, 83*density))+list(range(277*density, 280*density)):
                expected = menu_rim_pixel(references[mode], x, y, dark, density)
                errors.extend(abs(a-b) for a,b in zip(actual.getpixel((x,y)), expected))
        metrics[f"{mode}_straight_rim_mae"] = sum(errors)/len(errors)
        assert metrics[f"{mode}_straight_rim_mae"] < 1.25
    return metrics


def roi_checks(out):
    metrics = {}
    for mode in ROI_MODES:
        density = 2 if mode.endswith("hidpi") else 1
        background = Image.open(out / ("menu_background_hidpi.png" if density == 2
                                       else "menu_background.png")).convert("RGB")
        actual = Image.open(out / f"{mode}.png").convert("RGB")
        assert actual.size == background.size
        reference = menu_body_reference(background)
        reference.save(out / f"reference-{mode}.png")
        boxes = ([(22, 22, 178, 98), (622, 22, 778, 98),
                  (22, 302, 178, 378), (622, 302, 778, 378)]
                 if mode.startswith("menu_edges") else [(482, 195, 737, 351)])
        errors = [mean_delta(actual, reference, tuple(v*density for v in box))
                  for box in boxes]
        metrics[mode] = {"body_mae": errors}
        assert max(errors) < 1.25, (mode, errors, "edge/moving menu capture")
        # A distant vacated area must be freshly painted background; partial
        # blur caches must not preserve the menu from the previous frame.
        if mode.startswith("menu_move"):
            vacated = tuple(v*density for v in (22, 252, 198, 378))
            metrics[mode]["vacated_background_mae"] = mean_delta(actual, background, vacated)
            assert metrics[mode]["vacated_background_mae"] == 0
    return metrics


def compare_captures(before_path, after_path, modes, *, quantization=0):
    metrics = {}
    for mode in modes:
        before = Image.open(before_path / f"{mode}.png").convert("RGB")
        after = Image.open(after_path / f"{mode}.png").convert("RGB")
        assert before.size == after.size, (mode, before.size, after.size)
        delta = ImageChops.difference(before, after)
        error = mean_delta(before, after)
        maximum = max(high for _, high in delta.getextrema())
        changed = sum(any(pixel) for pixel in delta.getdata())
        fraction = changed / (delta.width * delta.height)
        metrics[mode] = {"mae": error, "maximum": maximum,
                         "changed_pixels": changed, "changed_fraction": fraction}
        # Exact ROI changes should have zero pixel difference. A separately
        # declared equivalent-kernel implementation may incur at most one
        # 8-bit unit when hardware bilinear interpolation combines taps.
        assert maximum <= quantization, (mode, error, maximum, fraction)
    return metrics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=PROJECT / "artifacts/glass-validation")
    parser.add_argument("--binary", type=Path, default=PROJECT / "target/debug/wacos-glass-check")
    parser.add_argument("--shell-baseline", type=Path, help="Optional same-GPU pre-change nine-scene images for bounded pixel regression")
    parser.add_argument("--existing-baseline", type=Path, help="Optional same-GPU pre-menu 20-scene captures")
    parser.add_argument("--menu-baseline", type=Path, help="Optional same-GPU 11-scene pre-ROI menu captures")
    parser.add_argument("--roi-reference-binary", type=Path,
                        help="Same harness compiled against the pre-ROI full-frame Gaussian, for four new-scene pixel comparisons")
    parser.add_argument("--menu-quantization", type=int, choices=(0, 1), default=0,
                        help="Explicit per-channel tolerance for menu kernel comparisons (default: exact)")
    args = parser.parse_args()
    out = args.output.resolve()
    for baseline in (args.shell_baseline, args.existing_baseline, args.menu_baseline):
        if baseline is not None and baseline.resolve() == out:
            parser.error("Baseline and output directories must differ; refusing to overwrite comparison evidence")
    out.mkdir(parents=True, exist_ok=True)
    binary = args.binary.resolve()
    modes = SHELL_MODES + NATIVE_MODES + ["mixed_shell"] + MENU_MODES + ROI_MODES
    result = {"passed": False, "scenes": modes}
    server = None
    reader = None
    try:
        with tempfile.TemporaryDirectory(prefix="wacos-glass-gpu-") as temporary:
            work = Path(temporary)
            frozen = work / "candidate"
            shutil.copy2(binary, frozen)
            result["binary_sha256"] = hashlib.sha256(frozen.read_bytes()).hexdigest()
            reference_binary = None
            if args.roi_reference_binary:
                reference_binary = work / "full-frame-reference"
                shutil.copy2(args.roi_reference_binary, reference_binary)
                result["roi_reference_binary_sha256"] = hashlib.sha256(reference_binary.read_bytes()).hexdigest()
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
                probe.bind(str(work / "probe"))
            for name in ("config", "data", "runtime"):
                (work / name).mkdir()
            (work / "runtime").chmod(0o700)
            reader, writer = os.pipe()
            with (out / "xvfb.log").open("w") as log:
                server = subprocess.Popen(["Xvfb", "-displayfd", str(writer), "-screen", "0", "1800x1000x24", "-nolisten", "tcp"],
                                          pass_fds=(writer,), stdout=log, stderr=log)
                os.close(writer)
                if not select.select([reader], [], [], 8)[0]:
                    raise RuntimeError("Private Xvfb startup timed out")
                number = os.read(reader, 64).decode().strip()
                assert number.isdigit() and int(number) != 0, f"Refusing display {number!r}"
                result["display"] = f":{number}"
                env = dict(os.environ, DISPLAY=f":{number}", XDG_SESSION_TYPE="x11", WINIT_UNIX_BACKEND="x11",
                           XDG_CONFIG_HOME=str(work / "config"), XDG_DATA_HOME=str(work / "data"),
                           XDG_RUNTIME_DIR=str(work / "runtime"), DBUS_SESSION_BUS_ADDRESS=f"unix:path={work / 'no-user-bus'}")
                env.pop("WAYLAND_DISPLAY", None)
                env.pop("XAUTHORITY", None)
                batches = [(frozen, modes, out)]
                if reference_binary:
                    batches.append((reference_binary, ROI_MODES, out / "full-frame-reference"))
                for executable, batch_modes, batch_output in batches:
                    batch_output.mkdir(exist_ok=True)
                    for mode in batch_modes:
                        destination = batch_output / f"{mode}.png"
                        destination.unlink(missing_ok=True)
                        started = time.monotonic()
                        run = subprocess.run([str(executable)], env=dict(env, GLASS_MODE=mode, GLASS_OUTPUT=str(destination)),
                                             text=True, capture_output=True, timeout=30)
                        (batch_output / f"{mode}.log").write_text(run.stdout + run.stderr)
                        assert run.returncode == 0 and "GPU render succeeded" in run.stdout and "GL-ERROR" not in run.stderr, run.stdout + run.stderr
                        with Image.open(destination) as captured:
                            captured.verify()
                        print(f"rendered {batch_output.name}/{mode} in {time.monotonic() - started:.2f}s", flush=True)
        result["shell"] = shell_checks(out)
        result["native"] = native_checks(out)
        result["menu"] = menu_checks(out)
        result["menu_roi"] = roi_checks(out)
        result["menu_quantization_tolerance"] = args.menu_quantization
        if args.roi_reference_binary:
            result["roi_full_frame_pixels"] = compare_captures(out / "full-frame-reference", out, ROI_MODES,
                                                               quantization=args.menu_quantization)
        if args.menu_baseline:
            result["menu_baseline"] = str(args.menu_baseline.resolve())
            result["menu_baseline_pixels"] = compare_captures(args.menu_baseline, out, MENU_MODES,
                                                               quantization=args.menu_quantization)
        if args.existing_baseline:
            result["existing_baseline"] = str(args.existing_baseline.resolve())
            result["existing_baseline_pixels"] = {}
            for mode in SHELL_MODES + NATIVE_MODES + ["mixed_shell"]:
                before = Image.open(args.existing_baseline / f"{mode}.png").convert("RGB")
                after = Image.open(out / f"{mode}.png").convert("RGB")
                delta = ImageChops.difference(before, after)
                error = mean_delta(before, after)
                maximum = max(high for _, high in delta.getextrema())
                changed = sum(any(pixel) for pixel in delta.getdata())
                fraction = changed / (delta.width * delta.height)
                result["existing_baseline_pixels"][mode] = {"mae": error, "maximum": maximum, "changed_pixels": changed, "changed_fraction": fraction}
                assert error < .001 and maximum <= 2 and fraction < .001, (mode, error, maximum, fraction)
        if args.shell_baseline:
            result["shell_baseline"] = str(args.shell_baseline.resolve())
            result["shell_baseline_pixels"] = {}
            for mode in SHELL_MODES:
                before = Image.open(args.shell_baseline / f"{mode}.png").convert("RGB")
                after = Image.open(out / f"{mode}.png").convert("RGB")
                error = mean_delta(before, after)
                delta = ImageChops.difference(before, after)
                maximum = max(high for _, high in delta.getextrema())
                changed = sum(any(pixel) for pixel in delta.getdata())
                fraction = changed / (delta.width * delta.height)
                result["shell_baseline_pixels"][mode] = {"mae": error, "maximum": maximum, "changed_pixels": changed, "changed_fraction": fraction}
                # Adding a shader branch can alter compiler rounding at rare
                # quantization/displacement boundaries. Preserve strict bounds
                # rather than calling sparse 1–2/255 changes pixel-identical.
                assert error < .001 and maximum <= 2 and fraction < .001, (mode, error, maximum, fraction)
        result["passed"] = True
        result["scope"] = "Real GPU output, actual application framebuffer capture, source-derived face/rim/shadow parameters and independent Pillow Gaussian/composition. Menu backdrop sigma16 physical is a Linux adapter, not an exact Windows HostBackdropBrush kernel. No claim of identical Direct2D BALANCED kernel, font rasterization or desktop capture."
    finally:
        stop_owned(server)
        if reader is not None:
            os.close(reader)
        (out / "metrics.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
