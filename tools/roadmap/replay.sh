#!/usr/bin/env bash
# All inputs are local. Run only on an isolated unprivileged x86_64 CI worker.
set -euo pipefail
if (( $# != 3 || EUID == 0 )) || [[ -e /etc/openwrt_release || $(uname -m) != x86_64 ]]; then
    echo "usage: bash tools/roadmap/replay.sh INPUTS SDK NEW_OUTPUT" >&2
    exit 2
fi
cd "$(git rev-parse --show-toplevel)"
inputs=$(realpath -e "$1")
sdk=$(realpath -e "$2")
mkdir -m 700 -- "$3"
out=$(realpath -e "$3")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export TMPDIR="$tmp"
export CARGO_NET_OFFLINE=true
export STAGING_DIR="$sdk/staging_dir"
toolchain=$(realpath -e "$STAGING_DIR"/toolchain-*)
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$toolchain/bin/aarch64-openwrt-linux-musl-gcc"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER=$(command -v qemu-aarch64)
export CC_aarch64_unknown_linux_musl="$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"
export AR_aarch64_unknown_linux_musl="$toolchain/bin/aarch64-openwrt-linux-musl-ar"
[[ $(cargo -V) == *huacnlee/cargo* && $(rustc -V) == "rustc 1.100.1 "* ]]
[[ -z ${CARGO_TARGET_DIR-} && -z ${CARGO_PROFILE_RELEASE_OPT_LEVEL-} ]]
core=${BENCH_CPU:-$(python3 -Ic 'import os; print(min(os.sched_getaffinity(0)))')}
base=98ac07f5d60b0ca0d619a31575445569624ba326
t=aarch64-unknown-linux-musl
m=components/netifd/Cargo.toml
tool=tools/roadmap
v="$tmp/v041"
echo "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  $inputs/v041.bin" | sha256sum --check
tar -xOf "$inputs/v041.bin" sysupgrade-xiaomi_mi-router-ax3000t/root > "$tmp/v041.sq"
unsquashfs -processors 1 -no-xattrs -no-progress -excludes -d "$v" "$tmp/v041.sq" dev/console
mkdir "$tmp/old" "$tmp/libubox"
git archive "$base" components/{netifd,ubus,uci,platform} | tar -xf - -C "$tmp/old"
archive="$inputs/upstream/libubox-2026.06.19~7dd12784.tar.zst"
echo "82f1a83069c0636722fc1c57d567a21f8b14d14904c8bf10059d2a467edd2a10  $archive" | sha256sum --check
tar -xf "$archive" -C "$tmp/libubox" --strip-components=1
"$CC_aarch64_unknown_linux_musl" -O2 -Wall -Wextra -Werror -I"$tmp" "$tool/blob_oracle.c" -ldl -o "$tmp/blob_oracle"
cargo fmt --manifest-path "$m" -- --check
cargo clippy --locked --manifest-path "$m" --all-targets -- -D warnings
for arch in host "$t"; do
    args=()
    if [[ $arch != host ]]; then args=(--target "$arch"); fi
    cargo test --locked --manifest-path "$m" "${args[@]}" --bin netifd-rs -- proto_routes:: resolver:: route_ config_reload_touches
    cargo build --locked --manifest-path "$m" "${args[@]}" --release --example renew_routes --example profile --example wan_plan
done
h=components/netifd/target/release/examples
a=components/netifd/target/$t/release/examples
qemu-aarch64 "$a/renew_routes" --check >/dev/null
qemu-aarch64 "$a/profile" 1 resolver >/dev/null
python3 -IB "$tool/netifd_oracle.py" "$inputs/upstream" "$h" "$a" >"$out/keys.csv"
"$h/renew_routes" --alloc | cut -d, -f1,4-6 >"$out/allocation.csv"
taskset -c "$core" "$h/renew_routes" >"$out/routes.csv"
taskset -c "$core" "$h/profile" 1000 resolver >"$out/resolver.csv"

cargo build --release --locked --manifest-path components/uci/Cargo.toml --target "$t" --bin uci-rs
python3 -IB "$tool/s4.py" "$v" "components/uci/target/$t/release/uci-rs" >"$out/s4.csv"
sh "$tool/s4-defaults.sh" "$v" "components/uci/target/$t/release/uci-rs" >"$out/s4-defaults.log"
python3 -IB "$tool/wan.py" "$v" "$tmp/blob_oracle" "$h/wan_plan" "$a/wan_plan" >"$out/wan.csv"
python3 -IB "$tool/steering.py" "$v" >"$out/steering.csv"
node --permission --allow-fs-read="$v/www/luci-static/resources/view/status" \
    --allow-fs-read="$PWD/$tool/status.cjs" "$tool/status.cjs" "$v" >"$out/status.json"

# For size proxies only, give registry and checkout paths the same
# names in both builds. A random absolute path can change compressed size.
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="--remap-path-prefix=$tmp/old=/repo --remap-path-prefix=$PWD=/repo --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/registry"
cargo build --locked --release --target "$t" --manifest-path "$tmp/old/$m" --bin netifd-rs
cargo build --locked --release --target "$t" --manifest-path "$m" --example wan_plan
for level in s 3; do
    mkdir -p "$tmp/profile/$level"
    for package in netifd httpd rpcd dnsmasq; do
        CARGO_PROFILE_RELEASE_OPT_LEVEL="$level" cargo build --locked --release --target "$t" \
            --manifest-path "components/$package/Cargo.toml" --bin "$package-rs"
        cp -L "components/$package/target/$t/release/$package-rs" "$tmp/profile/$level/$package-rs"
    done
done
python3 -IB "$tool/size.py" "$v" "$tmp/old/components/netifd/target/$t/release/netifd-rs" \
    "$tmp/profile" "$a/wan_plan" >"$out/size.csv"
unset CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS
python3 -IB "$tool/entry.py" >"$out/entry.csv"
python3 -IB "$tool/cold.py" >"$out/log.csv"
python3 -IB "$tool/summarize.py" "$out" >"$out/summary.csv"
echo "Results: $out"
