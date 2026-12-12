#!/usr/bin/env python3
"""Owned-display cache regression and unchanged-renderer full RGBA comparison."""
import argparse,hashlib,json,os,select,shutil,subprocess,sys,tempfile,time
from pathlib import Path
import numpy as np
from PIL import Image
from verify import SCENES,stop_owned
PROJECT=Path(__file__).resolve().parents[2]
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def main():
 parser=argparse.ArgumentParser(description=__doc__)
 parser.add_argument('--scene-binary',type=Path,required=True)
 parser.add_argument('--cache-binary',type=Path,required=True)
 parser.add_argument('--baseline-binary',type=Path,required=True)
 parser.add_argument('--baseline-manifest',type=Path,default=PROJECT/'artifacts/genie-instancing-prototype/frozen/source-binary-sha256.json')
 parser.add_argument('--baseline-bench',type=Path)
 parser.add_argument('--cached-bench',type=Path)
 parser.add_argument('--output',type=Path,required=True)
 args=parser.parse_args();out=args.output.resolve();out.mkdir(parents=True,exist_ok=False)
 baseline_manifest=json.loads(args.baseline_manifest.read_text());baseline_sha=sha(args.baseline_binary.resolve())
 assert baseline_sha in [v for k,v in baseline_manifest.items() if k.startswith('frozen/baseline/')], 'Baseline executable is absent from frozen provenance'
 assert bool(args.baseline_bench)==bool(args.cached_bench)
 result={'passed':False,'checks':{},'binary_sha256':{},'sources':{},'commands':[], 'baseline_provenance':{'manifest':str(args.baseline_manifest.resolve()),'manifest_sha256':sha(args.baseline_manifest),'renderer_sha256':baseline_manifest['baseline/genie_gl.rs'],'binary_sha256':baseline_sha}};server=None;reader=None
 for p in [PROJECT/'src/genie_gl.rs',PROJECT/'src/genie.rs',PROJECT/'src/motion.rs',*sorted((PROJECT/'src/shaders').glob('genie*')),Path(__file__),Path(__file__).with_name('cache_harness.rs')]:result['sources'][str(p.relative_to(PROJECT))]=sha(p)
 try:
  with tempfile.TemporaryDirectory(prefix='wacos-genie-cache-') as tmp:
   work=Path(tmp);bins={}
   for name,path in [('baseline',args.baseline_binary),('cached',args.scene_binary),('cache-contract',args.cache_binary),('baseline-bench',args.baseline_bench),('cached-bench',args.cached_bench)]:
    if path:
     bins[name]=work/name;shutil.copy2(path.resolve(),bins[name]);result['binary_sha256'][name]=sha(bins[name])
   for n in ['config','data','cache','runtime']:(work/n).mkdir()
   (work/'runtime').chmod(0o700)
   reader,writer=os.pipe()
   with (out/'xvfb.log').open('w') as log:
    command=['Xvfb','-displayfd',str(writer),'-screen','0','1600x1100x24','-nolisten','tcp']
    server=subprocess.Popen(command,pass_fds=(writer,),stdout=log,stderr=log);os.close(writer)
    if not select.select([reader],[],[],8)[0]:raise RuntimeError('Private Xvfb startup timeout')
    display=':'+os.read(reader,64).decode().strip();os.close(reader);reader=None
    assert display not in [':',':0',':0.0']
    env=os.environ.copy();env.pop('WAYLAND_DISPLAY',None)
    env.update(DISPLAY=display,WINIT_UNIX_BACKEND='x11',XDG_SESSION_TYPE='x11',LIBGL_ALWAYS_SOFTWARE='1',WACOS_PRIVATE_GPU_TEST='1',XDG_CONFIG_HOME=str(work/'config'),XDG_DATA_HOME=str(work/'data'),XDG_CACHE_HOME=str(work/'cache'),XDG_RUNTIME_DIR=str(work/'runtime'))
    result['private_display']=display;result['xvfb_command']=command
    def run(kind,scene=None):
     directory=out/kind;directory.mkdir(exist_ok=True);command=['dbus-run-session','--',str(bins[kind])];started=time.monotonic();log=directory/(f'{scene}.log' if scene else 'app.log')
     with log.open('w') as f:proc=subprocess.run(command,env={**env,'GENIE_OUTPUT_DIR':str(directory),'GENIE_MODE':scene or 'min_mid'},stdout=f,stderr=f,timeout=90)
     result['commands'].append({'kind':kind,'scene':scene,'argv':command,'seconds':time.monotonic()-started,'returncode':proc.returncode})
     assert proc.returncode==0,log.read_text()
     marker='GENIE_CACHE_OK' if kind=='cache-contract' else ('GENIE_BENCH_DESTROY_OK' if kind.endswith('-bench') else 'GENIE_DESTROY_OK')
     assert marker in log.read_text(),log.read_text()
     print(kind,scene or '',flush=True)
    run('cache-contract')
    result['checks']['cache_contract']=json.loads((out/'cache-contract/cache-results.json').read_text())['passed']
    for scene in SCENES:
     for kind in ['baseline','cached']:run(kind,scene)
    if args.baseline_bench:
     run('baseline-bench');run('cached-bench')
   stop_owned(server);server=None
   print('GPU_RELEASED',flush=True)
  result['comparisons']={}
  for scene in SCENES:
   a=np.asarray(Image.open(out/'baseline'/f'{scene}.png').convert('RGBA'));b=np.asarray(Image.open(out/'cached'/f'{scene}.png').convert('RGBA'));assert a.shape==b.shape
   delta=np.abs(a.astype(np.int16)-b.astype(np.int16));equal=bool(np.array_equal(a,b));result['comparisons'][scene]={'equal':equal,'max_rgba':int(delta.max()),'different_pixels':int(np.count_nonzero(delta.max(axis=2))),'pixel_count':a.shape[0]*a.shape[1]}
  result['checks']['all_19_complete_rgba_identical']=all(v['equal'] for v in result['comparisons'].values())
  if args.baseline_bench:
   result['benchmark']={}
   for kind in ['baseline-bench','cached-bench']:
    data=json.loads((out/kind/'timings.json').read_text());stats={}
    for phase in ['cold','warmup','measured']:
     rows=[r for r in data['samples'] if r['phase']==phase];v=np.array([r['completed_wall_ms'] for r in rows]);stats[phase]={'count':len(rows),'median_ms':float(np.median(v)),'p95_ms':float(np.percentile(v,95)),'maximum_ms':float(v.max())}
    result['benchmark'][kind]={'stats':stats,'context':data['context']}
   result['checks']['settle_benchmark_rgba_identical']=all(np.array_equal(np.asarray(Image.open(out/'baseline-bench'/f'frame-{n:03}.png')),np.asarray(Image.open(out/'cached-bench'/f'frame-{n:03}.png'))) for n in [580])
  result['passed']=all(result['checks'].values())
 except Exception as error:
  result['error']=str(error);raise
 finally:
  stop_owned(server)
  if reader is not None:os.close(reader)
  result['owned_processes_reaped']=True
  (out/'metrics.json').write_text(json.dumps(result,indent=2)+'\n')
 print(json.dumps({k:v for k,v in result.items() if k in ['passed','checks','benchmark']},indent=2))
 if not result['passed']:raise SystemExit(1)
if __name__=='__main__':main()
