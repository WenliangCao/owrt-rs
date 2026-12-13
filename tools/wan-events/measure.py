"""Balanced off-device process measurements. No user or router data."""
import csv
import itertools
import math
import os
from pathlib import Path
import statistics
import struct
import subprocess
import tempfile

import replay

VERSIONS = {
    "stock": ("ash", False),
    "minimal": ("ash", True),
    "native": ("host", False),
}


def controls(lab, case):
    fam, name, event, fields, opts = case
    reference, err, _, _ = lab.replay(fam,event,fields,"release",**opts)
    assert not err
    for implementation, (mode, variant) in VERSIONS.items():
        actual, err, stock, _ = lab.replay(fam,event,fields,mode,variant=variant,**opts)
        assert not stock and not err and actual == reference, (name,implementation,err,replay.diff(reference,actual))


def counted(counter, cmd, d, env):
    fd = os.memfd_create("wan-allocation-count")
    try:
        os.ftruncate(fd,24)
        proc = subprocess.run(cmd, env=dict(env,LD_PRELOAD=str(counter), WAN_MEASURE_FD=str(fd)),
                              cwd=d,pass_fds=(fd,),capture_output=True,check=True,timeout=60)
        assert not proc.stdout and not proc.stderr
        images, calls, size = struct.unpack("=QQQ", os.read(fd,24))
        assert images and calls and size
        # The callback itself is one program image, not one of its helpers.
        return images-1, calls, size
    finally:
        os.close(fd)


def timed(runner, cmd, d, env, n):
    proc = subprocess.run([runner,str(n),*cmd],cwd=d,env=env,capture_output=True,timeout=120,check=True)
    rows = [list(map(int,line.split(b","))) for line in proc.stdout.splitlines()]
    assert not proc.stderr and len(rows)==n and all(len(r)==6 and r[0]>0 for r in rows)
    return rows


def summary(samples,counts,out):
    median = statistics.median
    writer = csv.writer(out,lineterminator="\n")
    writer.writerow("case impl n cpu_us p95_cpu_us wall_us maxrss_KiB minflt voluntary preemptions helpers malloc_calls requested_B aa_us paired_native_saving_us floor_us".split())
    for name in samples:
        for version in VERSIONS:
            blocks = samples[name][version]
            raw = [sample for block in blocks for leg in block for sample in leg]
            cpu, wall, rss, faults, voluntary, involuntary = zip(*raw)
            p95 = sorted(cpu)[math.ceil(len(cpu)*.95)-1]
            def leg_cpu(leg):
                return median(r[0] for r in leg)
            def block_cpu(block):
                return median(leg_cpu(x) for x in block)
            aa = median(abs(leg_cpu(a)-leg_cpu(b)) for a,b in blocks)
            saving = median(block_cpu(a)-block_cpu(b) for a,b in zip(blocks,samples[name]["native"]))
            controls = counts[name][version]
            count_values = [median(c) for c in zip(*controls)]
            writer.writerow([name,version,len(cpu),median(cpu),p95,round(median(wall)/1000,1),
                             median(rss),median(faults),median(voluntary),median(involuntary),
                             *count_values,aa,saving,round(max(10,aa,median(cpu)*.1),1)])


def workloads_for(lab, dynamic=False):
    selected = {(4,"renew"), (4,"producer"), (6,"bound"), (6,"ra-updated"), (6,"ra-empty"),
                (6,"all-32x4"), (6,"uninstalled")}
    if dynamic:
        selected.add((6,"map-e"))
    workloads = [c for c in replay.cases(lab) if c[:2] in selected]
    assert len(workloads) == len(selected)
    return workloads


def process_shapes(lab, output):
    # QEMU logs the original guest only, including its guest forks until
    # exec. A shell helper's own guest interpreter is not a traced child;
    # do not confuse these counts with a recursive process-tree census.
    writer = csv.writer(output,lineterminator="\n")
    writer.writerow("case impl clone execve brk mmap munmap openat read write".split())
    for fam,tag,event,fields,opts in workloads_for(lab, dynamic=True):
        expected = None
        for version in VERSIONS:
            mode = "arm" if version == "native" else "release"
            counts = []
            actual,err,stock,_ = lab.replay(fam,event,fields,mode,variant=version=="minimal",
                                           guest=counts,**opts)
            assert not err and not stock and not actual[0], (tag,version,err[:200])
            if expected is not None:
                assert actual == expected, (tag,version,replay.diff(expected,actual))
            else:
                expected = actual
            if version == "native":
                n = int(tag == "map-e")
                assert counts[:2] == [n,n], (tag,counts)
            elif tag != "ra-empty":
                assert counts[0] and counts[1], (tag,version,counts)
            writer.writerow([f"v{fam}-{tag}",version,*counts])
            output.flush()


def profile(lab, work, output):
    workloads = workloads_for(lab)
    samples, counts = {}, {}
    permutations = list(itertools.permutations(VERSIONS))
    with (output/"profiles.csv").open("w") as traces, (output/"allocations.csv").open("w") as alloc:
        csvout = csv.writer(traces,lineterminator="\n")
        csvout.writerow("case impl block leg i cpu_us wall_ns maxrss_KiB minflt voluntary preemptions".split())
        aout = csv.writer(alloc,lineterminator="\n")
        aout.writerow("case impl i helpers malloc_calls requested_B".split())
        for case in workloads:
            controls(lab,case)
            fam,tag,event,fields,opts = case
            name = f"v{fam}-{tag}"
            print("profile:",name,flush=True)
            samples[name] = {}
            counts[name] = {}
            with tempfile.TemporaryDirectory() as parent:
                runners = {}
                for version,(impl,variant) in VERSIONS.items():
                    d = Path(parent)/version
                    d.mkdir()
                    env = lab.setup(d,fam,fields,variant=variant,host=True,**opts)
                    cmd = lab.command(fam,event,impl)
                    # Compare hook → publish, not filesystem logging and
                    # never a real ubus service. Leave stat/open/write costs.
                    for file in ("native","shell","fw"):
                        (d/file).symlink_to("/dev/null")
                    runners[version] = (cmd,d,env)
                    timed(work/"measure",cmd,d,env,1)
                    samples[name][version] = []
                    counts[name][version] = []
                    for i in range(3):
                        row = counted(work/"counter.so",cmd,d,env)
                        assert (row[0] == 0) == (version == "native" or tag == "ra-empty")
                        counts[name][version].append(row)
                        aout.writerow([name,version,i,*row])
                for i,first in enumerate(permutations):
                    for version in VERSIONS:
                        samples[name][version].append([])
                    for j,version in enumerate(first+first[::-1]):
                        block = timed(work/"measure",*runners[version],3)
                        assert not (runners[version][1]/"fallback").exists()
                        samples[name][version][-1].append(block)
                        for k,row in enumerate(block):
                            csvout.writerow([name,version,i,j,k,*row])
                    traces.flush()
                alloc.flush()
    with (output/"profile-summary.csv").open("w") as summary_file:
        summary(samples,counts,summary_file)
