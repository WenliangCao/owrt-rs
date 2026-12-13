"""Verify the bundled pidof semantics against synthetic process records only."""
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile

import replay


def verify(release):
    # BusyBox matches argv[0] and exe in addition to comm. Its pidof sees
    # every interpreter invocation, not just the network service. QEMU's
    # -L prefix supplies a private proc tree, including a sentinel PID.
    replay.guard()
    source = (replay.REPO/"tools/owrt-tools/src/device.rs").read_text()
    selector = source.split('const WAN_NETIFD_PID: &str = r#"',1)[1].split('"#;',1)[0]
    assert selector.count("task=/proc/") == selector.count('-ef "$program"') == 1
    selector = selector.replace("task=/proc/","task=./proc/").replace('-ef "$program"','-ef ".$program"')
    assert "procd_set_param command /sbin/netifd\n" in (release/"etc/init.d/network").read_text()
    bb = release/"bin/busybox"
    qemu = shutil.which("qemu-aarch64")
    assert qemu
    with tempfile.TemporaryDirectory() as work:
        d = Path(work)
        for directory in ("proc","sbin","usr","helpers"):
            (d/directory).mkdir()
        for directory in ("lib","usr/lib"):
            (d/directory).symlink_to(release/directory)
        program = d/"sbin/netifd"
        program.write_bytes(b"fixture")
        def task(pid,comm,*argv):
            folder=d/"proc"/str(pid)
            folder.mkdir()
            (folder/"comm").write_text(comm+"\n")
            (folder/"cmdline").write_bytes(b"".join(v.encode()+b"\0" for v in argv))
            (folder/"stat").write_text(f"{pid} ({comm}) S 1 1 1 0 -1 " + "0 "*46+"\n")
            (folder/"status").write_text(f"Name:\t{comm}\nPid:\t{pid}\nPPid:\t1\n")
            (folder/"exe").symlink_to(d/argv[0][1:])
            return folder
        cmd = [qemu,"-L",str(d),str(bb)]
        for app in ("cat","cmp","awk"):
            replay.script(d/"helpers"/app, "exec "+shlex.join(cmd+[app])+' "$@"')
        def run(*args):
            return subprocess.run([*cmd,*args],cwd=d,env={"PATH":str(d/"helpers")},
                                  capture_output=True,timeout=30)
        task(902101,"owrt-qsynt","/sbin/owrt-qsynt")
        assert run("pidof","owrt-qsynt").stdout == b"902101\n", "QEMU synthetic /proc not active"
        task(902102,"netifd","/sbin/netifd")
        task(902103,"dhcp.script","/sbin/netifd","--wan-event","/lib/netifd/dhcp.script","bound")
        event = task(902104,"dhcpv6.script","/sbin/netifd","--wan-event","/lib/netifd/dhcpv6.script","wan","updated")
        ids = run("pidof","netifd").stdout.split()
        assert sorted(ids) == [b"902102",b"902103",b"902104"]
        def choose(pids,expected=None):
            p=run("sh","-c","candidates='"+pids+"'\n"+selector)
            if expected is None:
                assert p.returncode and not p.stdout, (pids,p)
            else:
                assert not p.returncode and p.stdout==expected and not p.stderr, (pids,p)
        choose(b" ".join(ids).decode(),b"902102\n")
        choose("902104 902103")
        choose("902103")
        task(902105,"netifd","/sbin/netifd")
        choose("902102 902105")
        (event/"cmdline").write_bytes(b"/sbin/netifd\0--wan-event\0/lib/netifd/dhcpv6.script.temp\0")
        choose("902102 902104")
