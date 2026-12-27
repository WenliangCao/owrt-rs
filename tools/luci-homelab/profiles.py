#!/usr/bin/env python3
"""Opt-in public synthetic configuration overlays for isolated LuCI guests.

Profiles add only configuration files. They never edit ACLs, installed
packages, menu dependencies, kernel capabilities or production files.
"""

from __future__ import annotations

import argparse
from pathlib import Path


# This reproduces the server/client sections written by the public v0.4.1
# /etc/uci-defaults/50-attendedsysupgrade script. The URL uses the reserved
# .invalid domain so tests cannot accidentally contact a real upgrade service.
ASU_CONFIG = b"""config server 'server'
\toption url 'https://asu.invalid'

config client 'client'
\toption upgrade_packages '1'
\toption auto_search '0'
\toption advanced_mode '0'
"""

PROFILES: dict[str, dict] = {
    "asu-config": {
        "description": (
            "Create the public synthetic attendedsysupgrade UCI configuration "
            "missing from the disposable guest; ACL and rpcd are already in v0.4.1."
        ),
        "files": {"etc/config/attendedsysupgrade": ASU_CONFIG},
    }
}


def materialize(name: str, output: Path) -> None:
    if name not in PROFILES:
        raise ValueError(f"unknown profile {name!r}; choose from {', '.join(sorted(PROFILES))}")
    output.mkdir(parents=True, exist_ok=True, mode=0o700)
    for relative, content in PROFILES[name]["files"].items():
        if not content:
            raise ValueError(f"profile {name} contains no content for {relative}")
        target = output / relative
        target.parent.mkdir(parents=True, exist_ok=True, mode=0o755)
        if target.exists():
            if target.read_bytes() != content:
                raise ValueError(f"profile {name} conflicts with existing {relative}")
            continue
        target.write_bytes(content)
        target.chmod(0o600)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--list", action="store_true", help="list opt-in profiles")
    parser.add_argument("--materialize", choices=sorted(PROFILES))
    parser.add_argument("--out", type=Path, help="new overlay directory")
    args = parser.parse_args()
    if args.list:
        for name, spec in sorted(PROFILES.items()):
            print(f"{name}: {spec['description']}")
        return
    if not args.materialize or args.out is None:
        parser.error("use --list or --materialize NAME --out DIR")
    materialize(args.materialize, args.out)
    print(args.out)


if __name__ == "__main__":
    main()
