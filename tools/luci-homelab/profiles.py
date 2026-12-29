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

# Two disabled public mac80211 sections and two disabled interfaces. This is
# configuration only: the guest has no radio PHY and no synthetic iwinfo or
# luci-rpc reply. Both pages must represent the radios as lacking live state.
WIRELESS_CONFIG = b"""config wifi-device 'radio0'
\toption type 'mac80211'
\toption band '2g'
\toption channel '1'
\toption htmode 'HE20'
\toption disabled '1'

config wifi-device 'radio1'
\toption type 'mac80211'
\toption band '5g'
\toption channel '36'
\toption htmode 'HE80'
\toption disabled '1'

config wifi-iface 'default_radio0'
\toption device 'radio0'
\toption network 'lan'
\toption mode 'ap'
\toption ssid 'Offline 2G'
\toption encryption 'none'
\toption disabled '1'

config wifi-iface 'default_radio1'
\toption device 'radio1'
\toption network 'lan'
\toption mode 'sta'
\toption ssid 'Offline 5G'
\toption encryption 'none'
\toption disabled '1'
"""

# The public root contains Filogic wireless modules, while the disposable
# guest runs an unrelated armsr kernel. Loading them panics that kernel. This
# standard kmodloader blacklist keeps the real no-radio state observable and
# does not add a device, module, firmware or synthetic RPC response.
WIRELESS_MODULES_CONFIG = b"""# Opt-in luci-homelab offline wireless profile.
blacklist cfg80211
blacklist mac80211
"""

PROFILES: dict[str, dict] = {
    "asu-config": {
        "description": (
            "Create the public synthetic attendedsysupgrade UCI configuration "
            "missing from the disposable guest; ACL and rpcd are already in v0.4.1."
        ),
        "files": {"etc/config/attendedsysupgrade": ASU_CONFIG},
    },
    "wireless-offline": {
        "description": (
            "Add two disabled public mac80211 wifi-device sections and two disabled "
            "interfaces for offline-page coverage. The QEMU guest has no radio PHY; "
            "this never simulates hardware or wireless RPC success."
        ),
        "files": {
            "etc/config/wireless": WIRELESS_CONFIG,
            "etc/modules.conf": WIRELESS_MODULES_CONFIG,
        },
    },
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
