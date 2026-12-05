#!/bin/sh
# Deploy verified MT7981B datapath combo tuning (5 GHz AP rx-gro-list=off +
# mt7915e WFDMA IRQ pinned to CPU1) with dynamic 5 GHz wiphy AP discovery
# (name-independent; never touches 2.4 GHz), dynamic IRQ lookup, pre-state
# inspection, post-deploy health/DHCP-renew verification, and auto-rollback.
#
# Safety contract:
#   - Does NOT touch physical router unless --yes is passed.
#   - Use --dry-run to inspect every file and remote command offline.
#   - Does NOT modify UCI config or flash firmware.
#   - Does NOT add sysupgrade keep.d persistence unless --keep-on-sysupgrade is set.
#
# Usage:
#   sh tools/mt7981b/deploy-datapath-combo.sh --dry-run
#   sh tools/mt7981b/deploy-datapath-combo.sh --host openwrt --mode ethtool --keep-on-sysupgrade --yes
set -eu

HOST=openwrt
MODE=ethtool
ETHFEAT_BIN=
IFACE=auto
WIFI_IRQ_NAME=mt7915e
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
  --iface <auto|name>        5 GHz AP netdev or 'auto' for 5 GHz wiphy discovery (default: auto)
  --wifi-irq-name <name>     Interrupt name in /proc/interrupts (default: mt7915e)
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
#   1) Disable rx-gro-list on 5 GHz AP interface(s) discovered via 5 GHz wiphy (never touches 2.4 GHz)
#   2) Pin ${WIFI_IRQ_NAME} WFDMA IRQ to smp_affinity=${CPU_MASK} (isolates Wi-Fi IRQ/NAPI from GMAC CPU0)

START=99
STOP=10
EXTRA_COMMANDS="status"
EXTRA_HELP="	status	Show current 5 GHz AP rx-gro-list and Wi-Fi IRQ smp_affinity"

IFACE_OVERRIDE='${IFACE}'
WIFI_IRQ_NAME='${WIFI_IRQ_NAME}'
CPU_MASK='${CPU_MASK}'
ORIG_MASK='${ORIG_MASK}'
TOOL_MODE='${MODE}'

find_wifi_irq() {
	awk -v name="\$WIFI_IRQ_NAME" '\$NF == name { sub(/:$/, "", \$1); print \$1; exit }' /proc/interrupts
}

# True iff netdev belongs to a 5 GHz wiphy (and NOT 2.4 GHz) and is an AP interface.
is_5g_ap_iface() {
	local dev="\$1"
	local phy info has5g has2g iftype ch_mhz
	[ -r "/sys/class/net/\$dev/phy80211/name" ] || return 1
	phy=\$(cat "/sys/class/net/\$dev/phy80211/name" 2>/dev/null) || return 1
	[ -n "\$phy" ] || return 1
	info=\$(iw phy "\$phy" info 2>/dev/null) || return 1
	has5g=\$(printf '%s\n' "\$info" | grep -cE '^[[:space:]]*\* 5[0-9]{3}(\.[0-9]+)? MHz' || true)
	has2g=\$(printf '%s\n' "\$info" | grep -cE '^[[:space:]]*\* 24[0-9]{2}(\.[0-9]+)? MHz' || true)
	[ "\$has5g" -gt 0 ] || return 1
	iftype=\$(iw dev "\$dev" info 2>/dev/null | awk '/^[[:space:]]*type / { print \$2; exit }')
	[ "\$iftype" = "AP" ] || return 1
	if [ "\$has2g" -gt 0 ]; then
		# Dual-band wiphy fallback: require active 5 GHz channel (>=5000 MHz)
		ch_mhz=\$(iw dev "\$dev" info 2>/dev/null | awk '/^[[:space:]]*channel / { gsub(/[()]/, "", \$3); print \$3; exit }')
		[ -n "\$ch_mhz" ] && [ "\$ch_mhz" -ge 5000 ] 2>/dev/null || return 1
	fi
	return 0
}

