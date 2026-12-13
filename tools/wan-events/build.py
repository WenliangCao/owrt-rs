"""Build the application through the netifd --bins route; measure paired images."""
import csv
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from replay import REPO, TARGET, CALLBACK, checked, pinned_cases

BASE = "f8b886f8a34421997fbf03138969d5a194caacb0"
BINARY = "netifd-rs"
SOURCE = ("platform","netifd","ubus","uci")
FLAGS = ("-Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 "
         "-Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs")


def binary(work, version):
    """Match the CI linker arguments. Keep host paths out of the measured ELF."""
    build = work/"source"
    build.mkdir(exist_ok=True)
    if version == "main":
        data = subprocess.check_output(["git","archive",BASE,*[f"components/{p}" for p in SOURCE]],cwd=REPO)
        subprocess.run(["tar","-xf","-","--strip-components=1","-C",build],input=data,check=True)
    else:
        for name in SOURCE:
            shutil.copytree(REPO/"components"/name,build/name,dirs_exist_ok=True,
                            ignore=shutil.ignore_patterns("target"))
    run_env = os.environ.copy()
    home = run_env.get("CARGO_HOME", str(Path.home()/".cargo"))
    run_env["RUSTFLAGS"] = f"-Dwarnings --remap-path-prefix={build}=/build --remap-path-prefix={home}=/cargo {FLAGS}"
    subprocess.run(["cargo","build","--locked","--release","--bins","--target",TARGET,
                    "--manifest-path",build/"netifd/Cargo.toml",
                    *(["--features","wan-events"] if version=="native" else [])],env=run_env,check=True)
    exe = build/"netifd/target"/TARGET/"release"/BINARY
    dest = work/version
    shutil.copy2(exe,dest)
    return dest


def selection(release, work):
    """Check the build gate and parser used by the recovery script."""
    for name in ("main","plain","native"):
        assert (b"/etc/owrt-dhcp-stock" in (work/name).read_bytes()) == (name=="native")
    gate = REPO/"tools/ci_build_core.sh"
    with tempfile.TemporaryDirectory() as d:
        for version,core,events in [
            ("25.12.5","1","1"), ("25.12.6","0","1"), ("25.12.6","1","other"), ("25.12.6","bad","1")
        ]:
            env = dict(os.environ,OPENWRT_VERSION=version,OWRT_CORE_INCLUDE_ODHCPD=core,OWRT_WAN_EVENTS=events)
            p = subprocess.run(["sh",gate,d],env=env,capture_output=True,timeout=10)
            assert p.returncode==2 and not list(Path(d).iterdir()), (version,core,events,p.stderr)
    tool = release/"usr/bin/jsonfilter"
    checked(tool,"0320a4cc63b7828db43a0d5aa3f77cae42a71b6b3771acd56599a40f22f8aa44")
    root = json.loads((release/"usr/share/owrt-control-plane/release.json").read_bytes())
    for marker in (None,"netifd-v1","other"):
        data = root if marker is None else dict(root,wan_events=marker)
        p = subprocess.run(["qemu-aarch64","-L",release,tool,"-e","@.wan_events"],
                           input=json.dumps(data).encode(),capture_output=True,timeout=30)
        assert p.returncode==int(marker is None) and not p.stderr
        assert p.stdout.strip()==(marker or "").encode()


def smoke(exe):
    """These paths return before any service or live hardware operation."""
    qemu = shutil.which("qemu-aarch64")
    assert qemu
    for family, client in [(4,b"udhcpc"),(6,b"odhcpc6c")]:
        args = [CALLBACK[family][1:]] + (["fixture0"] if family == 6 else [])
        p = subprocess.run(["qemu-aarch64",exe,"--wan-event",*args],capture_output=True,timeout=10)
        assert p.returncode==1 and p.stdout==b"Error: should be run by "+client+b"\n" and not p.stderr
        assert not Path(args[0]).exists(), "no production callback files on the test host"
        noop = "nak" if family == 4 else "ra-updated"
        p = subprocess.run([qemu,exe,"--wan-event",*args,noop],env={"INTERFACE":"fixture"},
                           capture_output=True,timeout=10)
        assert not p.returncode and not p.stdout and not p.stderr
    # Unrecognised callbacks cannot start the daemon.
    p = subprocess.run(["qemu-aarch64",exe,"--wan-event","not-a-script"],capture_output=True,timeout=10)
    assert p.returncode == 2 and not p.stdout and not p.stderr


