#!/usr/bin/env python3
"""Original-formula Genie pixel checks on a private Xvfb, never DISPLAY=:0."""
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

import numpy as np
from PIL import Image
from reference import render

PROJECT = Path(__file__).resolve().parents[2]
SCENES = ["background", "min_start", "min_early", "min_mid", "min_late", "min_end",
          "restore_start", "restore_early", "restore_mid", "restore_end", "upward",
          "hidpi_min_start", "hidpi_min_mid", "hidpi_min_late", "hidpi_restore_mid",
          "hidpi_restore_end", "clear", "error_prepare", "restore_reuse"]


def stop_owned(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=3)


def hashes():
    files = [PROJECT / "src/genie.rs", PROJECT / "src/genie_gl.rs", PROJECT / "src/motion.rs",
             *sorted((PROJECT / "src/shaders").glob("genie*")),
             *sorted(Path(__file__).parent.glob("*.py")), Path(__file__).parent / "harness.rs"]
    return {str(file.relative_to(PROJECT)): hashlib.sha256(file.read_bytes()).hexdigest()
            for file in files}


def error_stats(actual, expected, mask):
    delta = np.abs(actual.astype(np.int16) - expected.astype(np.int16))
    selected = delta[mask]
    if not len(selected):
        return {"pixels": 0, "max": None, "mae": None}
    largest = delta.max(axis=2)
    points = np.argwhere(mask & (largest == selected.max()))[:8]
    return {"pixels": int(mask.sum()), "max": int(selected.max()),
            "channel_max": selected.max(axis=0).tolist(),
            "mae": float(selected.mean()), "above_one": int((selected.max(axis=1) > 1).sum()),
            "hotspots": [{"xy": [int(x), int(y)], "actual": actual[y, x].tolist(),
                          "expected": expected[y, x].tolist()} for y, x in points]}


def background(metadata):
    width, height = metadata["canvas_size"]
    image = np.empty((height, width, 4), np.uint8)
    image[:] = metadata["background"]
    density = metadata["density"]
    image[round(8*density):round(20*density), round(8*density):round(20*density)] = [255, 0, 255, 255]
    return image


