"""Identify the on-image consumers, package ownership and pinned build references."""
from collections import Counter
import json
import re
import stat
import subprocess as sp
import tarfile

from lab import digest, env_path, reference, require
from profiles import CLI, SOURCE


def inventory():
    root = env_path("INPUTS") / "v041"
    files = reference(root)
    imports = Counter()
    found = {}
    objects = 0
    for name, (mode, _) in files.items():
        if not stat.S_ISREG(mode):
            continue
        data = (root / name).read_bytes()
        if data.startswith(b"\x7fELF"):
            objects += 1
            header = sp.check_output(["readelf", "-dW", root / name], text=True)
            needed = set(re.findall(r"\(NEEDED\).*?\[(.*?)\]", header))
            if name == CLI:
                require(needed == {"libc.so", "libgcc_s.so.1"}, "unexpected loader graph")
            imports.update(needed)
        if b"fwtool" in data:
            found[str(name)] = data.count(b"fwtool")
    database = (root / "lib/apk/db/installed").read_text()
    packages = {}
    for entry in database.strip().split("\n\n"):
        fields = {line[:1]: line[2:] for line in entry.splitlines() if line.startswith(
            ("P:", "V:", "D:", "p:"))}
        if fields:
            packages[fields["P"]] = fields
    require(len(packages) == 165 and objects == 173, "unexpected closure")
    users = [k for k, v in packages.items() if "fwtool" in v.get("D", "")]
    archive = env_path("VERSIONS") / "openwrt-981c978e.tar.gz"
    require(digest(archive) == SOURCE, "unexpected source")
    upstream = {}
    with tarfile.open(archive) as source:
        for record in source:
            if record.isfile():
                lines = [i for i, body in enumerate(source.extractfile(record), 1)
                         if b"fwtool" in body]
                if lines:
                    upstream[record.name.split("/", 1)[1]] = lines
    return {"paths": len(files), "elf": objects, "packages": len(packages),
            "fwtool_and_runtime": [packages[p] for p in ("fwtool", "libc", "libgcc1")],
            "apk_consumers": sorted(users),
            "direct_elf_users": {lib: imports[lib] for lib in ("libc.so", "libgcc_s.so.1")},
            "literal_release_hits": found, "upstream_lines": upstream}


if __name__ == "__main__":
    print(json.dumps(inventory(), indent=2, sort_keys=True))
