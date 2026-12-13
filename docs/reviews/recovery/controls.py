"""Emit a patch for a *disposable* worktree at BASE. Does not write any files.

The UCI/odhcpd controls transplant tests only. The rpcd/ubusd controls deliberately
restore one specific defective policy in an otherwise fixed implementation.
"""
import difflib
from pathlib import Path
import subprocess
import sys


BASE = "f6c19c19ece0b4eebc8ec449cd8577e4cd4be943"


def source(name):
    path = "components/" + name
    return (path, subprocess.check_output(["git", "show", f"{BASE}:{path}"]).decode(),
            Path(path).read_text(encoding="utf-8"))


def patch(path, before, after):
    sys.stdout.writelines(difflib.unified_diff(
        before.splitlines(True), after.splitlines(True), f"a/{path}", f"b/{path}"))


def main():
    path, before, tests = source("uci/tests/commit_failure.rs")
    if "--revert-first" in sys.argv:
        tests = tests.replace("for commit in [true, false]", "for commit in [false, true]")
    patch(path, before, tests)

    path, before, candidate = source("odhcpd/src/leases.rs")
    tests = candidate[candidate.index("    fn stable_lease()"):]
    # Isolate the original A -> partial B -> A regression from later assertions
    # on suppressing a pending trigger and rotating a third set of names.
    start = tests.index("        // An older queued callback")
    end = tests.index('        fs::remove_dir(host_path("zzz"))', start)
    tests = tests[:start] + tests[end:]
    tests = tests.replace(' && !host_path("extra").exists()', '')
    tests = tests.replace('        assert!(!files.trigger_pending);\n', '')
    marker = "    #[test]\n    fn lifetime_renewal"
    patch(path, before, before[:before.index(marker)] + tests)

    path, before, candidate = source("rpcd/src/uciobj.rs")
    mutated = candidate.replace(
        "let names = &apply.rollback_files;",
        "let names = &fs::read_dir(paths.files)?.map(|e| "
        "e.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();")
    assert mutated != candidate
    patch(path, before, mutated)

    path, before, candidate = source("ubusd/src/main.rs")
    start = candidate.index("    let mut cursor = 0;", candidate.index("fn drain_touched"))
    end = candidate.index("\n}", start)
    mutated = candidate[:start] + """    let mut touched = std::mem::take(&mut server.touched);
    for id in touched.drain(..) { sync(server, id) }
    server.touched = touched;""" + candidate[end:]
    start = mutated.index("        match set(c.fd(), read, want)")
    end = mutated.index("        c.out_registered = want;", start)
    mutated = mutated[:start] + (
        "        if set(c.fd(), read, want).is_err() { return Ok(()); }\n") + mutated[end:]
    patch(path, before, mutated)


if __name__ == "__main__":
    main()
