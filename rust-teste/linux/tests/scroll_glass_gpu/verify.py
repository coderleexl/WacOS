#!/usr/bin/env python3
"""Compare actual GPU scene composition with an independent pixel reference.

Build the sibling standalone manifest first. This script owns a private Xvfb;
it never uses DISPLAY=:0, the user session bus, or existing preview windows.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import tempfile
import time

from PIL import Image, ImageChops, ImageFilter, ImageStat


def mean_delta(left, right, box=None):
    delta = ImageChops.difference(left, right)
    if box:
        delta = delta.crop(box)
    return sum(ImageStat.Stat(delta).mean) / 3


def sharp_alpha(t):
    return min(1.0, max(0.0, (t - .55) / .45))


def blur_alpha(t):
    if not 0 <= t < 1:
        return 0.0
    return .30 + .55 * t / .6 if t < .6 else .85 * (1 - t) / .4


def fade_alpha(t, opacity=.9):
    if not 0 <= t < 1:
        return 0.0
    return opacity * (1 - .15 * t / .5) if t < .5 else opacity * .85 * (1 - t) / .5


def mirror_blur(source, sigma):
    # D2D HARD mode preserves the output extent but mirrors the *input* at
    # the full scene boundary (not at the narrower compositing area).
    pad = int(4 * sigma + 1)
    vertical = Image.new("RGB", (source.width, source.height + 2 * pad))
    vertical.paste(source, (0, pad))
    vertical.paste(source.crop((0, 0, source.width, pad)).transpose(Image.Transpose.FLIP_TOP_BOTTOM), (0, 0))
    vertical.paste(source.crop((0, source.height - pad, source.width, source.height)).transpose(Image.Transpose.FLIP_TOP_BOTTOM), (0, pad + source.height))
    padded = Image.new("RGB", (source.width + 2 * pad, vertical.height))
    padded.paste(vertical, (pad, 0))
    padded.paste(vertical.crop((0, 0, pad, vertical.height)).transpose(Image.Transpose.FLIP_LEFT_RIGHT), (0, 0))
    padded.paste(vertical.crop((source.width - pad, 0, source.width, vertical.height)).transpose(Image.Transpose.FLIP_LEFT_RIGHT), (pad + source.width, 0))
    return padded.filter(ImageFilter.GaussianBlur(sigma)).crop((pad, pad, source.width + pad, source.height + pad))


def reference(source, parent, density=1, no_fade=False, edge=False, mirrored=True):
    """Source-order premultiplied source-over, opaque scene, source sigma 12 DIP.

    Pillow's independent Gaussian approximation is deliberately not a copy of
    the product shader. Small kernel/rasterization rounding differences are
    allowed; missing source blur, wrong mask/DPI/order fail by a wide margin.
    """
    result = parent.copy()
    blurred = mirror_blur(source, 12 * density) if mirrored else source.filter(ImageFilter.GaussianBlur(12 * density))
    width, height = source.size
    src, bg, blur, out = source.load(), parent.load(), blurred.load(), result.load()
    inset = 0 if edge else 40
    for y in range(inset * density, height - inset * density):
        t = ((y + .5) / density - inset) / 62
        sa, ba, fa = sharp_alpha(t), blur_alpha(t), fade_alpha(t, 0 if no_fade else .9)
        for x in range(inset * density, width - inset * density):
            out[x, y] = tuple(round(((src[x, y][c] * sa + bg[x, y][c] * (1 - sa)) * (1 - ba)
                                     + blur[x, y][c] * ba) * (1 - fa)
                                    + (0.87, .88, .90)[c] * 255 * fa) for c in range(3))
    if edge:
        result.paste((255, 0, 255), (8, 8, 28, 28))
    return result


def horizontal_energy(image, box):
    crop = image.crop(box)
    shifted = crop.crop((1, 0, crop.width, crop.height))
    rest = crop.crop((0, 0, crop.width - 1, crop.height))
    return mean_delta(shifted, rest)


def stop_owned(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


def main():
    project = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=project / "artifacts/scroll-glass-validation")
    parser.add_argument("--binary", type=Path, default=project / "target/debug/wacos-scroll-glass-check")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    binary = args.binary.resolve()
    if not binary.exists():
        raise RuntimeError("Build tests/scroll_glass_gpu/Cargo.toml first")
    modes = ["source", "background_a", "background_b", "nomask", "full", "no_fade",
             "parent_changed", "scroll", "scroll_source", "hidpi", "hidpi_source",
             "hidpi_background_a", "resized", "resized_source", "resized_background_a",
             "rounded", "dual", "edge", "rapid", "error_invalid_slot"]
    server = None
    reader = None
    result = {"passed": False, "scenes": modes, "capture": "eframe native Screenshot / actual GPU framebuffer"}
    try:
        with tempfile.TemporaryDirectory(prefix="wacos-scroll-gpu-") as temp:
            work = Path(temp)
            frozen = work / binary.name
            shutil.copy2(binary, frozen)
            with frozen.open("rb") as stream:
                result["binary_sha256"] = hashlib.file_digest(stream, "sha256").hexdigest()
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
                probe.bind(str(work / "probe"))
            for name in ("config", "data", "runtime"):
                (work / name).mkdir()
            (work / "runtime").chmod(0o700)
            reader, writer = os.pipe()
            with (out / "xvfb.log").open("w") as log:
                server = subprocess.Popen(["Xvfb", "-displayfd", str(writer), "-screen", "0", "1800x1200x24", "-nolisten", "tcp"],
                                          pass_fds=(writer,), stdout=log, stderr=log)
                os.close(writer)
                if not select.select([reader], [], [], 8)[0]:
                    raise RuntimeError("Private Xvfb startup timed out")
                number = os.read(reader, 64).decode().strip()
                assert number.isdigit() and int(number) != 0, f"Refusing display {number!r}"
                result["display"] = f":{number}"
                env = dict(os.environ, DISPLAY=f":{number}", WACOS_PRIVATE_GPU_TEST="1", XDG_SESSION_TYPE="x11",
                           WINIT_UNIX_BACKEND="x11", XDG_CONFIG_HOME=str(work / "config"), XDG_DATA_HOME=str(work / "data"),
                           XDG_RUNTIME_DIR=str(work / "runtime"), DBUS_SESSION_BUS_ADDRESS=f"unix:path={work / 'no-user-bus'}")
                env.pop("WAYLAND_DISPLAY", None)
                env.pop("XAUTHORITY", None)
                for mode in modes:
                    destination = out / f"{mode}.png"
                    destination.unlink(missing_ok=True)
                    current = dict(env, SCROLL_GLASS_MODE=mode, SCROLL_GLASS_OUTPUT=str(destination))
                    started = time.monotonic()
                    run = subprocess.run([str(frozen)], env=current, text=True, capture_output=True, timeout=40)
                    (out / f"{mode}.log").write_text(run.stdout + run.stderr)
                    assert run.returncode == 0 and "SCROLL_GPU_OK" in run.stdout and "GL-ERROR" not in run.stderr, run.stdout + run.stderr
                    if mode == "error_invalid_slot":
                        assert "EXPECTED_SCENE_ERROR" in run.stdout, run.stdout
                    with Image.open(destination) as captured:
                        captured.verify()
                    print(f"rendered {mode} in {time.monotonic() - started:.2f}s", flush=True)
        images = {name: Image.open(out / f"{name}.png").convert("RGB") for name in modes}
        metrics = {}
        for actual, source, parent, density in [
            ("full", "source", "background_a", 1),
            ("no_fade", "source", "background_a", 1),
            ("parent_changed", "source", "background_b", 1),
            ("scroll", "scroll_source", "background_a", 1),
            ("hidpi", "hidpi_source", "hidpi_background_a", 2),
            ("resized", "resized_source", "resized_background_a", 1),
            ("edge", "source", "background_a", 1),
        ]:
            expected = reference(images[source], images[parent], density, actual in ("no_fade", "edge"), actual == "edge")
            expected.save(out / f"reference-{actual}.png")
            width, height = expected.size
            band_box = (0, 0, width, 62) if actual == "edge" else (45 * density, 40 * density, width - 45 * density, 102 * density)
            metrics[f"{actual}_cpu_reference_mae"] = mean_delta(images[actual], expected, band_box)
            assert metrics[f"{actual}_cpu_reference_mae"] < 3.0, (actual, metrics)
            interior = (45 * density, 103 * density, width - 45 * density, height - 41 * density)
            metrics[f"{actual}_clear_content_mae"] = mean_delta(images[actual], images[source], interior)
            assert metrics[f"{actual}_clear_content_mae"] < .05, (actual, metrics)
            # The bottom is intentionally sharp: upstream has no bottom mask.
            bottom = (45 * density, height - 48 * density, width - 45 * density, height - 41 * density)
            assert mean_delta(images[actual], images[source], bottom) < .05
            if actual != "edge":
                for point in [(30 * density, 100 * density), (width - 30 * density, 150 * density), (100 * density, height - 30 * density)]:
                    assert images[actual].getpixel(point) == images[parent].getpixel(point), (actual, point)
            assert images[actual].getpixel((15 * density, 15 * density)) == (255, 0, 255), "GL state not restored before egui foreground"
        metrics["nomask_matches_source"] = mean_delta(images["nomask"], images["source"], (40, 40, 600, 360))
        assert metrics["nomask_matches_source"] < .05
        sharp_energy = horizontal_energy(images["nomask"], (80, 66, 250, 74))
        blurred_energy = horizontal_energy(images["no_fade"], (80, 66, 250, 74))
        metrics["stripe_energy_sharp"] = sharp_energy
        metrics["stripe_energy_edge"] = blurred_energy
        assert sharp_energy > 40 and blurred_energy < sharp_energy * .35, metrics
        # Known parent coefficient cancels source content, even though the edge
        # is correctly translucent. A wallpaper blur cannot satisfy this.
        residual = []
        a, b = images["full"], images["parent_changed"]
        ba, bb = images["background_a"], images["background_b"]
        for y in range(42, 101):
            t = (y + .5 - 40) / 62
            coefficient = (1 - sharp_alpha(t)) * (1 - blur_alpha(t)) * (1 - fade_alpha(t))
            for x in range(70, 570, 3):
                for c in range(3):
                    residual.append(abs((b.getpixel((x, y))[c] - a.getpixel((x, y))[c])
                                        - coefficient * (bb.getpixel((x, y))[c] - ba.getpixel((x, y))[c])))
        metrics["parent_change_content_residual"] = sum(residual) / len(residual)
        assert metrics["parent_change_content_residual"] < 1.2, metrics
        metrics["scroll_changes_edge"] = mean_delta(images["full"], images["scroll"], (60, 40, 580, 102))
        assert metrics["scroll_changes_edge"] > .5, metrics
        assert images["hidpi"].size == (1280, 800)
        assert images["resized"].size == (800, 500)
        metrics["rapid_resize_scroll_returns_exact_scene"] = mean_delta(images["full"], images["rapid"])
        assert metrics["rapid_resize_scroll_returns_exact_scene"] < .05, metrics
        assert mean_delta(images["dual"], images["full"], (40, 40, 300, 360)) < .05
        assert mean_delta(images["dual"], images["scroll"], (340, 40, 600, 360)) < .05
        for point in [(40, 40), (599, 40), (40, 359), (599, 359)]:
            assert images["rounded"].getpixel(point) == images["background_a"].getpixel(point), point
        assert mean_delta(images["rounded"], images["full"], (70, 40, 570, 360)) < .05
        edge_mirror = reference(images["source"], images["background_a"], no_fade=True, edge=True)
        edge_clamp = reference(images["source"], images["background_a"], no_fade=True, edge=True, mirrored=False)
        metrics["hard_border_mirror_top12_mae"] = mean_delta(images["edge"], edge_mirror, (60, 0, 590, 12))
        metrics["incorrect_clamp_top12_mae"] = mean_delta(images["edge"], edge_clamp, (60, 0, 590, 12))
        assert metrics["incorrect_clamp_top12_mae"] > metrics["hard_border_mirror_top12_mae"] * 3
        error_expected = images["background_a"].copy()
        error_expected.paste((255, 0, 255), (100, 100, 130, 130))
        error_expected.paste((255, 0, 255), (8, 8, 28, 28))
        metrics["invalid_slot_preserves_native_framebuffer"] = mean_delta(images["error_invalid_slot"], error_expected)
        assert metrics["invalid_slot_preserves_native_framebuffer"] == 0.0, metrics
        result.update(passed=True, metrics=metrics, source_scope="Actual rendered scroll content, not wallpaper; top-only source masks, sigma12, full source-order composition; no claim of Direct2D screenshot parity.")
    except Exception as error:
        result["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        stop_owned(server)
        if reader is not None:
            os.close(reader)
        (out / "metrics.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
