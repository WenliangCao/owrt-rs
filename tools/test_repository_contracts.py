"""Fast checkout checks. Do not start a component or require a target rootfs."""

from collections import Counter
import json
from pathlib import Path
import re
import subprocess
import unittest

import c_differential as oracle


ROOT = oracle.TOOLS.parent


def git_paths(*args, stdin=None):
    raw = subprocess.check_output(["git", *args], cwd=ROOT, input=stdin, text=True)
    return set(raw.split("\0")) - {""}


def make_components(*options):
    # Ask the same GNU make as check-target; don't approximate its append,
    # expansion or condition semantics by inspecting the first assignment.
    # No component, SDK or recursive recipe is started.
    probe = ".PHONY: owrt-component-inventory\nowrt-component-inventory:\n\t$(info $(COMPONENTS))@:"
    return subprocess.check_output(
        ["make", "--no-print-directory", "-s", "--eval=" + probe,
         *options, "owrt-component-inventory"],
        cwd=ROOT, text=True,
    ).split()


def decision_errors(paths, index):
    # The index, not a document's age or the next available ID, conveys authority.
    # References to archived decisions use absolute URLs.
    rows = re.findall(r"\[(\d{4})\]\(([^)]+)\)", index)
    linked = Counter()
    for number, target in rows:
        if "://" in target:
            continue
        name = target.removeprefix("./").split("#")[0]
        if not name.startswith(number + "-") or name not in paths:
            yield f"wrong decision link: {number} -> {target}"
        linked[name] += 1
    numbers = Counter(path[:4] for path in paths)
    for path in sorted(paths):
        if linked[path] != 1 or numbers[path[:4]] != 1:
            yield f"expected one decision and one index entry: {path}"


class Repository(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tracked = git_paths("ls-files", "-z")

    def test_target_inventory_matches_component_manifests(self):
        names = make_components("-f", "Makefile")
        components = [p for p in self.tracked if p.startswith("components/")
                      and p.endswith("/Cargo.toml") and p != "components/dnsmasq/fuzz/Cargo.toml"]
        self.assertCountEqual(components, [f"components/{name}/Cargo.toml" for name in names])

    def test_target_inventory_keeps_duplicate_and_conditional_evidence(self):
        declarations = ("COMPONENTS := one\nnested := two/shared\n"
                        "COMPONENTS += $(nested) one\nifeq (a,b)\n"
                        "COMPONENTS += disabled\nendif")
        names = make_components("-f", "/dev/null", "--eval=" + declarations)
        self.assertEqual(names, ["one", "two/shared", "one"])

    def test_artifacts_stay_local(self):
        # .gitignore alone does not catch already tracked or force-added files.
        ignored = git_paths("ls-files", "-z", "--cached", "--ignored", "--exclude-from=.gitignore")
        self.assertEqual(ignored, set(), "tracked a private or generated file")

    def test_private_paths(self):
        samples = {"work/a", "private/dump.log", "tmp/x", "artifacts/m",
                   "subdir/export.backup", "stock.sysupgrade.tar", "run/image.ubi",
                   "rootfs.bin", "data.dump", "kernel.itb", "disk.img", "firmware.apk"}
        matched = git_paths("check-ignore", "--no-index", "-z", "--stdin",
                            stdin="\0".join(samples) + "\0")
        self.assertEqual(samples, matched)

    def test_local_markdown_links(self):
        # Check inline document destinations, not external URLs or heading slugs.
        for path in sorted(p for p in self.tracked if p.endswith(".md")):
            text = (ROOT / path).read_text()
            for link in re.findall(r"\]\(([^:#?\s)]+\.md)(?=[#?)])", text):
                target = (ROOT / path).parent.joinpath(link).resolve()
                self.assertTrue(str(target.relative_to(ROOT)) in self.tracked, f"{path}: {link}")

    def test_driver_patches_apply_with_p1(self):
        # OpenWrt applies package patches with -p1 and skips other layouts.
        patches = [p for p in self.tracked if re.fullmatch(r"packaging/kernel/[^/]+/patches/[^/]+\.patch", p)]
        self.assertTrue(patches)
        for path in sorted(patches):
            files = re.findall(r"^--- (\S+).*\n\+\+\+ (\S+)", (ROOT / path).read_text(), re.M)
            self.assertTrue(files, path)
            for old, new in files:
                self.assertEqual((old[:2], new[:2]), ("a/", "b/"), f"{path}: {old}")

    def test_decisions_are_discoverable(self):
        names = {Path(p).name for p in self.tracked
                 if re.fullmatch(r"docs/decisions/\d{4}-[^/]+\.md", p)}
        index = (ROOT / "docs/decisions/README.md").read_text()
        self.assertEqual(list(decision_errors(names, index)), [])

    def test_decision_indices(self):
        names = {"0001-one.md"}
        active = "[0001](0001-one.md)"
        archived = "[0002](https://example.invalid/archive/0002-old.md)"
        self.assertEqual(list(decision_errors(names, active + archived)), [])
        for bad in ("", active * 2, "[0003](0001-one.md)", active + "[0004](0004-no.md)"):
            self.assertTrue(list(decision_errors(names, bad)), bad)
        self.assertTrue(list(decision_errors(names | {"0001-two.md"}, active)))

    def test_c_differential_coverage(self):
        # Inspect the real dispatch plan, not a second list of component names.
        # This is not a claim that the privileged differentials themselves ran.
        components = json.loads(oracle.SPEC.read_text())["components"]
        inputs, out = ROOT / "inputs", ROOT / "out"
        binaries = {name: inputs / "bin" / spec["binary"] for name, spec in components.items()}
        gates = oracle.gates(inputs, out, binaries)
        self.assertEqual({component for component, _, _ in gates.values()},
                         components.keys() - {"dnsmasq"})
        self.assertEqual(gates.keys(), oracle.WRONG.keys())
        for name, (component, command, _) in gates.items():
            with self.subTest(gate=name):
                self.assertIn(binaries[component], command)
                scripts = [arg for arg in command if isinstance(arg, Path)
                           and arg.is_relative_to(oracle.TOOLS)]
                self.assertTrue(scripts)
                for script in scripts:
                    self.assertTrue(str(script.relative_to(ROOT)) in self.tracked, script)
                before, after, evidence = oracle.WRONG[name]
                self.assertTrue(before and after and evidence)
                self.assertNotEqual(before, after)
                self.assertEqual(len(before), len(after))
        self.assertTrue("tools/dnsmasq/c_cache_diff.py" in self.tracked)


if __name__ == "__main__":
    unittest.main()
