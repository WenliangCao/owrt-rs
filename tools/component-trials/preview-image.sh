#!/bin/bash
# Preview image: v0.4.1 plus everything merged on main, each component in the
# state the field trials tested (the Rust program at the path it replaces),
# the native shell (#136), LuCI (#83) and the Rust WED kernel (#84, WED off by
# default). dnsmasq stays v0.4.1's frozen PGO binary. C originals that the
# image no longer runs are kept under /usr/libexec/owrt-stock-preview.
# Builds only; never touches a device.
#   preview-image.sh L SRC E T OUT
#     L    luci-image.sh work dir: rel.bin (v0.4.1) and sdk/ host tools
#     SRC  the main checkout preview-build.sh built (examples stage from it)
#     E    preview-build.sh output (elf/, build.txt)
#     T    wed-build.sh tree (kernel FIT and modules)
#     OUT  new output directory
set -euo pipefail; umask 022
L=$(realpath "$1") S=$(realpath "$2") E=$(realpath "$3") T=$(realpath "$4") O=$(realpath -m "$5")
B=sysupgrade-xiaomi_mi-router-ax3000t K=lib/modules/6.12.112 H=$L/sdk/staging_dir/host
echo "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  $L/rel.bin" | sha256sum -c --quiet
[ "$(git -C "$S" rev-parse HEAD)" = "$(head -n 1 "$E/build.txt")" ] || { echo "SRC is not the built commit"; exit 1; }
[ -z "$(git -C "$S" status --porcelain)" ]
e() { echo "$E/elf/$1"; }
mkdir -m 700 "$O"; cd "$O"
mkdir base; tar -xf "$L/rel.bin" -C base
"$H/bin/fwtool" -i base.meta "$L/rel.bin"
sudo "$H/bin/unsquashfs4" -no-progress -d pristine base/$B/root > /dev/null
r=root; sudo cp -a pristine $r
keep() { # save the C original of an absolute path once, keeping links as links
	local p=${1#/} d=$r/usr/libexec/owrt-stock-preview
	sudo mkdir -p "$d/$(dirname "$p")"; sudo cp -a "$r/$p" "$d/$p"
}
put() { # ELF PATH: install a fresh copy (breaks any old hard link)
	sudo rm -f "$r$2"; sudo install -m 755 -o 0 -g 0 "$1" "$r$2"
}
link() { # EXISTING NEW: hard link inside the root
	sudo rm -f "$r$2"; sudo ln "$r$1" "$r$2"
}

# 1. The ten core programs from main at their v0.4.1 paths (dnsmasq stays).
#    v0.4.1 already keeps their C originals in /usr/libexec/owrt-stock.
put "$(e fw4-rs)" /sbin/fw4
put "$(e httpd-rs)" /usr/sbin/uhttpd
put "$(e logd-rs)" /sbin/logd
put "$(e netifd-rs)" /sbin/netifd
put "$(e procd-rs)" /sbin/procd
put "$(e reload-config-rs)" /sbin/reload_config
put "$(e uci-rs)" /sbin/uci
put "$(e ubusd-rs)" /sbin/ubusd
put "$(e odhcpd-rs)" /usr/sbin/odhcpd
put "$(e rpcd-rs)" /sbin/rpcd

# 2. Native shell (#136): its own stage example over the release root.
(cd "$S" && . ~/.cargo/env && export RUSTUP_TOOLCHAIN=1.100.1 && sh tools/cargo.sh run -q --locked \
	--manifest-path components/init/Cargo.toml --example stage -- "$O/pristine" "$(e owrt-init)" "$O/overlay") > stage.txt
sudo chown -R 0:0 overlay; sudo chmod -R go-w overlay
sudo tar -C overlay -c . | sudo tar -C $r -x --no-overwrite-dir
put "$(e system-rs)" /usr/libexec/system-rs
for f in /bin/ipcalc.sh /lib/netifd/dhcp-get-server.sh /sbin/ifstatus /sbin/devstatus /sbin/ifup; do
	sudo ln -sf /usr/libexec/system-rs "$r$f"
done

# 3. LuCI (#83): CGI and browser bundle staged by its own example.
rm -rf bindings; ~/tools/wasm-bindgen-0.2.130/bin/wasm-bindgen --target web --no-typescript \
	--out-dir bindings --out-name luci "$(e owrt_luci_browser.wasm)"
(cd "$S" && . ~/.cargo/env && export RUSTUP_TOOLCHAIN=1.100.1 && sh tools/cargo.sh run -q --locked \
	--manifest-path components/luci/Cargo.toml --example stage -- "$O/pristine" "$(e luci-rs)" "$O/bindings" "$O/luci-overlay")
sudo chown -R 0:0 luci-overlay; sudo chmod -R go-w luci-overlay
sudo tar -C luci-overlay -c . | sudo tar -C $r -x --no-overwrite-dir

# 4. Callback and Wi-Fi interpreters of the native netifd (#30, #34).
for f in /lib/netifd/dhcp.script /lib/netifd/dhcpv6.script /sbin/wifi; do
	keep $f
	case $f in /sbin/wifi) i='#!/sbin/netifd --wifi' ;; *) i='#!/sbin/netifd --wan-event' ;; esac
	{ echo "$i"; tail -n +2 "pristine$f"; } > shebang.tmp
	sudo install -m 755 -o 0 -g 0 shebang.tmp "$r$f"
