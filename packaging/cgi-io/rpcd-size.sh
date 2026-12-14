#!/bin/sh
# Size-only sensitivity check. Does not start an RPC service or touch a target.
# Run from the repository root with the same SDK as compare.py.
set -eu
: "${SDK:?set SDK to the Filogic staging_dir}"
: "${CARGO_HOME:?use the same Cargo registry as compare.py}"
cargo -V | grep -qF huacnlee/cargo || { echo "wrong cargo" >&2; exit 1; }
scratch=$(mktemp -d /tmp/cgi-rpcd-XXXXXXXX)
trap 'rm -rf -- "$scratch"' EXIT
CC=$(realpath "$SDK"/toolchain-aarch64*)/bin/aarch64-openwrt-linux-musl
export STAGING_DIR="$SDK" CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
export CC_aarch64_unknown_linux_musl="$CC-gcc" AR_aarch64_unknown_linux_musl="$CC-ar"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$CC-gcc"
export CARGO_PROFILE_RELEASE_PANIC=abort
export RUSTFLAGS="-Dwarnings --remap-path-prefix=$scratch/before=/build --remap-path-prefix=$scratch/after=/build --remap-path-prefix=$CARGO_HOME=/cargo -Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs"
for label in before after; do
  rev=6254af6a83417186080ee5703ff1077645548ad6
  if [ "$label" = after ]; then rev=HEAD; fi
  mkdir "$scratch/$label"
  git archive "$rev" components/ubus components/platform components/uci components/rpcd | tar -xf - -C "$scratch/$label"
  src="$scratch/$label/components/rpcd"
  sh tools/cargo.sh build --locked --release --manifest-path "$src/Cargo.toml"
  elf="$src/target/$CARGO_BUILD_TARGET/release/rpcd-rs"
  printf "%s %s %s\n" "$label" "$(stat -c %s "$elf")" "$(sha256sum "$elf" | cut -d' ' -f1)"
done
