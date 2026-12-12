#!/usr/bin/env python3
"""Run the real GIO restore backend in an isolated filesystem and session bus.

Build first (separately): cargo test --offline --lib --no-run
Then: python3 tests/finder_trash_restore.py --test-binary target/debug/deps/...
No host HOME, temporary directory, session bus or mounted volume is exposed.
The same sandbox_command helper is used by the separate native UI fixture.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

REQUIRED_CHECKS = {
    "regular_unicode_bytes", "non_utf8_bytes", "directory_tree", "symlink",
    "dangling_symlink", "native_inode_and_trash_removal",
    "existing_target_preserves_both", "dangling_target_conflict",
    "duplicate_selection_preflight", "duplicate_destination_preflight",
    "missing_parent_no_creation", "all_preflight_before_mutation",
    "late_conflict_partial_completion",
    "undo_latest_version", "undo_partial_expired", "undo_all_expired",
    "undo_collision_preserves_both", "undo_exact_case_and_non_utf8_originals",
    "undo_reused_uri_original_path_guard",
}


def sandbox_command(
    fixture: Path,
    command: list[str],
    extra_ro_binds: list[tuple[str, str]] | tuple = (),
) -> list[str]:
    """Return bwrap + private dbus-run-session; every command path is internal.

    Only fixture is writable. Extra mounts must be explicit read-only assets;
    callers must never supply a user's home or a volume containing real Trash.
    A network namespace is not required (and is unavailable on this executor).
    """
    fixture = fixture.resolve()
    for name in ("home", "data", "config", "cache", "runtime", "originals"):
        (fixture / name).mkdir(parents=True, exist_ok=True)
    (fixture / "runtime").chmod(0o700)
    (fixture / "session.conf").write_text("""<!DOCTYPE busconfig PUBLIC
 "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:tmpdir=/fixture/runtime</listen>
<servicedir>/usr/share/dbus-1/services</servicedir>
<policy context="default"><allow send_destination="*"/>
<allow receive_sender="*"/><allow own="*"/></policy></busconfig>
""")
    argv = [
        "bwrap", "--unshare-user", "--unshare-pid", "--die-with-parent",
        "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
        "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp",
        "--tmpfs", "/run", "--bind", str(fixture), "/fixture",
        "--dir", "/etc",
    ]
    # Debian's BLAS/LAPACK libraries resolve through /etc/alternatives into
    # /usr. Preserve those read-only library links for native image analysis.
    for name in ("ld.so.cache", "nsswitch.conf", "passwd", "group", "machine-id", "fonts", "alternatives"):
        path = Path("/etc") / name
        if path.exists():
            argv += ["--ro-bind", str(path), str(path)]
    for source, destination in extra_ro_binds:
        argv += ["--ro-bind", str(source), str(destination)]
    env = {
        "HOME": "/fixture/home", "XDG_DATA_HOME": "/fixture/data",
        "XDG_CONFIG_HOME": "/fixture/config", "XDG_CACHE_HOME": "/fixture/cache",
        "XDG_RUNTIME_DIR": "/fixture/runtime", "XDG_DATA_DIRS": "/usr/share",
        "GIO_USE_VFS": "gvfs", "GIO_USE_VOLUME_MONITOR": "unix",
        "DBUS_SYSTEM_BUS_ADDRESS": "unix:path=/run/no-system-bus",
        "WACOS_TRASH_TEST_ROOT": "/fixture", "LC_ALL": "C.UTF-8",
        "PATH": "/usr/bin:/bin",
    }
    argv += ["--clearenv"]
    for key, value in env.items():
        argv += ["--setenv", key, value]
    argv += ["--chdir", "/fixture", "/usr/bin/dbus-run-session",
             "--config-file=/fixture/session.conf", "--", *command]
    return argv


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, default=Path("artifacts/finder-trash-restore"))
    args = parser.parse_args()
    binary = args.test_binary.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    fixture = Path(tempfile.mkdtemp(prefix="run-", dir=args.output.resolve()))
    shutil.copy2(binary, fixture / "restore-test")
    (fixture / "inside.py").write_text('''import subprocess, sys
subprocess.run(["gio", "--version"], check=True)
subprocess.run(["/usr/libexec/gvfsd", "--version"], check=True)
subprocess.run(["gio", "mount", "trash:///"], check=True)
sys.exit(subprocess.run(["/fixture/restore-test", "--exact",
    "finder_model::tests::private_gio_trash_restore", "--ignored", "--nocapture"]).returncode)
''')
    argv = sandbox_command(fixture, ["/usr/bin/python3", "/fixture/inside.py"])
    started = time.monotonic()
    result = subprocess.run(argv, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            text=True, timeout=90)
    (fixture / "run.log").write_text(result.stdout)
    cases_path = fixture / "cases.json"
    cases = json.loads(cases_path.read_text()) if cases_path.exists() else {}
    ran_one = ("test result: ok. 1 passed; 0 failed; 0 ignored" in result.stdout
               and "finder_model::tests::private_gio_trash_restore ... ok" in result.stdout)
    passed = (result.returncode == 0 and ran_one and cases.get("passed") is True
              and set(cases.get("checks", [])) == REQUIRED_CHECKS)
    metadata = {
        "passed": passed, "executed_exactly_one_test": ran_one,
        "exit_code": result.returncode, "duration_seconds": time.monotonic() - started,
        "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "model_sha256": hashlib.sha256((Path(__file__).resolve().parents[1] /
                                        "src/finder_model.rs").read_bytes()).hexdigest(),
        "command": argv, "fixture": str(fixture), "cases": cases,
        "cases_sha256": hashlib.sha256(cases_path.read_bytes()).hexdigest() if cases_path.exists() else None,
    }
    (fixture / "results.json").write_text(json.dumps(metadata, indent=2) + "\n")
    print(json.dumps(metadata, indent=2))
    if not passed:
        print(result.stdout)
        raise SystemExit(result.returncode or 1)


if __name__ == "__main__":
    main()
