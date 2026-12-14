#!/usr/bin/env python3
"""Replay *synthetic* mac80211 generations against the pinned target programs.

The ucode interpreter is the published AArch64 one. A temporary module tree
replaces operating-system effects, not configuration logic. The Rust test
binary's fixture path is absent from all production builds.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path

import re
import shlex
import shutil
import subprocess
import sys
import tempfile

import driver

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
SCRIPT = "lib/netifd/wireless/mac80211.sh"
UC = "usr/share/ucode/wifi"
CAPS = dict(
    wiphy_name="phy0",software_iftypes={"monitor":True},
    wiphy_antenna_avail_rx=3,
    wiphy_antenna_avail_tx=7,
    cipher_suites=[0x000fac09],
    extended_features=[],
    radios=[],
    wiphy_bands=[dict(
        ht_capa=0x19f1, vht_capa=0x39bb99b6,
        iftype_data=[dict(iftypes=dict(ap=True), he_cap_phy=[30,0,0,128,3,0,0,1],
                          he_cap_mac=[1], eht_cap_phy=[2])],
        freqs=[dict(freq=f, disabled=i == 1) for i, f in enumerate(freqs)]
    ) for freqs in ([2412,2437,2462],[5180,5200,5220],[58320],[5955,5975])],
)
BASE=dict(type="mac80211",phy="phy0",country="DE",band="5g",channel="36",htmode="HE80")
AP=dict(mode="ap",ssid="lab",network=["lan"],encryption="psk2",key="synthetic test key")
STA=dict(mode="sta",ssid="upstream",network=["wwan"],encryption="psk2",key="synthetic test key")

def variants():
    def case(name, ap=AP, *, dev=None, extra=(), mesh=True, station=False, country="DE"):
        interfaces={}
        for i,c in enumerate(([ap] if ap else [])+list(extra),1):
            v=dict(name=f"bss{i}",config={**c,"radios":[0]},vlans={},stas={})
            if c["mode"]=="ap" or c.get("wds"):
                v.update(bridge="br-lan",**{"bridge-ifname":"br-lan"})
            if station and i==1:
                v["vlans"]["01"]=dict(name="guest",config=dict(vid="7",name="g"))
                v["stas"]["01"]=dict(name="station",config=dict(key="synthetic-station",vid="7"))
                if name=="station-multiple":
                    v["stas"]["01"]["config"]["mac"]=["02:20:30:40:50:60","02:20:30:40:50:61"]
                    v["stas"]["02"]=dict(name="wildcard",config=dict(key="example-guest"))
            interfaces[f"{i:02}"]=v
        return dict(name=name, country=country, mesh=mesh, caps=CAPS, board={},
                    config=dict(config={**BASE,**(dev or {})},interfaces=interfaces,data={}))
    yield case("base")
    yield case("empty",None)
    yield case("2g",dict(AP,encryption="none",ssid="实验室"),dev=dict(htmode="HT40-",band="2g",channel="6"))
    yield case("auto",dev=dict(channel="auto",htmode="VHT160",cell_density=1,basic_rate=["6000","12000"]))
    yield case("hidden",dict(AP,hidden=True,isolate=True,ieee80211k=True,bss_transition=True,wnm_sleep_mode=True,
                             hostapd_bss_options=["ap_max_inactivity=92"]),dev=dict(hostapd_options=["abc=xyz"]))
    yield case("owe",dict(AP,encryption="owe",owe_transition=True))
    yield case("transition",dict(AP,encryption="sae-mixed",ieee80211r=True,transition_disable=["sae","owe"]),station=True)
    yield case("sae-compat",dict(AP,encryption="sae-compat",ieee80211r=True),dev=dict(htmode="EHT160"))
    yield case("multi",extra=[dict(AP,ssid="guest",encryption="sae"),dict(AP,ssid="guest2")])
    yield case("wps",dict(AP,wps_pushbutton=True,wps_label=True,ext_registrar=True))
    yield case("6g",dict(AP,encryption="sae-compat"),dev=dict(band="6g",channel="37",htmode="EHT320",radio=1))
    yield case("radius",dict(AP,encryption="wpa3",auth_server=["192.0.2.1"],acct_server=["192.0.2.2"],auth_secret="test-only",
                             acct_secret="test-only",fils=True))
    yield case("filters",dict(AP,macfilter="allow",maclist=["02:00:00:00:00:01"],dynamic_vlan=1),station=True)
    yield case("hs20",dict(AP,hs20=True,iw_enabled=True,iw_domain_name=["example.invalid","lab.invalid"]))
    yield case("wds",dict(STA,wds=True))
    yield case("ap-sta",extra=[STA])
    yield case("eap-sta",dict(STA,encryption="wpa2",eap_type="ttls",auth="EAP-TLS",identity="fixture",
                               ca_cert_usesystem=True,domain_suffix_match=["a.invalid","b.invalid"]))
    yield case("mesh",dict(mode="mesh",mesh_id="lab",encryption="sae",key="synthetic test key",
                          basic_rate=["5500","11000"],mesh_fwding=True))
    yield case("mesh-fallback",dict(mode="mesh",mesh_id="lab",encryption="none",mesh_fwding=True),mesh=False)
    yield case("monitor",dict(mode="monitor"))
    yield case("adhoc",dict(mode="adhoc",ssid="lab",basic_rate=["5500","6000"]))
    yield case("adhoc-auto",dict(mode="adhoc",ssid="lab"),dev=dict(channel="auto"))
    yield case("radio",dict(AP,mlo=True),dev=dict(radio=0,ifname_prefix="wl",scan_list=["2412","2437"]))
    yield case("11ad",dev=dict(band="60g",channel="1",htmode="NOHT"))
    for mode in ("HT20","HT40","VHT40","VHT80","VHT160","HE20","HE40","HE80","HE160","EHT20","EHT40","EHT80","EHT160"):
        yield case("width-"+mode,dev=dict(htmode=mode,channel="44",country="US"),country="FR")
    for mode in ("psk","psk-mixed","psk2+tkip+aes","sae","sae-mixed","wpa","wpa2","wpa3-mixed","wpa3-192"):
        yield case("auth-"+mode,dict(AP,encryption=mode,ieee80211w=1))

    for mode in ("none","owe","sae","psk","sae-mixed","wpa","wpa2","wpa3","wpa3-192"):
        yield case("sta-"+mode,dict(STA,encryption=mode,macaddr="02:00:00:33:44:55",ieee80211r=True,
                                    eap_type="peap",auth="EAP-MSCHAPV2",identity="station",password="test-only",
                                    anonymous_identity="anonymous",basic_rate=[5500,12000],mcast_rate=11000))
    for mode in ("wpa2","wpa3","wpa3-192","wpa3-mixed","sae-mixed","sae","sae-compat","psk2","owe"):
        yield case("extended-"+mode,dict(AP,encryption=mode,ieee80211r=True,ft_over_ds=True,ieee80211k=True,
                            ftm_responder=True,sae_ext_key=True,gcmp256=True,fils=True,mbo=True,disable_pmksa_caching=False,
                            auth_server="192.0.2.1",auth_secret="test-only",acct_server="192.0.2.2",
                            acct_secret="test-only",auth_port=1812,acct_port=1813),station=True)
    for mode in ("psk2+gcmp256","psk2+ccmp256","psk2+tkip","psk2+gcmp","psk2+aes","psk2+ccmp+tkip"):
        yield case("cipher-"+mode,dict(AP,encryption=mode,ieee80211w=2,ieee80211r=True))
    for mode in ("none","psk2","sae","sae-mixed","owe","wpa2","wpa3-mixed"):
        yield case("six-"+mode,dict(AP,encryption=mode),dev=dict(channel="2",band="6g",htmode="HE40"))
    for d in range(4):
        for legacy in (False,True):
            yield case(f"2g-{d}-{legacy}",dev=dict(cell_density=d,legacy_rates=legacy,channel="11",band="2g",htmode="HT40"))
    yield case("custom",dict(AP,ifname="wlan0",macaddr="02:23:34:45:56:67",macfilter="deny",
                               maclist=["02:00:00:00:00:01","02:00:00:00:00:02"],ieee80211r=True,r0kh=["fixture-a","fixture-b"],
                               r1kh=["fixture-c"],wps_pushbutton=True),
               dev=dict(txpower=10,distance=451,frag=1500,rts=1000,txantenna=3,rxantenna=2,
                        beacon_rate="6000",basic_rates=[5500,11000],supported_rates=[6000,12000],require_mode="ax"))
    yield case("macs",extra=[dict(AP,ssid="sec"),dict(AP,ssid="tri",macaddr="02:11:22:33:44:55"),STA],
               dev=dict(radio=0,num_global_macaddr=3,macaddr_base="06:44:55:66:77:88"))
    yield case("client-multi",dict(STA,ssid="beta"),extra=[STA],dev=dict(scan_list=["5180","5200"]))
    yield case("adhoc-secured",dict(STA,mode="adhoc",ssid="adhoc",encryption="psk2"))
    yield case("ssid-special",dict(AP,ssid="unit\tbyte and \"quote\"",key="a"*64))
    yield case("ppsk",dict(AP,ppsk=True,auth_server="192.0.2.1",auth_secret="synthetic",dynamic_vlan=2),station=True)
    yield case("multi-ap",dict(AP,multi_ap=3,multi_ap_backhaul_ssid="lab",multi_ap_backhaul_key="sample-test",wps_pushbutton=True))
    yield case("radius-multi",dict(AP,encryption="wpa2",auth_server="192.0.2.3",auth_secret="synthetic",
                                  radius_auth_req_attr=["1:s:sample","1:s:another"],radius_acct_req_attr=["7:d:11","8:d:12"],
                                  eap_server=True,server_id="example.invalid",eap_user_file="/etc/fixture"))
    yield case("passpoint",dict(AP,hs20=True,interworking=True,venue_name=["eng:Fixture","deu:Probe"],
                                roaming_consortium=["112233"],domain_name=["one.invalid","two.invalid"],disable_dgaf=True,
                                hs20_oper_friendly_name=["eng:Lab"],hs20_conn_capab=["6:80:1"]))
    yield case("mesh-monitor",dict(mode="mesh",mesh_id="lab",encryption="none",mesh_fwding=True),extra=[dict(mode="monitor")])
    yield case("sta-adhoc",dict(STA,mode="adhoc",encryption="psk2"),dev=dict(channel="auto"))
    yield case("custom-tx",dev=dict(macaddr_base="00:11:22:33:44:55",num_global_macaddr=2,channel="149",
                                    channels=["36","149"],beacon_int=350,airtime_mode=1))
    yield case("mesh-secured",dict(mode="mesh",mesh_id="lab",encryption="sae",key="synthetic test key"),mesh=False)
    yield case("sta-compat",dict(STA,encryption="sae-compat"))
    yield case("sta-mixed-eap",dict(STA,encryption="wpa3-mixed"))
    yield case("minimal",dict(mode="ap",ssid="lab"))
    yield case("wpa-mix",dict(AP,encryption="wpa-mixed",eap_server=True,auth_server="192.0.2.1"))
    yield case("psk3",dict(AP,encryption="psk3-mixed",wpa_group_rekey=1600,ieee80211w=1))
    yield case("vlan-only",dict(AP,encryption="none",dynamic_vlan=2),station=True)
    yield case("station-multiple",dict(AP,encryption="sae-mixed",dynamic_vlan=1),station=True)
    yield case("legacy-ch14",dev=dict(channel="14",band="2g",htmode="NOHT"))
    yield case("legacy-5g",dev=dict(channel="182",band="5g",htmode="HT20"))
    yield case("adhoc-basic",dict(mode="adhoc",ssid="lab",bssid="02:10:22:33:44:55",mcast_rate=5500),
               dev=dict(basic_rate=["1000","2000"],channel="8",band="2g",htmode="HT40"))
    yield case("direct-two",dict(mode="monitor"),extra=[dict(mode="monitor")])
    yield case("monitor-auto",dict(mode="monitor"),dev=dict(channel="auto",htmode="VHT160"))
    yield case("monitor-40",dict(mode="monitor"),dev=dict(channel="6",band="2g",htmode="HT40+"))
    yield case("bridge-sta",dict(STA,wds=True,disabled=False,scan_ssid=False,multi_ap=1,ocv=1),dev=dict(channel="auto"))
    yield case("sta-certs",dict(STA,encryption="wpa2",eap_type="peap",auth="EAP-TLS",identity="station",
               private_key="/etc/unit",ca_cert2_usesystem=True,domain_match2=["one.invalid","two.invalid"]))
    yield case("vht-2g",dev=dict(htmode="VHT20",channel="6",band="2g",legacy_rates=True))
    yield case("6g-owe",dict(AP,encryption="owe",ieee80211w=2),dev=dict(band="6g",channel="auto",htmode="EHT80"))
    yield case("6g-sae",dict(AP,encryption="sae",sae_pwe=1),dev=dict(band="6g",channel="21",htmode="HE160"))
    yield case("country-last",dev=dict(country="FR"),country="US")
    yield case("country-empty",dev=dict(country="DE"),country="")
    yield case("antenna",dev=dict(txantenna=1,rxantenna=3,txpower=17,frag=2346,rts=2347,distance=1))
    yield case("sta-plain",dict(mode="sta",ssid="plain",encryption="none"))
    yield case("custom-mesh",dict(mode="mesh",mesh_id="lab",encryption="none",mesh_fwding=True,
        mesh_rssi_threshold=-70,mesh_retry_timeout=255,mesh_plink_timeout=50),mesh=False,dev=dict(htmode="NOHT"))
    yield case("tx-service",dict(AP,dtim_period=4,disassoc_low_ack=True,ap_isolate=True,utf8_ssid=True,
        multi_ap=2,wds=True,proxy_arp=True),dev=dict(beacon_int=200,distance=452))
    yield case("bsses",dict(AP,ieee80211r=True,ieee80211k=True,ieee80211v=True),extra=[dict(AP,ssid="guest",isolate=True),STA])
    yield case("tx-narrow",dev=dict(cell_density=2,require_mode="n",distance=450,channel="auto",htmode="HE20"))
    for style in ["11g","11a","11ad"]:
        row=case("hwmode-"+style,dev=dict(hwmode=style,htmode="NOHT",channel="1"))
        del row["config"]["config"]["band"]
        yield row
    row=case("unchanged")
    row["config"]["data"]=dict(phy="phy0",radio=-1,rxantenna=4294967295,txantenna=4294967295)
    yield row


def compact(value):
    return json.dumps(value,ensure_ascii=False,separators=(",",":"))

def check_pins(root):
    for line in (HERE/"profile.sha256").read_text().splitlines():
        sha,path=line.split()
        if hashlib.sha256((root/path).read_bytes()).hexdigest()!=sha:
            raise RuntimeError(f"unrecognized input: {path}")

def prepare(root, work):
    (work/"wifi").mkdir()
    shutil.copyfile(HERE/"io.uc",work/"fixturefs.uc")
    (work/"fixturenl.uc").write_text("""
        export const consts={NL80211_CMD_GET_WIPHY:1,NL80211_CMD_SET_INTERFACE:6,NLM_F_DUMP:768};
        export function request(cmd,flags,data){
            if (cmd==6) { global.mask=data; return true; }
            return global.case_data.caps;
        };
    """)
    # Keep the actual MAC generation implementation. Its sysfs reads use
    # the deterministic local file adapter. No command execution is allowed.
    def adapt(src):
        s=(root/src).read_text()
        s=re.sub(r"from ['\"]fs['\"]","from 'fixturefs'",s)
        s=re.sub(r"from ['\"]nl80211['\"]","from 'fixturenl'",s).replace("nl80211.const.","nl80211.consts.")
        s=s.replace("system(","global.run_command(")
        if "system(" in s or "fs.popen(" in s and "from 'fixturefs'" not in s:
            raise RuntimeError("unmocked effect")
        return s
    (work/"hostcommon.uc").write_text(adapt("usr/share/hostap/common.uc"))
    for p in (root/UC).glob("*.uc"):
        s=adapt(p)
        if p.name=="common.uc":
            assert "global.ubus = libubus.connect();" in s
            s=s.replace("global.ubus = libubus.connect();",(HERE/"adapter.uc").read_text())
        (work/"wifi"/p.name).write_text(s)
    main=adapt(SCRIPT)
    main=main.replace("global.radio = ARGV[2];", """import { phy_open } from 'hostcommon';
        global.phy_open=phy_open;
        global.radio=ARGV[2];""")
    main=main.replace("exit(ret);", """printf('RESULT=%J\\n',{files:global.files,calls:global.calls,commands:global.commands});
        exit(ret);""")
    (work/"main.uc").write_text(main)

def execute(root,qemu,work,row,verb="setup",radio="radio0"):
    args=[qemu,"-L",str(root),str(root/"usr/bin/ucode"),"-L",str(work),"-D","case_data="+compact(row),
          str(work/"main.uc"),"mac80211",verb,radio,compact(row["config"])]
    p=subprocess.run(args,cwd=work,capture_output=True,timeout=15,text=True)
    if verb=="teardown" and p.returncode in (0,1) and "RESULT=" in p.stdout:
        return dict(code=p.returncode,result=json.loads(p.stdout.split("RESULT=")[-1]))
    if p.returncode:
        raise RuntimeError(f"{row['name']} interpreter failed: {p.stderr[:2200]} {p.stdout[:400]}")
    if verb=="dump":
        return json.loads(p.stdout.splitlines()[0])
    data=json.loads(p.stdout.split("RESULT=")[-1])
    if not any(c[0]=="network.wireless" and c[1]=="notify" and c[2].get("command")==0 for c in data["calls"]):
        raise RuntimeError("missing UP for "+row["name"])
    return data

def identities(root, qemu, work, folder):
    """Cover wifi.utils.find_phy for the handler and the iwinfo phyname caller."""
    script=(work/"wifi/utils.uc").read_text()
    for name,file in (("idutils",script),("idcommon",(work/"hostcommon.uc").read_text())):
        file=file.replace("'fixturefs'","'idfs'").replace("'fixturenl'","'idnl'")
        file=file.replace('from "rtnl"', "from 'idnl'").replace("rtnl.const.","rtnl.consts.")
        (work/(name+".uc")).write_text(file)
    (work/"idnl.uc").write_text("""
        export const consts={NL80211_CMD_SET_WIPHY:2};
        export function request(cmd,flags,row){push(global.writes,row);return true;};
    """)
    (work/"idfs.uc").write_text("""
        export function lsdir(path){return keys(global.case_data.phys);};
        export function realpath(path){return global.case_data.phys[split(path,'/')[-2]].path;};
        export function readfile(path) {
            if (path=='/etc/board.json') return sprintf('%J',global.board);
            let parts=split(path,'/');
            let phy=global.case_data.phys[parts[-2]];
            switch (parts[-1]) {
            case 'index':return phy.index+'\\n';
            case 'macaddr':return phy.selector;
            case 'macaddress':return global.hw.mac+'\\n';
            case 'addresses':return join('\\n',global.hw.addresses)+'\\n';
            case 'address_mask':return global.hw.mask+'\\n';
            }
            return null;
        };
        export function glob(p){die('unexpected glob');};
        export function basename(p){die('unexpected basename');};
        export function readlink(p){die('unexpected readlink');};
        export function open(p,m){die('unexpected open');};
    """)
    (work/"identity.uc").write_text("""
        import { find_phy } from 'idutils';
        import { phy_open } from 'idcommon';
        let lookups=[], addresses=[];
        for (let test in global.case_data.lookups) {
            global.board=test.board;
            global.writes=[];
            let selected=find_phy(test.cfg,true);
            let writes=global.writes;
            global.writes=[];
            let cli=find_phy(test.cfg,false);
            push(lookups,{selected:selected??null,cli:cli??null,writes});
        }
        for (let test in global.case_data.macs) {
            global.hw=test;
            let source=phy_open("phy0",test.radio);
            push(addresses,map(global.case_data.options, (args)=>source.macaddr_generate(args)));
        }
        printf("%J\\n",{lookups,addresses});
    """)
    path="/sys/devices/platform/wifi"
    a="00:11:22:ff:ff:f8"
    b="02:03:04:05:06:07"
    phys={"phy1":dict(index=1,path=path,selector=b),"phy0":dict(index=0,path=path,selector=a+"\n"),
            "phy2":dict(index=2,path=path+"-aux")}
    board=dict(wlan=dict(primary=dict(path="platform/wifi"),aux=dict(path="wifi-aux")))
    lookups=[]
    for cfg in [dict(phy="phy0"),dict(phy="missing"),dict(path="platform/wifi"),dict(path="wifi+1"),
                dict(path="wifi+2",phy="phy2"),dict(path="wifi-aux"),dict(phy="primary"),
                dict(phy="aux"),dict(macaddr=b.upper(),phy="phy0"),dict(macaddr=a,phy="phy1"),
                dict(path="wifi+1",macaddr=a,phy="phy2"),{}]:
        for info in [{},board]:
            lookups.append(dict(cfg=cfg,board=info))
    macs=[]
    for radio in [-1,0,1,2]:
        for mask in ["ff:ff:ff:ff:ff:ff","00:00:00:00:00:00","00:00:00:00:00:0f","00:00:00:00:00:ff"]:
            macs.append(dict(mac=a,radio=radio,addresses=[a,b],mask=mask))
    options=[dict(id=i,mbssid=mb,num_global=n,macaddr_base=base)
             for mb in [0,1] for n in [1,4,32] for base in ["",b] for i in [0,1,2,3,7,9,13,16,24,31]]
    payload=dict(phys=phys,lookups=lookups,macs=macs,options=options)
    p=subprocess.run([qemu,"-L",root,root/"usr/bin/ucode","-L",work,
                      "-D","case_data="+compact(payload),work/"identity.uc"],
                     cwd=work,capture_output=True,timeout=60,text=True)
    if p.returncode:raise RuntimeError(p.stderr[:1600])
    payload["expected"]=json.loads(p.stdout)
    print(len(lookups),"PHY resolution pairs;",len(macs)*len(options),"MAC derivations",flush=True)
    (folder/"identity.json").write_text(compact(payload))


def netlink(caps):
    """A split GET_WIPHY, encoded with the iw 6.17 UAPI, not Rust constants."""
    from struct import pack
    def u32(v):
        return pack("<I",v)
    def a(key,payload=b""):
        return pack("<HH",4+len(payload),key)+payload+bytes((-len(payload)) % 4)
    def part(payload):
        return a(1,u32(0))+payload
    chunks=[part(a(2,b"phy0\0")+a(121,a(6))+a(113,u32(7))+a(114,u32(3))+a(57,u32(0x000fac09)))]
    for index,band in enumerate(caps["wiphy_bands"]):
        if not band: continue
        def add(fields):
            chunks.append(part(a(22,a(index,fields))))
        add(a(4,pack("<H",band["ht_capa"]))+a(8,u32(band["vht_capa"])))
        for i,row in enumerate(band["iftype_data"]):
            fields=a(1,a(3))+a(2,bytes(row["he_cap_mac"]))+a(3,bytes(row["he_cap_phy"]))
            if "eht_cap_phy" in row:
                fields+=a(9,bytes(row["eht_cap_phy"]))
            add(a(9,a(i+1,fields)))
        for i,f in enumerate(band["freqs"]):
            add(a(1,a(i,a(1,u32(f["freq"]))+(a(2) if f["disabled"] else b""))))
    for i,r in enumerate(caps["radios"]):
        ranges=b"".join(a(2,a(1,u32(f["start"]))+a(2,u32(f["end"]))) for f in r["freq_ranges"])
        chunks.append(part(a(331,a(i+1,a(1,u32(r["index"]))+ranges))))
    return [chunk.hex() for chunk in chunks]


def detection(root,qemu,work,folder):
    def run(file,payload):
        p=subprocess.run([qemu,"-L",str(root),str(root/"usr/bin/ucode"),"-L",str(work),
                  "-D","case_data="+compact(payload),str(work/file)],cwd=work,capture_output=True,timeout=15,text=True)
        if p.returncode:raise RuntimeError(p.stderr[:1700])
        return p.stdout
    detect=(root/"usr/share/hostap/wifi-detect.uc").read_text()
    detect=detect.replace('from "fs"', 'from "fixturefs"').replace('from "/usr/share/hostap/common.uc"', 'from "hostcommon"')
    detect=detect.replace('let nl = require("nl80211");', 'global.files={}; let nl={const:{},request:function(){return [global.case_data.caps];}};')
    detect+='\nprint(global.files[board_file] ?? sprintf("%J",prev_board_data));\n'
    (work/"detect.uc").write_text(detect)
    config=(root/"lib/wifi/mac80211.uc").read_text().replace('from "fs"', 'from "fixturefs"')
    config=config.replace("import * as uci from 'uci';","let uci={cursor:function(){return {get_all:function(){return global.case_data.existing;}};}};")
    (work/"config.uc").write_text(config)
    samples=[]
    bands=CAPS["wiphy_bands"]
    defaults=dict(country="DE",ssids={"2g":dict(ssid="Lab",mac_count=1),"all":dict(ssid="Any")})
    radios=[dict(index=i,freq_ranges=[dict(start=a,end=b)]) for i,(a,b) in enumerate([(2400000,2500000),(5000000,5800000),(5900000,6100000)])]
    multi=dict(CAPS,radios=radios)
    for name,caps,board,existing in [
        ("all",CAPS,{},{}),
        ("2g",dict(CAPS,wiphy_bands=bands[:1]),dict(wlan=dict(defaults=defaults)),{}),
        ("6g",dict(CAPS,wiphy_bands=[None,None,None,bands[3]]),{},{}),
        ("multi",multi,dict(wlan=dict(defaults=defaults)),{}),
        ("named",multi,dict(wlan=dict(defaults=defaults,phy3={},ax=dict(path="platform/wifi",info={}))),{}),
        ("path",CAPS,{},dict(radio0={".type":"wifi-device","path":"soc/platform/wifi"})),
        ("skip-one",multi,{},dict(radio0={".type":"wifi-device","phy":"phy0","radio":"1"})),
        ("mac",CAPS,{},dict(radio0={".type":"wifi-device","macaddr":"02:1A:2B:3C:4D:50"}))
    ]:
        result=json.loads(run("detect.uc",dict(caps=caps,board=board)))
        script=run("config.uc",dict(board=result,existing=existing))
        edits=[]
        for line in script.splitlines():
            if not line.strip() or line=="commit wireless":continue
            kind,assignment=shlex.split(line)
            assert kind=="set"
            key,value=assignment.split("=",1)
            edits.append([key,value])
        samples.append(dict(name=name,wire=netlink(caps),board=board,existing=existing,result=result,edits=edits))
    (folder/"detect.json").write_text(compact(samples))
    print(f"{len(samples)} discovery/UCI transactions",flush=True)



def validation(root, qemu, work, folder):
    """Cover every property, including aliases and validator failures."""
    def sample(rule):
        if rule.get("enum"):
            return rule["enum"][0]
        if rule["type"]=="number":
            return str(rule.get("minimum",1))
        if rule["type"]=="boolean":
            return "1"
        if rule["type"]=="array":
            return [sample(rule.get("items",dict(type="string")))]
        return "sample"
    cases=[]
    count=0
    for kind in ("device","iface","station","vlan"):
        spec=json.loads((root/f"usr/share/schema/wireless.wifi-{kind}.json").read_bytes())["properties"]
        cases.append(dict(kind=kind,fields={}))
        for key, original in spec.items():
            count+=1
            target=original["default"] if original["type"]=="alias" else key
            rule=spec[target]
            values=[sample(rule),None]
            if rule.get("enum"):
                values.extend(rule["enum"])
                values.append(9999999 if rule["type"]=="number" else "not-a-choice")
            if rule["type"]=="boolean":
                values.extend(["0","yes",1,False])
            elif rule["type"]=="array":
                values.extend([[],sample(rule)[0]])
            elif rule["type"]=="number":
                values.extend(["-1","1.5",0])
                for limit,direction in [("minimum",-1),("maximum",1)]:
                    if limit in rule:
                        values.extend([rule[limit],rule[limit]+direction])
            for value in values:
                fields={key:value}
                if key!=target:
                    fields[target]=None
                row=dict(kind=kind,key=key,target=target,fields=fields)
                cases.append(row)
    for i in range(0,len(cases),120):
        batch=cases[i:i+120]
        p=subprocess.run([qemu,"-L",root,root/"usr/bin/ucode","-L",work,
                          "-D","case_data={}","-D","batch="+compact(batch),HERE/"validation.uc"],
                         cwd=work,capture_output=True,timeout=60,text=True)
        results=[json.loads(line[6:]) for line in p.stdout.splitlines() if line.startswith("CHECK=")]
        if p.returncode or len(results)!=len(batch):
            raise RuntimeError(f"validator replay {i}: {p.stderr[:1200]} {p.stdout[:350]}")
        for row,value in zip(batch,results):
            row["result"]=value
    print(count,"schema properties;",len(cases),"validation cases,",
          sum(r["result"] is None for r in cases),"throws",flush=True)
    (folder/"validation.json").write_text(compact(cases))


def boundaries(root, qemu, work):
    """Probe retained helper ABI and separate error/entropy branches.
    These are oracle assertions, not additional successful radio setups.
    """
    (work/"boundaries.uc").write_text("""
        import { phy_is_fullmac, wdev_set_radio_mask } from 'hostcommon';
        import { prepare } from 'wifi.iface';
        import { setup_failed } from 'wifi.netifd';
        global.radio='radio0';
        let iface={macaddr:'random',ifname:'probe0'};
        prepare(iface, 'phy0', 1, null);
        setup_failed('TEST_ONLY');
        let full=phy_is_fullmac('phy0');
        wdev_set_radio_mask('probe0', 2);
        printf('RESULT=%J',{iface,full,mask:global.mask,calls:global.calls});
    """)
    for soft in (True,False):
        payload=dict(boundaries=True,caps=dict(software_iftypes=dict(monitor=soft)))
        r=subprocess.run([qemu,"-L",root,root/"usr/bin/ucode","-L",work,
                          "-D","case_data="+compact(payload),work/"boundaries.uc"],
                         cwd=work,capture_output=True,timeout=30,text=True)
        if r.returncode:
            raise RuntimeError(r.stderr[:1500])
        value=json.loads(r.stdout.split("RESULT=")[-1])
        assert value==dict(iface=dict(macaddr="42:42:43:44:45:46",ifname="probe0",random_macaddr=True),
                           full=not soft,mask=dict(dev="probe0",vif_radio_mask=2),
                           calls=[["network.wireless","notify",
                                   dict(command=4,device="radio0",data=dict(retry=False))]]), value


def cli(root, qemu, folder):
    """Run the actual ash dispatcher with stub JSON and IPC boundaries."""
    busybox=root/"bin/busybox"
    assert hashlib.sha256(busybox.read_bytes()).hexdigest()=="aeeda86015e809106a5d247fd8504ac45e01bde0711f4d80af60fc2885ee923a"
    script=(root/"sbin/wifi").read_text()
    script=script.replace(". /lib/functions.sh", "include() { :; }")
    script=script.replace(". /usr/share/libubox/jshn.sh", r"""
