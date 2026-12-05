#!/bin/sh
# Assemble and strictly offline-audit the v0.3.3 production candidate image:
#   - BIT-FOR-BIT original v0.3.3 production kernel FIT (NO PMU, NO 999, stock vermagic f0a7348f...)
#   - BIT-FOR-BIT original v0.3.3 11 Rust components, 13 stock recovery copies, owrt-recover-c,
#     wpad-mbedtls, LuCI zh-cn catalogs, and all 54 other .ko modules (including stock mt7915e.ko)
#   - ONLY the 12-line mt76 WED/NPU A-MSDU orphan flush patch
#     (packaging/kernel/mt76/patches/910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch)
#     in /lib/modules/6.12.112/mt76.ko
#   - Adds official OpenWrt 25.12.6 ethtool package
#   - Pre-stages /etc/owrt-s4.conf (ENABLED=0 default OFF), /etc/init.d/owrt-s4,
#     /etc/rc.d/S98owrt-s4, and /lib/upgrade/keep.d/owrt-s4
#
# Runs on oracle build host; never touches a physical router.
set -eu

OPENWRT_DIR=
V033_IMAGE=
NATIVE_SPEC=
OWRT_S4_DIR=
OUT_DIR=
V033_SHA256="5b4e7511b228f97b477b875ebfca4c93117e84e450d5c0f5178725e8bab3b151"
STOCK_VERMAGIC="f0a7348f9cb959e1bf4d0447669b031e"

while [ "$#" -gt 0 ]; do
    case "$1" in
        --openwrt-dir) OPENWRT_DIR=${2:?}; shift 2 ;;
        --v033-image) V033_IMAGE=${2:?}; shift 2 ;;
        --native-spec) NATIVE_SPEC=${2:?}; shift 2 ;;
        --owrt-s4-dir) OWRT_S4_DIR=${2:?}; shift 2 ;;
        --out-dir) OUT_DIR=${2:?}; shift 2 ;;
        *) echo "Unknown option: $1" >&2; exit 2 ;;
    esac
done

[ -n "$OPENWRT_DIR" ] && [ -n "$V033_IMAGE" ] && [ -n "$NATIVE_SPEC" ] && [ -n "$OWRT_S4_DIR" ] && [ -n "$OUT_DIR" ] || {
    echo "Missing required flags" >&2; exit 2
}

OPENWRT_DIR=$(CDPATH= cd -- "$OPENWRT_DIR" && pwd -P)
V033_IMAGE=$(CDPATH= cd -- "$(dirname "$V033_IMAGE")" && pwd -P)/$(basename "$V033_IMAGE")
NATIVE_SPEC=$(CDPATH= cd -- "$(dirname "$NATIVE_SPEC")" && pwd -P)/$(basename "$NATIVE_SPEC")
OWRT_S4_DIR=$(CDPATH= cd -- "$OWRT_S4_DIR" && pwd -P)
mkdir -p "$OUT_DIR"
OUT_DIR=$(CDPATH= cd -- "$OUT_DIR" && pwd -P)

