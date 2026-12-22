#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# The normal product build. Fresh directory or the SAME source tree made by
# wed-tree.sh/compile-goal.sh above; never fall back to the public .6 image.
set -euo pipefail
export OWRT_KERNEL_BASE=25.12.7 TZ=UTC LC_ALL=C SOURCE_DATE_EPOCH=1797698925 RUSTUP_TOOLCHAIN=1.100.1
s=$(cd "$(dirname "$0")/../../.." && pwd -P); here=$s/tools/release/25.12.7
w=$(realpath -m "${OWRT_25127_WORK:?choose a new, private build directory outside the checkout}")
case "$w" in "$s"|"$s"/*|/) echo 'choose a separate private build directory' >&2; exit 2;; esac
[[ $(uname -m) == aarch64 && ${CI:-} == true ]] || { echo 'this release entry point runs only in isolated native ARM64 CI; never on the router' >&2; exit 2; }
# Same exact non-executable measured input is available from the source
# checkout after CI artifacts expire. A supplied offline copy must match.
test -z "$(git -C "$s" status --porcelain)"
sha=$(git -C "$s" rev-parse HEAD)
umask 022
mkdir -p "$w"; w=$(realpath "$w"); tree=$w/build/rust
frozen="$w/canonical-dns-pgo.profdata"
canonical=$(python3 "$here/frozen-pgo.py" "$s" "$frozen")
profile=$frozen
if [[ -n ${OWRT_PGO_PROFILE:-} || -n ${OWRT_PGO_SHA256:-} ]]; then
    [[ -n ${OWRT_PGO_PROFILE:-} && ${OWRT_PGO_SHA256:-} == "$canonical" ]]
    profile=$(realpath "$OWRT_PGO_PROFILE")
    echo "$canonical  $profile" | sha256sum --strict -c -
    cmp "$frozen" "$profile"
fi
export OWRT_PGO_SHA256=$canonical
[[ ! -e $w/result && ! -e $w/assembly && ! -e $w/programs && ! -e $w/dnsmasq ]]
if [[ ! -d $w/build ]]; then
    curl -fLsS --retry 3 https://downloads.openwrt.org/releases/25.12.7/targets/mediatek/filogic/config.buildinfo -o "$w/config.buildinfo"
    OWRT_PREPARE_ONLY=1 bash "$s/tools/release/wed-tree.sh" "$s" "$w/build" "$w/config.buildinfo"
fi
test "$(cat "$w/build/prepared-tree.path")" = "$tree"
test "$(cat "$w/build/prepared-tree.source")" = "$sha"
for goal in tools/install toolchain/install target/linux/compile package/kernel/mt76/compile package/compile package/install target/install; do
    receipt="$w/build/completed-${goal//\//-}.sha"
    if [[ -f $receipt ]]; then test "$(cat "$receipt")" = "$sha"
    else bash "$here/compile-goal.sh" "$w/build" "$goal"
    fi
done
export TOOLCHAIN; TOOLCHAIN=$(ls -d "$tree"/staging_dir/toolchain-aarch64_*_musl)
bash "$s/tools/release/programs.sh" "$s" "$w/programs"
bash "$s/tools/release/dnsmasq-pgo.sh" build use "$s" "$w/dnsmasq" "$profile"
install -m755 "$w/dnsmasq/dnsmasq-rs" "$w/programs/elf/"
echo "$(sha256sum "$w/programs/elf/dnsmasq-rs" | cut -c1-64)  dnsmasq-rs  dnsmasq  pgo:$OWRT_PGO_SHA256" >> "$w/programs/build.txt"
if [[ -z ${WASM_BINDGEN:-} ]]; then
    cargo install -q wasm-bindgen-cli --version 0.2.130 --locked --root "$w/bindgen"
    export WASM_BINDGEN=$w/bindgen/bin/wasm-bindgen
fi
bash "$here/assemble.sh" "$s" "$w/programs" "$tree" "$w/assembly"
mkdir -m 755 "$w/result"
cp "$w/assembly/"{*sysupgrade.bin,SHA256SUMS,owners.json,elf-dependencies.json,root-member.json} "$w/programs/build.txt" "$w/result/"
cp "$tree"/bin/targets/mediatek/filogic/*xiaomi_mi-router-ax3000t.manifest "$w/result/source-root.manifest"
cp "$w/build/original-luci-packages.log" "$w/result/original-luci-packages.sha256"
kernels=( "$tree"/build_dir/target-aarch64_*/linux-mediatek_filogic/linux-6.12.122 )
test "${#kernels[@]}" = 1
python3 "$here/kernel-scope.py" "${kernels[0]}" "$s/manifests/ax3000t-stock-openwrt-25.12.7/linux.tsv.gz" "$w/scope"
cp "$w/scope/"* "$w/result/"
printf 'Unpublished .7 candidate: %s\n' "$w/result"
