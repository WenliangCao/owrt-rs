#!/bin/bash
# Trial image for the #84 Rust WED field test. The root is the LuCI trial
# image the router runs (luci-trial.bin, 7e4515ee...) plus the two LuCI
# hot-fixes applied on the router; the kernel FIT and the whole
# /lib/modules/6.12.112 come from one wed-build.sh tree. Nothing else changes.
# Builds only; never touches a device.
#   wed-image.sh LUCI_WORK TREE FIXES OUT
#     LUCI_WORK  luci-image.sh work dir (out/luci-trial.bin, sdk/ host tools)
#     TREE       wed-build.sh tree (bin/targets/mediatek/filogic/*sysupgrade.bin)
#     FIXES      dir with luci_bg.wasm and luci-rs-7c9cd802b
#     OUT        new output directory
set -euo pipefail; umask 022
L=$(realpath "$1") T=$(realpath "$2") F=$(realpath "$3") O=$(realpath -m "$4")
B=sysupgrade-xiaomi_mi-router-ax3000t K=lib/modules/6.12.112
H=$L/sdk/staging_dir/host
# AN8855 board DTB of v0.4.1, pinned in docs/RUNBOOK_AX3000T_RECOVERY.md.
DTB=5ebbe0671eabe9b16f08573a6bc26192d7552e7447aadbc4c8a090c5b2ee1f3f
sha256sum -c --quiet <<-X
7e4515eee04428ca91a546c245777612ae91a891a1ce4e82e5183a1b0a4fab44  $L/out/luci-trial.bin
0ab0d36f16a58f4843739fa4dd73ff29f54bb1d291be941f8d9042cb8affbdba  $F/luci_bg.wasm
78ef2aafa89e45091d1f00cd42dff5242ea750e59d6685fad3f71365b56a5aae  $F/luci-rs-7c9cd802b
X
img=$(ls "$T"/bin/targets/mediatek/filogic/*xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin)
mkdir -m 700 "$O"; cd "$O"
mkdir base cand new
tar -xf "$L/out/luci-trial.bin" -C base
tar -xf "$img" -C cand
"$H/bin/fwtool" -i base.meta "$L/out/luci-trial.bin"
"$H/bin/fwtool" -i cand.meta "$img"; echo "tree image metadata: $(cat cand.meta)"

# Kernel: the tree's FIT must carry the same board DTB as the release.
fit=cand/$B/kernel
[ "$(fdtget "$fit" /configurations default)" = config-1 ]
dumpimage -T flat_dt -p 1 -o cand.dtb "$fit" > /dev/null
echo "$DTB  cand.dtb" | sha256sum -c -
dumpimage -T flat_dt -p 1 -o base.dtb base/$B/kernel > /dev/null
cmp base.dtb cand.dtb && echo "DTB: identical to v0.4.1"
dumpimage -T flat_dt -p 0 -o cand.lzma "$fit" > /dev/null
xz -dc --format=lzma cand.lzma > cand.Image
# No kallsyms in the release config: prove WED via the tree's own build.
kdir=$(echo "$T"/build_dir/target-*/linux-mediatek_filogic)
cmp cand.Image "$kdir/Image" && echo "FIT kernel: the tree's Image"
grep -q ' T wed_rs_attach$' "$kdir"/linux-6.12.112/System.map && echo "System.map: Rust WED present"
echo "kernel: $(stat -c %s cand/$B/kernel) B (v0.4.1 $(stat -c %s base/$B/kernel) B)"