find_5g_ap_ifaces() {
	local path dev
	if [ "\$IFACE_OVERRIDE" != "auto" ]; then
		[ -d "/sys/class/net/\$IFACE_OVERRIDE" ] && printf '%s\n' "\$IFACE_OVERRIDE"
		return 0
	fi
	for path in /sys/class/net/*; do
		[ -r "\$path/phy80211/name" ] || continue
		dev=\${path##*/}
		if is_5g_ap_iface "\$dev"; then
			printf '%s\n' "\$dev"
		fi
	done
}

set_gro_list_dev() {
	local dev="\$1"
	local state="\$2"
	[ -d "/sys/class/net/\$dev" ] || return 0
	if [ "\$TOOL_MODE" = "ethfeat" ] && [ -x /usr/local/sbin/ethfeat ]; then
		if [ "\$state" = "off" ]; then
			/usr/local/sbin/ethfeat "\$dev" rx-gro-list 0 >/dev/null
		else
			/usr/local/sbin/ethfeat "\$dev" rx-gro-list 1 >/dev/null
		fi
	elif command -v ethtool >/dev/null 2>&1; then
		ethtool -K "\$dev" rx-gro-list "\$state" >/dev/null
	else
		logger -t mt7981b-datapath-tune "missing tool (\$TOOL_MODE) for rx-gro-list on \$dev"
		return 1
	fi
}

get_gro_list_dev() {
	local dev="\$1"
	[ -d "/sys/class/net/\$dev" ] || { echo "missing"; return 0; }
	if [ "\$TOOL_MODE" = "ethfeat" ] && [ -x /usr/local/sbin/ethfeat ]; then
		case "\$(/usr/local/sbin/ethfeat "\$dev" rx-gro-list 2>/dev/null || true)" in
			*": 0"*|0) echo "off" ;;
			*": 1"*|1) echo "on" ;;
			*) echo "unknown" ;;
		esac
	elif command -v ethtool >/dev/null 2>&1; then
		ethtool -k "\$dev" 2>/dev/null | awk '/^rx-gro-list:/ { print \$2; exit }'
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
	echo "\$mask" > "/proc/irq/\$irq/smp_affinity"
}

start() {
	local dev rc=0 irq
	if set_irq_affinity "\$CPU_MASK"; then
		irq=\$(find_wifi_irq)
		[ -n "\$irq" ] && logger -t mt7981b-datapath-tune "applied IRQ \$irq (\$WIFI_IRQ_NAME) smp_affinity=\$CPU_MASK"
	else
		rc=1
	fi
	for dev in \$(find_5g_ap_ifaces); do
		if set_gro_list_dev "\$dev" off; then
			logger -t mt7981b-datapath-tune "applied rx-gro-list=off on 5G AP \$dev"
		else
			rc=1
		fi
	done
	return "\$rc"
}

stop() {
	local dev
	for dev in \$(find_5g_ap_ifaces); do
		set_gro_list_dev "\$dev" on || true
	done
	set_irq_affinity "\$ORIG_MASK" || true
}

status() {
	local irq aff devs dev gro out
	irq=\$(find_wifi_irq)
	aff="missing"
	[ -n "\$irq" ] && [ -r "/proc/irq/\$irq/smp_affinity" ] && aff=\$(cat "/proc/irq/\$irq/smp_affinity")
	devs=\$(find_5g_ap_ifaces)
	if [ -z "\$devs" ]; then
		printf 'iface=none rx-gro-list=missing wifi_irq_name=%s irq=%s smp_affinity=%s\n' \
			"\$WIFI_IRQ_NAME" "\${irq:-none}" "\$aff"
		return 0
	fi
	for dev in \$devs; do
		gro=\$(get_gro_list_dev "\$dev")
		printf 'iface=%s rx-gro-list=%s wifi_irq_name=%s irq=%s smp_affinity=%s\n' \
			"\$dev" "\$gro" "\$WIFI_IRQ_NAME" "\${irq:-none}" "\$aff"
	done
}
EOF
}

