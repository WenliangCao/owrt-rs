#!/usr/bin/env python3
"""Keep only public fixture observations, no local paths or captured data.
Verify committed evidence with no compiler, privileged operations or inputs.
"""
import json
from pathlib import Path
import re
import sys

import cost
import model

C = ["first", "warm", "clear", "restore", "ram"]
NATIVE = C + ["pending", "invalid", "stale", "layout", "pivot", "missing", "readonly",
              "archive", "ext-overlay", "ext-direct", "ext-error", "ext-empty",
              "malformed", "bad-mount", "mapped", "depth", "replacement", "reboot",
              "rebooted", "offline"]
IMAGES = {"baseline", "fallback", "native-only", "matched", "split", "shared"}
BACKENDS = {"mtd-blank", "mtd-first", "mtd-warm", "tail-first", "tail-driver", "tail-warm", "tail-reset",
            "gpt-blank", "gpt-first", "gpt-warm", "gpt-reset", "space", "nand", "rescue"}
POINTS = {"backing", "pending", "moved", "layout", "assembled", "proc", "pivot",
          "restored", "before-ready", "ready", "published", "committed", "inspected",
          "preserved", "partial", "erased", "verified", "unlinked", "complete"}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def verify(data):
    require(data["host"] == data["target"] and len(set(data["host"])) == 12,
            "unit results")
    graph = data["model"]
    reference = model.run()
    require(isinstance(reference, dict) and all(graph[k] == v for k, v in reference.items()),
            "state model")
    controls = graph["rejected_mutations"]
    require(len(controls) == 4 and all(model.run(k) == v for k, v in controls.items()),
            "mutation controls")
    app = data["build"]["fstools-rs"]["sha256"]
    report = data["profiles"]
    layouts = report["profiles"]
    require(set(layouts) == IMAGES | {"baseline-again"}, "profile coverage")
    require(layouts["baseline"] == layouts["baseline-again"], "unstable compression")
    require(report["closure"]["needed"] == ["sbin/factoryreset", "sbin/mount_root"],
            "closure")
    require(set(report["image_tests"]) == IMAGES, "image boots")
    for mode, checks in report["image_tests"].items():
        require(set(checks) == {"image-first", "image-next"}, "missing image case")
        for case, rows in checks.items():
            require(f"FS:ok:{case}" in rows and f"FS:profile:{mode}" in rows, "image mismatch")
        if mode in {"fallback", "native-only", "matched"}:
            require(layouts[mode]["mount"] == layouts[mode]["factoryreset"] == app, "applet")
        if mode in {"fallback", "native-only"}:
            require(report[mode + "_rollback_paths"] > 0, "missing rollback")
    for key, cases in [("stock", C), ("native", NATIVE)]:
        rows = data[key]
        require([s[6:] for s in rows if s.startswith("FS:ok:")] == cases, key)
        require(not any(s.startswith(("FS:FAIL", "FS:failed")) for s in rows), "failed boot")
        require(rows.count("FS:dot-retained") == (2 if key == "stock" else 0), "dot entries")
    checks = data["backends"]["checks"]
    require(data["backends"]["candidate"] == app and set(checks) == BACKENDS, "backends")
    require(all("FS:ok:" + case in rows for case, rows in checks.items()), "backend check")
    cuts = data["cuts"]
    require(cuts["recovery"] == app and set(cuts["cases"]) == POINTS, "recovery input")
    require(len(data["hits"]) == 19 and set(data["hits"]) == POINTS, "missed fault")
    for point, rows in cuts["cases"].items():
        require(any(s.startswith("FS:ok:recover-") for s in rows) and "FS:ready" in rows, point)
    result = data["cost"]
    require(result["inputs"]["R/mount_root"] == result["inputs"]["R/factoryreset"] == app,
            "timing used a different binary")
    for name in ("mount_root", "factoryreset"):
        entry = "mount" if name == "mount_root" else name
        require(result["inputs"]["C/" + name] == layouts["baseline"][entry], "timing baseline")
    matrix = result["samples"]
    require(len(matrix) == 5, "benchmark groups")
    metrics = {"first", "finish", "warm", "done", "decline", "after", "final", "reset"}
    for row in matrix:
        require(set(row) == {"c", "again", "rust"}, "unpaired comparison")
        for sample in row.values():
            require(set(sample) == metrics | {"twice", "reset-cycle"}, "missing timing")
            for key, values in sample.items():
                require(values["cpu_us"] == values["system_us"] + values["user_us"], "CPU sum")
                if key == "reset-cycle":
                    for field, number in values.items():
                        require(number == sum(sample[k][field] for k in ("reset", "after", "final")),
                                "reset accounting")
                else:
                    expected = {"done": 8, "decline": 8, "twice": 16}.get(key, 1)
                    require(values["count"] == expected, "wrong sample size")
    require(result["summary"] == cost.evaluate(matrix), "benchmark recomputation")
    for lang in ("c", "rust"):
        require(set(result["allocations"][lang]) == metrics, "missing counters")
    print("verified: paired samples, measurement gates, identities, models and guest receipts")


def extract(folder):
    def lines(name):
        return (folder / (name + ".log")).read_text().splitlines()

    report = {name: json.loads(lines(name)[-1]) for name in
              ("build", "model", "profiles", "backends", "cuts", "cost")}
    for platform in ("host", "target"):
        tests = [re.fullmatch(r"test ([a-z0-9_:]+) \.\.\. ok", line) for line in lines(platform)]
        report[platform] = sorted(m[1] for m in tests if m)
    for key in ("stock", "native"):
        report[key] = [s for s in lines(key) if s.startswith("FS:")]
    report["hits"] = [s[7:] for s in lines("cuts") if s.startswith("FS:CUT:")]
    verify(report)
    with (folder / "evidence.json").open("x") as out:
        json.dump(report, out, sort_keys=True, indent=2)
        out.write("\n")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("results.py REPORT_DIR | evidence.json")
    path = Path(sys.argv[1])
    if path.is_dir():
        extract(path)
    else:
        verify(json.loads(path.read_text()))
