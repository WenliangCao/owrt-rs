"""Compare ordered callbacks, timing, wire bytes, destinations and exit codes."""

import hashlib
import json
from pathlib import Path
import struct
import subprocess as sp
import sys
from collections import Counter
from dataclasses import replace

from cases import LEASE_LENGTHS, cases

HERE = Path(__file__).resolve().parent


def valid_checksum(data):
    data += b"\0" * (len(data) % 2)
    s = sum(v[0] for v in struct.iter_unpack("!H", data))
    while s > 65535:
        s = (s & 65535) + (s >> 16)
    return s == 65535


def normalize(line):
    row = line.split()
    if not row or (row[0] == "F" and len(row) != 4) or (row[0] == "H" and len(row) < 5):
        raise ValueError("invalid effect shape")
    if row[0] == "H":
        env = sorted(row[4:], key=lambda item: item.partition("=")[0])
        if len(set(part.partition("=")[0] for part in env)) != len(env):
            raise ValueError("duplicate environment variable")
        return row[:4] + env
    if row[0] == "F":
        packet = bytes.fromhex(row[3])
        if row[2] == "ffffffff":
            length = len(packet)
            pseudo = packet[12:20] + b"\0\x11" + packet[24:26] + packet[20:]
            if not (packet[:2] == b"E\0" and packet[2:4] == struct.pack("!H", length)
                    and packet[6:10] == b"\0\0@\x11"
                    and packet[16:24] == bytes.fromhex("ffffffff00440043")
                    and packet[24:26] == struct.pack("!H", length-20)
                    and valid_checksum(packet[:20]) and valid_checksum(pseudo)):
                raise ValueError("invalid IPv4/UDP framing or checksum")
            # Header checksum verified independently; retain every other field.
            packet = packet[:26] + b"\0\0" + packet[28:]
        return row[:3] + [packet.hex()]
    if row != ["background"]:
        raise ValueError("unexpected record")
    return row


# Exact generator indices for every exception. Each digit is one transmitted
# frame; index zero is the first deterministic draw (01:02:03:04 on the wire).
# A mask over an entire case could otherwise hide a stale SELECT or retransmit.
IDS = {
    **{f"lease-{seconds}": ("000000", "001234") for seconds in LEASE_LENGTHS},
    "netifd": ("0000001", "0012345"),
    "absent-id-usr1": ("00011", "00122"),
    "zero-id-usr1": ("00011", "00122"),
    "absent-id-short-send": ("000000", "001111"),
    "zero-id-short-send": ("000000", "001111"),
    "absent-id-long-send": ("0000", "0012"),
    "zero-id-long-send": ("0000", "0012"),
    "absent-id-short": ("000000", "001111"),
    "zero-id-short": ("000000", "001111"),
    "absent-id-long": ("0000", "0012"),
    "zero-id-long": ("0000", "0012"),
    "no-lease": ("000", "001"),
    "address-change": ("00001", "00123"),
    "failed-callback-time": ("000", "001"),
    "renew-rebind": ("00000", "00111"),
    "renew-send-error": ("0000", "0011"),
    "rebind-exhaustion": ("00000011", "00111122"),
    "long-lease": ("0000", "0012"),
    "nak-after-renew": ("00011", "00122"),
    "renew-requested": ("000", "001"),
    "second-renew": ("00011", "00122"),
}
SECS = {("b-trumps-n", 3): (29, 0), ("b-trumps-n", 4): (29, 0),
        ("release-at-exit", 2): (5, 0)}


def compare(case, expected, actual):
    if len(expected) != len(actual):
        raise ValueError(f"{len(expected)} vs {len(actual)} records")
    delta = Counter()
    frames = 0
    ids = IDS.get(case.name)
    if case.fresh != (ids is not None):
        raise ValueError("unregistered or inactive transaction exception")
    for i, (a, b) in enumerate(zip(expected, actual)):
        left, right = normalize(a), normalize(b)
        if left[0] == right[0] == "F" and left[:3] == right[:3]:
            one, two = bytearray.fromhex(left[3]), bytearray.fromhex(right[3])
            offset = 28 if left[2] == "ffffffff" else 0
            tx = slice(offset+4, offset+8)
            secs = slice(offset+8, offset+10)
            if ids:
                if frames >= len(ids[0]) or any(
                    data[tx] != (0x04030201 + int(index[frames])).to_bytes(4, "little")
                    for data, index in zip((one, two), ids)
                ):
                    raise ValueError(f"unexpected transaction at frame {frames}")
            if case.fresh and one[tx] != two[tx]:
                delta["xid"] += 1
                one[tx] = two[tx]
            if case.secs and one[secs] != two[secs]:
                pair = tuple(int.from_bytes(data[secs], "big") for data in (one, two))
                if SECS.get((case.name, frames)) != pair:
                    raise ValueError("unexpected seconds difference")
                delta["secs"] += 1
                one[secs] = two[secs]
            frames += 1
            if one != two:
                n = next((j for j, (x, y) in enumerate(zip(one, two)) if x != y),
                         min(len(one), len(two)))
                raise ValueError(f"frame {i} byte {n}: {one[n:n+24].hex()} vs {two[n:n+24].hex()}")
            continue
        if left != right:
            only = (set(left)-set(right), set(right)-set(left))
            raise ValueError(f"record {i} {left[:3]} vs {right[:3]}: {str(only)[:220]}")
    if ids and frames != len(ids[0]):
        raise ValueError("wrong number of exchanges")
    if delta["secs"] != sum(name == case.name for name, _ in SECS):
        raise ValueError("missing elapsed-time exception")
    if bool(delta["xid"]) != case.fresh or bool(delta["secs"]) != case.secs:
        raise ValueError("expected named exception was not exercised")
    return delta