render_hotplug_script() {
    cat <<EOF
#!/bin/sh
# Re-apply MT7981B datapath tuning when any 5 GHz AP netdev is added, moved, or registered.
# Identifies 5 GHz radio by wiphy band capability (never depends on phyN-ap0 numbering, never touches 2.4 GHz).
[ -n "\$INTERFACE" ] || exit 0
case "\$ACTION" in
	add|move|register)
		[ -r "/sys/class/net/\$INTERFACE/phy80211/name" ] || exit 0
		PHY=\$(cat "/sys/class/net/\$INTERFACE/phy80211/name" 2>/dev/null) || exit 0
		INFO=\$(iw phy "\$PHY" info 2>/dev/null) || exit 0
		HAS5G=\$(printf '%s\n' "\$INFO" | grep -cE '^[[:space:]]*\* 5[0-9]{3}(\.[0-9]+)? MHz' || true)
		HAS2G=\$(printf '%s\n' "\$INFO" | grep -cE '^[[:space:]]*\* 24[0-9]{2}(\.[0-9]+)? MHz' || true)
		[ "\$HAS5G" -gt 0 ] || exit 0
		[ "\$HAS2G" -eq 0 ] || exit 0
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
        printf '/etc/init.d/mt7981b-datapath-tune\n/etc/hotplug.d/net/50-mt7981b-datapath-tune\n/etc/rc.d/S99mt7981b-datapath-tune\n/etc/rc.d/K10mt7981b-datapath-tune\n/lib/upgrade/keep.d/mt7981b-datapath-tune\n'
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
IRQ=\$(awk -v name="${WIFI_IRQ_NAME}" '\$NF == name { sub(/:$/, "", \$1); print \$1; exit }' /proc/interrupts)
test -n "\$IRQ" || { echo "ERROR: IRQ ${WIFI_IRQ_NAME} not found in /proc/interrupts" >&2; exit 1; }
AFF=\$(cat "/proc/irq/\$IRQ/smp_affinity")
DMESG_PRE=\$(dmesg | wc -l)
FOUND_5G=0
for path in /sys/class/net/*; do
    [ -r "\$path/phy80211/name" ] || continue
    dev=\${path##*/}
    phy=\$(cat "\$path/phy80211/name")
    has5g=\$(iw phy "\$phy" info 2>/dev/null | grep -cE '^[[:space:]]*\* 5[0-9]{3}(\.[0-9]+)? MHz' || true)
    has2g=\$(iw phy "\$phy" info 2>/dev/null | grep -cE '^[[:space:]]*\* 24[0-9]{2}(\.[0-9]+)? MHz' || true)
    iftype=\$(iw dev "\$dev" info 2>/dev/null | awk '/^[[:space:]]*type / { print \$2; exit }')
    gro="n/a"
    command -v ethtool >/dev/null 2>&1 && gro=\$(ethtool -k "\$dev" 2>/dev/null | awk '/^rx-gro-list:/{print \$2;exit}')
    echo "PRE_WIFI dev=\$dev phy=\$phy type=\$iftype has2g=\$has2g has5g=\$has5g rx-gro-list=\$gro"
    if [ "\$has5g" -gt 0 ] && [ "\$has2g" -eq 0 ] && [ "\$iftype" = "AP" ]; then
        FOUND_5G=\$((FOUND_5G + 1))
    fi
