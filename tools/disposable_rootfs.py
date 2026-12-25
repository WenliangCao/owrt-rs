# SPDX-License-Identifier: GPL-2.0-only
"""Copy unpacked OpenWrt roots without opening devices as regular files."""
import subprocess
from pathlib import Path


def copy_rootfs(source: Path, destination: Path) -> None:
    # A privileged unsquashfs preserves dev/console (char 5:1). copytree
    # opens the host console and can block. cp -a also preserves ownership.
    if destination.exists() or destination.is_symlink():
        raise FileExistsError(destination)
    # Resolve only the top-level link. Otherwise editing the "copy" would
    # also modify the shared reference tree.
    subprocess.run(["cp", "-a", "--", source.resolve(strict=True), destination], check=True)
