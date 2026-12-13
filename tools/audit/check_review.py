"""Check the two pinned Rust inventories, not semantic or runtime coverage.

Uses only Python's standard library and a full local git history.
Pass --checkout to also reject drift in the tracked Rust working files.
"""
import argparse
from collections import Counter
import csv
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess as sp
import tarfile

ROOT = Path(__file__).resolve().parents[2]
REVIEW = ROOT / "docs/reviews"
RULES = "docs/RUST_GUIDELINES.md"


def git(*args):
    return sp.check_output(["git", *args], cwd=ROOT)


def identity(body):
    return str(len(body.splitlines())), hashlib.sha256(body).hexdigest()


def inventory(info):
    tree = info["tree"]
    if not re.fullmatch("[0-9a-f]{40}", tree):
        raise ValueError("expected a full git tree id")
    # Tree ids also work on mirrors with different commit metadata.
    if git("cat-file", "-t", tree).strip() != b"tree":
        raise ValueError(tree)
    source = {}
    with tarfile.open(fileobj=io.BytesIO(git("archive", tree))) as archive:
        for member in archive:
            if member.isfile() and (member.name.endswith(".rs") or member.name == RULES):
                source[member.name] = archive.extractfile(member).read()
    rules = set(re.findall(r"\bM-[A-Z0-9-]+", source.pop(RULES).decode()))
    if len(source) != info["rust_files"]:
        raise ValueError((tree, "Rust inventory count", len(source)))
    return {path: identity(body) for path, body in source.items()}, rules


def patch_counts(start, end):
    diff = git("diff", "--no-color", "--no-ext-diff", "--no-renames",
               "--src-prefix=a/", "--dst-prefix=b/", "--diff-algorithm=myers",
               "--indent-heuristic", "--no-textconv", "-U0", start, end, "--", "*.rs")
    counts = Counter()
    path = None
    for line in diff.decode().splitlines():
        if line.startswith("diff --git "):
            path = None
        elif path is None and line.startswith("+++ b/"):
            path = line[6:]
        elif line.startswith("@@ "):
            if path is None:
                raise ValueError("unsupported patch shape")
            counts[path] += 1
    return counts


def verify(folder, checkout):
    meta = json.loads((folder / "engineering-review.json").read_bytes())
    before, _ = inventory(meta["original"])
    after, rules = inventory(meta["reviewed"])
    changes = patch_counts(meta["original"]["tree"], meta["reviewed"]["tree"])
    if before.keys() - after.keys() or changes.keys() != {
            path for path in after if before.get(path) != after[path]}:
        raise ValueError("unexpected changed sources")
    if checkout:
        files = git("ls-files", "-z", "--", "*.rs").decode().split("\0")[:-1]
        if {f: identity((ROOT / f).read_bytes()) for f in files} != after:
            raise ValueError("tracked Rust files differ from the reviewed tree")
    ledger = folder / "engineering-rust.csv"
    if hashlib.sha256(ledger.read_bytes()).hexdigest() != meta["rust_ledger_sha256"]:
        raise ValueError("ledger digest")
    states = Counter()
    with ledger.open(encoding="utf-8", newline="") as stream:
        for row in csv.DictReader(stream):
            path = row["file"]
            if after.pop(path, None) != (row["lines"], row["sha256"]):
                raise ValueError((path, "current contents"))
            if before.get(path, ("", "")) != (row["original_lines"], row["original_sha256"]):
                raise ValueError((path, "original contents"))
            status = ("new" if path not in before else
                      "patched" if changes[path] else "original")
            if row["read"] != status or row["patches"] != str(changes[path]):
                raise ValueError((path, "reading scope"))
            ids = row["rules"].split()
            if (not ids or set(ids) - rules or len(ids) != len(set(ids))
                    or not row["conclusion"].strip()):
                raise ValueError((path, "rule IDs or conclusion"))
            states[status] += 1
    if after:
        raise ValueError(("missing review rows", sorted(after)))
    print("Rust file identities and patch counts:", dict(states))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checkout", action="store_true")
    verify(REVIEW, parser.parse_args().checkout)
