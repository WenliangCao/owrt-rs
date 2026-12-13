#!/bin/sh
# On-device paired windows for wan6 RA hold-off (H) and the 911 beacon filter (W).
# RAM only: one staged UCI option and one module parameter; nothing reaches flash.
# Usage: AX3000T_MODIFY=approved sh cells.sh OUTDIR CAPTURE [CELLS] [SECONDS]
#   CELLS defaults to "V V H H V V"; W needs a loaded mt7915e with obss_bcn_duty_ms.
# Run it detached (setsid): changing a cell restarts wan6 and drops IPv6 for seconds.
# Exit: 0 sampled and restored (OUTDIR/complete exists), 1 not sampled but restored,
#       2 refused before any change, 3 NOT restored, take over by hand.
# Nothing here reboots the router. If this process is killed or hangs, its changes stay
# until somebody reverts them, so the operator's own rollback must be in place first.
set -u
option=network.wan6.ra_holdoff
ours="$option='60'"
refuse() { echo "refused: $*" >&2; exit 2; }

[ "${AX3000T_MODIFY:-}" = approved ] || refuse 'modifying run not approved'
out=${1:?output directory} capture=${2:?capture.sh} cells=${3:-V V H H V V} seconds=${4:-180}
root=${AX3000T_FIXTURE_ROOT:-}
if [ -n "$root" ]; then
    [ -f "$root/fixture-only" ] || refuse 'not a fixture'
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
read_duty() {
    read -r value < "$duty" || return 1
    case "$value" in ''|*[!0-9]*) return 1 ;; esac
    echo "$value"
}
# Overwrite only the value this run last confirmed. While a write is unconfirmed, either end
# of it counts.
set_duty() {
    now=$(read_duty) || return 1
    [ "$now" = "$duty_old" ] || [ "$now" = "$duty_new" ] || return 1
    duty_old=$now duty_new=$1
    echo "$1" > "$duty" && [ "$(read_duty)" = "$1" ] && duty_old=$1
}

# Preflight. Anything that cannot be read is a refusal, not an assumption.
case "$seconds" in ''|*[!0-9]*) refuse 'SECONDS must be a number' ;; esac
[ -r "$capture" ] || refuse 'capture.sh is not readable'
uses_w='' count=0
for cell in $cells; do
    case "$cell" in V|H) ;; W|HW) uses_w=1 ;; *) refuse "unknown cell $cell" ;; esac
    count=$((count+1))
done
[ "$count" -gt 0 ] || refuse 'no cells'
for tool in uci ubus pidof; do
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
duty_old=$was duty_new=$was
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
# wrote: empty = nothing of ours is staged, 1 = exactly our line is, unsure = a uci call
# was cut short. An equal value is no proof of ownership, so nothing else is ever reverted.
# uci records nothing when the value is already staged, so this detects other writers but
# cannot exclude them: nobody else may change the configuration during a run.
# applied: netifd may have been given our hold-off. foreign: somebody else is staging too.
wrote='' applied='' foreign=''
only_ours() {
    staged=$(uci changes) || return 1
    [ "$staged" = "${wrote:+$ours}" ] || { foreign=1; return 1; }
}
stage() {
    wrote=unsure
    uci set "$option=60" || return 1
    wrote=1
}
unstage() {
    [ -n "$wrote" ] || return 0
    staged=$(uci changes) || return 1
    # The whole staged history of wan6; reverting the option would drop every line of it.
    history=$(printf '%s\n' "$staged" | grep -F network.wan6)
    if [ "$wrote" = unsure ]; then
        [ -z "$history" ] || return 1
    else
        [ "$history" = "$ours" ] || return 1
        wrote=unsure
        uci revert "$option" || return 1
    fi
    wrote=''
}
restore() {
    bad=''
    unstage || bad="$bad unstage"
    if ! only_ours; then
        [ -n "$foreign" ] || bad="$bad staged-changes"
    fi
    if [ -n "$applied" ] || [ "$(running)" != 3 ]; then
        # A reload would also apply whatever else is staged.
        if [ -z "$bad$foreign" ]; then
            ubus call network reload || bad="$bad reload"
            await 3 || bad="$bad hold-off"
        else
            bad="$bad hold-off"
        fi
    fi
    [ -z "$uses_w" ] || [ "$(read_duty)" = "$was" ] || set_duty "$was" || bad="$bad beacon-filter"
    [ -z "$bad" ]
}
finish() {
    trap - EXIT
    trap '' HUP INT TERM
    [ -z "$sleeper" ] || kill "$sleeper" 2>/dev/null
    restore
    [ -z "$foreign" ] || {
        log 'foreign staged changes left alone'
        echo 'Staged UCI changes not from this run exist; neither applied nor dropped.' >&2
        uci changes >&2
    }
    if [ -n "$bad" ]; then
        log "RESTORE FAILED:$bad"
        echo "RESTORE FAILED:$bad. Take over: check uci changes, uci get $option, odhcp6c -m and $duty." >&2
        [ -z "$wrote" ] || echo "One staged $ours may be from this run; it reverts only what is surely its own." >&2
        [ -z "$foreign" ] || echo 'A reboot drops the other staged changes too.' >&2
        exit 3
    fi
    log restored
    [ -n "$sampled" ] && [ -z "$foreign" ] || { echo 'not a valid sample; original state restored' >&2; exit 1; }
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

n=0 cell=start
trap finish EXIT
trap 'exit 1' HUP INT TERM

for cell in $cells; do
    n=$((n+1)) holdoff=3 filter=0
    case "$cell" in H*) holdoff=60 ;; esac
    case "$cell" in *W) filter=10000 ;; esac
    only_ours || stop 'staged UCI changes unreadable or not from this run'
    if [ "$holdoff" = 60 ]; then
        [ -n "$wrote" ] || stage || stop 'uci set'
    else
        unstage || stop 'uci revert'
    fi
    only_ours || stop 'staged UCI changes unreadable or not from this run'
    [ "$holdoff" = 3 ] || applied=1
    ubus call network reload || stop 'network reload'
    await "$holdoff" || stop "odhcp6c did not reach hold-off $holdoff"
    [ "$holdoff" != 3 ] || applied=''
    if [ -n "$uses_w" ]; then set_duty "$filter" || stop 'beacon filter'; else filter=untouched; fi
    pause 25 || stop settle
    endpoint "$n-$cell-a" || stop 'first endpoint'
    pause "$seconds" || stop window
    endpoint "$n-$cell-b" || stop 'second endpoint'
    # Record what ran for the whole window, not what was asked for.
    only_ours || stop 'staged UCI changes unreadable or not from this run'
    [ "$(running)" = "$holdoff" ] || stop 'hold-off changed during the window'
    [ -z "$uses_w" ] || [ "$(read_duty)" = "$filter" ] || stop 'beacon filter changed'
    log "$n-$cell holdoff=$holdoff duty=$filter"
done
sampled=1
