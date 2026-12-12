#!/bin/sh
# Drive native_trial_guard.sh's `run` loop with a virtual clock and a scripted
# health result, and check when it asks for the firmware rollback. Nothing is
# flashed: restore() is replaced by a recorder. Linux only (/proc boot id).
# Usage: sh native_trial_guard_selftest.sh [GUARD]
set -eu
guard=${1:-$(dirname "$0")/native_trial_guard.sh}
[ -r /proc/sys/kernel/random/boot_id ] || { echo 'native_trial_guard_selftest: NOT RUN (needs Linux /proc)'; exit 0; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
boot=$(cat /proc/sys/kernel/random/boot_id)

# Every substitution must hit, or the test would exercise something else.
for line in 'BASE=/root/owrt-native-trial' 'uptime_seconds() {' 'restore() {' '            sleep 15'; do
    [ "$(grep -cF "$line" "$guard")" = 1 ] || { echo "FAIL: '$line' is not unique in $guard"; exit 1; }
done
awk -v base="$work/base" -v work="$work" '
    /^BASE=/ { print "BASE=" base; next }
    /^uptime_seconds\(\) \{/ { print "uptime_seconds() { cat " work "/clock; }"; next }
    /^restore\(\) \{/ { print "restore() { echo \"rollback@$(uptime_seconds)\" >> " work "/events; }"; skip = 1; next }
    skip { if ($0 == "}") skip = 0; next }
    /^            sleep 15$/ { print "            sh " work "/tick"; next }
    { gsub("/tmp/owrt-native", work "/lock"); print }
' "$guard" > "$work/guard.sh"

# One 15-second step: deliver the confirmation when due, disarm at the end.
cat > "$work/tick" <<EOF
now=\$((\$(cat $work/clock) + 15)); echo \$now > $work/clock
confirm=\$(cat $work/confirm)
if [ "\$confirm" -gt 0 ] && [ \$now -ge \$confirm ]; then echo 'tok $boot' > $work/base/accepted; fi
[ \$now -lt 1500 ] || rm -f $work/base/armed
EOF

# check NAME CONFIRM_AT(0=never) "BAD_FROM-BAD_TO ..." EXPECTED_EVENTS
check() {
    rm -rf "$work/base" "$work/events" "$work"/lock*; mkdir "$work/base"
    echo 30 > "$work/clock"; echo "$2" > "$work/confirm"; echo tok > "$work/base/armed"; : > "$work/events"
    {
        echo '#!/bin/sh'
        echo "now=\$(cat $work/clock)"
        for span in $3; do echo "[ \$now -lt ${span%-*} ] || [ \$now -gt ${span#*-} ] || exit 1"; done
        echo 'exit 0'
    } > "$work/base/bounded"
    chmod 755 "$work/base/bounded"
    sh "$work/guard.sh" run
    got=$(tr '\n' ' ' < "$work/events")
    if [ "$got" = "$4" ]; then echo "ok: $1"; else echo "FAIL: $1: expected '$4', got '$got'"; exit 1; fi
}

check 'never confirmed: rollback at the 600-second deadline' 0 '' 'rollback@630 '
check 'healthy and confirmed' 420 '' ''
check 'one failed probe just before a late confirmation' 420 '400-410' ''
check 'one failed probe just after a late confirmation' 420 '430-440' ''
check 'confirmed just before the unconfirmed deadline' 615 '600-610' ''
check 'confirmed but never healthy: 300 seconds from confirmation' 420 '405-2000' 'rollback@720 '
check 'stable, then health lost for good' 120 '300-2000' 'rollback@600 '
echo 'native_trial_guard_selftest: passed'
