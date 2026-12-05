#!/bin/sh
# Roll back MT7981B datapath combo tuning (restore phy1-ap0 rx-gro-list=on and
# 18000000.wifi IRQ smp_affinity=3, remove init/hotplug persistence files).
#
# Safety contract:
#   - Does NOT touch physical router unless --yes is passed.
#   - Use --dry-run to inspect every rollback command offline.
#
# Usage:
#   sh tools/mt7981b/rollback-datapath-combo.sh --dry-run
#   sh tools/mt7981b/rollback-datapath-combo.sh --host openwrt --yes
#   sh tools/mt7981b/rollback-datapath-combo.sh --host openwrt --remove-ethtool --yes
set -eu

HOST=openwrt
IFACE=phy1-ap0
WIFI_IRQ_NAME=18000000.wifi
ORIG_MASK=3
REMOVE_ETHTOOL=0
DRY_RUN=0
CONFIRM_YES=0

usage() {
    cat <<'EOF'
Usage: rollback-datapath-combo.sh [options]

Options:
  --host <ssh-host>          SSH target host (default: openwrt)
  --iface <name>             5 GHz AP netdev (default: phy1-ap0)
  --wifi-irq-name <name>     Interrupt name in /proc/interrupts (default: 18000000.wifi)
  --orig-mask <hex>          Restored smp_affinity hex mask (default: 3 = CPU0+CPU1)
  --remove-ethtool           Also run 'apk del ethtool' after restoring rx-gro-list
  --dry-run                  Print rollback actions without contacting router
  --yes                      Acknowledge explicit user approval to modify router state
  -h, --help                 Show this help
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --host) HOST=${2:?missing --host}; shift 2 ;;
        --iface) IFACE=${2:?missing --iface}; shift 2 ;;
        --wifi-irq-name) WIFI_IRQ_NAME=${2:?missing --wifi-irq-name}; shift 2 ;;
        --orig-mask) ORIG_MASK=${2:?missing --orig-mask}; shift 2 ;;
        --remove-ethtool) REMOVE_ETHTOOL=1; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        --yes) CONFIRM_YES=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
done

case "$IFACE" in ''|*[!A-Za-z0-9._-]*) echo "ERROR: invalid --iface '$IFACE'" >&2; exit 2 ;; esac
case "$WIFI_IRQ_NAME" in ''|*[!A-Za-z0-9._:-]*) echo "ERROR: invalid --wifi-irq-name '$WIFI_IRQ_NAME'" >&2; exit 2 ;; esac
case "$ORIG_MASK" in ''|*[!0-9a-fA-F]*) echo "ERROR: invalid --orig-mask '$ORIG_MASK'" >&2; exit 2 ;; esac

if [ "$DRY_RUN" -eq 0 ] && [ "$CONFIRM_YES" -ne 1 ]; then
    echo "Refusing to modify router '$HOST' without explicit --yes (or use --dry-run)." >&2
    exit 2
fi

if [ "$DRY_RUN" -eq 1 ]; then
    cat <<EOF
=== [DRY-RUN] Rollback plan on ssh ${HOST} ===
1. If /etc/init.d/mt7981b-datapath-tune exists: stop and disable it.
2. Restore ${IFACE} rx-gro-list=on (via ethtool or /usr/local/sbin/ethfeat).
3. Restore ${WIFI_IRQ_NAME} IRQ smp_affinity=${ORIG_MASK}.
4. Remove:
   - /etc/init.d/mt7981b-datapath-tune
   - /etc/hotplug.d/net/50-mt7981b-datapath-tune
   - /lib/upgrade/keep.d/mt7981b-datapath-tune
   - /usr/local/sbin/ethfeat (if present)
5. Optional (--remove-ethtool=${REMOVE_ETHTOOL}): apk del ethtool.
6. Verify stock state restored and dmesg delta == 0.
EOF
    exit 0
fi

ssh -o BatchMode=yes -o ConnectTimeout=10 "$HOST" "sh -eu" <<EOF
DMESG_BEFORE=\$(dmesg | wc -l)

if [ -x /etc/init.d/mt7981b-datapath-tune ]; then
    /etc/init.d/mt7981b-datapath-tune stop || true
    /etc/init.d/mt7981b-datapath-tune disable || true
fi

if [ -d "/sys/class/net/${IFACE}" ]; then
    if command -v ethtool >/dev/null 2>&1; then
        ethtool -K "${IFACE}" rx-gro-list on >/dev/null
    elif [ -x /usr/local/sbin/ethfeat ]; then
        /usr/local/sbin/ethfeat "${IFACE}" rx-gro-list 1 >/dev/null
    fi
fi

IRQ=\$(awk -v name="${WIFI_IRQ_NAME}" '\$NF == name { sub(/:$/, "", \$1); print \$1; exit }' /proc/interrupts)
if [ -n "\$IRQ" ] && [ -w "/proc/irq/\$IRQ/smp_affinity" ]; then
    printf '%s\n' "${ORIG_MASK}" > "/proc/irq/\$IRQ/smp_affinity"
fi

rm -f /etc/init.d/mt7981b-datapath-tune \
      /etc/hotplug.d/net/50-mt7981b-datapath-tune \
      /lib/upgrade/keep.d/mt7981b-datapath-tune \
      /usr/local/sbin/ethfeat

if [ "${REMOVE_ETHTOOL}" -eq 1 ] && command -v ethtool >/dev/null 2>&1; then
    apk del ethtool
fi

AFF="missing"
[ -n "\$IRQ" ] && [ -r "/proc/irq/\$IRQ/smp_affinity" ] && AFF=\$(cat "/proc/irq/\$IRQ/smp_affinity")
GRO="not-checked"
if [ -d "/sys/class/net/${IFACE}" ] && command -v ethtool >/dev/null 2>&1; then
    GRO=\$(ethtool -k "${IFACE}" | awk '/^rx-gro-list:/ { print \$2; exit }')
fi
DMESG_AFTER=\$(dmesg | wc -l)
echo "RESTORED: iface=${IFACE} rx-gro-list=\$GRO irq=\${IRQ:-none} smp_affinity=\$AFF dmesg_delta=\$((DMESG_AFTER - DMESG_BEFORE))"
test "\$AFF" = "${ORIG_MASK}"
if [ "\$GRO" != "not-checked" ]; then
    test "\$GRO" = "on"
fi
echo "ROLLBACK_COMBO_OK"
EOF
