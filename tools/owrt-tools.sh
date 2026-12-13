#!/bin/sh
# Build the host tool with the shared Cargo adapter. Keep the caller's cwd
# and environment for the command itself, including any frozen product build.
set -eu
repo=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
bin=$(
    CDPATH= cd -- "$repo" || exit 1
    unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET \
        RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC_WRAPPER \
        CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR \
        CARGO_BUILD_BUILD_DIR || exit 1
    # A pipeline would report the parser's status even if Cargo failed after
    # emitting an artifact. Consume Cargo's output only after a successful exit.
    messages=$(sh tools/cargo.sh build --release --locked --quiet --bin owrt-tools \
        --manifest-path "$repo/tools/owrt-tools/Cargo.toml" \
        --message-format=json-render-diagnostics) || exit "$?"
    printf '%s\n' "$messages" | python3 -I -c '
import json
import sys

paths = set()
for line in sys.stdin:
    message = json.loads(line)
    target = message.get("target", {})
    if (message.get("reason") == "compiler-artifact" and target.get("name") == "owrt-tools"
            and "bin" in target.get("kind", []) and message.get("executable")):
        path = message["executable"]
        if not path.startswith("/") or any(c in path for c in "\r\n\0"):
            sys.exit("owrt-tools: invalid executable path")
        paths.add(path)
if len(paths) != 1:
    sys.exit("owrt-tools: expected exactly one host executable")
print(paths.pop())
'
) || exit "$?"
[ -f "$bin" ] && [ -x "$bin" ] || { echo 'owrt-tools: unusable executable' >&2; exit 1; }
if [ "${1:-}" = --path ]; then
    printf '%s\n' "$bin"
    exit 0
fi
exec "$bin" "$@"
