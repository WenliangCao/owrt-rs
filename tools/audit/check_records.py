"""Isolated record projections: no device lookup, daemon, hook or real state files.
Verification writes lease and host copies only under the fresh output tree.

To compare released and candidate bytes on host or SDK/QEMU:
python3 -B tools/audit/check_records.py NEW_OUTPUT
"""
import argparse
import hashlib
from pathlib import Path
import subprocess as sp

from offline import HERE, cargo, snapshot


def fragment(text, start, end):
    if text.count(start) != 1:
        raise ValueError(start)
    left = text.index(start)
    return text[left:text.index(end, left)]


def install(tree):
    """Use unmodified function bodies except for the old country backend input.

    Put the independent pure projections in one disposable example so
    both sides use the odhcpd release profile and rustix clock dependency.
    Fail if the extraction boundaries drift. The actual on-disk adapters
    are retained for inspection.
    """
    root = tree / "components"
    crate = root / "odhcpd"
    examples = crate / "examples"
    examples.mkdir(exist_ok=True)
    leases = crate / "src/leases.rs"
    src = leases.read_text()
    field = "pub(crate) configured_host:"
    if src.count(field) != 1:
        raise ValueError(field)
    mapping = ("&state.published.as_ref().unwrap().mapping"
               if "struct HostPublication {" in src
               else "state.published_mapping.as_deref().unwrap()")
    leases.write_text(src.replace(field, "pub configured_host:") + """
pub fn audit(state: &StateFiles) -> &[(Ipv6Addr, Vec<u8>)] {
    MAPPING
}
pub fn render<'a>(rows: &'a [Lease], cfg: &'a Config, clock: Clock) -> impl Sized + 'a {
    host_text(rows, cfg, clock)
}
""".replace("MAPPING", mapping))
    render = (root / "fw4/src/render.rs").read_text()
    sort = fragment(render, "fn sort_uniq(", "fn resolve_hw_offload_devices(")
    rpc = root / "rpcd/src"
    obj = (rpc / "iwinfoobj.rs").read_text()
    iw = (rpc / "iwinfo/mod.rs").read_text()
    adapter = ["use owrt_ubus::BlobBuf;\n", sort, "\nmod iw {\n",
               fragment(iw, "pub struct Iso3166Label {", "/// struct iwinfo_hardware_id"),
               fragment((rpc / "iwinfo/tables.rs").read_text(), "const fn l(",
                        "/// Label lookup by the packed two-letter code")]
    adapter += [fragment(iw, "pub fn cstr(", "\n}\n"), "\n}\n"]
    if "fn country_payload(" in obj:
        adapter += ["}\nuse iw as tables;\n", fragment(obj, "fn country_payload(", "fn countrylist(")]
    else:
        # The only compiled backend projects every table label, independent of
        # device name. Inject only the current-country result, not a fake row list.
        nl = (rpc / "iwinfo/nl80211.rs").read_text()
        body = fragment(fragment(obj, "fn countrylist(", "fn phyname("),
                        "let mut b = BlobBuf::new();", "    close();")
        for old, new in [('nl80211::countrylist(&dev)', 'nl80211::countrylist("")'),
                         ("let cur = nl80211::country(&dev).unwrap_or_default();", "")]:
            if body.count(old) != 1:
                raise ValueError(old)
            body = body.replace(old, new)
        adapter += [fragment(iw, "pub struct CountryEntry {", "/// struct iwinfo_iso3166_label"),
                    "}\n",
                    "mod nl80211 { use super::iw::*;\n",
                    fragment(nl, "pub fn countrylist(", "/// struct nl80211_modes;"),
                    "}\n",
                    "fn country_payload(cur: &str) -> BlobBuf {\n", body, "b\n}\n"]
    if "fn add_bytes(" in obj:
        adapter += ["use owrt_ubus::blob::MsgType;\n", fragment(obj, "fn add_bytes(", "fn mac_str(")]
    # Use the exact SSID projection and success handoff. There is no
    # device enumeration or backend call in these disposable adapters.
    ssid = fragment(obj, "let ssid = iw::cstr(&e.ssid);", 'b.msg_string("bssid", &mac_str(&e.mac));')
    end = fragment(fragment(obj, "fn countrylist(", "fn phyname("), "    close();", "\n}")
    if end.count("Reply::") != 1:
        raise ValueError(end)
    adapter += ["use owrt_ubus::status;\nuse reply::Reply;\n",
                "fn finish(b: BlobBuf) -> Reply {\n", end.removeprefix("    close();"), "\n}\n",
                "fn ssid_reply(rows: &[Entry]) -> Reply {\nlet mut b = BlobBuf::new();\n",
                "for e in rows {\n", ssid, "\n}\nfinish(b)\n}\n"]
    http = (root / "httpd/src/http.rs").read_text()
    adapter.append(fragment(http, "pub fn html_escape(", "#[cfg(test)]"))
    (examples / "records_cases.rs").write_text(
        "".join(adapter) + (HERE / "records_cases.rs").read_text())
    targets(examples, "records")


def install_routes(tree):
    examples = tree / "components/netifd/examples"
    examples.mkdir(exist_ok=True)
    (examples / "routes_cases.rs").write_bytes((HERE / "routes_cases.rs").read_bytes())
    targets(examples, "routes")


def targets(examples, group):
    for suffix in ("time", "heap"):
        template = (HERE / f"dhcp_{suffix}.rs").read_text()
        (examples / f"{group}_{suffix}.rs").write_text(
            template.replace("dhcp_cases", f"{group}_cases"))


def compare(roots, crate="odhcpd", group="records"):
    before = None
    for name, tree in roots.items():
        state = tree / f"private-{group}"
        state.mkdir(mode=0o700)
        result = cargo(tree / "components" / crate, "run", "--quiet", "--release",
                       "--example", f"{group}_time", "--", "--verify", state, stdout=sp.PIPE)
        transcript = result.stdout
        if not transcript or (before is not None and before != transcript):
            raise ValueError(f"empty or different {group} transcript")
        print(group, name, len(transcript), hashlib.sha256(transcript).hexdigest(), flush=True)
        (tree.parent / f"{group}-{name}.bin").write_bytes(transcript)
        before = transcript


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--candidate", default="HEAD")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir()
    roots = {name: out / name for name in ("old", "new")}
    for name, rev in (("old", "v0.4.1"), ("new", args.candidate)):
        print(name, snapshot(roots[name], rev, "components"), flush=True)
        install(roots[name])
        install_routes(roots[name])
    compare(roots)
    compare(roots, "netifd", "routes")


if __name__ == "__main__":
    main()
