"""Same-host, same-flag SDK ELF comparison. Not a firmware or PGO build."""
import argparse
import csv
import os
from pathlib import Path
import subprocess as sp

from offline import cargo, snapshot

TARGET = "aarch64-unknown-linux-musl"
BINS = "uci logd reload-config procd rpcd httpd ubusd netifd odhcpd fw4 dnsmasq".split()


def collect(root, revision):
    print(snapshot(root, revision, "components"), flush=True)
    if any(c.isspace() for c in str(root) + str(Path.home())):
        raise ValueError("RUSTFLAGS remap prefixes require paths without spaces")
    flags = (f"-Dwarnings --remap-path-prefix={root}=/build"
             f" --remap-path-prefix={Path.home()}/.cargo=/cargo"
             " -Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096"
             " -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs")
    size = Path(os.environ["TOOLCHAIN"]) / "bin/aarch64-openwrt-linux-musl-size"
    results = {}
    for name in BINS:
        crate = root / "components" / name
        cargo(crate, "build", "--quiet", "--release", "--bin", name + "-rs", env=dict(os.environ, RUSTFLAGS=flags))
        elf = crate / "target" / TARGET / "release" / (name + "-rs")
        row = sp.check_output([size, elf], text=True).splitlines()[1].split()
        results[name] = [elf.stat().st_size, *map(int, row[:3])]
        print(name, *results[name], flush=True)
    return results


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("output", type=Path)
    p.add_argument("--candidate", default="HEAD")
    args = p.parse_args()
    if (os.environ.get("CARGO_BUILD_TARGET") != TARGET
            or os.environ.get("CARGO_ENCODED_RUSTFLAGS") or os.environ.get("CARGO_TARGET_DIR")):
        raise ValueError("expected SDK target, default directories and no alternate Cargo flags")
    out = args.output.resolve()
    out.mkdir()
    old = collect(out / "old", "9ff2a206")
    new = collect(out / "new", args.candidate)
    with (out / "sizes.csv").open("w", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["crate", "old_bytes", "old_text", "old_data", "old_bss",
                         "new_bytes", "new_text", "new_data", "new_bss", "delta_bytes"])
        for name in BINS:
            writer.writerow([name, *old[name], *new[name], new[name][0] - old[name][0]])


if __name__ == "__main__":
    main()
