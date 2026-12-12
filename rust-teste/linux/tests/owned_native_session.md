# Owned native-test session watchdog

`owned_native_session.run_owned_session` launches exactly one command with
`Popen(start_new_session=True)`. The child PID is its fixed PGID and SID. The
normal wait limit is unchanged at 240 seconds. Normal exits, nonzero exits,
timeouts and Python exceptions all run cleanup of this owned process group:
TERM, bounded grace, then KILL if executing members remain. No process-name
search or machine-wide signalling is used.

The helper uses Linux `waitid(WNOWAIT)` to retain the leader until cleanup is
over. Its PID cannot be recycled while that ownership anchor remains. It checks
the leader's PID, PGID, SID and `/proc` start time before signalling; only then
does it reap the leader. Descendants that deliberately change session/process
group are outside this contract. The current native fixture's Xvfb, KWin,
application and canary Popen calls do not request a new process group.

Cleanup grace is separate from test acceptance time. A timeout still raises
`subprocess.TimeoutExpired`, nonzero exits remain nonzero, and cleanup failure
also fails the caller. `outer-session.json` records the command, owner/child
identities, wait outcome, timeout flag, cleanup signals and member observations.
It records descendant zombies separately from executing members; the helper
can reap only its direct child. It never manufactures or rewrites inner
`results.json` or turns a timeout into a pass.

The outer `dock_native_ui.py::main` now uses this call; its `--isolated`
branch and inner JSON/return-code handling remain separate:

```python
from owned_native_session import run_owned_session

return run_owned_session(command, report_path=args.output / 'outer-session.json', timeout=240)
```

`owned_native_session-dock.patch` retains the original minimal integration
patch, with repository-relative paths. The live call has replaced the outer
`subprocess.run(command, timeout=240)`; it does not modify sampling or acceptance
criteria.

Controlled CPU tests:

```sh
python3 -m unittest discover -s tests -p 'test_owned_native_session.py' -v
```

These five tests use only owned Python child/grandchild processes. They check
normal-leader-exit cleanup, timeout escalation, exceptional-wait cleanup,
nonzero status preservation and failed spawn without any signal. Actual
`killpg` calls are monitored to verify that every target is the newly created
PGID, never the test runner's group. The inner failure sentinel must remain
byte-identical. No X server, desktop or GPU is started.

The [recorded run](../artifacts/pillow-atomic-guard/watchdog-cpu-tests.log)
passed all **five tests in 2.538 seconds**. The original
`owned_native_session-manifest.json` is intentionally retained as the initial
preparation snapshot; its historical "not run / patch not applied" status does
not describe the current integration.

The separate [080437 controlled Xvfb reproduction](../artifacts/pillow-atomic-guard/run-20261209-080437/results.json)
also exercised the helper around a real blocked screenshot worker. Its
[unguarded outer report](../artifacts/pillow-atomic-guard/run-20261209-080437/unguarded/outer-session.json)
retains a six-second diagnostic timeout, followed by SIGTERM of only PGID
4155018, successful leader reap and zero remaining live members. The
[guarded outer report](../artifacts/pillow-atomic-guard/run-20261209-080437/guarded/outer-session.json)
retains exit code 0 and complete cleanup without needing a signal. This
diagnostic's six-second limit does not replace the Dock fixture's 240 seconds.
Neither CPU process tests nor this controlled reproduction establish that the
repaired native Genie lifecycle passes; that remains a separate acceptance run.
