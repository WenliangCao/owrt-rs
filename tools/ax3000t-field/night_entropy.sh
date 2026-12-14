#!/bin/sh
set -eu
# Execute from a disposable source export, without the host home or agent sockets.
timeout 180 bwrap --unshare-all --die-with-parent --clearenv --ro-bind /usr /usr \
 --symlink /usr/bin/gcc /etc/alternatives/cc --symlink usr/lib /lib --symlink usr/bin /bin --dev /dev --proc /proc --tmpfs /tmp \
 --ro-bind "$HOME/.cargo/bin" /sandbox/.cargo/bin --ro-bind "$HOME/.rustup" /sandbox/.rustup \
 --ro-bind "$HOME/.cargo/registry" /sandbox/.cargo/registry --bind "$PWD" /src --chdir /src \
 --setenv RUSTUP_TOOLCHAIN 1.100.1 --setenv HOME /sandbox --setenv PATH /sandbox/.cargo/bin:/usr/bin:/bin /bin/sh -ec '
 for f in --no-default-features --all-features; do
   cargo -V | grep -F huacnlee/cargo
   cargo test --locked --offline --manifest-path components/entropy/Cargo.toml "$f"
 done'
