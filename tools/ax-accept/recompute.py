#!/usr/bin/env python3
"""Recompute the committed, redacted B02 acceptance counts."""

import csv
import hashlib
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path


def read_csv(path):
    with path.open(newline="") as stream:
        return list(csv.DictReader(stream))


def require(condition, message):
    if not condition:
        raise SystemExit(f"invalid acceptance evidence: {message}")


def main():
    root = Path(sys.argv[1]) if len(sys.argv) == 2 else Path("docs/reviews/ax3000t-accept-20261214")
    artifacts = read_csv(root / "artifacts.csv")
    require(artifacts, "empty artifact table")
    require(all(re.fullmatch(r"[0-9a-f]{64}", row["sha256"]) for row in artifacts), "bad artifact hash")
    identities = read_csv(root / "identities.csv")
    require({row["component"] for row in identities} == {"validate_data", "fwtool"}, "stock/release identity components")
    require(all(row["openwrt_sha256"] == row["v041_sha256"] for row in identities), "stock/release executable identity")
    artifact_identities = {(row["component"], row["side"], row["sha256"]) for row in artifacts}
    require(all((row["component"], "V", row["v041_sha256"]) in artifact_identities for row in identities), "identity matches tested artifact")
    dependencies = read_csv(root / "dependencies.csv")
    require(len(dependencies) == 7, "original/release dependency count")
    require(all(row["openwrt_sha256"] == row["v041_sha256"] for row in dependencies), "stock/release dependency identity")

    selectors = read_csv(root / "selectors.csv")
    by_run = defaultdict(list)
    for row in selectors:
        by_run[row["run"]].append(row)
        for key in ("validation", "kmodloader", "cgi", "uclient", "ujail", "fwtool"):
            require(re.fullmatch(r"[0-9a-f]{64}", row[key]), f"bad selector hash in {row['run']}/{row['step']}")
    require({key: len(value) for key, value in by_run.items()} == {"combo2": 13, "combo3": 13}, "selector rollback count")

    management = read_csv(root / "management.csv")
    require(len(management) == 32, "management window count")
    require(Counter(row["run"] for row in management) == {"manage2": 16, "manage3": 16}, "management run count")
    labels = Counter()
    for row in management:
        labels.update(re.findall(r"(?:static|version|features|denied|cancel)(?=/|$)", row["replies_us"]))
    require(sum(int(row["cancelled"]) for row in management) == 34, "management cancellations")
    require(labels["static"] == 30, "static replies")
    require(labels["version"] == 26, "version replies")
    require(labels["features"] == 16, "feature replies")
    require(labels["denied"] == 26, "denied replies")

    ra = read_csv(root / "ra.csv")
    require(len(ra) == 7, "RA window count")
    require(all(row["server"] == "b3476d526969e5acb3ca54d0674c4fc895b08c5f2f52ab6cf372afb89a849e29" for row in ra), "RA server identity")

    windows = read_csv(root / "windows.csv")
    candidate_http = [row for row in windows if row["component"] == "uhttpd" and row["side"] == "N"]
    require(len(candidate_http) >= 1, "candidate HTTP window count")
    require(all(row["status"] in ("clean", "budget") for row in candidate_http), "candidate HTTP window state")
    if any(row["status"] == "clean" for row in candidate_http):
        http_state = "clean"
    else:
        require(all(row["calls"] == "0" for row in candidate_http), "candidate HTTP budget calls")
        http_state = "not_started_budget"

    validation = [
        row for row in windows
        if row["component"] == "validate_data" and row["status"] == "clean"
    ]
    native_validation = [row for row in validation if row["side"] == "N"]
    release_validation = [row for row in validation if row["side"] == "V"]
    require(len(native_validation) >= 2, "candidate validate_data board comparisons")
    require(len(release_validation) >= 3, "release validate_data board comparisons")
    expected_validation = "port - 80 = true|port - 65536 = false"
    require(all(row["results"] == expected_validation for row in validation), "validate_data response parity")
    require(all(row["rc"] == "0 1" and row["calls"] == "2" for row in validation), "validate_data exit-code parity")

    uci_b02 = [row for row in windows if row["id"] == "uci06b"]
    require(len(uci_b02) == 1 and uci_b02[0]["status"] == "clean" and uci_b02[0]["rc"] == "0 1", "B02 UCI board window")

    events = read_csv(root / "events.csv")
    require(all(row["health_checks"] == "5/5" for row in events), "device health checks")
    require(all(row["network_interruption"] == "0" and row["reboot"] == "0" for row in events), "device interruption or reboot")
    require({row["id"] for row in events if row["component"] == "uhttpd" and row["result"] == "not_started_budget"} >= {"http17n", "http18n"}, "HTTP precheck events")
    require(any(row["id"] == "http19n" and row["result"] == "clean" for row in events), "HTTP candidate window event")
    require(any(row["id"] == "val16v" and row["result"] == "clean" for row in events), "release validation window event")
    require(any(row["id"] == "recovery21" and row["kind"] == "network_recovery" for row in events), "final network recovery event")
    require(any(row["id"] == "recovery27" and row["kind"] == "network_recovery" for row in events), "post-combo network recovery event")
    require({row["id"] for row in events} >= {"http20o", "http21v", "combo03o", "combo04v", "combo05n"}, "O/V HTTP and combo events")
    require(any(row["id"] == "combo05n" and row["result"] == "not_started_budget" for row in events), "candidate combo budget refusal")

    coverage = read_csv(root / "coverage.csv")
    require({row["id"] for row in coverage} >= {"29", "30", "31", "32"}, "new acceptance coverage rows")

    response_hashes = read_csv(root / "responses.csv")
    for row in response_hashes:
        require(re.fullmatch(r"[0-9a-f]{64}", row["canonical_sha256"]), f"bad response hash for {row['method']}")

    digest = hashlib.sha256()
    for path in sorted(root.iterdir()):
        if path.is_file() and path.suffix == ".csv":
            digest.update(path.name.encode())
            digest.update(path.read_bytes())
    print(f"artifacts={len(artifacts)} identities={len(identities)} shared_dependencies={len(dependencies)} selectors={len(selectors)} management={len(management)} ra={len(ra)} http={http_state}")
    print(f"management_labels={dict(sorted(labels.items()))}")
    print(f"csv_bundle_sha256={digest.hexdigest()}")
    print("acceptance evidence consistency checks passed")


if __name__ == "__main__":
    main()
