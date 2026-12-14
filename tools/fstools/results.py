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
              "rebooted", "arm-offline", "no-overlay", "offline"]
IMAGES = {"baseline", "fallback", "native-only", "matched", "split", "shared"}
BACKENDS = {"mtd-blank", "mtd-first", "mtd-warm", "tail-first", "tail-driver", "tail-warm", "tail-reset",
            "gpt-blank", "gpt-first", "gpt-warm", "gpt-reset", "no-overlay-first", "space", "nand", "rescue"}
POINTS = {"backing", "pending", "moved", "layout", "assembled", "proc", "pivot",
          "restored", "before-ready", "ready", "published", "committed", "inspected",
          "preserved", "partial", "erased", "verified", "unlinked", "complete"}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def verify(data):
    require(data["host"] == data["target"] and len(data["host"]) == len(set(data["host"])) == 12,
            "unit results")
    graph = data["model"]
    reference = model.run()
    require(isinstance(reference, dict) and all(graph[k] == v for k, v in reference.items()),
            "state model")
    controls = graph["rejected_mutations"]
    require(set(controls) == {"pending-is-an-order", "clear-before-sync", "ignore-binding",
                              "drop-upgrade"} and all(isinstance(v, str) and model.run(k) == v
                                                      for k, v in controls.items()),
            "mutation controls")
    app = data["build"]["fstools-rs"]["sha256"]
    report = data["profiles"]
    layouts = report["profiles"]
    require(set(layouts) == IMAGES | {"baseline-again"}, "profile coverage")
    require(layouts["baseline"] == layouts["baseline-again"], "unstable compression")
    require(layouts["baseline"]["squashfs"] == {
        "bytes": 10206456, "sha256": "3749b265fcfe5717ba78722df13d1cf65cc5963dafccb13050e75515a8826050"},
        "unexpected stock image")
    for mode, keys in [("split", ("mount_root", "factoryreset")), ("shared", ("shared", "shared"))]:
        for entry, name in zip(("mount", "factoryreset"), keys):
            require(layouts[mode][entry] == data["build"][name]["sha256"], "trial binary")
    for mode in ("native-only", "fallback", "split", "shared", "matched"):
        require(layouts[mode]["payload_inodes"] == {"fallback": 4, "split": 2}.get(mode, 1),
                "applet layout")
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
        who = "c" if key == "stock" else "rust"
        require([s for s in rows if s.startswith("FS:phase:")] ==
                [f"FS:phase:{case}:{who}" for case in cases], "guest identity")
        require({"FS:restored", "FS:scheduled", "FS:refused", "FS:temporary"} <= set(rows),
                "missing compatibility assertion")
        require(not any(s.startswith(("FS:FAIL", "FS:failed")) for s in rows), "failed boot")
        require(rows.count("FS:dot-retained") == (2 if key == "stock" else 0), "dot entries")
    require({"FS:confirmed-once", "FS:deferred", "FS:new-uuid-survived",
             "FS:limit-refused", "FS:reboot-request",
             "FS:conflict-preserved"} <= set(data["native"]), "missing refusal assertion")
    for marker, count in (("FS:content-intact", 3), ("FS:external-checked", 4), ("FS:intact", 4)):
        require(data["native"].count(marker) == count, "failure cases")
    checks = data["backends"]["checks"]
    require(data["backends"]["candidate"] == app and set(checks) == BACKENDS, "backends")
    require(all("FS:ok:" + case in rows for case, rows in checks.items()), "backend check")
    for case, marker in [("mtd-blank", "FS:blank-refused"), ("gpt-blank", "FS:blank-refused"),
                         ("tail-driver", "FS:temporary"), ("space", "FS:full-intact"),
                         ("no-overlay-first", "FS:no-superblock"),
                         ("nand", "FS:nand-upgrade"), ("rescue", "FS:stock-rescue")]:
        require(marker in checks[case], case)
    cuts = data["cuts"]
    require(cuts["recovery"] == app and set(cuts["cases"]) == POINTS, "recovery input")
    require(len(data["hits"]) == 19 and set(data["hits"]) == POINTS, "missed fault")
    for point, rows in cuts["cases"].items():
        phase = ("finish" if point in ("before-ready", "ready")
                 else point if point in ("published", "committed")
                 else "reset" if point in ("inspected", "preserved", "partial", "erased",
                                            "verified", "unlinked", "complete") else "boot")
        require({f"FS:ok:recover-{phase}", "FS:ready", "FS:persistent"} <= set(rows), point)
        require("FS:data" in rows if phase in ("boot", "finish") or "FS:undurable-request-absent" in rows
                else "FS:cleared" in rows, "missing recovery observation")
        require("FS:undurable-request-absent" not in rows or point == "published",
                "lost confirmed request")
    result = data["cost"]
    require(result["inputs"]["R/mount_root"] == result["inputs"]["R/factoryreset"] == app,
            "timing used a different binary")
    for name in ("mount_root", "factoryreset"):
        entry = "mount" if name == "mount_root" else name
        require(result["inputs"]["C/" + name] == layouts["baseline"][entry], "timing baseline")
    for path, name in [("measure", "measure"), ("meter/C/mount_root", "meter-mount_root"),
                       ("meter/C/factoryreset", "meter-factoryreset"),
                       ("meter/R/mount_root", "meter-rust"), ("meter/R/factoryreset", "meter-rust")]:
        require(result["inputs"][path] == data["build"][name]["sha256"], "measurement input")
    matrix = result["samples"]
    require(len(matrix) == 5, "benchmark groups")
    metrics = {"first", "finish", "warm", "done", "decline", "after", "final", "reset"}
    for row in matrix:
        require(set(row) == {"c", "again", "rust"}, "unpaired comparison")
        for sample in row.values():
            require(set(sample) == metrics | {"twice", "reset-cycle"}, "missing timing")
            for key, values in sample.items():
                fields = set(cost.FIELDS) | {"cpu_us"}
                if key == "reset-cycle":
                    fields -= {"peak_kib", "count"}
                require(set(values) == fields and all(type(n) is int and n >= 0 for n in values.values()),
                        "invalid raw timing")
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
        for values in result["allocations"][lang].values():
            require(set(values) == {"direct_calls", "requested_bytes"} and
                    all(type(n) is int and n >= 0 for n in values.values()), "invalid counters")
    print("verified: paired samples, measurement gates, identities, models and guest receipts")