APK="$OPENWRT_DIR/staging_dir/host/bin/apk"
MKSQ="$OPENWRT_DIR/staging_dir/host/bin/mksquashfs4"
UNSQ="$OPENWRT_DIR/staging_dir/host/bin/unsquashfs4"
FWTOOL="$OPENWRT_DIR/staging_dir/host/bin/fwtool"
KDIR="$OPENWRT_DIR/build_dir/target-aarch64_cortex-a53_musl/linux-mediatek_filogic/linux-6.12.112"
MT76_APK=$(find "$OPENWRT_DIR/bin/targets/mediatek/filogic/packages" -maxdepth 2 -name "kmod-mt76-core-*.apk" | head -n 1)
ETHTOOL_APK=$(find "$OPENWRT_DIR/bin/packages/aarch64_cortex-a53/base" -maxdepth 2 -name "ethtool-[0-9]*.apk" | head -n 1)
CROSS_OBJCOPY=$(ls "$OPENWRT_DIR"/staging_dir/toolchain-*/bin/*-openwrt-linux-*-objcopy | head -n 1)
CROSS_NM=$(ls "$OPENWRT_DIR"/staging_dir/toolchain-*/bin/*-openwrt-linux-*-nm | head -n 1)
CROSS_READELF=$(ls "$OPENWRT_DIR"/staging_dir/toolchain-*/bin/*-openwrt-linux-*-readelf | head -n 1)

for req in "$APK" "$MKSQ" "$UNSQ" "$FWTOOL" "$KDIR/.vermagic" "$MT76_APK" "$ETHTOOL_APK" \
           "$OWRT_S4_DIR/owrt-s4.conf" "$OWRT_S4_DIR/owrt-s4.init" "$OWRT_S4_DIR/owrt-s4.keep"; do
    test -e "$req" || { echo "Missing prerequisite: $req" >&2; exit 1; }
done

echo "==> [1/6] Verify v0.3.3 production baseline SHA-256 and stock vermagic"
ACTUAL_V033_SHA=$(sha256sum "$V033_IMAGE" | awk '{print $1}')
[ "$ACTUAL_V033_SHA" = "$V033_SHA256" ] || { echo "v0.3.3 SHA mismatch: $ACTUAL_V033_SHA" >&2; exit 1; }
ACTUAL_VM=$(cat "$KDIR/.vermagic")
[ "$ACTUAL_VM" = "$STOCK_VERMAGIC" ] || { echo "vermagic mismatch: $ACTUAL_VM != $STOCK_VERMAGIC" >&2; exit 1; }

WORK=$(mktemp -d "${TMPDIR:-/tmp}/v033-amsdu-work.XXXXXX")
cleanup() { sudo -n rm -rf "$WORK" 2>/dev/null || rm -rf "$WORK"; }
trap cleanup EXIT

mkdir -p "$WORK/v033-unpacked" "$WORK/repo" "$WORK/final-unpacked" "$WORK/mt76-chk"
tar -xf "$V033_IMAGE" -C "$WORK/v033-unpacked"
V033_DIR="$WORK/v033-unpacked/sysupgrade-xiaomi_mi-router-ax3000t"
sudo -n "$UNSQ" -n -d "$WORK/base-rootfs" "$V033_DIR/root" >/dev/null

echo "==> [2/6] Verify stock-ABI fidelity of freshly built mt7915e.ko and mt76.ko"
MT7915_APK=$(find "$OPENWRT_DIR/bin/targets/mediatek/filogic/packages" -maxdepth 2 -name "kmod-mt7915e-*.apk" | head -n 1)
"$APK" extract --allow-untrusted --no-chown --destination "$WORK/mt76-chk" "$MT76_APK" "$MT7915_APK" >/dev/null
NEW_MT76="$WORK/mt76-chk/lib/modules/6.12.112/mt76.ko"
NEW_MT7915="$WORK/mt76-chk/lib/modules/6.12.112/mt7915e.ko"
BASE_MT76="$WORK/base-rootfs/lib/modules/6.12.112/mt76.ko"
BASE_MT7915="$WORK/base-rootfs/lib/modules/6.12.112/mt7915e.ko"

# Prove freshly compiled unpatched mt7915e.ko has identical .text/.rodata/.data/.modinfo to v0.3.3 stock!
for sec in .text .rodata .data .modinfo; do
    "$CROSS_OBJCOPY" -O binary --only-section="$sec" "$BASE_MT7915" "$WORK/base_7915_${sec}.bin"
    "$CROSS_OBJCOPY" -O binary --only-section="$sec" "$NEW_MT7915"  "$WORK/new_7915_${sec}.bin"
    cmp "$WORK/base_7915_${sec}.bin" "$WORK/new_7915_${sec}.bin"
done
echo "mt7915e.ko section bit-match vs v0.3.3: PASS (.text/.rodata/.data/.modinfo 100% identical)"

# Prove patched mt76.ko has identical imports (nm -u), identical exports (__ksymtab_strings), and exact vermagic!
"$CROSS_NM" -u "$BASE_MT76" | sort > "$WORK/base_mt76.und"
"$CROSS_NM" -u "$NEW_MT76"  | sort > "$WORK/new_mt76.und"
diff -u "$WORK/base_mt76.und" "$WORK/new_mt76.und"
"$CROSS_OBJCOPY" -O binary --only-section=__ksymtab_strings "$BASE_MT76" "$WORK/base_mt76.ksym"
"$CROSS_OBJCOPY" -O binary --only-section=__ksymtab_strings "$NEW_MT76"  "$WORK/new_mt76.ksym"
cmp "$WORK/base_mt76.ksym" "$WORK/new_mt76.ksym"
"$CROSS_OBJCOPY" -O binary --only-section=.modinfo "$BASE_MT76" "$WORK/base_mt76.modinfo"
"$CROSS_OBJCOPY" -O binary --only-section=.modinfo "$NEW_MT76"  "$WORK/new_mt76.modinfo"
cmp "$WORK/base_mt76.modinfo" "$WORK/new_mt76.modinfo"
echo "mt76.ko ABI check vs v0.3.3: PASS (0 new imports, 100% identical ksymtab & modinfo)"

echo "==> [3/6] Apply ONLY kmod-mt76-core replacement + ethtool + owrt-s4 (default OFF) to v0.3.3 rootfs"
sudo -n cp -a "$WORK/base-rootfs" "$WORK/assembled-rootfs"

cp "$MT76_APK" "$ETHTOOL_APK" "$WORK/repo/"
"$APK" mkndx --allow-untrusted --output "$WORK/repo/packages.adb" "$WORK"/repo/*.apk >/dev/null

# Replace ONLY kmod-mt76-core with freshly built local APK (updating APK DB checksum cleanly)
# and add official ethtool (depends only on libc), preserving all 52 other kmods byte-for-byte.
cp "$WORK/assembled-rootfs/etc/apk/world" "$WORK/world.orig"
sudo -n "$APK" --root "$WORK/assembled-rootfs" --no-network --no-scripts --no-logfile \
    --allow-untrusted --repositories-file /dev/null --repository "$WORK/repo/packages.adb" \
    add --force-non-repository "$MT76_APK" > "$OUT_DIR/apk-mt76-upgrade.log" 2>&1 \
    || { cat "$OUT_DIR/apk-mt76-upgrade.log"; exit 1; }
cat "$OUT_DIR/apk-mt76-upgrade.log"
# Keep /etc/apk/world free of non-top-level kmod-mt76-core pin if it was only a dependency in v0.3.3
sudo -n cp "$WORK/world.orig" "$WORK/assembled-rootfs/etc/apk/world"
sudo -n "$APK" --root "$WORK/assembled-rootfs" --no-network --no-scripts --no-logfile \
    --allow-untrusted --repositories-file /dev/null --repository "$WORK/repo/packages.adb" \
    add ethtool > "$OUT_DIR/apk-ethtool-add.log" 2>&1 \
    || { cat "$OUT_DIR/apk-ethtool-add.log"; exit 1; }
cat "$OUT_DIR/apk-ethtool-add.log"

# Stage owrt-s4 toggle files (default ENABLED=0 at boot)
sudo -n install -o 0 -g 0 -m 0644 "$OWRT_S4_DIR/owrt-s4.conf" "$WORK/assembled-rootfs/etc/owrt-s4.conf"
sudo -n install -o 0 -g 0 -m 0755 "$OWRT_S4_DIR/owrt-s4.init" "$WORK/assembled-rootfs/etc/init.d/owrt-s4"
sudo -n ln -sf "../init.d/owrt-s4" "$WORK/assembled-rootfs/etc/rc.d/S98owrt-s4"
sudo -n install -o 0 -g 0 -m 0644 "$OWRT_S4_DIR/owrt-s4.keep" "$WORK/assembled-rootfs/lib/upgrade/keep.d/owrt-s4"

echo "==> [4/6] Repack SquashFS and sysupgrade.bin with BIT-FOR-BIT v0.3.3 kernel FIT"
EPOCH=$(fdtget -t u "$V033_DIR/kernel" / timestamp)
sudo -n env SOURCE_DATE_EPOCH="$EPOCH" "$MKSQ" \
    "$WORK/assembled-rootfs" "$WORK/root.squashfs" \
    -nopad -noappend -root-owned -comp xz -Xpreset 9 -Xe -Xlc 0 -Xlp 2 -Xpb 2 \
    -b 256k -no-xattrs -block-readers 4 -small-readers 4 \
    > "$OUT_DIR/squashfs.log" 2>&1

OUT_IMG="$OUT_DIR/openwrt-25.12.6-native-eleven-v0.3.3-mt76-amsdu-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin"
STAGE_TAR="$WORK/sysupgrade-stage/sysupgrade-xiaomi_mi-router-ax3000t"
mkdir -p "$STAGE_TAR"
cp "$V033_DIR/CONTROL" "$STAGE_TAR/CONTROL"
cp "$V033_DIR/kernel"  "$STAGE_TAR/kernel"
cp "$WORK/root.squashfs" "$STAGE_TAR/root"
tar --sort=name --numeric-owner --owner=0 --group=0 --mtime="@$EPOCH" \
    -cf "$OUT_IMG" -C "$WORK/sysupgrade-stage" sysupgrade-xiaomi_mi-router-ax3000t
"$FWTOOL" -i "$WORK/v033-metadata.json" "$V033_IMAGE"
"$FWTOOL" -I "$WORK/v033-metadata.json" "$OUT_IMG"

echo "==> [5/6] Strict file-by-file offline audit vs production v0.3.3"
tar -xf "$OUT_IMG" -C "$WORK/final-unpacked"
sudo -n "$UNSQ" -n -d "$WORK/final-rootfs" "$WORK/final-unpacked/sysupgrade-xiaomi_mi-router-ax3000t/root" >/dev/null
cmp "$V033_DIR/kernel" "$WORK/final-unpacked/sysupgrade-xiaomi_mi-router-ax3000t/kernel"
cmp "$V033_DIR/CONTROL" "$WORK/final-unpacked/sysupgrade-xiaomi_mi-router-ax3000t/CONTROL"
"$FWTOOL" -i "$WORK/final-metadata.json" "$OUT_IMG"
cmp "$WORK/v033-metadata.json" "$WORK/final-metadata.json"

sudo -n python3 - "$WORK/base-rootfs" "$WORK/final-rootfs" "$NATIVE_SPEC" "$OUT_IMG" "$NEW_MT76" "$V033_DIR/kernel" "$STOCK_VERMAGIC" "$OUT_DIR/v033-mt76-amsdu-manifest.json" <<'AUDITPY'
import hashlib, json, os, stat, sys
from pathlib import Path

base_root, final_root, spec_path, out_img, new_mt76, kernel_bin, stock_vm, out_manifest = sys.argv[1:]
base_root, final_root = Path(base_root), Path(final_root)
spec = json.loads(Path(spec_path).read_text())

def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()

def walk_rel(root: Path):
    items = {}
    for dp, dirs, files in os.walk(root):
        dp = Path(dp)
        for name in dirs + files:
            p = dp / name
            rel = str(p.relative_to(root))
            items[rel] = (os.lstat(p), p)
    return items

base_map = walk_rel(base_root)
final_map = walk_rel(final_root)

ALLOWED = {
    "lib/modules/6.12.112/mt76.ko",
    "lib/apk/db/installed",
    "lib/apk/db/scripts.tar.gz",
    "lib/apk/packages/ethtool.list",
    "etc/apk/world",
    "usr/sbin/ethtool",
    "etc/owrt-s4.conf",
    "etc/init.d/owrt-s4",
    "etc/rc.d/S98owrt-s4",
    "lib/upgrade/keep.d/owrt-s4",
}

changed = []
unexpected = []
unchanged_files = 0
for rel in sorted(set(base_map) | set(final_map)):
    in_b, in_f = rel in base_map, rel in final_map
    if in_b != in_f:
        ev = ("add" if in_f else "del", rel)
        (changed if rel in ALLOWED else unexpected).append(ev)
        continue
    st_b, p_b = base_map[rel]
    st_f, p_f = final_map[rel]
    if stat.S_ISDIR(st_b.st_mode) and stat.S_ISDIR(st_f.st_mode):
        continue
    same = (stat.S_IFMT(st_b.st_mode) == stat.S_IFMT(st_f.st_mode) and
            stat.S_IMODE(st_b.st_mode) == stat.S_IMODE(st_f.st_mode) and
            st_b.st_uid == st_f.st_uid and st_b.st_gid == st_f.st_gid)
    if same and stat.S_ISLNK(st_b.st_mode):
        same = (os.readlink(p_b) == os.readlink(p_f))
    elif same and stat.S_ISREG(st_b.st_mode):
        same = (sha(p_b) == sha(p_f))
    if not same:
        ev = ("mod", rel)
        (changed if rel in ALLOWED else unexpected).append(ev)
    elif stat.S_ISREG(st_b.st_mode):
        unchanged_files += 1

if unexpected:
    raise SystemExit(f"AUDIT FAILED! Unexpected file changes vs v0.3.3: {unexpected}")

# 1. Verify ALL 11 Rust binaries byte-for-byte vs native-25.12.6.json
rust_verified = {}
for name, info in sorted(spec["components"].items()):
    rel = info["path"].lstrip("/")
    actual = sha(final_root / rel)
    expected = info.get("reference_elf_sha256") or spec["dnsmasq_build"]["reference_elf_sha256"]
    assert actual == expected, f"Rust component {name} drift: {actual} != {expected}"
    rust_verified[name] = actual

# 2. Verify ALL 13 stock recovery copies + owrt-recover-c + wpad
for name, info in sorted(spec["components"].items()):
    rec = Path("usr/libexec/owrt-stock") / info["path"].lstrip("/")
    assert sha(final_root / rec) == info["stock_sha256"], f"Recovery drift: {rec}"
assert sha(final_root / "usr/sbin/owrt-recover-c") == sha(base_root / "usr/sbin/owrt-recover-c")
assert sha(final_root / "usr/sbin/wpad") == sha(base_root / "usr/sbin/wpad")

# 3. Verify mt76.ko matches newly compiled stock-ABI mt76.ko, and ALL other .ko modules match v0.3.3 byte-for-byte
ko_unchanged = 0
for rel, (st_f, p_f) in sorted(final_map.items()):
    if rel.startswith("lib/modules/6.12.112/") and rel.endswith(".ko") and stat.S_ISREG(st_f.st_mode):
        if rel == "lib/modules/6.12.112/mt76.ko":
            assert sha(p_f) == sha(Path(new_mt76)), "mt76.ko does not match freshly compiled APK!"
            assert sha(p_f) != sha(base_root / rel), "mt76.ko was not updated!"
        else:
            assert sha(p_f) == sha(base_root / rel), f"Unexpected .ko change: {rel}"
            ko_unchanged += 1

# 4. Verify default OFF boot state
assert "ENABLED=0" in (final_root / "etc/owrt-s4.conf").read_text()
assert (final_root / "etc/modules.d/mt7915e").read_text().strip() == "mt7915e"
assert (final_root / "usr/sbin/ethtool").is_file()
assert os.readlink(final_root / "etc/rc.d/S98owrt-s4") == "../init.d/owrt-s4"

# 5. Verify APK DB vermagic is 100% stock (f0a7348f...) and 0 PMU pins
apk_db = (final_root / "lib/apk/db/installed").read_text(errors="replace")
assert "c0eaaea5d55a1ae97019b75fd5cc2ed2" not in apk_db
assert apk_db.count(stock_vm) >= 54
world_diff = sorted(set((final_root / "etc/apk/world").read_text().splitlines()) - set((base_root / "etc/apk/world").read_text().splitlines()))
assert world_diff == ["ethtool"], f"Unexpected /etc/apk/world addition: {world_diff}"

manifest = {
    "schema": 1,
    "kind": "v0.3.3-stock-abi-mt76-amsdu-fix-candidate",
    "base_v033_image_sha256": "5b4e7511b228f97b477b875ebfca4c93117e84e450d5c0f5178725e8bab3b151",
    "stock_vermagic": stock_vm,
    "kernel_fit_identical_to_v033": True,
    "kernel_fit_sha256": sha(Path(kernel_bin)),
    "patched_mt76_ko_sha256": sha(Path(new_mt76)),
    "output_image": {
        "file": Path(out_img).name,
        "size": Path(out_img).stat().st_size,
        "sha256": sha(Path(out_img)),
    },
    "audit": {
        "pass": True,
        "unexpected_changes": 0,
        "unchanged_regular_files": unchanged_files,
        "ko_modules_unchanged_vs_v033": ko_unchanged,
        "ko_modules_changed": ["lib/modules/6.12.112/mt76.ko"],
        "allowed_changes": changed,
        "rust_eleven_components_verified": len(rust_verified),
        "stock_recovery_copies_verified": len(spec["components"]),
        "default_boot_s4_enabled": False,
        "ethtool_included": True,
        "world_added": world_diff,
    },
    "rust_binary_sha256": rust_verified,
}
Path(out_manifest).write_text(json.dumps(manifest, indent=2) + "\n")
print(json.dumps(manifest["audit"], indent=2))
AUDITPY

echo "==> [6/6] Write SHA256SUMS"
(cd "$OUT_DIR" && sha256sum "$(basename "$OUT_IMG")" > SHA256SUMS && cat SHA256SUMS)
echo "V033_MT76_AMSDU_CANDIDATE_OK: $OUT_IMG"
