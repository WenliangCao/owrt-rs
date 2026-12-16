#!/bin/sh
# Compare stock and native fwtool on the router. Never flashes: the only
# sysupgrade call is the -T check. Usage: fwtool.sh DIR IMAGE (needs DIR/native)
set -u
D=$1 IMG=$2
O=/rom/usr/bin/fwtool N=$D/native
W=$D/w; rm -rf "$W"; mkdir -p "$W"
same=0 diff=0
sum() { sha256sum | cut -c1-16; }
# run NAME INPUT ARGS...: each implementation gets its own copy of INPUT as @F.
run() {
	name=$1 input=$2; shift 2
	for side in O N; do
		eval "bin=\$$side"; d=$W/$side; rm -rf "$d"; mkdir "$d"
		[ "$input" = - ] || cp "$input" "$d/f"
		printf '{"k":"v"}' > "$d/meta"
		(cd "$d" && "$bin" "$@" >out 2>err </dev/null); echo $? > "$d/rc"
		sed -i "s#$bin#BIN#g" "$d/err"
		eval "$side=\$bin"
	done
	if [ "$(cat $W/O/rc)" = "$(cat $W/N/rc)" ]; then rc=same; else rc="DIFF($(cat $W/O/rc)/$(cat $W/N/rc))"; fi
	files=same
	for f in f out sig got; do
		[ -e $W/O/$f ] || [ -e $W/N/$f ] || continue
		cmp -s $W/O/$f $W/N/$f || files="DIFF:$f"
	done
	err=same; cmp -s $W/O/err $W/N/err || err="DIFF"
	if [ "$rc$files" = samesame ]; then same=$((same+1)); else diff=$((diff+1)); fi
	echo "$name rc=$rc($(cat $W/O/rc)) files=$files stderr=$err"
	[ "$err" = same ] || { sed 's/^/    C: /' $W/O/err | head -3; sed 's/^/    R: /' $W/N/err | head -3; }
}
S=$D/small; head -c 200000 "$IMG" > $S; $O -I /rom/etc/board.json $S 2>/dev/null || { echo '{"a":1}' > $D/m; $O -I $D/m $S; }
cut=$D/cut; head -c 150000 "$IMG" > $cut
bad=$D/bad; cp $S $bad; printf '\377' | dd of=$bad bs=1 seek=$(($(wc -c < $bad)-20)) conv=notrunc 2>/dev/null
: > $D/empty; printf abc > $D/tiny
echo "== command matrix"
run meta-extract   $S      -i got f
run meta-quiet     $S      -q -i got f
run meta-stdout    $S      -i - f
run sig-missing    $S      -s sig f
run sig-quiet      $S      -q -s sig f
run strip-stream   $S      -q -T -s /dev/null f
run strip-meta     $S      -i /dev/null -T f
run truncate       $S      -t -i got f
run append-meta    $cut    -I meta f
run append-sig     $cut    -S meta f
run append-second  $S      -S meta f
run no-trailer     $cut    -i got f
run no-trailer-q   $cut    -q -i got f
run corrupt        $bad    -i got f
run empty-image    $D/empty -i got f
run tiny-image     $D/tiny -i got f
run missing-file   -       -i got nofile
run no-args        -
run bad-option     $S      -Z f
rm -rf $W/O $W/N
echo "== full image"
for b in $O $N; do
	$b -q -i $W/m "$IMG"; a=$?; $b -q -T -s /dev/null "$IMG" | sum > $W/s
	cat "$IMG" | $b -i /dev/null -T - 2>/dev/null | sum > $W/p
	echo "$b meta_rc=$a meta=$(sum < $W/m) strip=$(cat $W/s) pipe=$(cat $W/p)"
done
echo "== real caller: sysupgrade -T and validate_firmware_image"
caller() {
	for i in "$IMG" "$cut" "$bad"; do
		rm -f /tmp/sysupgrade.meta
		/usr/libexec/validate_firmware_image "$i" > $W/v 2>$W/ve; r=$?
		sysupgrade -T "$i" > $W/t 2>&1; t=$?
		sed -i 's/^.* upgrade: /upgrade: /' $W/t $W/ve # drop the timestamp
		echo "$1 $(basename $i) vfi=$r/$(sum < $W/v)/$(sum < $W/ve) sysupgrade=$t/$(sum < $W/t) meta=$(sum < /tmp/sysupgrade.meta)"
	done; rm -f /tmp/sysupgrade.meta
}
trap 'umount /usr/bin/fwtool 2>/dev/null' EXIT INT TERM HUP
caller C
mount --bind "$N" /usr/bin/fwtool && cmp -s /usr/bin/fwtool "$N" && caller R
umount /usr/bin/fwtool; cmp -s /usr/bin/fwtool $O && echo "restored stock"
echo "== cost: 5 alternating rounds on the full image"
for r in 1 2 3 4 5; do for b in $O $N; do
	/usr/bin/time -v $b -q -T -s /dev/null "$IMG" 2>$W/tm >/dev/null
	echo "$b $(awk -F': ' '/Elapsed/{e=$NF}/User time/{u=$2}/System time/{s=$2}/Maximum resident/{m=$2}END{print "elapsed="e,"user="u,"sys="s,"rss_kb="m}' $W/tm)"
done; done
echo "== summary same=$same diff=$diff"; rm -rf "$W" $S $cut $bad $D/empty $D/tiny $D/m
