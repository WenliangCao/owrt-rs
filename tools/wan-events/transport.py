"""Verify the caller and libubus protocol framing with unnamed local pairs."""
import csv
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import replay


def verify(packets, output):
    wan = replay.REPO/"components/netifd/src/wan"
    model = (wan/"mod.rs").read_text()
    runtime = (wan/"runtime.rs").read_text()
    body = (replay.HERE/"transport.rs").read_text()
    body += "\n"+model[model.index("enum Call {"):model.index("/// All effects")]
    body += next(s for s in runtime.splitlines() if s.startswith("const TIMEOUT:"))
    body += "\n"+runtime[runtime.index("fn send("):runtime.index("fn sysctl(")]
    writer = csv.writer(output,lineterminator="\n")
    writer.writerow("target packets trials one_attempt_trace_B trace_sha256".split())
    source = packets.read_bytes()
    count = 0
    pos = 0
    while pos < len(source):
        assert source[pos] in (0,1)
        n = int.from_bytes(source[pos+1:pos+5],"big")
        assert 4 <= n <= 65540
        pos += 1+n
        count += 1
    assert pos==len(source) and count
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for package in ("platform","ubus"):
            shutil.copytree(replay.REPO/"components"/package,root/package,ignore=shutil.ignore_patterns("target"))
        crate = root/"ubus"
        src = crate/"src"
        (src/"offline_pair.rs").write_text(body)
        with (src/"lib.rs").open("a") as f:
            f.write("\nmod offline_pair;\n")
        conn = src/"conn.rs"
        old = "let stream = crate::connect::stream(path.unwrap_or(UBUS_SOCKET), deadline, cancelled)?;"
        code = conn.read_text()
        assert code.count(old)==1
        conn.write_text(code.replace(old,"let stream = crate::offline_pair::acquire(path);"))
        runs = []
        for target in ("host",replay.TARGET):
            flags = [] if target=="host" else ["--target",target]
            trace = root/target
            p = subprocess.run(["cargo","test","--locked","--lib",*flags,"--","--exact","offline_pair::frames"],
                               cwd=crate,env=dict(os.environ,WAN_PACKETS=str(packets.absolute()),
                                                 WAN_TRACE=str(trace),CARGO_NET_OFFLINE="true"),
                               capture_output=True,text=True)
            assert p.returncode==0 and "1 passed" in p.stdout, (target,p.stdout[-900:],p.stderr[-900:])
            wire = trace.read_bytes()
            assert len(wire) > len(source)
            writer.writerow([target,count,count*3,len(wire),hashlib.sha256(wire).hexdigest()])
            runs.append(wire)
        assert runs[0] == runs[1]
