"""Mutation controls in a disposable host test crate. No product edits."""
import csv
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import replay

# Each variant is a copy of the complete production callback module, not
# a hand-ported predicate. Load the copies into one test binary, select
# exactly the named test at runtime, and require an assertion failure.
EDITS = [
    ("guard","mod",'"USERPREFIX"','"UNRELATED"',
     "action_guards_are_not_payload_deduplication"),
    ("admission","mod","name.len() < 16","name.len() <= 16",
     "decline_the_whole_transaction_before_withdrawing"),
    ("cap","v4","0..128","0..127",
     "classless_caps_are_independent_and_legacy_time_is_conditional"),
    ("offlink","v4","& mask != 0","& mask == 0",
     "v4_every_prefix_and_first_differing_bit"),
    ("iaid","v6","hash[0], hash[1]","0, hash[1]",
     "merge_uses_the_original_text_and_keeps_dhcp_repeats"),
    ("direct","v6","|| direct.contains(route.dst.text)","|| !direct.contains(route.dst.text)",
     "ordered_source_projection_matches_pairwise_definition"),
    ("fake","v6","self.pending_server.take()","self.pending_server.take().filter(|_| self.rows.is_empty())",
     "extension_arms_the_next_not_the_current_address"),
    ("mtu","v6","*m >= 1280","*m > 1280",
     "nd_guard_order_and_no_retrospective_fallback"),
    ("nat46","dynamic","&& io.available(Plugin::Nat46)","&& !io.available(Plugin::Nat46)",
     "dynamic_priority_with_all_handler_and_offer_subsets"),
]


def check(output):
    writer = csv.writer(output,lineterminator="\n")
    writer.writerow("edit test positive negative".split())
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        for name in ("netifd", "ubus", "uci", "platform"):
            shutil.copytree(replay.REPO/"components"/name,root/name,ignore=shutil.ignore_patterns("target"))
        crate = root/"netifd"
        src = crate/"src"
        contents = ["#![forbid(unsafe_code)]", "#![allow(dead_code, unused_imports)]", "mod wan;"]
        for name,module,old,new,_ in EDITS:
            target = src/name
            shutil.copytree(src/"wan",target)
            source = target/(module+".rs")
            code = source.read_text()
            assert code.count(old) == 1, (name,old)
            source.write_text(code.replace(old,new))
            contents.append(f"mod {name};")
        (src/"main.rs").write_text("\n".join(contents)+"\n")
        cmd = ["cargo","test","--locked","--bin","netifd-rs","--"]
        for prefix, *_, test in EDITS:
            for variant in ["wan",prefix]:
                key = f"{variant}::tests::{test}"
                p = subprocess.run([*cmd,"--exact",key],cwd=crate,check=False,text=True,capture_output=True,
                                   env=dict(os.environ,CARGO_NET_OFFLINE="true"))
                ok = variant == "wan"
                assert p.returncode == (0 if ok else 101), (key,p.stdout[-400:],p.stderr[-400:])
                assert "running 1 test" in p.stdout and f"test {key} ... " in p.stdout
                if not ok:
                    assert "assertion " in p.stdout and "1 failed" in p.stdout, (key,p.stdout[-500:])
            writer.writerow([prefix,test,"pass","assertion"])
            output.flush()
