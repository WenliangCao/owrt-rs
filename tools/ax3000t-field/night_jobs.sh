#!/bin/sh
# On Oracle only. Provide the lab from lab.md and the absolute shipped root.
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ]
[ "$#" -eq 2 ]
case "$2" in /*) ;; *) exit 2;; esac
here=$(dirname "$(realpath "$0")")
work=$(mktemp -d)
mkdir "$work/bin" "$work/root"
cp "$1/limit" "$1/ns" "$work/"
cp "$1/bin/rpcd-rs" "$work/bin/"
# The Python controller is PID 2. Its chroot child runs the lab checks.
sed 's/"\$\$" = 2/"$PPID" = 2/' "$here/night_inside.sh" >"$work/inside.sh"
cp "$here/night_jobs.py" "$work/"
sed '/^exec chroot /,$d' "$here/night_lab.sh" >"$work/run"
cat >>"$work/run" <<'SCRIPT'
[ "$scenario" = bus ] && [ "$$" = 2 ] || exit 125
exec python3 -IBu "$bundle/night_jobs.py" "$variant"
SCRIPT
cd "$work"
for v in V V V M M V; do
    cargo -V | grep -F huacnlee/cargo >&2
    sudo -n ./limit 30 ./ns /bin/sh run "$2" "$PWD" bus "$v"
done
