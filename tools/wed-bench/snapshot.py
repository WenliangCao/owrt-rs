#!/usr/bin/env python3
"""Read one quiescent AX3000T RX snapshot. Never invoke this from a latency run."""

import argparse
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys

from bench import metadata
from evidence import BUILD_IDS, require, sample, verify_build


def analyze(text):
    before, system, raw, after, end = text.split("END\n")
    require(not end, "unexpected observer output")
    start, stop = metadata(before), metadata(after)
    for key in ("boot", "kernel", "wed", "hfo", "first", "alerts", "taint", *BUILD_IDS):
        require(start.get(key) == stop.get(key), f"{key} changed during snapshot")
    require(start["wed"] in ("Y", "N") and start["hfo"] in ("0", "1"), "unknown offload state")
    counters = sample(system, None)
    require(0 < counters["MemAvailable"] <= counters["MemTotal"], "bad memory counters")
    rx = {}
    for line in raw.splitlines():
        key, value = line.split()
        require(key not in rx and re.fullmatch(r"rx[a-z0-9_]+", key) and value.isdecimal(),
                "unexpected or duplicate rx-memory field")
        rx[key] = int(value)
    live = rx["rx_token_rxwi_count"] + rx["rx_token_direct_count"]
    require(live <= rx["rx_token_limit"], "token count exceeds ID space")
    pages = slots = desc = entries = cached = 0
    for index in range(2):
        prefix = f"rx{index}_"
        ring = rx[prefix + "ring_slots"]
        require(ring in (512, 1024, 1536) and rx[prefix + "queued"] < ring,
                "invalid RX ring")
        slots += ring
        require(rx[prefix + "desc_bytes"] == ring * 16 and rx[prefix + "entry_requested_bytes"] in (0, ring * 40),
                "unexpected descriptor or software slot layout")
        desc += rx[prefix + "desc_bytes"]
        entries += rx[prefix + "entry_requested_bytes"]
        pool = prefix + "page_pool_"
        mapped = rx[pool + "dma_pages"]
        balance = (rx[pool + "hold"] - rx[pool + "release"]) % 2**32
        require(balance == rx[pool + "inflight"] == mapped and rx[pool + "alloc_cache"] <= mapped,
                "page counters disagree, retry after traffic stops")
        recycled = rx[pool + "recycled"]
        available = recycled + rx[pool + "alloc_cache"]
        require(recycled <= rx[pool + "size"] and available <= mapped, "impossible pool cache size")
        cached += available
        pages += mapped
    require(rx["rx0_ring_slots"] == rx["rx1_ring_slots"],
            "inconsistent RX geometry")
    token_pages = rx["rx_token_pages"]
    require(token_pages <= live <= 2 * token_pages and token_pages + cached <= pages,
            "live fragments and caches do not fit the mapped pages")
    capacity = counters["memory"]
    if start["wed"] == "N":
        require(not live and not capacity and slots == 3072, "unexpected WED state in software control")
    elif not capacity:
        require(live and slots == 3072 and rx["rx_token_limit"] == 15360 and not rx["rx_token_direct_count"],
                "missing WED capacity or inactive stock RX")
    else:
        require(live and capacity["running"] == 1 and capacity["tx_tokens"] == 4096
                and capacity["rx_bm_slots"] == 65536 and capacity["rx_init_tail"] in (4096, 8192, 12288)
                and capacity["rx_init_tail"] + slots == rx["rx_token_limit"]
                and capacity["rx0_slots"] == capacity["rx1_slots"] == slots // 2,
                "mt76 and WED capacity disagree")
    return dict(before=start, after=stop, system=counters, rx=rx, live_tokens=live,
                mapped_data_kib=pages * 4, token_pages=token_pages, cached_pages=cached,
                single_token_pages=2 * token_pages - live, paired_token_pages=live - token_pages,
                unattributed_pages=pages - token_pages - cached,
                descriptor_bytes=desc, entry_requested_bytes=entries,
                rxwi_allocated_bytes=rx["rx_token_rxwi_bytes"] + rx["rxwi_cache_bytes"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("router", help="SSH alias of an isolated diagnostic device")
    parser.add_argument("output", type=Path)
    parser.add_argument("--image", required=True, help="installed image SHA-256")
    parser.add_argument("--identity", type=Path, required=True, help="offline build identity JSON")
    args = parser.parse_args()
    identity = json.loads(args.identity.read_text())
    require(re.fullmatch("[0-9a-f]{64}", args.image), "invalid image SHA-256")
    script = Path(__file__).with_name("read.sh").read_text()
    command = shlex.join(["sh", "-c", script, "sh", ""])
    os.umask(0o077)
    with args.output.open("x") as out:
        text = subprocess.check_output(["ssh", "-T", "-oBatchMode=yes", "-oConnectTimeout=10", "--",
                                        args.router, command], text=True, timeout=30,
                                       input="metadata\nsnapshot\nmetadata\n")
        report = analyze(text)
        verify_build(identity, args.image, report["before"])
        report.update(image=args.image, identity=identity)
        json.dump(report, out, allow_nan=False, indent=2)
    print(report["live_tokens"], "live tokens,", report["mapped_data_kib"], "KiB mapped RX data")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        sys.exit(f"incomplete snapshot: {error}")
