#!/bin/sh
# Compare stock and native ujail without touching a service: every running
# jail's own arguments are reused with a probe in place of the daemon.
# Usage: ujail.sh DIR (needs DIR/ujail-rs)
set -u
D=$1 O=/rom/sbin/ujail N=$1/ujail-rs W=$1/w
rm -rf $W; mkdir -p $W; same=0 diff=0
cat > $W/probe <<'P'
b=/bin/busybox
$b grep -E '^(Uid|Gid|Groups|NSpid|Cap|NoNewPrivs|Seccomp)' /proc/self/status | $b sed 's/^NSpid:.*\t1$/NSpid: init/;s/^NSpid:.*/NSpid: other/'
for n in cgroup ipc mnt net pid user uts; do case " HOSTNS " in *" $($b readlink /proc/self/ns/$n) "*) echo "ns $n shared" ;; *) echo "ns $n private" ;; esac; done
[ $$ = 1 ] && p=init || p=other; echo "pid $p cwd $($b pwd) umask $(umask) host $($b hostname)"; $b env | $b grep -v '^_=' | $b sort; ulimit -a
$b cut -d' ' -f4- /proc/self/mountinfo | $b sed 's/master:[0-9]*//;s/shared:[0-9]*//' | $b sort
$b find / -xdev 2>/dev/null | $b grep -v '^/proc\|^/sys' | $b sort | $b head -400
for p in / /etc /tmp /var/run /dev /bin /lib; do $b touch $p/.probe 2>/dev/null && { echo "writable $p"; $b rm -f $p/.probe; }; done
$b ls -ln /dev /etc 2>/dev/null | $b awk '{print $1,$3,$4,$NF}'
$b ls /proc/self/fd | $b wc -l
P
P=$(sed "s/HOSTNS/$(for n in cgroup ipc mnt net pid user uts; do readlink /proc/self/ns/$n; done | tr "\n" " ")/" $W/probe)
# The C one narrates "exec-ing" and "exited with" on stdout.
norm() { sed -e "/^jail: /d;s#$O#BIN#g;s#$N#BIN#g;s#w/[ON]#w/X#g" $1; }
check() { # NAME: compares $W/O.* and $W/N.*
	a=$(cat $W/O.rc) b=$(cat $W/N.rc); norm $W/O.out > $W/1; norm $W/N.out > $W/2
	if [ "$a" = "$b" ] && cmp -s $W/1 $W/2; then same=$((same+1)); echo "same $1 rc=$a lines=$(wc -l < $W/1)"
	else diff=$((diff+1)); echo "DIFF $1 rc=$a/$b lines=$(wc -l < $W/1)/$(wc -l < $W/2)"
		grep -vxFf $W/2 $W/1 | head -12 | cut -c1-170 | sed 's/^/    C: /'; grep -vxFf $W/1 $W/2 | head -12 | cut -c1-170 | sed 's/^/    R: /'; fi
	cmp -s $W/O.err $W/N.err || { head -n3 $W/O.err | cut -c1-170 | sed 's/^/    C err: /'; head -n3 $W/N.err | cut -c1-170 | sed 's/^/    R err: /'; }
}
run() { # NAME ARGS...
	name=$1; shift
	for s in O N; do eval "bin=\$$s"; "$bin" "$@" > $W/$s.out 2> $W/$s.err </dev/null; echo $? > $W/$s.rc; done
	check "$name"
}
echo "== real service arguments"
jails=$(for p in $(pidof ujail); do echo $p; done | sort -n)
[ -n "$jails" ] || { echo "no running jail"; exit 99; }
for p in $jails; do
	tr '\0' '\n' < /proc/$p/cmdline | sed '1d;/^--$/,$d' > $W/args
	set --; while IFS= read -r a; do set -- "$@" "$a"; done < $W/args
	svc=$(sed -n '/^-n$/{n;p;}' $W/args)
	run "$svc" "$@" -- /bin/busybox sh -c "$P"
	run "$svc exit status" "$@" -- /bin/busybox sh -c 'exit 7'
	run "$svc killed" "$@" -- /bin/busybox sh -c 'kill -9 $$; /bin/busybox sleep 1; exit 3'
	echo "$svc" >> $W/names; cp $W/args $W/args.$svc
