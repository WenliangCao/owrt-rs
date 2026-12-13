"""Reproduce the *structural* index from tracked blobs; never runs repository code.

The markers below are intentionally noisy. An operation is neither proof of
unboundedness nor proof of a bound. See README.md for manual dispositions.
"""
import argparse
import collections
import hashlib
import pathlib
import re
import subprocess

from tree_sitter import Language, Parser
import tree_sitter_bash
import tree_sitter_c
import tree_sitter_python
import tree_sitter_rust

PARSERS = {
    lang: Parser(Language(grammar.language()))
    for lang, grammar in [
        ("rust", tree_sitter_rust), ("c", tree_sitter_c),
        ("python", tree_sitter_python), ("bash", tree_sitter_bash),
    ]
}
FUNCTIONS = {
    "function_item", "function_signature_item", "function_definition",
    "macro_definition",
}
MODULES = {"mod_item", "impl_item", "trait_item", "class_definition"}
BRANCHES = {
    "if_expression", "else_clause", "match_arm", "loop_expression",
    "while_expression", "for_expression", "closure_expression", "try_expression",
    "if_statement", "case_item", "for_statement", "while_statement",
    "except_clause", "with_statement", "conditional_expression",
}
GROUPS = {
    "Q": "channel sync_channel send try_send recv try_recv push_back push_front enqueue queue submit dispatch",
    "A": "new vec format push append extend extend_from_slice collect to_owned to_vec clone to_string with_capacity reserve resize malloc calloc realloc",
    "C": "entry get_or_insert insert or_insert or_insert_with or_default cache lookup setdefault",
    "B": "read read_to_end read_to_string read_line read_exact write_all read_bytes lines fgets fread getline",
    "P": "connect bind accept listen open socket socketpair pipe pipe2 acquire spawn fork exec run Popen",
    "R": "retry sleep poll select wait waitpid wait_timeout recv_timeout timeout reconnect",
    "L": "drop clear release remove delete drain take close shutdown retain free kill unlink join pop_front pop_back pop",
    "G": "checked_add checked_sub checked_mul saturating_add saturating_sub try_reserve try_reserve_exact min clamp truncate split_off check_deadline",
}
MARK = {word: group for group, words in GROUPS.items() for word in words.split()}
UNITS = re.compile(rb"^(?:define\s+(\S+)|([\w.-]+):(?:[^=]|$)|(@@)|\s*function\s+(\w+)\()")
WORD = re.compile(rb"\b([A-Za-z_]\w*)\b")
# Evidence sections are for the documented paths only, not the whole file.
REVIEW = {
    "ubus/src/conn.rs": "B1",
    "rpcd/src/main.rs": "R1",
    "rpcd/src/rrdns.rs": "R1",
    "rpcd/examples/lucirpc_profile.rs": "R1",
    "procd/src/dispatch.rs": "P1",
    "rpcd/src/delayed.rs": "R2",
    "rpcd/src/uciobj.rs": "R2",
    "rpcd/src/rpcsys.rs": "R1,R2",
    "rpcd/src/iwinfo/utils.rs": "R3",
    "httpd/src/bridge.rs": "H1,H2",
    "httpd/src/main.rs": "H2",
    "httpd/src/fast_tests.rs": "H2",
    "httpd/examples/profile.rs": "H2",
    "dnsmasq/src/dump.rs": "D1",
}
READ = {
    "rpcd/src/delayed.rs": "a25bd9038ab793bcfd6e731f460ba9c557489fe44c3ff1927936a7f0f1a223fa",
    "dnsmasq/src/dump.rs": "78fbd8d3bd53633e835e00c86e92aca25509b9f36ba09fc68f4ebf6601fcddf2",
}
# All path-level dispositions refer to the exact component tree in this PR.
REVIEW_TREE = "4ef62cef85a3611cbe900449b74f8b28359e0e8f"


def deferred(path, counts):
    if any(part in path for part in ["tests", "examples", "fuzz/", "tools/", "/bin/"]):
        return "defer:fixture/tool"
    if counts["Q"]:
        return "defer:consumer"
    if counts["P"] or counts["R"]:
        return "defer:owner/time"
    if counts["C"]:
        return "defer:key-space"
    if counts["B"] or counts["A"]:
        return "defer:input"
    return "defer:caller"


