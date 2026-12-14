from pathlib import Path
import csv
import hashlib
import json
import re
import sys


root = Path(sys.argv[1])
out = Path(__file__).resolve().parents[2] / "docs/reviews/ax3000t-accept-20261214"
windows = []
samples = []
artifacts = set()


def classify(identifier):
    legacy = re.fullmatch(r"[uefv][0-9]{2}", identifier)
    if legacy:
        name = {"e": "empty", "u": "uci", "v": "validate_data", "f": "fwtool"}[identifier[0]]
        side = {"u06": "N", "u07": "V", "v02": "N", "f02": "N"}.get(
            identifier,
            "V" if name in ("validate_data", "fwtool") else "E" if name == "empty" else "O",
        )
        return name, side

    component = re.fullmatch(r"(uci|val)[0-9]{2}([bonv])", identifier)
    if component:
        name = {"uci": "uci", "val": "validate_data"}[component[1]]
        side = {"b": "N", "n": "N", "o": "O", "v": "V"}[component[2]]
        return name, side

    http = re.fullmatch(r"http[0-9]{2}([nov])", identifier)
    if http:
        return "uhttpd", {"n": "N", "o": "O", "v": "V"}[http[1]]
    combo = re.fullmatch(r"combo[0-9]{2}([ovhn])", identifier)
    if combo:
        return "combo", combo[1].upper()
    return None


expected_rc = {
    "empty": ["0"],
    "uci": ["0", "1"],
    "validate_data": ["0", "1"],
    "fwtool": ["0", "0", "1", "0"],
    "uhttpd": ["0"],
    "combo": ["0"],
}
expected_responses = {
    "empty": [],
    "uci": ["ready"],
    "validate_data": ["port - 80 = true", "port - 65536 = false"],
    "fwtool": ["d204c1530d82d1901699e2e0c60ad32826bdbd5c50a5bd80d20c6ae4db3503cc"],
    "uhttpd": ["static", "cancel", "static"],
    "combo": ["static", "version", "cancel", "version_after_cancel", "features"],
}


# Oracle, same minimal fixture as the board, without the full set of LuCI helpers.
VERSION = "9b5e44e2932fa1b1dbcb7bce343bb9f6beefe27bece34b98c8a60cf496214475"
FEATURES = "3d8686c157ea7d63eefb27ee61bce7f4615c6ff6b104f39daeb8034576127f4f"


for log in sorted(root.glob("*.log"), key=lambda path: path.stat().st_mtime_ns):
    identifier = log.stem
    classification = classify(identifier)
    text = log.read_text()
    if classification is None or not text:
        continue
    name, side = classification

    digest = re.search(r"^(\w{64})  root/" + name + r"$", text, re.MULTILINE)
    if digest:
        artifacts.add((name, side, digest[1]))

    if name == "combo":
        for digest_value, program in re.findall(r"^([0-9a-f]{64})  root/(ubusd|rpcd|uhttpd)$", text, re.MULTILINE):
            artifacts.add((program, side, digest_value))
    replies = []
    readings = []
    exits = []
    responses = []
    utc = ""
    case_number = 0
    for line in text.splitlines():
        words = line.split()
        if not words:
            continue
        if words[0] == "case":
            case_number += 1
        if words[0] in ("sample", "pre", "transfer", "clean", "done"):
            readings.append(int(words[-2]))
            samples.append((identifier, case_number, words[0], words[1] if len(words) == 4 else "", *words[-2:]))
        if line.endswith("Z"):
            utc = line
        if words[0] == "exit":
            exits.append(words[1:])
        if line == "ready" or line.startswith("port - ") or line.endswith("  root/img"):
            responses.append(words[0] if len(words[0]) == 64 else line)
        if name == "uhttpd" and (line.startswith("static ") or line == "cancel"):
            responses.append(line.split()[0])

        if name == "combo" and words[0] in expected_responses[name]:
            responses.append(words[0])
        if name == "combo" and words[0] == "reply":
            _, label, payload = line.split(" ", 2)
            canonical = json.dumps(json.loads(payload), sort_keys=True).encode()
            replies.append((label, hashlib.sha256(canonical).hexdigest()))

    if re.search(r"^clean ", text, re.MULTILINE) and exits and not re.search(r"^(stop |abort)", text, re.MULTILINE):
        if not (digest or name == "empty") or [entry[0] for entry in exits] != expected_rc[name]:
            raise ValueError(f"{identifier}: identity or exit mismatch")
        if responses != expected_responses[name]:
            raise ValueError(f"{identifier}: response sequence mismatch")
        if name == "combo" and replies != [("version", VERSION), ("version_after_cancel", VERSION), ("features", FEATURES)]:
            raise ValueError(f"{identifier}: management reply mismatch")
        status = "clean"
    elif text.startswith("limits "):
        status = "budget" if "stop budget " in text else "error"
    else:
        status = "budget" if readings and not any(line.startswith("transfer ") for line in text.splitlines()) else "error"

    row = [identifier, name, side, utc, min(readings) if readings else "", status, len(exits)]
    row.extend(" ".join(entry[index] for entry in exits) for index in range(4))
    row.append("|".join(responses))
    windows.append(row)


for filename, header, rows in (
    ("windows", "id component side utc min_KiB status calls rc elapsed_us cpu_us rss_KiB results", windows),
    ("samples", "id call phase offset_us available_KiB milliC", samples),
    ("artifacts", "component side sha256", sorted(artifacts)),
):
    with (out / (filename + ".csv")).open("w") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(header.split())
        writer.writerows(rows)
