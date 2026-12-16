#!/bin/sh
# Compare stock and native uclient-fetch on the router with real DNS, TLS and
# callers. Usage: uclient.sh DIR (needs DIR/native). Swaps by bind mount only.
set -u
D=$1 O=/rom/bin/uclient-fetch N=$1/native
W=$D/w; rm -rf "$W"; mkdir -p "$W"
same=0 diff=0
R=https://downloads.openwrt.org/releases/25.12.6
sum() { sha256sum | cut -c1-16; }
clean() { sed -e "s#$O#BIN#g;s#$N#BIN#g" -e 's/[0-9:]*:[0-9][0-9]:[0-9][0-9] ETA//' "$1"; }
# run NAME ARGS...: PRE, when set, seeds the file called "out".
run() {
	name=$1; shift
	for side in O N; do
		eval "bin=\$$side"; d=$W/$side; rm -rf "$d"; mkdir "$d"
		[ -z "${PRE:-}" ] || printf "$PRE" > "$d/out"
		# BusyBox here has no timeout applet, so bound each run by hand.
		(cd "$d" && exec "$bin" "$@" >stdout 2>"$W/err.$side" </dev/null) & pid=$!
		(i=0; while [ $i -lt 40 ] && kill -0 $pid; do sleep 1; i=$((i+1)); done; kill $pid) >/dev/null 2>&1 & guard=$!
		wait $pid; echo $? > "$W/rc.$side"; kill $guard 2>/dev/null
		case "$(cat "$W/rc.$side")" in 126|127) echo "$name: did not execute"; exit 99 ;; esac
		clean "$W/err.$side" > "$W/e.$side"
	done
	a=$(cat $W/rc.O) b=$(cat $W/rc.N)
	fo=$(cd $W/O && ls; cd $W/O && cat * | sum); fn=$(cd $W/N && ls; cd $W/N && cat * | sum)
	v=same; [ "$a" = "$b" ] && [ "$fo" = "$fn" ] || v=DIFF
	e=same; cmp -s $W/e.O $W/e.N || e=DIFF
	if [ $v = same ]; then same=$((same+1)); else diff=$((diff+1)); fi
	echo "$name $v rc=$a/$b bytes=$(cat $W/O/* | wc -c)/$(cat $W/N/* | wc -c) stderr=$e"
	[ "$v$e" = samesame ] || { tail -n3 $W/e.O | tr '\r' '\n' | tail -n3 | cut -c1-150 | sed 's/^/    C: /'; tail -n3 $W/e.N | tr '\r' '\n' | tail -n3 | cut -c1-150 | sed 's/^/    R: /'; }
}
echo "== requests"
run https-stdout     -qO- $R/targets/mediatek/filogic/sha256sums
run https-named      $R/targets/mediatek/filogic/sha256sums
run https-v4         -4 -qO- $R/targets/mediatek/filogic/version.buildinfo
run https-v6         -6 -qO- $R/targets/mediatek/filogic/version.buildinfo
run dir-option       -q -P . $R/targets/mediatek/filogic/version.buildinfo
run spider           -s $R/targets/mediatek/filogic/sha256sums
run spider-404       -s $R/nope
run https-404        -O out $R/nope
run https-404-quiet  -qO- $R/nope
run redirect-https   -qO- http://github.com/robots.txt
run head             --method=HEAD -O out $R/targets/mediatek/filogic/sha256sums
run two-urls         -q $R/targets/mediatek/filogic/version.buildinfo $R/targets/mediatek/filogic/feeds.buildinfo
run user-agent       -qO- -U trial/1 https://postman-echo.com/headers?x=1
PRE='r3' run resume  -c -O out $R/targets/mediatek/filogic/version.buildinfo
unset PRE
echo "== failures"
run dns-missing      -T 5 -O out https://no-such-host.invalid/
run refused          -T 5 -O out http://127.0.0.1:9/
run timeout          -T 3 -O out http://192.0.2.1/
run expired          -O out https://expired.badssl.com/
run wrong-host       -O out https://wrong.host.badssl.com/
run self-signed      -O out https://self-signed.badssl.com/
run untrusted-root   -O out https://untrusted-root.badssl.com/
run router-selfsign  -O out https://127.0.0.1/
run insecure-flag    --no-check-certificate -qO out https://self-signed.badssl.com/
run tls12-only       -qO out https://tls-v1-2.badssl.com:1012/
run tls10-only       -O out https://tls-v1-0.badssl.com:1010/
run bad-scheme       -O out ftp://downloads.openwrt.org/
run bad-option       --nope http://127.0.0.1/
run no-args
[ "${ONLY:-}" != requests ] || { echo "== summary same=$same diff=$diff"; rm -rf "$W"; exit; }
echo "== real callers"
trap 'umount /bin/uclient-fetch 2>/dev/null' EXIT INT TERM HUP
callers() {
	rm -rf $W/cache; mkdir $W/cache
	s=$(cut -d' ' -f1 /proc/uptime)
	apk --cache-dir $W/cache update > $W/u 2>&1; a=$?
	echo "$1 apk-update rc=$a errors=$(grep -ciE 'error|warn' $W/u) $(tail -n1 $W/u) sec=$(awk -v s=$s '{printf "%.1f",$1-s}' /proc/uptime)"
	mkdir -p $W/pkg; apk --cache-dir $W/cache fetch -o $W/pkg tcpdump-mini > $W/u 2>&1; a=$?
	echo "$1 apk-fetch rc=$a $(cat $W/pkg/* | sum)"; rm -rf $W/pkg $W/cache
	rm -f /tmp/sysupgrade.img
	sysupgrade -T $R/targets/mediatek/filogic/sha256sums > $W/u 2>&1; a=$?
	echo "$1 sysupgrade-url rc=$a got=$(sum < /tmp/sysupgrade.img)"; rm -f /tmp/sysupgrade.img /tmp/sysupgrade.meta
	(cd $W && wget -qO- $R/targets/mediatek/filogic/version.buildinfo); echo "$1 wget-name rc=$?"
}
callers C
mount --bind "$N" /bin/uclient-fetch && cmp -s /usr/bin/wget "$N" && callers R
umount /bin/uclient-fetch; cmp -s /bin/uclient-fetch $O && echo "restored stock"
echo "== cost: alternating rounds"
BIG=${BIG:-https://speed.cloudflare.com/__down?bytes=30000000}
for url in "$BIG" ${LAN:-} $R/targets/mediatek/filogic/version.buildinfo; do for r in 1 2 3 4 5; do for b in $O $N; do
	/usr/bin/time -v $b -qO /dev/null "$url" 2>$W/tm
	echo "$(basename $b) $(echo $url | cut -c1-34) $(awk -F': ' '/Elapsed/{e=$NF}/User time/{u=$2}/System time/{s=$2}/Maximum resident/{m=$2}/Exit status/{x=$2}END{print "elapsed="e,"user="u,"sys="s,"rss_kb="m,"rc="x}' $W/tm)"
done; done; done
echo "== summary same=$same diff=$diff"; rm -rf "$W"
