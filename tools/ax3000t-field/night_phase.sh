#!/bin/sh
# Oracle-only reproduction. A separate lab copy and a fresh output directory per run.
set -eu
umask 077
[ "$#" -ge 5 ] && [ "$1" = --oracle ] || exit 2
shift
image=$(realpath "$1"); lab=$(realpath "$2"); out=$3; shift 3
here=$(dirname "$(realpath "$0")")
mkdir -m 700 "$out"
cd "$out"
mkdir root bin
cp "$lab"/bin/netifd-rs "$lab"/bin/ubusd-rs "$lab"/bin/events "$lab"/bin/odhcp6c-rs bin/
cp "$lab/ns" "$lab/limit" "$here/night_phase.py" .
# Keep the namespace, mounts, devices and proto stub identical to K3.
grep -q '^cp "\$bundle/inside.sh"' "$here/night_lab.sh"
sed '/^cp "\$bundle\/inside.sh"/,$d' "$here/night_lab.sh" > setup.sh
cat >>setup.sh <<'SCRIPT'
variant=$6
case "$variant" in
    R|D) umount "$root/sbin/netifd";;
    M) mount --bind "$bundle/bin/netifd-rs" "$root/sbin/netifd";;
esac
case "$5" in
    proto*)
        if [ "$5" = protostock ]; then touch "$root/etc/owrt-dhcp-stock"; fi
        cp "$image/lib/netifd/proto/dhcpv6.sh" "$root/tmp/proto/"
        case "$variant" in
            H|B) mount --bind "$bundle/bin/odhcp6c-rs" "$root/usr/sbin/odhcp6c";;
        esac
        ;;
esac
exec python3 -IB "$bundle/night_phase.py" "$root" "$variant" "$5"
SCRIPT
sha256sum ns limit bin/* setup.sh night_phase.py >hashes
n=0
for spec do
    variant=${spec%%-*}; profile=${spec#*-}
    case "$variant" in R|D) mode=V;; M|V|H|B|E) mode=$variant;; *) exit 2;; esac
    case "$profile" in ''|*[!a-z]*) exit 2;; esac
    n=$((n+1)); name=$(printf '%03d-%s' "$n" "$spec")
    version=$(cargo -V); case "$version" in *huacnlee/cargo*) ;; *) echo "$version"; exit 125;; esac
    printf '%s %s %s\n' "$name" "$(date -u +%FT%TZ)" "$version" >>journal
    rc=0
    set -- ./limit 45 ./ns /bin/sh setup.sh "$image" "$PWD" lease6 "$mode" "${profile#trace}" "$variant"
    if [ "${profile#trace}" != "$profile" ]; then
        : >"$name.trace"
        set -- strace -f -qq -ttt -e trace=execve -s 256 -o "$name.trace" "$@"
    fi
    sudo -n "$@" >"$name.data" 2>"$name.err" || rc=$?
    if [ -f "$name.trace" ]; then sha256sum "$name.trace" >>hashes; fi
    echo "$name $rc $(date -u +%FT%TZ)" | tee -a journal
    sha256sum "$name.data" "$name.err" >>hashes
    [ "$rc" -eq 0 ] || exit "$rc"
done
