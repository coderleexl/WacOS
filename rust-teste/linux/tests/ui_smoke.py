#!/usr/bin/env python3
"""Exercise the actual GUI on a private Xvfb display, recording only that display.

Run: xvfb-run -a -s '-screen 0 1280x800x24' python3 tests/ui_smoke.py
Requires ffmpeg, xdotool and Pillow. Does not launch another
application, change audio/network/brightness or act on the user's windows.
"""
import json
import shutil
import os
from pathlib import Path
import subprocess
import tempfile
import time
from PIL import Image, ImageChops, ImageStat

root=Path(__file__).resolve().parents[1]
out=root/'artifacts/ui-smoke'
out.mkdir(parents=True,exist_ok=True)
assert os.environ.get('DISPLAY'), 'Run this script under xvfb-run'

def run(*args,timeout=5):
    return subprocess.check_output(args,text=True,timeout=timeout).strip()

def delta(a,b,box):
    with Image.open(a) as left,Image.open(b) as right:
        return sum(ImageStat.Stat(ImageChops.difference(left.convert('RGB').crop(box),right.convert('RGB').crop(box))).mean)/3

with tempfile.TemporaryDirectory(prefix='wacos-ui-') as temporary:
    env=dict(os.environ,XDG_CONFIG_HOME=temporary,WINIT_UNIX_BACKEND='x11')
    env.pop('WAYLAND_DISPLAY',None)
    with (out/'app.log').open('w') as log,(out/'ffmpeg.log').open('w') as video_log:
        app=subprocess.Popen([str(root/'target/debug/wacos-linux-preview'),'--appearance','dark','--capture-dir',str(out),'--quit-after-ms','35000'],env=env,stdout=log,stderr=log)
        recorder=None
        started=time.monotonic()
        trace=[]
        try:
            window=run('xdotool','search','--sync','--onlyvisible','--name','^WacOS Linux$',timeout=10).splitlines()[-1]
            run('xdotool','windowmove',window,'0','0')
            run('xdotool','windowfocus',window)
            time.sleep(1.6)
            recorder=subprocess.Popen(['ffmpeg','-nostdin','-y','-loglevel','error','-f','x11grab','-draw_mouse','1','-video_size','1280x800','-framerate','30','-i',os.environ['DISPLAY'],'-c:v','libx264','-preset','ultrafast','-crf','24','-pix_fmt','yuv420p',str(out/'interaction.mp4')],stdout=video_log,stderr=video_log)
            def snap(name):
                file=out/(name+'.png')
                capture=out/('capture-%03d.png'%(len(trace)+1))
                capture.unlink(missing_ok=True)
                run('xdotool','key','F12')
                deadline=time.monotonic()+5
                while True:
                    try:
                        with Image.open(capture) as image: image.verify()
                        break
                    except (FileNotFoundError,OSError):
                        if time.monotonic()>deadline: raise
                        time.sleep(.03)
                shutil.copyfile(capture,file)
                trace.append({'at':round(time.monotonic()-started,3),'capture':name})
                return file
            def key(value):
                run('xdotool','key','--clearmodifiers',value)
                time.sleep(.25)
            def click(x,y):
                run('xdotool','mousemove','--window',window,str(x),str(y),'click','1')
            desktop=snap('desktop')
            key('ctrl+space')
            run('xdotool','type','--clearmodifiers','--delay','60','terminal')
            time.sleep(.4)
            search=snap('search')
            key('Escape')
            empty=snap('spotlight-empty')
            key('Escape')
            key('ctrl+1')
            time.sleep(.4)
            apps=snap('apps-start')
            run('xdotool','mousemove','--window',window,'700','500','click','--repeat','4','--delay','90','5')
            time.sleep(.45)
            scrolled=snap('apps-scrolled')
            key('Escape')
            key('Escape')
            click(1090,15)
            time.sleep(.4)
            controls=snap('controls')
            for _ in range(4):
                click(1090,15)
                time.sleep(.06)
            time.sleep(.45)
            snap('controls-after-reversal')
            run('xdotool','mousemove','--window',window,'996','302','mousedown','1')
            time.sleep(.25)
            snap('pressed-appearance')
            run('xdotool','mouseup','1')
            time.sleep(.5)
            light=snap('light-appearance')
            click(640,550)
            time.sleep(.35)
            closed=snap('closed-by-background')
            key('ctrl+m')
            for x in range(440,850,35):
                run('xdotool','mousemove','--window',window,str(x),'765')
                time.sleep(.08)
            snap('dock-magnified')
            key('ctrl+q')
            app.wait(timeout=5)
            assert app.returncode==0, (out/'app.log').read_text()
            metrics={
                'search_visible':delta(desktop,search,(300,240,980,530)),
                'escape_clears_query':delta(search,empty,(300,240,980,530)),
                'wheel_moves_grid':delta(apps,scrolled,(270,280,1010,690)),
                'appearance_changes_background':delta(controls,light,(100,100,900,650)),
                'outside_click_closes_controls':delta(light,closed,(965,42,1256,490)),
            }
            for name,value in metrics.items(): assert value>2.0,(name,value)
            config=json.loads((Path(temporary)/'wacos-linux-preview/state.json').read_text())
            assert config['dark'] is False,config
            (out/'results.json').write_text(json.dumps({'trace':trace,'mean_rgb_differences':metrics,'appearance_persisted':True,'exit_code':app.returncode},ensure_ascii=False,indent=2)+'\n')
            print(json.dumps(metrics,indent=2))
        finally:
            if recorder and recorder.poll() is None:
                recorder.send_signal(2)
                recorder.wait(timeout=10)
            if app.poll() is None:
                app.terminate()
                app.wait(timeout=5)
