#!/bin/sh
# Run in a fresh private Oracle directory with the previously verified lab.
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ] && [ ! -e /etc/openwrt_release ] || exit 125
[ "$#" = 3 ] || exit 2
T=$(cd "$(dirname "$0")" && pwd)
LAB=$(cd "$1" && pwd); IMAGE=$(cd "$2" && pwd)
[ "$IMAGE" != / ] && [ -f "$IMAGE/usr/sbin/dnsmasq" ] || exit 2
umask 077
mkdir "$3"; cd "$3"
mkdir root; cp -R "$LAB/bin" "$LAB/ns" .
touch inside.sh
python3 -IB "$T/night_cycles_lab.py" dns >night_lab.sh
sed -e "s/for x in 'abc'/for x in ('First', 'Second', 'Third')/" \
    -e "s/('a.test', 'b.test', 'c.test')/('first.test', 'second.test', 'third.test')/" \
    -e "s/list('abc')/list('fst')/" "$T/night_cycles_dns.py" >fixture.py
cp "$T/night_cycles_stale.py" night_cycles_dns.py
for prefix in first next; do
    for variant in T V H M; do
        rc=0
        sudo -n timeout -k 2 30 ./ns /bin/sh -c 'umask 022; exec /bin/sh "$@"' sh \
            night_lab.sh "$IMAGE" "$PWD" dns "$variant" >"$prefix$variant" 2>&1 || rc=$?
        echo "$rc" >"$prefix$variant.rc"
        echo "$prefix$variant $rc"
    done
done
for i in $(seq 3 24); do
    rc=0
    sudo -n timeout -k 2 30 ./ns /bin/sh -c 'umask 022; exec /bin/sh "$@"' sh \
        night_lab.sh "$IMAGE" "$PWD" dns T >"case$i" 2>&1 || rc=$?
    echo "$rc" >"case$i.rc"
    echo "case$i $rc"
done
