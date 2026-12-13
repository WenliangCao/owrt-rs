#!/bin/sh
# On-device paired windows for wan6 RA hold-off (H) and the 911 beacon filter (W).
# RAM only: one staged UCI option and one module parameter; nothing reaches flash.
# Usage: AX3000T_MODIFY=approved sh cells.sh OUTDIR CAPTURE [CELLS] [SECONDS]
#   CELLS defaults to "V V H H V V"; W needs a loaded mt7915e with obss_bcn_duty_ms.
# Run it detached (setsid): changing a cell restarts wan6 and drops IPv6 for seconds.
# Exit: 0 sampled and restored (OUTDIR/complete exists), 1 not sampled but restored,
#       2 refused before any change, 3 NOT restored, take over by hand.
# A separate watchdog reboots the router, which drops both changes, if this process
# dies or hangs. It is armed only while OUTDIR/armed exists.
set -u
option=network.wan6.ra_holdoff
ours="$option='60'"
refuse() { echo "refused: $*" >&2; exit 2; }

[ "${AX3000T_MODIFY:-}" = approved ] || refuse 'modifying run not approved'
out=${1:?output directory} capture=${2:?capture.sh} cells=${3:-V V H H V V} seconds=${4:-180}
root=${AX3000T_FIXTURE_ROOT:-} reboot=reboot
if [ -n "$root" ]; then
    [ -f "$root/fixture-only" ] || refuse 'not a fixture'
    # Some shells prefer built-in applets to PATH; a test must never reach the real one.
    reboot=$root/bin/reboot
