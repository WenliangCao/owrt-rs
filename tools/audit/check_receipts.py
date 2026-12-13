"""Check only the terminal receipt comparisons, not the privileged harnesses.

The archived and current fragments are reviewed and hash pinned. A change
to one of those boundaries must fail closed, never execute new setup code.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import sys
from tempfile import TemporaryDirectory


TOOLS = Path(__file__).resolve().parent.parent
CASES = {
    "radio": ("r60_wireless_handler_diff.sh",
              "ed4a46dd84634fa34b78a9a26cc90f6051a97b8dae2f8560a55d8677df9ab9d5",
              "18c25f07711049f7f504ac9ca022d305f5034659d499641e188c3f2d5730ab53"),
    "size": ("r83_logd_oversize_read.sh",
             "cc72de8033e7d3195b8ac1c77280d23e1acece568402e1f41b7316ed32f90ec8",
             "50cb9a4b0e29164bf80571cc933929a37c1eb0bff90b9fa9db1242b73a348e99"),
    "wrap": ("r83_logd_ring_wrap.sh",
             "96849f1516acc83cd1fd774401f8cec677e0a38e9b78c969c4ba51312044c0da",
             "5433effff8d666530288b90333fa5b4e6b78f77570e67e3a65587b959476ff1e"),
}


def fragment(kind, before):
    name, original, current = CASES[kind]
    source = (sp.check_output(["git", "show", "9ff2a206:tools/" + name],
                              cwd=TOOLS, text=True) if before else (TOOLS / name).read_text())
    if kind == "radio":
        launch = 'python3 - "$out/c-status.json" "$out/rs-status.json" '
        if not before:
            launch += '"$MODE" "$CMDS" '
        marker = launch + "<<'PY' || rc=1\n"
        if source.count(marker) != 1:
            raise ValueError((name, "unexpected status arguments"))
        script = source.split(marker)[1].split("\nPY\n")[0]
    else:
        start = "field() {" if kind == "size" else "records() {"
        script = "tmp=$1\n" + source[source.index(start):].replace("\nrun_impl c\nrun_impl rs\n", "\n")
    digest = hashlib.sha256(script.encode()).hexdigest()
    if digest != (original if before else current):
        raise ValueError((name, "unreviewed receipt code", digest))
    return script


def radio():
    def data(**changes):
        ready = dict(up=True, pending=False, retry_setup_failed=False)
        return json.dumps({"radio0": ready, "radio1": {**ready, **changes}})

    yield "ready", True, data(), data()
    yield "different", False, data(), data(up=False)
    failed = data(up=False, retry_setup_failed=True)
    yield "expected-failure-state", True, failed, failed, "fail", "no"
    yield "commanded", True, failed, failed, "flood", "yes"
    yield "key-order", False, data(), json.dumps(dict(reversed(json.loads(data()).items())))
    for label, value in [
        ("empty", ""), ("invalid", "{"), ("missing", "{}"), ("not-object", "[]"),
        ("only-one", json.dumps({"radio0": json.loads(data())["radio0"]})),
        ("numeric", data(up=1)), ("stalled", data(up=False)),
        ("pending", data(pending=True)), ("failure", data(retry_setup_failed=True)),
    ]:
        yield label, False, value, value


def size():
    for token in ["1", "255", "0", "", "-1", "bad", "256", None, "2\noversize_rc=0", "2\noversize_rc="]:
        rc = "" if token is None else f"oversize_rc={token}\n"
        text = ("filled=3\n" + rc + "still_listed=1\nwrite_rc=0\n"
                "marker_read=1\nlogread_marker=1\ndaemon_alive=1\n")
        yield f"status-{token!r}", token in ("1", "255"), text, text
        if token == "1":
            yield "dead", False, text, text.replace("daemon_alive=1", "daemon_alive=0")


def wrap():
    rows = [dict(msg=f"r{i}_sss", id=i, source=1) for i in range(314, 320)]

    def records(items):
        return json.dumps({"log": items}, indent=2) + "\n"

    lines = "".join(f"user.info {row['msg']}\n" for row in rows)
    ok = {"read-all.json": records(rows), "read-5.json": records(rows[-5:]), "logread.txt": lines}
    yield "matching", True, ok, ok
    yield "different", False, ok, {**ok, "logread.txt": lines + "extra\n"}
    for label, values in [
        ("empty-limited", {"read-5.json": records([])}),
        ("short-limited", {"read-5.json": records(rows[-4:])}),
        ("old-limited", {"read-5.json": records(rows[:5])}),
        ("empty-logread", {"logread.txt": ""}), ("error-logread", {"logread.txt": "error\n"}),
        ("writes-failed", {"errors.txt": "write 1 failed\n"}),
    ]:
        yield label, False, {**ok, **values}, {**ok, **values}


def trial(kind, script, path, left, right, mode="flood", commands="no"):
    for side, value in (("c", left), ("rs", right)):
        d = path / ("out-" + side)
        d.mkdir()
        entries = value if kind == "wrap" else {"verdict.txt": value}
        for name, text in entries.items():
            (d / name).write_text(text)
    if kind == "radio":
        cmd = [sys.executable, "-IB", "-c", script, "out-c/verdict.txt", "out-rs/verdict.txt",
               mode, commands]
    else:
        cmd = ["/bin/sh", "-eu", "-c", script, "receipts", "."]
    run = sp.run(cmd, cwd=path, capture_output=True, env={"PATH": os.defpath, "LC_ALL": "C"},
                 timeout=10)
    if run.returncode not in (0, 1) or run.stderr:
        raise ValueError((kind, "receipt execution", run.returncode, run.stderr))
    return run.returncode == 0


def main():
    for kind, fixtures in (("radio", radio), ("size", size), ("wrap", wrap)):
        for before in [True, False]:
            script = fragment(kind, before)
            missed = []
            for label, expected, *args in fixtures():
                with TemporaryDirectory() as tmp:
                    passed = trial(kind, script, Path(tmp), *args)
                if passed != expected:
                    if expected or not before:
                        raise ValueError((kind, label, "unexpected verdict"))
                    missed.append(label)
            if before and not missed:
                raise ValueError((kind, "baseline did not reproduce a false positive"))
            print(kind, "old" if before else "new", len(missed), "false positives:", missed)


if __name__ == "__main__":
    main()
