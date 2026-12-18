# SPDX-License-Identifier: GPL-2.0-only
# Adapted from owrt-rs 8fdf0be15f53, packaging/kernel/ppe/tests;
# Paired FE builds select the same PPE/WED providers in both arms.
"""Inspect source-built FIT/APKs and two hash-pinned public AX3000T images."""
from collections import Counter
from functools import cache
import hashlib
import json
import lzma
import os
from pathlib import Path
import re
import stat
import subprocess as sp
import sys
import tarfile
import tempfile
import zlib


def require(ok, label):
    if not ok:
        raise SystemExit("FE build check: " + label)


def output(*args):
    return sp.check_output(args, text=True)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def unpack_fit(path, dest):
    k, f, c = "/images/kernel-1", "/images/fdt-1", "/configurations/config-1"
    props = output("fdtget", "-ts", path, "/configurations", "default", c, "kernel", c, "fdt",
                   k, "type", k, "arch", k, "os", k, "compression", f, "type", f, "arch", f, "compression")
    require(props.split() == "config-1 kernel-1 fdt-1 kernel arm64 linux lzma flat_dt arm64 none".split(),
            "FIT boot configuration")
    addr = output("fdtget", "-tx", path, k, "load", k, "entry").split()
    require(addr == ["48000000", "48000000"], "FIT kernel load/entry")
    for index, (node, suffix) in enumerate([(k, ".lzma"), (f, ".dtb")]):
        target = dest.with_suffix(suffix)
        output("dumpimage", "-T", "flat_dt", "-p", str(index), "-o", target, path)
        data = target.read_bytes()
        # Upstream FIT integrity fields, not a signature.
        expected = [("crc32", zlib.crc32(data).to_bytes(4, "big")),
                    ("sha1", hashlib.sha1(data, usedforsecurity=False).digest())]
        for number, (algo, digest) in enumerate(expected, 1):
            tag = f"{node}/hash-{number}"
            require(output("fdtget", "-ts", path, tag, "algo").strip() == algo, tag)
            value = output("fdtget", "-tbu", path, tag, "value").split()
            require(bytes(map(int, value)) == digest, tag + " integrity")
    return dest.with_suffix(".lzma"), dest.with_suffix(".dtb")


def normalized(dtb):
    return output("dtc", "-q", "-I", "dtb", "-O", "dts", "-s", dtb)


def reference(tmp, var, digest):
    image = Path(os.environ[var])
    require(sha(image) == digest, var + " SHA256")
    dest = tmp / var
    dest.mkdir()
    with tarfile.open(image) as archive:
        for member in ("kernel", "root"):
            src = archive.extractfile("sysupgrade-xiaomi_mi-router-ax3000t/" + member)
            (dest / member).write_bytes(src.read())
    output("unsquashfs", "-processors", "1", "-no-xattrs", "-d", dest / "fs", dest / "root",
           "lib/apk/packages/*.list",
           "lib/firmware/mediatek/mt7981*.bin", "lib/firmware/inside-secure/eip197_minifw",
           "lib/modules/6.12.112",
           "etc/modules-boot.d", "etc/modules.d", "etc/sysctl.d")
    return dest