def rootfs(release, work, mksq, out):
    """V-root proxy only. Not a rebuilt or installable firmware image."""
    checked(mksq.with_name(".mksquashfs4.bin"),
            "3d265cd67ce8f057db5a81d17f93c091fe380d93847f94f8f0ab2be6ee7bafe5")
    d = work/"tree"
    shutil.copytree(release,d,symlinks=True)
    def path(name):
        p = d/name
        assert p.resolve().is_relative_to(d.resolve()) and not p.is_symlink()
        return p
    stock = {f:path(n).read_bytes() for f,n in CALLBACK.items()}
    enabled = {f:b"#!/sbin/netifd --wan-event\n"+body.split(b"\n",1)[1] for f,body in stock.items()}
    # A size-only lower bound for #28's lab control. Include the separate
    # sourced calculator but no backups or extra recovery logic in this arm.
    variant = pinned_cases(REPO,release)["variant"]
    minimal = {f:variant(body.decode(),f).replace('"$LAB/calc"','"/lib/netifd/wan-ipcalc"').encode()
               for f,body in stock.items()}
    assert all(minimal[f] != stock[f] for f in stock)
    assert b"/lib/netifd/wan-ipcalc" in minimal[4]
    calc = path("lib/netifd/wan-ipcalc")
    assert not calc.exists()
    source_epoch = str(int((release/"bin/busybox").stat().st_mtime))
    env = dict(os.environ,SOURCE_DATE_EPOCH=source_epoch)
    env.pop("LD_LIBRARY_PATH",None)
    env.pop("LD_PRELOAD",None)
    digest = lambda p: hashlib.sha256(p.read_bytes()).hexdigest()
    writer = csv.writer(out,lineterminator="\n")
    writer.writerow("version elf_B elf_sha256 rootfs_B rootfs_sha256 recovery_B".split())
    for version,scripts in [("main",stock),("minimal",minimal),("plain",stock),("native",enabled)]:
        exe = work/("main" if version=="minimal" else version)
        shutil.copyfile(exe,path("sbin/netifd"))
        if version == "minimal":
            calc.write_text(path("bin/ipcalc.sh").read_text().replace('PROG="$(basename "$0")"', 'PROG="${0##*/}"'))
            calc.chmod(0o644)
        elif version == "plain":
            calc.unlink()
        if version in ("plain","native"):
            shutil.copyfile(REPO/"packaging/image/owrt-recover-c",path("usr/sbin/owrt-recover-c"))
        for f,name in CALLBACK.items():
            path(name).write_bytes(scripts[f])
            if version == "native":
                back = path("usr/libexec/owrt-stock")/name
                assert not back.exists() and back.resolve().is_relative_to(d.resolve())
                back.parent.mkdir(parents=True,exist_ok=True)
                back.write_bytes(stock[f])
                back.chmod(0o755)
        # Exact compressor, callback files, copies, recovery tool and executable;
        # freeze APK database and release metadata across variants. No sysupgrade.
        squash = work/(version+".sq")
        subprocess.run([mksq,d,squash,"-nopad","-noappend","-root-owned","-comp","xz","-Xpreset","9",
                        "-Xe","-Xlc","0","-Xlp","2","-Xpb","2","-b","256k","-no-xattrs","-processors","1",
                        "-no-progress","-quiet"],env=env,check=True)
        writer.writerow([version,exe.stat().st_size,digest(exe),squash.stat().st_size,digest(squash),
                         sum(map(len,stock.values())) if version=="native" else 0])
        out.flush()
