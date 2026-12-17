#!/bin/bash
# Trial image for the fstools field test: the v0.4.1 release image with only
# fstools replaced by the "fallback" provider (packaging/fstools). Same kernel,
# CONTROL and metadata; the root is repacked with the pinned SDK's squashfs
# tools and the image's own options. Builds only; never touches a device.
#   fstools-image.sh WORK SRC   WORK holds sdk/ (25.12.6 Filogic SDK, wrappers
#                               runnable on this host), v041.bin, release/fstools-rs
#                               and pkg/*.apk from fstools_profile.py fallback;
#                               SRC is the checkout that built them.
set -euo pipefail; umask 022
W=$(realpath "$1") S=$(realpath "$2") H=$W/sdk/staging_dir/host B=sysupgrade-xiaomi_mi-router-ax3000t
cd "$W"; rm -rf stage out; mkdir -p stage out
echo "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  v041.bin" | sha256sum -c --quiet
mkdir stage/base; tar -xf v041.bin -C stage/base
"$H/bin/fwtool" -s stage/base.sig v041.bin 2>/dev/null && echo "v0.4.1 carries a signature: stop" && exit 1 || echo "v0.4.1: no signature"
"$H/bin/fwtool" -i stage/base.meta v041.bin

# Install the package into a copy of the published root, then the author's
# checks: only fstools paths and its database entries may change.
cd "$S"
# guest.py (imported by profiles.py, unused here) reads FSTOOLS_DEB at import.
STAGING_DIR_HOST=$H STOCK_ROOT=$W/v041 FSTOOLS_DEB=/nonexistent PYTHONDONTWRITEBYTECODE=1 python3 - "$W" <<'PY'
import json, shutil, sys
from pathlib import Path
sys.path[:0] = ["tools/fstools", "tools/validation", "packaging/fstools"]
import profiles
from images import ADD, inventory, reference
w = Path(sys.argv[1]); host = w / "sdk/staging_dir/host"; stock = w / "v041"
before = reference(stock)
package, = (w / "pkg").glob("fstools-*-r940.apk")
root = w / "stage/root"
shutil.copytree(stock, root, symlinks=True)
profiles.apk(host, root, *ADD, package)
changed = profiles.validate(host, stock, root, "fallback", before)
check = profiles.compress(root, w / "stage", "fallback", host)
after = inventory(root)
diff = sorted(str(p) for p in after.keys() | before.keys() if after.get(p) != before.get(p))
json.dump({"changed": changed, "paths": diff, "check_squashfs": check}, open(w / "out/changes.json", "w"), indent=1)
print("changed paths:", changed); print("\n".join(diff))
PY
cd "$W"

# The flashed root: the image's mksquashfs options, console node as in v0.4.1.
epoch=$(stat -c %Y stage/base/$B/root)
env SOURCE_DATE_EPOCH=$epoch "$H/bin/mksquashfs4" stage/root stage/root.sq -nopad -noappend -root-owned \
	-comp xz -Xpreset 9 -Xe -Xlc 0 -Xlp 2 -Xpb 2 -b 256k -no-xattrs -p "/dev/console c 600 0 0 5 1" -quiet -no-progress
"$H/bin/unsquashfs4" -strict-errors -processors 1 -d stage/check -excludes stage/root.sq dev/console > /dev/null
diff -r --no-dereference stage/root stage/check && echo "repacked root: identical to the installed tree"
"$H/bin/unsquashfs4" -lls stage/root.sq dev/console | tail -n 1
"$H/bin/unsquashfs4" -lls stage/base/$B/root dev/console | tail -n 1

TOPDIR=$W/sdk SOURCE_DATE_EPOCH=$epoch sh sdk/scripts/sysupgrade-tar.sh --board xiaomi_mi-router-ax3000t \
	--kernel stage/base/$B/kernel --rootfs stage/root.sq out/fstools-trial.bin > /dev/null
"$H/bin/fwtool" -I stage/base.meta out/fstools-trial.bin
mkdir stage/new; tar -xf out/fstools-trial.bin -C stage/new
cmp stage/base/$B/kernel stage/new/$B/kernel && cmp stage/base/$B/CONTROL stage/new/$B/CONTROL && echo "kernel and CONTROL: identical"
"$H/bin/fwtool" -i stage/new.meta out/fstools-trial.bin; cmp stage/base.meta stage/new.meta && echo "metadata: identical"
tar -tvf v041.bin | awk '{print $1, $2, $6}' > stage/base.list; tar -tvf out/fstools-trial.bin | awk '{print $1, $2, $6}' > stage/new.list
diff stage/base.list stage/new.list && echo "tar members, modes, owners: identical"
cd stage; for f in mount_root factoryreset; do echo "$f $(sha256sum root/sbin/$f | cut -c1-16) links $(stat -c %h root/sbin/$f)"; done
for f in jffs2reset jffs2mark; do echo "$f -> $(readlink root/sbin/$f)"; done; ls -l root/usr/libexec/owrt-stock/sbin/ | tail -n +2 | awk '{print $1, $5, $9, $10, $11}'
cd ..; ls -l v041.bin out/fstools-trial.bin | awk '{print $5, $9}'; sha256sum release/fstools-rs pkg/*.apk out/fstools-trial.bin