def config(linux):
    conf = (linux / ".config").read_text().splitlines()
    for setting in ("NET_MEDIATEK_SOC=y", "NET_MEDIATEK_SOC_WED=y", "DEBUG_FS=y",
                    "NF_FLOW_TABLE=m", "NF_FLOW_TABLE_INET=m", "NFT_FLOW_OFFLOAD=m",
                    "NF_CONNTRACK=m", "NF_NAT=m", "NF_CONNTRACK_PROCFS=y", "NF_CONNTRACK_EVENTS=y",
                    "NF_CONNTRACK_LABELS=y", "XFRM=y", "XFRM_USER=m", "NF_CT_NETLINK=m",
                    "NETFILTER_NETLINK_LOG=m", "NETFILTER_NETLINK_QUEUE=m",
                    "NETFILTER_NETLINK_GLUE_CT=y", "NF_CONNTRACK_BRIDGE=m",
                    "NF_TABLES_NETDEV=y", "NETFILTER_EGRESS=y", "PPPOE=m", "VLAN_8021Q=y", "BRIDGE=y",
                    "MT7915E_EXTERNAL=y", "DEV_COREDUMP=y", "RELAY=y",
                    "BRIDGE_VLAN_FILTERING=y", "NET_DSA_AN8855=y", "NET_DSA_TAG_MTK=y",
                    "NET_CLS=y", "NET_CLS_ACT=y", "NET_CLS_FLOWER=m", "NET_SCH_INGRESS=m",
                    "NET_ACT_MIRRED=m", "NET_ACT_CSUM=m", "NET_ACT_PEDIT=m", "NET_ACT_VLAN=m",
                    "BRIDGE_NETFILTER=m"):
        require("CONFIG_" + setting in conf, setting)
    require("# CONFIG_KALLSYMS is not set" in conf, "Filogic build profile")
    # A full-SDK arm starts from a resolved Linux .config, not just
    # OpenWrt package names. Compare all enabled values after olddefconfig.
    sdk = linux.parents[3] / "target/linux/mediatek/fe-sdk.config"
    if not sdk.exists():
        return
    require(sha(sdk) == "8ff48edf1af6d91767d3e12e92589bfa977b2df172be5480b3af737b6cb43484", "SDK Linux profile")

    def options(lines):
        return dict(line.split("=", 1) for line in lines if line.startswith("CONFIG_"))

    expected = options(sdk.read_text().splitlines())
    # Both arms have the project's pinned compiler; the official SDK was
    # configured without rustc. Pin these probes too. Neither sets RUST=y.
    expected.update(CONFIG_MT7915E_EXTERNAL="y", CONFIG_RUSTC_VERSION="110001",
                    CONFIG_RUSTC_LLVM_VERSION="230105",
                    CONFIG_RUSTC_HAS_UNNECESSARY_TRANSMUTES="y",
                    CONFIG_RUSTC_HAS_SUSPICIOUS_RUNTIME_SYMBOL_DEFINITIONS="y")
    actual = options(conf)
    diff = {k: (expected.get(k), actual.get(k)) for k in expected.keys() | actual.keys()
            if expected.get(k) != actual.get(k)}
    require(not diff, "resolved Filogic profile: " + repr(diff))
    print("sdk_config", sha(sdk), "m=" + str(list(actual.values()).count("m")))


WED_TAG = "_wed_rs_v2_1536_12288_0"
WED_OPS = "mtk_soc_wed_ops"


def companion_manifest(selection):
    recipe = Path(__file__).resolve().parents[1] / "openwrt"
    locks = (recipe / "companions.sha256").read_text().splitlines()
    digest, = [line.split()[0] for line in locks if line.split()[1] == selection]
    providers = (digest + "  PROVIDERS\n").encode()
    return providers + (sha(recipe / "companions.mk") + "  build.inc\n").encode()


def package_id(config_set, manifests):
    # Reproduce OpenWrt's package ID, not a signature or module vermagic.
    raw = config_set.read_bytes().splitlines(keepends=True)
    enabled = sorted(line for line in raw if re.search(rb"=[ym]", line))
    epoch = hashlib.md5(b"".join(enabled), usedforsecurity=False).hexdigest()
    if manifests:
        tagged = (epoch + "\n").encode() + manifests
        epoch = hashlib.md5(tagged, usedforsecurity=False).hexdigest()
    return epoch