else
    case "$out" in /tmp/*) ;; *) refuse 'OUTDIR must be under /tmp' ;; esac
fi
duty=$root/sys/module/mt7915e/parameters/obss_bcn_duty_ms

# The effective hold-off of the only odhcp6c; fails when it cannot be established.
running() {
    pid=$(pidof odhcp6c) || return 1
    case "$pid" in ''|*[!0-9]*) return 1 ;; esac
    args=$(tr '\0' '\n' < "$root/proc/$pid/cmdline") && [ -n "$args" ] || return 1
    value=$(printf '%s\n' "$args" | sed -n 's/^-m//p')
    case "$value" in '') echo 3 ;; *[!0-9]*) return 1 ;; *) echo "$value" ;; esac
}
uptime_s() { read -r up _ < "$root/proc/uptime" && echo "${up%%.*}"; }
read_duty() {
    read -r value < "$duty" || return 1
    case "$value" in ''|*[!0-9]*) return 1 ;; esac
    echo "$value"
}
set_duty() { echo "$1" > "$duty" && [ "$(read_duty)" = "$1" ]; }

# Preflight. Anything that cannot be read is a refusal, not an assumption.
case "$seconds" in ''|*[!0-9]*) refuse 'SECONDS must be a number' ;; esac
[ -r "$capture" ] || refuse 'capture.sh is not readable'
uses_w='' count=0
for cell in $cells; do
    case "$cell" in V|H) ;; W|HW) uses_w=1 ;; *) refuse "unknown cell $cell" ;; esac
    count=$((count+1))
done
[ "$count" -gt 0 ] || refuse 'no cells'
for tool in uci ubus pidof setsid "$reboot"; do
    command -v "$tool" >/dev/null || refuse "missing $tool"
done
staged=$(uci changes) || refuse 'cannot read staged UCI changes'
[ -z "$staged" ] || refuse 'staged UCI changes present'
section=$(uci show network.wan6) && [ -n "$section" ] || refuse 'cannot read network.wan6'
case "$section" in *"$option="*) refuse 'ra_holdoff already configured' ;; esac
[ "$(running)" = 3 ] || refuse 'running odhcp6c is unknown or not at the default hold-off'
was=''
if [ -n "$uses_w" ]; then
    was=$(read_duty) && [ -w "$duty" ] || refuse 'cannot save the beacon filter value'
fi
start=$(uptime_s) || refuse 'cannot read uptime'
mkdir "$out" || refuse 'OUTDIR must be new'

log() { echo "$*" >> "$out/log"; }
sleeper='' sampled=''
pause() {
    sleep "$1" & sleeper=$!
    wait "$sleeper"; status=$?
    sleeper=''
    return "$status"
}
await() {
    tries=0
    while [ "$tries" -lt 30 ]; do
        [ "$(running)" = "$1" ] && return 0
        tries=$((tries+1)); pause 1
    done
    return 1
}
# Never revert or apply a staged change this run does not own.
unstage() {
    staged=$(uci changes) || return 1
    case "$staged" in *"$ours"*) uci revert "$option" ;; esac
}
only_ours() {
    staged=$(uci changes) || return 1
    case "$staged" in ''|"$ours") return 0 ;; *) foreign=1; return 1 ;; esac
}
restore() {
    foreign='' bad=''
    unstage || bad="$bad unstage"
    if [ "$(running)" != 3 ]; then
        if only_ours && [ -z "$staged" ]; then
            ubus call network reload || bad="$bad reload"
            await 3 || bad="$bad hold-off"
        else
            bad="$bad staged-changes"
        fi
    elif ! staged=$(uci changes); then
        bad="$bad staged-changes"
    else
        case "$staged" in *"$ours"*) bad="$bad unstage" ;; esac
    fi
    [ -z "$uses_w" ] || set_duty "$was" || bad="$bad beacon-filter"
    [ -z "$bad" ]
}
finish() {
    trap - EXIT
    trap '' HUP INT TERM
    [ -z "$sleeper" ] || kill "$sleeper" 2>/dev/null
    if ! restore; then
        log "RESTORE FAILED:$bad"
        echo "RESTORE FAILED:$bad. Take over: check uci changes, odhcp6c -m and $duty." >&2
        if [ -n "$foreign" ]; then
            # A reboot would discard somebody else's staged work.
            rm -f "$out/armed"
            echo 'Other staged UCI changes exist; they were neither applied nor dropped.' >&2
        else
            echo "The watchdog reboots the router; remove $out/armed to cancel." >&2
        fi
        exit 3
    fi
    rm -f "$out/armed"
    log restored
    [ -n "$sampled" ] || { echo 'sampling failed; original state restored' >&2; exit 1; }
    echo complete > "$out/complete" || exit 1
    exit 0
}
stop() { log "STOPPED at $n-$cell: $*"; exit 1; }
endpoint() {
    AX3000T_OBSERVE=approved sh "$capture" --approved-local > "$out/$1.part" || return 1
    case "$(head -n 1 "$out/$1.part")" in begin\ *) ;; *) return 1 ;; esac
    case "$(tail -n 1 "$out/$1.part")" in end\ *) ;; *) return 1 ;; esac
    mv "$out/$1.part" "$out/$1.txt"
}

deadline=$((start + count * (seconds + 120) + 120))
: > "$out/armed" || refuse 'cannot arm the watchdog'
# shellcheck disable=SC2016
setsid sh -c '
    while [ -e "$1/armed" ]; do
        read -r up _ < "$2/proc/uptime" || up=0
        [ "${up%%.*}" -lt "$3" ] || { echo "watchdog reboot" >> "$1/log"; "$4"; exit; }
        sleep 5
    done' watchdog "$out" "$root" "$deadline" "$reboot" </dev/null >/dev/null 2>&1 &
n=0 cell=start
trap finish EXIT
trap 'exit 1' HUP INT TERM

for cell in $cells; do
    n=$((n+1)) holdoff=3 filter=0
    case "$cell" in H*) holdoff=60 ;; esac
    case "$cell" in *W) filter=10000 ;; esac
    only_ours || stop 'staged UCI changes unreadable or not from this run'
    if [ "$holdoff" = 60 ]; then
        uci set "$option=60" || stop 'uci set'
    else
        unstage || stop 'uci revert'
    fi
    only_ours || stop 'staged UCI changes unreadable or not from this run'
    ubus call network reload || stop 'network reload'
    await "$holdoff" || stop "odhcp6c did not reach hold-off $holdoff"
    if [ -n "$uses_w" ]; then set_duty "$filter" || stop 'beacon filter'; else filter=untouched; fi
    pause 25 || stop settle
    endpoint "$n-$cell-a" || stop 'first endpoint'
    pause "$seconds" || stop window
    endpoint "$n-$cell-b" || stop 'second endpoint'
    # Record what ran for the whole window, not what was asked for.
    [ "$(running)" = "$holdoff" ] || stop 'hold-off changed during the window'
    [ -z "$uses_w" ] || [ "$(read_duty)" = "$filter" ] || stop 'beacon filter changed'
    log "$n-$cell holdoff=$holdoff duty=$filter"
done
sampled=1
