#!/bin/sh
# Linux aarch64 only. Use a new private directory with lab.md prerequisites.
set -eu
umask 077
. "$HOME/.cargo/env"
base=${BASE:-$HOME/night-6254}
image=${IMAGE:-$HOME/owrt-cdiff/shipped}
[ "$(uname -sm)" = 'Linux aarch64' ]
[ -f "$image/etc/rc.common" ]
mkdir root bin raw
cp "$base/lab/ns" "$base/lab/limit" .
for name in netifd procd rpcd ubusd uci; do cp "$base/bin/$name-rs" bin/; done
cp "$base/bin/reload_config_rs" "$image/etc/rc.common" s4V s4M night_config_s4.sh night_config_overlay.sh bin/
cp "$image/etc/init.d/boot" "$image/etc/uci-defaults/07-owrt-s4" night_config_defaults.sh bin/
cp night_config_inside.sh inside.sh
if [ "$#" -eq 0 ]; then
    set -- direct.V direct.M direct.H rpc.V rpc.M gap.V gap.M apply.V apply.M \
        full.V full.R full.M missing.V missing.R missing.M busy.V busy.R busy.M \
        partial.V partial.M lock.V lock.M lock.H s4.V s4.M s4.H overlay.V overlay.M overlay.H \
        defaults.V defaults.M defaults.H
fi
for test in "$@"; do
    variant=${test#*.}; task=${test%%.*}
    case "$variant" in V|M|H|R) ;; *) exit 2;; esac
    case "$task" in direct|rpc|apply|missing|busy|full|partial|s4|gap|overlay|defaults|lock) ;; *) exit 2;; esac
    echo "$test" >&2
    {
        echo start "$test"
        cargo -V | grep -F huacnlee/cargo
        v=$variant; [ "$v" != R ] || v=V
        sudo -n env RPC_ONLY="$variant" TASK="$task" ./limit 45 ./ns /bin/sh night_lab.sh "$image" "$PWD" reload "$v"
        echo "done $test"
    } >"raw/$test" 2>"raw/$test.err"
done
