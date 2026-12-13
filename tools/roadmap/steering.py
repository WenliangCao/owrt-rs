"""Replay the released dry planner and a guarded readback variant on fabricated snapshots."""
import csv
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

if not __debug__ or os.geteuid() == 0 or Path('/etc/openwrt_release').exists():
    sys.exit('Use an unprivileged off-device Linux lab with assertions on')
root = Path(sys.argv[1]).resolve(strict=True)
q = shutil.which('qemu-aarch64')
assert q
name = 'usr/libexec/network/packet-steering.uc'
for file, digest in {
    name: 'f3621cb1b931cdff9f5359f9de043370f4c0014771a893a0f9324a4633026e60',
    'usr/bin/ucode':'51b711c8e0016ddde3998ce66e23b387f9e57417c40f3c2c40f2694be5e29450',
    'usr/lib/ucode/fs.so':'a616b2034e5e11dbf7d88729eb93adc9d8881b008bb4d8d0c30c345457e53632',
    'usr/lib/libucode.so.20230711':'4e69b167251f601b855e6c2f3fd9c9f6c93707c7f424ac63a4ab6355b73006aa',
}.items():
    assert hashlib.sha256((root/file).read_bytes()).hexdigest() == digest
original = (root/name).read_text().replace('readlink(path);',
    'readlink(int(basename(dirname(path))) < 1004 ? path + ".none" : path);')
original = original.replace('system(', 'die(').replace('writefile(queue,', 'die(queue,')
assert 'system(' not in original and 'writefile(' not in original


def candidate(src):
    # Keep full discovery on each round. Invalidate the entire intent list
    # if a second observation no longer names the same generation.
    src = src.replace('function task_name(pid)', r'''
let tasks={}, indices={};
function birth(pid, suffix) {
    let line=readfile("/proc/"+pid+"/stat"+suffix);
    let p=split(line || "", ") ");
    return length(p)==2 ? split(p[1], " ")[19] : null;
}
function task_name(pid)''')
    src = src.replace('let name = task_name(pid);\n\tfor (let devname', '''
    let name = task_name(pid);
    tasks[pid] = { start:birth(pid,""), name:name };
    for (let devname''')
    src = src.replace('let pdev_path =', '''
    indices[dev]=readfile("/sys/class/net/"+dev+"/ifindex");
    let pdev_path =''')
    src = src.replace('let name = task_name(pid);\n\tif (!name)', r'''
    let name = task_name(pid);
    if (!tasks[pid]?.start || tasks[pid].start != birth(pid,"_again") || tasks[pid].name != name)
        exit(75);
    let old = match(readfile("/proc/"+pid+"/status") || "", /Cpus_allowed:\t([0-9a-f]+)\n/);
    if (old && int(old[1],16) == (disable ? 3 : (1 << cpu)))
        return;
    if (!name)''')
    src = src.replace('rx_queue ??=', '''
    if (!indices[dev] || readfile("/sys/class/net/"+dev+"/ifindex_again")!=indices[dev])
        exit(75);
    rx_queue ??=''')
    src = src.replace('for (let queue in queues) {', '''for (let queue in queues) {
        let cur = trim(readfile(queue) || "");
        if (match(queue,/rps_cpus$/)) {
            if (match(cur,/^[0-9a-f]+$/) && int(cur,16)==int(val,16)) continue;
        } else if (local_flows==0 && cur=="0") continue;''')
    assert src.count('exit(75)') == 2 and src.count('cur=="0"') == 2
    return src


