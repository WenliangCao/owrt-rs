#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Capture one normal OpenWrt FE build, then compare two private evidence sets."""
import argparse
import hashlib
import json
import lzma
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess as sp
import sys
import tempfile

HERE = Path(__file__).resolve().parent
CHECK = HERE / "openwrt-check.py"
helpers = runpy.run_path(str(CHECK))
sha, require = helpers["sha"], helpers["require"]
FIT = "xiaomi_mi-router-ax3000t-kernel.bin"
DTB = "image-mt7981b-xiaomi-mi-router-ax3000t.dtb"
EQUAL = ("openwrt.config", ".config.set", ".config", "vdso.so", "Module.symvers", DTB, "installed")


def manifest():
    """Reconstruct prepare.sh's LC_ALL=C manifest from the checked-out FE."""
    fe = HERE.parent
    files = []
    for ext in ("h", "c", "mk", "sha256", "lds", "awk", "patch"):
        files.extend(sorted(fe.glob("*." + ext)))
    files.append(fe / "stage.sh")
    files.extend(sorted((fe / "src").glob("*.rs")))
    lines = [sha(p) + "  " + p.relative_to(fe).as_posix() for p in files]
    lines.append(sha(fe / "openwrt/filogic.mk") + "  build.inc")
    return ("\n".join(lines) + "\n").encode()


def record(tree, mode, out):
    """Preserve the checks, not a second extract of the whole kernel tree."""
    require(not out.exists() and not out.is_symlink(), "expected a new record directory")
    kdir = tree / "build_dir/target-aarch64_cortex-a53_musl/linux-mediatek_filogic"
    linux = kdir / "linux-6.12.112"
    if mode == "rust":
        bundle = tree / "target/linux/mediatek/owrt-fe"
        require((bundle / "MANIFEST").read_bytes() == manifest(), "Rust source revision")
    result = sp.check_output([sys.executable, "-B", CHECK, tree, mode])
    packages = list(kdir.glob("*/ipkg-aarch64_cortex-a53/*"))
    paths = sorted(p.relative_to(kdir).as_posix() for pkg in packages for p in pkg.rglob("*")
                   if not p.is_symlink() and p.is_file() and
                   (p.suffix == ".ko" or p.match("mt7981*.bin")))
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
        d = Path(tmp)
        for name in (".config.set", ".config", ".vermagic", "System.map", "Module.symvers",
                     "arch/arm64/boot/Image", "arch/arm64/kernel/vdso/vdso.so", "vmlinux"):
            shutil.copyfile(linux / name, d / Path(name).name)
        shutil.copyfile(tree / ".config", d / "openwrt.config")
        for name in (DTB, FIT):
            shutil.copyfile(kdir / name, d / name)
        (d / "installed").write_text("".join(sha(kdir / p) + "  ./" + p + "\n" for p in paths))
        if (tree / "target/linux/mediatek/fe-sdk.config").exists():
            # Kbuild builds many more modules than the packages selected for
            # this board. Keep the unstripped module evidence separate.
            order = linux / "modules.order"
            require(sha(order) == "e62342cc4e5b9aca4dec68c1d80e77a61fef8ce94d473e033b0a588df274e064",
                    "Filogic kernel module selection")
            modules = [Path(p).with_suffix(".ko") for p in order.read_text().splitlines()]
            (d / "kbuild").write_text("".join(f"{sha(linux / p)}  {p}\n" for p in modules))
        (d / "result").write_bytes(result)
        inspect(d, mode)
        d.rename(out)
    print("FE-EVIDENCE-PASS", mode)


