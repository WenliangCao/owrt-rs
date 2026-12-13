"""Replay a successful SDK install that would silently ignore a failed fetch."""
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from images import ADD, ROOT, digest, guarded_apk, install, inventory, reference, require


def check(published, host, archive):
    reference(published)
    # This counterfactual relies on this SDK's external wget, not libcurl.
    require(digest(host / "bin/.apk.bin") ==
            "333ac1a66c2d616bedbb3bdf8d1d80fdf4e19f8512e0f4241bf8e865dd710930", "unexpected apk")
    require(digest(host / "bin/apk") ==
            "4081b87131cf08cd7203ff81a3793d22e24ab84e8c714b5cd2fb4edf5a7fa9c3", "unexpected wrapper")
    require(archive.is_file() and archive.name == "owrt-control-plane-0.4.1-r902.apk", "use --packages")
    with tempfile.TemporaryDirectory(prefix="validation-feed-", dir=ROOT.parent) as tmp:
        fixture, old, new = (Path(tmp) / name for name in ("fixture", "old", "new"))
        sp.run(["cp", "-a", published, fixture], check=True)
        (fixture / "etc/apk/repositories.d/distfeeds.list").write_text("https://offline.invalid/packages.adb\n")
        sp.run(["cp", "-a", fixture, old], check=True)
        try:
            # Remove only the repository override; keep the recording stub.
            guarded_apk(host, old, *ADD, archive)
        except ValueError as error:
            if str(error) != "apk attempted 1 download(s), exit status 0":
                raise
            print(f"detected: {error}")
        else:
            raise ValueError("the downloader negative control was not detected")
        info = guarded_apk(host, old, "info", "--who-owns", "/sbin/validate_data")
        require("owned by owrt-control-plane-0.4.1-r902" in info, "control failed to install")
        install(host, fixture, new, [archive], "fallback", inventory(fixture))
        print("isolated add and ownership checks: zero downloader calls")
    reference(published)


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("usage: feed_control.py PUBLISHED_ROOT SDK_HOST FALLBACK_APK")
    check(*(Path(arg).resolve(strict=True) for arg in sys.argv[1:]))
