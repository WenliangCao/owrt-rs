#!/bin/sh
# Oracle only. First argument is the isolated lab, second the clean image.
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ]
. "$HOME/.cargo/env"
cargo -V | grep -F huacnlee/cargo
here=$(dirname "$(realpath "$0")")
lab=$(realpath "$1")
image=$(realpath "$2")
shift 2
umask 077
work=$(mktemp -d)
mkdir "$work/root" "$work/bin"
cp "$lab/ns" "$work/"
for exe in events udhcpc-rs ubusd-rs; do cp "$lab/bin/$exe" "$work/bin/"; done
sed '/^    ip link add trial0/,$d' "$here/night_lab.sh" >"$work/lab.sh"
printf ":\nfi\n" >>"$work/lab.sh"
cat "$here/night_rebind_peers.sh" >>"$work/lab.sh"
sed '/^        INTERFACE=trial .* -i trial0/,$d' "$here/night_inside.sh" >"$work/inside.sh"
printf 'fi\nfi\n' >>"$work/inside.sh"
cat "$here/night_rebind_trial.sh" >>"$work/inside.sh"
cd "$work"
sh -n lab.sh
sh -n inside.sh
for variant in "$@"; do
    probe=0
    case "$variant" in
        V|H|E|B) early=0;;
        V-stop|H-stop|E-stop|B-stop) early=1;;
        V-pool|H-pool|E-pool|B-pool) early=1; probe=1;;
        V-old|H-old|E-old|B-old) early=1; probe=2;;
        *) exit 2;;
    esac
    echo variant "$variant" "$(date -u +%FT%TZ)"
    run=$(mktemp -d)
    sudo -n env EARLY_STOP="$early" PROBE="$probe" timeout -k 2 200 strace -ff -o "$run/exec" -e trace=execve ./ns /bin/sh lab.sh "$image" "$work" lease "${variant%%-*}"
    sudo -n awk '/execve\("\/lib\/netifd\/dhcp.script"/ && / = 0$/ {c++}
        /execve\("\/bin\/sh"/ && /"\/lib\/netifd\/dhcp.script"/ && / = 0$/ {s++}
        END {print "callbacks",c+0,s+0}' "$run"/exec.*
    echo complete "$variant" "$(date -u +%FT%TZ)"
done
