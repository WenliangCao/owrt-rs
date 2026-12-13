"""Rebuild a location-level state review ledger from a Git tree, without executing it."""
import argparse
from collections import Counter
from contextlib import ExitStack
import csv
import hashlib
import gzip
from pathlib import Path
import re
import subprocess
import tarfile

from tree_sitter import Language, Parser
import tree_sitter_bash
import tree_sitter_c
import tree_sitter_python
import tree_sitter_rust

ROOT = Path(__file__).resolve().parents[3]
MAP = ROOT / "docs/reviews/state-machines/machines.tsv"
BASE_TREE = "8effca1def781df78745519b015608ca274f4018"
LANG = {
    "rust": tree_sitter_rust, "c": tree_sitter_c,
    "python": tree_sitter_python, "bash": tree_sitter_bash,
}
PARSERS = {k: Parser(Language(v.language())) for k, v in LANG.items()}
KINDS = {
    "body": "function_item function_definition",
    "signature": "function_signature_item",
    "module": "mod_item",
    "binding": "let_declaration static_item",
    "scope": "impl_item trait_item class_definition",
    "carrier": "struct_item enum_item union_item struct_specifier enum_specifier union_specifier",
    "field": "field_declaration enum_variant",
    "macro": "macro_definition",
    "branch": ("if_expression if_statement else_clause elif_clause conditional_expression "
               "match_expression match_arm match_statement switch_statement case_statement "
               "case_item case_clause let_condition while_expression for_expression "
               "loop_expression while_statement for_statement do_statement try_statement "
               "except_clause closure_expression lambda"),
    "exit": ("return_expression try_expression break_expression continue_expression "
             "return_statement break_statement continue_statement raise_statement "
             "goto_statement throw_statement"),
    "write": ("assignment_expression compound_assignment_expr variable_assignment "
              "assignment augmented_assignment update_expression"),
    "call": "call_expression call command macro_invocation",
}
KIND = {name: key for key, names in KINDS.items() for name in names.split()}
MUTATOR = re.compile(
    r"^(?:take|replace|swap|insert|push|pop|remove|retain|clear|append|drain|"
    r"store|fetch|compare_exchange|send|recv|write|flush|set|start|stop|"
    r"finish|close|kill|signal|reset|commit|revert|reload|expire|cancel)(?:_|$)"
)
FAIL = {"Err", "bail", "panic", "unreachable", "expect", "unwrap", "exit", "abort", "raise"}
# These delimiters occur in headers and quoted/heredoc input as well. Fallback
# sites are intentionally labelled lexical, never mixed with parsed bodies.
LEX = {
    "make": r"^(?:define\s+|[^\s#:=]+\s*:(?!=))",
    "workflow": r"^(?:  [\w-]+:|      - (?:name|uses|run):)",
    "patch": r"^@@",
    "ucode": r"\bfunction\s+\w+|=>",
    "bash": r"^\s*(?:(?:function\s+)?[\w.-]+\s*\(\s*\)\s*\{|def\s+\w+|function\s+\w+)",
}
PLACE = re.compile(rb"[A-Za-z_][A-Za-z_0-9]*")
COUNT = ("body", "signature", "module", "macro", "carrier", "field", "branch",
         "binding", "write", "mutation?", "call", "exit", "failure?", "lexical", "diagnostic")


def language(file, data):
    if file.name == "Makefile":
        return "make"
    if file.suffix in {".init", ".hotplug", ".sh"} or re.match(rb"^#![^\n]*sh\b", data):
        return "bash"
    return {".rs": "rust", ".py": "python", ".c": "c", ".uc": "ucode",
            ".yml": "workflow", ".patch": "patch", ".diff": "patch"}.get(file.suffix, "input")


def token(node, field):
    child = node.child_by_field_name(field)
    if child is None:
        return ""
    # Labels, not code: never include string literals, data or command arguments.
    return ".".join(w.decode() for w in PLACE.findall(child.text[:120])[:6])


def attributed(node):
    prev = node.prev_named_sibling
    while prev and prev.type in {"attribute_item", "line_comment", "block_comment"}:
        if prev.type == "attribute_item" and re.search(rb"#\[\s*(?:cfg\(test\)|test)\s*\]", prev.text):
            return True
        prev = prev.prev_named_sibling
    return False


