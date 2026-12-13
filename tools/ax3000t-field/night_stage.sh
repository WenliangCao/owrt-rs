#!/bin/sh
# Run only after private recovery checks and out-of-band approval.
set -eu
[ "$1" = --approved ] || exit 2
case "$2" in ''|*[!a-zA-Z0-9]*) exit 2;; esac
case "$3" in 5|90) ;; *) exit 2;; esac
d=/tmp/axnight-$2
umask 077
mkdir "$d"
trap 'rmdir "$d" 2>/dev/null || :' EXIT
setsid /bin/sh -c '
    trap "" HUP
    read -r t rest </proc/uptime
    end=$((${t%.*}+$2))
    echo "$end" >"$1/deadline"
    while read -r t rest </proc/uptime && [ "${t%.*}" -lt "$end" ]; do
        [ -d "$1" ] && [ ! -f "$1/done" ] || break
        sleep 1
    done
    if [ -d "$1" ] && ! grep -q " $1/" /proc/mounts; then rm -rf "$1"; fi
' sh "$d" "$3" </dev/null >/dev/null 2>&1 &
sleep 1
[ -s "$d/deadline" ]
cat "$d/deadline"
