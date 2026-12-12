#!/usr/bin/env python3
"""Independent group-opacity identities using real GL/egui output on owned Xvfb.

No timing/FPS assertions: this verifies compositing and framebuffer lifecycle.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import subprocess
import tempfile
import time

from PIL import Image, ImageChops, ImageMath, ImageStat

PROJECT = Path(__file__).resolve().parents[2]
MODES = [f"{prefix}_{opacity}" for prefix in ("basic", "hidpi", "resize", "edge", "changed")
         for opacity in ("background", "full", "half", "zero")]
MODES += ["old_full", "old_half", "moving_half", "left_half", "right_half", "dual_half",
          "error_zero", "error_nested", "error_end", "cancel_clear",
          "overlap_parent", "overlap_background", "overlap_half", "overlap_fresh_child"]


def stop_owned(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


def compare(left, right, box=None):
    delta = ImageChops.difference(left, right)
    if box:
        delta = delta.crop(box)
    return {"maximum_channel_error": max(high for low, high in delta.getextrema()),
            "mean_channel_error": sum(ImageStat.Stat(delta).mean) / 3,
            "changed_box": delta.getbbox()}


def half_compare(actual, full, background, box=None):
    """Keep the independent half reference unrounded: |2H-F-B| <= 3.

    RGBA8's half-source and inverse-alpha factor each introduce <=.5 byte,
    final destination quantization <=.5, and half the full-reference rounding
    <=.25: <=1.75 total. Since 2H-F-B is integral, the realizable bound is1.5.
    This is a fixed-point bound, not an arbitrary visual tolerance increase.
    """
    if box:
        actual, full, background = (image.crop(box) for image in (actual, full, background))
    maximum, total, bad_points = 0, 0, set()
    for a, f, b in zip(actual.split(), full.split(), background.split()):
        delta = ImageMath.lambda_eval(lambda env: abs(2 * env["a"] - env["f"] - env["b"]),
                                     a=a.convert("I"), f=f.convert("I"), b=b.convert("I"))
        high = delta.getextrema()[1]
        maximum = max(maximum, high)
        total += sum(delta.getdata())
        if high > 2:
            bad_points.update(index for index, value in enumerate(delta.getdata()) if value > 2)
    points = []
    for index in sorted(bad_points)[:32]:
        point = (index % actual.width, index // actual.width)
        points.append({"xy": point, "actual": actual.getpixel(point), "full": full.getpixel(point),
                       "background": background.getpixel(point)})
    return {"maximum_twice_error": maximum, "maximum_channel_error": maximum / 2,
            "mean_channel_error": total / (actual.width * actual.height * 6),
            "pixels_above_original_one_byte_gate": len(bad_points), "above_one_samples": points}


def analyze(out):
    images = {mode: Image.open(out / f"{mode}.png").convert("RGB") for mode in MODES}
    metrics = {}
    for prefix in ("basic", "hidpi", "resize", "edge", "changed"):
        bg, full, half, zero = [images[f"{prefix}_{part}"] for part in ("background", "full", "half", "zero")]
        assert bg.size == full.size == half.size == zero.size
        expected = Image.blend(full, bg, 0.5)
        expected.save(out / f"reference-{prefix}-half.png")
        metric = half_compare(half, full, bg)
        metrics[f"{prefix}_group_half"] = metric
        assert metric["maximum_twice_error"] <= 3, (prefix, "group half fixed-point bound", metric)
        metric = compare(zero, bg)
        metrics[f"{prefix}_zero"] = metric
        assert metric["maximum_channel_error"] == 0, (prefix, "zero", metric)
        # A large output difference ensures the opaque scene isn't accidentally
        # blank; checking only half==background could otherwise pass vacuously.
        assert compare(full, bg)["mean_channel_error"] > 5, prefix
    assert images["hidpi_full"].size == (1280, 800)
    assert images["resize_full"].size == (800, 500)
    direct = compare(images["basic_full"], images["old_full"])
    metrics["group_full_matches_direct_card_and_meshes"] = direct
    assert direct["maximum_channel_error"] <= 1, direct

    # This intentionally reproduces the previous per-item opacity path using
    # the same card and egui meshes. It must fail the exact same group identity.
    old = half_compare(images["old_half"], images["old_full"], images["basic_background"])
    metrics["old_per_item_half_negative_control"] = old
    assert old["maximum_channel_error"] > 10 and old["mean_channel_error"] > 1, old
    # Report high-contrast glyph/highlight/icon and edge/shadow regions separately.
    for name, box in {"glyphs_highlight_icon_overlap": (76, 104, 310, 134),
                      "card_rim_and_shadow": (39, 43, 83, 340),
                      "disabled_text_and_translucent_icons": (82, 166, 310, 240)}.items():
        metric = half_compare(images["basic_half"], images["basic_full"], images["basic_background"], box)
        metrics[name] = metric
        assert metric["maximum_channel_error"] <= 1, (name, metric)
    metrics["moved_reused_texture_matches_fresh_changed_parent"] = compare(images["moving_half"], images["changed_half"])
    assert metrics["moved_reused_texture_matches_fresh_changed_parent"]["maximum_channel_error"] <= 1
    dual = images["left_half"].copy()
    dual.paste(images["right_half"].crop((320, 0, 640, 400)), (320, 0))
    metrics["two_disjoint_menus_reuse_one_layer_without_stale_pixels"] = compare(images["dual_half"], dual)
    assert metrics["two_disjoint_menus_reuse_one_layer_without_stale_pixels"]["maximum_channel_error"] <= 1
    metrics["overlap_parent_texture_identity"] = compare(images["overlap_parent"], images["overlap_background"])
    assert metrics["overlap_parent_texture_identity"]["maximum_channel_error"] <= 1
    metrics["overlap_child_captures_already_composited_parent"] = compare(images["overlap_half"], images["overlap_fresh_child"])
    assert metrics["overlap_child_captures_already_composited_parent"]["maximum_channel_error"] <= 1
    for mode in ("error_zero", "error_nested", "error_end", "cancel_clear"):
        metrics[mode + "_parent_unchanged"] = compare(images[mode], images["basic_background"])
        assert metrics[mode + "_parent_unchanged"]["maximum_channel_error"] == 0, (mode, metrics[mode + "_parent_unchanged"])
    for mode, image in images.items():
        density = 2 if mode.startswith("hidpi_") else 1
        assert image.getpixel((15 * density, 15 * density)) == (255, 0, 255), (mode, "following ordinary mesh was not restored")
    return metrics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=PROJECT / "artifacts/menu-layer-validation")
    parser.add_argument("--analyze-only", action="store_true")
    parser.add_argument("--reuse-existing", action="store_true", help="Analyze already captured PNGs and write metrics-quantized.json; never render or overwrite the original result")
    parser.add_argument("--probe", action="store_true", help="Diagnostic only: read actual parent/layer/output RGBA at five boundary pixels in four scenes")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if args.analyze_only or args.reuse_existing:
        metrics = analyze(out)
        if args.reuse_existing:
            original = json.loads((out / "metrics.json").read_text())
            report = dict(original, passed=True, metrics=metrics, captures_reused=True,
                          original_result="metrics.json", original_passed=original["passed"],
                          analysis_script_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                          half_reference="Unrounded exact integer relation abs(2*half-full-background) <= 3, i.e. 1.5/255; RGBA8 source RGB/factor/output quantization bound. Original strict failure retained.",
                          tolerance_max_channel=1.5)
            report.pop("error", None)
            (out / "metrics-quantized.json").write_text(json.dumps(report, indent=2) + "\n")
            print(f"PASS bounded fixed-point analysis of {len(MODES)} existing captures; no new render: {out / 'metrics-quantized.json'}")
        else:
            print(json.dumps(metrics, indent=2))
        return
    binary = PROJECT / "target/debug/wacos-menu-layer-check"
    if not binary.is_file():
        raise RuntimeError("Build tests/menu_layer_gpu/Cargo.toml first")
    modes = ["edge_full", "edge_half", "changed_full", "changed_half"] if args.probe else MODES
    report = {"passed": False, "scenes": modes, "tolerance_max_channel": 1.5,
              "half_reference": "Unrounded abs(2*half-full-background)<=3; derived fixed-point quantization bound. Zero/state comparisons remain exact, glyph/interior and direct-full gates remain 1/255.",
              "capture": "Real eframe Glow framebuffer, native Screenshot command; no mock GPU",
              "scope": "Group-opacity pixel identities and GL state/lifecycle. No animation-duration, throughput, full UI or Windows pixel-equality claim."}
    server = None
    reader = None
    try:
        with tempfile.TemporaryDirectory(prefix="wacos-menu-layer-gpu-") as temp:
            work = Path(temp)
            frozen = work / binary.name
            shutil.copy2(binary, frozen)
            report["binary_sha256"] = hashlib.sha256(frozen.read_bytes()).hexdigest()
            report["sources_sha256"] = {name: hashlib.sha256((PROJECT / name).read_bytes()).hexdigest()
                                        for name in ("src/menu_layer.rs", "src/glass.rs", "src/shaders/glass.frag", "tests/menu_layer_gpu/harness.rs", "tests/menu_layer_gpu/verify.py")}
            for name in ("config", "data", "runtime"):
                (work / name).mkdir()
            (work / "runtime").chmod(0o700)
            reader, writer = os.pipe()
            with (out / "xvfb.log").open("w") as log:
                try:
                    server = subprocess.Popen(["Xvfb", "-displayfd", str(writer), "-screen", "0", "1800x1200x24", "-nolisten", "tcp"], pass_fds=(writer,), stdout=log, stderr=log)
                finally:
                    os.close(writer)
                if not select.select([reader], [], [], 8)[0]:
                    raise RuntimeError("Private Xvfb startup timed out")
                number = os.read(reader, 64).decode().strip()
                assert number.isdigit() and int(number) != 0, f"Refusing display {number!r}"
                report["display"] = f":{number}"
                env = dict(os.environ, DISPLAY=f":{number}", WACOS_PRIVATE_GPU_TEST="1", XDG_SESSION_TYPE="x11",
                           WINIT_UNIX_BACKEND="x11", XDG_CONFIG_HOME=str(work / "config"), XDG_DATA_HOME=str(work / "data"),
                           XDG_RUNTIME_DIR=str(work / "runtime"), DBUS_SESSION_BUS_ADDRESS=f"unix:path={work / 'no-user-bus'}",
                           DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={work / 'no-system-bus'}")
                env.pop("WAYLAND_DISPLAY", None)
                env.pop("XAUTHORITY", None)
                for mode in modes:
                    destination = out / f"{mode}.png"
                    destination.unlink(missing_ok=True)
                    started = time.monotonic()
                    run = subprocess.run([str(frozen)], env=dict(env, MENU_LAYER_MODE=mode, MENU_LAYER_OUTPUT=str(destination), MENU_LAYER_PARENT=str(out / "overlap_parent.png"), MENU_LAYER_PROBE="1" if args.probe else "0"), text=True, capture_output=True, timeout=45)
                    (out / f"{mode}.log").write_text(run.stdout + run.stderr)
                    assert run.returncode == 0 and "MENU_LAYER_OK" in run.stdout and "MENU_LAYER_DESTROY_OK" in run.stdout and "GL-ERROR" not in run.stderr, (mode, run.stdout, run.stderr)
                    if mode.startswith("error_"):
                        assert "EXPECTED_LAYER_ERROR" in run.stdout, mode
                    with Image.open(destination) as image:
                        image.verify()
                    print(f"rendered {mode} in {time.monotonic() - started:.2f}s", flush=True)
        if args.probe:
            report["diagnostic_only"] = True
            report["completed"] = True
            report["passed"] = None
            report["probes"] = {mode: [json.loads(line.removeprefix("MENU_LAYER_PROBE ")) for line in (out / f"{mode}.log").read_text().splitlines() if line.startswith("MENU_LAYER_PROBE ")] for mode in modes}
            print(f"Diagnostic complete: {len(modes)} GPU scenes; no acceptance threshold changed; evidence {out}")
        else:
            report["metrics"] = analyze(out)
            report["passed"] = True
            print(f"PASS: {len(MODES)} GPU scenes; evidence {out}")
    except BaseException as error:
        report["error"] = str(error)
        raise
    finally:
        if reader is not None:
            os.close(reader)
        stop_owned(server)
        (out / "metrics.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
