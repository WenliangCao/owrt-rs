#!/bin/sh
# RAM-only mt7915e trial guard. Never writes the root overlay; rollback is
# detached and returns to the stock module visible through /rom/lib/modules.
set -eu
umask 077
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH

LOCK=/tmp/owrt-mt7915-trial.lock

now() { cut -d. -f1 /proc/uptime; }
boot_id() { cat /proc/sys/kernel/random/boot_id; }
log() { printf 'uptime=%s %s\n' "$(now)" "$*" >> "$BASE/guard.log"; }
put() { printf '%s\n' "$2" > "$BASE/$1.new"; mv -f "$BASE/$1.new" "$BASE/$1"; }

mod_field() {
    modinfo -F "$2" "$1" 2>/dev/null || strings "$1" | sed -n "s/^$2=//p" | head -1
}

valid_token() {
    case "$1" in ''|*[!a-f0-9-]*) return 1;; esac
    return 0
}

require_identity() {
    [ "$(id -u)" = 0 ] || {
        echo 'error: must run as root' >&2
        exit 1
    }
    valid_token "$TOKEN" || {
        echo 'error: TOKEN must contain only lowercase hex digits and hyphens' >&2
        exit 2
    }
    [ "$(boot_id)" = "$BOOT" ] || {
        echo 'error: boot_id mismatch' >&2
        exit 1
    }
}

check() {
    require_identity
    [ ! -e "$LOCK" ] || {
        echo 'error: another mt7915 trial guard is active' >&2
        exit 1
    }
    [ -d "$BASE" ] && [ ! -L "$BASE" ] || {
        echo 'error: trial directory must be a real directory under /tmp' >&2
        exit 1
    }
    [ -f "$BASE/mt7915e.ko" ] && [ ! -L "$BASE/mt7915e.ko" ] || {
        echo 'error: candidate mt7915e.ko must be a regular file' >&2
        exit 1
    }
    [ -f "$BASE/mt7915e.sha256" ] && [ ! -L "$BASE/mt7915e.sha256" ] || {
        echo 'error: mt7915e.sha256 must be a regular file' >&2
        exit 1
    }
    (cd "$BASE" && sha256sum -c mt7915e.sha256 >/dev/null) || {
        echo 'error: candidate mt7915e.ko does not match mt7915e.sha256' >&2
        exit 1
    }
    installed=/lib/modules/$(uname -r)/mt7915e.ko
    [ -f "$installed" ] && [ ! -L "$installed" ] || {
        echo "error: installed module missing or not a regular file: $installed" >&2
        exit 1
    }
    candidate_vermagic=$(mod_field "$BASE/mt7915e.ko" vermagic)
    installed_vermagic=$(mod_field "$installed" vermagic)
    candidate_depends=$(mod_field "$BASE/mt7915e.ko" depends)
    installed_depends=$(mod_field "$installed" depends)
    [ -n "$candidate_vermagic" ] && [ "$candidate_vermagic" = "$installed_vermagic" ] || {
        echo 'error: candidate/installed vermagic mismatch' >&2
        exit 1
    }
    [ -n "$candidate_depends" ] && [ "$candidate_depends" = "$installed_depends" ] || {
        echo 'error: candidate/installed depends mismatch' >&2
        exit 1
    }
    printf '%s\n' 'check: ok'
}

release_lock() {
    rm -f "$LOCK/owner"
    rmdir "$LOCK" 2>/dev/null || true
}


unload_mt7915e() {
    [ -d /sys/module/mt7915e ] || return 0
    rmmod mt7915e >> "$BASE/guard.log" 2>&1 && return 0
    # A failure is benign only when the module has already been concurrently unloaded.
    [ ! -d /sys/module/mt7915e ]
}

restore() {
    reason=$1
    log "restore: $reason"
    put state restoring
    wifi down >> "$BASE/guard.log" 2>&1 || true
    if ! unload_mt7915e; then
        put state rebooting
        log 'rmmod mt7915e failed during restore; rebooting to untouched stock ROM/overlay'
        sync
        /sbin/reboot -f
        exit 1
    fi
    if ! modprobe mt7915e >> "$BASE/guard.log" 2>&1; then
        put state rebooting
        log 'modprobe mt7915e failed; rebooting to untouched stock ROM/overlay'
        sync
        /sbin/reboot -f
        exit 1
    fi
    if ! wifi up >> "$BASE/guard.log" 2>&1; then
        put state rebooting
        log 'wifi up failed after stock modprobe; rebooting to stock state'
        sync
        /sbin/reboot -f
        exit 1
    fi
    put state restored
    log 'stock mt7915e restored; overlay was never modified'
}

