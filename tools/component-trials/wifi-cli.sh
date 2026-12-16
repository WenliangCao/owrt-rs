#!/bin/sh
# /sbin/wifi without touching the radios: status, isup, usage and hardware
# detection, stock against native, each in a private mount namespace with a
# throw-away copy of /etc. Outputs may hold keys; only results are printed.
#   wifi-cli.sh DIR      (DIR holds netifd-native and mntns)
D=$1
sed '1s|.*|#!/sbin/netifd --wifi|' /rom/sbin/wifi > $D/wifi.native; chmod 755 $D/wifi.native
cat > $D/one.sh <<'X'
D=$1 k=$2 name=$3 prep=$4; shift 4
rm -rf $D/etc.$k; cp -a /etc $D/etc.$k; mount --bind $D/etc.$k /etc
[ $k = C ] || { mount --bind $D/netifd-native /sbin/netifd; mount --bind $D/wifi.native /sbin/wifi; }
eval "$prep"
/sbin/wifi "$@" > $D/out.$k 2> $D/err.$k; echo $? > $D/rc.$k
(cd /etc; find . -type f | sort | xargs sha256sum; find . | sort | xargs ls -ld | awk '{print $1,$3,$4,$NF}') > $D/tree.$k
X
t=0 bad=0
run() {
	t=$((t+1)); for k in C N; do $D/mntns sh $D/one.sh $D $k "$@"; done
	r="rc=$(cat $D/rc.C)/$(cat $D/rc.N)"; [ "$(cat $D/rc.C)" != 127 ] || { echo "$1 BROKEN"; exit 1; }
	for f in rc out err tree; do cmp -s $D/$f.C $D/$f.N || r="$r $f-differs"; done
	case $r in *differs*) bad=$((bad+1)); cmp -s $D/tree.C $D/tree.N || grep -vxFf $D/tree.C $D/tree.N | cut -c1-120 | sed 's/^/    N: /'; cmp -s $D/err.C $D/err.N || { head -n3 $D/err.C | sed 's/^/    C: /'; head -n3 $D/err.N | sed 's/^/    N: /'; } ;; esac
	echo "$1: $r out=$(wc -c < $D/out.C)/$(wc -c < $D/out.N) wireless=$(wc -c < $D/etc.C/config/wireless 2>/dev/null)/$(wc -c < $D/etc.N/config/wireless 2>/dev/null)"
}
run status : status
run status-radio0 : status radio0
run status-unknown : status nosuch
run isup : isup
run isup-radio1 : isup radio1
run usage : help
run detect : detect
run config-unchanged : config
run config-no-file 'rm /etc/config/wireless' config
run config-empty ': > /etc/config/wireless' config
run config-one-radio 'uci delete wireless.radio1; uci delete wireless.default_radio1; uci commit wireless' config
run config-no-board 'rm /etc/config/wireless; rm /etc/board.json' config
run config-empty-board "rm /etc/config/wireless; echo '{}' > /etc/board.json" config
run config-moved-path "uci set wireless.radio0.path=platform/none; uci commit wireless" config
run config-renamed 'rm /etc/config/wireless; jsonfilter -i /etc/board.json -e @.wlan > /dev/null; sed -i "s/\"phy2\"/\"wl0\"/;s/\"phy0\"/\"wl0\"/" /etc/board.json' config
echo "$t cases, $bad differ"
for n in "status" "config"; do for k in C N C N; do cat > $D/loop.sh <<X
[ $k = C ] || { mount --bind $D/netifd-native /sbin/netifd; mount --bind $D/wifi.native /sbin/wifi; }
cp -a /etc $D/etc.L; mount --bind $D/etc.L /etc; i=0; while [ \$i -lt 20 ]; do /sbin/wifi $n >/dev/null 2>&1; i=\$((i+1)); done
X
/usr/bin/time -f "$n x20 $k %es user %U sys %S" $D/mntns sh $D/loop.sh; rm -rf $D/etc.L; done; done
rm -rf $D/etc.C $D/etc.N $D/out.* $D/tree.* $D/loop.sh $D/one.sh
