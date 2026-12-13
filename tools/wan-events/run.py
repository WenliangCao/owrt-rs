"""One-command verification of both callback scripts. See docs/reviews/wan-dhcp-events."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0,str(Path(__file__).resolve().parent))
import build
import faults
import handler
import identity
import measure
import mutations
import replay
import transport
from replay import REPO, HERE, TARGET, checked

CFLAGS = ["-O2","-Wall","-Wextra","-Werror"]


def configure(staging):
    gcc, = staging.glob("toolchain-aarch64_*/bin/aarch64-openwrt-linux-musl-gcc")
    emulator = shutil.which("qemu-aarch64")
    assert emulator and gcc.is_file()
    assert "huacnlee/cargo" in subprocess.check_output(["cargo","-V"],text=True)
    assert subprocess.check_output(["rustc","-V"],text=True).startswith("rustc 1.100.1 ")
    assert not os.environ.get("CARGO_TARGET_DIR") and not os.environ.get("RUSTFLAGS")
    os.environ.update({
        "CARGO_NET_OFFLINE":"true","STAGING_DIR":str(staging),
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER":str(gcc),
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER":emulator,
        "CC_aarch64_unknown_linux_musl":str(gcc),
        "AR_aarch64_unknown_linux_musl":str(gcc.with_name("aarch64-openwrt-linux-musl-ar")),
        "CARGO_INCREMENTAL":"0", "CARGO_PROFILE_DEV_DEBUG":"0", "CARGO_PROFILE_TEST_DEBUG":"0",
    })
    for ref in (build.BASE, replay.PIN,"98ac07f5d60b0ca0d619a31575445569624ba326"):
        subprocess.run(["git","merge-base","--is-ancestor",ref,"HEAD"],cwd=REPO,check=True)
    return gcc


def helpers(gcc, ubox, include, work):
    oracle = REPO/"tools/roadmap/blob_oracle.c"
    checked(oracle,"f54f25f73a0e825b70dda15b0a3dfb09c9410bae1fcb3d2703f8b17139f71c49")
    files = [ubox/(name+".c") for name in "jshn avl avl-cmp blob blobmsg blobmsg_json utils".split()]
    sha = hashlib.sha256(b"".join(p.read_bytes() for p in files)).hexdigest()
    assert sha == "1d4c848561358e058fb983a8baf1b43b83ac550e5422db1f57efb91a5d93b6cf"
    assert ubox.name == "libubox"
    subprocess.run([gcc,*CFLAGS,"-I",ubox.parent,oracle,"-ldl","-o",work/"blob_oracle"],check=True)
    if include is None:
        return
    subprocess.run(["cc","-O2","-Wall","-I",include,*files,"-l:libjson-c.so.5","-o",work/"jshn"],check=True)
    for artifact,flags in [("measure",[]),("counter.so",["-shared","-fPIC","-DCOUNTERS"])]:
        subprocess.run(["cc",*CFLAGS,*flags,HERE/"profile.c","-o",work/artifact],check=True)


def exercise(root, native, apk):
    checked(apk.with_name(".apk.bin"),
            "cd13f6959a35e23d32245f66a9cf2e4340008adb33a4c9ea0106f70dc27c322a")
    # Existing release qualification and personal router approval remain
    # separate requirements; no root, live socket or namespace necessary.
    tools = REPO/"tools/owrt-tools/Cargo.toml"
    subprocess.run(["cargo","test","--locked","--manifest-path",tools,"--","native_image::"],check=True)
    case = "native_image::wan::tests::pinned_release_pair"
    output = subprocess.check_output(
        ["cargo","test","--locked","--manifest-path",tools,"--bin","owrt-tools","--",
         "--ignored","--exact",case],
        env=dict(os.environ,WAN_TEST_RELEASE=str(root),WAN_TEST_BINARY=str(native),
                 WAN_TEST_APK=str(apk)),text=True)
    print(output, end="")
    # A name filter with zero matches also returns success.
    assert f"test {case} ... ok" in output.splitlines(), case
    for flags in ([],["--target",TARGET]):
        pkg = ["--locked","--manifest-path",REPO/"components/netifd/Cargo.toml","--features","wan-events",*flags]
        subprocess.run(["cargo","clippy",*pkg,"--all-targets","--","-D","warnings"],check=True)
        subprocess.run(["cargo","test",*pkg,"--bin","netifd-rs","--","wan::"],check=True)


def validate(release):
    replay.pinned_cases(REPO,release)
    for name,pin in {
        "usr/share/owrt-control-plane/release.json":"96b6965bfe2ea9db896111db75ad0f65916e427010eca1238458422232f7a3da",
        "lib/netifd/proto/dhcp.sh":"34fe54e96fddddd1f4edc4f5fd41572f3950dbe284ec72d7e5d66c1872db5b3a",
        "lib/netifd/proto/dhcpv6.sh":"b7b508de01b16d4c148c794e425fe6564b4334e81a5f9ae8a1bdf1622aac3bf5",
        "lib/apk/packages/netifd.list":"aef3b5e17915fac66f9489c66d861ea667eb4ac0cf4377c5498f67d38a1fd115",
        "lib/apk/packages/odhcp6c.list":"6ae5a88af62a44da7ec0f9f2a443bf5bbe16f40b323c8b49724846d54bd782e8",
    }.items():
        checked(release/name,pin)


def main():
    replay.guard()
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("release","libubox","staging","output"):
        parser.add_argument("--"+key,type=Path,required=True)
    parser.add_argument("--producers-only",action="store_true",help="only the v4 and v6 sibling snapshots")
    parser.add_argument("--imagebuilder",type=Path)
    parser.add_argument("--json-include",type=Path,default=Path("/usr/include/json-c"))
    args = parser.parse_args()
    root = args.release.resolve(strict=True)
    validate(root)
    gcc = configure(args.staging.resolve(strict=True))
    if not args.producers_only and not args.imagebuilder:
        parser.error("--imagebuilder is required for a full run")
    out = args.output.resolve()
    out.mkdir()
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        include = None if args.producers_only else args.json_include.resolve(strict=True)
        helpers(gcc,args.libubox.resolve(strict=True),include,work)
        if args.producers_only:
            replay.patched_build(work/"observer")
            lab = replay.Lab(root,REPO,work/"observer",work/"blob_oracle")
            with (out/"producers.csv").open("w") as data,(work/"packets").open("wb") as stream:
                replay.compare(lab,data,stream,producers_only=True)
            print("Results:",out)
            return
        mksq = args.imagebuilder.resolve(strict=True)/"staging_dir/host/bin/mksquashfs4"
        for version in ("main","native","plain"):
            print("build:",version,flush=True)
            build.binary(work,version)
        build.selection(root,work)
        identity.verify(root)
        build.smoke(work/"native")
        exercise(root,work/"native",mksq.with_name("apk"))
        with (out/"size.csv").open("w") as data:
            build.rootfs(root,work,mksq,data)
        replay.patched_build(work/"observer")
        lab = replay.Lab(root,REPO,work/"observer",work/"blob_oracle",work/"jshn")
        packets = work/"packets"
        with (out/"replay.csv").open("w") as data,packets.open("wb") as stream:
            replay.compare(lab,data,stream)
        with (out/"faults.csv").open("w") as data:
            faults.check(lab,data)
        with (out/"transport.csv").open("w") as data:
            transport.verify(packets,data)
        with (out/"handler.csv").open("w") as data:
            handler.verify(packets,data)
        with (out/"guest.csv").open("w") as data:
            measure.process_shapes(lab,data)
        with (out/"mutations.csv").open("w") as data:
            mutations.check(data)
        measure.profile(lab,work,out)
    for name in ("replay.csv","handler.csv","transport.csv","faults.csv","mutations.csv"):
        saved = REPO/"docs/reviews/wan-dhcp-events"/name
        if saved.is_file():
            assert (out/name).read_bytes() == saved.read_bytes(), name
    print("Results:", out)


if __name__ == "__main__":
    main()
