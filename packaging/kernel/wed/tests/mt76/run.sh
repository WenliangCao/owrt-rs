#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Oracle or CI. Needs cc, liburcu-dev, ASan and UBSan. Write only under mktemp.
set -eu
linux=$(cd "${1:?OpenWrt Linux 6.12.112 tree}" && pwd)
mt=$(cd "${2:?OpenWrt mt76 tree before patch 920}" && pwd)
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
mkdir -p "$out/tools/testing/radix-tree"
radix=$out/tools/testing/radix-tree
# Linux's own userspace IDR build uses relative includes from these paths.
for path in include lib tools/include tools/lib; do
    ln -s "$linux/$path" "$out/$path"
done
cp -R "$linux/tools/testing/shared" "$out/tools/testing/"
cp "$linux/tools/testing/radix-tree/Makefile" "$linux/tools/testing/radix-tree/test.h" "$radix/"
cp fixture.c fixture.h "$radix/"
cp -R "$mt" "$out/candidate"
for patch in ../../mt76/920-*.patch ../../mt76/921-*.patch; do
    patch --quiet --batch -d "$out/candidate" --fuzz=0 -p1 < "$patch"
done
cp -R "$out/candidate" "$out/direct"
for patch in ../../mt76/optional/922-*.patch; do
    patch --quiet --batch -d "$out/direct" --fuzz=0 -p1 < "$patch"
done
cat >>"$radix/Makefile" <<'EOF'

fixture.o: fixture.c types.h rx.h $(SHARED_DEPS)
fixture: fixture.o $(SHARED_OFILES)
EOF
for mode in baseline candidate direct; do
    src=$mt
    if [ "$mode" != baseline ]; then src=$out/$mode; fi
    python3 extract.py "$linux" "$mt" "$src" "$radix"
    make -s -C "$radix" SHIFT=6 -j2 fixture >"$out/build" 2>&1 || {
        cat "$out/build" >&2
        exit 1
    }
    UBSAN_OPTIONS=halt_on_error=1 "$radix/fixture" >"$out/$mode.trace"
done
cmp "$out/baseline.trace" "$out/candidate.trace"
cmp "$out/baseline.trace" "$out/direct.trace"
printf 'mt76 RX baseline vs cleanup vs direct fragments passed with Linux IDR, ASan and UBSan\n'
