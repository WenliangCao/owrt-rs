#!/bin/bash
# Trial image for the LuCI field test: the v0.4.1 release image plus exactly
# the candidate files the shell-vm.sh "native" root carries (#136 owrt-init
# stage, system-rs, procd-rs; #83 LuCI stage and rpcd-rs). Same kernel,
# CONTROL and metadata; the root is repacked with the pinned SDK's squashfs
# tools and the image's own options. Builds only; never touches a device.
#   luci-image.sh WORK SRC   WORK is a finished "shell-vm.sh build WORK SRC"
#                            (rel.bin, pristine/, overlay/, luci-overlay/,
#                            build.txt, native.sq) holding the 25.12.6 Filogic
#                            SDK tarball; SRC is the checkout that built it.
set -euo pipefail; umask 022
W=$(realpath "$1") S=$(realpath "$2") B=sysupgrade-xiaomi_mi-router-ax3000t
sdk=openwrt-sdk-25.12.6-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64
cd "$W"
sha256sum -c --quiet <<-X
e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  rel.bin
1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e  $sdk.tar.zst
X
[ "$(git -C "$S" rev-parse HEAD)" = "$(head -n 1 build.txt)" ] || { echo "SRC is not the build.txt commit"; exit 1; }
if [ ! -x sdk/staging_dir/host/bin/mksquashfs4 ]; then
	rm -rf sdk; mkdir sdk
	tar --zstd -xf $sdk.tar.zst -C sdk --strip-components 1 --wildcards \
		"$sdk/staging_dir/host/bin/*" "$sdk/staging_dir/host/lib/*" "$sdk/scripts/sysupgrade-tar.sh" "$sdk/scripts/functions.sh"
	# The SDK is x86_64; this host is aarch64 without binfmt. Run its loader
	# under qemu-user and hand the preload to the guest, not to qemu.
	find sdk/staging_dir/host/bin -maxdepth 1 -type f -exec grep -l 'ld-linux-x86-64.so.2' {} + | xargs sed -i \
		-e 's|^export LD_PRELOAD=|GUEST_PRELOAD=|' \
		-e 's|^exec "$dir/../lib/ld-linux-x86-64.so.2"|exec qemu-x86_64 -E LD_PRELOAD="$GUEST_PRELOAD" "$dir/../lib/ld-linux-x86-64.so.2"|'
fi
H=$W/sdk/staging_dir/host
sudo rm -rf stage out; mkdir -p stage out
mkdir stage/base; tar -xf rel.bin -C stage/base
"$H/bin/fwtool" -s stage/base.sig rel.bin 2>/dev/null && echo "v0.4.1 carries a signature: stop" && exit 1 || echo "v0.4.1: no signature"
"$H/bin/fwtool" -i stage/base.meta rel.bin

# The candidate: the same steps and files as shell-vm.sh's native root, on
# the untouched release root (no VM modules, keys or network config).
elf() { echo "$S/components/$1/target/aarch64-unknown-linux-musl/release/$2"; }
sys=$(elf system system-rs) procd=$(elf procd procd-rs) rpcd=$(elf rpcd rpcd-rs)
for f in "$(elf init owrt-init)" "$sys" "$procd" "$(elf luci luci-rs)" "$rpcd"; do
	grep -q "^$(sha256sum "$f" | cut -c1-64)  components/" build.txt || { echo "$f differs from build.txt"; exit 1; }
done
r=stage/root; sudo cp -a pristine $r
sudo tar -C overlay -c . | sudo tar -C $r -x --no-overwrite-dir
sudo install -m755 "$sys" $r/usr/libexec/system-rs
for f in bin/ipcalc.sh lib/netifd/dhcp-get-server.sh sbin/ifstatus sbin/devstatus sbin/ifup; do sudo ln -sf /usr/libexec/system-rs "$r/$f"; done
sudo install -m755 "$procd" $r/sbin/procd
sudo tar -C luci-overlay -c . | sudo tar -C $r -x --no-overwrite-dir
sudo install -m755 "$rpcd" $r/sbin/rpcd
sudo find $r -xdev \( -perm -g+w -o -perm -o+w \) -type d ! -perm -1000 -printf 'writable dir %p\n'
sudo find $r -xdev ! -uid 0 -printf 'not root-owned %p\n' | head

# Against the release: what the candidate changed. Against the VM root: only
# the VM's own adaptations may differ.
sudo rsync -rlpgoDcn --delete --out-format='%i %n' $r/ pristine/ | sed 's/^/release: /' > out/changes.txt
sudo rm -rf stage/vm; sudo "$H/bin/unsquashfs4" -no-progress -d stage/vm native.sq > /dev/null
sudo rsync -rlpgoDcn --delete --out-format='%i %n' $r/ stage/vm/ > stage/vm.diff
echo "vs VM root: $(wc -l < stage/vm.diff) differing paths"
grep -vE ' (lib/modules/|etc/modules\.d/|etc/modules-boot\.d/|etc/dropbear/|etc/config/(dhcp|network|wireless)$|etc/rc\.d/[SK][0-9]+(owrt-s4|ubihealthd|mt7981b-datapath-tune)$)' stage/vm.diff \
	| sed 's/^/unexpected vs VM root: /' || echo "vs VM root: only VM adaptations differ"
echo "release paths changed: $(wc -l < out/changes.txt)"

# The flashed root: the image's mksquashfs options, console node as in v0.4.1
# (a pseudo entry, so the extracted node leaves the tree first).
sudo rm -f $r/dev/console
epoch=$(stat -c %Y stage/base/$B/root)
sudo env SOURCE_DATE_EPOCH=$epoch "$H/bin/mksquashfs4" $r stage/root.sq -nopad -noappend -root-owned \
	-comp xz -Xpreset 9 -Xe -Xlc 0 -Xlp 2 -Xpb 2 -b 256k -no-xattrs -p "/dev/console c 600 0 0 5 1" -quiet -no-progress
sudo chown "$(id -u)" stage/root.sq
sudo "$H/bin/unsquashfs4" -strict-errors -processors 1 -d stage/check -excludes stage/root.sq dev/console > /dev/null
sudo diff -r --no-dereference $r stage/check && echo "repacked root: identical to the installed tree"
"$H/bin/unsquashfs4" -lls stage/root.sq dev/console | tail -n 1
"$H/bin/unsquashfs4" -lls stage/base/$B/root dev/console | tail -n 1

TOPDIR=$W/sdk SOURCE_DATE_EPOCH=$epoch sh sdk/scripts/sysupgrade-tar.sh --board xiaomi_mi-router-ax3000t \
	--kernel stage/base/$B/kernel --rootfs stage/root.sq out/luci-trial.bin > /dev/null
"$H/bin/fwtool" -I stage/base.meta out/luci-trial.bin
mkdir stage/new; tar -xf out/luci-trial.bin -C stage/new
cmp stage/base/$B/kernel stage/new/$B/kernel && cmp stage/base/$B/CONTROL stage/new/$B/CONTROL && echo "kernel and CONTROL: identical"
"$H/bin/fwtool" -i stage/new.meta out/luci-trial.bin; cmp stage/base.meta stage/new.meta && echo "metadata: identical"
tar -tvf rel.bin | awk '{print $1, $2, $6}' > stage/base.list; tar -tvf out/luci-trial.bin | awk '{print $1, $2, $6}' > stage/new.list
diff stage/base.list stage/new.list && echo "tar members, modes, owners: identical"
ls -l rel.bin out/luci-trial.bin | awk '{print $5, $9}'; sha256sum stage/root.sq out/luci-trial.bin
