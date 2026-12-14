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

    events = read_csv(root / "events.csv")
    require({row["id"] for row in events if row["component"] == "uhttpd" and row["result"] == "not_started_budget"} >= {"http17n", "http18n"}, "HTTP precheck events")

    response_hashes = read_csv(root / "responses.csv")
    for row in response_hashes:
        require(re.fullmatch(r"[0-9a-f]{64}", row["canonical_sha256"]), f"bad response hash for {row['method']}")

    digest = hashlib.sha256()
    for path in sorted(root.iterdir()):
        if path.is_file() and path.suffix == ".csv":
            digest.update(path.name.encode())
            digest.update(path.read_bytes())
    print(f"artifacts={len(artifacts)} selectors={len(selectors)} management={len(management)} ra={len(ra)} http={http_state}")
    print(f"management_labels={dict(sorted(labels.items()))}")
    print(f"csv_bundle_sha256={digest.hexdigest()}")
    print("acceptance evidence consistency checks passed")


if __name__ == "__main__":
    main()
