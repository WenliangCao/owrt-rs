#!/bin/sh
# Drive native_trial_guard.sh's `run` loop with a virtual clock and a scripted
# health result, and check when it asks for the firmware rollback. Nothing is
# flashed: roll_back() is replaced by a recorder. Linux only (/proc boot id).
# Usage: sh native_trial_guard_selftest.sh [GUARD]
set -eu
guard=${1:-$(dirname "$0")/native_trial_guard.sh}
[ -r /proc/sys/kernel/random/boot_id ] || { echo 'native_trial_guard_selftest: NOT RUN (needs Linux /proc)'; exit 0; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
boot=$(cat /proc/sys/kernel/random/boot_id)

# Every substitution must hit, or the test would exercise something else.
for line in 'BASE=/root/owrt-native-trial' 'uptime_seconds() {' 'roll_back() {' '    flock -n 9 || return 75' \
    '        sha256sum -c /usr/share/owrt-control-plane/rust.sha256 >/dev/null'; do
    [ "$(grep -cF "$line" "$guard")" = 1 ] || { echo "FAIL: '$line' is not unique in $guard"; exit 1; }
done
awk -v base="$work/base" -v work="$work" '
    /^BASE=/ { print "BASE=" base; next }
    /^uptime_seconds\(\) \{/ { print "uptime_seconds() { cat " work "/clock; }"; next }
    /^roll_back\(\) \{/ { print "roll_back() { echo \"rollback@$(uptime_seconds)\" >> " work "/events; }"; skip = 1; next }
    skip { if ($0 == "}") skip = 0; next }
    /^ +sha256sum -c \/usr\/share\// { next }
    /^ +sleep 15$/ { print "sh " work "/tick"; next }
    # the gap between reading `accepted` and owning the decision lock
    /^    flock -n 9 \|\| return 75$/ { print "sh " work "/gap" }
    { gsub("/tmp/owrt-native", work "/lock"); print }
' "$guard" > "$work/guard.sh"

# One 15-second step: deliver each confirmation when due, disarm at the end.
cat > "$work/tick" <<EOF
now=\$((\$(cat $work/clock) + 15)); echo \$now > $work/clock
later=
for at in \$(cat $work/confirm); do
    if [ \$now -ge \$at ]; then echo "tok $boot confirm-\$at" > $work/base/accepted; else later="\$later \$at"; fi
done
echo "\$later" > $work/confirm
[ \$now -lt 1500 ] || rm -f $work/base/armed
# A confirm that holds the lock until it is killed, its EXIT trap unrun.
[ ! -s $work/holder ] || [ \$now -lt 100 ] || { kill -9 \$(cat $work/holder); : > $work/holder; }
EOF
: > "$work/gap"
: > "$work/holder"
hold=

# check NAME "CONFIRM_AT ..." "BAD_FROM-BAD_TO ..." EXPECTED_EVENTS [UNHEALTHY_BOOTS]
check() {
    rm -rf "$work/base" "$work/events" "$work"/lock*; mkdir "$work/base"
    echo 30 > "$work/clock"; echo "$2" > "$work/confirm"; echo tok > "$work/base/armed"; : > "$work/events"
    echo "${5:-0}" > "$work/base/unhealthy-boots"
    {
        echo '#!/bin/sh'
        echo "now=\$(cat $work/clock)"
        for span in $3; do echo "[ \$now -lt ${span%-*} ] || [ \$now -gt ${span#*-} ] || exit 1"; done
        echo 'exit 0'
    } > "$work/base/bounded"
    chmod 755 "$work/base/bounded"
    if [ -n "$hold" ]; then
        sh -c "exec 9> $work/lock-decision.flock; flock 9; : > $work/lock-held; exec sleep 1000" &
        echo $! > "$work/holder"
        while [ ! -e "$work/lock-held" ]; do sleep 0.1; done
    fi
    sh "$work/guard.sh" run
    got=$(tr '\n' ' ' < "$work/events")
    if [ "$got" = "$4" ]; then echo "ok: $1"; else echo "FAIL: $1: expected '$4', got '$got'"; exit 1; fi
}

check 'never confirmed: rollback at the 600-second deadline' '' '' 'rollback@630 '
check 'healthy and confirmed' 420 '' ''
check 'one failed probe just before a late confirmation' 420 '400-410' ''
check 'one failed probe just after a late confirmation' 420 '430-440' ''
check 'confirmed just before the unconfirmed deadline' 615 '600-610' ''
check 'confirmed but never healthy: 300 seconds from confirmation' 420 '405-2000' 'rollback@720 '
check 'confirmed again: 300 seconds from the last one' '420 600' '405-590 605-2000' 'rollback@900 '
check 'stable, then health lost for good' 120 '300-2000' 'rollback@600 '
check 'third unhealthy boot' '' '' 'rollback@30 ' 2

echo "echo 'tok $boot first' > $work/base/accepted" > "$work/gap"
check 'confirmed between the deadline and the decision' '' '' ''
echo "[ -e $work/base/again ] || { : > $work/base/again; echo 'tok $boot second' > $work/base/accepted; }" > "$work/gap"
check 'confirmed again between the deadline and the decision' 420 '405-2000' 'rollback@1035 '
echo "echo 'tok $boot first' > $work/base/accepted" > "$work/gap"
check 'third unhealthy boot, confirmed before the decision' '' '' '' 2
: > "$work/gap"

hold=1
check 'confirm killed while it held the decision lock' '' '' 'rollback@630 '
check 'third unhealthy boot waits out a confirm, then rolls back' '' '' 'rollback@105 ' 2
hold=

# Two confirms in one boot have to be told apart.
echo tok > "$work/base/armed"; rm -f "$work/base/accepted"; printf '#!/bin/sh\n' > "$work/base/bounded"
sh "$work/guard.sh" confirm tok "$boot"; first=$(cat "$work/base/accepted")
sh "$work/guard.sh" confirm tok "$boot"; second=$(cat "$work/base/accepted")
case "$first|$second" in "tok $boot "*"|tok $boot "*) ;; *) echo "FAIL: accepted is '$first', then '$second'"; exit 1 ;; esac
[ "$first" != "$second" ] || { echo "FAIL: a second confirm wrote the same record"; exit 1; }
echo 'ok: each confirm writes its own record'
echo 'native_trial_guard_selftest: passed'
