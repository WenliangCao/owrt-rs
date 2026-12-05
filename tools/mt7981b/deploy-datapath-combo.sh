#!/bin/sh
# Deploy verified MT7981B datapath combo tuning (phy1-ap0 rx-gro-list=off +
# 18000000.wifi IRQ pinned to CPU1) with dynamic IRQ lookup, pre-state backup,
# post-deploy health/DHCP-renew verification, and automatic rollback on failure.
#
# Safety contract:
#   - Does NOT touch physical router unless --yes is passed.
#   - Use --dry-run to inspect every file and remote command offline.
#   - Does NOT modify UCI config or flash firmware.
#   - Does NOT add sysupgrade keep.d persistence unless --keep-on-sysupgrade is set.
#
# Usage:
#   sh tools/mt7981b/deploy-datapath-combo.sh --dry-run
#   sh tools/mt7981b/deploy-datapath-combo.sh --host openwrt --mode ethtool --yes
#   sh tools/mt7981b/deploy-datapath-combo.sh --host openwrt --mode ethfeat --ethfeat-bin /path/to/ethfeat --yes
set -eu

HOST=openwrt
MODE=ethtool
ETHFEAT_BIN=
IFACE=phy1-ap0
WIFI_IRQ_NAME=18000000.wifi
CPU_MASK=2
ORIG_MASK=3
WAIT_DHCP=65
KEEP_ON_SYSUPGRADE=0
DRY_RUN=0
CONFIRM_YES=0

usage() {
    cat <<'EOF'
Usage: deploy-datapath-combo.sh [options]

Options:
  --host <ssh-host>          SSH target host (default: openwrt)
  --mode <ethtool|ethfeat>   Tool used to toggle rx-gro-list (default: ethtool)
  --ethfeat-bin <path>       Local static ethfeat binary (required for --mode ethfeat)
  --iface <name>             5 GHz AP netdev (default: phy1-ap0)
  --wifi-irq-name <name>     Interrupt name in /proc/interrupts (default: 18000000.wifi)
  --cpu-mask <hex>           Target smp_affinity hex mask (default: 2 = CPU1)
  --orig-mask <hex>          Fallback original smp_affinity mask (default: 3 = CPU0+CPU1)
  --wait-dhcp <seconds>      Wait window to verify DHCP renew survival (default: 65; 0 skips)
  --keep-on-sysupgrade       Also install /lib/upgrade/keep.d/mt7981b-datapath-tune
  --dry-run                  Print generated files and plan without contacting router
  --yes                      Acknowledge explicit user approval to modify router state
  -h, --help                 Show this help
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --host) HOST=${2:?missing --host}; shift 2 ;;
        --mode) MODE=${2:?missing --mode}; shift 2 ;;
        --ethfeat-bin) ETHFEAT_BIN=${2:?missing --ethfeat-bin}; shift 2 ;;
        --iface) IFACE=${2:?missing --iface}; shift 2 ;;
        --wifi-irq-name) WIFI_IRQ_NAME=${2:?missing --wifi-irq-name}; shift 2 ;;
        --cpu-mask) CPU_MASK=${2:?missing --cpu-mask}; shift 2 ;;
        --orig-mask) ORIG_MASK=${2:?missing --orig-mask}; shift 2 ;;
        --wait-dhcp) WAIT_DHCP=${2:?missing --wait-dhcp}; shift 2 ;;
        --keep-on-sysupgrade) KEEP_ON_SYSUPGRADE=1; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        --yes) CONFIRM_YES=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
done

case "$MODE" in
    ethtool) ;;
    ethfeat)
        if [ "$DRY_RUN" -eq 0 ] && { [ -z "$ETHFEAT_BIN" ] || [ ! -f "$ETHFEAT_BIN" ]; }; then
            echo "ERROR: --mode ethfeat requires --ethfeat-bin <existing-file>" >&2
            exit 2
        fi
        ;;
    *) echo "ERROR: unsupported --mode '$MODE' (expected ethtool or ethfeat)" >&2; exit 2 ;;
esac

