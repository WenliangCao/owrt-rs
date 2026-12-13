"""Reuse #28's handler projector; feed it the actual matched callback rows."""
import csv
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import replay

DRIVER = r'''
use owrt_uci::model::{Bytes,OptionValue};

fn main() {
    let packets = std::fs::read("packets").unwrap();
    let mut input = packets.as_slice();
    while !input.is_empty() {
        let kind = input[0];
        let length = u32::from_be_bytes(input[1..5].try_into().unwrap()) as usize;
        let payload = &input[5..length+1];
        input = &input[length+1..];
        let fields: Vec<_> = blob::fields(payload).collect();
        let find = |key| fields.iter().find(|f| f.name == key).unwrap();
        if kind == 1 {
            let name = find("name").as_str().unwrap();
            let request = owrt_ubus::convert::fields_to_json(payload).unwrap().to_compact();
            let config = config::dynamic_interface(name,dynamic_options(&fields,None));
            assert_eq!(config.proto,find("proto").as_str().unwrap());
            println!("D {name} {request}");
            continue;
        }
        assert_eq!(kind,0);
        let name = find("interface").as_str().unwrap();
        assert_eq!(find("action").as_u32(),Some(0));
        assert_eq!(find("keep").as_bool(),Some(false));
        if !find("link-up").as_bool().unwrap() {
            // notify_proto does not call apply_proto_link on a withdrawal.
            println!("W {name}");
            continue;
        }
        for fail in [0,1] {
            let state = State::Setup;
            let default = true;
            // FIXTURE
            for step in 0..3 {
                d.sys.writes = 0;
                d.sys.fail = if step == 1 {fail} else {0};
                let status = d.apply_proto_link(name,&fields);
                assert_eq!(status,status::OK);
                let dns = std::fs::read_to_string(&d.resolvconf).unwrap();
                println!("U {fail} {step} {name} {dns:?} {:?} {:?} {:?}",d.sys.calls,d.interfaces,d.prefixes);
                d.sys.calls.clear();
            }
        }
    }
}
'''


def verify(packets, output):
    tool = replay.REPO/"tools/roadmap"
    code = replay.checked(tool/"entry.py","5345e9b1c5f0fcf8a303359d33e750024ae5a142ae8541db0fb5929841f3b690").decode()
    template = replay.checked(tool/"entry.rs","f50f04e64e9b9565dbbf97435ea7ac8940972d53f0bf056a8c8bd883b8c9e369").decode()
    scope = {"__file__":str(tool/"entry.py")}
    exec(compile(code[:code.index("out = csv.writer")],"entry.py","exec"),scope)
    setup = template[template.index("    let mut i = Interface::new"):template.index("    for step in 0..5")]
    setup = setup.replace('"wan"', "name")
    writer = csv.writer(output,lineterminator="\n")
    writer.writerow("target up_steps withdrawals dynamic trace_bytes trace_sha256".split())
    with tempfile.TemporaryDirectory() as sources:
        crate = scope["project"](Path(sources),False)
        src = crate/"src/main.rs"
        original = (replay.REPO/"components/netifd/src/main.rs").read_text()
        static = original[original.index("const STATIC_PARAMS:"):].split("\n];",1)[0] + "\n];\n"
        src.write_text(template[:template.index("fn sample(")] + static +
                       scope["extract"](original,"dynamic_options") + DRIVER.replace("// FIXTURE",setup))
        runs = []
        for target in ("host",replay.TARGET):
            flags = [] if target=="host" else ["--target",target]
            subprocess.run(["cargo","build","--locked","--offline","--bin","netifd-rs",*flags],
                           cwd=crate,check=True,env=dict(os.environ,CARGO_PROFILE_DEV_DEBUG="0"))
            exe = crate/"target"/("" if target=="host" else target)/"debug/netifd-rs"
            cmd = [exe] if target=="host" else [shutil.which("qemu-aarch64"),exe]
            with tempfile.TemporaryDirectory() as d:
                shutil.copyfile(packets,Path(d)/"packets")
                p = subprocess.run(cmd,cwd=d,env={},timeout=180,capture_output=True,check=True)
            steps = [sum(row.startswith(kind) for row in p.stdout.splitlines()) for kind in (b"U ",b"W ",b"D ")]
            assert all(steps) and steps[0]%6 == 0
            writer.writerow([target,*steps,len(p.stdout),hashlib.sha256(p.stdout).hexdigest()])
            runs.append((p.stdout,p.stderr))
    assert runs[0] == runs[1]
