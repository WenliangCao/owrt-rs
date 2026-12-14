"""Regression guard for the other two dispatch paths in the production ELF."""
import hashlib
from pathlib import Path
import tempfile

from differential import checked, cli_rows, fixture
from images import digest, require


def siblings(source, qemu, baseline, combined):
    with tempfile.TemporaryDirectory() as d:
        root = Path(d)
        fixture(root, source)
        prefix = [qemu, "-L", root, "-0"]
        hasher = hashlib.sha256()

        def compare(name, a, args):
            first = checked([*prefix, name, a, *args])
            second = checked([*prefix, name, combined, *args])
            require(first == second, f"changed sibling entry: {name} {args[:2]}")
            for item in (bytes([first[0]]), first[1], first[2]):
                hasher.update(len(item).to_bytes(8, "big") + item)

        validation = list(cli_rows(source, True))
        for row in validation:
            compare("validate_data", source / "sbin/validate_data", row)
        requests = [["show", "valfixture"], ["get", "valfixture.one.title"],
                    ["get", "valdelta.one.title"], ["get", "valoverride.one.title"],
                    ["get", "valfixture.one.dns"], ["export", "valfixture"],
                    ["get", "valfixture.one.absent"], ["changes", "valdelta"]]
        names = ("uci", "/sbin/uci", "not_validate_data", "not_kmodloader", "modprobe-rs")
        for name in names:
            for args in requests:
                compare(name, baseline, args)
        require(len(validation) == 73, "missing #32 CLI cases")
        return {"validation": len(validation), "uci": len(names) * len(requests),
                "sha256": hasher.hexdigest(), "combined": digest(combined), "baseline": digest(baseline)}