def callbacks(d):
    """Compare final function pointers, not just symbol presence or source text."""
    names = ("mtk_netdev_ops", "mtk_ethtool_ops", "mtk_phylink_ops")
    nm = os.environ.get("CROSS_COMPILE", "") + "nm"
    symbols = [s.split() for s in sp.check_output(
        [nm, "-S", "--defined-only", d / "vmlinux"], text=True).splitlines()]
    base, = [int(s[0], 16) for s in symbols if s[-1] == "_text"]
    functions = {int(s[0], 16): s[-1] for s in symbols if s[-2] in ("t", "T")}
    image = (d / "Image").read_bytes()
    aliases = dict(zip(("fe_link_select_pcs", "fe_link_mac_config", "fe_link_mac_prepare",
                        "fe_link_mac_finish", "fe_link_mac_down", "fe_link_mac_up"),
                       ("mtk_mac_select_pcs", "mtk_mac_config", "mtk_mac_prepare",
                        "mtk_mac_finish", "mtk_mac_link_down", "mtk_mac_link_up"), strict=True))
    result = {}
    for symbol in symbols:
        if symbol[-1] not in names:
            continue
        addr, size, _, name = symbol
        offset, length = int(addr, 16) - base, int(size, 16)
        data = image[offset:offset + length]
        require(len(data) == length and length % 8 == 0, "table layout: " + name)
        words = [int.from_bytes(data[i:i + 8], "little") for i in range(0, length, 8)]
        labels = {i: functions.get(w) for i, w in enumerate(words) if w}
        # DSA's tag_mtk also has a file-local object named mtk_netdev_ops.
        if name == "mtk_netdev_ops" and "mtk_open" not in labels.values():
            continue
        require(name not in result and all(labels.values()), "unresolved or duplicate " + name)
        result[name] = {i: aliases.get(fn, fn) for i, fn in labels.items()}
    enabled = "CONFIG_NET_POLL_CONTROLLER=y" in (d / ".config").read_text().splitlines()
    require(set(result) == set(names), "missing callback table")
    require([len(result[name]) for name in names] == [16 + int(enabled), 16, 6], "callback count")
    require("mtk_eth_setup_tc" in result["mtk_netdev_ops"].values(), "TC callback registration")
    require(("mtk_poll_controller" in result["mtk_netdev_ops"].values()) == enabled,
            "netpoll callback registration")
    return result