def inspect(path, data, lang, sites, units, shapes, names):
    counts, declared = Counter(), set()
    default = "test" if re.search(r"/tests/|_tests?\.rs$|/test_[^/]+\.py$", path) else "source"
    rows = {}

    def walk(node, scope="", unit="-", guard="-", role=default):
        typ = node.type
        kind = "diagnostic" if node.is_error or node.is_missing else KIND.get(typ)
        line, col = node.start_point
        start = line + 1
        end = node.end_point.row + 1
        if typ == "binary_expression":
            op = node.child_by_field_name("operator")
            if op and op.text in (b"&&", b"||"):
                kind = "branch"
                typ += "-" + op.text.decode()
        if typ in {"struct_item", "enum_item"}:
            body = node.child_by_field_name("body")
            fields = [] if not body else [
                (token(n, "name"), token(n, "type"))
                for n in body.named_children if n.type in {"field_declaration", "enum_variant"}
            ]
            flags = [k for k, v in fields if v == "bool"]
            options = [k for k, v in fields if v.startswith("Option.")]
            shapes.writerow((path, start, end, typ, token(node, "name"), ";".join(flags),
                             ";".join(options), ";".join(k + ":" + v for k, v in fields)))

        if kind in {"scope", "module", "body", "signature", "carrier", "macro"}:
            if lang == "rust" and attributed(node):
                role = "test"
            name = token(node, "name") or token(node, "type") or token(node, "declarator")
            if typ == "function_definition" and lang == "c":
                decl = node.child_by_field_name("declarator")
                if decl:
                    name = decl.text.split(b"(")[0].decode(errors="replace").strip("* \n\t")
            scope = "::".join(filter(None, (scope, name or typ)))
            if kind in {"body", "signature", "macro", "module"}:
                unit, guard = f"{start}:{col + 1}", "-"
                rows[unit] = (scope, role, start, end, kind, Counter())
                declared.add(start)
                if kind == "body":
                    names.add(name)
        if kind:
            label = ""
            if kind == "call":
                candidate = (node.child_by_field_name("function") or
                             node.child_by_field_name("macro") or node.child_by_field_name("name"))
                if candidate:
                    last = PLACE.findall(candidate.text[-100:])
                    label = last[-1].decode() if last else ""
                    if label in FAIL:
                        kind = "failure?"
                    elif MUTATOR.match(label):
                        kind = "mutation?"
            elif kind in {"field", "carrier"}:
                label = token(node, "name") or token(node, "declarator")
                if kind == "field":
                    label = ":".join(filter(None, (label, token(node, "type"))))
            elif kind == "binding":
                label = token(node, "pattern") or token(node, "name")
            elif kind == "write":
                label = token(node, "left") or token(node, "name")
            elif kind in {"module", "scope", "body", "signature", "macro"}:
                label = scope
            point = f"{start}:{col + 1}:{typ}"
            sites.writerow((path, unit, point, end, role, guard, kind, label))
            counts[kind] += 1
            if unit in rows:
                rows[unit][-1][kind] += 1
            if kind == "branch":
                guard = point
        for child in node.children:
            if child.is_named or child.is_missing:
                walk(child, scope, unit, guard, role)

    if lang in PARSERS:
        walk(PARSERS[lang].parse(data).root_node)
    if lang in LEX:
        for i, line in enumerate(data.splitlines(), 1):
            if i not in declared and re.search(LEX[lang], line.decode(errors="replace")):
                counts["lexical"] += 1
                sites.writerow((path, "-", f"{i}:1:lexical", i, default, "-", "lexical", lang))
    for unit, (name, role, a, b, kind, subtotal) in rows.items():
        units.writerow((path, unit, a, b, role, kind, name, *(subtotal[k] for k in COUNT)))
    return counts


