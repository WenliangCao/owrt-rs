#!/bin/bash
# Full procd boots of the public v0.4.1 userland: stock scripts against the
# native shell integration (PR 136) staged over the same root. Same kernel,
# disk layout and network as fstools-vm.sh (SquashFS + ext4 tail, WAN by
# QEMU DHCP, LAN bridge, two hwsim radios); firewall and nft modules are on.
#   shell-vm.sh build WORK SRC [NAME]   SRC = checkout of the integration
#                                branch; builds owrt-init, system-rs, procd and,
#                                if SRC has components/luci, LuCI and rpcd-rs
#                                there into WORK/NAME.sq (default native)
#   shell-vm.sh run WORK VER CASE   VER stock or a built NAME,
#                                CASE boot|upgrade|powercut|probe|hookenv|web|cross
# Results in WORK/sh/VER-CASE/{log,console.N,N.state,ops.N}.
set -eu
here=$(cd "$(dirname "$0")" && pwd); cmd=$1 W=$(realpath -m "$2"); shift 2

elf() { # SRC COMPONENT BIN
	local m=$1/components/$2/Cargo.toml
	(cd "$1" && . ~/.cargo/env && export RUSTUP_TOOLCHAIN=1.100.1 CC_aarch64_unknown_linux_musl=gcc \
		RUSTFLAGS="-Ctarget-feature=+crt-static -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro" &&
		cargo -V | grep -q huacnlee && sh tools/cargo.sh build -q --release --locked --bins --target aarch64-unknown-linux-musl --manifest-path "$m" >&2)
	echo "$1/components/$2/target/aarch64-unknown-linux-musl/release/$3"
}

