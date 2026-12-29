#!/usr/bin/env python3
"""Read-only structural and source-reference checks for ledger.json."""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]


def is_production_source(path: Path) -> bool:
    """Whether a Rust source file can contribute production dispatcher routes."""
    return path.name != "tests.rs" and not path.name.endswith("_tests.rs")


def production_source() -> str:
    """Return production Rust source, excluding test-only source files."""
    return "\n".join(
        path.read_text()
        for path in (ROOT / "components/luci/src").rglob("*.rs")
        if is_production_source(path)
    )


def require(condition: bool, message: str) -> None:
    if not condition:
        raise SystemExit(f"FAIL: {message}")


def nonempty(value: object) -> bool:
    if isinstance(value, str):
        return bool(value.strip())
    if isinstance(value, list):
        return bool(value) and all(nonempty(item) for item in value)
    return False


def check_evidence(value: object, where: str) -> list[str]:
    require(isinstance(value, list), f"{where}: evidence must be a list")
    result = []
    for item in value:
        require(isinstance(item, str) and item.strip(), f"{where}: evidence item must be non-empty text")
        if not re.match(r"^[a-z]+://", item):
            for prefix in ("docs/", "private/", "reports/", "artifacts/"):
                if item.startswith(prefix):
                    require((ROOT / item).exists(), f"{where}: evidence path does not exist: {item}")
                    break
        result.append(item)
    return result


def check_implementation(ledger: dict, item: dict, where: str) -> None:
    impl = item["new_implementation"]
    require(isinstance(impl, dict), f"{where}: new_implementation must be an object")
    require(
        impl.get("status") in set(ledger["verification"]["implementation_statuses"]),
        f"{where}: unsupported implementation status",
    )
    if impl["status"] == "implemented":
        require(nonempty(impl.get("location")), f"{where}: implemented requires location")
        require(nonempty(impl.get("api")), f"{where}: implemented requires api")
    if impl["status"] == "blocked":
        require(nonempty(item.get("unresolved")), f"{where}: blocked requires unresolved")


def check_test(ledger: dict, item: dict, where: str, rationale: bool = True) -> None:
    allowed = set(ledger["verification"]["test_statuses"])
    required = set(ledger["verification"]["evidence_required"])
    for key in ("functional_test", "visual_test"):
        test = item[key]
        require(isinstance(test, dict), f"{where}: {key} must be an object")
        require(test.get("status") in allowed, f"{where}: unsupported {key} status")
        evidence = check_evidence(test.get("evidence"), f"{where}.{key}")
        if test["status"] in required:
            require(bool(evidence), f"{where}: {key} status {test['status']} requires evidence")
        if rationale and test["status"] == "not_applicable":
            require(
                nonempty(item.get("adaptation")) or nonempty(item.get("unresolved")),
                f"{where}: {key} not_applicable requires adaptation or unresolved rationale",
            )


def check_statuses(ledger: dict, page: dict) -> None:
    route = page["luci_route"]
    check_implementation(ledger, page, route)
    check_test(ledger, page, route)


def check_home_routes(ledger: dict) -> str:
    ref = ROOT / "private/homelab/ref/src/hooks/useRouter.ts"
    mapped = {anchor for page in ledger["pages"] for anchor in page["home_anchors"]}
    mapped.update(item["id"] for item in ledger["home_only"])
    if not ref.is_file():
        return "reference clone absent; Home route membership check skipped"
    text = ref.read_text()
    actual = set()
    pattern = r"^\s+(\w+): \[(.*?)\](?:\s+satisfies[^,]+)?,"
    for module, body in re.findall(pattern, text, re.M | re.S):
        actual.update(module + "/" + tab for tab in re.findall(r'"([a-z]+)"', body))
    require(not (actual - mapped), f"unmapped Home routes: {sorted(actual - mapped)}")
    require(not (mapped - actual), f"unknown Home routes: {sorted(mapped - actual)}")
    return f"Home routes checked against reference: {len(actual)}"


def check_fields(ledger: dict) -> tuple[int, int, int, int, int]:
    path = HERE / ledger["field_inventory"]["source"]
    data = json.loads(path.read_text())
    require(data.get("schema") == 1, "field inventory schema must be 1")
    routes = [page["luci_route"] for page in ledger["pages"]]
    records = data["routes"]
    field_routes = [record["route"] for record in records]
    require(len(field_routes) == len(set(field_routes)), "duplicate field routes")
    require(set(field_routes) == set(routes), "field inventory routes differ from ledger pages")
    source = production_source()
    actions = interfaces = uncovered = gated = 0
    for record in records:
        route = record["route"]
        require(nonempty(record["menu_acl"]), f"{route}: menu_acl required")
        fields = record["fields"]
        for key in ("write", "read_only", "dynamic", "uncovered"):
            require(isinstance(fields.get(key), list), f"{route}: fields.{key} must be a list")
        for name in fields["write"]:
            leaf = name.rsplit(".", 1)[-1]
            require('"' + leaf + '"' in source, f"{route}: field {name} not found in Rust source")
        uncovered += len(fields["uncovered"])
        for key in ("covered", "uncovered"):
            require(isinstance(record["row_actions"].get(key), list), f"{route}: row_actions.{key} must be a list")
            require(isinstance(record["interfaces"].get(key), list), f"{route}: interfaces.{key} must be a list")
        require(bool(record["row_actions"]["covered"]), f"{route}: at least one covered row action required")
        require(bool(record["interfaces"]["covered"]), f"{route}: at least one covered interface required")
        actions += len(record["row_actions"]["covered"])
        interfaces += len(record["interfaces"]["covered"])
        uncovered += len(record["row_actions"]["uncovered"]) + len(record["interfaces"]["uncovered"])
        for key in ("row_actions", "interfaces"):
            gate = record[key]["not_authorized"]
            require(isinstance(gate.get("operations"), list), f"{route}: {key}.not_authorized.operations must be a list")
            require(nonempty(gate.get("policy")), f"{route}: {key}.not_authorized.policy required")
            gated += len(gate["operations"])
    return len(records), actions, interfaces, uncovered, gated