def fixture(d,n):
    def put(path,text):
        p=d/path
        p.parent.mkdir(parents=True,exist_ok=True)
        p.write_text(text)
    for i in range(2):
        put(f'sys/bus/cpu/devices/cpu{i}/topology/core_id',str(i)+'\n')
    for dev, driver in [('eth0','mtk_soc_eth'),('wifi0','mt7915e')]:
        path = d/'sys/class/net'/dev/'device'
        path.mkdir(parents=True)
        (path/'driver').symlink_to('../'+driver)
        if dev=='wifi0':
            put('sys/class/net/wifi0/phy80211/index','0\n')
        for suffix in ('','_again'):
            put(f'sys/class/net/{dev}/ifindex'+suffix, '2\n' if dev=='eth0' else '3\n')
        for key in ('rps_cpus','rps_flow_cnt'):
            put(f'sys/class/net/{dev}/queues/rx-0/{key}','1\n')
    names = ['napi/mtk_eth-6','napi/phy0-7','mt76-tx phy0','init-worker']
    for i in range(n):
        pid=1000+i
        task=names[i] if i<4 else 'user'
        put(f'proc/{pid}/status','Name:\t'+task+'\n')
        (d/f'proc/{pid}/exe').symlink_to('./user')
        if i<4:
            for suffix in ('','_again'):
                put(f'proc/{pid}/stat'+suffix, f'{pid} ({task}) S '+'0 '*18+f'{pid*9}\n')
    return names


def plan(d,mode,flows,src,rescan=False):
    script=d/'plan.uc'
    trace=d/'calls'
    s=src.replace('/proc/',str(d)+'/proc/').replace('/sys/',str(d)+'/sys/')
    assert not re.search(r'/(proc|sys)/',s.replace(str(d)+'/',''))
    script.write_text(s)
    r=subprocess.run([q,'-L',root,'-d','strace','-D',trace,root/'usr/bin/ucode',script,
                      '-n','-l',str(flows),mode],capture_output=True,timeout=10,env={'PATH':str(d)})
    assert r.returncode==(75 if rescan else 0), (r.returncode,r.stderr[:450])
    calls=trace.read_text().splitlines()
    probes=sum('/proc/' in c and '/exe' in c and 'readlinkat(' in c for c in calls)
    reads=sum(str(d) in c and ('/proc/' in c or '/sys/' in c) and 'openat(' in c
              and 'O_DIRECTORY' not in c for c in calls)
    intents=r.stderr.decode().replace(str(d),'').splitlines()
    assert all(c.startswith(('taskset -p -c ','echo ')) for c in intents), intents
    return intents,probes,reads


def experiment(n,mode,flows,d):
    tasks=fixture(d,n)
    orig,p0,r0=plan(d,mode,flows,original)
    assert p0==n and len(orig)==7
    # Materialize the previous *intent* in synthetic files. Never execute it.
    for c in orig:
        if c.startswith('taskset '):
            _,_,_,cpus,task=c.split(' ',4)
            status=d/f'proc/{1000+tasks.index(task)}/status'
            mask=sum(1<<int(i) for i in cpus.split(','))
            status.write_text(status.read_text()+f'Cpus_allowed:\t{mask:08x}\n')
        else:
            _,value,_,path=c.split()
            (d/path.lstrip('/')).write_text(value+'\n')
    alt=candidate(original)
    steady,p1,r1=plan(d,mode,flows,alt)
    assert p1==n and steady==[c for c in orig if flows and c.endswith('/rps_flow_cnt')], steady
    queue=d/'sys/class/net/wifi0/queues/rx-0/rps_cpus'
    queue.write_text('f\n')
    status=d/'proc/1001/status'
    status.write_text('Name:\tnapi/phy0-7\nCpus_allowed:\t0000000f\n')
    drift,_,_=plan(d,mode,flows,alt)
    assert drift==[c for c in orig if c in steady or 'napi/phy0' in c or 'wifi0/queues/rx-0/rps_cpus' in c]
    assert queue.read_text()=='f\n'
    for field in ('proc/1000/stat_again','sys/class/net/eth0/ifindex_again'):
        path=d/field
        saved=path.read_text()
        path.write_text(saved.replace('9000','9901') if 'stat_' in field else '19\n')
        plan(d,mode,flows,alt,True)
        path.write_text(saved)
    return [mode,n,flows,p0,p1,r0,r1,len(orig),len(steady),len(drift)]


out=csv.writer(sys.stdout,lineterminator='\n')
out.writerow('mode tasks flows links0 links1 reads0 reads1 intents0 steady1 drift1'.split())
for n in (32,128,512):
    for mode in ('0','1','2'):
        for flows in (0,128):
            with tempfile.TemporaryDirectory() as d:
                out.writerow(experiment(n,mode,flows,Path(d)))