def replay(bin_args, case, rust):
    proc = sp.run([*bin_args, *case.args], input=case.trace(rust), env={},
                  capture_output=True, timeout=8)
    if proc.returncode != case.status:
        raise ValueError(f"exit {proc.returncode} wanted {case.status}: {proc.stderr[:200]!r}")
    return proc.stdout.decode().splitlines()


def contract(lines):
    expected = (HERE.parents[1] / "components/udhcpc/src/wan.env").read_text()
    count = 0
    for line in lines:
        row = normalize(line)
        if row[0] == "H" and row[3] in ("bound", "renew"):
            values = [item.split("=", 1) for item in row[4:]]
            env = "".join(f"{key}={bytes.fromhex(value).decode()}\n" for key, value in values)
            if env != expected:
                raise ValueError("C output differs from shared WAN v1 fixture")
            count += 1
    if count != 5:
        raise ValueError(f"missing hook, got {count}/5")


def controls(case, oracle, rust):
    """Falsify the comparator itself at the two intentional exceptions."""
    rejected = []

    def reject(name, lines, declaration=case):
        try:
            compare(declaration, oracle, lines)
        except ValueError:
            rejected.append(name)
        else:
            raise ValueError(f"false acceptance of {name}")

    def change(name, index, col, func):
        updated = rust.copy()
        cells = updated[index].split()
        cells[col] = func(cells[col])
        updated[index] = " ".join(cells)
        reject(name, updated)

    def toggle(offset):
        def flip(text):
            packet = bytearray.fromhex(text)
            packet[offset] ^= 1
            return packet.hex()
        return flip

    frames = [n for n, line in enumerate(rust) if line.startswith("F ")]
    if case.name == "netifd":
        renew = next(n for n, line in enumerate(rust) if " renew " in line)
        frame = frames[2]  # first unicast; no checksum to mask a corrupt XID
        reject("unlisted-renewal", rust, replace(case, name="unlisted-renewal"))
        reject("missing-repeat", rust[:renew] + rust[renew+1:])
        moved = rust.copy()
        moved[renew], moved[frame] = moved[frame], moved[renew]
        reject("effect-order", moved)
        doubled = rust.copy()
        doubled[renew] += " " + doubled[renew].split()[-1]
        reject("duplicate-key", doubled)
        change("hook-path", renew, 2, lambda _: "/other")
        change("hook-value", renew, -1, lambda value: value + "00")
        change("action", renew, 3, lambda _: "bound")
        change("time", frame, 1, lambda value: str(int(value) + 1))
        change("destination", frame, 2, lambda _: "c0000202")
        change("wrong-fresh-id", frame, 3, toggle(4))
        change("wire-body", frame, 3, toggle(12))
        change("ip-checksum", frames[0], 3, toggle(10))
        change("udp-checksum", frames[0], 3, toggle(26))
    elif case.name == "b-trumps-n":
        # The second exception remains present. A boolean comparison would
        # silently accept loss of the first if the entire frame were copied.
        partial = rust.copy()
        partial[frames[3]] = oracle[frames[3]]
        reject("missing-secs", partial)
    elif case.name == "release-at-exit":
        change("unexpected-secs", frames[2], 3, toggle(9))
    return rejected


def run(c, rust):
    rejected = []
    totals, changes, digest = Counter(), Counter(), hashlib.sha256()
    errors = 0
    seen = set()
    for case in cases():
        if case.name in seen:
            raise ValueError(f"duplicate case {case.name}")
        seen.add(case.name)
        try:
            a = replay(c, case, False)
            b = replay(rust, case, True)
            delta = compare(case, a, b)
            if case.name == "netifd":
                contract(a)
            rejected.extend(controls(case, a, b))
            changes.update(delta)
            totals["cases"] += 1
            totals["frames"] += sum(line.startswith("F ") for line in a)
            totals["hooks"] += sum(line.startswith("H ") for line in a)
            totals["exact"] += not delta
            digest.update(json.dumps([case.name, case.args, case.trace().decode(),
                                      case.trace(True).decode(), a, b, case.status]).encode())
        except (ValueError, sp.TimeoutExpired) as exc:
            print(f"{case.name}: {exc}", file=sys.stderr)
            errors += 1
    if errors:
        raise ValueError(f"{errors} differential failure(s)")
    if missing := (set(IDS) | {name for name, _ in SECS}) - seen:
        raise ValueError(f"missing named exceptions: {sorted(missing)}")
    if len(set(rejected)) != 15:
        raise ValueError("missing comparator controls")
    return {"totals": dict(totals), "projected": dict(changes),
            "controls_rejected": rejected, "sha256": digest.hexdigest()}


if __name__ == "__main__":
    print(json.dumps(run([sys.argv[1]], [sys.argv[2]]), sort_keys=True))
