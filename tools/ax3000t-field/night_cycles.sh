#!/bin/sh
# Oracle Linux only. Usage: sh night_cycles.sh LAB IMAGE NEW_PRIVATE_DIR [series]
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ] && [ ! -e /etc/openwrt_release ] || exit 125
[ "$#" = 3 ] || [ "$#" = 4 ] || exit 2
T=$(cd "$(dirname "$0")" && pwd)
LAB=$(cd "$1" && pwd); IMAGE=$(cd "$2" && pwd)
[ "$IMAGE" != / ] && [ -e "$IMAGE/usr/sbin/dnsmasq" ] || exit 2
umask 077
mkdir "$3"; cd "$3"
mkdir root; cp -R "$LAB/bin" "$LAB/ns" .
cp "$T/night_cycles_dns.py" .
series=${4:-all}
case "$series" in all|bus|slow|sub|dns|lease) :;; *) exit 2;; esac
run_case() {
    name=$1; seconds=$2; method=$3; variant=$4; shift 4
    rc=0
    sudo -n timeout -k 2 "$seconds" "$@" ./ns /bin/sh -c \
        'umask "$1"; shift; exec /bin/sh "$@"' sh "${mask:-022}" \
        night_lab.sh "$IMAGE" "$PWD" "$method" "$variant" >"$name" 2>&1 || rc=$?
    echo "$rc" >"$name.rc"
    echo "$name $rc"
    [ "$rc" = 0 ] || exit "$rc"
}
cp "$T/night_lab.sh" .
if [ "$series" = bus ] || [ "$series" = all ]; then
    cp "$T/night_cycles_bus.sh" inside.sh
    for v in V M; do
        run_case "normal$v" 450 bus "$v"
        for f in 0 1; do
            run_case "trace$v$f" 65 bus "$v" env CYCLES=2 STDERR="$f" strace -ff -o "call$v$f" -e trace=execve,connect,bind,setgid,setuid
        done
        mask=077 run_case "mask$v" 60 bus "$v" env CYCLES=1 strace -ff -o "deny$v" -e trace=execve,connect,setuid
    done
fi
if [ "$series" = slow ] || [ "$series" = all ]; then
    cp "$T/night_cycles_slow.sh" inside.sh
    for v in V M; do
        run_case "slow$v" 40 bus "$v" strace -ff -s 8 -e trace=execve,sendmsg,sendto,writev -o "out$v"
    done
fi
if [ "$series" = sub ] || [ "$series" = all ]; then
    cp "$T/night_cycles_sub.sh" inside.sh
    for v in V M; do
        for f in 0 1; do run_case "sub$v$f" 80 bus "$v" env SUB="$f"; done
        run_case "pool$v" 80 bus "$v" env POOL=1
    done
fi
if [ "$series" = dns ] || [ "$series" = all ]; then
    touch inside.sh
    python3 -IB "$T/night_cycles_lab.py" dns >night_lab.sh
    for v in T V H M; do
        if [ "$v" != T ]; then run_case "second$v" 80 dns "$v"; fi
        run_case "warm$v" 80 dns "$v" env D5_WARM=1
        run_case "ptr$v" 80 dns "$v" env D5_PTR=1
    done
fi
if [ "$series" = lease ] || [ "$series" = all ]; then
    cp "$T/night_cycles_lease.sh" inside.sh
    python3 -IB "$T/night_cycles_lab.py" lease >night_lab.sh
    for v in T V H M; do run_case "lease$v" 85 lease "$v"; done
fi
