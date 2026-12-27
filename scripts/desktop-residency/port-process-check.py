import json, os, resource, statistics, subprocess, sys, tempfile, time
from pathlib import Path
import argparse

args=argparse.ArgumentParser(description="Compare two isolated, synthetic process snapshots.")
args.add_argument('--out', type=Path, required=True)
config=args.parse_args()
repo=Path(__file__).resolve().parents[2]
new=(repo/'src-tauri/src/modules/port_processes/wsl_snapshot.sh').read_text()
old=new.split("\nelse\n", 1)[1].split("\nfi\n",1)[0]
assert 'sys.stdout.buffer.write' in new and 'for p in /proc/' in old
def prepare(source):
    result=source.split("printf 'SOCKETS")[0].replace('/proc/', './fake/')
    assert "/proc" not in result
    return result
def invoke(script,root):
    n=resource.getrusage(resource.RUSAGE_CHILDREN)
    t=time.perf_counter_ns()
    child=subprocess.run(['/bin/sh','-c',prepare(script)],capture_output=True,cwd=root,check=True,timeout=18)
    elapsed=(time.perf_counter_ns()-t)/1e6
    aft=resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu=(aft.ru_utime+aft.ru_stime-n.ru_utime-n.ru_stime)*1000
    return child.stdout,[round(elapsed,3),round(cpu,3)]
# A fixed, disposable /proc tree. The production collector receives no path arguments.
with tempfile.TemporaryDirectory(prefix="toolbox-synthetic-") as temp:
    root=Path(temp); fake=root/'fake';fake.mkdir()
    for i in range(100,228):
        p=fake/str(i);p.mkdir()
        name='客户端 -x) 2 (x ; A '+str(i)
        (p/'status').write_bytes(b'Name:\tsk\nPPid:\t12\nState:\tS\n')
        (p/'stat').write_text(f"{i} ({name}) S "+' '.join(map(str,range(4,37)))+'\n')
        if i%4: (p/'comm').write_text(name+'\t\n')
        if i%3: (p/'cmdline').write_bytes(b"abc\0.\x1e\x1f\r\nz\0\xff" + name.encode())
        if i%7: (p/'cwd').symlink_to('/isolated/with spaces/目录\x1e'+str(i))
    rows=[]
    for i in range(7):
        outputs={}
        for name,script in ([('old',old),('new',new)] if i%2==0 else [('new',new),('old',old)]):
            outputs[name],times=invoke(script,root)
            rows.append(dict(round=i+1,version=name,elapsed=times[0],cpu=times[1],bytes=len(outputs[name])))
        assert outputs['old'].count(b'\x1e')==128
        assert outputs['old']==outputs['new'],(len(outputs['old']),len(outputs['new']))
    alt,_=invoke(new.replace('/usr/bin/python3','/unavailable/python3'),root)
    assert alt==outputs['old']
    config.out.write_text(json.dumps(rows))
    for name in ('old','new'):
        print(name,[statistics.median(t[k] for t in rows if t['version']==name) for k in ('elapsed','cpu','bytes')])