done
rm shebang.tmp

# 5. Clients, tools and boot programs, as the trials swapped them.
for f in /sbin/udhcpc /usr/sbin/odhcp6c /sbin/validate_data /sbin/kmodloader /sbin/urngd /sbin/urandom_seed \
	/usr/bin/getrandom /sbin/ujail /bin/uclient-fetch /usr/bin/fwtool /usr/libexec/cgi-io; do keep $f; done
put "$(e udhcpc-rs)" /sbin/udhcpc
put "$(e odhcp6c-rs)" /usr/sbin/odhcp6c
link /sbin/uci /sbin/validate_data           # 0040: hard link, never a symlink
link /sbin/uci /sbin/kmodloader              # 0042: insmod & co. stay links to it
put "$(e entropy-rs)" /sbin/urngd
link /sbin/urngd /sbin/urandom_seed
link /sbin/urngd /usr/bin/getrandom
put "$(e ujail-rs)" /sbin/ujail
put "$(e uclient-fetch)" /bin/uclient-fetch
put "$(e fwtool)" /usr/bin/fwtool
link /usr/sbin/uhttpd /usr/libexec/cgi-io    # cgi-io is httpd-rs by name
# fstools "fallback" layout (round 6): C originals in owrt-stock/sbin.
sudo mkdir -p $r/usr/libexec/owrt-stock/sbin
for f in mount_root factoryreset jffs2mark jffs2reset; do sudo cp -a pristine/sbin/$f $r/usr/libexec/owrt-stock/sbin/; done
put "$(e fstools-rs)" /sbin/mount_root
link /sbin/mount_root /sbin/factoryreset

# 6. Identity. Layout "native-preview" makes owrt-recover-c refuse: its C
#    set no longer matches the native shell; recovery is a v0.4.1 sysupgrade.
sudo python3 - "$r" "$E/build.txt" <<'PY'
import json, sys, hashlib, os
root, build = sys.argv[1], sys.argv[2]
p = os.path.join(root, "usr/share/owrt-control-plane/release.json")
d = json.load(open(p))
d["layout"] = "native-preview"
d["version"] = "0.5.0-preview.1"
d["preview"] = {"source_commit": open(build).readline().strip(), "dnsmasq": "v0.4.1 frozen",
                "recovery": "sysupgrade v0.4.1; owrt-recover-c refuses this layout"}
json.dump(d, open(p, "w"), indent=1, sort_keys=True); open(p, "a").write("\n")
PY
sudo find $r -xdev ! -uid 0 -printf 'not root-owned %p\n' | head

# 7. Rust WED kernel and its modules (as wed-image.sh).
img=$(ls "$T"/bin/targets/mediatek/filogic/*xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin)
mkdir cand; tar -xf "$img" -C cand
fit=cand/$B/kernel
sudo "$H/bin/unsquashfs4" -no-progress -d tree cand/$B/root > /dev/null
(cd $r/$K && find . -type f -name '*.ko' | sort) > base.ko
(cd tree/$K && find . -type f | sort) > tree.files
missing=$(comm -23 base.ko tree.files); [ -z "$missing" ] || { echo "tree lacks: $missing"; exit 1; }
sudo rm -rf $r/$K; sudo mkdir $r/$K
{ cat base.ko; grep -v '\.ko$' tree.files; } | (cd tree/$K && sudo tar -cf - -T -) | sudo tar -C $r/$K -xf -
sudo rm -rf tree

# Pack with the release's options; kernel from the tree, CONTROL and metadata as v0.4.1.
sudo rsync -rlpgoDcn --delete --out-format='%i %n' $r/ pristine/ > changes.txt
sudo rm -f $r/dev/console
epoch=$(stat -c %Y base/$B/root)
sudo env SOURCE_DATE_EPOCH=$epoch "$H/bin/mksquashfs4" $r root.sq -nopad -noappend -root-owned \
	-comp xz -Xpreset 9 -Xe -Xlc 0 -Xlp 2 -Xpb 2 -b 256k -no-xattrs -p "/dev/console c 600 0 0 5 1" -quiet -no-progress
sudo chown "$(id -u)" root.sq
TOPDIR=$L/sdk SOURCE_DATE_EPOCH=$epoch sh "$L/sdk/scripts/sysupgrade-tar.sh" --board xiaomi_mi-router-ax3000t \
	--kernel "$fit" --rootfs root.sq preview.bin > /dev/null
"$H/bin/fwtool" -I base.meta preview.bin
mkdir new; tar -xf preview.bin -C new
cmp base/$B/CONTROL new/$B/CONTROL && cmp "$fit" new/$B/kernel && echo "CONTROL as v0.4.1, kernel as the WED tree"
"$H/bin/fwtool" -i new.meta preview.bin; cmp base.meta new.meta && echo "metadata: as v0.4.1"
echo "root paths changed vs v0.4.1: $(wc -l < changes.txt)"
ls -l preview.bin | awk '{print $5, $9}'; sha256sum root.sq preview.bin