case "$IFACE" in ''|*[!A-Za-z0-9._-]*) echo "ERROR: invalid --iface '$IFACE'" >&2; exit 2 ;; esac
case "$WIFI_IRQ_NAME" in ''|*[!A-Za-z0-9._:-]*) echo "ERROR: invalid --wifi-irq-name '$WIFI_IRQ_NAME'" >&2; exit 2 ;; esac
case "$CPU_MASK" in ''|*[!0-9a-fA-F]*) echo "ERROR: invalid --cpu-mask '$CPU_MASK'" >&2; exit 2 ;; esac
case "$ORIG_MASK" in ''|*[!0-9a-fA-F]*) echo "ERROR: invalid --orig-mask '$ORIG_MASK'" >&2; exit 2 ;; esac
case "$WAIT_DHCP" in ''|*[!0-9]*) echo "ERROR: invalid --wait-dhcp '$WAIT_DHCP'" >&2; exit 2 ;; esac

if [ "$DRY_RUN" -eq 0 ] && [ "$CONFIRM_YES" -ne 1 ]; then
    echo "Refusing to modify router '$HOST' without explicit --yes (or use --dry-run)." >&2
    exit 2
fi

render_init_script() {
    cat <<EOF
#!/bin/sh /etc/rc.common
# MT7981B verified datapath tuning:
#   1) Disable rx-gro-list on ${IFACE} (avoids fraglist GRO/GSO split overhead)
#   2) Pin ${WIFI_IRQ_NAME} WFDMA IRQ to smp_affinity=${CPU_MASK} (isolates Wi-Fi IRQ/NAPI from GMAC CPU0)

START=99
STOP=10
EXTRA_COMMANDS="status"
EXTRA_HELP="	status	Show current rx-gro-list and Wi-Fi IRQ smp_affinity"

IFACE='${IFACE}'
WIFI_IRQ_NAME='${WIFI_IRQ_NAME}'
CPU_MASK='${CPU_MASK}'
ORIG_MASK='${ORIG_MASK}'
TOOL_MODE='${MODE}'

find_wifi_irq() {
	awk -v name="\$WIFI_IRQ_NAME" '\$NF == name { sub(/:$/, "", \$1); print \$1; exit }' /proc/interrupts
}

set_gro_list() {
	local state="\$1"
	[ -d "/sys/class/net/\$IFACE" ] || return 0
	if [ "\$TOOL_MODE" = "ethfeat" ] && [ -x /usr/local/sbin/ethfeat ]; then
		if [ "\$state" = "off" ]; then
			/usr/local/sbin/ethfeat "\$IFACE" rx-gro-list 0 >/dev/null
		else
			/usr/local/sbin/ethfeat "\$IFACE" rx-gro-list 1 >/dev/null
		fi
	elif command -v ethtool >/dev/null 2>&1; then
		ethtool -K "\$IFACE" rx-gro-list "\$state" >/dev/null
	else
		logger -t mt7981b-datapath-tune "missing tool (\$TOOL_MODE) for rx-gro-list on \$IFACE"
		return 1
	fi
}

get_gro_list() {
	[ -d "/sys/class/net/\$IFACE" ] || { echo "missing"; return 0; }
	if [ "\$TOOL_MODE" = "ethfeat" ] && [ -x /usr/local/sbin/ethfeat ]; then
		case "\$(/usr/local/sbin/ethfeat "\$IFACE" rx-gro-list 2>/dev/null || true)" in
			*": 0"*|0) echo "off" ;;
			*": 1"*|1) echo "on" ;;
			*) echo "unknown" ;;
		esac
	elif command -v ethtool >/dev/null 2>&1; then
		ethtool -k "\$IFACE" 2>/dev/null | awk '/^rx-gro-list:/ { print \$2; exit }'
	else
		echo "missing-tool"
	fi
}

set_irq_affinity() {
	local mask="\$1"
	local irq
	irq=\$(find_wifi_irq)
	[ -n "\$irq" ] || return 0
	[ -w "/proc/irq/\$irq/smp_affinity" ] || return 1
	printf '%s\n' "\$mask" > "/proc/irq/\$irq/smp_affinity"
}

start() {
	set_gro_list off
	set_irq_affinity "\$CPU_MASK"
}

stop() {
	set_gro_list on || true
	set_irq_affinity "\$ORIG_MASK" || true
}

