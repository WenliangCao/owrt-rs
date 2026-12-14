#!/usr/bin/env python3
"""Second independent path: UCI text -> BASE projector -> published ucode.

Uses the project interpreter fixture boundaries, not the hand-authored
handler JSON input. No radio, package installation or daemon startup.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from build import source
from check import HERE, REPO, check_pins, compact, execute, prepare, variants


def uci(config):
    records = []

    def quote(v):
        value = str(int(v) if isinstance(v, bool) else v)
        assert not any(c in value for c in "\x00\r\n")
        return "'"+value.replace("'", "'\\''")+"'"

    def section(kind, name, fields):
        records.append(f"config wifi-{kind} "+quote(name))
        for key, value in fields.items():
            if key == "radios" or value is None:
                continue
            if isinstance(value, list):
                records.extend(f"\tlist {key} {quote(v)}" for v in value)
            else:
                records.append(f"\toption {key} {quote(value)}")

    section("device", "radio0", config["config"])
    # These are not allowed to acquire a position or an ordinal.
    section("iface", "orphan", dict(device="missing", mode="ap", ssid="unattached"))
    section("iface", "disabled", dict(device="radio0", mode="ap", disabled=True))
    for vif in config["interfaces"].values():
        section("iface", vif["name"], dict(vif["config"], device="radio0"))
        for key, kind in [("vlans", "vlan"), ("stas", "station")]:
            for child in vif[key].values():
                section(kind, child["name"], dict(child["config"], iface=vif["name"]))
    return "\n".join(records)+"\n"


def reference(work, folder, samples):
    tree = work/"source"
    tree.mkdir()
    source(tree, True)
    manifest = tree/"netifd/Cargo.toml"
    shutil.copyfile(HERE/"uci.rs", tree/"netifd/examples/uci-fixture.rs")
    env = dict(os.environ)
    env.pop("CARGO_BUILD_TARGET", None)
    subprocess.run([REPO/"tools/cargo.sh", "build", "--locked", "--example",
                    "uci-fixture", "--manifest-path", manifest], cwd=REPO, check=True, env=env)
    command = work/"handlers"
    command.mkdir()
    shutil.copyfile(folder/"dump.json", command/"dump.json")
    script = command/"mac80211.sh"
    script.write_text("#!/bin/sh\nexec cat dump.json\n")
    script.chmod(0o755)
    paths = []
    for i, text in enumerate(samples):
        path = work/f"c{i}"
        path.mkdir()
        (path/"wireless").write_text(text)
        paths.append(path)
    example = tree/"netifd/target/debug/examples/uci-fixture"
    out = subprocess.check_output([example, command, *paths], cwd=work, text=True)
    records = out.splitlines()
    assert len(records) == len(samples)
    return records


# Literal schema entries containing a colon are not UCI option names.
# Require the baseline reader to reject exactly these textual sections.
INVALID_NAMES = {"iface:password:wpakey", "iface:port:port", "iface:server:host", "iface:ssid:string"}


def project(root, qemu, folder, work, rows):
    samples = [uci(row["config"]) for row in rows]
    documents = reference(work, folder, samples)
    prepare(root, work)
    results = []
    for row, text, doc in zip(rows, samples, documents, strict=True):
        assert (doc == "null") == (row["name"] in INVALID_NAMES), row["name"]
        if doc == "null":
            results.append(dict(name=row["name"], text=text, document=doc))
            continue
        original = row["config"]
        cfg = row["config"] = json.loads(doc)
        row["country"] = cfg["config"].get("country", "")
        cfg["data"] = original["data"]
        # The bridge is provided by netifd after projection. Bind a known
        # fixture bridge to AP and WDS exactly where that topology requested it.
        # A disabled radio remains visible with zero associated VIFs;
        # a disabled BSS itself never receives an ordinal.
        if row["name"] in ("device:disabled", "iface:disabled"):
            assert not cfg["interfaces"]
        else:
            assert list(cfg["interfaces"]) == list(original["interfaces"]), row["name"]
        for key, vif in cfg["interfaces"].items():
            before = original["interfaces"][key]
            assert vif["name"] == before["name"]
            for field in ("bridge", "bridge-ifname"):
                if field in before:
                    vif[field] = before[field]
        expected = execute(root, qemu, work, row)
        results.append(dict(name=row["name"], text=text, document=doc,
                            country=row["country"], mesh=row["mesh"], input=cfg, expected=expected))
        if len(results) % 100 == 0:
            print(len(results), "UCI replays generated", flush=True)
    return results


def projected(root, qemu, folder, work):
    results = project(root, qemu, folder, work, list(variants()))
    (folder/"uci.cases").write_text(compact(results))
    print(len(results), "UCI -> pinned projector -> published handler traces", flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("cases", type=Path, help="directory with the output of check.py")
    p.add_argument("--qemu", default="qemu-aarch64")
    args = p.parse_args()
    root = args.release.resolve()
    check_pins(root)
    with tempfile.TemporaryDirectory(prefix="wifi-uci-") as directory:
        projected(root, args.qemu, args.cases.resolve(), Path(directory).resolve())
