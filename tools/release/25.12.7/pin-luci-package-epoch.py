#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Avoid a checkout-clock dependency in the selected LuCI package recipes."""
from pathlib import Path
import hashlib
import subprocess
import sys

FEED = '4574ce50db23612dffab7edd4ea2c3ac4bdc72c6'
EPOCH = '1797530777'
RECIPES = ('luci-app-attendedsysupgrade luci-app-firewall luci-app-package-manager '
           'luci-base luci-lib-uqr luci-mod-network luci-mod-status luci-mod-system '
           'luci-proto-ipv6 luci-proto-ppp luci-theme-bootstrap')
ORIGINAL = {
    'include/package.mk': '9a81710d0ebd8438107af4ab71e1dd1cc5059d7df9edbc91d65ce056c25dd39f',
    'include/package-defaults.mk': 'cdb9a02ff1f3fe6e867fb9dcdc109ee93632b72be92e02e7b70f542e400ff710',
    'include/package-pack.mk': 'a73ad58c38b23237ca6f3ebeed685c2366bba97a445f7219c87735970d465299',
    'feeds/luci/luci.mk': '9716c9a7a1c276b867df5887558e2b63b78f7d3695915adb7fcd0a7f0182ed0d',
}


def pin(tree):
    for rel, digest in ORIGINAL.items():
        if hashlib.sha256((tree/rel).read_bytes()).hexdigest() != digest:
            raise ValueError(f'unexpected release source: {rel}')
    feed = tree/'feeds/luci'
    version = subprocess.check_output(
        ['git', '-C', str(feed), 'show', '-s', '--format=%H %ct', 'HEAD'],
        text=True).strip()
    if version != FEED+' '+EPOCH:
        raise ValueError('wrong LuCI checkout')
    # Preserve the SDK packer, metadata options, regular file contents,
    # package version computation and normal apk trust. Upstream exports
    # this make variable to the package target. The eleven recipes own
    # fifteen non-metapackages in this profile, including four translations.
    path = feed/'luci.mk'
    src = path.read_text()
    anchor = 'include $(INCLUDE_DIR)/package.mk\n'
    if src.count(anchor) != 1:
        raise ValueError('unexpected LuCI package include')
    stanza = (f'\n# Release tar + fresh Git feed: derive package time from the pinned LuCI source.\n'
              f'ifneq ($(filter {RECIPES},$(PKG_NAME)),)\n'
              f'  PKG_SOURCE_DATE_EPOCH = $(if $(DUMP),,{EPOCH})\n'
              'endif\n')
    path.write_text(src.replace(anchor, anchor+stanza))


if __name__ == '__main__':
    pin(Path(sys.argv[1]).resolve())
