#!/usr/bin/env python3
"""Own and clean one Linux test process group, without touching inner results.

The caller reserves its usual timeout (240 seconds for dock_native_ui). Every
invocation creates a new session; only that session's initial process group is
signalled. Descendants must not call setsid/setpgid to escape that group.

waitid(WNOWAIT) deliberately leaves the leader unreaped until group cleanup is
complete. Its PID therefore cannot be recycled into an unrelated process group
between a normal exit and killpg. This helper requires Linux /proc and POSIX
waitid; it is not a general machine-wide process reaper.
"""
from __future__ import annotations

import json
import math
import os
from pathlib import Path
import signal
import subprocess
import time
from typing import Any


def _process(pid: int) -> dict[str, Any] | None:
    try:
        text = Path(f"/proc/{pid}/stat").read_text()
    except FileNotFoundError:
        return None
    # comm may contain spaces and parentheses; the final ')' ends that field.
    fields = text[text.rfind(")") + 2:].split()
    return {
        "pid": pid, "state": fields[0], "ppid": int(fields[1]),
        "pgid": int(fields[2]), "sid": int(fields[3]),
        "start_ticks": int(fields[19]),
    }


def _group_members(pgid: int) -> list[dict[str, Any]]:
    members = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdecimal():
            continue
        try:
            item = _process(int(entry.name))
        except (PermissionError, ProcessLookupError):
            continue
        if item is not None and item["pgid"] == pgid:
            members.append(item)
    return sorted(members, key=lambda member: member["pid"])


def _live(members: list[dict[str, Any]]) -> list[dict[str, Any]]:
    # Orphaned descendant zombies belong to their reaper, not this Popen owner;
    # they cannot execute, hold a display or continue a capture.
    return [member for member in members if member["state"] not in ("Z", "X")]


def _wait_unreaped(process: subprocess.Popen, deadline: float, timeout: float) -> dict[str, Any]:
    while True:
        event = os.waitid(os.P_PID, process.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)
        if event is not None:
            return {
                "kind": "exited", "si_code": event.si_code, "si_status": event.si_status,
                "returncode": event.si_status if event.si_code == os.CLD_EXITED else -event.si_status,
            }
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise subprocess.TimeoutExpired(process.args, timeout)
        time.sleep(min(0.02, remaining))


def _cleanup_group(process: subprocess.Popen, identity: dict[str, Any],
                   record: dict[str, Any], term_grace: float, kill_grace: float) -> None:
    pgid = identity["pgid"]
    current = _process(process.pid)
    ownership = current is not None and all(
        current[key] == identity[key] for key in ("pid", "pgid", "sid", "start_ticks"))
    ownership = ownership and pgid == process.pid and identity["sid"] == process.pid
    ownership = ownership and pgid != os.getpgrp()
    record["ownership_verified_before_cleanup"] = bool(ownership)
    if not ownership:
        raise RuntimeError("Owned session leader identity changed; refusing any group signal")

    for sig, grace in [(signal.SIGTERM, term_grace), (signal.SIGKILL, kill_grace)]:
        before = _group_members(pgid)
        if not _live(before):
            break
        action = {
            "signal": sig.name, "pgid": pgid, "members_before": before,
            "started_monotonic": time.monotonic(), "grace_seconds": grace,
        }
        record["cleanup_actions"].append(action)
        try:
            os.killpg(pgid, sig)
            action["sent"] = True
        except ProcessLookupError:
            action["sent"] = False
            action["already_gone"] = True
        deadline = time.monotonic() + grace
        while True:
            after = _group_members(pgid)
            if not _live(after) or time.monotonic() >= deadline:
                break
            time.sleep(min(0.02, max(0.0, deadline - time.monotonic())))
        action["members_after"] = after
        action["finished_monotonic"] = time.monotonic()

    remaining = _group_members(pgid)
    record["members_before_leader_reap"] = remaining
    record["remaining_live_members"] = _live(remaining)
    if record["remaining_live_members"]:
        raise RuntimeError("Owned test process group still has live members after SIGKILL")
    # This is the only operation that reaps our leader. No more killpg calls may
    # occur after it, even if that numerical PID/PGID is subsequently recycled.
    record["leader_returncode"] = process.wait(timeout=max(0.1, kill_grace))
    record["leader_reaped"] = True
    record["cleanup_complete"] = True


def run_owned_session(command, *, report_path: Path, timeout: float = 240,
                      env=None, cwd=None, stdout=None, stderr=None,
                      term_grace: float = 2, kill_grace: float = 2) -> int:
    """Return the real exit code; clean and re-raise timeout/other exceptions.

    Only report_path (normally output/outer-session.json) is written. A timeout
    never manufactures or rewrites the inner fixture's results.json. Cleanup
    grace is recorded separately; it does not extend the test acceptance limit.
    """
    if (not all(math.isfinite(value) for value in (timeout, term_grace, kill_grace))
            or timeout <= 0 or term_grace < 0 or kill_grace < 0):
        raise ValueError("Invalid owned-session timeout or cleanup grace")
    if not hasattr(os, "WNOWAIT") or not Path("/proc/self/stat").is_file():
        raise RuntimeError("Owned native sessions require Linux /proc and waitid(WNOWAIT)")
    report_path = Path(report_path)
    report_path.parent.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()
    record: dict[str, Any] = {
        "schema": 1, "command": [os.fspath(arg) for arg in command],
        "owner_pid": os.getpid(), "owner_pgid": os.getpgrp(),
        "pid": None, "pgid": None, "sid": None,
        "timeout_seconds": timeout, "timed_out": False,
        "start_new_session": True, "started_monotonic": started,
        "cleanup_actions": [], "cleanup_complete": False,
        "leader_reaped": False, "wait": {"kind": "not_started"},
        "inner_results_modified": False,
    }
    process = None
    identity = None
    cleanup_error = None
    try:
        process = subprocess.Popen(command, start_new_session=True, env=env, cwd=cwd,
                                   stdout=stdout, stderr=stderr)
        identity = _process(process.pid)
        if identity is None or identity["pgid"] != process.pid or identity["sid"] != process.pid:
            raise RuntimeError("Child did not acquire its own session/process group")
        record.update(pid=process.pid, pgid=identity["pgid"], sid=identity["sid"],
                      leader_identity=identity)
        record["wait"] = _wait_unreaped(process, started + timeout, timeout)
        return record["wait"]["returncode"]
    except subprocess.TimeoutExpired as error:
        record["timed_out"] = True
        record["wait"] = {"kind": "timeout", "exception": str(error)}
        raise
    except BaseException as error:
        record["wait"] = {"kind": "exception", "type": type(error).__name__, "exception": str(error)}
        raise
    finally:
        record["wait_finished_monotonic"] = time.monotonic()
        if process is not None and identity is not None:
            try:
                _cleanup_group(process, identity, record, term_grace, kill_grace)
            except BaseException as error:
                cleanup_error = error
                record["cleanup_error"] = {"type": type(error).__name__, "message": str(error)}
        elif process is None:
            record["cleanup_complete"] = True
            record["no_process_created"] = True
        record["finished_monotonic"] = time.monotonic()
        temporary = report_path.with_name(report_path.name + ".tmp")
        temporary.write_text(json.dumps(record, indent=2) + "\n")
        temporary.replace(report_path)
        if cleanup_error is not None:
            raise RuntimeError("Owned-session cleanup failed; see outer-session.json") from cleanup_error
