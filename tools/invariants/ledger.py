"""Generate file, module, function and control-site ledgers; no source execution."""
from bisect import bisect_left
from collections import Counter, defaultdict
from contextlib import ExitStack
import csv
from hashlib import sha256
import json
from pathlib import Path
import subprocess as sp
import sys

import tree_sitter as ts
import tree_sitter_bash
import tree_sitter_c
import tree_sitter_python
import tree_sitter_rust

from coverage import TARGETS


LANG = {
    "rs": tree_sitter_rust, "c": tree_sitter_c, "py": tree_sitter_python,
    "sh": tree_sitter_bash,
}
PARSERS = {k: ts.Parser(ts.Language(v.language())) for k, v in LANG.items()}
ROUTINES = {"function_item", "function_signature_item", "function_definition"}
SITES = set("""
if_expression else_clause match_arm try_expression loop_expression while_expression
for_expression return_expression break_expression continue_expression closure_expression
await_expression if_statement elif_clause case_item while_statement for_statement
for_in_clause return_statement break_statement continue_statement except_clause
case_statement conditional_expression try_statement match_statement
""".split())
FOCUS = {
    "netifd/src/ip": "P1,P2,P3", "netifd/src/main": "P1", "netifd/src/proto": "P1-input",
    "netifd/src/config": "P2-hints", "netifd/src/interface": "P1-output",
    "odhcpd/src/dhcpv6": "P4", "odhcpd/src/model": "P3,P5", "rpcd/src/rtnl": "P3",
    "fw4/src/ip": "P3", "ubus/src/json": "J1", "ubus/src/digest": "B1",
    "reload-config/src/md5": "B1", "uci/src/ops": "B2", "dnsmasq/src/dhcp/allocation": "B2",
    "procd/src/trigger": "B3", "httpd/src/http": "B4", "logd/src/ring": "B5",
    "ubusd/src/obj": "B6", "ubusd/src/server": "B6-guards", "benchmark/src/fw4_output": "B7",
    "owrt-tools/src/bench/stats": "N1,N2", "owrt-tools/src/bench/candidate": "N1",
    "owrt-tools/src/bench/candidate_tests": "N1", "owrt-tools/src/main": "N1-entry",
}
CHANGED = {"netifd/src/ip", "netifd/src/main", "owrt-tools/src/bench/stats",
           "owrt-tools/src/bench/candidate", "owrt-tools/src/bench/candidate_tests"}
READ = {"netifd/src/ip", "owrt-tools/src/bench/stats", "odhcpd/src/model", "fw4/src/ip"}


def group(path):
    parts = path.split("/")
    if path.startswith("components/dnsmasq/src/") and len(parts) > 4:
        return "dnsmasq/" + parts[3]
    if path.startswith("components/dnsmasq/platform/"):
        return "dnsmasq/abi"
    if path.startswith("components/"):
        return parts[1]
    if path.startswith("tools/owrt-tools/src/bench/"):
        return "bench"
    if path.startswith("tools/") and len(parts) > 2:
        return "tools/" + parts[1]
    return "host" if path.startswith("tools/") else parts[0]


def observed(root, tests):
    sites = defaultdict(dict)
    identity = {}
    for directory, binary in TARGETS:
        name = binary or directory.replace("/", "-")
        data = json.loads((root / (name + ".json")).read_text())
        for test in data["selected"]:
            tests.writerow([name, test])
        for path, entry in data["files"].items():
            if identity.setdefault(path, entry["sha256"]) != entry["sha256"]:
                raise ValueError(f"mismatched source snapshots: {path}")
            for line, col, hit in entry["sites"]:
                pos = (line, col)
                sites[path][pos] = hit or sites[path].get(pos, False)
    return sites, identity


def label(node):
    if node is None:
        return ""
    return " ".join(node.text.decode(errors="replace").split())[:100]


def routine_name(node):
    if node.child_by_field_name("name"):
        return label(node.child_by_field_name("name"))
    # C's function declarator can be a nested pointer declarator.
    d = node.child_by_field_name("declarator")
    while d and d.child_by_field_name("declarator"):
        d = d.child_by_field_name("declarator")
    return label(d)


