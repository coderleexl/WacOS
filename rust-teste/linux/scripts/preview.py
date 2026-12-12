#!/usr/bin/env python3
"""Keep one native development preview open. Use --restart after rebuilding.
Run in the real graphical session; automated tests use their own Xvfb instead.
"""
import argparse
import os
from pathlib import Path
import signal
import subprocess
import time

project=Path(__file__).resolve().parents[1]
binary=project/'target/debug/wacos-linux-preview'
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--restart',action='store_true')
parser.add_argument('--status',action='store_true')
parser.add_argument('--scene',choices=['desktop','controls','apps','spotlight'],default='controls')
parser.add_argument('--appearance',choices=['light','dark'])
args=parser.parse_args()
display=os.environ.get('DISPLAY')
if not display: parser.error('DISPLAY is required; start from the graphical session')
existing=[]
for entry in Path('/proc').iterdir():
    if not entry.name.isdigit(): continue
    try:
        if entry.stat().st_uid!=os.getuid(): continue
        argv=(entry/'cmdline').read_bytes().split(b'\0')
        if not argv or not argv[0].endswith(b'/wacos-linux-preview'): continue
        command=Path(os.fsdecode(argv[0]))
        if not command.is_absolute(): command=(entry/'cwd').resolve()/command
        if command.resolve()!=binary: continue
        current=next((x.split(b'=',1)[1] for x in (entry/'environ').read_bytes().split(b'\0') if x.startswith(b'DISPLAY=')),b'')
        if os.fsdecode(current)==display: existing.append(int(entry.name))
    except (OSError,ValueError): pass
if args.status:
    print(f'Preview instances on {display}: {existing}')
    raise SystemExit(0 if len(existing)==1 else 1)
if existing and not args.restart:
    print(f'Preview already running on {display}: {existing}; no new window opened')
    raise SystemExit(0)
def alive(pid):
    try: return bool(Path(f'/proc/{pid}/cmdline').read_bytes())
    except OSError: return False
if args.restart:
    for pid in existing:
        try: os.kill(pid,signal.SIGTERM)
        except ProcessLookupError: pass
    deadline=time.monotonic()+5
    while any(alive(pid) for pid in existing):
        if time.monotonic()>deadline: raise SystemExit('Old preview has not exited; no new window opened')
        time.sleep(.05)
(project/'artifacts').mkdir(exist_ok=True)
environment=dict(os.environ)
runtime_bus=Path(environment.get('XDG_RUNTIME_DIR',f'/run/user/{os.getuid()}'))/'bus'
if not environment.get('DBUS_SESSION_BUS_ADDRESS') and runtime_bus.is_socket():
    environment['DBUS_SESSION_BUS_ADDRESS']='unix:path='+str(runtime_bus)
with (project/'artifacts/live-preview.log').open('a') as log:
    command=[str(binary),'--scene',args.scene]
    if args.appearance: command.extend(['--appearance',args.appearance])
    process=subprocess.Popen(command,stdout=log,stderr=log,start_new_session=True,env=environment)
    time.sleep(.5)
    if process.poll() is not None: raise SystemExit(f'Preview exited with {process.returncode}; see artifacts/live-preview.log')
print(f'Preview running on {display}, PID {process.pid}; no automatic exit')
