#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
linux=$(cd "${1:?supply patched OpenWrt 25.12.6 linux-6.12.112 source}" && pwd)
if [ -n "${2-}" ]; then
    WO_IMAGE=$(realpath "$2")
    export WO_IMAGE
    printf '%s  %s\n' 2d69d4cb56d4808727e8ab1bf9a9abfc61657f9803c284bf39017f1872af9dd1 "$WO_IMAGE" | sha256sum -c -
fi
case ${3-} in
    '') set -- ;;
    --rust-asan) set -- -Zsanitizer=address ;;
    *) echo 'Unexpected argument' >&2; exit 2 ;;
esac
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
mtk=$linux/drivers/net/ethernet/mediatek
(cd "$mtk" && sha256sum -c - <<'DIGEST'
1604be736b380a895aa32797fb497c9e41ae0136fc1aca942946c10a7849469b  mtk_wed_mcu.c
fbb0ab4c28c6a60c2672d523bf973a23cd907b6f5329ec51739c282113c7d7e1  mtk_wed_wo.h
8ca5b0b7ac768ca227e33e3a21ea30396bb8f3f4d5a6ef94a91f4473e87e36ee  mtk_wed_wo.c
DIGEST
)
(cd "$linux" && sha256sum -c - <<'DIGEST'
4abd4da5c5950c88ed55089e4a983e1160d8e5405123a277181b0aa7d321f11e  include/linux/soc/mediatek/mtk_wed.h
DIGEST
)
# Keep the original queue handling, firmware loading, IRQ/tasklet, skb and MCU
# code intact. The Linux API shim exercises the production C bridge too.
sed '/^#include /d' "$mtk/mtk_wed_wo.h" > "$out/wo.h"
sed -n '/^enum mtk_wed_wo_cmd {/,/^};/p; /^struct mtk_wed_wo_rx_stats {/,/^};/p' \
    "$linux/include/linux/soc/mediatek/mtk_wed.h" > "$out/public.h"
sed '/^#include /d' "$mtk/mtk_wed_mcu.c" "$mtk/mtk_wed_wo.c" > "$out/upstream.inc"
sed '/^#include /d' ../bridge.c > "$out/bridge.inc"
verify_cargo() {
    version=$(cargo -V)
    printf '%s\n' "$version"
    case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
}
verify_cargo
rustc --edition=2024 --test -Dwarnings protocol.rs -o "$out/protocol"
verify_cargo
if [ -n "${WO_IMAGES-}" ]; then
    "$out/protocol" --include-ignored
elif [ -n "${WO_IMAGE-}" ]; then
    "$out/protocol" --include-ignored --skip shared_data_and_per_radio_windows
else
    "$out/protocol"
fi
verify_cargo
rustc --edition=2024 --crate-type=lib --emit=obj -Dwarnings -C panic=abort -C opt-level=2 \
    "$@" wrapper.rs -o "$out/wo.o"
cc -std=gnu11 -O2 -Wall -Werror -pthread -I"$out" -I.. -fsanitize=address,undefined \
    -fno-sanitize-recover=all -fno-omit-frame-pointer fixture.c "$out/wo.o" -o "$out/check"
run_fixture() {
    verify_cargo
    "$out/check" "$@"
}
run_fixture
if [ -n "${WO_IMAGE-}" ]; then
    run_fixture 7981 0 "$WO_IMAGE"
fi
if [ -n "${WO_IMAGES-}" ]; then
    for soc in 7986 7988; do
        first=$WO_IMAGES/mt${soc}_wo_0.bin
        second=$WO_IMAGES/mt${soc}_wo_1.bin
        run_fixture "$soc" 0 "$first" "$second"
        run_fixture "$soc" 1 "$second" "$first"
    done
    run_fixture 7988 2 "$WO_IMAGES/mt7988_wo_1.bin"
fi
