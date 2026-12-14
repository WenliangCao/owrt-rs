#!/bin/sh
# Host coordination only. Never invoke a storage applet or guest script here.
set -eu
cd "$(dirname "$0")/../.."
: "${1:?usage: sh tools/fstools/check.sh /absolute/path/to/new-directory}" "${CC_arm:?}" "${STAGING_DIR_HOST:?}" "${STOCK_ROOT:?}" "${VERSIONS:?}"
: "${QEMU:?}" "${SQFS:?}" "${SQFSLIB:?}" "${FSTOOLS_DEB:?}"
: "${FSTOOLS_BLOCK2MTD:?}" "${FSTOOLS_SYSTEM:?}" "${FSTOOLS_ARMSR_ROOT:?}"
case "$1" in /*) out=$1;; *) echo "Use a fresh absolute report directory" >&2; exit 64;; esac
mkdir "$out"
export PYTHONDONTWRITEBYTECODE=1 CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$CC_arm"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$QEMU"
if [ -n "${CARGO_TARGET_DIR-}" ]; then
    echo "Do not override Cargo's cache" >&2
    exit 64
fi
printf '%s\n' "No host mount, installation, service, network or device action."
run() {
    label=$1
    shift
    echo "$label"
    if ! "$@" > "$out/$label.log" 2>&1; then
        tail -40 "$out/$label.log" >&2
        exit 1
    fi
}
serial() {
    if [ -n "${FSTOOLS_LOCK-}" ]; then
        flock "$FSTOOLS_LOCK" "$@"
    else
        "$@"
    fi
}
manifest=components/fstools/Cargo.toml
run fmt sh tools/cargo.sh fmt --manifest-path "$manifest" --all -- --check
run clippy serial sh tools/cargo.sh clippy --locked --all-targets --manifest-path "$manifest" -- -D warnings
run host serial sh tools/cargo.sh test --locked --manifest-path "$manifest"
run target serial sh tools/cargo.sh test --locked --manifest-path "$manifest" --target aarch64-unknown-linux-musl
run abi "$CC_arm" -Wall -Wextra -Werror -fsyntax-only tools/fstools/abi.c
run model python3 tools/fstools/model.py
run census python3 tools/fstools/census.py
cmp "$out/census.log" docs/reviews/native-fstools/functions.tsv
run build serial python3 tools/fstools/build.py "$out/release"
run failstop serial python3 tools/fstools/cuts.py "$out/release" --build
run profiles python3 tools/fstools/profiles.py "$out/release"
run stock python3 tools/fstools/guest.py
functional() {
    run native python3 tools/fstools/guest.py "$out/release/fstools-rs"
    run backends python3 tools/fstools/backends.py "$out/release/fstools-rs"
}
if [ "${FSTOOLS_PAIRED-}" = 1 ]; then
    # At most two independent correctness guests, never a timing pair.
    functional &
    first=$!
    run cuts python3 tools/fstools/cuts.py "$out/release" &
    second=$!
    failed=0
    wait "$first" || failed=1
    wait "$second" || failed=1
    [ "$failed" = 0 ] || exit 1
else
    functional
    run cuts python3 tools/fstools/cuts.py "$out/release"
fi
unset FSTOOLS_PAIRED
run cost python3 tools/fstools/cost.py "$out/release"
run evidence python3 tools/fstools/results.py "$out"
echo "Local evidence only: $out"
