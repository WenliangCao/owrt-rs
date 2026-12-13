"""Independent whole-second oracle around the 30 s remaining-lease cutoff."""

import argparse
from pathlib import Path

from cases import ACK, BASE, SERVER, Case, reply
from differential import normalize, replay


def expect(got, wanted, context):
    if got != wanted:
        raise ValueError(f"{context}: {got!r} != {wanted!r}")


def check(programs, owner, duration, failed):
    # At the first whole-second half-lease boundary an immediate local
    # failure costs 0 s, whereas a single missing reply costs 3 s.
    first = duration // 2
    wait = 0 if failed else 3
    remaining = duration - first - wait
    defer = remaining > 30
    second = first + wait + (remaining // 2 if defer else 0)
    first_dest = "c0000201" if owner == SERVER else "ffffffff"
    second_dest = first_dest if defer else "ffffffff"
    ticks = 1 + int(not failed) + int(defer)
    actions = ACK + (" F" if failed else "") + " T" * ticks + " D 1 0"
    case = Case("edge", actions, BASE, (reply(2, server=owner, lease=None),
                                        reply(server=owner, lease=duration)))
    effects = []
    for rust, binary in enumerate(programs):
        tag = (owner, duration, failed, "Rust" if rust else "C")
        rows = [normalize(line) for line in replay([binary], case, rust)]
        frames = [row for row in rows if row[0] == "F"]
        expect(len(frames), 4, tag)
        expect([(int(f[1]), f[2]) for f in frames[2:]],
               [(1000 * first, first_dest), (1000 * second, second_dest)], tag)
        expect([(int(h[1]), h[3]) for h in rows if h[0] == "H"],
               [(0, "deconfig"), (0, "bound"), (1000 * second, "renew")], tag)
        # Normalize only after checking every draw. Rebinding continues
        # the same transaction; returning to Bound starts a new one.
        for index, frame in enumerate(frames):
            offset = 4 + (28 if frame[2] == "ffffffff" else 0)
            body = bytearray.fromhex(frame[3])
            draw = [0, 0, 1, 1 + defer][index] if rust else 0
            expect(body[offset:offset+4], (0x04030201 + draw).to_bytes(4, "little"), tag)
            body[offset:offset+4] = bytes(4)
            frame[3] = body.hex()
        effects.append(rows)
    expect(effects[0], effects[1], (owner, duration, failed))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="scratch output from verify.py")
    out = parser.parse_args().out.resolve()
    programs = (out / "host-c/udhcpc", out / "host-rust/udhcpc/target/release/udhcpc-rs")
    count = 0
    for owner in (SERVER, None, "0.0.0.0"):
        for duration in range(58, 70):
            for failed in (True, False):
                check(programs, owner, duration, failed)
                count += 1
    print(f"{count} boundary pairs around remaining == 30 passed")


if __name__ == "__main__":
    main()
