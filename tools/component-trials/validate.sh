#!/bin/sh
# Compare stock validate_data with the native one (main's uci ELF) on the
# router, using the calls its own init scripts make. Usage: validate.sh DIR
# (needs DIR/native and DIR/mntns). Bad configs live in a private mount namespace.
set -u
D=$1 O=/rom/sbin/validate_data N=$1/bin/validate_data
W=$D/w
if [ "${2:-}" != inner ]; then
	rm -rf "$W" "$D/bin"; mkdir -p "$W" "$D/bin"
	cp "$D/native" "$N"; ln "$N" "$D/bin/uci"
fi
verdict() { # NAME DIR: compares DIR/o* with DIR/n*
	v=same
	for f in rc out err; do cmp -s $2/o.$f $2/n.$f || v="$v,$f"; done
	[ $v = same ] || { v=DIFF${v#same}; }
	echo "$v $1 rc=$(cat $2/o.rc)/$(cat $2/n.rc)" >> $W/verdicts
	[ $v = same ] || for f in out err; do cmp -s $2/o.$f $2/n.$f || { head -c 300 $2/o.$f | sed "s/^/    C $f: /"; head -c 300 $2/n.$f | sed "s/^/    R $f: /"; } >> $W/verdicts; done
}
both() {
	c=$(mktemp -d $W/c.XXXXXX)
	$O "$@" > $c/o.out 2> $c/o.err; echo $? > $c/o.rc
	$N "$@" > $c/n.out 2> $c/n.err; echo $? > $c/n.rc
	verdict "$*" $c; rm -rf $c
}
report() {
	[ -s $W/verdicts ] || { echo "$1: NOTHING RAN"; exit 99; }
	echo "== $1: same=$(grep -c '^same' $W/verdicts) diff=$(grep -c '^DIFF' $W/verdicts) accepted=$(grep -c 'rc=0/0' $W/verdicts)"
	[ "$(grep -c 'rc=0/0' $W/verdicts)" -gt 0 ] || { echo "$1: nothing was accepted"; exit 99; }
	grep -vE '^same' $W/verdicts | cut -c1-260; : > $W/verdicts
}
sections() { # call every real validator against the visible /etc/config
	for s in cron dropbear log network sysntpd system; do
		sh -c '. /lib/functions.sh; . /lib/functions/procd.sh; . /etc/init.d/$0
		show() { :; }
		case $0 in
		cron) config_load system; config_foreach validate_cron_section system ;;
		dropbear) config_load dropbear; config_foreach validate_section_dropbear dropbear show ;;
		log) config_load system; config_foreach validate_log_daemon system show; config_foreach validate_log_section system show ;;
		sysntpd) validate_ntp_section ntp show ;;
		system) config_load system; config_foreach validate_system_section system show ;;
		network) for f in atm_bridge route route6 rule rule6 switch; do validate_${f}_section ""; done; validate_switch_vlan ""
			config_load network; for f in route route6 rule rule6; do config_foreach validate_${f}_section $f; done ;;
		esac' $s >/dev/null 2>&1
	done
}
if [ "${2:-}" = inner ]; then
	cp "$D/recorder" $W/recorder; mount --bind $W/recorder /sbin/validate_data
	sections; report "real configuration"
	for s in cron dropbear log sysntpd system; do /etc/init.d/$s reload >/dev/null 2>&1; done
	report "init script reload"
	cp -a /etc/config $W/config; mount --bind $W/config /etc/config
	uci -q batch <<'U'
