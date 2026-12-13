"""Reconcile libtest names in a rust-host ZIP with source locations, not executed lines."""
import argparse
from collections import Counter, defaultdict
import csv
import hashlib
from pathlib import Path
import re
import zipfile


def crate(log):
    if log.startswith("dnsmasq-namespace-"):
        return "components/dnsmasq"
    if log == "odhcpd-private.log":
        return "components/odhcpd"
    name = re.split(r"-(?:test-|doc\.|example-)", log)[0]
    return {"benchmark": "tools/benchmark",
            "components-dnsmasq-platform": "components/dnsmasq/platform"}.get(
                name, name.replace("-", "/", 1))


def cases(text):
    # Some tests print diagnostics between the name and the final 'ok'.
    # Only use names from clean, completely accounted-for libtest summaries.
    parsed = re.findall(r"^test (.+?) \.\.\. (.*)$", text, re.M)
    summaries = re.findall(
        r"^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;", text, re.M)
    passed = sum(int(a) for a, _, _ in summaries)
    ignored = sum(int(c) for _, _, c in summaries)
    named = [(name, status.startswith("ignored")) for name, status in parsed]
    if ("test result: FAILED" in text or any(int(b) for _, b, _ in summaries)
            or len(named) != passed + ignored or sum(i for _, i in named) != ignored):
        raise ValueError("unreconciled test output")
    return named


def read_artifact(artifact):
    logs = defaultdict(list)
    with zipfile.ZipFile(artifact) as archive:
        files = archive.infolist()
        if sum(f.file_size for f in files) > 64 * 1024 * 1024:
            raise ValueError("unexpected archive size")
        for f in files:
            if not f.filename.endswith(".log"):
                continue
            name = Path(f.filename).name
            for test, ignored in cases(archive.read(f).decode(errors="replace")):
                logs[(crate(name), test)].append((name, ignored))
    if not logs:
        raise ValueError("no named tests")
    return logs


def read_table(path):
    with path.open(encoding="utf-8") as stream:
        return list(csv.DictReader(stream, delimiter="\t"))


def reconcile(ledger, artifact):
    logs = read_artifact(artifact)
    paths = {r["path"]: r["group"] for r in read_table(ledger / "files.tsv")}
    roots = sorted((p[:-11] for p in paths if p.endswith("/Cargo.toml")), key=len, reverse=True)
    by_name = defaultdict(list)
    for row in read_table(ledger / "units.tsv"):
        if row["kind"] != "body" or row["role"] != "test":
            continue
        path = row["path"]
        root = next((r for r in roots if path.startswith(r + "/")), "")
        by_name[(root, row["name"].split("::")[-1])].append((path, row["start"]))
    hits, counts = Counter(), defaultdict(Counter)
    with (ledger / "tests.tsv").open("x", encoding="utf-8", newline="") as stream:
        out = csv.writer(stream, delimiter="\t", lineterminator="\n")
        out.writerow(("crate", "case", "passed", "ignored", "definition", "line", "group"))
        for (root, name), runs in sorted(logs.items()):
            # Deliberately conservative for #[path], macro-generated tests and
            # duplicated names. Never infer test coverage from textual proximity.
            locations = by_name[(root, name.split("::")[-1])]
            path, line = locations[0] if len(locations) == 1 else ("-", "-")
            ignored = sum(i for _, i in runs)
            passed = len(runs) - ignored
            hits.update(passed=passed, ignored=ignored, distinct_pass=int(bool(passed)),
                        only_ignored=int(not passed), mapped_pass=int(bool(passed) and path != "-"))
            counts[root].update(passed=passed, ignored=ignored, distinct_pass=int(bool(passed)),
                                only_ignored=int(not passed), mapped_pass=int(bool(passed) and path != "-"))
            out.writerow((root, name, passed, ignored, path, line, paths.get(path, "-")))
    with (ledger / "ci.tsv").open("x", encoding="utf-8", newline="") as stream:
        out = csv.writer(stream, delimiter="\t", lineterminator="\n")
        out.writerow(("crate", *hits.keys()))
        for root, values in sorted(counts.items()):
            out.writerow((root, *(values[k] for k in hits)))
        out.writerow(("TOTAL", *hits.values()))
    print("tests.tsv", hashlib.sha256((ledger / "tests.tsv").read_bytes()).hexdigest(), dict(hits))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("ledger", type=Path)
    cli.add_argument("artifact", type=Path)
    args = cli.parse_args()
    reconcile(args.ledger, args.artifact)