done
test "\$FOUND_5G" -ge 1 || { echo "ERROR: no 5 GHz AP interface found" >&2; exit 1; }
echo "PRE_IRQ=\$IRQ PRE_AFF=\$AFF PRE_DMESG_LINES=\$DMESG_PRE FOUND_5G=\$FOUND_5G"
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
    ssh -o BatchMode=yes "$HOST" "mkdir -p /usr/local/sbin && cat > /usr/local/sbin/ethfeat.tmp && chmod 0755 /usr/local/sbin/ethfeat.tmp && mv -f /usr/local/sbin/ethfeat.tmp /usr/local/sbin/ethfeat" < "$ETHFEAT_BIN"
fi

echo "==> [3/5] Installing init and hotplug scripts on $HOST"
ssh -o BatchMode=yes "$HOST" "cat > /tmp/mt7981b-datapath-tune.init.tmp" < "$TMPDIR/init"
ssh -o BatchMode=yes "$HOST" "cat > /tmp/50-mt7981b-datapath-tune.hotplug.tmp" < "$TMPDIR/hotplug"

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
        echo "/etc/rc.d/S99mt7981b-datapath-tune"
        echo "/etc/rc.d/K10mt7981b-datapath-tune"
        echo "/lib/upgrade/keep.d/mt7981b-datapath-tune"
        [ "${MODE}" = "ethfeat" ] && echo "/usr/local/sbin/ethfeat" || true
    } > /lib/upgrade/keep.d/mt7981b-datapath-tune
    chmod 0644 /lib/upgrade/keep.d/mt7981b-datapath-tune
fi

/etc/init.d/mt7981b-datapath-tune enable || rollback_on_err
/etc/init.d/mt7981b-datapath-tune start || rollback_on_err

check_state() {
    STATUS=\$(/etc/init.d/mt7981b-datapath-tune status)
    echo "STATE: \$STATUS"
    [ -n "\$STATUS" ] || { echo "ERROR: empty status" >&2; return 1; }
    printf '%s\n' "\$STATUS" | while IFS= read -r line; do
        case "\$line" in
            *"iface=none"*) echo "ERROR: no 5G AP found: \$line" >&2; exit 1 ;;
            *"rx-gro-list=off"*"smp_affinity=${CPU_MASK}"*|*"rx-gro-list=0"*"smp_affinity=${CPU_MASK}"*) ;;
            *) echo "ERROR: unexpected state: \$line" >&2; exit 1 ;;
        esac
    done || return 1
    # Verify 2.4 GHz AP interface(s) remain untouched (rx-gro-list=on)
    if command -v ethtool >/dev/null 2>&1; then
        for path in /sys/class/net/*; do
            [ -r "\$path/phy80211/name" ] || continue
            dev=\${path##*/}
            phy=\$(cat "\$path/phy80211/name")
            has2g=\$(iw phy "\$phy" info 2>/dev/null | grep -cE '^[[:space:]]*\* 24[0-9]{2}(\.[0-9]+)? MHz' || true)
            has5g=\$(iw phy "\$phy" info 2>/dev/null | grep -cE '^[[:space:]]*\* 5[0-9]{3}(\.[0-9]+)? MHz' || true)
            if [ "\$has2g" -gt 0 ] && [ "\$has5g" -eq 0 ]; then
                gro2g=\$(ethtool -k "\$dev" 2>/dev/null | awk '/^rx-gro-list:/{print \$2;exit}')
                echo "STATE_2G: iface=\$dev rx-gro-list=\$gro2g (untouched)"
                [ "\$gro2g" = "on" ] || { echo "ERROR: 2.4G iface \$dev unexpectedly changed: \$gro2g" >&2; return 1; }
            fi
        done
    fi
    DMESG_NOW=\$(dmesg | wc -l)
    if [ "\$DMESG_NOW" -gt "\$DMESG_BEFORE" ]; then
        echo "WARNING: dmesg grew from \$DMESG_BEFORE to \$DMESG_NOW:" >&2
        dmesg | tail -n \$((DMESG_NOW - DMESG_BEFORE)) >&2
        return 1
    fi
}

echo "==> [4/5] Immediate state and service health verification"
check_state || rollback_on_err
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