def kernel(tree, mode, linux):
    config(linux)
    if (tree / "target/linux/mediatek/fe-sdk.config").exists():
        require(sha(linux / "modules.builtin") ==
                "0503ae9718924ebce39ff601342394d50d3d20bd3dc52ada991d6b39dff50898", "SDK builtin paths")
    vdso = linux / "arch/arm64/kernel/vdso"
    # Keep DWARF and native linker IDs; do not compare stripped copies.
    mapped = str(linux.relative_to(tree / "build_dir"))
    for path in (vdso / "vgettimeofday.o", vdso / "sigreturn.o"):
        info = output("readelf", "--debug-dump=info", path)
        require(any("DW_AT_comp_dir" in line and line.endswith(": " + mapped)
                    for line in info.splitlines()), path.name + " reproducible debug directory")
    for path in (vdso / "vdso.so", linux / "vmlinux"):
        build_id = re.search(r"Build ID: ([0-9a-f]{40})\b", output("readelf", "-n", path))
        require(build_id, path.name + " native GNU build ID")
        print(path.name, "build_id", build_id[1])
    names = {line.split()[-1] for line in (linux / "System.map").read_text().splitlines()}
    board = tree / "target/linux/mediatek"
    stack = board / "owrt-stack"
    ppe, wed = (stack / "ppe").is_dir(), (stack / "wed").is_dir()
    ops = WED_OPS + (WED_TAG if wed else "")
    require({"mtk_ppe_init", "mtk_eth_setup_tc", "mtk_flow_offload_cmd",
             "mtk_wed_flow_add", ops} <= names, "missing Ethernet/WED entry")
    require(("mtk_foe_entry_commit" in names) != ppe and ("owrt_ppe_command" in names) == ppe,
            "wrong PPE provider")
    require((WED_OPS in names) != wed, "wrong WED provider")
    symbols = (linux / "System.map").read_text().splitlines()
    for entry in ("mtk_probe", "mtk_napi_tx"):
        kind = "T" if mode == "rust" else "t"
        require([line.split()[-2] for line in symbols if line.endswith(" " + entry)] == [kind],
                entry + " FE selection")
    require(("fe_os_allocate" in names) == (mode == "rust"), "Rust FE platform binding")
    manifests = b""
    if stack.is_dir():
        require((ppe or wed) and (board / "fe-sdk.config").exists(), "companion configuration")
        selection = "stack" if ppe and wed else ("ppe" if ppe else "wed")
        for file in ("MANIFEST", "PROVIDERS"):
            sp.run(["sha256sum", "--quiet", "--strict", "-c", file], cwd=stack, check=True)
        manifests = (stack / "MANIFEST").read_bytes()
        require(manifests == companion_manifest(selection), "WED/PPE sources")
        print("companions", selection, hashlib.sha256(manifests).hexdigest())
    if mode == "rust":
        bundle = board / "owrt-fe"
        sp.run(["sha256sum", "--quiet", "--strict", "-c", "MANIFEST"], cwd=bundle, check=True)
        manifests += (bundle / "MANIFEST").read_bytes()
    epoch = package_id(linux / ".config.set", manifests)
    require((linux / ".vermagic").read_text().strip() == epoch, "package identity")
    return "6.12.112~" + epoch + "-r1"


@cache
def modinfo(path):
    info = output("readelf", "-p", ".modinfo", path)
    return dict(re.findall(r"\] +(name|vermagic|depends)=(.*)", info))


@cache
def required_symbols(path):
    symbols = output("readelf", "-W", "-s", path)
    return set(re.findall(r"\bGLOBAL\s+\S+\s+UND\s+(\S+)", symbols))


@cache
def exported_symbols(path):
    # KALLSYMS=n removes local __kstrtab_* labels, not the export strings.
    if "__ksymtab_strings" not in output("readelf", "-W", "-S", path):
        return set()
    table = output("readelf", "-p", "__ksymtab_strings", path)
    return set(re.findall(r"\] +(\w+)$", table, re.M))


