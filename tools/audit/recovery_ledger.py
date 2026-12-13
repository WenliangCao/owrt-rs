#!/usr/bin/env python3
"""Regenerate the recovery review ledgers, without building or running the target.

Run in a clean checkout from repository root. See docs/reviews/recovery/README.md
for parser versions, evidence levels and exclusions. No package is installed here.
"""
import argparse
import collections
import csv
import hashlib
from pathlib import Path
import re
import subprocess

from tree_sitter import Language, Parser
import tree_sitter_bash
import tree_sitter_c
import tree_sitter_python
import tree_sitter_rust


REVIEW = Path("docs/reviews/recovery")
GRAMMARS = {key: Parser(Language(module.language())) for key, module in (
    ("rust", tree_sitter_rust), ("c", tree_sitter_c),
    ("python", tree_sitter_python), ("bash", tree_sitter_bash),
)}
FUNCTIONS = {"function_item", "function_signature_item", "function_definition"}
SCOPE = {"mod_item": "name", "impl_item": "type", "trait_item": "name",
         "class_definition": "name"}
CONTROL = {
    "if_expression", "for_expression", "while_expression", "loop_expression",
    "match_expression", "match_arm", "else_clause", "closure_expression",
    "if_statement", "for_statement", "while_statement", "except_clause",
    "case_item", "elif_clause", "conditional_expression", "switch_statement",
}
FLOW = {
    "try_expression": "?", "return_expression": "return",
    "continue_expression": "continue", "break_expression": "break",
    "return_statement": "return", "raise_statement": "raise",
    "goto_statement": "goto", "assignment_expression": "assign",
    "compound_assignment_expr": "assign", "variable_assignment": "assign",
    "assignment": "assign", "unwrap_expression": "unwrap",
}
# Discovery aids, NOT assertions of actual effects (e.g. Vec::remove vs fs::remove).
MUTATE = set("take replace remove remove_file remove_dir remove_dir_all truncate "
             "set_len rename drain pop swap_remove clear unlink unlinkat close "
             "kill swap extract_if shutdown destroy disarm".split())
IO = set("open create create_dir create_dir_all append rewind seek read read_to_end "
         "read_exact read_to_string read_line read_dir metadata canonicalize "
         "write write_all write_vectored write_fmt sync sync_all sync_data flush "
         "copy chmod fchown set_permissions lock spawn exec fork recv recvmsg send "
         "sendmsg send_to sendto recv_from connect bind accept poll wait try_wait "
         "listen register unregister dispatch send_event queue enqueue".split())
RECOVER = re.compile(r"(retry|recover|rollback|reconnect|reload|expire|cleanup|cancel|publish|restore|commit|timeout|resync)")
FAIL = {"Err", "None", "error", "unwrap", "expect", "unwrap_or", "unwrap_or_else",
        "unwrap_or_default", "ok", "is_err", "map_err", "or_else", "bail"}
SITE_FIELDS = ["path", "line", "column", "end_line", "owner", "branch_path", "kind", "value"]


def grammar(path, source):
    lang = {".rs": "rust", ".py": "python", ".sh": "bash", ".init": "bash",
            ".c": "c", ".h": "c"}.get(path.suffix)
    if not lang and re.search(rb"^#![^\n]*\b(?:ash|bash|sh)\b", source):
        lang = "bash"
    return lang


def component(path):
    parts = path.parts
    if parts[0] == "components" or (parts[0] in ("tools", "packaging") and len(parts) > 2):
        return "/".join(parts[:2])
    return parts[0] if len(parts) > 1 else "(root)"


def compact(node):
    if node is None:
        return "-"
    return " ".join(node.text.decode("utf-8", "replace").split())[:110]


def name(node):
    field = node.child_by_field_name("name")
    if field is None:  # C pointer and function declarators
        field = node.child_by_field_name("declarator")
        while field is not None and field.type != "identifier":
            field = field.child_by_field_name("declarator")
    return compact(field)


