# Only entered in the first two phases in the isolated client chroot.
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] && [ "$1" = lease ] || exit 125
old=$(cat /sys/class/net/trial0/ifindex)
touch /tmp/"$step".swap
if [ "${QUICK:-0}" = 0 ]; then
    while [ ! -f /tmp/"$step".deleted ]; do sleep 1; done
    sleep 4
    [ ! -e /sys/class/net/trial0 ]
    old_proc=0
    old_pidfile=0
    [ ! -e /proc/"$client" ] || old_proc=1
    [ ! -e "$pid" ] || old_pidfile=1
    echo absent "$step" "$old_proc" "$old_pidfile" "$(ip -4 route | grep -c '^default' || :)" \
        "$(count "$file" '^nameserver ')" "$(wc -l </tmp/leases)" \
        "$(ubus call network.interface.trial status | jsonfilter -e '@.up')"
    [ "$old_proc" = 0 ] && [ "$old_pidfile" = 0 ] || exit 23
    touch /tmp/"$step".recreate
fi
while [ ! -f /tmp/"$step".created ]; do sleep 1; done
[ "$(cat /sys/class/net/trial0/ifindex)" != "$old" ]
[ "$(cat /sys/class/net/trial0/address)" = "$(cat /tmp/mac)" ]
[ ! -e /proc/"$client" ] || exit 23
echo replaced "$step"
if [ "$step" = selected ]; then rm /usr/sbin/udhcpc-rs; fi
