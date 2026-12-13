#!/usr/bin/env python3
"""Single-option render sweep on top of the original validation-only corpus."""
import argparse
import copy
import csv
import json
import os
from pathlib import Path
import tempfile

import check
import uci
from receipts import digest

KINDS = ("device", "iface", "station", "vlan")
MAC = "02:1a:2b:3c:4d:50"
VALUES = {
    "type": "mac80211", "phy": "phy0", "path": "platform/wifi", "bssid": MAC,
    "ifname": "ap-test", "ifname_prefix": "wl", "country_code": "DE", "country3": " ",
    "he_oper_chwidth": "2", "he_oper_centr_freq_seg0_idx": "50",
    "htmode": "HE160", "band": "5g", "hw_mode": "11a", "mode": "ap", "channel": "44",
    "radio": 0, "macaddr_base": MAC, "macaddr": MAC,
    "basic_rates": ["6000", "12000"], "basic_rate": ["6000", "12000"],
    "supported_rates": ["6000", "12000"], "scan_list": ["2412"], "chanlist": ["36", "44"],
    "beacon_rate": "6000", "txpower": 16, "distance": 900, "frag": 800, "rts": 800,
    "hostapd_options": ["ap_table_max_size=16"], "hostapd_bss_options": ["ap_max_inactivity=92"],
    "vid": "11", "iface": ["bss1"], "device": ["radio0"], "radios": [0],
    "network": ["lan"], "network_vlan": ["lan.7"], "mac": [MAC], "maclist": [MAC],
    "macfilter": "allow", "key": "synthetic-only", "encryption": "psk2+ccmp",
    "hessid": MAC, "mobility_domain": "1122", "own_ip_addr": "192.0.2.8",
    "radius_client_addr": "192.0.2.9", "auth_server_addr": ["192.0.2.2"],
    "acct_server_addr": ["192.0.2.3"], "transition_disable": ["sae"],
    "bssid_blacklist": [MAC], "bssid_whitelist": [MAC], "owe_transition_bssid": MAC,
    "eap_type": "ttls", "auth": "PAP", "beacon_int": 120,
    "airtime_sta_weight": [MAC + " 64"], "vendor_elements": ["010100"],
}


def sample(name, spec):
    if name in VALUES:
        return VALUES[name]
    if spec.get("enum"):
        return spec["enum"][0]
    if spec["type"] == "number":
        return min(spec.get("maximum", 65535), max(spec.get("minimum", 0), 2))
    if spec["type"] == "boolean":
        return not spec.get("default", False)
    if spec["type"] == "array":
        return [sample("", spec.get("items", {"type": "string"}))]
    return "lab"


def options(root):
    seed = {r["name"]: r for r in check.variants()}
    for kind in KINDS:
        path = root/f"usr/share/schema/wireless.wifi-{kind}.json"
        schema = json.loads(path.read_bytes())["properties"]
        for key, rule in schema.items():
            name = rule["default"] if rule["type"] == "alias" else key
            row = copy.deepcopy(seed["transition" if kind in ("station", "vlan") else "base"])
            row["name"] = f"{kind}:{key}"
            vif = row["config"]["interfaces"]["01"]
            if kind == "device":
                dst = row["config"]["config"]
            elif kind == "iface":
                dst = vif["config"]
            else:
                dst = vif["stas" if kind == "station" else "vlans"]["01"]["config"]
            value = sample(name, schema[name])
            if key != name:
                dst.pop(name, None)
            dst[key] = value
            yield row


EXTERNAL = {"iface:wpa_psk_file", "iface:sae_password_file"}


def operation():
    # User-specified HE fields win independently, including string "0",
    # except the HE compatibility half of a 320 MHz 6 GHz channel.
    for band, mode, ch in [("2g", "HE20", "6"), ("5g", "HE80", "36"),
                           ("6g", "EHT160", "37"), ("6g", "EHT320", "37")]:
        for width, center in [("0", "0"), ("2", "50"), ("", "")]:
            row = next(check.variants())
            row["name"] = f"op:{band}-{mode}-{width or 'empty'}"
            row["config"]["config"].update(band=band, channel=ch, htmode=mode,
                                           he_oper_chwidth=width, he_oper_centr_freq_seg0_idx=center)
            yield row


