"""A closed-image inventory, not a claim about user-installed plugins."""
from collections import defaultdict
import re
import subprocess as sp

from lab import APPLETS
from images import require
from replay import MOD


def inventory(root):
    results = defaultdict(list)
    needed = defaultdict(list)
    callsites = []
    elfs, total = 0, 0
    tokens = re.compile(rb"\b(?:" + b"|".join(n.encode() for n in APPLETS) + rb")\b")
    for path in sorted(root.rglob("*")):
        if path.is_symlink() or not path.is_file():
            continue
        total += 1
        data = path.read_bytes()
        relative = str(path.relative_to(root))
        if data.startswith(b"\x7fELF"):
            elfs += 1
            header = sp.check_output(["readelf", "-dW", path], text=True)
            for so in re.findall(r"\(NEEDED\).*?\[(.*?)\]", header):
                if so.startswith(("libubox.so", "libuci.so", "libubus.so", "libvalidate.so")):
                    needed[so].append(relative)
            if path.suffix != ".ko" and tokens.search(data):
                results["elf_literals"].append(relative)
        elif b"\0" not in data and not relative.startswith("lib/apk/"):
            for number, line in enumerate(data.splitlines(), 1):
                if tokens.search(line) and not line.lstrip().startswith(b"#"):
                    callsites.append(f"{relative}:{number}")
    groups = (root / "lib/apk/db/installed").read_text().split("\n\n")
    deps = defaultdict(list)
    for group in groups:
        if "\nD:" not in group:
            continue
        package = group.split("\nP:", 1)[1].splitlines()[0]
        for dep in group.split("\nD:", 1)[1].splitlines()[0].split():
            if dep in ("ubox", "ubox-any", "libubox20260213", "libubus20251202", "libuci20250120"):
                deps[dep].append(package)
    require(elfs == 173 and needed["libvalidate.so"] == ["sbin/validate_data"], "wrong release")
    mods = sorted((root / MOD).glob("*.ko"))
    sizes = {file.name: file.stat().st_size for file in mods}
    manifests = sorted((root / "etc/modules.d").iterdir())
    results.update({"elf_files": elfs, "regular_files": total, "script_literals": callsites,
                    "DT_NEEDED": dict(needed), "direct_package_names": dict(deps),
                    "module_count": len(mods), "module_bytes": sum(sizes.values()),
                    "largest_bytes": max(sizes.values()), "largest_module": max(sizes, key=sizes.get),
                    "builtin_rows": len((root / MOD / "modules.builtin").read_bytes().splitlines()),
                    "builtin_info_bytes": (root / MOD / "modules.builtin.modinfo").stat().st_size,
                    "compressed": sorted(p.name for p in (root / MOD).glob("*.ko.*")),
                    "ordinary": len(manifests),
                    "manifest_bytes": sum(m.stat().st_size for m in manifests),
                    "early": len(list((root / "etc/modules-boot.d").iterdir())),
                    "hotplug_files": sum(p.is_file() for p in (root / "etc/hotplug.d").rglob("*"))})
    return dict(results)