def inspect(d, mode):
    result = (d / "result").read_text().splitlines()
    require(result[-1] == "FE-OPENWRT-PASS " + mode, mode + " source check")
    module_lines = [s for s in result if s.startswith("modules=")]
    apk = [s for s in result if s.startswith("apk_metadata ")]
    require(len(apk) == 1 and len(module_lines) == 2, "package evidence incomplete")
    raw = (d / "installed").read_text().splitlines()
    modules = sorted(s[:64] + "  " + Path(s[66:]).name + "\n" for s in raw if s.endswith(".ko"))
    firmware = [s for s in raw if re.search(r"/mt7981[^/]*\.bin$", s)]
    require(len(raw) == len(set(raw)) == len(modules) + len(firmware), "duplicate/unknown artifact")
    require(len(firmware) == 3, "missing MT7981 image")
    module_sha = hashlib.sha256("".join(sorted(modules, key=lambda s: s[66:])).encode()).hexdigest()
    require(module_lines[-1].startswith(f"modules={len(modules)} ") and
            module_lines[-1].endswith(" " + module_sha), "installed list vs module report")
    # OpenWrt's ABI version is a packaging discriminator, not a signature.
    joint = [s for s in result if s.startswith("companions ")]
    manifests = b""
    selection = None
    if joint:
        selection = joint[0].split()[1]
        manifests = helpers["companion_manifest"](selection)
        require(joint == ["companions " + selection + " " + hashlib.sha256(manifests).hexdigest()],
                "provider fingerprint")
    if mode == "rust":
        manifests += manifest()
    epoch = helpers["package_id"](d / ".config.set", manifests)
    require((d / ".vermagic").read_text().strip() == epoch, mode + " package ID")
    choices = re.findall(r"^CONFIG_PACKAGE_kmod-[^=]+=([ym])$", (d / "openwrt.config").read_text(), re.M)
    require(f"kernel=6.12.112~{epoch}-r1 selected_kmods={choices.count('y')} "
            f"packaged_kmods={len(choices)}" in result and int(apk[0].split()[1]) == len(choices) + 1,
            mode + " package version/count")
    for label, name in ((".config", "openwrt.config"), (".config.set", ".config.set"),
                        ("Linux .config", ".config"), ("Image", "Image"),
                        ("built.dtb", DTB), (FIT, FIT)):
        path = d / name
        require(f"{label} {path.stat().st_size} {sha(path)}" in result, "source check vs " + label)
    with tempfile.TemporaryDirectory() as work:
        payload, dtb = helpers["unpack_fit"](d / FIT, Path(work) / "fit")
        require(lzma.decompress(payload.read_bytes()) == (d / "Image").read_bytes(), "FIT Image")
        require(dtb.read_bytes() == (d / DTB).read_bytes(), "FIT FDT")
        compressed = payload.stat().st_size
    symbols = {name: (int(addr, 16), kind) for line in (d / "System.map").read_text().splitlines()
               if len(parts := line.split()) == 3 for addr, kind, name in [parts]}
    for sym in ("mtk_probe", "mtk_napi_tx"):
        require(symbols[sym][1] == ("T" if mode == "rust" else "t"), "unexpected FE entry")
    require(("fe_os_allocate" in symbols) == (mode == "rust"), "unexpected platform owner")
    require("fe_direct_init" not in symbols, "test objects in normal build")
    sizes = sp.check_output([os.environ.get("CROSS_COMPILE", "") + "size", d / "vmlinux"],
                            text=True).splitlines()[1].split()
    image = (d / "Image").stat().st_size
    require(symbols["_edata"][0] - symbols["_text"][0] == image, "arm64 Image span")
    measured = dict(zip(("text", "data", "bss"), map(int, sizes[:3]), strict=True))
    measured.update(image=image, lzma=compressed, fit=(d / FIT).stat().st_size,
                    rodata_start=symbols["__start_rodata"][0] - symbols["_text"][0],
                    end=symbols["_end"][0] - symbols["_text"][0])
    common = {key: sha(d / key) for key in EQUAL}
    sdk = [s for s in result if s.startswith("sdk_config ")]
    if sdk:
        built = (d / "kbuild").read_text().splitlines()
        require(len(built) == len({row[66:] for row in built}) == 1141, "Kbuild modules")
        common.update(kbuild_modules=len(built), kbuild_sha256=sha(d / "kbuild"))
        for name in ("public_kernel", "public_kmods"):
            row, = [s for s in result if s.startswith(name + " ")]
            common[name] = json.loads(row.split(" ", 1)[1])
        # Official Filogic SDK Module.symvers, sorted bytewise by row.
        # MODVERSIONS is off; match names, providers, visibility and
        # namespaces, not CRCs or runtime ABI compatibility.
        source = (d / "Module.symvers").read_bytes().splitlines(keepends=True)
        if joint:
            common.update(providers=selection, companions=joint[0].split()[2], exported_rows=len(source))
        if selection in ("wed", "stack"):
            # #84 changes the embedded layout and exports two additional
            # queries. The other 13,966 SDK records must remain untouched.
            old = helpers["WED_OPS"]
            for name in (old + helpers["WED_TAG"], "mtk_wed_ax3000t_profile", "mtk_wed_radio_isolated"):
                source.remove(f"0x00000000\t{name}\tvmlinux\tEXPORT_SYMBOL_GPL\t\n".encode())
            source.append(f"0x00000000\t{old}\tvmlinux\tEXPORT_SYMBOL_GPL\t\n".encode())
        digest = hashlib.sha256(b"".join(sorted(source))).hexdigest()
        require(digest == "897e10430e15a20d5a305ab4be59621d6f98633a75ddf36f973124f48ddd3f7b",
                "exports differ from SDK")
        common.update(sdk_config=sdk[0], sdk_exports_sha256=digest, sdk_exports=len(source))
    common.update(callbacks=callbacks(d), normalized_apks=apk[0], module_sets=module_lines,
                  installed_packages=choices.count("y"), optional_packages=choices.count("m"))
    return common, {"package_abi": epoch, "image_sha256": sha(d / "Image"),
                    "fit_sha256": sha(d / FIT), "bytes": measured}


