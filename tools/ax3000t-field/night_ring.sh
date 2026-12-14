#!/bin/sh
# Run only on the separate arm64 Linux lab host. Paths refer to trusted inputs.
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ]
[ "$#" -eq 4 ] || { echo 'night_ring.sh release-root logd-rs fresh-output pilot|measure|controls|limits|pressure|rescue|fragments' >&2; exit 2; }
image=$(realpath "$1"); candidate=$(realpath "$2"); phase=$4
here=$(CDPATH='' cd -- "$(dirname "$0")" && pwd)
umask 077
mkdir "$3"
cd "$3"
mkdir root bin
cp "$candidate" bin/logd-rs
cp "$here/night_ring_inside.sh" inside.sh
cp "$here/night_lab.sh" .
compile() { gcc -Os -static -s -Wall -Wextra -Werror "$1" -o "$2"; }
compile "$here/../benchmark/ns_exec.c" ns
compile "$here/night_limit.c" limit
compile "$here/night_ring.c" bin/probe
if [ "$phase" = controls ]; then
    cp "$here/../../docs/reviews/ax3000t-night-20261213/lengths.csv" bin/
fi
sha256sum bin/* ns limit inside.sh night_lab.sh > identity
run() {
    cargo -V | grep -F huacnlee/cargo >> version
    name=$1; variant=$2; kb=$3
    printf '%s %s %s %s\n' "$name" "$variant" "$kb" "$(date -u +%FT%TZ)" >> runs
    sudo -n env RING_KB="$kb" RING_CASE="$phase" taskset -c 2,3 ./limit 45 ./ns /bin/sh night_lab.sh "$image" "$PWD" meter "$variant" > "$name.out" 2> "$name.err" || {
        rc=$?; echo "$name $rc" >> exits; cat "$name.err" >&2; exit "$rc";
    }
    echo "$name 0" >> exits
    grep -qx stopped "$name.out"
}
case "$phase" in
pilot)
    for kb in 16 2048; do for v in V M; do run "pilot$kb$v" "$v" "$kb"; done; done;;
measure)
    for pair in AA AB; do
        for block in 0 1 2 3 4 5; do
            j=0
            for v in V M M V; do
                if [ $((block%2)) -eq 1 ]; then if [ "$v" = V ]; then v=M; else v=V; fi; fi
                if [ "$pair" = AA ]; then v=V; fi
                run "$pair$block$j" "$v" 2048
                j=$((j+1))
            done
        done
    done;;
controls)
    for phase in dry mixed slow; do
        j=0
        for v in V M M V; do
            run "$phase$j$v" "$v" 2048
            j=$((j+1))
        done
    done;;
limits)
    for phase in boundary slots; do
        j=0
        for v in V V V M M V; do
            run "$phase$j$v" "$v" 2048
            j=$((j+1))
        done
    done;;
pressure|rescue|fragments)
    j=0
    for v in V V V M M V; do
        run "$phase$j$v" "$v" 2048
        j=$((j+1))
    done;;
*) exit 2;;
esac
sha256sum *.out *.err identity version runs exits > sums