# Root: LuCI trial + hot-fixes, then the tree's modules in place of the release's.
r=root
sudo "$H/bin/unsquashfs4" -no-progress -d $r base/$B/root > /dev/null
sudo "$H/bin/unsquashfs4" -no-progress -d tree cand/$B/root > /dev/null
sudo install -m644 "$F/luci_bg.wasm" $r/www/luci-static/rs/luci_bg.wasm
sudo install -m755 "$F/luci-rs-7c9cd802b" $r/www/cgi-bin/luci
(cd $r/$K && find . -type f -name '*.ko' | sort) > base.ko
(cd tree/$K && find . -type f -name '*.ko' | sort) > tree.ko
missing=$(comm -23 base.ko tree.ko); [ -z "$missing" ] || { echo "tree lacks: $missing"; exit 1; }
echo "modules: release $(wc -l < base.ko), tree $(wc -l < tree.ko); extra in tree: $(comm -13 base.ko tree.ko | tr '\n' ' ')"
sudo rm -rf $r/$K; sudo mkdir $r/$K
# Only the release's module set, so autoload lists keep matching.
(cd tree/$K && sudo tar -cf - -T "$O/base.ko") | sudo tar -C $r/$K -xf -
# Plus the kernel's own non-module files (modules.builtin, .modinfo).
(cd tree/$K && find . -type f ! -name '*.ko' | sort) > tree.other
echo "non-module files from the tree: $(tr '\n' ' ' < tree.other)"
(cd tree/$K && sudo tar -cf - -T "$O/tree.other") | sudo tar -C $r/$K -xf -
for m in $(cat base.ko); do
	modinfo -F vermagic tree/$K/$m
done | sort | uniq -c | sed 's/^/vermagic: /'
for d in lib/firmware etc/modules.d etc/modules-boot.d; do
	sudo diff -r --no-dereference tree/$d $r/$d > /dev/null && echo "$d: tree and root identical" || echo "$d: differs (root kept)"
done
sudo rm -rf tree

# Repack with the release's options, console node as a pseudo entry.
sudo rm -f $r/dev/console
epoch=$(stat -c %Y base/$B/root)
sudo env SOURCE_DATE_EPOCH=$epoch "$H/bin/mksquashfs4" $r root.sq -nopad -noappend -root-owned \
	-comp xz -Xpreset 9 -Xe -Xlc 0 -Xlp 2 -Xpb 2 -b 256k -no-xattrs -p "/dev/console c 600 0 0 5 1" -quiet -no-progress
sudo chown "$(id -u)" root.sq
sudo "$H/bin/unsquashfs4" -no-progress -d base.root base/$B/root > /dev/null
sudo "$H/bin/unsquashfs4" -no-progress -d new.root root.sq > /dev/null
sudo rsync -rlpgoDcn --delete --out-format='%i %n' new.root/ base.root/ > changes.txt
echo "root paths changed vs LuCI trial: $(wc -l < changes.txt)"
grep -vE " ($K/|www/luci-static/rs/luci_bg\.wasm$|www/cgi-bin/luci$)" changes.txt | sed 's/^/unexpected: /' || echo "only modules and the two LuCI fixes changed"
"$H/bin/unsquashfs4" -lls root.sq dev/console | tail -n 1

TOPDIR=$L/sdk SOURCE_DATE_EPOCH=$epoch sh "$L/sdk/scripts/sysupgrade-tar.sh" --board xiaomi_mi-router-ax3000t \
	--kernel "$fit" --rootfs root.sq wed-trial.bin > /dev/null
"$H/bin/fwtool" -I base.meta wed-trial.bin
tar -xf wed-trial.bin -C new
cmp base/$B/CONTROL new/$B/CONTROL && cmp "$fit" new/$B/kernel && echo "CONTROL as release, kernel as tree"
"$H/bin/fwtool" -i new.meta wed-trial.bin; cmp base.meta new.meta && echo "metadata: as release"
tar -tvf "$L/out/luci-trial.bin" | awk '{print $1, $2, $6}' > base.list; tar -tvf wed-trial.bin | awk '{print $1, $2, $6}' > new.list
diff base.list new.list && echo "tar members, modes, owners: identical"
sudo rm -rf base.root new.root $r
ls -l wed-trial.bin | awk '{print $5, $9}'; sha256sum root.sq wed-trial.bin