def call(node):
    target = node.child_by_field_name("function") or node.child_by_field_name("name")
    if target is None:
        return "-"
    while target.type == "generic_function":
        target = target.child_by_field_name("function")
    return compact(target.child_by_field_name("field") or target).split("::")[-1]


def analyze(path, source, lang, definitions, sites, prefixes):
    counts = collections.Counter()
    first = {}
    if not lang:
        return counts, first
    root = GRAMMARS[lang].parse(source).root_node
    todo = [(root, (), "(top)", ())]
    latest_mutation = {}
    while todo:
        node, scope, owner, guards = todo.pop()
        line, col = node.start_point
        mark = f"{line + 1}:{col + 1}"
        kind, value = None, ""
        t = node.type
        if node.is_error or node.is_missing:
            kind, value = "parse-gap", t
        elif t in SCOPE or t in FUNCTIONS:
            symbol = name(node) if t in FUNCTIONS else compact(node.child_by_field_name(SCOPE[t]))
            scope = (*scope, symbol)
            owner = "::".join(scope) + "@" + mark
            kind, value = ("fn" if t in FUNCTIONS else "scope"), symbol
            definitions.writerow([path, lang, t, owner, line + 1, col + 1, node.end_point[0] + 1])
        elif t in CONTROL:
            kind, value = "control", t
        elif t in FLOW:
            kind = FLOW[t]
        elif t == "let_declaration" and compact(node.child_by_field_name("pattern")) == "_":
            kind = "discard"
        elif t in {"call_expression", "call", "command"}:
            value = call(node)
            if value in MUTATE:
                kind = "mutate"
            elif value in IO:
                kind = "io"
            elif value in FAIL:
                kind = "fallible"
            elif RECOVER.search(value):
                kind = "recovery"
            else:
                kind = "call"
        elif t in {"macro_invocation", "macro_definition"}:
            kind, value = "macro", compact(node.child_by_field_name("macro") or node.child_by_field_name("name"))
        if kind:
            # Syntactic triage only. Same owner and branch, non-overlapping
            # source spans; execution order and feasibility require review.
            key = (owner, guards)
            if kind == "mutate":
                latest_mutation[key] = (node.end_byte, value, mark)
            elif kind in {"?", "discard"} and key in latest_mutation:
                end, action, previous = latest_mutation[key]
                if end <= node.start_byte:
                    prefixes.writerow([path, owner, "/".join(guards), previous, action, mark, kind])
                    counts["prefix"] += 1
            counts[kind] += 1
            first.setdefault(kind, f"{value or kind}@{mark}")
            sites.writerow([path, line + 1, col + 1, node.end_point[0] + 1,
                            owner, "/".join(guards), kind, value])
        for child in reversed(node.children):
            if child.is_named or child.is_missing:
                child_guards = (*guards, mark + ">" + str(child.start_point[0] + 1) + ":" +
                                str(child.start_point[1] + 1)) if t in CONTROL else guards
                todo.append((child, scope, owner, child_guards))
    if root.has_error and not counts["parse-gap"]:
        raise ValueError(f"{path}: unreported parser gap")
    return counts, first


def writer(files, output, stem, fields):
    file = (output / (stem + ".tsv")).open("w", encoding="utf-8", newline="")
    files.append(file)
    out = csv.writer(file, delimiter="\t", lineterminator="\n")
    out.writerow(fields)
    return out


