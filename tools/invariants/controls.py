"""Replay the regression tests against old production code in a disposable copy."""
from pathlib import Path
import re
import subprocess as sp
import tempfile


BASE = "f6c19c19ece0b4eebc8ec449cd8577e4cd4be943"
NET = "components/netifd"
TOOLS = "tools/owrt-tools"
IP = NET + "/src/ip.rs"
MAIN = NET + "/src/main.rs"
STATS = TOOLS + "/src/bench/stats.rs"
CANDIDATE = TOOLS + "/src/bench/candidate.rs"


def old(path):
    return sp.check_output(["git", "show", f"{BASE}:{path}"], text=True)


def with_tests(tmp, path):
    marker = "#[cfg(test)]\nmod tests"
    prod, _ = old(path).split(marker)
    _, tests = (tmp / path).read_text().split(marker)
    return prod + marker + tests


def prepare(tmp):
    source = sp.check_output(["git", "archive", "HEAD", NET, TOOLS, "components/platform",
                              "components/ubus", "components/uci"])
    sp.run(["tar", "-x", "-C", tmp], input=source, check=True)
    (tmp / STATS).write_text(with_tests(tmp, STATS))
    (tmp / CANDIDATE).write_text(old(CANDIDATE))
    # The test calls a pure helper. Lift just the old notification predicate
    # and routing-key calculation into it, without any daemon or route I/O.
    before = old(MAIN)
    pos = before.index("let old: Vec<_>", before.index("fn set_delegated_prefixes("))
    body = before[pos:before.index("for (addr, length) in departing", pos)]
    body = body.replace("self\n            .prefixes", "prefixes")
    current = (tmp / IP).read_text()
    start = current.index("pub fn delegated_changes(")
    signature = current[start:current.index("{", start)+1]
    helper = signature + "\n" + body + "(changed, departing)\n}\n\n"
    (tmp / IP).write_text(with_tests(tmp, IP) + "\n" + helper)


def require_failures(tmp, directory, binary, names):
    command = ["cargo", "test", "--offline", "--locked", "--manifest-path", directory + "/Cargo.toml",
               "--bin", binary, "--", "--test-threads=1", "--exact", *names]
    result = sp.run(command, cwd=tmp, stdout=sp.PIPE, text=True, timeout=300)
    failed = sorted(re.findall(r"^test (\S+) \.\.\. FAILED$", result.stdout, re.M))
    if result.returncode != 101 or failed != sorted(names):
        raise RuntimeError(f"expected only {names}; status {result.returncode}, failed: {failed}")
    print(binary, "old semantics failed", len(names), "expected checks:", *failed, sep="\n")


if __name__ == "__main__":
    if b"huacnlee/cargo" not in sp.check_output(["cargo", "-V"]):
        raise SystemExit("use the repository build host/toolchain")
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        prepare(root)
        require_failures(root, NET, "netifd-rs", [
            "ip::tests::delegated_callbacks_match_versioned_keys_and_sticky_notifications",
            "ip::tests::a_wide_parent_never_wraps_an_assignment_into_an_exclusion",
            "prefix_status_tests::uplink_prefix_status_keeps_vlist_order_without_reordering_lan_assignments",
        ])
        require_failures(root, TOOLS, "owrt-tools", [
            "bench::stats::tests::native_and_generic_integer_means_round_the_ratio_once",
            "bench::stats::tests::integer_statistics_round_after_adding",
            "bench::stats::tests::integer_equality_is_not_binary64_rounding",
            "bench::stats::tests::adjacent_large_integer_samples_still_have_dispersion",
            "bench::stats::tests::mixed_order_retains_first_equal_element_and_resolves_adjacent_integers",
            "bench::stats::tests::only_equal_infinities_are_close",
            "bench::stats::tests::nonfinite_intermediates_do_not_turn_into_null_metrics",
            "bench::candidate::tests::raw_clock_evidence_rejects_an_adjacent_integer_not_just_a_different_float",
            "bench::candidate::tests::one_shot_collection_does_not_require_a_resident_process_hash",
        ])
