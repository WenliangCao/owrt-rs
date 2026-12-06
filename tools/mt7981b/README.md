# MT7981B Datapath Combo Deployment & Rollback Scripts

Since 0.4.0 the release image ships this tuning itself (`packaging/image/mt7981b/`).
These scripts remain for research images only; on a 0.4.0 image they would
shadow the packaged files. The one-off v0.3.3 candidate builder is retrievable
with `git show 0b0691be:tools/mt7981b/build-v033-amsdu-candidate.sh`.

These scripts persist and roll back the matched-throughput ABBA-verified MT7981B datapath combination on Xiaomi Mi Router AX3000T (OpenWrt 25.12.6):

1. Dynamic 5 GHz AP discovery via 5 GHz wiphy capability (`/sys/class/net/*/phy80211/name` + `iw phy <phy> info` 5 GHz band check + `type AP`, never depends on `phy1-ap0` numbering and never touches 2.4 GHz) → sets `rx-gro-list=off` (eliminates unnecessary fraglist GRO/GSO split overhead on Wi-Fi RX).
2. Dynamic `mt7915e` (`18000000.wifi`, GICv3 SPI 245) WFDMA IRQ lookup pinned to CPU1 (`smp_affinity=2`, isolating Wi-Fi IRQ/NAPI from GMAC CPU0).

See [optimization-opportunities.md](../../docs/platform/mt7981b/optimization-opportunities.md) for the full ABBA measurements and evidence.

## Safety Contract

- Both scripts refuse to contact the router unless `--yes` is explicitly supplied.
- Use `--dry-run` first to review generated init/hotplug scripts and planned commands offline.
- Neither script modifies UCI configuration or flashes firmware.
- Deployment automatically rolls back if post-apply state verification, `dmesg` check, or the 65 s DHCPv4 renew-survival window fails.

## Usage

```sh
# 1. Inspect generated files and plan offline (zero router contact)
sh tools/mt7981b/deploy-datapath-combo.sh --dry-run
sh tools/mt7981b/rollback-datapath-combo.sh --dry-run

# 2. Deploy (only after explicit user confirmation)
sh tools/mt7981b/deploy-datapath-combo.sh --host openwrt --mode ethtool --yes

# 3. Roll back to stock defaults at any time
sh tools/mt7981b/rollback-datapath-combo.sh --host openwrt --yes
```
