#!/bin/sh
# Verify libiwinfo's actual public record ABI on native ARM, without a radio.
set -eu
test "$(uname -m)" = aarch64
t=$(mktemp -d)
trap 'rm -rf -- "$t"' EXIT
curl -fLsS --retry 3 https://raw.githubusercontent.com/openwrt/iwinfo/fddb86425d7ac61b7366a43236647ab7756768cc/include/iwinfo.h -o "$t/source.h"
echo "5010e8f903074750e3435fb266cb6c1dc7f6417b4ebf9e6affccccfa882c7f73  $t/source.h" | sha256sum --strict -c -
# Only omit the final header of utility functions which require package build
# dependencies. No type declarations, macros, member definitions are edited.
test "$(grep -c '^#include "iwinfo/utils.h"$' "$t/source.h")" = 1
sed '/^#include "iwinfo\/utils.h"$/d' "$t/source.h" > "$t/iwinfo.h"
cat > "$t/verify.c" <<'C'
#include "iwinfo.h"
_Static_assert(IWINFO_BUFSIZE == 24576, "buffer size");
_Static_assert(sizeof(struct iwinfo_scanlist_entry) == 76, "C ABI record");
_Static_assert(IWINFO_BUFSIZE / sizeof(struct iwinfo_scanlist_entry) == 323, "table limit");
int main(void) { puts("libiwinfo: actual .7 ARM public header: 24576 bytes, 76-byte records, 323 entries"); }
C
cc -std=gnu11 -Wall -Wextra -Werror "$t/verify.c" -o "$t/verify"
"$t/verify"
