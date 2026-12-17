#!/bin/bash
# Full procd boots of the public v0.4.1 userland with stock or native fstools
# (mount_root, factoryreset, jffs2reset, jffs2mark) inside the read-only image,
# so the overlay is mounted by the program under test in preinit, as on a
# router. The writable layer is an ext4 tail after the SquashFS (OpenWrt's
# rootdisk backend); the router uses UBIFS, see the devlog for what that leaves.
#   fstools-vm.sh build WORK ELF [VER]  ELF = fstools-rs as image VER (native);
#                                       needs wifi-vm.sh's tools
#   fstools-vm.sh run WORK VER CASE     VER stock or a built VER, CASE see below
# Results in WORK/fs/VER-CASE/{log,console,N.state}.
set -eu
here=$(cd "$(dirname "$0")" && pwd); cmd=$1 W=$(realpath -m "$2"); shift 2

build() {
	local v r n=${2:-native}
	[ -e "$W/stock.sq" ] || bash "$here/wifi-vm.sh" build "$W"
	sudo install -m755 "$1" "$W/fstools-$n"
	for v in stock $n; do
		r=$W/sq-$v; sudo rm -rf "$r"; sudo cp -a "$W/root" "$r"
		[ $v = stock ] || { sudo install -m755 "$W/fstools-$v" "$r/sbin/mount_root"; sudo ln -f "$r/sbin/mount_root" "$r/sbin/factoryreset"; }
		sudo mksquashfs "$r" "$W/$v.sq" -comp xz -b 256k -noappend -no-progress -quiet > /dev/null; sudo chown "$(id -u)" "$W/$v.sq"; sudo rm -rf "$r"
		echo "$v $(stat -c %s "$W/$v.sq") B; $(sha256sum "$W/$v.sq" | cut -c1-12)"
	done
}

# One disk = SquashFS of VER padded to 64 KiB + the tail file, which carries
# the writable layer between images.
asm() { local s; s=$(( ($(stat -c %s "$W/$1.sq") + 65535) / 65536 * 65536 )); cp "$W/$1.sq" "$D/disk"; truncate -s $s "$D/disk"; cat "$D/tail" >> "$D/disk"; echo $s > "$D/off"; }
detach() { tail -c +$(( $(cat "$D/off") + 1 )) "$D/disk" > "$D/tail"; }
newtail() { rm -f "$D/tail"; mkfs.ext4 -q -L rootfs_data "$D/tail" 64M; }
tailmnt() { sudo mkdir -p "$D/mnt"; sudo mount -o loop "$D/tail" "$D/mnt"; }
tailumnt() { sync; sudo umount "$D/mnt"; }

v() { ssh -n -q -o ConnectTimeout=5 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i "$W/key" -p $P root@127.0.0.1 "$@"; }
vi() { ssh -q -o ConnectTimeout=5 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i "$W/key" -p $P root@127.0.0.1 "$@"; }
log() { echo "[$(date +%T)] $*" | tee -a "$D/log"; }
boot() { # VER: power on
	asm "$1"; log "power on with $1 image"
	qemu-system-aarch64 -M virt -cpu cortex-a53,cntfrq=13000000 -accel tcg,thread=multi -smp 2 -m 512 -display none -serial "file:$D/console.$((++NB))" -daemonize -pidfile "$D/pid" \
		-kernel "$W/kernel" -append "root=/dev/vda rootfstype=squashfs rootwait console=ttyAMA0" -drive "file=$D/disk,format=raw,if=none,id=d" -device virtio-blk-pci,drive=d \
		-netdev user,id=w -device virtio-net-pci,netdev=w -netdev "user,id=l,net=192.168.77.0/24,host=192.168.77.2,hostfwd=tcp:127.0.0.1:$P-192.168.77.1:22" -device virtio-net-pci,netdev=l
	T0=$(date +%s)
}
up() { # wait for a new boot whose network is up; prints seconds since T0
	local i id
	for i in $(seq 1 90); do
		id=$(v 'cat /proc/sys/kernel/random/boot_id; [ $(cat /sys/class/net/phy*-ap0/operstate 2>/dev/null | grep -c up) = 2 ]' 2>/dev/null) && [ "$id" != "$BID" ] && { BID=$id; log "up after $(( $(date +%s) - T0 )) s"; return 0; }
		sleep 3
	done
	log "NOT UP after $(( $(date +%s) - T0 )) s"; return 0
}
off() { v 'sync; poweroff' || :; for i in $(seq 1 30); do kill -0 "$(cat "$D/pid" 2>/dev/null)" 2>/dev/null || break; sleep 1; done; pcut; }
pcut() { kill -9 "$(cat "$D/pid" 2>/dev/null)" 2>/dev/null || :; sleep 1; detach; }
re() { T0=$(date +%s); log "command: $1"; v "($1) </dev/null >/dev/null 2>&1 &" || :; }
st() { # snapshot the booted system
	vi 'sh -s' > "$D/$((++NS)).state" 2>&1 <<-'X' || log "state $NS: no answer"
	echo "## root"; grep -E ' (/|/overlay|/rom) ' /proc/mounts | cut -d' ' -f1-4; echo "fs_state $(readlink /overlay/.fs_state)"
	echo "## overlay top"; ls -a /overlay | tr '\n' ' '; echo
	echo "## data"; echo "hostname $(uci -q get system.@system[0].hostname)"; for f in /root/keep /root/.hid/f /.hidtop/f /etc/config/trialmark /sysupgrade.tgz; do [ -e $f ] && echo "$f present" || echo "$f absent"; done
	echo "## network"; for i in lan wan; do echo "$i $(ifstatus $i | jsonfilter -e @.up)"; done; echo "ap $(cat /sys/class/net/phy*-ap0/operstate | tr '\n' ' ')"
	echo "## boot"; dmesg | grep -E 'procd: - (early|init) -|mount_root|overlay|jffs2|fstools|factory|EXT4-fs \(loop' | cut -c1-160
	echo "## log"; logread | grep -iE 'mount_root|jffs2|fstools|factory|overlay|preinit|err|fail' | sed -E 's/^.{25}//' | cut -c1-160 | sort | uniq -c
	X
	log "state $NS: $(grep -E '^(fs_state|hostname|/root/keep|/root/.hid/f|/.hidtop/f|/sysupgrade.tgz)' "$D/$NS.state" | tr '\n' ';') root=$(awk '$2=="/"{print $1}' "$D/$NS.state" | tail -1)"
}
mark() { v 'uci set system.@system[0].hostname=trialhost; uci commit system; echo 1 > /root/keep; mkdir -p /root/.hid /.hidtop; echo 1 > /root/.hid/f; echo 1 > /.hidtop/f; touch /etc/config/trialmark; sync'; log "wrote hostname, /root/keep, two hidden files"; }

