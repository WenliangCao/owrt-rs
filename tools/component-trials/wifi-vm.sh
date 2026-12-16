#!/bin/bash
# A disposable router for wifi-live.sh: the public v0.4.1 userland on the
# matching OpenWrt kernel under QEMU, with two mac80211_hwsim radios. procd,
# ubus, ujail, netifd and hostapd are the real ones; radio hardware, clients
# and speed are not. Needs an aarch64 Linux host, sudo, qemu-system-aarch64,
# unsquashfs and mkfs.ext4.
#   wifi-vm.sh build WORK
#   wifi-vm.sh run WORK NAME NETIFD_BASE NETIFD_NATIVE [ORDER]   -> WORK/res/NAME
# RESTARTS=1 is passed on to wifi-live.sh.
set -eu
here=$(cd "$(dirname "$0")" && pwd); cmd=$1 W=$(realpath -m "$2")
v() { ssh -n -q -o ConnectTimeout=5 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i "$W/key" -p 2277 root@127.0.0.1 "$@"; }
build() {
	mkdir -p "$W/km"; cd "$W"
	local b=https://downloads.openwrt.org/releases/25.12.6/targets/armsr/armv8 k=openwrt-25.12.6-armsr-armv8-generic-kernel.bin
	curl -sfLo rel.bin https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin
	curl -sfLo kernel "$b/$k"
	sha256sum -c <<-X
	e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  rel.bin
	2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0  kernel
	X
	tar -xOf rel.bin sysupgrade-xiaomi_mi-router-ax3000t/root > root.sq
	sudo rm -rf root; sudo unsquashfs -q -no-progress -d root root.sq > /dev/null
	local m=$b/kmods/6.12.112-1-67e205f26d0458c4d12f1fd315216398 f; sudo mkdir -p root/km root/kx
	for f in $(curl -sf "$m/" | grep -oE '>kmod-(crypto-(hash|aead|ccm|cmac|gcm|gf128|ghash|hmac|manager|null|rng|seqiv|sha256|sha512|sha3|ctr)|hwmon-core|cfg80211|mac80211|mac80211-hwsim)-[0-9][^<]*' | tr -d '>'); do
		curl -sfLo "km/$f" "$m/$f"; sudo cp "km/$f" root/km/; sudo chroot root /usr/bin/apk extract --allow-untrusted --destination /kx "/km/$f" > /dev/null; done
	sudo rm -rf root/lib/modules/6.12.112 root/etc/modules.d root/etc/modules-boot.d; sudo mkdir -p root/lib/modules/6.12.112 root/etc/modules.d root/etc/modules-boot.d root/rom/sbin root/etc/dropbear
	sudo find root/kx -name '*.ko' -exec cp {} root/lib/modules/6.12.112/ \;; sudo rm -rf root/km root/kx
	printf 'cfg80211\nmac80211\nmac80211_hwsim radios=2\n' | sudo tee root/etc/modules.d/60-hwsim > /dev/null
	sudo cp root/sbin/netifd root/sbin/wifi root/rom/sbin/
	rm -f key key.pub; ssh-keygen -q -t ed25519 -N '' -f key; sudo cp key.pub root/etc/dropbear/authorized_keys; sudo chown root:root root/etc/dropbear/authorized_keys; sudo chmod 600 root/etc/dropbear/authorized_keys
	# QEMU answers DHCP on every user network; dnsmasq would refuse to start.
	sudo sed -i "/^config dhcp .*lan/a option force 1" root/etc/config/dhcp; sudo grep -qx 'option force 1' root/etc/config/dhcp
	for f in firewall owrt-s4 ubihealthd; do sudo rm -f root/etc/rc.d/S*$f; done
	sudo tee root/etc/config/network > /dev/null <<-X
	config interface loopback
	 option device lo
	 option proto static
	 option ipaddr 127.0.0.1
	 option netmask 255.0.0.0
	config device
	 option name br-lan
	 option type bridge
	 list ports eth1
	config interface lan
	 option device br-lan
	 option proto static
	 option ipaddr 192.168.77.1
	 option netmask 255.255.255.0
	config interface wan
	 option device eth0
	 option proto dhcp
	X
	for f in "0 2g 6 HE20" "1 5g 44 HE80"; do set -- $f; cat <<-X
	config wifi-device radio$1
	 option type mac80211
	 option path virtual/mac80211_hwsim/hwsim$1
	 option band $2
	 option channel $3
	 option htmode $4
	 option country DE
	 option cell_density 0
	config wifi-iface default_radio$1
	 option device radio$1
	 option network lan
	 option mode ap
	 option ssid simulated-$2
	 option encryption sae-mixed
	 option key simulated-key
	 option ieee80211k 1
	 option bss_transition 1
	X
	done | sudo tee root/etc/config/wireless > /dev/null
	rm -f clean.img; sudo mkfs.ext4 -q -d root clean.img 400M; sudo chown "$(id -u)" clean.img
}
stop() { [ ! -e "$W/pid" ] || kill "$(cat "$W/pid")" 2>/dev/null || true; rm -f "$W/pid"; }
run() {
	local out=$W/res/$1 i; mkdir -p "$out" "$W/stage"; rm -f "$W"/stage/*; cp "$2" "$W/stage/netifd-base"; cp "$3" "$W/stage/netifd-native"; cp "$here/wifi-live.sh" "$W/stage/"
	stop; cp "$W/clean.img" "$W/run.img"; trap stop EXIT
	qemu-system-aarch64 -M virt -cpu cortex-a53 -accel tcg,thread=multi -smp 2 -m 512 -display none -serial "file:$W/console.log" -daemonize -pidfile "$W/pid" \
		-kernel "$W/kernel" -append "root=/dev/vda rw rootwait console=ttyAMA0" -drive "file=$W/run.img,format=raw,if=none,id=d" -device virtio-blk-pci,drive=d \
		-netdev user,id=w -device virtio-net-pci,netdev=w -netdev user,id=l,net=192.168.77.0/24,host=192.168.77.2,hostfwd=tcp:127.0.0.1:2277-192.168.77.1:22 -device virtio-net-pci,netdev=l
	for i in $(seq 1 40); do sleep 5; v '[ "$(cat /sys/class/net/phy*-ap0/operstate 2>/dev/null | grep -c up)" = 2 ]' && break; [ "$i" != 40 ] || { echo "no access points after boot"; exit 1; }; done; sleep 10
	v mkdir -p /tmp/trial; tar -c -C "$W/stage" . | ssh -q -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i "$W/key" -p 2277 root@127.0.0.1 'tar -x -C /tmp/trial'
	v "cd /tmp/trial; chmod 755 netifd-*; RESTARTS=${RESTARTS:-} setsid sh wifi-live.sh /tmp/trial '${4:-S N B}' >live.log 2>&1 </dev/null &"
	for i in $(seq 1 130); do sleep 10; v "[ -e /tmp/trial/done ] || grep -qE 'restored|rebooting' /tmp/trial/guard.log" && break; done; sleep 25
	v 'cd /tmp/trial; tar -c guard.log live.log $(ls | grep -E "snap|failed")' | tar -x -C "$out"; v logread > "$out/logread"
	cat "$out/guard.log"; grep -vE '^    ' "$out/live.log" | sed '/^== log/,$d' | cut -c1-220
}
case $cmd in build) build ;; run) shift 2; run "$@" ;; *) exit 2 ;; esac
