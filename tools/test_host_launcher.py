"""Black-box checks for the host launcher. No Rust toolchain, SDK or device."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


TOOLS = Path(__file__).resolve().parent
FORK = "cargo 1.100.0 (huacnlee/cargo 0.103.0-1)"
STUB = r'''#!/bin/sh
set -eu
printf '%s\n' "$1" >> "$HOME/calls"
case "$1" in
    -V|--version) echo "$VERSION"; exit "$VERSION_RC" ;;
    build)
        printf '%s\n' "$@" > "$HOME/args"
        env > "$HOME/build-env"
        cat "$HOME/messages"
        exit "$BUILD_RC" ;;
    *) exit 88 ;;
esac
'''
# A real executable with observable argv, exit status and frozen-product env.
TOOL = r'''
#include <stdio.h>
#include <stdlib.h>
int main(int argc, char **argv) {
    FILE *f = fopen("invoked", "w");
    if (!f) return 89;
    for (int i = 1; i < argc; ++i) fprintf(f, "%s\n", argv[i]);
    fclose(f);
    const char *frozen = getenv("OWRT_FROZEN_CARGO");
    if (frozen) puts(frozen);
    return 23;
}
'''


class Launcher(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory(prefix="host tools ")
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.program = cls.root / "built tool"
        subprocess.run(["cc", "-x", "c", "-", "-o", cls.program],
                       input=TOOL, text=True, check=True)
        cargo = cls.root / "cargo"
        cargo.write_text(STUB)
        cargo.chmod(0o755)
        rustup = cls.root / "rustup"
        rustup.write_text('#!/bin/sh\n[ "$*" = "which rustc" ] || exit 87\necho /usr/bin/true\n')
        rustup.chmod(0o755)
        cls.launcher = cls.root / "tools/owrt-tools.sh"
        cls.launcher.parent.mkdir()
        shutil.copy2(TOOLS / "owrt-tools.sh", cls.launcher)
        shutil.copy2(TOOLS / "cargo.sh", cls.launcher.parent)
        shutil.copy2(TOOLS.parent / "rust-toolchain.toml", cls.root)
        cls.manifest = cls.root / "tools/owrt-tools/Cargo.toml"
        cls.manifest.parent.mkdir()
        shutil.copy2(TOOLS / "owrt-tools/Cargo.toml", cls.manifest)

    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=self.root)
        self.addCleanup(temp.cleanup)
        self.cwd = Path(temp.name)
        self.env = dict(PATH=f"{self.root}:{os.environ['PATH']}", HOME=str(self.cwd),
                        TMPDIR=str(self.cwd), VERSION=FORK, VERSION_RC="0", BUILD_RC="0",
                        OWRT_FROZEN_CARGO="/frozen/stock cargo", RUSTC="rustc")
        self.artifact(self.program)

    def artifact(self, path):
        msg = {"reason": "compiler-artifact", "target": {"name": "owrt-tools", "kind": ["bin"]},
               "executable": str(path) if path else None}
        (self.cwd / "messages").write_text(json.dumps(msg, separators=(",", ":")) +
                                           '\n{"reason":"build-finished","success":true}\n')

    def launch(self, *args, **changes):
        return subprocess.run(["sh", self.launcher, *args], cwd=self.cwd,
                              env={**self.env, **changes}, text=True,
                              capture_output=True, timeout=10)

    def assert_rejected(self, result):
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        self.assertFalse((self.cwd / "invoked").exists())

    def test_path(self):
        p = self.launch("--path")
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(p.stdout, f"{self.program}\n")
        self.assertFalse((self.cwd / "invoked").exists())

    def test_stock(self):
        self.assert_rejected(self.launch("--path", VERSION="cargo 1.100.0 (stock)"))
        self.assertFalse((self.cwd / "args").exists())
        self.assertEqual((self.cwd / "calls").read_text().splitlines(), ["-V"])

    def test_failed_version(self):
        self.assert_rejected(self.launch("check", VERSION_RC="15"))
        self.assertEqual((self.cwd / "calls").read_text().splitlines(), ["-V"])
        self.assertFalse((self.cwd / "args").exists())

    def test_failed_build_after_artifact(self):
        for arg in ("--path", "check"):
            with self.subTest(arg=arg):
                self.assert_rejected(self.launch(arg, BUILD_RC="17"))
        self.assertEqual((self.cwd / "calls").read_text().splitlines(), ["-V", "build"] * 2)

    def test_unusable_artifact(self):
        for path in (None, self.cwd / "missing", self.cwd / "messages", self.cwd):
            with self.subTest(path=path):
                self.artifact(path)
                self.assert_rejected(self.launch("--path"))

    def test_artifact_identity_and_escaped_paths(self):
        # The last executable in a Cargo stream need not be the host command.
        quoted = self.cwd / 'bin "one"\\test'
        shutil.copy2(self.program, quoted)
        self.artifact(quoted)
        messages = self.cwd / "messages"
        good, done = messages.read_text().splitlines()
        wrong = json.loads(good)
        wrong["executable"] = str(self.program)
        for key, value in (("name", "other"), ("kind", ["example"])):
            with self.subTest(key=key):
                other = {**wrong, "target": {**wrong["target"], key: value}}
                stream = json.dumps(other) + "\n" + done + "\n"
                messages.write_text(good + "\n" + stream)
                p = self.launch("--path")
                self.assertEqual(p.returncode, 0, p.stderr)
                self.assertEqual(p.stdout, f"{quoted}\n")
                messages.write_text(stream)
                self.assert_rejected(self.launch("--path"))

    def test_ambiguous_artifact(self):
        other = self.cwd / "another"
        shutil.copy2(self.program, other)
        messages = self.cwd / "messages"
        good = messages.read_text().splitlines()[0]
        self.artifact(other)
        messages.write_text(good + "\n" + messages.read_text())
        self.assert_rejected(self.launch("check"))

    def test_host_build(self):
        overrides = dict.fromkeys(("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
                                   "CARGO_BUILD_RUSTFLAGS", "CARGO_BUILD_TARGET",
                                   "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
                                   "CARGO_BUILD_RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
                                   "CARGO_BUILD_BUILD_DIR"), "foreign")
        p = self.launch("--path", **overrides)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual((self.cwd / "calls").read_text().splitlines(), ["-V", "build"])
        args = (self.cwd / "args").read_text().splitlines()
        for arg in ("build", "--release", "--locked", "--message-format=json-render-diagnostics"):
            self.assertIn(arg, args)
        self.assertEqual(args[args.index("--manifest-path") + 1], str(self.manifest))
        self.assertFalse(overrides.keys() & self.build_keys())

    def build_keys(self):
        return {s.partition("=")[0] for s in (self.cwd / "build-env").read_text().splitlines()}

    def test_cache(self):
        for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"):
            with self.subTest(key=key):
                (self.cwd / "args").unlink(missing_ok=True)
                p = self.launch("--path", **{key: "foreign"})
                if p.returncode:
                    self.assert_rejected(p)
                    self.assertFalse((self.cwd / "args").exists())
                else:
                    self.assertEqual(p.stdout, f"{self.program}\n")
                    self.assertNotIn(key, self.build_keys())
                    args = (self.cwd / "args").read_text().splitlines()
                    self.assertFalse(any(a.split("=")[0] == "--target-dir" for a in args))

    def test_exec(self):
        args = ["ci-build-dnsmasq", "dir with spaces", "", "--", "*"]
        p = self.launch(*args)
        self.assertEqual(p.returncode, 23, p.stderr)
        self.assertEqual((self.cwd / "invoked").read_text().splitlines(), args)
        self.assertEqual(p.stdout, self.env["OWRT_FROZEN_CARGO"] + "\n")


if __name__ == "__main__":
    unittest.main()
