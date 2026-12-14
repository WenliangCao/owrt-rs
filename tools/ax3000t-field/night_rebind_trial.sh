# Fragment appended within the lease scenario of night_inside.sh.
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] || exit 125
read -r start rest </proc/uptime
INTERFACE=trial "$cli" -i trial0 -f -R -t 2 -T 2 -n -s /lib/netifd/dhcp.script & client=$!
count() { if [ -f "$1" ]; then grep -c "$2" "$1" || :; else echo 0; fi; }
elapsed() { awk -v s="$start" '{printf "%.2f",$1-s}' /proc/uptime; }
numbers() {
    echo "$(count /tmp/up1 DHCPACK)" "$(count /tmp/up2 DHCPACK)" \
        "$(count /tmp/up1 DHCPDISCOVER)" "$(count /tmp/up2 DHCPDISCOVER)" \
        "$(count /tmp/up1 DHCPRELEASE)" "$(count /tmp/up2 DHCPRELEASE)"
}
file=/tmp/resolv.conf.d/resolv.conf.auto
for phase in first rebound next; do
    if [ "$phase" = next ] && [ "${EARLY_STOP:-0}" = 1 ]; then
        while [ ! -f /tmp/both_live ]; do sleep 1; done
        touch /tmp/next
        break
    fi
    case "$phase" in first) total=1;; rebound) total=2;; next) total=3;; esac
    while [ $(( $(count /tmp/up1 DHCPACK) + $(count /tmp/up2 DHCPACK) )) -lt "$total" ]; do
        kill -0 "$client"
        sleep 1
    done
    sleep 1
    echo sample "$phase" "$(elapsed)" "$(numbers)"
    sha256sum /proc/$client/exe
    ip -4 addr show dev trial0 | grep -q 'inet 192.0.2.10/24 '
    [ "$(ip -4 addr show dev trial0 | grep -c 'inet ')" -eq 1 ]
    ubus call network.interface.trial status | jsonfilter -e '@["ipv4-address"][*].address' | grep -Fxq 192.0.2.10
    dns=$(awk '/^nameserver /{print $2}' "$file")
    case "$dns" in 192.0.2.1|192.0.2.2) ;; *) exit 1;; esac
    [ "$(ip -4 route show | awk '/^default/{print $3}')" = "$dns" ]
    nslookup -type=A night.test "$dns" >/tmp/answer
    awk '/^Name:/{seen=1} seen && /^Address/{print $NF}' /tmp/answer | grep -Fxq "$dns"
    echo resolved "$phase" "${dns##*.}"
    case "$phase" in
        first) touch /tmp/first;;
        rebound) test -f /tmp/b_live; touch /tmp/rebound;;
        next) test -f /tmp/both_live; touch /tmp/next;;
    esac
done
while [ ! -f /tmp/next.observed ]; do sleep 1; done
test -f /tmp/lease2
echo active before "$(wc -l </tmp/lease2)" "$(wc -l </tmp/lease1)"
kill "$client"; rc=0; wait "$client" || rc=$?
sleep 1
touch /tmp/stop
while [ ! -f /tmp/stop.observed ]; do sleep 1; done
echo active after "$(wc -l </tmp/lease2)" "$(wc -l </tmp/lease1)"
echo sample stop "$(elapsed)" "$(numbers)"
echo residual "$rc" "$(ip -4 addr show dev trial0 | grep -c 'inet ' || :)" \
    "$(ip -4 route show | grep -c '^default' || :)" "$(count "$file" '^nameserver ')"
if [ "${PROBE:-0}" != 0 ]; then
    while [ ! -f /tmp/second ]; do sleep 1; done
    ip link set trial1 up
    rc=0
    /sbin/udhcpc -i trial1 -f -q -n -t 2 -T 2 -s /bin/true || rc=$?
    sleep 1
    echo probe "$rc" "$(numbers)" "$(wc -l </tmp/lease2)" "$(wc -l </tmp/lease1)"
fi