set dropbear.@dropbear[0].Port='70000'
set dropbear.@dropbear[0].PasswordAuth='maybe'
set dropbear.@dropbear[0].BannerFile='/nope'
set dropbear.@dropbear[0].IdleTimeout='-5'
add_list dropbear.@dropbear[0].keyfile='/etc/passwd'
add_list dropbear.@dropbear[0].keyfile='/nope'
set dropbear.@dropbear[0].ForceCommand='echo "$(id)" '"'"'q'"'"' ; `id` \ end'
set system.@system[0].hostname='my router; reboot'
set system.@system[0].cronloglevel='high'
set system.@system[0].log_ip='not a host!'
set system.@system[0].log_port='0x50'
set system.@system[0].log_proto='sctp'
set system.@system[0].log_size='18446744073709551616'
add_list system.ntp.server='bad host'
add_list system.ntp.server='2001:db8::1'
set system.ntp.enabled='ON'
set network.r1='route'
set network.r1.target='10.0.0.0/33'
set network.r1.gateway='10.0.0.256'
set network.r1.table='main'
set network.r2='route'
set network.r2.target='10.0.0.0/8'
set network.r2.netmask='255.0.255.0'
set network.r2.table='70000'
set network.r3='route6'
set network.r3.target='2001:db8::/129'
set network.r3.gateway='::ffff:1.2.3.4'
set network.r4='rule'
set network.r4.tos='32'
set network.r4.action='blackhole'
set network.r4.invert='yes'
set network.r5='rule6'
set network.r5.src='::/0'
set network.r5.goto='65536'
commit
U
	sections; report "broken configuration"
	exit 0
fi
cat > $D/recorder <<R
#!/bin/sh
t=\$(mktemp -d $W/r.XXXXXX)
$O "\$@" > \$t/o.out 2> \$t/o.err; echo \$? > \$t/o.rc
$N "\$@" > \$t/n.out 2> \$t/n.err; echo \$? > \$t/n.rc
v=same; for f in rc out err; do cmp -s \$t/o.\$f \$t/n.\$f || v=DIFF,\$f; done
echo "\$v \$1 \$2 \$3 rc=\$(cat \$t/o.rc)/\$(cat \$t/n.rc)" >> $W/verdicts
[ \$v = same ] || for f in out err; do cmp -s \$t/o.\$f \$t/n.\$f || { diff=\$(head -c 400 \$t/o.\$f | tr '\n' '~'); echo "    C \$f: \$diff"; diff=\$(head -c 400 \$t/n.\$f | tr '\n' '~'); echo "    R \$f: \$diff"; } >> $W/verdicts; done
cat \$t/o.out; cat \$t/o.err >&2; r=\$(cat \$t/o.rc); rm -rf \$t; exit \$r
R
chmod 755 $D/recorder; : > $W/verdicts
for t in bool uinteger integer float ufloat port portrange 'range(1,10)' ip4addr ip6addr ipaddr cidr4 cidr6 cidr netmask4 netmask6 ipnet4 ipnet6 macaddr host hostname network string file directory device uciname 'or(port,"any")' 'list(port)' 'neg(ip4addr)' 'min(5)' 'max(5)' 'minlength(3)' 'maxlength(3)' 'regex("^a+$")' nonsense; do
	for x in '' 0 1 5 65535 65536 -1 0x10 010 1.5 on ON maybe any aaa 1-5 5-1 192.168.1.1 192.168.1.256 192.168.1.1/24 192.168.1.1/33 255.255.255.0 255.0.255.0 :: 2001:db8::1 2001:db8::/32 2001:db8::/129 fe80::1%eth0 00:11:22:33:44:55 0:1:2:3:4:5 router.lan -bad.lan 'a b' /etc/passwd /etc /dev/null '1 2 3' '1 x 3' "it's" '$(id)' 99999999999999999999; do both "$t" "$x"; done
