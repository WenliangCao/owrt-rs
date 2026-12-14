# Fragment appended to night_lab.sh, after all namespace gates.
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] || exit 125
[ "$scenario" = lease ] || exit 125
unshare -n sh -c 'touch "$1/tmp/ready1"; exec sleep 205' sh "$root" & a=$!
unshare -n sh -c 'touch "$1/tmp/ready2"; exec sleep 205' sh "$root" & b=$!
sleep 1
test -f "$root/tmp/ready1" && test -f "$root/tmp/ready2" || exit 125
for pid in "$a" "$b"; do
    [ "$(nsenter -t "$pid" -n ip -o link show | wc -l)" -eq 1 ] || exit 125
    nsenter -t "$pid" -n ip link set lo up
done
ip link add trial0 type veth peer name edge netns "$a"
nsenter -t "$a" -n ip link add uplink type veth peer name srv netns "$b"
nsenter -t "$a" -n ip link add srv type bridge
for dev in edge uplink; do
    nsenter -t "$a" -n ip link set "$dev" master srv up
done
nsenter -t "$a" -n ip addr add 192.0.2.1/24 dev srv
nsenter -t "$b" -n ip addr add 192.0.2.2/24 dev srv
for pid in "$a" "$b"; do nsenter -t "$pid" -n ip link set srv up; done
counters() {
    nsenter -t "$1" -n nft add table ip trial
    nsenter -t "$1" -n nft 'add chain ip trial observe { type filter hook input priority 0; }'
    for addr in 192.0.2."$2" 255.255.255.255; do
        nsenter -t "$1" -n nft add rule ip trial observe udp dport 67 ip daddr "$addr" counter
    done
}
counters "$a" 1
counters "$b" 2
observe() {
    while [ ! -e "$root/tmp/$1" ]; do sleep 0.2; done
    for pid in "$a" "$b"; do
        nsenter -t "$pid" -n nft list chain ip trial observe | awk '/counter packets/{print $(NF-2)}'
    done | xargs echo link "$1"
    touch "$root/tmp/$1.observed"
}
start_peer() {
    nsenter -t "$1" -n chroot "$root" /usr/sbin/dnsmasq -k --conf-file=/dev/null \
        --user= --group= --interface=srv --bind-interfaces --pid-file= --log-facility="/tmp/up$2" \
        --no-hosts --no-resolv --dhcp-leasefile="/tmp/lease$2" --dhcp-authoritative \
        --dhcp-range=192.0.2.10,192.0.2.10,120s --no-ping --address="/night.test/192.0.2.$2" & peer=$!
    sleep 1
    echo server "$2" "$(sha256sum /proc/$peer/exe | cut -d' ' -f1)"
    kill -0 "$peer"
}
(
    start_peer "$a" 1
    observe first
    kill "$peer"; wait "$peer"
    start_peer "$b" 2
    touch "$root/tmp/b_live"
    observe rebound
    other=$peer
    start_peer "$a" 1
    kill -0 "$other"
    touch "$root/tmp/both_live"
    observe next
    observe stop
    if [ "${PROBE:-0}" != 0 ]; then
        if [ "$PROBE" = 1 ]; then
            kill "$peer"; wait "$peer"
            kill -0 "$other"
        else
            kill "$other"; wait "$other"
            kill -0 "$peer"
        fi
        ip link add trial1 type veth peer name later netns "$a"
        nsenter -t "$a" -n ip link set later master srv up
        touch "$root/tmp/second"
    fi
    wait
) &
sleep 2
cd "$root"
exec chroot . /bin/sh /tmp/inside.sh "$scenario" "$variant"
