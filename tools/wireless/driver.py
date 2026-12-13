"""Drive wdev.uc and hostap/common.uc at their actual OS boundaries."""
import json
from pathlib import Path
import shlex
import subprocess
import tempfile


def compact(data):
    return json.dumps(data, ensure_ascii=False, separators=(",", ":"))


def replay(root, qemu, folder, records):
    with tempfile.TemporaryDirectory(prefix="wifi-driver-") as directory:
        work = Path(directory)
        source = root/"usr/share/hostap"
        def adapt(name):
            s = (source/name).read_text().replace('from "fs"', 'from "stubfs"')
            s = s.replace('from "nl80211"', 'from "stubnl"').replace("nl80211.const.", "nl80211.consts.")
            s = s.replace('from "rtnl"', 'from "stubrt"').replace("rtnl.const.", "rtnl.consts.")
            s = s.replace("system(", "global.record(")
            assert "system(" not in s and 'from "fs"' not in s
            return s
        (work/"shared.uc").write_text(adapt("common.uc"))
        body = adapt("wdev.uc").replace('from "/usr/share/hostap/common.uc"', 'from "shared"')
        assert 'let libubus = require("ubus");' in body
        body = body.replace('let libubus = require("ubus");', """
            global.devices = global.fixture.links;
            global.commands = [];
            global.created = [];
            global.removed = [];
            global.mesh = [];
            global.record = function(cmd) { push(global.commands,cmd); return 0; };
            let libubus = { connect: function(){
                return { call: function(){return {macaddr: global.fixture.used};}, disconnect:function(){} };
            }};
        """)
        body += """
            printf("%J", {created:global.created,removed:global.removed,commands:global.commands,
                         mesh:global.mesh,state:global.state});
        """
        (work/"direct.uc").write_text(body)
        (work/"stubrt.uc").write_text("""
            export const consts = { RTM_SETLINK: 19 };
            export function request(cmd,flags,data) { return true; };
        """)
        (work/"stubnl.uc").write_text("""
            export const consts = {
                NL80211_IFTYPE_AP:3,NL80211_IFTYPE_AP_VLAN:4,NL80211_IFTYPE_MESH_POINT:7,
                NL80211_IFTYPE_STATION:2,NL80211_IFTYPE_ADHOC:1,NL80211_IFTYPE_MONITOR:6,
                NL80211_CMD_GET_WIPHY:1, NL80211_CMD_GET_INTERFACE:5, NL80211_CMD_NEW_INTERFACE:7,
                NL80211_CMD_DEL_INTERFACE:8, NL80211_CMD_SET_MESH_CONFIG:29,NLM_F_DUMP:768,NLM_F_CREATE:1024
            };
            export function request(cmd,flags,data) {
                switch (cmd) {
                case 1:return {software_iftypes:{monitor:true}};
                case 5:return values(global.devices);
                case 7:
                    push(global.created,data);
                    global.devices[data.ifname]=data;
                    return true;
                case 8:
                    if (global.devices[data.dev])push(global.removed,data.dev);
                    delete global.devices[data.dev];
                    return true;
                case 29:
                    push(global.mesh,data);
                    return true;
                default:die("unexpected command");
                }
            };
            export function error(){return null;};
        """)
        (work/"stubfs.uc").write_text("""
            export function readfile(path) {
                if (index(path,'/var/run/wdev-')==0)return sprintf('%J',global.fixture.previous);
                let parts=split(path,'/');
                switch(parts[-1]){
                case 'address_mask':return 'ff:ff:ff:ff:ff:ff';
                case 'addresses':
                case 'macaddress':return '02:1a:2b:3c:4d:50';
                case 'index':return '0';
                case 'ifindex':return global.devices[parts[-2]]?'1':null;
                case 'operstate':return global.devices[parts[-2]].state;
                case 'address':return global.devices[parts[-2]].mac;
                }
                die('unexpected file read');
            };
            export function writefile(path,data){global.state=json(data);};
            export function basename(path){return path;};
            export function readlink(path){die();};
            export function glob(path){die();};
            export function open(path){die();};
        """)
        # Check the real argument decoder separately from the macaddr_generate
        # projections and the direct-link replay below.
        for args in (["get_macaddr", "id=0", "num_global=1"], ["help"]):
            probe = [qemu, "-L", root, root/"usr/bin/ucode", "-L", work, "-D",
                     'fixture={"links":{}}', work/"direct.uc", "phy0", *args]
            r = subprocess.run(probe, cwd=work, capture_output=True, timeout=30, text=True)
            if args[0]=="get_macaddr":
                assert r.returncode==0 and r.stdout.splitlines()[0]=="02:1a:2b:3c:4d:50", r
            else:
                assert r.returncode==1 and "Commands:" in r.stderr, r
        rows = []

        def run(name, config, links=None, previous=None, radio=-1, used=None):
            data = dict(links=links or {}, previous=previous or {}, used=used or [])
            target = "phy0"+(":"+str(radio) if radio >= 0 else "")
            command = [qemu, "-L", root, root/"usr/bin/ucode", "-L", work, "-D", "fixture="+compact(data),
                       work/"direct.uc", target, "set_config", compact(config)]
            r = subprocess.run(command, cwd=work, capture_output=True, timeout=30, text=True)
            if r.returncode:
                raise RuntimeError(f"{name}: {r.stderr[:1500]}")
            expected = json.loads(r.stdout)
            expected["commands"] = [c if isinstance(c, list) else shlex.split(c) for c in expected["commands"]]
            rows.append(dict(name=name, config=config, radio=radio, **data, expected=expected))

        # Extract the *real* handler -> helper arguments. Do not prescribe
        # channel or MAC results from the candidate generator.
        for row in records:
            for cmd in row["expected"]["commands"]:
                if " set_config " not in cmd:
                    continue
                args = shlex.split(cmd)
                data = json.loads(args[-1])
                if data:
                    run(row["name"], data, used=["02:1a:2b:3c:4d:50"])
        mac = "02:1a:2b:3c:4d:50"
        previous = {"old": {"mode": "adhoc", "ssid": "existing", "freq": 2437, "htmode": "HT20"}}
        live = {"old": dict(ifname="old", iftype=1, mac=mac, state="up")}
        run("preserve", previous, live, previous)
        run("replace", {"old": dict(previous["old"], freq=2412)}, live, previous)
        run("cleanup-live", {}, live, previous)
        run("cleanup-lost", {}, {}, previous)
        run("cleanup-down", {}, {"old": dict(live["old"], state="down")})
        run("cleanup-unowned", {}, live)
        run("cleanup-peer", {}, {"old": dict(live["old"], state="down", vif_radio_mask=1)}, radio=1)
        run("cleanup-vlan", {}, {"old": dict(live["old"], state="down", iftype=4)})
        run("sibling", {"mon": dict(mode="monitor", freq=2412, htmode="HT20")}, radio=1)
        run("batch", dict(previous, mon={"mode": "monitor", "freq": 2437, "htmode": "HT20"}))
        run("mesh-opts", {"mesh": dict(mode="mesh", ssid="lab", freq=2437, htmode="NOHT",
                   mesh_fwding=1, mesh_plink_timeout=50, mesh_rssi_threshold=-70, mesh_retry_timeout=255)})
        run("ibss-opts", {"ibss": dict(mode="adhoc", ssid="lab lab", freq=2437, htmode="HT20",
                  bssid=mac, macaddr=mac, **{"basic-rates": "5.5,6", "mcast-rate": "6", "beacon-interval": 101})})
        (folder/"wdev.json").write_text(compact(rows))
        print(len(rows), "wdev state/command traces", flush=True)