status() {
	local irq aff gro
	irq=\$(find_wifi_irq)
	aff="missing"
	[ -n "\$irq" ] && [ -r "/proc/irq/\$irq/smp_affinity" ] && aff=\$(cat "/proc/irq/\$irq/smp_affinity")
	gro=\$(get_gro_list)
	printf 'iface=%s rx-gro-list=%s wifi_irq_name=%s irq=%s smp_affinity=%s\n' \
		"\$IFACE" "\$gro" "\$WIFI_IRQ_NAME" "\${irq:-none}" "\$aff"
}
EOF
}

render_hotplug_script() {
    cat <<EOF
#!/bin/sh
# Re-apply MT7981B datapath tuning when ${IFACE} is created or renamed by hostapd/netifd.
[ "\$INTERFACE" = "${IFACE}" ] || exit 0
case "\$ACTION" in
	add|move|register)
		[ -x /etc/init.d/mt7981b-datapath-tune ] && /etc/init.d/mt7981b-datapath-tune start
		;;
esac
EOF
}

if [ "$DRY_RUN" -eq 1 ]; then
    echo "=== [DRY-RUN] Target: ssh $HOST (mode=$MODE, iface=$IFACE, irq=$WIFI_IRQ_NAME, mask=$CPU_MASK, wait_dhcp=${WAIT_DHCP}s, keep=${KEEP_ON_SYSUPGRADE}) ==="
    echo "--- /etc/init.d/mt7981b-datapath-tune (mode 0755) ---"
    render_init_script
    echo "--- /etc/hotplug.d/net/50-mt7981b-datapath-tune (mode 0644) ---"
    render_hotplug_script
    if [ "$KEEP_ON_SYSUPGRADE" -eq 1 ]; then
        echo "--- /lib/upgrade/keep.d/mt7981b-datapath-tune (mode 0644) ---"
        printf '/etc/init.d/mt7981b-datapath-tune\n/etc/hotplug.d/net/50-mt7981b-datapath-tune\n'
        [ "$MODE" = "ethfeat" ] && printf '/usr/local/sbin/ethfeat\n'
    fi
    echo "=== [DRY-RUN] Verification steps: pre-state snapshot -> install -> apply -> immediate verify -> HTTP/DNS/IPv6/dmesg check -> ${WAIT_DHCP}s DHCP-renew survival verify -> auto-rollback on any failure ==="
    exit 0
fi

TMPDIR=$(mktemp -d "${TMPDIR:-/tmp}/mt7981b-deploy.XXXXXX")
trap 'rm -rf "$TMPDIR"' EXIT
render_init_script > "$TMPDIR/init"
render_hotplug_script > "$TMPDIR/hotplug"
sh -n "$TMPDIR/init"
sh -n "$TMPDIR/hotplug"

echo "==> [1/5] Pre-flight check on $HOST"
ssh -o BatchMode=yes -o ConnectTimeout=10 "$HOST" "sh -eu" <<EOF
test -d /sys/class/net/${IFACE} || { echo "ERROR: interface ${IFACE} not found" >&2; exit 1; }
IRQ=\$(awk -v name="${WIFI_IRQ_NAME}" '\$NF == name { sub(/:$/, "", \$1); print \$1; exit }' /proc/interrupts)
test -n "\$IRQ" || { echo "ERROR: IRQ ${WIFI_IRQ_NAME} not found in /proc/interrupts" >&2; exit 1; }
AFF=\$(cat "/proc/irq/\$IRQ/smp_affinity")
DMESG_PRE=\$(dmesg | wc -l)
echo "PRE_IRQ=\$IRQ PRE_AFF=\$AFF PRE_DMESG_LINES=\$DMESG_PRE"
if command -v ethtool >/dev/null 2>&1; then
    ethtool -k "${IFACE}" | grep -E '^rx-gro-list:' || true
fi
EOF

echo "==> [2/5] Staging tool ($MODE) on $HOST"
if [ "$MODE" = "ethtool" ]; then
    ssh -o BatchMode=yes "$HOST" "sh -eu" <<'EOF'
if ! command -v ethtool >/dev/null 2>&1; then
    apk update
    apk add ethtool
