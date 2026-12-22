#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Map the actual stock-root package names (including library ABI suffixes) to Kconfig."""
import csv
from pathlib import Path
import re
import sys

repo, tree = map(Path, sys.argv[1:])
with (repo / 'manifests/ax3000t-stock-openwrt-25.12.7/packages.tsv').open() as source:
    names = {row['package'] for row in csv.DictReader(source, delimiter='\t') if row['25.12.7'] != '-'}
assert len(names) == 159
# These are the six extra stock components installed by the public project
# firmware. Never regress to basic wpad or copy .6 binaries/translations.
names.remove('wpad-basic-mbedtls')
# kernel is emitted automatically by package/kernel/linux, not a Kconfig choice.
names.remove('kernel')
names.update(('wpad-mbedtls', 'ethtool', *('luci-i18n-' + target + '-zh-cn'
                                           for target in ('base','firewall','package-manager','attendedsysupgrade'))))
meta = (tree / 'tmp/.packageinfo').read_text()
available = {}
for block in re.split(r'^Package: ', meta, flags=re.M)[1:]:
    name, rest = block.split('\n', 1)
    # Package-info also contains embedded descriptions; stop before the body.
    fields = rest.split('Description:', 1)[0]
    abi = re.search(r'^ABI-Version: (.+)$', fields, re.M)
    available[name] = name
    if abi:
        # OpenWrt inserts '-' only if the unversioned package ends in a digit.
        suffix = abi.group(1).strip()
        available[name + ('-' if name[-1].isdigit() else '') + suffix] = name
missing = names - available.keys()
if missing:
    sys.exit('No exact Kconfig source for: ' + ', '.join(sorted(missing)))
# LuCI translation packages are HIDDEN. Their normalized tristate is
# controlled by LUCI_LANG_zh_Hans; a typed CONFIG_PACKAGE_...=y alone
# is intentionally discarded by Kconfig. The pinned feed has precisely
# four zh_Hans domains among this installed profile's LuCI packages.
print('CONFIG_LUCI_LANG_zh_Hans=y')
print('# CONFIG_PACKAGE_wpad-basic-mbedtls is not set')
for name in sorted(names):
    print(f'CONFIG_PACKAGE_{available[name]}=y')
