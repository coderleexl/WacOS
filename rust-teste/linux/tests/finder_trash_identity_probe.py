#!/usr/bin/env python3
"""Private GVfs identity feasibility probe; never accesses the user's Trash."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time


def inside() -> None:
    import gi
    gi.require_version("Gio", "2.0")
    from gi.repository import Gio

    assert os.environ["WACOS_TRASH_TEST_ROOT"] == "/fixture"
    assert os.environ["HOME"] == "/fixture/home"
    assert os.environ["GIO_USE_VFS"] == "gvfs"
    subprocess.run(["gio", "mount", "trash:///"], check=True)
    keys = ["id::file", "id::filesystem", "unix::device", "unix::inode",
            "standard::type", "standard::is-symlink", "trash::orig-path",
            "standard::target-uri", "time::changed", "time::changed-usec",
            "trash::deletion-date"]
    attrs = ",".join(keys + ["standard::name"])
    flags = Gio.FileQueryInfoFlags.NOFOLLOW_SYMLINKS
    root = Gio.File.new_for_uri("trash:///")

    def inspect(file):
        info = file.query_info(attrs, flags, None)
        return {"uri": file.get_uri(), "attributes": {
            key: {"type": info.get_attribute_type(key).value_nick,
                  "value": info.get_attribute_as_string(key)}
            for key in keys if info.has_attribute(key)}}

    def entries():
        result = []
        enumerator = root.enumerate_children(attrs, flags, None)
        while (info := enumerator.next_file(None)) is not None:
            result.append(inspect(root.get_child(info.get_name())))
        enumerator.close(None)
        return result

    assert not entries()
    records = []

    def move(path):
        before = inspect(Gio.File.new_for_path(str(path)))
        old = {entry["uri"] for entry in entries()}
        Gio.File.new_for_path(str(path)).trash(None)
        new = [entry for entry in entries() if entry["uri"] not in old]
        assert len(new) == 1, new
        after = new[0]
        assert after["attributes"]["trash::orig-path"]["value"] == str(path)
        report = {"source": before, "trash": after, "preserved": {
            key: before["attributes"].get(key) == after["attributes"].get(key)
            for key in keys[:4]}}
        records.append(report)
        return report

    base = Path("/fixture/originals")
    file = base / "regular"
    file.write_bytes(b"payload")
    directory = base / "directory"
    directory.mkdir()
    (directory / "child").write_bytes(b"nested")
    normal = base / "symlink"
    normal.symlink_to("regular")
    dangling = base / "dangling"
    dangling.symlink_to("missing")
    # Inspect links while the regular target still exists.
    for path in (normal, dangling, directory, file):
        move(path)

    same = base / "same-path"
    same.write_bytes(b"version1")
    first = move(same)
    same.write_bytes(b"version2")
    second = move(same)
    assert first["trash"]["uri"] != second["trash"]["uri"]
    same_path = {
        "uris": [first["trash"]["uri"], second["trash"]["uri"]],
        "identities": [entry["trash"]["attributes"]["id::file"]["value"]
                       for entry in (first, second)],
        "deletion_dates": [entry["trash"]["attributes"]["trash::deletion-date"]
                           for entry in (first, second)],
    }
    time.sleep(1.05)
    same.write_bytes(b"version3-after-one-second")
    third = move(same)
    same_path["later_deletion_date"] = third["trash"]["attributes"]["trash::deletion-date"]
    same_path["enumeration_order"] = [entry for entry in entries()
        if entry["attributes"]["trash::orig-path"]["value"] == str(same)]

    # Preserve Trash URI/original path but replace its backing object. This is
    # intentionally private fixture mutation, not how production finds entries.
    before = first["trash"]
    storage_uri = before["attributes"]["standard::target-uri"]["value"]
    storage = Path(Gio.File.new_for_uri(storage_uri).get_path())
    assert storage.is_relative_to("/fixture/data/Trash/files")
    replacement = base / "replacement"
    replacement.write_bytes(b"different object")
    os.replace(replacement, storage)
    after = inspect(Gio.File.new_for_uri(before["uri"]))
    replaced = {"before": before, "after": after,
                "uri_unchanged": before["uri"] == after["uri"],
                "orig_path_unchanged": before["attributes"]["trash::orig-path"] == after["attributes"]["trash::orig-path"],
                "id_changed": before["attributes"]["id::file"] != after["attributes"]["id::file"]}
    assert replaced["uri_unchanged"] and replaced["orig_path_unchanged"] and replaced["id_changed"]

    # An inode number can be reused after deletion; it is not a lifetime token.
    old_inode = int(after["attributes"]["unix::inode"]["value"])
    receipt_inode = int(before["attributes"]["unix::inode"]["value"])
    reuse_at = None
    original_receipt_reuse_at = None
    for attempt in range(1, 257):
        storage.unlink()
        storage.write_bytes(b"recreated")
        if storage.lstat().st_ino == receipt_inode and original_receipt_reuse_at is None:
            original_receipt_reuse_at = attempt
        if storage.lstat().st_ino == old_inode:
            reuse_at = attempt
            break
    reuse = {"attempts": attempt, "reused_at": reuse_at,
             "original_receipt_reused_at": original_receipt_reuse_at,
             "original_receipt": before,
             "previous": after, "current": inspect(Gio.File.new_for_uri(before["uri"]))}

    # Linux O_PATH|O_NOFOLLOW pins identity for every supported kind, including
    # a dangling symlink, without reading it or following its target.
    leases = []
    (base / "live-target").write_bytes(b"link target remains outside Trash")
    for name, kind in (("lease-file", "file"), ("lease-dir", "directory"),
                       ("lease-link", "symlink"), ("lease-dangling", "dangling")):
        path = base / name
        if kind == "directory":
            path.mkdir()
        elif kind in ("symlink", "dangling"):
            path.symlink_to("live-target" if kind == "symlink" else "no-target")
        else:
            path.write_bytes(b"pinned")
        fd = os.open(path, os.O_PATH | os.O_NOFOLLOW | os.O_CLOEXEC)
        try:
            original = os.fstat(fd)
            report = move(path)
            trash_info = report["trash"]["attributes"]
            actual = (int(trash_info["unix::device"]["value"]), int(trash_info["unix::inode"]["value"]))
            assert actual == (original.st_dev, original.st_ino)
            storage = Path(Gio.File.new_for_uri(trash_info["standard::target-uri"]["value"]).get_path())
            replacement = base / (name + "-replacement")
            if kind == "directory":
                replacement.mkdir()
            else:
                replacement.write_bytes(b"new")
            os.replace(replacement, storage)
            pinned = os.fstat(fd)
            current = storage.lstat()
            assert pinned.st_ino == original.st_ino and current.st_ino != original.st_ino
            leases.append({"kind": kind, "original_inode": original.st_ino,
                           "pinned_inode": pinned.st_ino, "replacement_inode": current.st_ino,
                           "nlink_after_replacement": pinned.st_nlink})
        finally:
            os.close(fd)

    result = {"passed": True, "gio_version": subprocess.check_output(["gio", "--version"], text=True).strip(),
              "gvfs_version": subprocess.check_output(["/usr/libexec/gvfsd", "--version"], text=True).strip(),
              "records": records, "same_original_twice": same_path,
              "replacement": replaced, "inode_reuse": reuse, "identity_leases": leases}
    Path("/fixture/probe-results.json").write_text(json.dumps(result, indent=2) + "\n")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inside", action="store_true")
    parser.add_argument("--output", type=Path, default=Path("artifacts/finder-trash-identity"))
    args = parser.parse_args()
    if args.inside:
        inside()
        return
    from finder_trash_restore import sandbox_command
    args.output.mkdir(parents=True, exist_ok=True)
    fixture = Path(tempfile.mkdtemp(prefix="run-", dir=args.output.resolve()))
    source = Path(__file__).resolve()
    shutil.copy2(source, fixture / "probe.py")
    command = sandbox_command(fixture, ["/usr/bin/python3", "/fixture/probe.py", "--inside"])
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=60)
    (fixture / "run.log").write_text(result.stdout)
    data = json.loads((fixture / "probe-results.json").read_text()) if (fixture / "probe-results.json").exists() else {}
    report = {"passed": result.returncode == 0 and data.get("passed") is True,
              "exit_code": result.returncode, "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
              "command": command, "fixture": str(fixture),
              "probe_sha256": hashlib.sha256((fixture / "probe-results.json").read_bytes()).hexdigest() if data else None}
    (fixture / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))
    if not report["passed"]:
        print(result.stdout)
        raise SystemExit(result.returncode or 1)


if __name__ == "__main__":
    main()