def links(linux, files, owners, packages, wed):
    # Static name closure, not module-load, CRC, or runtime evidence.
    exports = {row[1]: "vmlinux" for line in (linux / "Module.symvers").read_text().splitlines()
               if (row := line.split())[2] == "vmlinux"}
    ops = WED_OPS + (WED_TAG if wed else "")
    require(ops in exports and (WED_OPS in exports) != wed, "wrong WED export")
    modules, imports = {}, set()
    for path in files:
        info = modinfo(path)
        require(len(info) == 3, path.name + " modinfo")
        modules[info["name"]] = path
        provided = exported_symbols(path)
        require(provided.isdisjoint(exports), path.name + " duplicate exports")
        exports.update(dict.fromkeys(provided, info["name"]))
        required = required_symbols(path)
        if path.name == "mt7915e.ko":
            require({ops, "dev_coredumpv"} <= required, "mt7915e kernel interfaces")
            if wed:
                require({"mtk_wed_ax3000t_profile", "mtk_wed_radio_isolated",
                         "mt76_tx" + WED_TAG, "mt76_alloc_device" + WED_TAG,
                         "mt76_wed_dma_cleanup"} <= required, "mt7915e companion imports")
        if wed and path.name == "mt76-connac-lib.ko":
            require("mt76_tx" + WED_TAG in required, "Connac WED layout")
        imports.update(required)
    if wed:
        require(not {"mt76_tx", "mt76_alloc_device", WED_OPS} & (imports | exports.keys()),
                "untagged companion interface")
    # The stock nf-flow autoload list also names nf_flow_table_hw. In
    # 6.12 the offload code lives in nf_flow_table itself; all three
    # address-family registrations reside in nf_flow_table_inet.
    setup = "nf_flow_table_offload_setup"
    require(exports.get(setup) == "nf_flow_table", "nf_flow_table hardware callback")
    registrations = output("readelf", "-Wr", modules["nf_flow_table_inet"])
    require(len(re.findall(r"R_AARCH64_ABS64\s+0+\s+" + setup + r" \+ 0$", registrations, re.M)) == 3,
            "IPv4, IPv6 and inet flow-table callback relocations")
    require(imports <= exports.keys(), "missing exports: " + repr(imports - exports.keys()))
    require(len(modules) == len(files), "duplicate module name")
    # A full set can resolve even when pulling a single leaf would omit
    # a provider. Check every module against its own APK dependency graph.
    for path in files:
        providers = {exports[s] for s in required_symbols(path)} - {"vmlinux"}
        declared = set(modinfo(path)["depends"].replace("-", "_").split(",")) - {""}
        require(providers == declared, path.name + " dependencies: " + repr(providers ^ declared))
        reachable, pending = set(), {owners[path]}
        while pending:
            reachable.update(pending)
            pending = {dep for p in pending for dep in packages[p]} - reachable
        missing = {owners[modules[n]] for n in providers} - reachable
        require(not missing, path.name + " missing APK providers: " + repr(missing))
    log = "".join(f"{sha(p)}  {p.name}\n" for p in sorted(files, key=lambda p: p.name))
    print("modules=" + str(len(modules)), "unique_imports=" + str(len(imports)),
          "bytes=" + str(sum(p.stat().st_size for p in files)), hashlib.sha256(log.encode()).hexdigest())


# The all-kmods SDK additionally selects Open vSwitch and PPTP helpers.
# Keep this a ceiling, not a requirement to preserve those differences.
OPTIONAL = {
    ("imports", "nf_conntrack.ko"): {"ip_defrag", "nf_ct_frag6_gather", "nf_ip6_check_hbh_len",
                                     "pskb_trim_rcsum_slow", "sk_skb_reason_drop"},
    ("exports", "nf_conntrack.ko"): {"nf_ct_add_helper", "nf_ct_gre_keymap_add",
                                     "nf_ct_gre_keymap_destroy", "nf_ct_handle_fragments",
                                     "nf_ct_helper", "nf_ct_skb_network_trim"},
    ("imports", "nf_nat.ko"): {"skb_copy_bits"},
    ("exports", "nf_nat.ko"): {"nf_ct_nat"},
}


# Imports and exports that change with the pinned WED layout/mt76
# integration. Check both directions; do not exempt entire radio modules.
RADIO = {"mt76.ko", "mt76-connac-lib.ko", "mt7915e.ko"}
WED_CHANGES = {
    ("imports", "mt76.ko"): (
        set(), {"dma_alloc_attrs", "dma_free_attrs", "page_pool_disable_direct_recycling"}),
    ("exports", "mt76.ko"): (
        {"mt76_alloc_device", "mt76_tx"},
        {"mt76_alloc_device" + WED_TAG, "mt76_tx" + WED_TAG, "mt76_wed_dma_cleanup"}),
    ("imports", "mt76-connac-lib.ko"): (
        {"mt76_tx"}, {"__mt76_set_tx_blocked", "__wake_up", "mt76_tx" + WED_TAG}),
    ("imports", "mt7915e.ko"): (
        {"mt76_alloc_device", "mt76_tx", "mt76_wed_dma_reset", "mt76_wed_reset_complete", WED_OPS},
        {"__netif_napi_del", "complete", "disable_work_sync", "mt76_alloc_device" + WED_TAG,
         "mt76_tx" + WED_TAG, "mt76_wed_dma_cleanup", WED_OPS + WED_TAG, "mtk_wed_ax3000t_profile",
         "mtk_wed_radio_isolated", "synchronize_net", "tasklet_kill"}),
}


