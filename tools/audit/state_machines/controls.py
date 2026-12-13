"""Emit a test-only unified diff against the pinned base for the four controls."""
from difflib import unified_diff
from pathlib import Path
import re
import subprocess
import sys

BASE = "fc31d52b7e1cd81375a53bed5bc1b31dc8765db6"
ROOT = Path(__file__).resolve().parents[3]


def patch(path, before, *names):
    source = (ROOT / path).read_text(encoding="utf-8")
    original = subprocess.check_output(["git", "show", f"{BASE}:{path}"], cwd=ROOT, text=True)
    tests = []
    for name in names:
        found = re.findall(r"^    #\[test\]\n    fn " + name + r"\(\) \{.*?^    \}\n",
                           source, re.M | re.S)
        if len(found) != 1:
            raise ValueError(f"{path}: expected exactly one {name}")
        # The base representation stores the renew flag separately; its
        # default is false. No production code is backported.
        tests.append(found[0].replace("Sm::Setup { renew: false }", "Sm::Setup"))
    at = original.index(before) if before else original.rindex("\n}\n") + 1
    block = "\n".join(tests)
    block = block + "\n" if before else "\n" + block
    modified = original[:at] + block + original[at:]
    sys.stdout.writelines(unified_diff(original.splitlines(True), modified.splitlines(True),
                                       "a/" + path, "b/" + path))


if __name__ == "__main__":
    patch("components/procd/src/rcs.rs", None, "a_failed_start_is_not_an_empty_queue_parameter")
    patch("components/netifd/src/proto.rs", "    #[test]\n    fn setup_is_only_accepted_when_idle",
          "an_immediate_teardown_must_not_rearm_the_setup_checkup")
    patch("components/httpd/src/http.rs", "    /// The client picks the split points",
          "body_partitions_preserve_progress_terminal_state_and_next_input",
          "an_absent_body_and_a_rejected_collection_are_distinct_terminals")