def generate(root, qemu, folder):
    rows = []
    schema = list(options(root))
    names = {case["name"] for case in schema}
    assert len(schema) == len(names) == 452 and EXTERNAL <= names
    with tempfile.TemporaryDirectory(prefix="wifi-sweep-") as temp:
        work = Path(temp)
        check.prepare(root, work)
        for case in [*schema, *operation()]:
            if case["name"] in EXTERNAL:
                continue
            result = check.execute(root, qemu, work, case)
            rows.append(dict(name=case["name"], country=case["country"], mesh=case["mesh"],
                             input=case["config"], expected=result))
            if len(rows) % 50 == 0:
                print(len(rows), "renders", flush=True)
    assert len(rows) == len({row["name"] for row in rows}) == 462
    (folder/"sweep.cases").write_text(check.compact(rows))
    return rows


def names_before_colon(root):
    # merge_attrs splits the dump's "name:validator" syntax. Check the
    # actual UCI keys as well as the four intentionally malformed literals.
    for row in options(root):
        if row["name"] not in uci.INVALID_NAMES:
            continue
        _, key, validator = row["name"].split(":")
        fields = row["config"]["interfaces"]["01"]["config"]
        fields[key] = fields.pop(f"{key}:{validator}")
        row["name"] = f"uci:{key}"
        yield row


def materialize(root, qemu, folder):
    generate(root, qemu, folder)
    rows = [c for c in [*options(root), *operation()] if c["name"] not in EXTERNAL]
    rows.extend(names_before_colon(root))
    with tempfile.TemporaryDirectory(prefix="wifi-sweep-uci-") as temp:
        result = uci.project(root, qemu, folder, Path(temp), rows)
    (folder/"sweep.uci").write_text(check.compact(result))


def verify(root, folder, out, sdk):
    env = dict(os.environ, OWRT_WIFI_SWEEP="1", OWRT_WIFI_CASES=str(folder),
               OWRT_WIFI_ROOT=str(root), OWRT_WIFI_PROJECTED="1")
    env.pop("CARGO_BUILD_TARGET", None)
    for target in [False, True] if sdk else [False]:
        check.receipt(env, "components/netifd", "wifi::tests::oracle", sdk=target)
    ledger(root, folder, out)


def ledger(root, folder, out):
    direct = json.loads((folder/"sweep.cases").read_bytes())
    projected = json.loads((folder/"sweep.uci").read_bytes())
    expect = {c["name"] for c in [*options(root), *operation()]} - EXTERNAL
    assert len(direct) == len(expect) == 462 and {c["name"] for c in direct} == expect
    with out.open("x", newline="") as file:
        csvout = csv.writer(file, lineterminator="\n")
        csvout.writerow(["name", "disposition", "direct_sha256", "projected_sha256"])
        assert len(projected) == 466
        for row, u in zip(direct, projected[:462], strict=True):
            name = row["name"]
            assert name == u["name"] and (u["document"] == "null") == (name in uci.INVALID_NAMES)
            if name in uci.INVALID_NAMES:
                state = "direct; invalid UCI key"
            elif name in ("device:disabled", "iface:disabled"):
                assert not u["input"]["interfaces"] and row["expected"] != u["expected"]
                state = "UCI omits disabled VIF"
            elif name == "op:2g-HE20-empty":
                # Writing an empty UCI value removes that option, unlike
                # passing an explicit empty string directly to the renderer.
                for field in ("he_oper_chwidth", "he_oper_centr_freq_seg0_idx"):
                    assert row["input"]["config"][field] == "" and field not in u["input"]["config"]
                assert row["expected"] != u["expected"]
                state = "UCI omits empty options"
            else:
                assert row["expected"] == u["expected"], name
                state = "identical oracle outputs"
            csvout.writerow([name, state, digest(row), digest(u)])
        for row, u in zip(names_before_colon(root), projected[462:], strict=True):
            name = row["name"]
            assert name == u["name"] and u["document"] != "null"
            key = name.split(":")[1]
            assert key in u["input"]["interfaces"]["01"]["config"]
            csvout.writerow([name, "UCI key before validator suffix", "", digest(u)])
        for name in sorted(EXTERNAL):
            csvout.writerow([name, "external file owner; preflight test", "", ""])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("cases", type=Path)
    p.add_argument("--qemu", default="qemu-aarch64")
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--sdk", action="store_true")
    args = p.parse_args()
    root = args.release.resolve()
    folder = args.cases.resolve()
    check.check_pins(root)
    materialize(root, args.qemu, folder)
    verify(root, folder, args.out, args.sdk)