done
echo "== options"
run namespaces -n t -h jailhost -p -s -o -- /bin/busybox sh -c "$P"
run readwrite -n t -r /etc/passwd -w $W:/data -p -- /bin/busybox sh -c 'b=/bin/busybox; $b cat /data/args | $b wc -l; echo x > /etc/passwd; echo rc=$?; echo ok > /data/out; $b cat /data/out'
run missing-optional -n t -r /no/such -p -- /bin/busybox ls /no
run environment -n t -p -e HOME -- /bin/busybox env
run missing-program -n t -p -- /no/such/program
run unknown-user -n t -U nosuchuser -p -- /bin/busybox id
run bad-capabilities -n t -C /no/such.json -p -- /bin/busybox id
run no-policy -- /bin/busybox id
run bad-option -Z
echo "== supervision"
for s in O N; do
	eval "bin=\$$s"
	$bin -t 5 -n t -p -- /bin/busybox sh -c 'trap "echo term; exit 5" TERM; while :; do /bin/busybox sleep 1; done' > $W/$s.out 2>$W/$s.err </dev/null & p=$!; sleep 1; kill $p; wait $p; echo $? > $W/$s.rc
done; check "TERM reaches the payload"
for s in O N; do
	eval "bin=\$$s"; t=$(cut -d. -f1 /proc/uptime)
	$bin -t 2 -n t -p -- /bin/busybox sh -c 'trap "" TERM; while :; do /bin/busybox sleep 1; done' > $W/$s.out 2>$W/$s.err </dev/null & p=$!; sleep 1; kill $p; wait $p; echo $? > $W/$s.rc
	t=$(($(cut -d. -f1 /proc/uptime)-t)); [ $t -ge 2 ] && [ $t -le 5 ] && echo "killed after the limit" >> $W/$s.out || echo "took $t s" >> $W/$s.out
done; check "KILL after -t"
for s in O N; do
	eval "bin=\$$s"
	$bin -n t -p -- /bin/busybox sleep 4321 > $W/$s.out 2>$W/$s.err </dev/null & p=$!; sleep 1; kill -9 $p; wait $p 2>/dev/null; echo $? > $W/$s.rc; sleep 1
	echo "payload survivors: $(ps w | grep -c '[s]leep 4321')" >> $W/$s.out; for q in $(ps w | awk '/[s]leep 4321/{print $1}'); do kill -9 $q; done
done; check "supervisor killed with KILL"
echo "== cost: 50 launches of a trivial payload per round"
for n in $(cat $W/names); do for r in 1 2 3; do for s in O N; do
	eval "bin=\$$s"; set --; while IFS= read -r a; do set -- "$@" "$a"; done < $W/args.$n
	/usr/bin/time -v sh -c 'i=0; while [ $i -lt 50 ]; do "$@" >/dev/null 2>&1 || echo "launch failed"; i=$((i+1)); done' x $bin "$@" -- /bin/busybox true 2>$W/tm
	echo "$n $s $(awk -F': ' '/Elapsed/{e=$NF}/User time/{u=$2}/System time/{s=$2}END{print "elapsed="e,"user="u,"sys="s}' $W/tm)"
done; done; done
for s in O N; do eval "bin=\$$s"; $bin -n t -p -- /bin/busybox sleep 3 & p=$!; sleep 1; echo "supervisor $s $(grep -E 'VmRSS|RssAnon|Threads' /proc/$p/status | tr -s '\t\n ' ' ') fds=$(ls /proc/$p/fd | wc -l)"; wait $p; done
echo "== summary same=$same diff=$diff"; rm -rf $W
