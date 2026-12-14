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
cp "$lab"/bin/ubusd-rs "$lab"/bin/events "$lab"/bin/odhcp6c-rs bin/
cp "$lab/ns" "$lab/limit" "$here/night_phase.py" .
# Keep the namespace, mounts, devices and proto stub identical to K3.
grep -q '^cp "\$bundle/inside.sh"' "$here/night_lab.sh"
sed '/^cp "\$bundle\/inside.sh"/,$d' "$here/night_lab.sh" > setup.sh
cat >>setup.sh <<'SCRIPT'
exec python3 -IB "$bundle/night_phase.py" "$root" "$variant" "$5"
SCRIPT
sha256sum ns limit bin/* setup.sh night_phase.py >hashes
n=0
for spec do
    variant=${spec%%-*}; profile=${spec#*-}
    case "$variant" in V|H|B|E) ;; *) exit 2;; esac
    case "$profile" in ''|*[!a-z]*) exit 2;; esac
    n=$((n+1)); name=$(printf '%03d-%s' "$n" "$spec")
    version=$(cargo -V); case "$version" in *huacnlee/cargo*) ;; *) echo "$version"; exit 125;; esac
    printf '%s %s %s\n' "$name" "$(date -u +%FT%TZ)" "$version" >>journal
    rc=0
    sudo -n ./limit 45 ./ns /bin/sh setup.sh "$image" "$PWD" lease6 "$variant" "$profile" >"$name.data" 2>"$name.err" || rc=$?
    echo "$name $rc $(date -u +%FT%TZ)" | tee -a journal
    sha256sum "$name.data" "$name.err" >>hashes
    [ "$rc" -eq 0 ] || exit "$rc"
done