def analyze(path, data, parser, regions, rows):
    counts = Counter()
    names = []
    points = sorted(regions)
    hit = sorted(k for k, yes in regions.items() if yes)

    def visit(node, scope=""):
        kind = node.type
        first = (node.start_point.row + 1, node.start_point.column + 1)
        end = (node.end_point.row + 1, node.end_point.column + 1)
        mapped = bisect_left(points, end) - bisect_left(points, first)
        positive = bisect_left(hit, end) - bisect_left(hit, first)
        location = [path, *first, *end, scope]
        if node.is_error or node.is_missing:
            counts["parse_gaps"] += 1
            rows["parse"].writerow(location + [kind])
        if kind in {"impl_item", "mod_item", "trait_item", "class_definition"}:
            name = label(node.child_by_field_name("type" if kind == "impl_item" else "name"))
            category = kind if kind != "mod_item" else ("inline" if node.child_by_field_name("body") else "external")
            counts[category] += 1
            rows["modules"].writerow(location + [category, name])
            scope += name + "::"
        if kind in ROUTINES:
            name = routine_name(node)
            role = "signature" if kind == "function_signature_item" else "body"
            counts[role] += 1
            if role == "body":
                counts["hit_body"] += int(bool(positive))
                counts["mapped_body"] += int(bool(mapped))
                names.append(name)
            rows["routines"].writerow(location + [role, name, mapped, positive])
            scope += name + f"@{first[0]}::"
        if kind in SITES or (kind == "binary_expression" and label(node.child_by_field_name("operator")) in {"&&", "||"}):
            counts["site"] += 1
            counts["hit_site"] += int(bool(positive))
            rows["flow"].writerow(location + [kind, mapped, positive])
        if kind in {"call_expression", "call", "macro_invocation"}:
            # Syntactic labels, not resolved call targets.
            target = node.child_by_field_name("macro" if kind == "macro_invocation" else "function")
            if target and target.type in {"field_expression", "attribute"}:
                target = target.child_by_field_name("field") or target.child_by_field_name("attribute")
            counts["call"] += 1
            rows["calls"].writerow(location + [kind, label(target), mapped, positive])
        for child in node.named_children:
            visit(child, scope)

    if parser:
        visit(parser.parse(data).root_node)
    return counts, names


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: python3 tools/invariants/ledger.py OBSERVED OUTSIDE_REPO_DIR")
    root, out = map(Path, sys.argv[1:])
    if out.resolve().is_relative_to(Path.cwd()):
        raise SystemExit("do not overwrite recorded results")
    out.mkdir(parents=True, exist_ok=True)
    loc = ["file","line","col","end_line","end_col","scope"]
    cov = ["mapped","positive"]
    totals = defaultdict(Counter)
    with ExitStack() as cleanup:
        def table(name, header):
            f = cleanup.enter_context((out / (name+".tsv")).open("w", newline=""))
            w = csv.writer(f, delimiter="\t", lineterminator="\n")
            w.writerow(header)
            return w

        rows = {k:table(k, loc+fields) for k,fields in {
            "parse":["node"], "modules":["kind","name"],
            "routines":["kind","name"]+cov, "flow":["kind"]+cov, "calls":["kind","name"]+cov,
        }.items()}
        sites, identity = observed(root, table("tests", ["target","passed"]))
        files = table("files", ["path","group","sha256","lines","grammar","parse_gaps","bodies","flow","calls"])
        rust = table("rust", ["path","lines","sha256","read","group","rules","focus","bodies","mapped","hit",
                             "flow","span_hit","disposition","first_named_body"])
        tracked = sp.check_output(["git","ls-files","-z"]).decode().split("\0")
        for path in sorted(tracked):
            if not path or path.startswith(("tools/invariants/", "docs/reviews/invariants/")):
                continue  # do not recurse into the apparatus or its results
            p = Path(path)
            data = p.read_bytes()
            digest = sha256(data).hexdigest()
            if path in identity and digest != identity[path]:
                raise ValueError(f"stale instrumentation: {path}")
            lang = p.suffix[1:]
            if lang in {"init", "hotplug"} or data.startswith((b"#!/bin/sh", b"#!/usr/bin/env bash")):
                lang = "sh"
            if lang not in PARSERS:
                lang = "inventory"
            lines = len(data.splitlines())
            c, names = analyze(path, data, PARSERS.get(lang), sites.get(path,{}), rows)
            c.update(files=1, lines=lines, observed_files=int(bool(c["hit_body"])))
            totals[lang].update(c)
            files.writerow([path,group(path),digest,lines,lang,c["parse_gaps"],c["body"],c["site"],c["call"]])
            if lang != "rs":
                continue
            key = path.split("/",1)[1][:-3]
            read = "full" if key in READ else "section" if key in FOCUS else "not-claimed"
            rules = "M-STATIC-VERIFICATION"
            if b"unsafe " in data:
                rules += ",M-UNSAFE"
            if b"#[test]" in data or "/tests/" in path:
                rules += ",M-TAUTOLOGICAL-TESTS"
            if key in FOCUS:
                rules += ",M-STRONG-TYPES"
            if key in CHANGED:
                outcome = "changed"
            elif key in FOCUS:
                outcome = "bounded-only"
            elif c["hit_body"]:
                outcome = "retain:fixture-only"
            else:
                outcome = "open:unobserved" if names else "open:declarations/data"
            rust.writerow([path,lines,digest,read,group(path),rules,FOCUS.get(key,"-"),c["body"],
                           c["mapped_body"],c["hit_body"],c["site"],c["hit_site"],outcome,
                           next(iter(names),"-")])
        if set(identity) - set(tracked):
            raise ValueError("unexpected source outside the tracked scope")
    (out / "counts.json").write_text(json.dumps(totals,sort_keys=True,indent=2)+"\n")
    print(json.dumps(totals, sort_keys=True))


if __name__ == "__main__":
    main()
