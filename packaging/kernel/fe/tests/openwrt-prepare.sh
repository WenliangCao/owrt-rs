#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Isolated validation of source preparation and arm identity, not a build.
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# != 1 && ($# != 2 || $2 != --stub-stage) ]]; then
    echo "usage: $0 openwrt-981c978e.tar.gz [--stub-stage]" >&2
    exit 2
fi
input=$(realpath "$1")
tmp=$(mktemp -d -- "${TMPDIR:-/dev/shm}/fe-prepare-test.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
prepare=$here/../openwrt/prepare.sh
if [[ ${2:-} == --stub-stage ]]; then
    mkdir -p "$tmp/fixture/fe/src" "$tmp/fixture/mt76/patches"
    cp -R "$here/../openwrt" "$tmp/fixture/fe/openwrt"
    cp "$here"/../../mt76/patches/910-* "$tmp/fixture/mt76/patches/"
    # Test-only fixtures. This option never stages or builds a Linux tree.
    for f in fe.c fe.h fe.mk fe.sha256 fe.lds imports.awk wed-consumer.patch wed-order.patch src/lib.rs; do
        printf 'fixture for %s\n' "$f" > "$tmp/fixture/fe/$f"
    done
    printf '#!/bin/sh\nexit 88\n' > "$tmp/fixture/fe/stage.sh"
    chmod +x "$tmp/fixture/fe/stage.sh"
    prepare=$tmp/fixture/fe/openwrt/prepare.sh
fi

export SDK=1 IB=1 ARCH=invalid CROSS_COMPILE=invalid STAGING_DIR=invalid
"$prepare" "$input" "$tmp/c" c
"$prepare" "$input" "$tmp/rust" rust
cmp "$tmp/c/.config" "$tmp/rust/.config"

board=target/linux/mediatek
dts=$board/dts/mt7981b-xiaomi-mi-router-ax3000t.dts
cmp "$tmp/c/$dts" "$tmp/rust/$dts"
cmp "$tmp/c/include/kernel.mk" "$tmp/rust/include/kernel.mk"
cmp "$tmp/c/package/kernel/mt76/Makefile" "$tmp/rust/package/kernel/mt76/Makefile"
test ! -e "$tmp/c/$board/owrt-fe"
test -z "$(grep -F owrt-fe "$tmp/c/$board/Makefile" || true)"
grep -qxF 'include $(TOPDIR)/target/linux/mediatek/owrt-fe/build.inc' "$tmp/rust/$board/Makefile"
(
    cd "$tmp/rust/$board/owrt-fe"
    sha256sum --strict -c MANIFEST
    test "$(find . -type f | wc -l)" = "$(( $(wc -l < MANIFEST) + 1 ))"
    cp MANIFEST "$tmp/manifest"
    printf 'tamper\n' >> src/lib.rs
    if sha256sum --strict --quiet -c "$tmp/manifest"; then
        echo 'tampered Rust input accepted' >&2
        exit 1
    fi
)
if "$prepare" "$input" "$tmp/c" rust; then
    echo 'existing output accepted' >&2
    exit 1
fi
ln -s "$tmp/does-not-exist" "$tmp/symlink"
if "$prepare" "$input" "$tmp/symlink" c; then
    echo 'dangling symlink accepted' >&2
    exit 1
fi
printf 'unexpected archive\n' > "$tmp/unverified.tar.gz"
if "$prepare" "$tmp/unverified.tar.gz" "$tmp/unverified" c; then
    echo 'unverified archive accepted' >&2
    exit 1
fi
if "$tmp/c/make-ax3000t" defconfig OWRT_FE=rust; then
    echo 'C source wrapper accepted Rust driver selector' >&2
    exit 1
fi
printf 'PASS: paired defconfig, identical board inputs, Rust payload/manifest and four negative gates%s\n' "${2:+ (test-only staged payload)}"