def checks(output, scenes, result):
    checks = result.setdefault("checks", [])
    metrics = result.setdefault("scenes", {})

    def check(name, passed, evidence):
        checks.append({"name": name, "passed": bool(passed), "evidence": evidence})

    for scene in scenes:
        metadata = json.loads((output / f"{scene}.json").read_text())
        actual = np.asarray(Image.open(output / f"{scene}.png").convert("RGBA"))
        source = np.asarray(Image.open(output / metadata["source"]).convert("RGBA"))
        expected_size = tuple(metadata["canvas_size"][::-1]) + (4,)
        check(f"{scene}: physical output size", actual.shape == expected_size,
              {"actual": actual.shape, "expected": expected_size})
        if actual.shape != expected_size:
            continue
        plain = background(metadata)
        if scene in ("background", "clear", "error_prepare", "min_end", "restore_start"):
            stats = error_stats(actual, plain, np.ones(actual.shape[:2], bool))
            metrics[scene] = {"background_identity": stats}
            check(f"{scene}: no stale snapshot and parent restored", stats["max"] == 0, stats)
            continue
        reference = render(metadata, source)
        expected = reference["rgba"]
        Image.fromarray(expected).save(output / f"reference-{scene}.png")
        stable = reference["stable_mask"].copy()
        outside = reference["outside_mask"].copy()
        density = metadata["density"]
        # Marker is drawn after the Genie callback, not part of the strip source.
        stable[round(7*density):round(21*density), round(7*density):round(21*density)] = False
        marker = actual[round(9*density):round(19*density), round(9*density):round(19*density)]
        check(f"{scene}: egui mesh remains on native parent", np.all(marker == [255, 0, 255, 255]), {})
        interior_error = error_stats(actual, expected, stable)
        outside_error = error_stats(actual, plain, outside)
        all_error = error_stats(actual, expected, np.ones(actual.shape[:2], bool))
        metrics[scene] = {"interior": interior_error, "outside": outside_error,
                          "whole_frame": all_error, "reference": reference["diagnostics"]}
        check(f"{scene}: independent source interior populated", interior_error["pixels"] > 50, interior_error)
        # Initial strict gate. Any violation is retained and investigated;
        # this is not an allowance for guessed DComposition edge semantics.
        check(f"{scene}: independent source interior <= 1 code", interior_error["max"] is not None and interior_error["max"] <= 1, interior_error)
        check(f"{scene}: outside projected source untouched", outside_error["max"] == 0, outside_error)
        # Source alpha endpoint identity covers vertical orientation, UV scale,
        # premultiplication, and the same-snapshot restore path without an oracle
        # tolerance larger than the renderer's independently observed roundoff.
        if scene == "restore_reuse" and "restore_end" in scenes:
            fresh = np.asarray(Image.open(output / "restore_end.png").convert("RGBA"))
            delta = error_stats(actual, fresh, np.ones(actual.shape[:2], bool))
            check("retargeted restore reuses the same pixels exactly", delta["max"] == 0, delta)
        if scene in ("min_mid", "min_late", "hidpi_min_late"):
            negatives = {}
            for wrong in ("no_lod", "no_rowavg", "no_overlap", "per_strip_global"):
                bad = render(metadata, source, mode=wrong)["rgba"]
                # A clip-overlap error specifically affects strip boundaries,
                # so excluding those boundaries would make this negative blind.
                negative_mask = ~outside if wrong == "no_overlap" else stable
                stats = error_stats(actual, bad, negative_mask)
                negatives[wrong] = stats
                Image.fromarray(bad).save(output / f"negative-{wrong}-{scene}.png")
            metrics[scene]["negative_controls"] = negatives
    # Each feature must be discriminated somewhere, rather than requiring an
    # irrelevant negative control to differ at an endpoint where it is inactive.
    for wrong in ("no_lod", "no_rowavg", "no_overlap", "per_strip_global"):
        values = [(scene, details["negative_controls"][wrong]) for scene, details in metrics.items()
                  if "negative_controls" in details and
                  (wrong != "per_strip_global" or 0 < details["reference"]["global_opacity"] < 1)]
        if values:
            evidence = {scene: stats for scene, stats in values}
            if wrong == "no_overlap":
                # A one-row seam occupies a small fraction of the whole image;
                # require a conspicuous localized deviation beyond the correct
                # reference's measured residual, rather than a global mean.
                discriminated = any(stats["max"] > metrics[scene]["whole_frame"]["max"] + 8
                                    and stats["above_one"] > 20 for scene, stats in values)
            else:
                discriminated = any(stats["mae"] is not None and stats["mae"] > 1 for _, stats in values)
            check(f"source feature discriminated: {wrong}", discriminated, evidence)
    result["passed"] = all(check["passed"] for check in checks)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=PROJECT / "target/debug/wacos-genie-check")
    parser.add_argument("--output", type=Path, default=PROJECT / "artifacts/genie-gpu-validation")
    parser.add_argument("--scenes", nargs="+", choices=SCENES, default=SCENES)
    parser.add_argument("--reuse-existing", action="store_true", help="Only inspect previously saved images; no display/renderer")
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    result = {"passed": False, "scope": "Owned-display Glow strip rendering; independent original-source mathematical oracle. No DWM/DirectComposition soft-edge pixel-parity claim.",
              "source_hashes": hashes(), "requested_scenes": args.scenes}
    server, reader = None, None
    try:
        if not args.reuse_existing:
            with tempfile.TemporaryDirectory(prefix="wacos-genie-gpu-") as temporary:
                work = Path(temporary)
                binary = work / "candidate"
                shutil.copy2(args.binary.resolve(), binary)
                result["binary_sha256"] = hashlib.sha256(binary.read_bytes()).hexdigest()
                for name in ("config", "data", "runtime", "cache"):
                    (work / name).mkdir()
                (work / "runtime").chmod(0o700)
                reader, writer = os.pipe()
                with (output / "xvfb.log").open("w") as log:
                    server = subprocess.Popen(["Xvfb", "-displayfd", str(writer), "-screen", "0", "1600x1100x24", "-nolisten", "tcp"],
                                              pass_fds=(writer,), stdout=log, stderr=log)
                    os.close(writer)
                    if not select.select([reader], [], [], 8)[0]:
                        raise RuntimeError("Private Xvfb did not report a display")
                    display = ":" + os.read(reader, 64).decode().strip()
                    if display in (":0", ":0.0", ":"):
                        raise RuntimeError("Refusing non-private display")
                    result["private_display"] = display
                    environment = os.environ.copy()
                    environment.pop("WAYLAND_DISPLAY", None)
                    environment.update(DISPLAY=display, XDG_SESSION_TYPE="x11", WINIT_UNIX_BACKEND="x11",
                        LIBGL_ALWAYS_SOFTWARE="1", WACOS_PRIVATE_GPU_TEST="1", XDG_CONFIG_HOME=str(work/"config"),
                        XDG_DATA_HOME=str(work/"data"), XDG_CACHE_HOME=str(work/"cache"), XDG_RUNTIME_DIR=str(work/"runtime"),
                        GENIE_OUTPUT_DIR=str(output))
                    for scene in args.scenes:
                        started = time.monotonic()
                        run = subprocess.run([str(binary)], env={**environment, "GENIE_MODE": scene},
                                             text=True, capture_output=True, timeout=45)
                        (output / f"{scene}.log").write_text(run.stdout + run.stderr)
                        if run.returncode or "GENIE_GPU_OK" not in run.stdout or "GENIE_DESTROY_OK" not in run.stdout:
                            raise RuntimeError(f"GPU scene {scene} failed: {run.stdout}\n{run.stderr}")
                        with Image.open(output / f"{scene}.png") as image:
                            image.verify()
                        print(f"rendered {scene} in {time.monotonic()-started:.2f}s", flush=True)
                stop_owned(server)
                server = None
        checks(output, args.scenes, result)
    except Exception as error:
        result["error"] = str(error)
        raise
    finally:
        stop_owned(server)
        if reader is not None:
            os.close(reader)
        destination = "metrics-reanalysis.json" if args.reuse_existing else "metrics.json"
        (output / destination).write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps({"passed": result["passed"], "checks": len(result["checks"]),
                      "failed": [entry["name"] for entry in result["checks"] if not entry["passed"]]}, indent=2))
    if not result["passed"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
