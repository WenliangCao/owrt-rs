"""Fault-inject only in the isolated execution tree; never call a service."""
import csv
from pathlib import Path
import subprocess
import tempfile

import replay


def check(lab, output):
    out = csv.writer(output,lineterminator="\n")
    out.writerow("target case sent exit".split())
    fields = dict(lab.ctx["v6"], DYNAMIC="1", AFTR="aftr.example.test",
                  RA_HOPLIMIT="72", RA_MTU="1400", RA_REACHABLE="20", RA_RETRANSMIT="30")
    clean, err, stock, _ = lab.replay(6,"bound",fields,"release",plugins="D")
    assert not err and not stock and len(clean[4]) == 3
    for target in ("host", "arm"):
        def trial(name, modify, expected=clean, warning=True):
            result, err, fallback, _ = lab.replay(6,"bound",fields,target,plugins="D",modify=modify)
            assert result == expected, (target, name, replay.diff(expected, result))
            assert not fallback and bool(err) == warning, (name,fallback,err)
            assert b"aftr.example.test" not in err and b"2001:db8" not in err
            out.writerow([target,name,len(result[-1]),result[0]])

        for step in ("connect","lookup","error-status","lost-ack"):
            expected = (*clean[:4],clean[4][1:]) if step in ("connect","lookup") else clean
            trial(step,lambda d,_:replay.write(d,"fault",step),expected)
        # Keep the published receipt independent of directory iteration.
        for key in sorted(clean[2], reverse=True):
            def no_file(d, _):
                path = d/key
                path.unlink()
                path.mkdir()
            state = clean[2].copy()
            del state[key]
            trial("no-"+Path(key).name,no_file,(*clean[:2],state,*clean[3:]),
                  not key.endswith(("/hop_limit", "/mtu")))

        no_zone, _, _, _ = lab.replay(6,"bound",fields,"release",plugins="D",
            modify=lambda d,_:(d/"no-zone").touch())
        trial("no-fw3",lambda d,_:(d/"sbin/fw3").unlink(),no_zone,False)
        trial("overlong-zone",lambda d,_:replay.script(d/"sbin/fw3", "printf '%01100d' 1"),no_zone,False)

        def unavailable(d, _):
            (d/"etc/owrt-dhcp-stock").touch()
            (d/"bin/stock").unlink()
        result, err, fallback, _ = lab.replay(6,"bound",fields,target,plugins="D",modify=unavailable)
        assert result[0] == 1 and not result[4] and err and not fallback
        assert result[2]["proc/sys/net/ipv6/conf/fixture0/hop_limit"] == b"64\n"
        out.writerow([target,"no-stock-exec",0,1])

        # An interpreter failure must not enter the normal daemon or run an
        # arbitrary file. No fixture has access to a real ubus socket.
        prefix = [lab.host] if target == "host" else [lab.q,lab.arm]
        for tag,args,rc in [
            ("unknown-path",["./unrelated.script","bound"],2),
            ("bad-device",[replay.CALLBACK[6],"not a device","bound"],1),
            ("empty-device",[replay.CALLBACK[6],"","bound"],1),
            ("missing-action",[replay.CALLBACK[6],"fixture0"],1),
            ("missing-action4",[replay.CALLBACK[4]],1),
        ]:
            with tempfile.TemporaryDirectory() as d:
                result = subprocess.run([*prefix,"--wan-event",*args],cwd=d,env={},
                                        capture_output=True,timeout=10)
                assert result.returncode == rc and not list(Path(d).iterdir())
                out.writerow([target,tag,0,rc])

        # Boundary fallback is all-or-nothing, even when it is a field
        # invisible to a hook-free planner that exhausts admission credit.
        for tag,opaque in [("bytes", "a" * 62000), ("words", "a " * 2049), ("nonutf8",b"\xf1")]:
            result,err,stock,_ = lab.replay(6,"bound",dict(fields,opaque=opaque),target,plugins="D")
            assert stock == b"stock\n" and not err and result == clean, (target,tag,err)
            out.writerow([target,tag,len(result[-1]),result[0]])
