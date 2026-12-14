#!/usr/bin/env python3
"""Create private source copies with named, fail-stop transition probes.

Production code and the real candidate contain no fault switches or symbols.
Every point either terminates in an intentionally killed guest or fails the
suite. The paired recovery boot always executes the original release binary.
"""
import json
from pathlib import Path
import sys
import tempfile

import build
import guest

# Each needle must identify one and only one production boundary.
BOUNDARIES = {
    # "before" is exceptional: cutting before the rename leaves the ready
    # transaction staged, covering the invisible half of the atomic update.
    "backing": ("boot", "let mut backing = stage(&volume, &cfg)?;"),
    "pending": ("boot", "Tree::open(point)?.begin()?;"),
    "moved": ("boot", "backing.relocate(OVERLAY)?;"),
    "layout": ("boot", "tree.layout()?;"),
    "assembled": ("boot", "let mut root = Staged::acquire(NEW)?;"),
    "proc": ("boot", 'mount::mount_move("/proc", "/mnt/proc")?;'),
    "pivot": ("boot", "root.owned = false;"),
    "restored": ("boot", "failure.get_or_insert(e);\n        }\n    }"),
    "before-ready": ("tree", "fs::renameat(&self.0, NEXT, &self.0, STATE)?;"),
    "ready": ("tree", "fs::renameat(&self.0, NEXT, &self.0, STATE)?;"),
    "published": ("reset", "None => fs::symlinkat(encoded.as_str(), &root.0, REQUEST)?,\n    }"),
    "committed": ("reset", '        "reset request not committed",\n    )?;'),
    "inspected": ("reset", "sweep.walk(Pass::Inspect)?;"),
    "preserved": ("reset", "sweep.root.preserve_upgrade()?;"),
    "partial": ("reset", "fs::unlinkat(&level.dir, name, AtFlags::empty())?;"),
    "erased": ("reset", "sweep.walk(Pass::Erase)?;"),
    "verified": ("reset", '        "reset request changed",\n    )?;'),
    "unlinked": ("reset", "fs::unlinkat(&sweep.root.0, REQUEST, AtFlags::empty())?;"),
    "complete": ("reset", "sweep.root.0.sync_all()?;\n    fs::syncfs(&sweep.root.0)?;"),
}


def instrument(repo, out):
    build.copy(repo, ["fstools", "platform"])
    source = repo / "components/fstools/src"
    # No operation is replaced by a success result. Pause the process
    # indefinitely, with its locks and mounts still held, for the VM cut.
    with (source / "lib.rs").open("a") as f:
        f.write("""
fn lab_cut(point: &'static str) {
    if std::env::var("LAB_POINT").ok().as_deref() == Some(point) {
        log(format_args!("FS:CUT:{point}"));
        loop { std::thread::park(); }
    }
}
""")
    for point, (module, needle) in BOUNDARIES.items():
        hook = f'\n    crate::lab_cut("{point}");\n'
        build.one(source / (module + ".rs"), needle,
                  (hook + needle) if point == "before-ready" else (needle + hook))
    build.rust(repo, out / "failstop")


def run(release, work, points):
    rom = guest.make_root(work, release / "fstools-rs", additions={
        "cut/mount_root": release / "failstop",
        "cut/factoryreset": release / "failstop",
    })
    (work / "ramdisk").write_bytes(guest.initramfs(rom))
    guest.boot(work, "first", "rust")
    guest.snapshot(work, "clean")
    guest.boot(work, "seed-boot", "rust")
    guest.snapshot(work, "init")
    guest.snapshot(work, "clean", True)
    guest.boot(work, "seed-reset", "rust")
    guest.snapshot(work, "reset")
    results = {}
    for point in points:
        if point not in BOUNDARIES:
            raise ValueError(point)
        if point in ("published", "committed"):
            scenario, prototype = "publish", "clean"
        elif BOUNDARIES[point][0] == "reset":
            scenario, prototype = "reset", "reset"
        elif BOUNDARIES[point][0] == "tree":
            scenario, prototype = "finish", "init"
        else:
            scenario, prototype = "boot", "init"
        guest.snapshot(work, prototype, True)
        guest.boot(work, "cut-" + scenario, "rust", point=point)
        recovery = guest.boot(work, "recover-" + (point if scenario == "publish" else scenario), "rust")
        results[point] = recovery
    return {"instrumented": guest.digest(release / "failstop"),
            "recovery": guest.digest(release / "fstools-rs"), "cases": results}


if __name__ == "__main__":
    release = Path(sys.argv[1]).absolute()
    with tempfile.TemporaryDirectory() as tmp:
        if sys.argv[2:] == ["--build"]:
            instrument(Path(tmp), release)
        else:
            print(json.dumps(run(release, Path(tmp), sys.argv[2:] or BOUNDARIES), sort_keys=True))
