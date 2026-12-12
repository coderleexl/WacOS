#!/usr/bin/env python3
"""Native Settings/desktop interaction on an owned Xvfb and private D-Bus.

Build first. Requires Xvfb, xdotool, dbus-run-session and Pillow. Uses a copied
binary, temporary configuration and rejecting hardware-command stubs. It never
uses the inherited display, system bus, installed settings or a real device.
"""
import argparse
from datetime import datetime
import json
import hashlib
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from PIL import Image, ImageChops, ImageStat, ImageGrab

PROJECT = Path(__file__).resolve().parents[1]

def difference(left, right, region):
    with Image.open(left) as a, Image.open(right) as b:
        return sum(ImageStat.Stat(ImageChops.difference(a.convert('RGB').crop(region), b.convert('RGB').crop(region))).mean) / 3

def isolated(output, smoke, only_controls):
    with tempfile.TemporaryDirectory(prefix='wacos-settings-test-') as temporary:
        directory=Path(temporary)
        with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as probe:
            probe.bind(str(directory/'socket-check'))
        binary=directory/'wacos-linux-preview'
        shutil.copy2(PROJECT/'target/debug/wacos-linux-preview',binary)
        with binary.open('rb') as frozen:
            binary_sha256=hashlib.file_digest(frozen,'sha256').hexdigest()
        (output/'binary-sha256.txt').write_text(binary_sha256+'\n')
        runtime=directory/'runtime';runtime.mkdir(mode=0o700)
        state_path=directory/'config/wacos-linux-preview/state.json';state_path.parent.mkdir(parents=True)
        initial={'dark':False,'magnify':False,'reduce_motion':False,'pins':[], 'control_layout':[],
                 'future_owner':{'keep':['中文',7]},'preferences':{'appearance_source':'light','dock_cor':'destaque','test_unknown':'keep'}}
        state_path.write_text(json.dumps(initial))
        fake_bin=directory/'bin';fake_bin.mkdir()
        for program in ('nmcli','bluetoothctl','pactl','brightnessctl'):
            stub=fake_bin/program;stub.write_text('#!/bin/sh\nexit 2\n');stub.chmod(0o755)
        reader,writer=os.pipe();app=None
        with (output/'xvfb.log').open('w') as server_log:
            server=subprocess.Popen(['Xvfb','-displayfd',str(writer),'-screen','0','1280x800x24','-nolisten','tcp'],pass_fds=(writer,),stdout=server_log,stderr=server_log)
            os.close(writer)
            try:
                assert select.select([reader],[],[],5)[0], 'Private Xvfb did not start'
                number=os.read(reader,64).decode().strip();assert number.isdigit()
                environment=dict(os.environ,DISPLAY=f':{number}',XDG_SESSION_TYPE='x11',
                    XDG_CONFIG_HOME=str(directory/'config'),XDG_RUNTIME_DIR=str(runtime),
                    LIBGL_ALWAYS_SOFTWARE='1',WINIT_X11_SCALE_FACTOR='1',GIO_USE_VFS='local',
                    DBUS_SYSTEM_BUS_ADDRESS=f'unix:path={directory / "no-system-bus"}',PATH=str(fake_bin)+':'+os.environ.get('PATH',''))
                environment.pop('WAYLAND_DISPLAY',None)
                trace=[];sequence={'settings':0,'capture':0}
                capture_folder=output/'session-1';capture_folder.mkdir()
                with (output/'app.log').open('w') as app_log:
                    def launch(page='aparencia'):
                        return subprocess.Popen([str(binary),'--settings-page',page,'--capture-dir',str(capture_folder),'--quit-after-ms','180000'],env=environment,stdout=app_log,stderr=app_log)
                    app=launch("central" if only_controls else "aparencia")
                    def xdo(*args):
                        return subprocess.check_output(['xdotool',*map(str,args)],env=environment,text=True,stderr=subprocess.DEVNULL,timeout=4).strip()
                    def windows():
                        try:
                            ids=xdo('search','--onlyvisible','--pid',app.pid).splitlines()
                            return {xdo('getwindowname',wid):wid for wid in ids}
                        except subprocess.CalledProcessError:return {}
                    def wait_for(predicate,message,timeout=8):
                        deadline=time.monotonic()+timeout
                        while time.monotonic()<deadline:
                            if app.poll() is not None:
                                raise AssertionError('Preview exited: '+(output/'app.log').read_text())
                            if predicate():return
                            time.sleep(.08)
                        raise AssertionError(message+'; '+(output/'app.log').read_text()[-2500:])
                    wait_for(lambda:len(windows())>=2 and any('系统设置' in name for name in windows()),'Native Settings/root windows did not map')
                    mapped=windows();child=next(wid for name,wid in mapped.items() if '系统设置' in name);root=next(wid for name,wid in mapped.items() if '系统设置' not in name)
                    def focus(wid):
                        xdo('windowraise',wid);xdo('windowfocus','--sync',wid);time.sleep(.2)
                    def click(wid,x,y):
                        focus(wid);xdo('mousemove','--window',wid,x,y);time.sleep(.08);xdo('click','1')
                    def capture(wid,name):
                        prefix='settings' if wid==child else 'capture';sequence[prefix]+=1
                        focus(wid);xdo('key','F12')
                        image=capture_folder/f'{prefix}-{sequence[prefix]:03}.png'
                        deadline=time.monotonic()+10
                        while time.monotonic()<deadline:
                            try:
                                with Image.open(image) as candidate:candidate.verify()
                                break
                            except (FileNotFoundError,OSError,SyntaxError):time.sleep(.05)
                        else:
                            ImageGrab.grab(xdisplay=environment['DISPLAY']).save(output/'failure-private-display.png')
                            (output/'windows.json').write_text(json.dumps({'windows':windows(),'focus':xdo('getwindowfocus'),'geometry':{name:xdo('getwindowgeometry','--shell',wid) for name,wid in windows().items()}},ensure_ascii=False,indent=2))
                            raise AssertionError('Screenshot did not complete: '+str(image))
                        trace.append({'name':name,'file':str(image.relative_to(output))})
                        (output/'trace.json').write_text(json.dumps(trace,ensure_ascii=False,indent=2))
                        return image
                    def state():return json.loads(state_path.read_text())
                    def value(key):return state().get('preferences',{}).get(key)
                    def key(wid,name):focus(wid);xdo('key',name)
                    def search(query):
                        click(child,125,66);key(child,'ctrl+a');xdo('type','--window',child,'--clearmodifiers',query);time.sleep(.4)
                    time.sleep(1)
                    first=capture(child,'native-appearance-light')
                    assert Image.open(first).size==(801,625),Image.open(first).size
                    assert len(mapped)==2,mapped
                    root_light=capture(root,'root-light')
                    print('PASS: independent native Settings viewport maps and renders without GL failure',flush=True)
                    if not smoke:
                        def capture_when(wid,name,predicate):
                            deadline=time.monotonic()+8
                            while time.monotonic()<deadline:
                                frame=capture(wid,name)
                                if predicate(frame):
                                    trace[-1]['visual_state_verified']=True
                                    return frame
                                trace[-1]['name']+='-awaiting-refresh';time.sleep(.25)
                            raise AssertionError('Visual state did not update: '+name)
                        def preferences_unchanged():
                            saved=state()
                            assert saved['pins']==[] and saved['control_layout']==[]
                            assert saved['future_owner']==initial['future_owner']
                            assert saved['preferences']['test_unknown']=='keep'
                        if not only_controls:
                            click(child,652,90)
                            wait_for(lambda:value('appearance_source')=='dark','Dark choice did not persist')
                            dark=capture_when(child,'appearance-dark',lambda frame:difference(first,frame,(280,450,780,600))>10)
                            root_dark=capture_when(root,'root-dark',lambda frame:difference(root_light,frame,(0,40,1280,700))>10)
                            click(child,734,90)
                            wait_for(lambda:value('appearance_source')=='auto' and value('aparencia_auto')=='1','Auto choice was lost')
                            capture(child,'appearance-auto')
                            click(child,570,90)
                            wait_for(lambda:value('appearance_source')=='light' and value('aparencia_auto')=='0','Light choice did not persist')
                            capture_when(child,'appearance-light-again',lambda frame:difference(dark,frame,(280,450,780,600))>10)
                            before_accent=capture_when(root,'root-light-again',lambda frame:difference(root_dark,frame,(0,40,1280,700))>10)
                            # The fixture begins with the real Dock color preference
                            # set to accent, so this tests an actual Shell consumer.
                            click(child,580,503)
                            wait_for(lambda:value('destaque')=='vermelho','Accent choice did not persist')
                            capture(child,'appearance-red-accent')
                            capture_when(root,'root-red-accent',lambda frame:difference(before_accent,frame,(480,730,795,797))>1.5)

                            search('Quando uma janela encostar')
                            capture(child,'search-deep-source-option')
                            click(child,110,108)
                            wait_for(lambda:value('ajustes_pagina')=='dock','Deep option search did not expose Desktop & Dock')
                            capture(child,'desktop-dock')
                            assert value('ampliacao_tamanho') is None
                            click(child,720,202)
                            time.sleep(.4)
                            assert value('ampliacao_tamanho') is None,'Disabled dependent slider wrote a value'
                            click(child,750,160)
                            wait_for(lambda:value('ampliacao')=='1','Magnification toggle did not persist')
                            click(child,720,202)
                            wait_for(lambda:value('ampliacao_tamanho') is not None,'Enabled magnification slider did not persist')
                            assert 16<=float(value('ampliacao_tamanho'))<=256
                            capture(child,'dock-magnification-enabled')
                            # The unimplemented monitor row remains inert.
                            before=dict(state()['preferences'])
                            click(child,720,300);time.sleep(.3)
                            assert value('dock_monitor')==before.get('dock_monitor')
                            click(child,275,25)
                            wait_for(lambda:value('ajustes_pagina')=='aparencia','Back did not return to Appearance')
                            capture(child,'history-back')
                            click(child,311,25)
                            wait_for(lambda:value('ajustes_pagina')=='dock','Forward did not restore Desktop & Dock')
                            capture(child,'history-forward')
                            click(child,23,25)
                            wait_for(lambda:not any('系统设置' in name for name in windows()),'Red traffic light did not close the Settings viewport')
                            assert app.poll() is None and root in windows().values(),'Closing Settings closed the desktop'
                            capture(root,'root-after-settings-close')
                            # An intentionally empty pin list has no persistent Settings
                            # item after its running window closes. Use the real menu.
                            click(root,80,14);time.sleep(.3)
                            capture(root,'root-wacos-menu')
                            click(root,110,75)
                            wait_for(lambda:any('系统设置' in name for name in windows()),'Built-in WacOS menu did not reopen Settings')
                            child=next(wid for name,wid in windows().items() if '系统设置' in name)
                            capture(child,'menu-reopened-native-settings')
                            preferences_unchanged()
                            before_restart=state()
                            (output/'state-before-restart.json').write_text(json.dumps(before_restart,ensure_ascii=False,indent=2))
                            app.terminate();app.wait(timeout=3)
                            capture_folder=output/'session-2';capture_folder.mkdir();sequence={'settings':0,'capture':0}
                            app=launch('transparencia')
                            wait_for(lambda:len(windows())>=2 and any('系统设置' in name for name in windows()),'Settings did not map after restart')
                            mapped=windows();child=next(wid for name,wid in mapped.items() if '系统设置' in name);root=next(wid for name,wid in mapped.items() if '系统设置' not in name)
                            time.sleep(.8)
                            preferences_unchanged()
                            for setting in ('appearance_source','aparencia_auto','destaque','ampliacao','ampliacao_tamanho'):
                                assert value(setting)==before_restart['preferences'][setting],setting
                            capture(child,'transparency-after-restart')
                            before_reduce=capture(root,'root-before-reduce')
                            click(child,750,482)
                            wait_for(lambda:value('reduzir_transparencia')=='1','Reduce transparency toggle did not persist')
                            capture(child,'transparency-reduced')
                            capture_when(root,'root-reduced-material',lambda frame:difference(before_reduce,frame,(480,730,795,797))>1.0)
                            # The refraction slider must become inert while reduced.
                            before=value('liquid_refracao')
                            click(child,720,371);time.sleep(.4)
                            assert value('liquid_refracao')==before,'Disabled refraction slider changed configuration'
                            preferences_unchanged()
                            print('PASS: Light/Dark/Auto, accent/material Shell updates, deep search, dependent/unsupported controls, history, close/reopen and restart persistence',flush=True)
                        if not only_controls:
                            app.terminate();app.wait(timeout=3)
                            capture_folder=output/'session-3';capture_folder.mkdir();sequence={'settings':0,'capture':0}
                            app=launch('central')
                            wait_for(lambda:len(windows())>=2 and any('系统设置' in name for name in windows()),'Control Center settings did not map')
                            mapped=windows();child=next(wid for name,wid in mapped.items() if '系统设置' in name);root=next(wid for name,wid in mapped.items() if '系统设置' not in name)
                            time.sleep(.8)
                        capture(child,'control-center-settings')
                        root_wifi=capture(root,'root-wifi-visible')
                        click(child,740,119);time.sleep(.2)
                        capture(child,'wifi-menu-choice')
                        click(child,710,184)
                        wait_for(lambda:value('barra_wifi')=='0','Wi-Fi menu visibility choice did not persist')
                        capture_when(root,'root-wifi-hidden',lambda frame:difference(root_wifi,frame,(900,0,1060,35))>.05)
                        # The custom scrollbar jumps to its real end; one wheel
                        # step back exposes the clock row below the toolbar.
                        click(child,790,610)
                        xdo('mousemove','--window',child,700,400);xdo('click','4');time.sleep(1)
                        capture(child,'control-center-clock-rows')
                        before_clock=capture(root,'root-full-clock')
                        click(child,740,165);time.sleep(.2)
                        capture(child,'short-clock-choice')
                        click(child,720,228)
                        wait_for(lambda:value('relogio_curto')=='1','Short clock choice did not persist')
                        short=capture_when(root,'root-short-clock',lambda frame:difference(before_clock,frame,(1100,0,1280,35))>.1)
                        click(child,750,248)
                        wait_for(lambda:value('relogio_segundos')=='1','Clock seconds toggle did not persist')
                        seconds=capture_when(root,'root-clock-seconds',lambda frame:difference(short,frame,(1100,0,1280,35))>.1)
                        click(child,740,485);time.sleep(.2)
                        capture(child,'menu-height-choice')
                        click(child,720,575)
                        wait_for(lambda:value('barra_altura')=='maior','Menu height choice did not persist')
                        capture_when(root,'root-taller-menu',lambda frame:difference(seconds,frame,(0,0,1280,40))>.2)
                        preferences_unchanged()
                        print('PASS: Control Center Wi-Fi visibility, short clock, seconds and menu height update actual Root rendering',flush=True)
                    final=state()
                    assert final['pins']==[] and final['control_layout']==[]
                    assert final['future_owner']==initial['future_owner']
                    assert final['preferences']['test_unknown']=='keep'
                    (output/'state-final.json').write_text(json.dumps(final,ensure_ascii=False,indent=2))
                    (output/'results.json').write_text(json.dumps({'status':'passed','binary_sha256':binary_sha256,'scope':'smoke' if smoke else 'control-center' if only_controls else 'full','native_screenshots':len(trace),'original_empty_pins_and_control_layout_preserved':True,'unknown_fields_preserved':True},indent=2))
                    (output/'trace.json').write_text(json.dumps(trace,ensure_ascii=False,indent=2))
                    print('Evidence:',output,flush=True)
            finally:
                os.close(reader)
                if app is not None and app.poll() is None:
                    app.terminate()
                    try:app.wait(timeout=3)
                    except subprocess.TimeoutExpired:app.kill();app.wait(timeout=3)
                server.terminate();server.wait(timeout=3)

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output',type=Path,default=PROJECT/'artifacts/settings-window-ui')
    parser.add_argument('--smoke',action='store_true')
    parser.add_argument('--only-controls',action='store_true',help='Run only Control Center/menu bar interaction checks')
    parser.add_argument('--sidebar-material',action='store_true',help='Run only four source-derived native Tahoe sidebar material checks')
    parser.add_argument('--binary',type=Path,help='Frozen binary for --sidebar-material')
    parser.add_argument('--isolated',action='store_true',help=argparse.SUPPRESS)
    args=parser.parse_args()
    if args.sidebar_material:
        command=[sys.executable,str(PROJECT/'tests/settings_sidebar_material.py'),'--output',str(args.output)]
        if args.binary:command.extend(['--binary',str(args.binary)])
        subprocess.run(command,check=True,timeout=310)
        return
    if args.binary:parser.error('--binary currently requires --sidebar-material')
    if args.isolated:isolated(args.output,args.smoke,args.only_controls);return
    args.output.mkdir(parents=True,exist_ok=True)
    output=Path(tempfile.mkdtemp(prefix=datetime.now().strftime('run-%Y%m%d-%H%M%S-'),dir=args.output.resolve()))
    command=['dbus-run-session','--',sys.executable,str(Path(__file__).resolve()),'--isolated','--output',str(output)]
    if args.smoke:command.append('--smoke')
    if args.only_controls:command.append('--only-controls')
    subprocess.run(command,check=True,timeout=300)

if __name__=='__main__':main()