def route_literals(source: str) -> set[str]:
    # A trailing slash marks a module prefix, never a resolved menu target.
    return set(re.findall(r'"(admin/(?:status|network|system)/(?:[a-z0-9_-]+/)*[a-z0-9_-]+)"', source))


def validate(ledger: dict) -> str:
    require(ledger.get("schema") == 2, "schema must be 2")
    require(re.fullmatch(r"[0-9a-f]{40}", ledger["baseline_commit"]) is not None, "bad baseline commit")
    reference = ledger["reference"]
    require(re.fullmatch(r"[0-9a-f]{40}", reference["commit"]) is not None, "bad reference commit")
    require(reference["repository"].startswith("https://"), "reference repository URL required")

    pages = ledger["pages"]
    routes = [page["luci_route"] for page in pages]
    require(len(routes) == len(set(routes)), "duplicate LuCI routes")
    source = production_source()
    for page in pages:
        route = page["luci_route"]
        require(route.startswith("admin/"), f"{route}: route must be under admin/")
        require(nonempty(page["home_anchors"]), f"{route}: home_anchors required")
        require(page["disposition"] in {"shared", "recompose", "adapt", "legacy_recompose"}, f"{route}: bad disposition")
        baseline = ROOT / page["baseline_source"]
        require(baseline.is_file(), f"{route}: baseline source missing: {baseline}")
        require('"' + route + '"' in baseline.read_text(), f"{route}: route not present in baseline source")
        checks = page.get("checks")
        require(isinstance(checks, list) and checks, f"{route}: missing operation checks")
        for entry in checks:
            require(isinstance(entry, list) and len(entry) == 4 and nonempty(entry)
                    and entry[0] in ("A", "B", "C"), f"{route}: invalid operation evidence")
        check_statuses(ledger, page)

    # Catch a new literal dispatcher route without duplicating the route list in this script.
    non_routes = {"admin/status/admin-only", "admin/status/obsolete", "admin/system/admin"}
    discovered = route_literals(source)
    require(discovered - set(routes) == non_routes, f"unmapped or unknown source paths: {sorted(discovered - set(routes) - non_routes)}")

    for contract in ledger["contracts"]:
        require((ROOT / contract["baseline"]).is_file(), f"contract source missing: {contract['id']}")
        require(nonempty(contract["operation"]), f"contract operation missing: {contract['id']}")
        require(contract["status"] in ledger["verification"]["test_statuses"], f"contract status invalid: {contract['id']}")
        evidence = check_evidence(contract["evidence"], f"contract {contract['id']}")
        if contract["status"] in set(ledger["verification"]["evidence_required"]):
            require(bool(evidence), f"contract {contract['id']}: status {contract['status']} requires evidence")

    for item in ledger["home_only"]:
        require(nonempty(item["id"]) and nonempty(item["unresolved"]), "Home-only id and unresolved required")
        check_implementation(ledger, item, item["id"])
        check_test(ledger, item, item["id"], rationale=False)

    require(ledger["field_inventory"]["source"] == "fields.json", "field inventory must reference fields.json")

    for capability in ledger["capabilities"]:
        evidence = capability["evidence"]
        if evidence.startswith("https://"):
            continue
        require((ROOT / evidence).is_file(), f"capability evidence missing: {evidence}")

    require(nonempty(ledger["known_inventory_gaps"]), "known inventory gaps required")
    return check_home_routes(ledger)


def main() -> None:
    if sys.argv[1:] != ["--check"]:
        raise SystemExit("usage: inventory.py --check")
    ledger = json.loads((HERE / "ledger.json").read_text())
    home = validate(ledger)
    count, actions, interfaces, uncovered, gated = check_fields(ledger)
    print(
        f"OK: {count} field records, {actions} row actions, {interfaces} interfaces, "
        f"{uncovered} uncovered, {gated} authorization gates, {len(ledger['home_only'])} Home-only decisions, "
        f"{len(ledger['contracts'])} contracts; {home}"
    )


if __name__ == "__main__":
    main()