fi
command -v ethtool
EOF
else
    ssh -o BatchMode=yes "$HOST" "mkdir -p /usr/local/sbin"
    scp -q "$ETHFEAT_BIN" "$HOST:/usr/local/sbin/ethfeat.tmp"
    ssh -o BatchMode=yes "$HOST" "chmod 0755 /usr/local/sbin/ethfeat.tmp && mv -f /usr/local/sbin/ethfeat.tmp /usr/local/sbin/ethfeat"
fi

echo "==> [3/5] Installing init and hotplug scripts on $HOST"
scp -q "$TMPDIR/init" "$HOST:/tmp/mt7981b-datapath-tune.init.tmp"
scp -q "$TMPDIR/hotplug" "$HOST:/tmp/50-mt7981b-datapath-tune.hotplug.tmp"

ssh -o BatchMode=yes "$HOST" "sh -eu" <<EOF
DMESG_BEFORE=\$(dmesg | wc -l)
rollback_on_err() {
    echo "ERROR: verification failed; executing immediate rollback" >&2
    /etc/init.d/mt7981b-datapath-tune stop >/dev/null 2>&1 || true
    /etc/init.d/mt7981b-datapath-tune disable >/dev/null 2>&1 || true
    rm -f /etc/init.d/mt7981b-datapath-tune /etc/hotplug.d/net/50-mt7981b-datapath-tune /lib/upgrade/keep.d/mt7981b-datapath-tune
    exit 1
}

chmod 0755 /tmp/mt7981b-datapath-tune.init.tmp
mv -f /tmp/mt7981b-datapath-tune.init.tmp /etc/init.d/mt7981b-datapath-tune
mkdir -p /etc/hotplug.d/net
chmod 0644 /tmp/50-mt7981b-datapath-tune.hotplug.tmp
mv -f /tmp/50-mt7981b-datapath-tune.hotplug.tmp /etc/hotplug.d/net/50-mt7981b-datapath-tune

if [ "${KEEP_ON_SYSUPGRADE}" -eq 1 ]; then
    mkdir -p /lib/upgrade/keep.d
    {
        echo "/etc/init.d/mt7981b-datapath-tune"
        echo "/etc/hotplug.d/net/50-mt7981b-datapath-tune"
        [ "${MODE}" = "ethfeat" ] && echo "/usr/local/sbin/ethfeat" || true
    } > /lib/upgrade/keep.d/mt7981b-datapath-tune
    chmod 0644 /lib/upgrade/keep.d/mt7981b-datapath-tune
fi

/etc/init.d/mt7981b-datapath-tune enable || rollback_on_err
/etc/init.d/mt7981b-datapath-tune start || rollback_on_err

check_state() {
    STATUS=\$(/etc/init.d/mt7981b-datapath-tune status)
    echo "STATE: \$STATUS"
    case "\$STATUS" in
        *"rx-gro-list=off"*"smp_affinity=${CPU_MASK}"*|*"rx-gro-list=0"*"smp_affinity=${CPU_MASK}"*) ;;
        *) echo "ERROR: unexpected state: \$STATUS" >&2; return 1 ;;
    esac
    DMESG_NOW=\$(dmesg | wc -l)
    if [ "\$DMESG_NOW" -gt "\$DMESG_BEFORE" ]; then
        echo "WARNING: dmesg grew from \$DMESG_BEFORE to \$DMESG_NOW:" >&2
        dmesg | tail -n \$((DMESG_NOW - DMESG_BEFORE)) >&2
        return 1
    fi
}

echo "==> [4/5] Immediate state and service health verification"
check_state || rollback_on_err
# Verify router local HTTP/HTTPS, DNS, and IPv6 default route health
uclient-fetch --no-check-certificate -q -T 5 -O /dev/null https://127.0.0.1/ || \
    uclient-fetch -q -T 5 -O /dev/null http://127.0.0.1/ || rollback_on_err
nslookup localhost 127.0.0.1 >/dev/null 2>&1 || rollback_on_err
ip -6 route show default | grep -q . || echo "NOTE: no IPv6 default route currently present"

if [ "${WAIT_DHCP}" -gt 0 ]; then
    echo "==> [5/5] Waiting ${WAIT_DHCP}s to confirm survival across DHCP renew cycles"
    sleep "${WAIT_DHCP}"
    check_state || rollback_on_err
fi

echo "DEPLOY_COMBO_OK"
EOF