def compare_file(source, h, v, *, full=False, wed=False):
    if source.is_symlink():
        require(source.readlink() == h.readlink() == v.readlink(), str(source))
    elif source.name in ("modules.builtin", "modules.builtin.modinfo"):
        require(sha(h) == sha(v), source.name + " public references")
        if source.name == "modules.builtin":
            before, after = set(v.read_text().splitlines()), set(source.read_text().splitlines())
            print("builtins", len(after), "vs", len(before), "removed", sorted(before - after))
            require(not full or before == after, "SDK builtins")
            require({"mtk_eth.ko", "an8855.ko"} <= after <= before and
                    before - after <= {"bsg.ko", "extcon-core.ko", "swconfig.ko"},
                    source.name + " changed")
        else:
            before = Counter(v.read_bytes().split(b"\0"))
            after = Counter(source.read_bytes().split(b"\0"))
            require(not full or before == after, "SDK builtin metadata")
            # A second 8250_base license comes from the optional PCI library.
            omitted = Counter([b"bsg.license=GPL", b"extcon_core.license=GPL v2",
                               b"swconfig.license=GPL", b"8250_base.license=GPL"])
            require(b"mtk_eth.license=GPL" in after and after <= before and before - after <= omitted,
                    source.name + " changed")
    elif source.suffix == ".ko":
        require((sha(h) == sha(v)) == (source.name != "mt76.ko"), "H/V: " + source.name)
        require(modinfo(source) == modinfo(h) == modinfo(v), source.name + " modinfo")
        if wed and source.name in RADIO:
            # Keep all module parameters (including wed_enable:bool),
            # licensing and dependency information, not only vermagic.
            fields = {output("readelf", "-x", ".modinfo", p) for p in (source, h, v)}
            require(len(fields) == 1, source.name + " radio metadata")
        for label, symbols in (("imports", required_symbols), ("exports", exported_symbols)):
            before, after = symbols(v), symbols(source)
            if source.name == "mt76.ko":
                require(symbols(h) == before, "H/V mt76 " + label)
            if before != after:
                print(label, source.name, "removed", sorted(before - after),
                      "added", sorted(after - before))
            if wed and source.name in RADIO:
                expected = WED_CHANGES.get((label, source.name), (set(), set()))
                require((before - after, after - before) == expected, source.name + " radio " + label)
            elif before != after:
                require(not full, "SDK module " + label + ": " + source.name)
                require(after <= before and before - after <= OPTIONAL.get((label, source.name), set()),
                        source.name + " unexpected " + label)
    else:
        require(sha(source) == sha(h) == sha(v), str(source))


def packaged_files(stage, directories, name=None):
    if name is None:
        name = stage.name
    paths = []
    for directory in directories:
        for f in directory.get("files", []):
            rel = Path(directory["name"]) / f["name"]
            source = stage / rel
            if "hash" in f:
                require(sha(source) == f["hash"], str(source))
            else:
                # APK v3 target = little-endian file type followed by link text.
                target = stat.S_IFLNK.to_bytes(2, "little") + os.fsencode(source.readlink())
                require(f["target"] == target.hex(), str(source))
            paths.append(rel)
    manifest = Path("lib/apk/packages") / (name + ".list")
    listed = (stage / manifest).read_text().splitlines()
    expected = [manifest] + [Path(p.removeprefix("/")) for p in listed]
    require(sorted(paths) == sorted(expected), name + " APK files vs manifest")
    return paths


def read_apk(path):
    apk = Path(os.environ["SDK"]).resolve() / "staging_dir/host/bin/apk"
    return json.loads(output(apk, "adbdump", "--format", "json", path))