build() {
	local src=$1 name=${2:-native} b=https://downloads.openwrt.org/releases/25.12.6/targets/armsr/armv8 f r v
	mkdir -p "$W/km"; cd "$W"
	curl -sfLo rel.bin https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin
	curl -sfLo kernel "$b/openwrt-25.12.6-armsr-armv8-generic-kernel.bin"
	sha256sum -c <<-X
	e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  rel.bin
	2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0  kernel
	X
	tar -xOf rel.bin sysupgrade-xiaomi_mi-router-ax3000t/root > root.sq
	sudo rm -rf pristine; sudo unsquashfs -q -no-progress -d pristine root.sq > /dev/null
	# Candidate programs, built from SRC with the release flags.
	local init sys procd; init=$(elf "$src" init owrt-init); sys=$(elf "$src" system system-rs); procd=$(elf "$src" procd procd-rs)
	ls "$init" "$sys" "$procd" > /dev/null
	git -C "$src" rev-parse HEAD > build.txt; sha256sum "$init" "$sys" "$procd" | sed "s#$src/##" >> build.txt
	rm -rf overlay; (cd "$src" && . ~/.cargo/env && export RUSTUP_TOOLCHAIN=1.100.1 && sh tools/cargo.sh run -q --locked --manifest-path components/init/Cargo.toml --example stage -- "$W/pristine" "$init" "$W/overlay") > stage.txt
	echo "stage: $(find overlay -type f | wc -l) files, $(wc -l < stage.txt) rc.d links checked" >> build.txt
	# Installed files are root's; owrt-init refuses descriptors anyone else owns.
	# Directories keep the image's own owner and mode (tar --no-overwrite-dir).
	sudo chown -R 0:0 overlay; sudo chmod -R go-w overlay
	# LuCI candidate (#83) when SRC has it: CGI + browser Wasm staged by its own
	# example, and the rpcd that carries its RPC methods (default features).
	local luci= rpcd= wasm
	if [ -d "$src/components/luci" ]; then
		luci=$(elf "$src" luci luci-rs); rpcd=$(elf "$src" rpcd rpcd-rs)
		(cd "$src" && . ~/.cargo/env && export RUSTUP_TOOLCHAIN=1.100.1 && sh tools/cargo.sh build -q --locked --release --target wasm32-unknown-unknown --manifest-path components/luci/browser/Cargo.toml >&2)
		wasm=$src/components/luci/browser/target/wasm32-unknown-unknown/release/owrt_luci_browser.wasm
		rm -rf bindings; ~/tools/wasm-bindgen-0.2.130/bin/wasm-bindgen --target web --no-typescript --out-dir bindings --out-name luci "$wasm"
		sudo rm -rf luci-overlay; (cd "$src" && . ~/.cargo/env && export RUSTUP_TOOLCHAIN=1.100.1 && sh tools/cargo.sh run -q --locked --manifest-path components/luci/Cargo.toml --example stage -- "$W/pristine" "$luci" "$W/bindings" "$W/luci-overlay")
		sudo chown -R 0:0 luci-overlay; sudo chmod -R go-w luci-overlay
		sha256sum "$luci" "$rpcd" "$wasm" | sed "s#$src/##" >> build.txt; sha256sum bindings/* >> build.txt
		echo "luci stage: $(sudo find luci-overlay -type f | wc -l) files" >> build.txt
	fi
	# Shared VM root: armsr modules for what v0.4.1 loads (minus radio hardware) plus hwsim.
	sudo rm -rf root; sudo cp -a pristine root; sudo mkdir -p root/km root/kx
	local m=$b/kmods/6.12.112-1-67e205f26d0458c4d12f1fd315216398
	for f in $(curl -sf "$m/" | grep -oE '>kmod-(crypto-[a-z0-9-]+|hwmon-core|cfg80211|mac80211|mac80211-hwsim|nf-[a-z0-9-]+|nfnetlink|nft-(core|fib|nat|offload)|ppp|pppoe|pppox|slhc|lib-crc-ccitt|lib-crc32c)-[0-9][^<]*' | tr -d '>' | sort -u); do
		curl -sfLo "km/$f" "$m/$f"; sudo cp "km/$f" root/km/; sudo chroot root /usr/bin/apk extract --allow-untrusted --destination /kx "/km/$f" > /dev/null 2>&1 || echo "skip $f"; done
	sudo rm -rf root/lib/modules/6.12.112 root/etc/modules.d root/etc/modules-boot.d; sudo mkdir -p root/lib/modules/6.12.112 root/etc/modules-boot.d root/etc/dropbear
	sudo find root/kx -name '*.ko' -exec cp {} root/lib/modules/6.12.112/ \;
	sudo cp -a root/kx/etc/modules.d root/etc/modules.d; sudo rm -rf root/km root/kx
	printf 'mac80211_hwsim radios=2\n' | sudo tee root/etc/modules.d/60-hwsim > /dev/null
	rm -f key key.pub; ssh-keygen -q -t ed25519 -N '' -f key; sudo cp key.pub root/etc/dropbear/authorized_keys; sudo chmod 600 root/etc/dropbear/authorized_keys
	sudo sed -i "/^config dhcp .*lan/a option force 1" root/etc/config/dhcp; sudo grep -qx 'option force 1' root/etc/config/dhcp
	for f in owrt-s4 ubihealthd mt7981b-datapath-tune; do sudo rm -f root/etc/rc.d/[SK]*$f; done
	sudo tee root/etc/config/network > /dev/null <<-X
	config interface loopback
	 option device lo
	 option proto static
	 option ipaddr 127.0.0.1
	 option netmask 255.0.0.0
	config globals globals
	 option ula_prefix auto
	config device
	 option name br-lan
	 option type bridge
	 list ports eth1
	config interface lan
	 option device br-lan
	 option proto static
	 option ipaddr 192.168.77.1
	 option netmask 255.255.255.0
	 option ip6assign 60
	config interface wan
	 option device eth0
	 option proto dhcp
	config interface wan6
	 option device eth0
	 option proto dhcpv6
	X
	for f in "0 2g 6 HE20" "1 5g 44 HE80"; do set -- $f; printf 'config wifi-device radio%s\n option type mac80211\n option path virtual/mac80211_hwsim/hwsim%s\n option band %s\n option channel %s\n option htmode %s\n option country DE\nconfig wifi-iface default_radio%s\n option device radio%s\n option network lan\n option mode ap\n option ssid simulated-%s\n option encryption sae-mixed\n option key simulated-key\n' $1 $1 $2 $3 $4 $1 $1 $2; done | sudo tee root/etc/config/wireless > /dev/null
	for v in stock $name; do
		r=$W/sq-$v; sudo rm -rf "$r"; sudo cp -a root "$r"
		if [ $v != stock ]; then
			sudo tar -C overlay -c . | sudo tar -C "$r" -x --no-overwrite-dir
			sudo find "$r" -xdev \( -perm -g+w -o -perm -o+w \) -type d ! -perm -1000 -printf 'writable dir %p\n' | head
			sudo install -m755 "$sys" "$r/usr/libexec/system-rs"
			for f in bin/ipcalc.sh lib/netifd/dhcp-get-server.sh sbin/ifstatus sbin/devstatus sbin/ifup; do sudo ln -sf /usr/libexec/system-rs "$r/$f"; done
			sudo install -m755 "$procd" "$r/sbin/procd"
			if [ -n "$luci" ]; then
				sudo tar -C luci-overlay -c . | sudo tar -C "$r" -x --no-overwrite-dir
				sudo install -m755 "$rpcd" "$r/sbin/rpcd"
			fi
		fi
		sudo mksquashfs "$r" "$W/$v.sq" -comp xz -b 256k -noappend -no-progress -quiet > /dev/null; sudo chown "$(id -u)" "$W/$v.sq"; sudo rm -rf "$r"
		echo "$v $(stat -c %s "$W/$v.sq") B" >> build.txt
	done
	cat build.txt
}

asm() { local s; s=$(( ($(stat -c %s "$W/$1.sq") + 65535) / 65536 * 65536 )); cp "$W/$1.sq" "$D/disk"; truncate -s $s "$D/disk"; cat "$D/tail" >> "$D/disk"; echo $s > "$D/off"; }
detach() { tail -c +$(( $(cat "$D/off") + 1 )) "$D/disk" > "$D/tail"; }
newtail() { rm -f "$D/tail"; mkfs.ext4 -q -L rootfs_data "$D/tail" 64M; }
v() { ssh -n -q -o ConnectTimeout=5 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i "$W/key" -p $P root@127.0.0.1 "$@"; }
vi() { ssh -q -o ConnectTimeout=5 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i "$W/key" -p $P root@127.0.0.1 "$@"; }
log() { echo "[$(date +%T)] $*" | tee -a "$D/log"; }
boot() {
	asm "$1"; log "power on with $1"
	qemu-system-aarch64 -M virt -cpu cortex-a53,cntfrq=13000000 -accel tcg,thread=multi -smp 2 -m 512 -display none -serial "file:$D/console.$((++NB))" -daemonize -pidfile "$D/pid" \
		-kernel "$W/kernel" -append "root=/dev/vda rootfstype=squashfs rootwait console=ttyAMA0" -drive "file=$D/disk,format=raw,if=none,id=d" -device virtio-blk-pci,drive=d \
		-netdev user,id=w -device virtio-net-pci,netdev=w -netdev "user,id=l,net=192.168.77.0/24,host=192.168.77.2,hostfwd=tcp:127.0.0.1:$P-192.168.77.1:22,hostfwd=tcp:127.0.0.1:$((P + 1000))-192.168.77.1:80" -device virtio-net-pci,netdev=l
	T0=$(date +%s)
}
up() { # new boot, WAN up and both radios up
	local i id
	for i in $(seq 1 100); do
		id=$(v 'cat /proc/sys/kernel/random/boot_id; [ "$(ifstatus wan | jsonfilter -e @.up)" = true ] && [ $(cat /sys/class/net/phy*-ap0/operstate 2>/dev/null | grep -c up) = 2 ]' 2>/dev/null) && [ "$id" != "$BID" ] && { BID=$id; log "up after $(( $(date +%s) - T0 )) s"; return 0; }
		sleep 3
	done
	log "NOT UP after $(( $(date +%s) - T0 )) s"
}
off() { v 'sync; poweroff' || :; for i in $(seq 1 30); do kill -0 "$(cat "$D/pid" 2>/dev/null)" 2>/dev/null || break; sleep 1; done; pcut; }
pcut() { kill -9 "$(cat "$D/pid" 2>/dev/null)" 2>/dev/null || :; sleep 1; detach; }
re() { T0=$(date +%s); log "command: $1"; v "($1) </dev/null >/dev/null 2>&1 &" || :; }

# Normalised so stock and native snapshots diff cleanly: no pids, times,
# counters, random ULA/DUID or lifetimes.
NORM='s/[0-9a-f]{2}(:[0-9a-f]{2}){7,}/DUID/g; s/fd[0-9a-f]{2}:[0-9a-f]{1,4}:[0-9a-f]{1,4}/ULA/g; s/"(pid|uptime|valid|preferred|time|expires|leasetime|lifetime|holdoff)": [0-9]+/"\1": N/g; s/\b(packets|bytes) [0-9]+/\1 N/g; s/handle [0-9]+/handle N/g; s/000[1-4][0-9a-f]{16,}/DUID/g; s/"[rt]x_[a-z_]+": [0-9]+/"stat": N/g; s/(uptime [a-z0-9]+ =>) [0-9]+/\1 N/; s/ \([0-9]+\):/ (PID):/'
st() {
	NS=$((NS + 1)); vi 'sh -s' 2>&1 <<-'X' | sed -E "$NORM" > "$D/$NS.state" || log "state $NS: no answer"
	echo "## mounts"; grep -E ' (/|/overlay|/rom) ' /proc/mounts | cut -d' ' -f1-3
	echo "## uci-defaults left"; ls /etc/uci-defaults
	echo "## config"; for f in /etc/config/*; do echo "$f $(uci -q export ${f##*/} | grep -vE "ula_prefix|duid|option key" | md5sum | cut -c1-8)"; done
	echo "## uci changes from first boot"; uci -q show network.globals; uci -q show system.@system[0]; uci -q show uhttpd.main.ubus_prefix; uci -q show rpcd; uci -q show dhcp.@dnsmasq[0]
	echo "## rc"; for s in /etc/init.d/*; do n=${s##*/}; $s enabled && e=on || e=off; echo "$n $e $(ubus call rc list "{\"name\":\"$n\"}" 2>/dev/null | jsonfilter -e "@['$n'].running")"; done
	echo "## service list"; for s in $(ubus call service list | grep -E '^	"' | cut -d'"' -f2); do echo "$s $(ubus call service list "{\"name\":\"$s\"}" | jsonfilter -e "@['$s'].instances.*.running" | tr '\n' ' ')"; done
	echo "## processes"; ps w | awk 'NR>1{ $1=$2=$3=$4=""; print }' | sed 's/^ *//' | grep -vE '^\[|^ps w|^awk|^sed|^sort|^sh -s|dropbear.*-p' | sort
	echo "## interfaces"; for i in lan wan wan6 loopback; do ifstatus $i | jsonfilter -e @.up -e @.pending -e @.proto -e @.l3_device -e '@["ipv4-address"][*].address' -e '@["ipv6-address"][*].address' -e '@["ipv6-prefix-assignment"][*].address' -e '@["dns-server"][*]' | tr '\n' ' ' | sed "s/^/$i /"; echo; done
	echo "## addresses"; ip -4 addr | grep -E 'inet |^[0-9]' | sed -E 's/^[0-9]+: //; s/valid_lft.*//'; ip -6 addr | grep -E 'inet6|^[0-9]' | sed -E 's/^[0-9]+: //'
	echo "## routes"; ip route; ip -6 route | grep -v '^fe80'
	echo "## firewall"; nft list ruleset 2>&1 | md5sum | cut -c1-8; nft list ruleset 2>&1 | grep -cE 'chain |jump |accept|drop|reject'
	echo "## dnsmasq"; cat /tmp/resolv.conf.d/resolv.conf.auto 2>/dev/null; ls /tmp/dnsmasq.d /var/etc 2>/dev/null | tr '\n' ' '; echo
	echo "## wifi"; cat /sys/class/net/phy*-ap0/operstate | tr '\n' ' '; echo
	echo "## log problems"; logread | sed -E 's/^.{24}//; s/\[[0-9]+\]//; s/[0-9]+\.[0-9]+\]/]/' | grep -iE 'err|fail|warn|not found|sh: |syntax|usage|cannot|can.t|invalid|denied|segfault|killed|crash' | grep -vE 'kern\.(info|debug)' | sort | uniq -c | sort -rn
	X
	log "state $NS: $(grep -cvE '^##' "$D/$NS.state") lines, $(sed -n '/^## log problems/,$p' "$D/$NS.state" | grep -vc '^##') log problem kinds"
}
ops() { # what the integrated programs are called for, with their output
	NO=$((NO + 1)); vi 'sh -s' 2>&1 <<-'X' | sed -E "$NORM" > "$D/ops.$NO" || log "ops $NO: no answer"
	set +e; r() { echo "\$ $*"; "$@" 2>&1; echo "rc=$?"; }
	r service; r service dnsmasq running; r service cron restart; r service odhcpd reload; r service nosuch start
	r /etc/init.d/network reload; sleep 8; r /etc/init.d/firewall restart; r /etc/init.d/uhttpd status; r /etc/init.d/dropbear running
	r ipcalc.sh 192.168.77.1 255.255.255.0 100 150; r ipcalc.sh 10.0.2.15/24; r ifstatus wan6; r devstatus br-lan
	. /lib/functions.sh; . /lib/functions/network.sh
	for i in wan wan6 lan; do for f in ipaddr ipaddrs subnet subnets ipaddr6 ipaddrs6 subnet6 subnets6 prefix6 prefixes6 gateway gateway6 dnsserver dnssearch device physdev protocol uptime; do v=; network_get_$f v $i 2>&1; echo "network_get_$f $i => $v"; done; network_is_up $i; echo "network_is_up $i => $?"; done
	network_find_wan w; echo "find_wan $w"; network_find_wan6 w; echo "find_wan6 $w"; network_flush_cache; echo flushed
	r /usr/lib/dnsmasq/dhcp-script.sh add 02:00:00:00:00:42 192.168.77.142 trialhost
	r /usr/sbin/odhcpd-update
	r ubus call network.interface.wan renew; sleep 6; r ifstatus wan
	r ifdown wan; sleep 4; ifstatus wan | jsonfilter -e @.up; r ifup wan; for i in $(seq 1 20); do [ "$(ifstatus wan | jsonfilter -e @.up)" = true ] && break; sleep 2; done; echo "wan up after ifup: $(ifstatus wan | jsonfilter -e @.up)"
	r ip link set eth1 down; sleep 3; r ip link set eth1 up; sleep 5; ifstatus lan | jsonfilter -e @.up
	r /sbin/led.sh set 0 2>&1; r wifi status | head -3
	r sysctl net.core.rps_sock_flow_entries; r cat /proc/sys/kernel/printk
	logread | sed -E 's/^.{24}//; s/\[[0-9]+\]//' | grep -E 'dhcp|udhcpc|netifd|hotplug|odhcpd|firewall|fw4|dnsmasq-dhcp|ntpd' | grep -vE 'kern' | tail -n 60
	X
	log "ops $NO: $(grep -c '^rc=0' "$D/ops.$NO") commands rc=0, $(grep -cE '^rc=[1-9]' "$D/ops.$NO") non-zero"
}
seed() { newtail; sudo mkdir -p "$D/mnt"; sudo mount -o loop "$D/tail" "$D/mnt"; sudo cp "$1" "$D/mnt/sysupgrade.tgz"; sync; sudo umount "$D/mnt"; }
web() { # LuCI from the LAN side, as a browser: login page (LuCI sends it with 403),
	# then the empty root password (302 + sysauth cookie) and a wrong one (403)
	local u=http://127.0.0.1:$((P + 1000))/cgi-bin/luci/ c
	c=$(curl -s -m 30 -o "$D/login.html" -w '%{http_code}' "$u") || :
	log "web: login page HTTP $c, $(grep -ciE 'luci_password|luci-static' "$D/login.html") marker lines"
	c=$(curl -s -m 30 -o /dev/null -D - --data 'luci_username=root&luci_password=' "$u" | grep -ciE '^(HTTP/1.1 302|set-cookie: sysauth)') || :
	log "web: empty password login: $c of 2 (302, sysauth cookie)"
	c=$(curl -s -m 30 -o /dev/null -w '%{http_code}' --data 'luci_username=root&luci_password=wrong' "$u") || :
	log "web: wrong password HTTP $c"
}
mark() { v 'uci set system.@system[0].hostname=trialhost; uci commit system; echo 1 > /root/keep; sync'; log "set hostname, /root/keep"; }