cat() { while IFS= read -r line; do printf '%s\n' "$line"; done; }
touch() { :; }
ucode() { printf '%s\n' "$1"; }
uci() { IFS= read -r line && printf '%s\n' "$line"; }
json_init() { key=""; }
json_add_string() { key="$2"; }
json_dump() { printf '%s' "$key"; }
json_load() { :; }
json_get_keys() { devices="radio0 radio1"; }
json_select() { current="$1"; }
json_get_var() { if [ "$current" = radio0 ]; then up=1; else up="$LAST_UP"; fi; }
ubus() { printf '%s %s [%s]\n' "$2" "$3" "$4" >&2; }
""")
    rows=[]
    for cmd in ["","up","down","reconf","reload","status","isup","help","--help","detect","unknown","config"]:
        for selector in ("","radio0"):
            for last in ([1,0] if cmd=="isup" else [1]):
                result=subprocess.run([qemu,"-L",root,busybox,"ash","-c",script,"/sbin/wifi",cmd,selector],
                                       capture_output=True,text=True,timeout=30,
                                       env=dict(os.environ,LAST_UP=str(last)))
                if cmd=="config":
                    assert result.returncode==0 and result.stdout=="/usr/share/hostap/wifi-detect.uc\n/lib/wifi/mac80211.uc\n"
                rows.append(dict(command=cmd,device=selector,up=bool(last),code=result.returncode,
                                 out=result.stdout,err=result.stderr))
    (folder/"cli.json").write_text(compact(rows))
    print(len(rows),"ash dispatches",flush=True)


def receipt(env, package, name, sdk=False, fail=False):
    args=[REPO/"tools/cargo.sh","test","--locked","--manifest-path",REPO/package/"Cargo.toml"]
    if package=="components/netifd":
        args += ["--all-features","--bin","netifd-rs"]
        if sdk:
            args += ["--target","aarch64-unknown-linux-musl"]
    else:
        args += ["--bin","owrt-tools"]
    result=subprocess.run(args+[name,"--","--exact","--ignored","--nocapture"],cwd=REPO,
                          env=env,capture_output=True,text=True)
    passing=result.returncode==0 and f"test {name} ... ok" in result.stdout.splitlines()
    rejected=result.returncode!=0 and f"test {name} ... FAILED" in result.stdout.splitlines()
    if not (rejected if fail else passing):
        raise RuntimeError(f"missing receipt {name}: {result.stdout} {result.stderr}")
    if not fail:
        print(result.stdout.strip(),result.stderr.strip(),flush=True)


def verify(args, folder):
    root=args.root.resolve()
    folder=folder.resolve()
    env=dict(os.environ,OWRT_WIFI_CASES=str(folder),OWRT_WIFI_ROOT=str(root))
    # Do not let a sourced SDK set the host job's default target.
    env.pop("CARGO_BUILD_TARGET",None)
    env.pop("OWRT_WIFI_PROJECTED",None)
    env.pop("OWRT_WIFI_SWEEP",None)
    def run(**kwargs):
        receipt(env,"components/netifd","wifi::tests::oracle",**kwargs)
    run()
    if args.sdk:
        run(sdk=True)
    # Mutate one independently compared value in each class. A compile error,
    # an ignored name or an empty test filter never qualifies as a rejection.
    f=folder/"fixtures.json"
    original=f.read_bytes()
    try:
        for kind in ("file","pid","ifname","wpad","iw","up"):
            records=json.loads(original)
            item=records[0]
            record=item["expected"]
            calls=record["calls"]
            if kind=="file":
                record["files"][next(iter(record["files"]))]+="!"
            elif kind=="pid":
                next(r for r in calls if r[0]=="network.wireless" and r[1]=="notify" and r[2]["command"]==2)[2]["data"]["pid"]+=1
            elif kind=="ifname":
                next(r for r in calls if r[0]=="network.wireless" and r[1]=="notify" and "interface" in r[2])[2]["data"]["ifname"]="other"
            elif kind=="wpad":
                next(r for r in calls if r[0]=="hostapd")[2]["config"]="other"
            elif kind=="iw":
                record["commands"]=[v.replace("distance 0","distance 901") for v in record["commands"]]
            else:
                assert calls[-1][2]["command"]==0
                calls.pop()
            f.write_text(compact(records))
            run(fail=True)
            print("rejected control:",kind,flush=True)
    finally:
        f.write_bytes(original)
    for key in ("wdev","cli","validation","detect","teardown","identity"):
        f=folder/(key+".json")
        original=f.read_bytes()
        rows=json.loads(original)
        if key=="wdev":
            rows[0]["expected"]["created"][0]["iftype"]+=1
        elif key=="identity":
            rows["expected"]["addresses"][0][0]="wrong"
        elif key=="cli":
            rows[0]["err"]+="changed"
        elif key=="validation":
            rows[0]["result"]["beacon_int"]+=1
        elif key=="detect":
            rows[0]["edits"][0][1]="wrong"
        else:
            rows[0]["result"]["calls"][0][2]["phy"]="other"
        try:
            f.write_text(compact(rows))
            run(fail=True)
            print("rejected control:",key,flush=True)
        finally:
            f.write_bytes(original)
    if getattr(args, "projected", False):
        env["OWRT_WIFI_PROJECTED"]="1"
        run()
        if args.sdk:
            run(sdk=True)
        f=folder/"uci.cases"
        original=f.read_bytes()
        rows=json.loads(original)
        assert "option channel '36'" in rows[0]["text"]
        rows[0]["text"]=rows[0]["text"].replace("option channel '36'","option channel '44'")
        try:
            f.write_text(compact(rows))
            run(fail=True)
            print("rejected control: UCI channel",flush=True)
        finally:
            f.write_bytes(original)
    if args.matrix:
        assert args.apk
        env.update(OWRT_WIFI_MATRIX=str(args.matrix.resolve()),OWRT_WIFI_APK=str(args.apk.resolve()))
        receipt(env,"tools/owrt-tools","native_image::wan::tests::pinned_wireless_applet")
        for version in ("native","combined"):
            exe=args.matrix.resolve()/version
            def applet(*params):
                return subprocess.run([args.qemu,"-L",root,exe,"--wifi",*params],
                                      capture_output=True,text=True,timeout=30)
            assert applet("not-the-applet").returncode==2
            for row in json.loads((folder/"cli.json").read_text()):
                if row["command"] not in ("help","--help","detect","unknown"):
                    continue
                actual=applet("/sbin/wifi",row["command"],row["device"])
                assert (actual.returncode,actual.stdout,actual.stderr)==(row["code"],row["out"],row["err"]), (row,actual)
        print("18 SDK applet / invalid-dispatch checks",flush=True)


def controls(root, qemu, work, folder):
    """Separate override checks, not part of the frozen workload cohort."""
    def options():
        for mode in ("VHT80", "HE80", "HE160", "EHT160"):
            for tx in (True, False):
                for rx in (True, False):
                    yield f"{mode}-su-{int(tx)}{int(rx)}", dict(
                        htmode=mode, su_beamformer=tx, su_beamformee=rx)
        for key in ("ldpc greenfield short_gi_20 short_gi_40 tx_stbc max_amsdu dsss_cck_40 "
                    "rxldpc short_gi_80 short_gi_160 tx_stbc_2by1 mu_beamformer mu_beamformee "
                    "vht_txop_ps htc_vht rx_antenna_pattern tx_antenna_pattern he_su_beamformer "
                    "he_su_beamformee he_mu_beamformer he_twt_required he_bss_color_enabled "
                    "he_spr_psr_enabled").split():
            for value in (True, False):
                yield f"cap-{key}-{int(value)}", {"htmode": "HE160", key: value}
        for width in (1, 2):
            yield f"limit-{width}", dict(beamformer_antennas=width, beamformee_antennas=width)
    records = []
    for name, cfg in options():
        row = next(variants())
        row["config"]["config"].update(cfg)
        result = execute(root, qemu, work, row)
        records.append(dict(name=name, country=row["country"], mesh=row["mesh"],
                            input=row["config"], expected=result))
    assert len(records) == len({row["name"] for row in records}) == 64
    (folder/"controls.json").write_text(compact(records))
    print(len(records), "independent radio capability controls", flush=True)

def generate(root,qemu,folder,limit,instrument=None):
    check_pins(root)
    if instrument:
        root=instrument(root)
    with tempfile.TemporaryDirectory(prefix="wifi-fixture-") as temp:
        work=Path(temp)
        prepare(root,work)
        (folder/'wire.json').write_text(compact(netlink(CAPS)))
        teardown=[]
        for radio,token in [("radio0",dict(phy="phy0",radio=-1)),("radio0",dict(phy="phy0",radio=1)),("#mlo",{}),("radio0",{})]:
            row=next(variants())
            row["config"]["data"]=token
            teardown.append(dict(radio=radio,data=token,**execute(root,qemu,work,row,"teardown",radio)))
        (folder/"teardown.json").write_text(compact(teardown))
        detection(root,qemu,work,folder)
        identities(root,qemu,work,folder)
        cli(root,qemu,folder)
        boundaries(root,qemu,work)
        controls(root, qemu, work, folder)
        validation(root,qemu,work,folder)
        (folder/"dump.json").write_text(compact(execute(root,qemu,work,next(variants()),"dump")))
        records=[]
        for i,row in enumerate(variants()):
            if limit and i>=limit:break
            result=execute(root,qemu,work,row)
            records.append(dict(name=row["name"],country=row["country"],mesh=row["mesh"],input=row["config"],expected=result))
        driver.replay(root,qemu,folder,records)
        (folder/"fixtures.json").write_text(compact(records))
        print(f"{len(records)} pinned interpreter generations; "+str(sum(len(r["expected"]["files"]) for r in records))+" artifacts",flush=True)

if __name__=="__main__":
    p=argparse.ArgumentParser()
    p.add_argument("root",type=Path)
    p.add_argument("--qemu",default="qemu-aarch64")
    p.add_argument("--limit",type=int)
    p.add_argument("--out",type=Path)
    p.add_argument("--sdk",action="store_true",help="also replay on the cross-built test binary")
    p.add_argument("--matrix",type=Path,help="ELF directory from build.py")
    p.add_argument("--apk",type=Path,help="SDK host apk")
    p.add_argument("--projected",action="store_true",help="also compile and replay the baseline UCI projector")
    p.add_argument("--generate-only",action="store_true")
    args=p.parse_args()
    if args.limit and not args.generate_only:
        p.error("--limit only applies with --generate-only")
    if args.generate_only and not args.out:
        p.error("--generate-only requires --out")
    with tempfile.TemporaryDirectory(prefix="wifi-verify-") as tmp:
        folder=args.out or Path(tmp)
        folder.mkdir(exist_ok=True,parents=True)
        generate(args.root.resolve(),args.qemu,folder,args.limit)
        if args.projected:
            subprocess.run([sys.executable,"-B",HERE/"uci.py",args.root.resolve(),folder.resolve(),
                            "--qemu",args.qemu],check=True)
        if not args.generate_only:
            verify(args,folder)