def packages(tree, linux, h, v, version):
    config = (tree / ".config").read_text()
    full = (tree / "target/linux/mediatek/fe-sdk.config").exists()
    wed = (tree / "target/linux/mediatek/owrt-stack/wed").is_dir()
    choices = dict(re.findall(r"^CONFIG_PACKAGE_(kmod-[^=]+)=([ym])$", config, re.M))
    installed = {name for name, mode in choices.items() if mode == "y"}
    for fs in h, v:
        stock = {p.stem for p in (fs / "lib/apk/packages").glob("kmod-*.list")}
        require(installed == stock, "installed kmods differ: " + repr(installed ^ stock))
    # WO is a separate linux-firmware package, not built by the kmod lane.
    external = {"mt7981-wo-firmware"}
    for rel in ("lib/apk/packages/mt7981-wo-firmware.list", "lib/firmware/mediatek/mt7981_wo.bin"):
        require(sha(h / rel) == sha(v / rel), rel)

    # Read APK metadata only; no installation or change to signature policy.
    stages = {d.name: d for d in linux.parent.glob("*/ipkg-aarch64_cortex-a53/*") if d.is_dir()}
    kernel_dep = "kernel=" + version
    metadata, modules, optional = {}, [], []
    owners, packages = {}, {}
    for path in sorted((tree / "bin").rglob("*.apk")):
        data = read_apk(path)
        info = data["info"]
        name = info["name"]
        require(name not in metadata, "duplicate APK " + name)
        if name == "kernel":
            require(info["version"] == version, "kernel version")
            external.update(info["depends"])
            info["version"] = "ABI"
        elif name.startswith("kmod-"):
            require(info["depends"].count(kernel_dep) == 1, name + " kernel dependency")
            allowed = installed if name in installed else set(choices)
            deps = {d for d in info["depends"] if d.startswith("kmod-")}
            if name in installed:
                external.update(set(info["depends"]) - deps - {kernel_dep})
            require(deps <= allowed, name + " missing APK: " + repr(deps - allowed))
            packages[name] = deps
            info["depends"][info["depends"].index(kernel_dep)] = "kernel=ABI"
        else:
            continue
        # Cross-arm comparison after checking the actual package ID above.
        # Drop only the package's own hash, retaining every payload hash.
        require(info["arch"] == "aarch64_cortex-a53", name + " architecture")
        info.pop("hashes")
        metadata[name] = data
        for rel in packaged_files(stages[name], data["paths"]):
            source = stages[name] / rel
            if name in installed or name == "kernel":
                compare_file(source, h / rel, v / rel, full=full, wed=wed)
            if rel.suffix == ".ko":
                owners[source] = name
                (modules if name in installed else optional).append(source)
    for dep in sorted(external):
        require("CONFIG_PACKAGE_" + dep + "=y" in config.splitlines(), "not selected: " + dep)
        for fs in h, v:
            require((fs / ("lib/apk/packages/" + dep + ".list")).is_file(), "not installed: " + dep)
    require("kernel" in metadata, "missing kernel package")
    seen = set(metadata) - {"kernel"}
    require(seen == set(choices), "different built kmods: " + repr(seen ^ set(choices)))
    required = {"sch_ingress", "cls_flower", "act_mirred", "act_csum", "act_vlan", "act_pedit",
                "nfnetlink_log", "nfnetlink_queue", "br_netfilter",
                "nf_conntrack_netlink", "nf_conntrack_bridge", "nft_meta_bridge",
                "nft_reject_bridge", "xt_connlabel", "xfrm_user", "nf_dup_netdev",
                "nft_dup_netdev", "nft_fwd_netdev"}
    if full:
        required.update(("netconsole", "nf_conntrack_pptp", "nf_nat_pptp", "xt_CT"))
    require(required <= {p.stem for p in optional}, "missing optional modules")
    print("kernel=" + version, "selected_kmods=" + str(len(installed)),
          "packaged_kmods=" + str(len(seen)))
    encoded = json.dumps(metadata, sort_keys=True, separators=(",", ":")).encode()
    print("apk_metadata", len(metadata), hashlib.sha256(encoded).hexdigest())
    if full:
        public = {}
        for label, root in (("H", h), ("V", v)):
            folder = root / "lib/modules/6.12.112"
            different = sorted(p.name for p in modules if sha(p) != sha(folder / p.name))
            expected = {"mt76.ko"} if label == "H" else set()
            if wed:
                expected = RADIO
            require(set(different) == expected, label + " module bytes: " + repr(different))
            public[label] = {"identical": len(modules) - len(different), "different": different}
        print("public_kmods", json.dumps(public, sort_keys=True))
    links(linux, modules, owners, packages, wed)
    links(linux, modules + optional, owners, packages, wed)


def references(tmp):
    h = reference(tmp, "FE_IMAGE", "286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043")
    v = reference(tmp, "FE_V_IMAGE", "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38")
    return h, v