def mutation_checks(data):
    """Negative receipts that must not pass even if their totals still match."""
    from copy import deepcopy
    require(model.run("retry-with-no-progress") == "progress", "cycle detection")
    probes = [
        (("profiles", "profiles", "native-only", "payload_inodes"), 3, "applet layout"),
        (("profiles", "image_tests", "fallback", "image-next"), ["FS:ok:image-next"],
         "image mismatch"),
        (("hits", 0), data["hits"][1], "missed fault"),
        (("cuts", "cases", "committed"), data["cuts"]["cases"]["before-ready"],
         "committed"),
        (("cost", "inputs", "R/mount_root"), data["cuts"]["instrumented"],
         "timing used a different binary"),
        (("cost", "samples", 0, "rust", "done", "count"), 7, "wrong sample size"),
        (("cost", "samples", 0, "c", "reset-cycle", "wall_us"),
         1 + data["cost"]["samples"][0]["c"]["reset-cycle"]["wall_us"], "reset accounting"),
        (("cost", "summary", "first", "cpu_us", "c"), -1, "benchmark recomputation"),
    ]
    for path, replacement, reason in probes:
        broken = deepcopy(data)
        parent = broken
        for key in path[:-1]:
            parent = parent[key]
        parent[path[-1]] = replacement
        try:
            verify(broken)
        except ValueError as error:
            if str(error) == reason:
                continue
            raise
        raise ValueError(f"surviving negative control: {reason}")
    print(f"rejected {len(probes)} inconsistent records and a non-progressing model")


def diagnostics(data, extra):
    """These supplemental samples cannot replace or qualify primary data."""
    previous = extra["previous"]["cost"]
    require(previous["inputs"]["R/mount_root"] != data["build"]["fstools-rs"]["sha256"]
            and len(previous["samples"]) == 5
            and previous["summary"] == cost.evaluate(previous["samples"]), "old timing")
    require(extra["order"]["rom"] != extra["as_installed"]["rom"], "identical comparison roots")
    for mode in ("order", "as_installed"):
        check_order(data, extra[mode])
    print("verified: previous five groups and two sets of five supplemental refusal pairs")


def check_order(data, probe):
    import order
    require(probe["inputs"] == data["cost"]["inputs"] and len(probe["groups"]) == 5,
            "refusal control inputs")
    for group in probe["groups"]:
        require(set(group) == {"c", "rust"}, "refusal pair")
        for batches in group.values():
            require(set(batches) == set(order.ORDER), "refusal cases")
            for key, batch in batches.items():
                require(batch["count"] == order.ORDER[key] and set(batch) == set(cost.FIELDS)
                        and all(type(v) is int and v >= 0 for v in batch.values()),
                        "refusal batch")
    require(probe["summary"] == order.evaluate(probe["groups"]), "refusal summary")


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
    mutation_checks(report)
    with (folder / "evidence.json").open("x") as out:
        json.dump(report, out, sort_keys=True, indent=2)
        out.write("\n")


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        raise SystemExit("results.py REPORT_DIR | evidence.json [diagnostics.json]")
    path = Path(sys.argv[1])
    if path.is_dir():
        require(len(sys.argv) == 2, "diagnostics require a committed receipt")
        extract(path)
    else:
        report = json.loads(path.read_text())
        verify(report)
        mutation_checks(report)
        if len(sys.argv) == 3:
            diagnostics(report, json.loads(Path(sys.argv[2]).read_text()))
