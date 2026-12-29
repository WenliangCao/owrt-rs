#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Configuration must survive real, upstream `make defconfig` before compiling."""
from pathlib import Path
import sys
wanted,config=(set(Path(f).read_text().splitlines()) for f in sys.argv[1:])
langs={'CONFIG_PACKAGE_luci-i18n-'+domain+'-zh-cn=y' for domain in ('base','firewall','package-manager','attendedsysupgrade')}
if 'CONFIG_LUCI_LANG_zh_Hans=y' not in wanted or not langs<=wanted:
    raise SystemExit('Product must preserve the published four Simplified Chinese application domains')
required={a for a in wanted if a.startswith('CONFIG_') and a.endswith('=y')}
if not required<=config:raise SystemExit('Kconfig discarded release selections: '+', '.join(sorted(required-config)))
actual={a for a in config if a.startswith('CONFIG_PACKAGE_luci-i18n-') and a.endswith('=y')}
if actual!=langs:raise SystemExit('Unexpected installed locale set: '+str(sorted(actual^langs)))
if 'CONFIG_PACKAGE_wpad-basic-mbedtls=y' in config:raise SystemExit('Wrong wpad variant selected')
print(f'Actual normalized .config: {len(required)} requested selectors retained, 4/4 source-built zh-cn domains and no extra locale')
