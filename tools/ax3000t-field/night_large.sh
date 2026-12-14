#!/bin/sh
# Oracle only. Arguments: isolated lab bundle, shipped image root.
set -eu
here=$(dirname "$(realpath "$0")")
work=$(mktemp -d)
mkdir "$work/root"
cp -R "$1/bin" "$1/limit" "$1/ns" "$work/"
cp "$here/night_lab.sh" "$work/"
sed '/^    for event in bound renew renew renew drift fallback/,$d' "$here/night_inside.sh" > "$work/inside.sh"
cat >>"$work/inside.sh" <<'INNER'
    file=/tmp/resolv.conf.d/resolv.conf.auto
    for stage in first same tail reverse drift clear restore; do
        dns=$(awk -v s="$stage" 'BEGIN{if(s!="clear")for(i=1;i<=128;i++)print "192.0.2." (s=="reverse" || s=="drift" ? 129-i : s=="tail" && i==128 ? 129 : i)}')
        if [ "$stage" = drift ]; then echo altered >"$file"; fi
        action=renew
        if [ "$stage" = first ]; then action=bound; fi
        /lib/netifd/dhcp.script "$action"
        echo stage "$stage" "$(ls -i "$file" | awk '{print $1}')" "$(wc -c <"$file")"
        awk '/^nameserver /{print $2}' "$file" >/tmp/got
        printf '%s\n' $dns | awk 'NF' >/tmp/want
        wc -l </tmp/got
        cmp /tmp/got /tmp/want
    done
fi
INNER
cd "$work"
for v in V M; do
    echo variant "$v"
    sudo -n ./limit 35 ./ns /bin/sh night_lab.sh "$2" "$work" pair "$v"
done
