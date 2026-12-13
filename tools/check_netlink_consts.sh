#!/bin/sh
# Compare selected netifd constants with the compiler's Linux UAPI headers.
# Usage: check_netlink_consts.sh [rust src dir] [cc with optional flags]
# Compile-only: a target cross compiler works without executing target code.
# Coverage and limitations: docs/CI_HEADERS.md.
set -eu
src=${1:-components/netifd/src}
cc=${2:-cc}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/nlconst-XXXXXX")
trap 'rm -rf "$tmp"' 0
trap 'exit 1' HUP INT TERM

python3 - "$src" "$tmp/probe.c" "$tmp/count" <<'PY'
import ast
import pathlib
import re
import sys

prefixes = (
    "RTM_", "IFLA_", "IFA_", "RTA_", "RTAX_", "RT_TABLE_", "RT_SCOPE_",
    "RTN_", "RTPROT_", "RTNH_F_", "IFF_", "NLM_F_", "NLMSG_", "NLA_",
    "AF_", "RTNLGRP_", "NDA_", "NUD_", "NTF_", "FRA_", "FR_ACT_",
    "SIOC", "ETHTOOL_", "ETH_", "DUPLEX_", "SPEED_",
)


def number(node):
    if isinstance(node, ast.Constant) and type(node.value) is int:
        return node.value
    if isinstance(node, ast.BinOp) and isinstance(node.op, (ast.BitOr, ast.LShift)):
        left, right = number(node.left), number(node.right)
        if isinstance(node.op, ast.BitOr):
            return left | right
        if not 0 <= right < 64:
            raise ValueError("shift must be in 0..63")
        return left << right
    raise ValueError("expected integer literals, |, <<, parentheses, or unsigned ::MAX")


try:
    assertions = []
    for filename in ("netlink.rs", "sys.rs", "ethtool.rs"):
        path = pathlib.Path(sys.argv[1]) / filename
        text = path.read_text()
        text = re.sub(r"/\*.*?\*/|//[^\n]*", "", text, flags=re.S)
        declarations = list(re.finditer(
            r"\bconst\s+([A-Z][A-Z0-9_]*)\b", text))
        count = 0
        for declaration in declarations:
            name = declaration[1]
            if not name.startswith(prefixes):
                continue
            body = re.match(r"\s*:\s*(u8|u16|u32|u64|usize)\s*=\s*([^;]+);",
                            text[declaration.end():])
            if not body:
                raise ValueError(f"{path}: unsupported declaration for {name}")
            expression = re.sub(r"\bu(8|16|32|64)::MAX\b",
                                lambda m: str((1 << int(m[1])) - 1), body[2])
            expression = re.sub(r"\b(0[xX][0-9a-fA-F_]+|0[bB][01_]+|0[oO][0-7_]+|[0-9][0-9_]*)(?:u8|u16|u32|u64|usize)\b",
                                r"\1", expression)
            try:
                value = number(ast.parse(expression.strip(), mode="eval").body)
            except (SyntaxError, ValueError) as error:
                raise ValueError(f"{path}: {name}: {error}") from error
            bits = 64 if body[1] == "usize" else int(body[1][1:])
            if not 0 <= value < 1 << bits:
                raise ValueError(f"{path}: {name}: value outside {body[1]}")
            # Linux defines this u32 sentinel as the signed C literal -1.
            header = f"(uint32_t){name}" if name == "SPEED_UNKNOWN" else name
            assertions.append(f'_Static_assert((uint64_t)({header}) == UINT64_C({value}), "{name} mismatch");')
            count += 1
        if not count:
            raise ValueError(f"{path}: no selected constants found")
    headers = ("stdint.h", "linux/netlink.h", "linux/rtnetlink.h", "linux/if_link.h",
               "linux/if_addr.h", "linux/if.h", "linux/neighbour.h", "linux/fib_rules.h",
               "linux/sockios.h", "linux/ethtool.h", "sys/socket.h")
    pathlib.Path(sys.argv[2]).write_text(
        "".join(f"#include <{header}>\n" for header in headers) + "\n".join(assertions) + "\n")
    pathlib.Path(sys.argv[3]).write_text(str(len(assertions)))
except (OSError, ValueError) as error:
    sys.exit(str(error))
PY

# Intentional splitting permits a compiler command followed by flags.
# shellcheck disable=SC2086
if $cc -std=c11 -c -o "$tmp/probe.o" "$tmp/probe.c"; then
    echo "netlink constants: $(cat "$tmp/count") match the selected headers"
else
    echo "netlink constants: header mismatch, missing name, or compiler failure" >&2
    exit 1
fi