run() {
	local ver=$1 case=$2; D=$W/sh/$ver-$case; P=$((2400 + $(echo "$ver-$case" | cksum | cut -c1-4) % 500)); NB=0 NS=0 NO=0 BID=none
	rm -rf "$D"; mkdir -p "$D"; trap 'kill -9 $(cat '"$D"'/pid 2>/dev/null) 2>/dev/null || :' EXIT
	newtail; log "case $case on $ver"
	case $case in
	boot) # first boot, operations, warm reboot, cold boot
		boot $ver; up; sleep 20; st; ops; mark; re 'sync; reboot'; up; sleep 20; st; ops; off; boot $ver; up; sleep 20; st; off ;;
	upgrade) # sysupgrade keeping settings: fresh data volume holding only sysupgrade.tgz
		boot $ver; up; mark; v 'sysupgrade -b /tmp/b.tgz' && v 'cat /tmp/b.tgz' > "$D/b.tgz"; off
		newtail; sudo mkdir -p "$D/mnt"; sudo mount -o loop "$D/tail" "$D/mnt"; sudo cp "$D/b.tgz" "$D/mnt/sysupgrade.tgz"; sync; sudo umount "$D/mnt"
		boot $ver; up; sleep 20; st; ops; off ;;
	powercut) # power lost 25 s and 40 s after power-on of the first boots, then a clean boot
		boot $ver; sleep 25; log "power cut"; pcut; boot $ver; sleep 40; log "power cut"; pcut
		boot $ver; up; sleep 20; st; ops; re reboot; up; sleep 20; st; off ;;
	cross) # the field flash: stock with settings, to VER keeping them, back to stock keeping VER's
		boot stock; up; mark; sleep 20; st; v 'sysupgrade -b /tmp/b.tgz' && v 'cat /tmp/b.tgz' > "$D/b1.tgz"; off
		seed "$D/b1.tgz"; boot $ver; up; sleep 20; st; ops; web
		v 'sysupgrade -b /tmp/b.tgz' && v 'cat /tmp/b.tgz' > "$D/b2.tgz"; off
		seed "$D/b2.tgz"; boot stock; up; sleep 20; st; web; off ;;
	probe) # full firewall, jail arguments, triggers and jail errors for the diff
		boot $ver; up; sleep 20
		vi 'sh -s' <<-'X' 2>&1 | sed -E "$NORM" > "$D/probe"
		echo "## nft"; nft list ruleset
		echo "## jails"; for p in /proc/[0-9]*; do c=$(tr '\0' ' ' < $p/cmdline 2>/dev/null); case "$c" in */sbin/ujail*) echo "$c";; esac; done | sort
		for s in ucitrack firewall dnsmasq sysntpd odhcpd network; do echo "## service $s"; ubus call service list "{\"name\":\"$s\",\"verbose\":true}"; done
		echo "## jail log"; logread | grep -a -B3 -A3 'jail:' | sed -E 's/^.{24}//'
		X
		off ;;
	hookenv) # a caller's script= entry must reach an ordinary hook (C procd body)
		boot $ver; up; sleep 20
		vi 'sh -s' <<-'X' > "$D/hookenv" 2>&1
		mkdir -p /etc/hotplug.d/tftp
		echo 'echo "script=$script argc=$# foo=$FOO type=$HOTPLUG_TYPE" >> /tmp/hookenv' > /etc/hotplug.d/tftp/50-probe
		call() { rm -f /tmp/hookenv; ubus call hotplug.tftp call '{"env":["script=requested-job","FOO=bar"]}'; echo "ubus rc=$?"; sleep 3; echo "$1: $(cat /tmp/hookenv 2>&1)"; }
		sleep 3; call "procd call"
		if [ -e /usr/libexec/owrt-hotplug-dispatch-v1 ]; then rm /usr/libexec/owrt-hotplug-dispatch-v1; call "procd call, launcher removed"; fi
		rm -f /tmp/hookenv; script=requested-job FOO=bar /sbin/hotplug-call tftp; echo "hotplug-call: $(cat /tmp/hookenv 2>&1)"
		grep -n script /rom/sbin/hotplug-call 2>/dev/null | head -3
		X
		cat "$D/hookenv" | tee -a "$D/log"; off ;;
	web) # boot and keep running for an interactive browser session on port P+1000
		boot $ver; up; sleep 20; log "web on 127.0.0.1:$((P + 1000)), ssh on $P; stop with: kill \$(cat $D/pid)"; trap - EXIT ;;
	*) exit 2 ;;
	esac
	log done
}
case $cmd in build) build "$@" ;; run) run "$@" ;; *) exit 2 ;; esac