def tables(out, stack):
    def writer(name, fields):
        stream = (gzip.open(out / "sites.tsv.gz", "xt", encoding="utf-8", newline="")
                  if name == "sites" else
                  (out / (name + ".tsv")).open("x", encoding="utf-8", newline=""))
        result = csv.writer(stack.enter_context(stream), delimiter="\t", lineterminator="\n")
        result.writerow(fields)
        return result
    return (writer("files", ("path", "sha256", "group", "language", "lines", *COUNT)),
            writer("units", ("path", "unit", "start", "end", "role", "kind", "name", *COUNT)),
            writer("sites", ("path", "unit", "point", "end", "role", "parent", "kind", "label")),
            writer("shapes", ("path", "start", "end", "kind", "name", "flags", "optional", "fields")),
            writer("groups", ("group", "files", "lines", *COUNT)))


def check_products(out):
    def records(path):
        with path.open(encoding="utf-8") as stream:
            return list(csv.DictReader(stream, delimiter="\t"))
    groups = {r["path"]: r["group"] for r in records(out / "files.tsv")}
    expected = []
    for r in records(out / "shapes.tsv"):
        flags, options = r["flags"], r["optional"]
        if len([v for v in (flags + ";" + options).split(";") if v]) >= 2:
            expected.append((r["path"], r["start"], r["name"], groups[r["path"]], flags, options))
    products = records(MAP.with_name("products.tsv"))
    actual = [(r["path"], r["start"], r["type"], r["group"], r["flags"], r["options"])
              for r in products]
    if expected != actual:
        raise SystemExit("products.tsv does not cover the pinned product candidates in source order")


def build(rev, out):
    with MAP.open(encoding="utf-8") as f:
        groups = list(csv.DictReader(f, delimiter="\t"))
    rules = {g["group"]: re.compile(g["path_regex"]) for g in groups}
    if len(rules) != len(groups):
        raise SystemExit("duplicate group")
    tree = subprocess.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", rev + "^{tree}"],
        cwd=ROOT, text=True).strip()
    out.mkdir(parents=True, exist_ok=True)
    with ExitStack() as stack:
        total, languages = index(tree, rules, groups, tables(out, stack))
    if tree == BASE_TREE:
        check_products(out)
    print(tree, dict(sorted(languages.items())), dict(sorted(total.items())))


def index(tree, rules, groups, outputs):
    files, units, sites, shapes, summary = outputs
    anchors = {k: set() for k in rules}
    results, total, languages = {k: Counter() for k in rules}, Counter(), Counter()
    seen = set()
    with subprocess.Popen(["git", "archive", tree], cwd=ROOT, stdout=subprocess.PIPE) as archive:
        with tarfile.open(fileobj=archive.stdout, mode="r|") as source:
            for entry in source:
                if entry.isdir():
                    continue
                path = entry.name
                if not entry.isfile():
                    raise SystemExit(f"unhandled non-regular file: {path}")
                label = next((k for k, v in rules.items() if v.fullmatch(path)), None)
                if label is None:
                    raise SystemExit(f"unmapped file: {path}")
                data = source.extractfile(entry).read()
                seen.add(path)
                lang = language(Path(path), data)
                languages[lang] += 1
                counts = inspect(path, data, lang, sites, units, shapes, anchors[label])
                counts.update(files=1, lines=len(data.splitlines()))
                files.writerow((path, hashlib.sha256(data).hexdigest(), label, lang,
                                counts["lines"], *(counts[k] for k in COUNT)))
                results[label].update(counts)
                total.update(counts)
        if archive.wait() != 0:
            raise SystemExit("git archive failed")
    names = subprocess.check_output(
        ["git", "ls-tree", "-r", "--name-only", "-z", tree], cwd=ROOT).decode().split("\0")[:-1]
    if seen != set(names):
        raise SystemExit("not every tracked path was indexed")
    errors = []
    for row in groups:
        group = row["group"]
        c = results[group]
        if not c["files"]:
            errors.append(f"empty group: {group}")
        for anchor in row["anchors"].split():
            if anchor != "-" and anchor not in anchors[group]:
                errors.append(f"missing named anchor: {group} {anchor}")
        summary.writerow((group, c["files"], c["lines"], *(c[k] for k in COUNT)))
    if errors:
        raise SystemExit("\n".join(errors))
    return total, languages


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("revision")
    cli.add_argument("output", type=Path)
    args = cli.parse_args()
    build(args.revision, args.output)
