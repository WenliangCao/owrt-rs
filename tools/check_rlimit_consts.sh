#!/bin/sh
# Compare procd's complete RLIMIT_NAMES table with the selected headers.
# Usage: check_rlimit_consts.sh [rust src file] [cc with optional flags]
# Compile-only; see docs/CI_HEADERS.md for coverage and target selection.
set -eu
src=${1:-components/procd/src/sys.rs}
cc=${2:-cc}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/rlconst-XXXXXX")
trap 'rm -rf "$tmp"' 0
trap 'exit 1' HUP INT TERM

python3 - "$src" "$tmp/probe.c" "$tmp/count" <<'PY'
import pathlib
import re
import sys

try:
    text = pathlib.Path(sys.argv[1]).read_text()
    text = re.sub(r"/\*.*?\*/|//[^\n]*", "", text, flags=re.S)
    declarations = list(re.finditer(r"\bconst\s+RLIMIT_NAMES\b", text))
    if len(declarations) != 1:
        raise ValueError("expected exactly one RLIMIT_NAMES table")
    table = re.match(r"\s*:\s*&\s*\[\s*\(\s*&str\s*,\s*i32\s*\)\s*\]\s*=\s*&\s*\[(.*?)\]\s*;",
                     text[declarations[0].end():], flags=re.S)
    if not table:
        raise ValueError("unsupported RLIMIT_NAMES declaration")
    body = table[1].strip()
    assertions = []
    names = set()
    while body:
        row = re.match(r'\(\s*"([a-z][a-z0-9_]*)"\s*,\s*(0[xX][0-9a-fA-F_]+|[0-9][0-9_]*)(?:i32)?\s*,?\s*\)\s*(,|$)', body)
        if not row:
            raise ValueError(f"unparsed RLIMIT_NAMES entry: {body[:100]!r}")
        name, literal = row[1], row[2].replace("_", "")
        if name in names:
            raise ValueError(f"duplicate RLIMIT_NAMES entry: {name}")
        names.add(name)
        value = int(literal, 16 if literal.lower().startswith("0x") else 10)
        if value > 2147483647:
            raise ValueError(f"RLIMIT_{name.upper()}: value outside i32")
        macro = "RLIMIT_" + name.upper()
        assertions.append(f'_Static_assert({macro} == {value}, "{macro} mismatch");')
        body = body[row.end():].strip()
    if not assertions:
        raise ValueError("empty RLIMIT_NAMES table")
    pathlib.Path(sys.argv[2]).write_text('#include <sys/resource.h>\n' + "\n".join(assertions) + "\n")
    pathlib.Path(sys.argv[3]).write_text(str(len(assertions)))
except (OSError, ValueError) as error:
    sys.exit(str(error))
PY

# Intentional splitting permits a compiler command followed by flags.
# shellcheck disable=SC2086
if $cc -std=c11 -c -o "$tmp/probe.o" "$tmp/probe.c"; then
    echo "rlimit constants: $(cat "$tmp/count") match the selected headers"
else
    echo "rlimit constants: header mismatch, missing name, or compiler failure" >&2
    exit 1
fi
