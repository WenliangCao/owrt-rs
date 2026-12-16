# Runs on the booted system; prints everything the boot produced.
echo "## kmsg"; dmesg | grep -E 'kmodloader|modprobe|urngd|urandom-seed|crng|mount_root|procd: - |trial:' | cut -c1-200
echo "## load-order"; sed -n '1!G;h;$p' /proc/modules | cut -d' ' -f1,3,4
echo "## programs"; for f in /sbin/kmodloader /sbin/urngd /sbin/urandom_seed /usr/bin/getrandom /lib/preinit/81_urandom_seed; do sha256sum $f | cut -c1-8,65-; done
for p in $(pidof urngd); do echo "urngd running $(sha256sum /proc/$p/exe | cut -c1-8) $(grep VmRSS /proc/$p/status | tr -s '\t ' ' ') ticks $(cut -d' ' -f14,15 /proc/$p/stat)"; done
echo "## services"; ubus call service list | jsonfilter -e '@' | ucode -e 'let s=json(require("fs").stdin.read("all")); for (let k in sort(keys(s))) for (let i in s[k].instances ?? {}) print(k," ",i," ",s[k].instances[i].running," ",s[k].instances[i].exit_code ?? "-","\n");' 2>&1
echo "## network"; for i in lan wan; do echo "$i $(ifstatus $i | jsonfilter -e @.up)"; done; echo "ap $(cat /sys/class/net/phy*-ap0/operstate | tr '\n' ' ')"; echo "nft lines $(nft list ruleset | grep -vc 'counter packets')"; echo "dns $(nslookup localhost 127.0.0.1 2>/dev/null | grep -c Address)"
echo "## storage"; grep -E ' (/|/overlay|/rom) ' /proc/mounts | cut -d' ' -f1-3; ls -l /etc/urandom.seed | cut -c1-40; echo "seed id $(sha256sum < /etc/urandom.seed | sha256sum | cut -c1-8)"; ls /etc/*.tmp /etc/.owrt-urandom* 2>/dev/null
echo "## log"; logread | grep -iE 'err|fail|warn|crash|Seed saved' | grep -vE 'kernel: \[ *[0-9.]+\] (ACPI|acpi)' | sed -E 's/^.{25}//' | cut -c1-200 | sort | uniq -c