def firmware(tree, tmp):
    """Linux-firmware is independent of the FE selector and kernel package ID."""
    h, v = references(tmp)
    root = tree / "build_dir/target-aarch64_cortex-a53_musl/linux-firmware-20260221"
    files = {
        "mt7981-wo-firmware": {"mediatek/mt7981_wo.bin"},
        "eip197-mini-firmware": {"inside-secure/eip197_minifw/ifpp.bin",
                                "inside-secure/eip197_minifw/ipue.bin"},
    }
    selected = (tree / ".config").read_text().splitlines()
    seen = set()
    for path in sorted((tree / "bin").rglob("*.apk")):
        data = read_apk(path)
        info = data["info"]
        name = info["name"]
        require(name in files and name not in seen, "unexpected firmware package: " + name)
        require("CONFIG_PACKAGE_" + name + "=y" in selected, name + " not selected")
        require(info["version"] == "20260221-r1", name + " version")
        require(info["arch"] in ("aarch64_cortex-a53", "all"), name + " architecture")
        require(not any(dep.startswith(("kernel=", "kmod-")) for dep in info.get("depends", [])),
                name + " unexpectedly kernel-dependent")
        stage = root / "ipkg-aarch64_cortex-a53" / name
        payload = set()
        for rel in packaged_files(stage, data["paths"]):
            compare_file(stage / rel, h / "fs" / rel, v / "fs" / rel)
            if rel.suffix == ".bin":
                member = rel.relative_to("lib/firmware")
                require(sha(stage / rel) == sha(root / member), name + " archive payload")
                payload.add(member.as_posix())
                print(name, info["version"], member.name, (stage / rel).stat().st_size, sha(stage / rel))
        require(payload == files[name], name + " unexpected firmware")
        seen.add(name)
    require(seen == set(files), "missing board firmware")
    print("FE-OPENWRT-FIRMWARE-PASS packages=2 files=3")


def check(tree, mode, tmp):
    require(mode in ("c", "rust"), "expected c or rust")
    h, v = references(tmp)
    kdir = tree / "build_dir/target-aarch64_cortex-a53_musl/linux-mediatek_filogic"
    linux = kdir / "linux-6.12.112"
    version = kernel(tree, mode, linux)
    h_kernel, _ = unpack_fit(h / "kernel", tmp / "official")
    v_kernel, v_tree = unpack_fit(v / "kernel", tmp / "v041")
    require(sha(h_kernel) == sha(v_kernel), "different public kernel payloads")
    if (tree / "target/linux/mediatek/fe-sdk.config").exists():
        original = lzma.decompress(h_kernel.read_bytes())
        print("public_kernel", json.dumps({"image": len(original), "lzma": h_kernel.stat().st_size,
              "image_sha256": hashlib.sha256(original).hexdigest(),
              "lzma_sha256": sha(h_kernel)}, sort_keys=True))
    fit = kdir / "xiaomi_mi-router-ax3000t-kernel.bin"
    image = linux / "arch/arm64/boot/Image"
    payload, dtb = unpack_fit(fit, tmp / "built")
    require(lzma.decompress(payload.read_bytes()) == image.read_bytes(), "FIT Image mismatch")
    require(sha(dtb) == sha(kdir / "image-mt7981b-xiaomi-mi-router-ax3000t.dtb"), "FIT DTB mismatch")
    require(normalized(dtb) == normalized(v_tree), "DTB differs from v0.4.1")
    for path in (tree / ".config", linux / ".config.set", linux / ".config", image, dtb, fit):
        label = "Linux .config" if path == linux / ".config" else path.name
        print(label, path.stat().st_size, sha(path))
    packages(tree, linux, h / "fs", v / "fs", version)
    print("FE-OPENWRT-PASS", mode)


if __name__ == "__main__":
    # The standalone checker parses readelf labels too, outside the build shell.
    os.environ["LC_ALL"] = "C"
    if sys.argv[1] == "--config":
        config(Path(sys.argv[2]))
    else:
        with tempfile.TemporaryDirectory() as output_dir:
            if sys.argv[1] == "--firmware":
                firmware(Path(sys.argv[2]).resolve(), Path(output_dir))
            else:
                check(Path(sys.argv[1]).resolve(), sys.argv[2], Path(output_dir))
