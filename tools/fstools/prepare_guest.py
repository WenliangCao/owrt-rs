#!/usr/bin/env python3
"""Offline guest preparation, no kernel install or host module loading.
Inputs must be in INPUT. OUTPUT must be a fresh directory. See the review
for signed Debian package indexes and the matching upstream source URL.
"""
import hashlib
from pathlib import Path
import platform
import shutil
import subprocess as sp
import sys
import tempfile

FILES = {
    "linux-image-6.12.117+deb13-arm64_6.12.117-1_arm64.deb":
        "73805585385c78e048e63fdfba66da36bab724c2cdebd96a3055a8a4f1ae287a",
    "linux-headers-6.12.117+deb13-arm64_6.12.117-1_arm64.deb":
        "6e6637e1a67f50ff832900053ab25111bc971e18d630c9f60924d9dcbd59153f",
    "linux-headers-6.12.117+deb13-common_6.12.117-1_all.deb":
        "ac1203a8778a01e09c0ef94d87a3607672c0fc3d5369540c3f1580269b277611",
    "block2mtd.c": "46604ad4906d19cb5536e816ed24862028784f22bb50f76d46d8539166b55c73",
}


if platform.machine() == "aarch64":
    FILES["linux-kbuild-6.12.117+deb13_6.12.117-1_arm64.deb"] = (
        "82e3390baabc27c129af55f3c0ee8a14f835a835a777082db1faaaf74af5d14c")
else:
    FILES["linux-kbuild-6.12.117+deb13_6.12.117-1_amd64.deb"] = (
        "821ae105a5e2d04c68ddc1a446b8b3554cb4e4581bf009c4165f94612047e3eb")


def main(inputs, output, cc):
    for name, sha in FILES.items():
        with (inputs / name).open("rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != sha:
                raise ValueError(f"unrecognized fixture: {name}")
    if not str(cc).endswith("-gcc"):
        raise ValueError("use a qualified ARM64 compiler with an explicit prefix")
    output.mkdir()
    with tempfile.TemporaryDirectory(dir=output) as temp:
        work = Path(temp)
        for name in FILES:
            if name.startswith("linux-image"):
                sp.run(["dpkg-deb", "-x", inputs / name, output], check=True)
            elif name.endswith(".deb"):
                sp.run(["dpkg-deb", "-x", inputs / name, work], check=True)
        headers, = work.glob("usr/src/linux-headers-*-arm64")
        makefile = headers / "Makefile"
        makefile.write_text(makefile.read_text().replace("/usr/src/", str(work / "usr/src") + "/"))
        module = work / "module"
        module.mkdir()
        shutil.copyfile(inputs / "block2mtd.c", module / "block2mtd.c")
        (module / "Makefile").write_text("obj-m = block2mtd.o\n")
        cross = str(cc)[:-3]
        sp.run(["make", "-C", headers, "ARCH=arm64", "CROSS_COMPILE=" + cross,
                f"CC={cc}", "LD=" + cross + "ld.bfd", "OBJCOPY=" + cross + "objcopy",
                "OBJDUMP=" + cross + "objdump", "NM=" + cross + "nm",
                "CONFIG_DEBUG_INFO_BTF_MODULES=", "M=" + str(module), "modules"], check=True)
        shutil.copyfile(module / "block2mtd.ko", output / "block2mtd.ko")


if __name__ == "__main__":
    main(*(Path(s).absolute() for s in sys.argv[1:]))