def generate(output, streams):
    output.mkdir(exist_ok=True, parents=True)
    file_fields = ["path", "lines", "sha256", "component", "language", "full_read",
                   "rules", "manual_trace", "first_sites"]
    metrics = ["paths", "lines", "fn", "scope", "control", "?", "discard", "mutate",
               "io", "fallible", "recovery", "macro", "parse-gap", "prefix"]
    files = writer(streams, output, "files", file_fields + metrics[2:])
    rust = writer(streams, output, "rust", file_fields)
    definitions = writer(streams, output, "definitions", ["path", "language", "kind",
                         "qualified_name", "start_line", "column", "end_line"])
    sites = writer(streams, output, "sites", SITE_FIELDS)
    prefixes = writer(streams, output, "prefixes",
                      ["path", "owner", "branch_path", "at", "mutation", "later", "edge"])
    with (REVIEW / "full-reads.tsv").open(encoding="utf-8") as file:
        read_sha = {row["path"]: row["sha256"] for row in csv.DictReader(file, delimiter="\t")}
    totals = collections.defaultdict(collections.Counter)
    traces = collections.defaultdict(list)
    for table in ("paths.tsv", "prefix-review.tsv"):
        with (REVIEW / table).open(encoding="utf-8") as file:
            for record in csv.DictReader(file, delimiter="\t"):
                traces[record["path"]].append(record["id"])
    tracked = subprocess.check_output(["git", "ls-files", "-z"]).decode().split("\0")[:-1]
    stale = (traces.keys() | read_sha.keys()) - set(tracked)
    if stale:
        raise ValueError(f"untracked trace targets: {sorted(stale)}")
    for item in tracked:
        path = Path(item)
        if REVIEW in path.parents:
            continue
        data = path.read_bytes()
        lang = grammar(path, data)
        counts, first = analyze(path, data, lang, definitions, sites, prefixes)
        counts["lines"] = data.count(b"\n") + int(bool(data) and not data.endswith(b"\n"))
        counts["paths"] = 1
        group = component(path)
        totals[group].update(counts)
        totals["TOTAL"].update(counts)
        rules = []
        if lang == "rust":
            rules = ["M-PANIC-IS-STOP", "M-STATIC-VERIFICATION"]
            if counts["io"] or counts["mutate"]:
                rules.append("M-MOCKABLE-SYSCALLS")
            if b"#[test]" in data or "tests" in path.parts:
                rules.append("M-TAUTOLOGICAL-TESTS")
            if b"unsafe " in data:
                rules.append("M-UNSAFE")
        focus = " ".join(f"{key}={first[key]}" for key in
                         ["parse-gap", "mutate", "io", "discard", "?", "recovery", "fn", "scope", "macro"]
                         if key in first)
        digest = hashlib.sha256(data).hexdigest()
        reading = "no" if lang else "-"
        if item in read_sha:
            reading = "yes" if digest == read_sha[item] else "changed"
        row = [item, counts["lines"], digest, group, lang or "-",
               reading, ",".join(rules), ",".join(traces[item]) or "open",
               focus or "no classified edge; inspect module bindings and external inputs"]
        files.writerow(row + [counts[metric] for metric in metrics[2:]])
        if lang == "rust":
            rust.writerow(row)
    summary = writer(streams, output, "summary", ["component"] + metrics)
    for group in sorted(totals):
        summary.writerow([group] + [totals[group][metric] for metric in metrics])


def check_prefixes(output):
    """Match every lexical candidate to a note, including multiple edges per owner."""
    with (output / "prefixes.tsv").open(encoding="utf-8") as file:
        observed = collections.Counter(
            (row["path"], row["owner"], row["at"] + ">" + row["later"])
            for row in csv.DictReader(file, delimiter="\t"))
    with (REVIEW / "prefix-review.tsv").open(encoding="utf-8") as file:
        reviewed = collections.Counter(
            (row["path"], row["owner"], edge)
            for row in csv.DictReader(file, delimiter="\t")
            for edge in row["edges"].split(","))
    if observed != reviewed:
        raise ValueError(f"unmatched prefixes: {observed - reviewed}; stale: {reviewed - observed}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--check-prefixes", action="store_true")
    args = parser.parse_args()
    streams = []
    try:
        generate(args.output, streams)
    finally:
        for file in streams:
            file.close()
    if args.check_prefixes:
        check_prefixes(args.output)


if __name__ == "__main__":
    main()
