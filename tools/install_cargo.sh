#!/bin/sh
# Install the checksum-pinned Cargo fork after rustup installs the compiler.
set -eu
# x86_64 builds the eleven-program release; aarch64 builds v0.5 (tools/release).
case "$(uname -s) $(uname -m)" in
    'Linux x86_64') arch=x86_64 sum=681505dec73335d593da1ae4e0492423344799757ef505193233f68b3bc6e103 ;;
    'Linux aarch64') arch=aarch64 sum=8d7c1faed104151b272fbf1b9b637a3902daf074c9d2017d3ff5d2beb7f43ca9 ;;
    *) echo 'canonical Cargo installer requires x86_64 or aarch64 Linux' >&2; exit 1 ;;
esac
temporary=$(mktemp -d)
trap 'rm -rf -- "$temporary"' EXIT HUP INT TERM
curl --fail --silent --show-error --location \
    https://github.com/huacnlee/cargo/releases/download/v0.103.0-1/cargo-0.103.0-1-$arch-unknown-linux-gnu.tar.gz \
    --output "$temporary/cargo.tar.gz"
echo "$sum  $temporary/cargo.tar.gz" | sha256sum --check --strict
tar -xzf "$temporary/cargo.tar.gz" -C "$temporary"
mkdir -p "$HOME/.local/bin"
install -m 755 "$temporary/cargo" "$HOME/.local/bin/cargo"
if [ -n "${GITHUB_PATH:-}" ]; then
    echo "$HOME/.local/bin" >> "$GITHUB_PATH"
fi
"$HOME/.local/bin/cargo" -V | grep -F 'huacnlee/cargo 0.103.0-1'