run() {
    require_identity
    seconds=$SECONDS_COUNT
    case "$seconds" in ''|*[!0-9]*) exit 2;; esac
    [ "$seconds" -ge 60 ] && [ "$seconds" -le 300 ] || exit 2
    mkdir "$LOCK"
    printf '%s %s\n' "$$" "$TOKEN" > "$LOCK/owner"
    trap '' HUP
    trap 'touch "$BASE/rollback-requested" 2>/dev/null || true' INT TERM

    put state loading
    deadline=$(( $(now) + seconds ))
    put deadline "$deadline"
    log 'state=loading; stopping wifi before RAM-only module swap'
    wifi down >> "$BASE/guard.log" 2>&1 || true

    if ! rmmod mt7915e >> "$BASE/guard.log" 2>&1; then
        log 'rmmod mt7915e failed; live reload unsupported while WED active; restoring wifi and aborting without touching overlay'
        wifi up >> "$BASE/guard.log" 2>&1 || true
        put state rmmod-unsupported
        release_lock
        exit 1
    fi

    # shellcheck disable=SC2086 # INSMOD_ARGS are deliberately passed through.
    if ! insmod "$BASE/mt7915e.ko" $INSMOD_ARGS >> "$BASE/guard.log" 2>&1; then
        log 'insmod candidate failed; restoring stock module'
        restore 'insmod-failed'
        release_lock
        exit 1
    fi

    if ! wifi up >> "$BASE/guard.log" 2>&1; then
        log 'wifi up failed with candidate module; restoring stock module'
        restore 'candidate-wifi-up-failed'
        release_lock
        exit 1
    fi

    put state armed
    log "state=armed; deadline=$deadline"
    while [ "$(now)" -lt "$deadline" ]; do
        if [ -f "$BASE/confirmed" ]; then
            if [ "$(cat "$BASE/confirmed" 2>/dev/null || true)" = "$TOKEN $BOOT" ]; then
                put state confirmed
                log 'trial confirmed; candidate remains RAM-only until separate persistence gate'
                release_lock
                exit 0
            fi
            log 'ignoring malformed confirmation token'
            rm -f "$BASE/confirmed"
        fi
        if [ -e "$BASE/rollback-requested" ]; then
            restore 'explicit-rollback'
            release_lock
            exit 1
        fi
        sleep 2
    done

    restore 'confirmation-deadline-expired'
    release_lock
    exit 1
}

ACTION=${1:-}
TOKEN=${2:-}
BOOT=${3:-}
case "$ACTION" in
    check)
        [ "$#" = 3 ] || exit 2
        BASE=/tmp/owrt-mt7915-trial-$TOKEN
        check
        ;;
    arm)
        [ "$#" -ge 4 ] || exit 2
        SECONDS_COUNT=$4
        shift 4
        case "$SECONDS_COUNT" in ''|*[!0-9]*) exit 2;; esac
        [ "$SECONDS_COUNT" -ge 60 ] && [ "$SECONDS_COUNT" -le 300 ] || exit 2
        BASE=/tmp/owrt-mt7915-trial-$TOKEN
        check
        setsid /bin/sh "$0" run "$TOKEN" "$BOOT" "$SECONDS_COUNT" "$@" \
            </dev/null >> "$BASE/guard.log" 2>&1 &
        printf '%s\n' 'launched; wait for state armed before measurement'
        ;;
    run)
        [ "$#" -ge 4 ] || exit 2
        SECONDS_COUNT=$4
        shift 4
        INSMOD_ARGS=$*
        BASE=/tmp/owrt-mt7915-trial-$TOKEN
        run
        ;;
    confirm|rollback)
        [ "$#" = 3 ] || exit 2
        BASE=/tmp/owrt-mt7915-trial-$TOKEN
        require_identity
        [ -f "$BASE/state" ] || exit 1
        case "$ACTION" in
            confirm)
                [ "$(cat "$BASE/state")" = armed ] || exit 1
                put confirmed "$TOKEN $BOOT"
                printf '%s\n' 'confirmation recorded; wait for state confirmed'
                ;;
            rollback)
                case "$(cat "$BASE/state")" in armed|loading) ;; *) exit 1;; esac
                put rollback-requested "$(now)"
                printf '%s\n' 'rollback recorded; wait for state restored'
                ;;
        esac
        ;;
    *)
        echo 'usage: mt7915_kmod_trial_guard.sh check TOKEN BOOT | arm TOKEN BOOT SECONDS [INSMOD_ARGS...] | run TOKEN BOOT SECONDS [INSMOD_ARGS...] | confirm TOKEN BOOT | rollback TOKEN BOOT' >&2
        exit 2
        ;;
esac
