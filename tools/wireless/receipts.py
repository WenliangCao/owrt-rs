#!/usr/bin/env python3
"""Index only synthetic results. Never print credentials or board files."""
import argparse
from collections import Counter
import csv
import hashlib
import json
from pathlib import Path

from check import check_pins, compact

KINDS = ("device", "iface", "station", "vlan")
CLOSED = {"adhoc-secured", "mesh-secured", "sta-compat", "sta-mixed-eap"}


def digest(row):
    return hashlib.sha256(compact(row).encode()).hexdigest()


def explicit(row):
    fields = {kind: set() for kind in KINDS}
    fields["device"].update(row["input"]["config"])
    for iface in row["input"]["interfaces"].values():
        fields["iface"].update(iface["config"])
        for kind, key in [("station", "stas"), ("vlan", "vlans")]:
            for section in iface[key].values():
                fields[kind].update(section["config"])
    return {(kind, key) for kind in KINDS for key in fields[kind]}


def difference(a, b):
    """Explain every difference *between input cohorts*, independent of Rust."""
    before, after = a["expected"], b["expected"]
    if before == after:
        return "identical"
    assert before["calls"] == after["calls"] and before["commands"] == after["commands"]
    files = before["files"].copy()
    edits = 0
    if a["country"] != b["country"]:
        reason = "status country"
        old, new = (f"country_code={r['country']}\n" for r in (a, b))
    else:
        reason = "not in handler dump"
        old, new = "disable_pmksa_caching=0\n", ""
        key = "disable_pmksa_caching"
        assert key in a["input"]["interfaces"]["01"]["config"]
        assert key not in b["input"]["interfaces"]["01"]["config"]
    for path, data in files.items():
        edits += data.count(old)
        files[path] = data.replace(old, new)
    assert edits == 1 and files == after["files"], a["name"]
    return reason


def inventory(root, cases, out):
    check_pins(root)
    def load(f):
        return json.loads((cases/f).read_bytes())
    original, projected = load("fixtures.json"), load("uci.cases")
    assert len(original) == len(projected) == 128
    direct, from_uci, differences = Counter(), Counter(), Counter()
    seen = set()
    with (out/"cases.csv").open("x") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow("case native_verdict release_files cohort_difference handler_sha256 uci_sha256".split())
        for a,b in zip(original, projected, strict=True):
            name = a["name"]
            assert name == b["name"] and name not in seen
            seen.add(name)
            reason = difference(a,b)
            differences[reason] += 1
            if name not in CLOSED:
                direct.update(explicit(a))
                from_uci.update(explicit(b))
            writer.writerow([name, "closed" if name in CLOSED else "match",
                             len(a["expected"]["files"]), reason, digest(a), digest(b)])
    assert CLOSED <= seen
    print("Cohort comparison", dict(differences))
    controls = load("controls.json")
    assert len(controls) == len({row["name"] for row in controls}) == 64
    with (out/"overrides.csv").open("x") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow("case su_beamformer sounding_dimension su_beamformee bf_antenna handler_sha256".split())
        for row in controls:
            lines = row["expected"]["files"]["/var/run/hostapd-phy0.conf"].splitlines()
            caps, = [line for line in lines if line.startswith("vht_capab=")]
            roles = []
            for name, field in [("SU-BEAMFORMER", "SOUNDING-DIMENSION"), ("SU-BEAMFORMEE", "BF-ANTENNA")]:
                active = f"[{name}]" in caps
                values = [i for i in range(1,5) if f"[{field}-{i}]" in caps]
                assert len(values) == int(active)
                assert active == row["input"]["config"].get(name.replace("-","_").lower(), True)
                roles.extend([int(active), values[0] if active else ""])
            writer.writerow([row["name"], *roles, digest(row)])
    probes, throws = Counter(), Counter()
    records = load("validation.json")
    for row in records:
        if "key" not in row:
            continue
        key = row["kind"], row["key"]
        probes[key] += 1
        throws[key] += row["result"] is None
    assert len(probes) == 452 and sum(probes.values())+4 == len(records) == 2181
    assert sum(throws.values()) == 103
    with (out/"properties.csv").open("x") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow("kind key type validation_probes throws direct_setups_explicit uci_setups_explicit".split())
        for kind in KINDS:
            props = json.loads((root/f"usr/share/schema/wireless.wifi-{kind}.json").read_bytes())["properties"]
            assert set(props) == {key for tag,key in probes if tag == kind}
            for name, spec in props.items():
                k = kind, name
                writer.writerow([*k,spec["type"],probes[k],throws[k],direct[k],from_uci[k]])
            print(kind, len(props), "properties; explicit in any accepted setup:",
                  *(sum(c[kind,name] > 0 for name in props) for c in [direct, from_uci]))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("cases", type=Path)
    p.add_argument("--out", type=Path, required=True, help="directory for three new CSVs")
    args = p.parse_args()
    inventory(args.release, args.cases, args.out)
