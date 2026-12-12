#!/usr/bin/env python3
"""Controlled Python children/grandchildren only: no X11, GPU or host signals."""
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

import owned_native_session as owned


GRANDCHILD = """
import json, os, pathlib, signal, sys, time
signal.signal(signal.SIGTERM, signal.SIG_IGN)
ready = pathlib.Path(sys.argv[1])
temporary = ready.with_suffix('.tmp')
temporary.write_text(json.dumps({
    'pid': os.getpid(), 'pgid': os.getpgrp(), 'sid': os.getsid(0)}))
temporary.replace(ready)
while True:
    time.sleep(.1)
"""

CHILD = """
import json, os, pathlib, signal, subprocess, sys, time
directory = pathlib.Path(sys.argv[1])
mode = sys.argv[2]
signal.signal(signal.SIGTERM, signal.SIG_IGN)
subprocess.Popen([sys.executable, '-c', sys.argv[3], str(directory / 'grandchild.json')])
deadline = time.monotonic() + 5
while not (directory / 'grandchild.json').exists():
    if time.monotonic() >= deadline:
        raise RuntimeError('Grandchild did not become ready')
    time.sleep(.01)
grandchild = json.loads((directory / 'grandchild.json').read_text())
(directory / 'family.tmp').write_text(json.dumps({
    'leader': {'pid': os.getpid(), 'pgid': os.getpgrp(), 'sid': os.getsid(0)},
    'grandchild': grandchild}))
(directory / 'family.tmp').replace(directory / 'family.json')
if mode != 'wait':
    raise SystemExit(int(mode))
while True:
    time.sleep(.1)
"""


@unittest.skipUnless(sys.platform.startswith("linux") and hasattr(os, "WNOWAIT"),
                     "Owned native-session cleanup is Linux-specific")
class OwnedNativeSessionTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="owned-session-cpu-")
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)
        self.report = self.directory / "outer-session.json"
        self.inner = self.directory / "results.json"
        self.inner_bytes = b'{"passed":false,"evidence":"untouched inner failure"}\n'
        self.inner.write_bytes(self.inner_bytes)

    def command(self, mode):
        return [sys.executable, "-c", CHILD, str(self.directory), mode, GRANDCHILD]

    def assert_clean(self, signals):
        report = json.loads(self.report.read_text())
        family = json.loads((self.directory / "family.json").read_text())
        pgid = family["leader"]["pid"]
        self.assertNotEqual(pgid, os.getpgrp())
        self.assertEqual(report["pid"], pgid)
        self.assertEqual(report["pgid"], pgid)
        self.assertEqual(report["sid"], pgid)
        self.assertEqual(family["grandchild"]["pgid"], pgid)
        self.assertEqual(family["grandchild"]["sid"], pgid)
        self.assertTrue(report["ownership_verified_before_cleanup"])
        self.assertTrue(report["cleanup_complete"])
        self.assertTrue(report["leader_reaped"])
        self.assertEqual(report["remaining_live_members"], [])
        self.assertEqual(self.inner.read_bytes(), self.inner_bytes)
        self.assertFalse(report["inner_results_modified"])
        self.assertGreater(len(signals.call_args_list), 0)
        self.assertTrue(all(call.args[0] == pgid for call in signals.call_args_list))
        self.assertEqual([action["signal"] for action in report["cleanup_actions"]],
                         ["SIGTERM", "SIGKILL"])
        self.assertEqual(owned._live(owned._group_members(pgid)), [])
        return report

    def test_normal_exit_cleans_live_grandchild_without_changing_success(self):
        with mock.patch.object(owned.os, "killpg", wraps=os.killpg) as signals:
            code = owned.run_owned_session(self.command("0"), report_path=self.report,
                                           timeout=5, term_grace=.05, kill_grace=1)
        self.assertEqual(code, 0)
        report = self.assert_clean(signals)
        self.assertEqual(report["wait"]["kind"], "exited")
        self.assertEqual(report["wait"]["returncode"], 0)
        self.assertFalse(report["timed_out"])

    def test_timeout_kills_child_and_grandchild_and_remains_timeout(self):
        with mock.patch.object(owned.os, "killpg", wraps=os.killpg) as signals:
            with self.assertRaises(subprocess.TimeoutExpired) as raised:
                owned.run_owned_session(self.command("wait"), report_path=self.report,
                                        timeout=2, term_grace=.05, kill_grace=1)
        self.assertEqual(raised.exception.timeout, 2)
        report = self.assert_clean(signals)
        self.assertEqual(report["wait"]["kind"], "timeout")
        self.assertTrue(report["timed_out"])
        self.assertEqual(report["leader_returncode"], -signal.SIGKILL)

    def test_wait_exception_still_cleans_owned_group(self):
        def interrupt_after_ready(*_):
            deadline = time.monotonic() + 5
            while not (self.directory / "family.json").exists():
                if time.monotonic() >= deadline:
                    raise RuntimeError("Fixture did not become ready")
                time.sleep(.01)
            raise RuntimeError("controlled wait failure")

        with mock.patch.object(owned, "_wait_unreaped", side_effect=interrupt_after_ready):
            with mock.patch.object(owned.os, "killpg", wraps=os.killpg) as signals:
                with self.assertRaisesRegex(RuntimeError, "controlled wait failure"):
                    owned.run_owned_session(self.command("wait"), report_path=self.report,
                                            timeout=5, term_grace=.05, kill_grace=1)
        report = self.assert_clean(signals)
        self.assertEqual(report["wait"]["kind"], "exception")
        self.assertFalse(report["timed_out"])

    def test_nonzero_exit_is_not_converted_into_pass(self):
        with mock.patch.object(owned.os, "killpg", wraps=os.killpg) as signals:
            code = owned.run_owned_session(self.command("7"), report_path=self.report,
                                           timeout=5, term_grace=.05, kill_grace=1)
        self.assertEqual(code, 7)
        self.assertEqual(self.assert_clean(signals)["wait"]["returncode"], 7)

    def test_spawn_failure_records_exception_without_any_signal(self):
        with mock.patch.object(owned.os, "killpg", wraps=os.killpg) as signals:
            with self.assertRaises(FileNotFoundError):
                owned.run_owned_session([str(self.directory / "does-not-exist")],
                                        report_path=self.report, timeout=5)
        signals.assert_not_called()
        report = json.loads(self.report.read_text())
        self.assertEqual(report["wait"]["kind"], "exception")
        self.assertTrue(report["no_process_created"])
        self.assertIsNone(report["pgid"])
        self.assertEqual(self.inner.read_bytes(), self.inner_bytes)


if __name__ == "__main__":
    unittest.main()
