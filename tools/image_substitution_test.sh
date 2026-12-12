#!/bin/sh
# Run the ignored image test that installs the pinned wpad/hostapd/ethtool
# packages into a stock rootfs and checks that a tampered file is noticed.
# Runs on an aarch64 Linux host with sudo: the rootfs supplies its own apk.
# Usage: image_substitution_test.sh <stock rootfs> <directory with the pinned APKs>
set -eu
rootfs=$(cd "$1" && pwd); dl=$(cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
# Not /tmp: apk refuses to add a local package to a root on tmpfs.
work=$(mktemp -d /var/tmp/owrt-substitution-XXXXXX)
trap 'sudo -n rm -rf "$work"' EXIT
mkdir "$work/native" "$work/dl"
# GitHub stores the `~` of a version as `.`; the recipe looks for `~`.
for f in "$dl"/*.apk; do
	ln -s "$f" "$work/dl/$(basename "$f" | sed 's/\.\([0-9a-f]\{8\}\)-r/~\1-r/')"
done
sudo -n cp -a "$rootfs" "$work/native/base-rootfs"
sudo -n cp -a "$rootfs" "$work/native/assembled-rootfs"
cat > "$work/apk" <<X
#!/bin/sh
exec $rootfs/lib/ld-musl-aarch64.so.1 --library-path $rootfs/usr/lib:$rootfs/lib $rootfs/usr/bin/apk "\$@"
X
chmod 755 "$work/apk"
host=$(rustc -vV | sed -n 's/^host: //p')
# Only the built test runs as root.
runner='["sudo","-n","env","OWRT_SUBSTITUTION_WORK='$work'","OWRT_SUBSTITUTION_APK='$work'/apk"]'
cargo test --locked --manifest-path "$here/owrt-tools/Cargo.toml" --target "$host" \
	--config "target.$host.runner=$runner" --bins \
	-- --ignored --exact native_image::tests::substitution_on_a_stock_rootfs | tee "$work/log"
grep -q '^test result: ok. 1 passed' "$work/log"
