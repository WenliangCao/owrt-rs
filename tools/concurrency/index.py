"""Write a declaration and direct-site ledger for the pinned PR base to stdout."""

import csv
import hashlib
import io
import re
import subprocess as sp
import sys
import tarfile
from collections import Counter, defaultdict
from pathlib import Path

import tree_sitter as ts
import tree_sitter_bash as bash
import tree_sitter_c as c
import tree_sitter_python as py
import tree_sitter_rust as rust

BASE = "fc31d52b7e1cd81375a53bed5bc1b31dc8765db6"
LANGUAGES = {"rs": rust, "sh": bash, "py": py, "c": c}
PARSERS = {
    lang: ts.Parser(ts.Language(module.language()))
    for lang, module in LANGUAGES.items()
}
KINDS = {
    "rs": {
        "function_item": "fn", "function_signature_item": "sig",
        "mod_item": "mod", "static_item": "static", "impl_item": "impl",
        "trait_item": "trait", "closure_expression": "closure",
        "macro_definition": "macro",
    },
    "sh": {"function_definition": "fn"},
    "c": {"function_definition": "fn"},
    "py": {"function_definition": "fn", "class_definition": "class"},
}
# Lexical signals, not a call graph. Include strings (embedded shell), log
# messages, etc. False positives are preferable to silently dropping a site.
PATTERNS = {
    'lock': r'\b(Condvar|Mutex|RwLock|OnceLock|OnceCell|lock|lock_shared|try_lock|unlock|flock|lockf|FlockOperation|Flock|Notify|notify_one|notify_all)\b',
    'thread': r'\b(thread|thread_local|spawn_scoped|join_all|join_handle|pthread_create|ThreadPool|pthread_join|available_parallelism|Barrier|std::sync::Arc|Arc::clone|std::sync::Weak)\b|\.join\(\)',
    'atomic': r'\b(Atomic[A-Z]\w+|Ordering::(?:SeqCst|Relaxed|Acquire|Release|AcqRel)|compare_exchange(?:_weak)?|fetch_(?:add|sub|or|and)|try_update)\b',
    'channel': r'\b(mpsc|channel|SyncSender|sync_channel|Sender|Receiver|try_recv|recv_timeout|try_send|TryRecvError|TrySendError)\b',
    'child': r'\b(spawn|spawn_scoped|wait|waitpid|waitid|try_wait|Child|kill|kill_process|reap\w*|fork|exec\w*|pre_exec|pidfd_open|process_group|Command::new|wait_for|fork_worker|SIGCHLD|trap|Popen|subprocess|watchdog)\b',
    'wake': r'\b(signal\w*|[A-Za-z0-9_]*wakeup|wake\w*|SIG\w+|ignore_signal|set_signal_handler|notify\w*|inotify\w*|alarm|epoll\w*|poll\w*|Poller|PPoll|[a-z_]*_wake)\b',
    'time': r'\b(cancel\w*|cancell?ed|\w*_cancelled|sleep\w*|deadline\w*|\w*_deadline|[a-z_]*timeout\w*|\w*_timeout|retry_at|expired|timer\w*|Instant|SystemTime|Clock|[a-z_]*_ms|Instant::now)\b',
    'publish': r'\b(rename\w*|remove_file|unlink\w*|fsync|sync_all|sync_data|create_new|atomic_\w*|set_var|remove_var|set_current_dir|umask|setenv|close_range|from_raw_fd|into_raw_fd|dup\d*|dup2|close|replace_file|mv|mkdir|rmdir|mktemp|mkstemp|dup2|flock)\b',
    'order': r'\b(sequence\w*|generation\w*|stale\w*|token|[a-z_]*_generation|pending\w*|[a-z_]*_pending|queue\w*|[a-z_]*_queue|drain\w*|flush\w*|publish\w*|defer\w*|refresh\w*|shutdown|reconnect|handoff|enqueue\w*|dequeue\w*|reschedule|schedule\w*)\b',
    'fd': r'\b(OwnedFd|RawFd|BorrowedFd|AsFd|as_raw_fd|as_fd|nonblocking|set_nonblocking|WouldBlock|Interrupted|EINTR|EAGAIN|NOHANG|WOULDBLOCK)\b',
}
RULES = {label: re.compile(pattern) for label, pattern in PATTERNS.items()}