done
report "type matrix"
"$D/mntns" sh "$0" "$D" inner
echo "== live switch"
state() { ubus call service list | ucode -e 'let s=json(require("fs").stdin.read("all")); let o={}; for(let n in ["cron","dropbear","log","sysntpd","system","network"]) { let x=s[n]; for(let i,v in x?.instances) delete v.pid; o[n]=x; } print(o);' | sha256sum | cut -c1-16; }
reloads() { for s in system log cron sysntpd dropbear; do /etc/init.d/$s reload >/dev/null 2>$W/e.$s || echo "$1 $s failed"; done; sleep 2; echo "$1 service-state=$(state) pids=$(pidof dropbear | wc -w),$(pidof crond | wc -w),$(pidof ntpd | wc -w)"; }
trap 'umount /sbin/validate_data 2>/dev/null' EXIT INT TERM HUP
reloads C
mount --bind $N /sbin/validate_data && cmp -s /sbin/validate_data $N && reloads R
umount /sbin/validate_data; cmp -s /sbin/validate_data $O && echo "restored stock"; reloads C
echo "== uci from the same ELF against the running one"
P=/sbin/uci Q=$D/bin/uci; us=0 ud=0
u() { for b in $P $Q; do rm -rf $W/uc $W/ud; cp -a /etc/config $W/uc; mkdir $W/ud; (eval "$(echo "$1" | sed "s#@#$b -c $W/uc -p $W/ud -P $W/ud#g")") > $W/u.$(echo $b | tr / _) 2>&1; echo "rc=$?" >> $W/u.$(echo $b | tr / _); cat $W/uc/* $W/ud/* 2>/dev/null | sha256sum >> $W/u.$(echo $b | tr / _); done
	sed -i "s#^$P#uci#" $W/u.$(echo $P | tr / _); sed -i "s#^$Q#uci#;s#: $Q#: uci#" $W/u.$(echo $Q | tr / _); sed -i "s#: $P#: uci#" $W/u.$(echo $P | tr / _)
	if cmp -s $W/u.$(echo $P | tr / _) $W/u.$(echo $Q | tr / _); then us=$((us+1)); else ud=$((ud+1)); echo "DIFF $1"; diff_=$(tail -n4 $W/u.$(echo $P | tr / _)); echo "    old: $diff_" | cut -c1-200; diff_=$(tail -n4 $W/u.$(echo $Q | tr / _)); echo "    new: $diff_" | cut -c1-200; fi; }
u '@ show'; u '@ -X show'; u '@ export'; u '@ -n export network'; u '@ show nope'; u '@ get network.lan.ipaddr'; u '@ -q get network.nope.x'; u '@ get "firewall.@zone[-1].name"'; u '@ -d, show firewall'
u '@ set network.lan.x="a b"; @ changes; @ commit network; @ get network.lan.x'; u '@ add_list system.ntp.server=x; @ del_list system.ntp.server=x; @ commit'; u '@ add firewall rule; @ set "firewall.@rule[-1].name=t"; @ changes; @ revert firewall; @ changes'
u '@ delete wireless.radio0; @ commit wireless; @ show wireless | wc -l'; u '@ rename network.lan=lan2; @ reorder network.wan=0; @ commit; @ show network'; u 'printf "set system.@system[0].hostname=z\ncommit system\n" | @ batch'; u '@ export system | sed s/OpenWrt/Z/ | @ import system; @ commit; @ show system'; u '@ bogus'; u '@'; u '@ set a.b.c.d=1'; u '@ set "network.l-n=interface"'
echo "uci same=$us diff=$ud"
echo "== cost: 100 real dropbear validations, alternating"
for r in 1 2 3 4 5; do for b in $O $N; do
	/usr/bin/time -v sh -c 'i=0; while [ $i -lt 100 ]; do '"$b"' dropbear dropbear main PasswordAuth:bool:1 enable:bool:1 "keyfile:list(file)" Port:port:22 IdleTimeout:uinteger:0 mdns:bool:1 >/dev/null; i=$((i+1)); done' 2>$W/tm
	echo "$b $(awk -F': ' '/Elapsed/{e=$NF}/User time/{u=$2}/System time/{s=$2}END{print "elapsed="e,"user="u,"sys="s}' $W/tm)"
done; done
for b in $O $N; do /usr/bin/time -v $b port 80 2>&1 | grep Maximum; done
rm -rf "$W" "$D/bin" "$D/recorder"
