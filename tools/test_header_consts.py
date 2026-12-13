#!/usr/bin/env python3
"""Mutation checks for the header verifiers; run on Linux, without Rust builds."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
CC = os.environ.get("CC", "cc")


class HeaderVerifierTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="header-const-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        # Synthetic OpenWrt extension for detector tests, not an SDK claim.
        # The production checker intentionally fails when this name is absent.
        extension = self.root / "fixture-headers/linux/rtnetlink.h"
        extension.parent.mkdir(parents=True)
        extension.write_text("#include_next <linux/rtnetlink.h>\n"
                             "#define RTN_FAILED_POLICY 12\n")
        self.cc = CC + " -I" + str(self.root / "fixture-headers")
        self.net = self.root / "net"
        self.net.mkdir()
        for filename in ("netlink.rs", "sys.rs", "ethtool.rs"):
            shutil.copyfile(ROOT / "components/netifd/src" / filename, self.net / filename)
        self.limit = self.root / "limits.rs"
        shutil.copyfile(ROOT / "components/procd/src/sys.rs", self.limit)

    def run_check(self, kind, success=True, contains=None, cc=None):
        cc = self.cc if cc is None else cc
        source = self.net if kind == "netlink" else self.limit
        result = subprocess.run(
            ["sh", str(ROOT / "tools" / f"check_{kind}_consts.sh"), str(source), cc],
            text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            env={**os.environ, "TMPDIR": str(self.root)}, check=False,
        )
        self.assertEqual(result.returncode == 0, success, result.stdout)
        if contains:
            self.assertIn(contains, result.stdout)
        self.assertEqual(list(self.root.glob("*const-*")), [], "probe directory leaked")
        return result.stdout

    def replace(self, path, old, new):
        text = path.read_text()
        self.assertEqual(text.count(old), 1, old)
        path.write_text(text.replace(old, new))

    def test_baseline_and_compile_only(self):
        # Reject links: neither verifier may depend on running a target binary.
        wrapper = self.root / "compile-only"
        wrapper.write_text('#!/bin/sh\ncase " $* " in *" -c "*) exec ' + self.cc + ' "$@";; *) exit 93;; esac\n')
        wrapper.chmod(0o755)
        print(self.run_check("netlink", cc=str(wrapper)).strip())
        print(self.run_check("rlimit", cc=str(wrapper)).strip())

    def test_netlink_mutations(self):
        mutations = (
            ("sys.rs", "RTM_NEWLINK: u16 = 16", "RTM_NEWLINK: u16 = 99"),
            ("sys.rs", "FRA_SRC: u16 = 2", "FRA_SRC: u16 = 99"),
            ("sys.rs", "FR_ACT_UNREACHABLE: u8 = 7", "FR_ACT_UNREACHABLE: u8 = 99"),
            ("sys.rs", "NTF_ROUTER: u8 = 0x80", "NTF_ROUTER: u8 = 0x40"),
            ("sys.rs", "IFA_F_NOPREFIXROUTE: u32 = 0x200", "IFA_F_NOPREFIXROUTE: u32 = 0x400"),
            ("ethtool.rs", "ETH_SS_FEATURES: u32 = 4", "ETH_SS_FEATURES: u32 = 99"),
            ("ethtool.rs", "ETH_GSTRING_LEN: usize = 32", "ETH_GSTRING_LEN: usize = 99"),
            ("ethtool.rs", "DUPLEX_HALF: u8 = 0", "DUPLEX_HALF: u8 = 1"),
            ("ethtool.rs", "SPEED_UNKNOWN: u32 = u32::MAX", "SPEED_UNKNOWN: u32 = 99"),
            ("netlink.rs", "NLM_F_DUMP: u16 = 0x100 | 0x200", "NLM_F_DUMP: u16 = 0x100 | 0x400"),
            ("netlink.rs", "RTNLGRP_LINK: u32 = 1", "RTNLGRP_LINK: u32 = 99"),
        )
        for filename, old, new in mutations:
            with self.subTest(name=old):
                path = self.net / filename
                original = path.read_text()
                self.replace(path, old, new)
                self.run_check("netlink", False, "mismatch")
                path.write_text(original)

    def test_netlink_format_and_expressions(self):
        self.replace(self.net / "sys.rs", "pub const FRA_SRC: u16 = 2;",
                     "pub(crate) const FRA_SRC:\n u16 = (1u16 << 1); // comment")
        self.replace(self.net / "netlink.rs", "0x100 | 0x200", "(0x1_00u16 | (1 << 9))")
        self.run_check("netlink")
        self.replace(self.net / "sys.rs", "(1u16 << 1)", "(1u16 << 2)")
        self.run_check("netlink", False, "FRA_SRC mismatch")

    def test_inline_declarations_are_checked(self):
        with (self.net / "sys.rs").open("a") as source:
            source.write(" pub(crate) const FRA_SRC: u16 = 2; const FRA_SRC: u16 = 99;\n")
        self.run_check("netlink", False, "FRA_SRC mismatch")

    def test_netlink_unparsed_expression_fails(self):
        self.replace(self.net / "sys.rs", "FRA_SRC: u16 = 2", "FRA_SRC: u16 = calculate()")
        self.run_check("netlink", False, "FRA_SRC")

    def test_missing_source_fails(self):
        (self.net / "ethtool.rs").unlink()
        self.run_check("netlink", False, "ethtool.rs")
        self.limit.unlink()
        self.run_check("rlimit", False, "limits.rs")

    def test_empty_selected_file_fails(self):
        (self.net / "sys.rs").write_text("const LOCAL: u8 = 2;\n")
        self.run_check("netlink", False, "no selected constants")

    def test_rlimit_mutation_and_format(self):
        self.replace(self.limit, '("nofile", 7),', '(\n "nofile",\n 0x7i32,\n), // comment')
        self.run_check("rlimit")
        self.replace(self.limit, "0x7i32", "0x8i32")
        self.run_check("rlimit", False, "RLIMIT_NOFILE mismatch")

    def test_rlimit_unparsed_duplicate_empty_and_missing(self):
        original = self.limit.read_text()
        for replacement, diagnostic in (
            ('("nofile", calculate()),', "unparsed RLIMIT_NAMES"),
            ('("nofile", 7), ("nofile", 7),', "duplicate"),
        ):
            with self.subTest(replacement=replacement):
                self.limit.write_text(original)
                self.replace(self.limit, '("nofile", 7),', replacement)
                self.run_check("rlimit", False, diagnostic)
        self.limit.write_text("pub const RLIMIT_NAMES: &[(&str, i32)] = &[];\n")
        self.run_check("rlimit", False, "empty RLIMIT_NAMES")
        self.limit.write_text('pub const FACILITY_NAMES: &[(&str, i32)] = &[("daemon", 24)];\n')
        self.run_check("rlimit", False, "exactly one RLIMIT_NAMES")

    def test_selected_header_drift(self):
        for kind, header, name in (
            ("netlink", "linux/rtnetlink.h", "RTM_NEWLINK"),
            ("rlimit", "sys/resource.h", "RLIMIT_NOFILE"),
        ):
            with self.subTest(kind=kind):
                include = self.root / kind / "include"
                overlay = include / header
                overlay.parent.mkdir(parents=True)
                overlay.write_text(f"#include_next <{header}>\n#undef {name}\n#define {name} 999\n")
                self.run_check(kind, False, name + " mismatch",
                               cc=CC + " -I" + str(include) + " -I" + str(self.root / "fixture-headers"))

    def test_missing_target_header_extension(self):
        extension = self.root / "fixture-headers/linux/rtnetlink.h"
        extension.write_text("#include_next <linux/rtnetlink.h>\n"
                             "#define RTN_FAILED_POLICY VERIFIER_MISSING_POLICY\n")
        self.run_check("netlink", False, "VERIFIER_MISSING_POLICY")

    def test_unknown_header_name_and_compiler_failure(self):
        with (self.net / "sys.rs").open("a") as source:
            source.write("\npub const FRA_VERIFIER_MISSING: u16 = 1;\n")
        self.run_check("netlink", False, "FRA_VERIFIER_MISSING")
        self.run_check("rlimit", False, "compiler failure", cc="false")


if __name__ == "__main__":
    unittest.main(verbosity=2)
