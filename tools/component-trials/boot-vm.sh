#!/bin/bash
# Full cold and warm boots of the public v0.4.1 userland with the module
# loader and the entropy programs replaced inside the read-only image, so the
# first load runs before the overlay is mounted, as on a router. procd is PID 1.
# Needs wifi-vm.sh's host tools plus mksquashfs.
#   boot-vm.sh build WORK BIN           BIN holds uci-rs and entropy-rs
#   boot-vm.sh run WORK NAME [BOOTS]    NAME: stock|native, optionally +cut or
#                                       +missing or +trial-good|+trial-bad|+trial-hang
# Results in WORK/boot/NAME/N. No seed bytes are stored.
set -eu
here=$(cd "$(dirname "$0")" && pwd); cmd=$1 W=$(realpath -m "$2"); shift 2
b=https://downloads.openwrt.org/releases/25.12.6/targets/armsr/armv8
build() {
	local bin=$(realpath "$1") r=$W/root m=lib/modules/6.12.112 x
	bash "$here/wifi-vm.sh" build "$W"; cd "$W"
	curl -sfLo armsr.tar.gz $b/openwrt-25.12.6-armsr-armv8-rootfs.tar.gz
	echo "8fcb00eb886d9add37e111a4ec43d47d57aa74742281c6a8f348a7a7ec37edb7  armsr.tar.gz" | sha256sum -c
	sudo tar -xzf armsr.tar.gz -C "$r" ./$m ./etc/modules.d ./etc/modules-boot.d
	sudo mkdir -p "$r/trial"; sudo install -m755 "$bin/uci-rs" "$r/trial/kmodloader"
	for x in urngd getrandom urandom_seed load-urandom-seed; do sudo install -m755 "$bin/entropy-rs" "$r/trial/$x"; done
	sudo ln -sf ../init.d/firewall "$r/etc/rc.d/S19firewall"
	echo "modules $(ls "$r/$m" | grep -c ko$), lists $(ls "$r/etc/modules.d" | wc -l)+$(ls "$r/etc/modules-boot.d" | wc -l)"
}
image() { # name -> $W/boot/$1/disk
	local n=$1 d=$W/boot/$1 r; r=$d/root; sudo rm -rf "$d"; mkdir -p "$d"; sudo cp -a "$W/root" "$r"
	case $n in native*)
		sudo cp "$r/trial/kmodloader" "$r/sbin/kmodloader"; sudo cp "$r/trial/urngd" "$r/sbin/urngd"; sudo cp "$r/trial/urandom_seed" "$r/sbin/urandom_seed"; sudo cp "$r/trial/getrandom" "$r/usr/bin/getrandom"
		sudo mkdir -p "$r/usr/libexec/owrt-entropy/native"; sudo cp "$r/trial/load-urandom-seed" "$r/usr/libexec/owrt-entropy/native/"
		sudo cp "$here/../../packaging/entropy/81_urandom_seed" "$r/lib/preinit/81_urandom_seed" 2>/dev/null || sudo cp "$W/81_urandom_seed" "$r/lib/preinit/81_urandom_seed" ;; esac
	case $n in *+cut) # One cut-off module file stops the whole scan.
		head -c 3000 "$r/lib/modules/6.12.112/slhc.ko" | sudo tee "$r/lib/modules/6.12.112/cut.ko" > /dev/null ;;
	*+missing) # A listed module that does not exist and a lost dependency.
		sudo rm "$r/lib/modules/6.12.112/slhc.ko"
		for x in modules.d modules-boot.d; do echo absent_module | sudo tee "$r/etc/$x/05-faults" > /dev/null; done ;; esac
	case $n in *+trial-*) sudo install -m755 "$here/boot-trial.sh" "$r/trial/boot-trial.sh"
		case $n in *-bad) printf '#!/bin/sh\nexit 1\n' ;; *-hang) printf '#!/bin/sh\nwhile :; do sleep 60; done\n' ;; *) false ;; esac > "$d/fake" && sudo install -m755 "$d/fake" "$r/trial/kmodloader" || : ;; esac
	sudo mksquashfs "$r" "$d/disk" -comp xz -b 256k -noappend -no-progress -quiet > /dev/null; sudo chown "$(id -u)" "$d/disk"; sudo rm -rf "$r"
	local s=$(( ($(stat -c %s "$d/disk") + 65535) / 65536 * 65536 ))
	truncate -s $s "$d/disk"; rm -f "$d/data"; mkfs.ext4 -q -L rootfs_data "$d/data" 64M; cat "$d/data" >> "$d/disk"; rm "$d/data"
}
run() {
	local n=$1 boots=${2:-2} d=$W/boot/$1 port i k; image "$n"; port=$((2300 + $(echo "$n" | cksum | cut -c1-3) % 500))
	v() { ssh -n -q -o ConnectTimeout=5 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i "$W/key" -p $port root@127.0.0.1 "$@"; }
	trap 'kill $(cat '"$d"'/pid) 2>/dev/null || :' EXIT
	qemu-system-aarch64 -M virt -cpu cortex-a53,cntfrq=13000000 -accel tcg,thread=multi -smp 2 -m 512 -display none -serial "file:$d/console" -daemonize -pidfile "$d/pid" \
		-kernel "$W/kernel" -append "root=/dev/vda rootfstype=squashfs rootwait console=ttyAMA0" -drive "file=$d/disk,format=raw,if=none,id=d" -device virtio-blk-pci,drive=d \
		-netdev user,id=w -device virtio-net-pci,netdev=w -netdev "user,id=l,net=192.168.77.0/24,host=192.168.77.2,hostfwd=tcp:127.0.0.1:$port-192.168.77.1:22" -device virtio-net-pci,netdev=l
	for k in $(seq 1 "$boots"); do
		for i in $(seq 1 70); do sleep 5; v "[ -e /tmp/seen ] && exit 1; pidof dropbear >/dev/null && [ \$(cat /sys/class/net/phy*-ap0/operstate 2>/dev/null | grep -c up) = 2 ]" && break; done
		sleep 25; mkdir -p "$d/$k"; v 'touch /tmp/seen; sh -s' 2>/dev/null || :
		ssh -q -o ConnectTimeout=5 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i "$W/key" -p $port root@127.0.0.1 'sh -s' < "$here/boot-state.sh" > "$d/$k/state" || echo "$n boot $k: no answer"
		# As on a router, the trial starts from a system that already booted once:
		# an overlay not yet marked ready is wiped, and the deleted link with it.
		case $n.$k in *+trial-*.1) v 'cp /trial/boot-trial.sh /etc/init.d/trial; ln -s ../init.d/trial /etc/rc.d/S00trial; readlink /overlay/.fs_state' ;; esac
		[ "$k" = "$boots" ] || { v 'sync; reboot'; sleep 10; }
	done
	v 'sync; poweroff'; sleep 8
}
case $cmd in build) build "$@" ;; run) run "$@" ;; *) exit 2 ;; esac
