"""Check five semantic counterfactuals in a disposable copy, not the checkout."""
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile

ROOT = Path(__file__).resolve().parents[2]
CASES = (
    ("uci/src/validate/mod.rs", "self.last = Some(kind);\n            true\n        } else {\n            false",
     "self.last = Some(kind);\n            true\n        } else {\n            self.last = None;\n            false",
     "bounded_boolean_language_preserves_last_visited_classification"),
    ("uci/src/validate/parser.rs", "const LIMIT: usize = 30;", "const LIMIT: usize = 31;",
     "syntax_and_limit_bound_both_walks"),
    ("uci/src/validate/field.rs", "self.origin == Origin::Default", "self.origin != Origin::Default",
     "typed_values_preserve_invalid_list_members_and_hide_defaults_in_debug"),
    ("uci/src/validate/cli.rs", """value.replace('"', "")""", "value.to_owned()",
     "legacy_registration_is_not_the_executable_rule"),
    ("ubus/src/service.rs", "total > MAX_MSGLEN", "total >= MAX_MSGLEN",
     "service::tests::the_preflight_includes_headers_terminators_and_alignment"),
)


def trial(work, component, name, changed):
    suite = ["--lib"] if component == "ubus" else ["--features", "validation", "--test", "validation"]
    cmd = ["sh", ROOT / "tools/cargo.sh", "test", "--offline", "--locked",
           "--manifest-path", work / component / "Cargo.toml", *suite, "--", "--exact", name]
    result = sp.run(cmd, stdout=sp.PIPE, stderr=sp.STDOUT, text=True, timeout=300)
    # A compilation failure, a different failing test, and an empty filter do not count.
    status, verdict = (101, "FAILED") if changed else (0, "ok")
    if result.returncode != status or f"test {name} ... {verdict}" not in result.stdout.splitlines():
        raise ValueError(f"{name}, changed={changed}: {result.stdout[-1500:]}")


def main():
    os.environ.pop("CARGO_BUILD_TARGET", None)
    with tempfile.TemporaryDirectory(prefix="validation-negative-") as tmp:
        work = Path(tmp)
        for crate in ("platform", "ubus", "uci"):
            shutil.copytree(ROOT / "components" / crate, work / crate, ignore=shutil.ignore_patterns("target"))
        for path, before, after, name in CASES:
            source = work / path
            pristine = source.read_text()
            if pristine.count(before) != 1:
                raise ValueError(f"review mutation site in {path}")
            component = path.split("/")[0]
            trial(work, component, name, False)
            source.write_text(pristine.replace(before, after))
            trial(work, component, name, True)
            source.write_text(pristine)
            print(f"detected: {name}", flush=True)


if __name__ == "__main__":
    main()