def blobs(rev):
    commit = subprocess.check_output(["git", "rev-parse", "--verify", "--end-of-options", rev + "^{commit}"]).strip()
    tree = subprocess.check_output(["git", "ls-tree", "-rz", "--full-tree", commit])
    with subprocess.Popen(["git", "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as git:
        for record in tree.split(b"\0"):
            if not record:
                continue
            head, raw = record.split(b"\t", 1)
            _, kind, oid = head.split()
            assert kind == b"blob", "submodule needs separate review"
            git.stdin.write(oid + b"\n")
            git.stdin.flush()
            _, _, length = git.stdout.readline().split()
            yield raw.decode(), git.stdout.read(int(length))
            assert git.stdout.read(1) == b"\n"
        git.stdin.close()
        assert git.wait() == 0


def language(path, data):
    p = pathlib.PurePosixPath(path)
    if p.name == "Makefile":
        return "make"
    if p.suffix in (".sh", ".init", ".hotplug") or data.startswith((b"#!/bin/sh", b"#!/usr/bin/env bash")):
        return "bash"
    return {".rs": "rust", ".py": "python", ".c": "c", ".uc": "ucode",
            ".patch": "patch", ".diff": "patch", ".yml": "workflow"}.get(p.suffix, "other")


def field(node, key):
    child = node.child_by_field_name(key)
    return child.text if child else b""


def label(node):
    name = field(node, "name") or field(node, "type") or field(node, "declarator").split(b"(")[0]
    return b" ".join(name.split())[:100].decode(errors="replace") or node.type


def calls(node):
    if node.type in {"call_expression", "call"}:
        text = field(node, "function").split(b"::<")[0]
    elif node.type == "macro_invocation":
        text = field(node, "macro")
    elif node.type == "command":
        text = field(node, "name")
    else:
        return ""
    found = WORD.findall(text)
    return found[-1].decode() if found else ""


def row(*values):
    print(*values, sep="\t")


def scan(path, data, lang, mode):
    counts = collections.Counter()
    first = {}
    if lang not in PARSERS:
        if lang in {"make", "patch", "ucode", "workflow"}:
            for n, line in enumerate(data.splitlines(), 1):
                hit = UNITS.match(line)
                if hit or (lang == "workflow" and line.lstrip().startswith(b"- ")):
                    counts["text-unit"] += 1
                    if mode == "units":
                        row(path, n, n, "text-unit", "-", "-", "lexical only")
        return counts, first
    tree = PARSERS[lang].parse(data)
    stack = [(tree.root_node, "", None, ())]
    unit_sites = {}
    while stack:
        node, parent, owner, branches = stack.pop()
        kind, line = node.type, node.start_point.row + 1
        if node.is_error or node.is_missing:
            counts["errors"] += 1
            if mode == "errors":
                row(path, line, node.end_point.row + 1, kind)
        if kind in MODULES or kind in FUNCTIONS:
            name = label(node)
            parent = (parent + "::" if parent else "") + name
            if kind in MODULES:
                counts["modules"] += 1
                if mode == "modules":
                    row(path, line, node.end_point.row + 1, kind, parent)
            else:
                counts["units"] += 1
                owner = (line, node.end_point.row + 1, kind, parent, node.start_byte)
                unit_sites[owner] = [collections.Counter(), 0]
                branches = ()
        if kind in BRANCHES:
            branches += (f"{kind}@{line}",)
            counts["branches"] += 1
            if owner:
                unit_sites[owner][1] += 1
        operation = calls(node)
        group = MARK.get(operation)
        if group:
            counts[group] += 1
            first.setdefault(group, f"{operation}@{line}")
            if owner:
                unit_sites[owner][0][group] += 1
            if mode == "sites":
                row(path, line, parent or "-", group, operation, "/".join(branches) or "-")
        for child in reversed(node.children):
            if child.is_named or child.is_missing:
                stack.append((child, parent, owner, branches))
    if mode == "units":
        for (start, end, kind, name, _), (sites, branches) in unit_sites.items():
            row(path, start, end, kind, name, branches, tally(sites))
    return counts, first


def tally(counts):
    return ",".join(f"{key}:{counts[key]}" for key in GROUPS if counts[key]) or "-"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rev", default="HEAD")
    parser.add_argument("--prefix", default="")
    parser.add_argument("mode", choices=["ledger", "files", "summary", "units", "sites", "modules", "errors"])
    opts = parser.parse_args()
    headers = {
        "ledger": "file lines sha256 full_read rules evidence units branches sites first_per_category",
        "files": "file language lines sha256 units text_units modules branches errors sites",
        "summary": "language files lines units text_units modules branches errors sites",
        "units": "file start end kind name branches sites",
        "sites": "file line owner category operation enclosing_syntax",
        "modules": "file start end kind name",
        "errors": "file start end kind",
    }
    row(*headers[opts.mode].split())
    totals = collections.defaultdict(collections.Counter)
    snapshot = subprocess.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", opts.rev + ":components"]
    ).strip().decode()
    for path, data in blobs(opts.rev):
        lang = language(path, data)
        if not path.startswith(opts.prefix) or (opts.mode == "ledger" and lang != "rust"):
            continue
        counts, first = scan(path, data, lang, opts.mode)
        lines = data.count(b"\n") + int(bool(data) and not data.endswith(b"\n"))
        digest = hashlib.sha256(data).hexdigest()
        counts.update(files=1, lines=lines)
        totals[lang].update(counts)
        if opts.mode == "ledger":
            key = path.removeprefix("components/")
            rules = ["M-MEM-REUSE", "M-HOTPATH"]
            if counts["P"] or counts["B"]:
                rules.append("M-MOCKABLE-SYSCALLS")
            if counts["G"]:
                rules.append("M-PANIC-ON-BUG")
            if b"#[test]" in data:
                rules.append("M-TAUTOLOGICAL-TESTS")
            section = REVIEW.get(key) if snapshot == REVIEW_TREE else None
            row(path, lines, digest, "yes" if READ.get(key) == digest else "no", ",".join(rules),
                section or deferred(path, counts), counts["units"], counts["branches"],
                tally(counts), ",".join(f"{k}:{v}" for k, v in first.items()) or "-")
        elif opts.mode == "files":
            row(path, lang, lines, digest, counts["units"], counts["text-unit"],
                counts["modules"], counts["branches"], counts["errors"], tally(counts))
    if opts.mode == "summary":
        for lang, t in sorted(totals.items()):
            row(lang, t["files"], t["lines"], t["units"], t["text-unit"],
                t["modules"], t["branches"], t["errors"], tally(t))


if __name__ == "__main__":
    main()
