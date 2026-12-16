# Read-only comparison of lsmod, modinfo, getrandom and the urngd health check on
# the router. Put uci-rs, entropy-rs and this file in /tmp/r5; it removes them.
# Nothing is loaded, unloaded or restarted.
D=/tmp/r5; cd $D; ln -s uci-rs kmodloader; for a in lsmod modinfo modprobe; do ln -s uci-rs $a; done; for a in getrandom urngd; do ln -s entropy-rs $a; done
lsmod > b1; cut -d' ' -f1 /proc/modules > names0
/sbin/lsmod > o.ls; ./lsmod > n.ls; cmp o.ls n.ls && echo "lsmod same ($(wc -l < o.ls) lines)"
t=0 d=0; for f in /lib/modules/*/*.ko; do m=${f##*/}; m=${m%.ko}; /sbin/modinfo $m > o 2>oe; a=$?; ./modinfo $m > n 2>ne; b=$?; t=$((t+1)); [ $a = $b ] && cmp -s o n && cmp -s oe ne || { d=$((d+1)); echo "DIFF $m $a/$b"; }; done; echo "modinfo $t files, $d differ, last rc $a/$b, $(wc -l < o) lines"
for m in nosuch "" crc-ccitt crc_ccitt ipv6; do /sbin/modinfo $m > o 2>oe; a=$?; ./modinfo $m > n 2>ne; b=$?; cmp -s o n && cmp -s oe ne && echo "modinfo '$m' same rc $a/$b" || echo "modinfo '$m' DIFF rc $a/$b"; done
use() { mkdir -p /sys/fs/cgroup/r5; l=$1; shift; s=$(sed -n 's/^usage_usec //p' /sys/fs/cgroup/r5/cpu.stat); sh -c 'echo $$ > /sys/fs/cgroup/r5/cgroup.procs; n=$1; shift; i=0; while [ $i -lt $n ]; do "$@" >/dev/null 2>&1; i=$((i+1)); done' x $N "$@"; echo "$l cpu_us/run $(( ($(sed -n 's/^usage_usec //p' /sys/fs/cgroup/r5/cpu.stat)-s)/N ))"; }
for r in 1 2 3; do N=20; use "lsmod C" /sbin/lsmod; use "lsmod R" ./lsmod; N=5; use "modinfo C" /sbin/modinfo mt7915e; use "modinfo R" ./modinfo mt7915e; N=50; use "getrandom512 C" /usr/bin/getrandom 512; use "getrandom512 R" ./getrandom 512; done
for n in 1 24 512 65536; do echo "getrandom $n: $(/usr/bin/getrandom $n | wc -c) $(./getrandom $n | wc -c)"; done
# The collector's health tests on the real 13 MHz clock; the kernel gets no credit.
for r in 1 2 3 4 5; do ./urngd -S > u 2>&1 & p=$!; sleep 3; echo "native urngd: $(tr '\n' '|' < u) ticks $(cut -d' ' -f14,15 /proc/$p/stat) $(grep VmRSS /proc/$p/status | tr -s '\t ' ' ')"; kill $p; wait $p 2>/dev/null; done
p=$(pidof urngd); echo "stock urngd ticks $(cut -d' ' -f14,15 /proc/$p/stat) $(grep VmRSS /proc/$p/status | tr -s '\t ' ' ') exe $(sha256sum /proc/$p/exe | cut -c1-8)"
cut -d' ' -f1 /proc/modules | cmp - names0 && echo "module list unchanged"
rmdir /sys/fs/cgroup/r5; cd /; rm -rf $D; ls -d $D 2>&1