def compare(c_path, rust_path):
    a, c = inspect(c_path, "c")
    b, rust = inspect(rust_path, "rust")
    require(a.keys() == b.keys(), "mismatched provider profile")
    for key in a:
        require(a[key] == b[key], "unmatched input or companion artifact: " + key)
    require(c["package_abi"] != rust["package_abi"], "ambiguous package identity")
    delta = {k: rust["bytes"][k] - n for k, n in c["bytes"].items()}
    return {"same": a, "c": c, "rust": rust, "rust_minus_c_bytes": delta,
            "rust_manifest_sha256": hashlib.sha256(manifest()).hexdigest()}


def matrix(args):
    """Compare complete FE pairs. Never add separate FIT deltas."""
    inputs = {"CC": (args.ccc, args.rcc), "RR": (args.crr, args.rrr)}
    if args.ppe:
        inputs["RC"] = args.ppe
    if args.wed:
        inputs["CR"] = args.wed
    selection = {"CC": None, "RR": "stack", "RC": "ppe", "CR": "wed"}
    pairs = {tag: compare(*paths) for tag, paths in inputs.items()}
    stock, arms = pairs["CC"]["same"], {}
    for tag, pair in pairs.items():
        a = pair["same"]
        require(a.get("providers") == selection[tag], "wrong PPE or WED arm: " + tag)
        for key in ("openwrt.config", ".config.set", ".config", "vdso.so", DTB, "callbacks",
                    "installed_packages", "optional_packages", "sdk_config", "sdk_exports_sha256",
                    "kbuild_modules", "kbuild_sha256", "public_kernel"):
            require(a[key] == stock[key], "different matrix inputs or callbacks: " + key)
        # Within each WED radio ABI, changing the flow provider must not
        # change module, firmware, normalized package or export identities.
        radio = pairs["RR" if tag[-1] == "R" else "CC"]["same"]
        for key in ("installed", "normalized_apks", "Module.symvers"):
            require(a[key] == radio[key], "different " + tag + " " + key)
        arms["C" + tag], arms["R" + tag] = pair["c"], pair["rust"]

    def products(d):
        return {s[66:]: s[:64] for s in (d / "installed").read_text().splitlines()}

    old, new = products(args.ccc), products(args.crr)
    require(old.keys() == new.keys(), "different matrix module or firmware set")
    changed = {Path(p).name: {"stock": old[p], "wed": new[p]} for p in old if old[p] != new[p]}
    require(set(changed) == {"mt76.ko", "mt76-connac-lib.ko", "mt7915e.ko"}, "radio boundaries")
    ids = {key: row["package_abi"] for key, row in arms.items()}
    require(len(set(ids.values())) == len(arms), "ambiguous kernel package identity")
    sizes = {key: row["bytes"] for key, row in arms.items()}
    delta = {key: {k: v - sizes["CCC"][k] for k, v in row.items()} for key, row in sizes.items()}
    return dict(order="FE/PPE/WED", package_abi=ids, bytes=sizes, delta_from_CCC=delta,
                modules=sum(p.endswith(".ko") for p in old), changed=changed,
                identical_firmware=sum(p.endswith(".bin") for p in old))


def main():
    os.environ["LC_ALL"] = "C"
    arg = argparse.ArgumentParser(description=__doc__)
    commands = arg.add_subparsers(dest="action", required=True)
    capture = commands.add_parser("record")
    capture.add_argument("mode", choices=("c", "rust"))
    capture.add_argument("tree", type=Path)
    capture.add_argument("out", type=Path)
    pair = commands.add_parser("compare")
    pair.add_argument("c", type=Path)
    pair.add_argument("rust", type=Path)
    table = commands.add_parser("matrix")
    for key in ("ccc", "rcc", "crr", "rrr"):
        table.add_argument(key, type=Path)
    table.add_argument("--ppe", nargs=2, type=Path, metavar=("CRC", "RRC"))
    table.add_argument("--wed", nargs=2, type=Path, metavar=("CCR", "RCR"))
    args = arg.parse_args()
    if args.action == "record":
        record(args.tree.resolve(), args.mode, args.out)
        return
    result = matrix(args) if args.action == "matrix" else compare(args.c, args.rust)
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