run() {
	local ver=$1 case=$2; D=$W/fs/$ver-$case; P=$((2400 + $(echo "$ver-$case" | cksum | cut -c1-4) % 500)); NB=0 NS=0 BID=none
	sudo umount "$D/mnt" 2>/dev/null || :; rm -rf "$D"; mkdir -p "$D"; trap 'kill -9 $(cat '"$D"'/pid 2>/dev/null) 2>/dev/null || :' EXIT
	newtail; log "case $case on $ver"
	case $case in
	normal) # first boot, settings, two warm reboots, one cold boot
		boot $ver; up; st; mark; re 'sync; reboot'; up; st; re 'reboot'; up; st; off; boot $ver; up; st; off ;;
	button) # reset button: factoryreset -y && reboot
		boot $ver; up; mark; re 'sync; reboot'; up; st; re 'factoryreset -y && reboot'; up; st; re reboot; up; st; off ;;
	luci) # LuCI "Perform reset": /sbin/firstboot -r -y
		boot $ver; up; mark; re 'sync; reboot'; up; st; re '/sbin/firstboot -r -y'; up; st; re reboot; up; st; off ;;
	upgrade) # sysupgrade keeping settings: fresh data volume holding only sysupgrade.tgz
		boot $ver; up; mark; v 'sysupgrade -b /tmp/b.tgz' && v 'cat /tmp/b.tgz' > "$D/b.tgz"; off
		newtail; tailmnt; sudo cp "$D/b.tgz" "$D/mnt/sysupgrade.tgz"; tailumnt; log "fresh data volume with sysupgrade.tgz ($(stat -c %s "$D/b.tgz") B)"
		boot $ver; up; st; re reboot; up; st; off ;;
	corrupt) # data volume damaged after settings were saved
		boot $ver; up; mark; off
		dd if=/dev/zero of="$D/tail" bs=1024 seek=1 count=4 conv=notrunc status=none; log "zeroed the ext4 superblock"
		boot $ver; up; st; v 'echo 2 > /root/ramtest; sync'; re reboot; up; st; off
		log "after: $(file -b "$D/tail" | cut -c1-60)"; dumpe2fs -h "$D/tail" 2>&1 | grep -E 'volume name|state' | tee -a "$D/log" || : ;;
	powercut) # reset confirmed, power lost before the reboot; then power lost early in the next boot
		boot $ver; up; mark; re 'sync; reboot'; up; re 'factoryreset -y'; sleep 3; log "power cut"; pcut
		boot $ver; up; st; mark; re 'sync; reboot'; up; re 'factoryreset -y && reboot'; sleep 4; log "power cut 4 s after the reset reboot"; pcut
		boot $ver; up; st; re reboot; up; st; off ;;
	probe) # what the done step and the reset say on this boot
		boot $ver; up
		v 'for k in backing_file offset; do echo "$k=$(cat /sys/class/block/loop0/loop/$k)"; done; grep -E " (/|/rom|/overlay|/dev) " /proc/self/mountinfo' 2>&1 | tee -a "$D/log"
		v 'mount_root done; echo "done rc=$?"; readlink /overlay/.fs_state; factoryreset -y; echo "reset rc=$?"; ls -a /overlay' 2>&1 | tee -a "$D/log"; off ;;
	mixed) # VER's reset pending, then the stock image boots the same data volume
		boot $ver; up; mark; re 'sync; reboot'; up; re 'factoryreset -y'; sleep 3; off
		boot stock; up; st; re reboot; up; st; off; boot $ver; up; st; off ;;
	*) exit 2 ;;
	esac
	log "done"
}
case $cmd in build) build "$@" ;; run) run "$@" ;; *) exit 2 ;; esac
