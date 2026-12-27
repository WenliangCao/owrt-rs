#!/usr/bin/env python3
"""Read-only structural and source-reference checks for ledger.json."""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]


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


def validate(ledger: dict) -> str:
    require(ledger.get("schema") == 2, "schema must be 2")
    require(re.fullmatch(r"[0-9a-f]{40}", ledger["baseline_commit"]) is not None, "bad baseline commit")
    reference = ledger["reference"]
    require(re.fullmatch(r"[0-9a-f]{40}", reference["commit"]) is not None, "bad reference commit")
    require(reference["repository"].startswith("https://"), "reference repository URL required")

    pages = ledger["pages"]
    routes = [page["luci_route"] for page in pages]
    require(len(routes) == len(set(routes)), "duplicate LuCI routes")
    source = "\n".join(
        path.read_text() for path in (ROOT / "components/luci/src").rglob("*.rs")
    )
    for page in pages:
        route = page["luci_route"]
        require(route.startswith("admin/"), f"{route}: route must be under admin/")
        require(nonempty(page["operations"]), f"{route}: operations required")
        require(nonempty(page["configuration_scope"]), f"{route}: configuration_scope required")
        require(nonempty(page["home_anchors"]), f"{route}: home_anchors required")
        require(page["disposition"] in {"shared", "recompose", "adapt", "legacy_recompose"}, f"{route}: bad disposition")
        baseline = ROOT / page["baseline_source"]
        require(baseline.is_file(), f"{route}: baseline source missing: {baseline}")
        require('"' + route + '"' in baseline.read_text(), f"{route}: route not present in baseline source")
        check_statuses(ledger, page)

    # Catch a new literal dispatcher route without duplicating the route list in this script.
    non_routes = {"admin/status/admin-only", "admin/status/obsolete", "admin/system/admin"}
    discovered = set(re.findall(r'"((?:admin/(?:status|network|system)/)[a-z0-9_/-]+)"', source))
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

    fields = ledger["field_inventory"]
    require(fields["status"] in {"partial", "complete"}, "field inventory status invalid")
    require(nonempty(fields["uncovered"]) or fields["status"] == "complete", "uncovered fields must be explicit")
    for entry in fields["enumerated"]:
        baseline = ROOT / entry["baseline_source"]
        require(baseline.is_file(), f"field source missing: {entry['baseline_source']}")
        text = baseline.read_text()
        require(nonempty(entry["fields"]), "enumerated field list cannot be empty")
        for field in entry["fields"]:
            require('"' + field + '"' in text, f"field {field} not found in {entry['baseline_source']}")
        require(set(entry["routes"]) <= set(routes), f"unknown field routes: {entry['routes']}")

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
    print(f"OK: {len(ledger['pages'])} pages, {len(ledger['home_only'])} Home-only decisions, {len(ledger['contracts'])} contracts; {home}")


if __name__ == "__main__":
    main()
