"""Shared Linux CI fixture helpers. Inputs must already be available locally.

Work only on fresh git archives; never replace a checkout or its build cache.
Keep the output directory so a reviewer can inspect every compiled adapter.
"""
import hashlib
from pathlib import Path
import subprocess as sp

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def snapshot(out, rev, *paths):
    """Return the commit ID; restrict git archive to the requested inputs."""
    sha = sp.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", rev + "^{commit}"],
        cwd=ROOT, text=True,
    ).strip()
    out.mkdir()
    tree = sp.check_output(["git", "archive", sha, "--", *paths], cwd=ROOT)
    sp.run(["tar", "-xf", "-", "-C", out], input=tree, check=True)
    return sha


def upstream(out, archive, expected):
    data = archive.read_bytes()
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError(f"wrong upstream archive: {archive.name}")
    out.mkdir()
    sp.run(["tar", "-xzf", "-", "--strip-components=1", "-C", out], input=data, check=True)


def cargo(crate, action, *args, **options):
    """Run the pinned toolchain, honoring the SDK target and runner if set."""
    for tool, expected in [("cargo", "huacnlee/cargo 0.103.0-1"), ("rustc", "rustc 1.100.1 ")]:
        version = sp.check_output([tool, "-V"], cwd=ROOT, text=True)
        if expected not in version:
            raise RuntimeError(f"expected {expected}; found {version.strip()}")
    return sp.run(
        ["cargo", action, "--offline", "--locked", "--manifest-path",
         crate / "Cargo.toml", *args],
        cwd=ROOT, check=True, **options,
    )
