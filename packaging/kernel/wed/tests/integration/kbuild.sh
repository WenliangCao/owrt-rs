#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Test Kbuild's if_changed cache with a previous successful object in place.
set -euo pipefail
root=$(realpath "$(dirname "$0")/../..")
guest=$(realpath "${1:?ARM64 guest kernel}")
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
cd "$out"
mkdir wed_rs
cp "$root"/{wed.mk,sections.lds} wed_rs/
cat > Makefile <<'RULES'
include $(src)/wed_rs/wed.mk
RULES
echo '#![no_std]' > wed_rs/lib.rs
build() {
    cargo -V | grep -F huacnlee/cargo || return 1
    make -s -C "$guest" ARCH=arm64 M="$out" "$@" wed_rs/core.o
}
build
cp wed_rs/.core.o.cmd saved
for failure in wed_rustc LD; do
    if build "$failure=false" > log 2>&1; then
        echo "Kbuild swallowed $failure error" >&2
        exit 1
    fi
    grep -q 'wed_rs/core.o.*Error' log
    cmp saved wed_rs/.core.o.cmd
    build
done
echo WED-KBUILD-PASS