def scan(lang, source):
    nodes, warnings = [], []

    def visit(node, test=False):
        if lang == "rs" and node.type in (
            "line_comment", "block_comment", "comment", "string_literal",
            "raw_string_literal", "char_literal",
        ):
            return
        kind = KINDS[lang].get(node.type)
        start = node.start_point.row + 1
        end = node.end_point.row + 1
        if kind:
            label = (node.child_by_field_name("name")
                     or node.child_by_field_name("type")
                     or node.child_by_field_name("declarator"))
            if lang == "c":
                label = node.child_by_field_name("declarator")
                while label and label.child_by_field_name("declarator"):
                    label = label.child_by_field_name("declarator")
            name = label.text.decode("utf8", "replace") if label else ""
            if lang == "rs":
                prev = node.prev_named_sibling
                while prev and prev.type in ("line_comment", "block_comment", "attribute_item"):
                    if prev.type == "attribute_item" and re.search(rb"^#\[(test\b|cfg\(test\))", prev.text):
                        test = True
                    prev = prev.prev_named_sibling
                test |= kind == "mod" and (name in ("tests", "test") or name.endswith("_tests"))
            nodes.append((kind, " ".join(name.split()), start, end, test))
        if node.type == "ERROR" or node.is_missing:
            warnings.append(f"{start}-{end}")
        for child in node.named_children:
            visit(child, test)

    visit(PARSERS[lang].parse(source).root_node)
    return nodes, warnings


def inputs():
    archive = io.BytesIO(sp.check_output(["git", "archive", BASE]))
    expected = set(sp.check_output(["git", "ls-tree", "-r", "--name-only", BASE], text=True).splitlines())
    with tarfile.open(fileobj=archive) as files:
        for info in files:
            if info.isfile():
                expected.remove(info.name)
                yield info.name, files.extractfile(info).read()
    if expected:
        raise ValueError(f"unindexed tracked paths: {sorted(expected)}")


def direct_sites(lines):
    tags = defaultdict(list)
    for num, line in enumerate(lines, 1):
        line = line.strip()
        if not line or line.startswith(("//", "/*", "* ", "# ")):
            continue
        for label, rule in RULES.items():
            if rule.search(line):
                tags[label].append(num)
        if re.search(r"(?<![&>])&(?![&>])(?:\s*$|\s*;)", line):
            tags["background?"].append(num)
    return tags


def anchors():
    # Keep path reasoning separate from mechanically detected candidates.
    records = defaultdict(list)
    with Path("docs/reviews/concurrency/paths.tsv").open() as fp:
        for row in csv.DictReader(fp, delimiter="\t"):
            for name in row["anchors"].split():
                records[(row["path"], name)].append(row["id"])
    return records


def main():
    records = anchors()
    unmatched = set(records)
    counts, linked = Counter(), Counter()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(("path", "file_sha256", "language", "kind", "name", "first",
                     "last", "test_hint", "direct_sites", "path_refs", "parse_warnings"))
    for path, raw in inputs():
        text = raw.decode("utf-8", "replace")
        lines = text.splitlines()
        lang = Path(path).suffix.lstrip(".") or "other"
        if text.startswith("#!") and re.search(r"\b(?:ba|a|z|da)?sh\b", lines[0]):
            lang = "sh"
        nodes, warnings = scan(lang, raw) if lang in PARSERS else ([], [])
        tags = direct_sites(lines) if lang in PARSERS or lang in {"patch", "yml"} or path.endswith("Makefile") else {}
        fixture = bool(re.search(r"(^|/)(tests?|fixtures|benches|.*_tests)([/.]|$)", path))
        for kind, name, first, last, test in [("file", "@file", 1, len(lines), False), *nodes]:
            sites = []
            for label, nums in tags.items():
                found = [str(n) for n in nums if first <= n <= last]
                if found:
                    sites.append(label + ":" + ",".join(found))
            keys = [(path, name), (path, f"{name}@{first}")] if kind in {"file", "fn"} else []
            ids = [record for key in keys for record in records.get(key, [])]
            unmatched.difference_update(keys)
            counts[lang, kind] += 1
            if ids:
                linked[lang, kind] += 1
            digest = hashlib.sha256(raw).hexdigest() if kind == "file" else ""
            writer.writerow((path, digest, lang, kind, name, first, last, int(test or fixture),
                             " ".join(sites), " ".join(ids),
                             " ".join(warnings) if kind == "file" else ""))
    if unmatched:
        raise ValueError(f"path ledger no longer resolves: {sorted(unmatched)}")
    for lang in LANGUAGES:
        print(lang, "files", counts[lang, "file"], "functions", counts[lang, "fn"],
              "function anchors", linked[lang, "fn"], file=sys.stderr)


if __name__ == "__main__":
    main()
