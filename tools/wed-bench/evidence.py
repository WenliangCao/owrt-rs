"""Replay AX3000T counters and iperf3 endpoint measurements without network access."""

from ipaddress import ip_address
from math import ceil, isfinite
import re
from statistics import linear_regression, median

CAPACITY = ("tx_tokens", "rx_bm_slots", "rx_init_tail", "rx0_slots", "rx1_slots")
BUILD_IDS = ("notes", "mt76.ko", "mt76-connac-lib.ko", "mt7915e.ko",
             "mt7981_wo.bin", "mt7981_wa.bin", "mt7981_wm.bin", "mt7981_rom_patch.bin",
             "model", "bootargs-append", "status")
MEMINFO = ("MemFree", "Slab", "SUnreclaim", "Cached", "AnonPages", "Shmem",
           "VmallocUsed", "KernelStack", "PageTables")
RX_RING_REGS = ("WPDMA_RX0_CNT", "WPDMA_RX1_CNT",
                "WED_WPDMA_RING_RX_DATA(0)_CNT", "WED_WPDMA_RING_RX_DATA(1)_CNT",
                "WED_RING_RX_DATA(0)_CNT", "WED_RING_RX_DATA(1)_CNT")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def profile(build):
    """Expected active geometry from the packaged mt7915e WED import."""
    if build["ops"] == "mtk_soc_wed_ops":
        return 1536, 12288, False, False
    match = re.fullmatch(r"mtk_soc_wed_ops_wed_rs_v2_(512|1024|1536)_(4096|8192|12288)_([01])", build["ops"])
    require(match, "unknown WED ABI")
    ring, tail, direct = match.groups()
    return int(ring), int(tail), direct == "1", True


def matches_capacity(build, slots, memory):
    ring, tail, _, rust = profile(build)
    if slots != ring or bool(memory) != rust:
        return False
    return not rust or (memory.get("rx0_slots") == memory.get("rx1_slots") == ring
                        and memory.get("rx_init_tail") == tail and memory.get("rx_bm_slots") == 65536
                        and memory.get("tx_tokens") == 4096 and memory.get("running") == 1)


def verify_manifest(expected, image, *, diagnostic=False):
    require(expected["image"] == image and re.fullmatch("[0-9a-f]{64}", image), "wrong sysupgrade image")
    require(expected.get("diagnostic") is diagnostic, "wrong or missing diagnostic profile")
    profile(expected)
    for key in BUILD_IDS:
        require(re.fullmatch("[0-9a-f]{64}", expected["files"].get(key, "")), f"invalid digest for {key}")


def verify_build(expected, image, observed, *, diagnostic=False):
    """Bind the operator's image hash to running kernel notes and installed files."""
    verify_manifest(expected, image, diagnostic=diagnostic)
    require(expected["kernel"] == observed["kernel"], "wrong kernel release")
    for key in BUILD_IDS:
        require(expected["files"][key] == observed.get(key),
                f"missing or mismatched {key}")


def verify_pair(normal, diagnostic):
    """Compare the identities extracted from two builds of the same profile."""
    verify_manifest(normal, normal["image"])
    verify_manifest(diagnostic, diagnostic["image"], diagnostic=True)
    require(normal["ops"] == diagnostic["ops"], "different WED profiles")
    require(normal["kernel"] == diagnostic["kernel"], "different kernels")
    require(normal["image"] != diagnostic["image"], "identical sysupgrade image")
    a, b = normal["files"], diagnostic["files"]
    changed = sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))
    require(changed == ["mt76.ko"], f"expected only mt76.ko to differ, found {changed}")


def endpoint(text, family):
    address, port = text.rsplit(":", 1)  # %pI6 plus an unbracketed port
    ip = ip_address(address)
    require(ip.version == family and 0 < int(port) < 65536, "invalid PPE endpoint")
    return ip, int(port)


def ppe_row(line, name):
    """Decode the BND 5T projection of mtk_ppe_debugfs.c on NETSYS v2."""
    slot, version, *pairs = line.split()
    fields = dict(pair.split("=", 1) for pair in pairs)
    family = {"IPv4": 4, "IPv6": 6}[version]
    expected = {"orig", "ib1", "ib2", "packets", "bytes"}
    if family == 4:
        expected.add("new")
    require(set(fields) == expected and len(fields) == len(pairs), "PPE field mismatch")
    ib1, ib2 = (int(fields[key], 16) for key in ("ib1", "ib2"))
    require((ib1 >> 28) & 3 == 2 and (ib1 >> 23) & 31 == (0 if family == 4 else 5),
            "PPE state/type changed mid-read")

    def flow(key):
        addresses = fields[key].split("->")
        require(len(addresses) == 2, "invalid PPE tuple")
        return [name(endpoint(address, family)) for address in addresses]

    return dict(slot=int(slot, 16), udp=bool(ib1 & (1 << 30)), ib2=ib2,
                orig=flow("orig"), new=flow("new" if family == 4 else "orig"),
                packets=int(fields["packets"]), bytes=int(fields["bytes"]))


def sample(text, name):
    result = {"ppe": [], "memory": {}}
    for line in text.splitlines():
        key, *values = line.split()
        if re.fullmatch("[0-9a-f]{5}", key):
            result["ppe"].append(ppe_row(line, name))
        elif key == "memory":
            result[key][values[0]] = int(values[1])
        elif key.startswith("cpu"):
            result[key] = list(map(int, values[:8]))  # guest already counted in user/nice
        elif key == "uptime":
            result[key] = float(values[0])
        elif key.startswith(("WED_", "WPDMA_")):
            require(key not in result and re.fullmatch("[0-9a-f]{8}", values[0]), "bad WED MIB")
            result[key] = int(values[0], 16)
        else:
            result[key.removesuffix(":")] = int(values[0])
    return result


def traffic(data, args, name):
    """Keep only the test sockets and receiver statistics. Exclude the control socket."""
    start, end = data["start"], data["end"]
    test = start["test_start"]
    require(test["protocol"].lower() == args.protocol and test["duration"] == args.seconds
            and test["num_streams"] == args.streams and test["reverse"] == (args.mode == "down")
            and test["bidir"] == (args.mode == "both") and test["tos"] == 0
            and test["target_bitrate"] == args.mbps * 1_000_000,
            "unexpected iperf3 workload")
    directions = ["up", "down"] if args.mode == "both" else [args.mode]
    udp = args.protocol == "udp"
    if udp:
        require(test["blksize"] == args.datagram, "wrong UDP datagram size")
    results = [s["udp" if udp else "receiver"] for s in end["streams"]]
    senders = {s["socket"]: s["sender"] for s in results}
    require(len(senders) == len(results) and all(type(value) is bool for value in senders.values()),
            "ambiguous iperf3 socket results")
    sockets = []
    for conn in start["connected"]:
        peer = (ip_address(conn["remote_host"]), conn["remote_port"])
        require(peer == (args.peer, args.port), "wrong peer")
        client = (ip_address(conn["local_host"]), conn["local_port"])
        sockets.append(dict(flow=[name(client), name(peer)],
                            mode="up" if senders.pop(conn["socket"]) else "down"))
    require(not senders, "unmatched iperf3 socket results")
    stats = {}
    for index, direction in enumerate(directions):
        suffix = "_bidir_reverse" if index else ""
        received = end["sum_received" + suffix]
        stats[direction] = dict(seconds=received["seconds"], bytes=received["bytes"])
        if udp:
            for field in ("packets", "lost_packets", "jitter_ms"):
                stats[direction][field] = received[field]
        else:
            stats[direction]["retransmits"] = end["sum_sent" + suffix]["retransmits"]
    return dict(sockets=sockets, stats=stats, version=start["version"])


def matched(row, flow, direction, udp):
    if row["udp"] != udp:
        return False
    if direction == "up":
        return row["orig"] == flow and row["new"][1] == flow[1]
    return row["new"] == flow[::-1] and row["orig"][0] == flow[1]


def path(rows, flow, direction, udp):
    matches = [r for r in rows if matched(r, flow, direction, udp)]
    if len(matches) != 1:
        return None
    row = matches[0]
    # MTK_FOE_IB2_DEST_PORT_V2 bits 12:9, WDMA_WINFO_V2 bit 19.
    port = (row["ib2"] >> 9) & 15
    if (direction == "up" and port == 1) or (direction == "down" and port == 8 and row["ib2"] & (1 << 19)):
        return row
    return None


def forwarding(run, windows, issues):
    """Count only complete, growing paths, including the ACK direction for TCP."""
    plan = run["plan"]
    udp = plan["protocol"] == "udp"
    needed = set()
    total = {"up": 0, "down": 0}
    verified = 0
    enabled = run["before"]["wed"] == "Y" and run["before"]["hfo"] == "1"
    for stream in run["traffic"]["sockets"]:
        flow = stream["flow"]
        directions = [stream["mode"]] if udp else ["up", "down"]
        needed.update(directions)
        paths = {d: [path(w["ppe"], flow, d, udp) for w in windows] for d in directions}
        if not all(all(rows) for rows in paths.values()):
            continue
        if len(directions) == 2 and any(
            up["slot"] == down["slot"] or up["new"] != down["orig"][::-1]
            for up, down in zip(paths["up"], paths["down"])
        ):
            continue
        if not all(a["slot"] == b["slot"] and a["ib2"] == b["ib2"]
                   and a["orig"] == b["orig"] and a["new"] == b["new"]
                   and a["packets"] < b["packets"] and a["bytes"] < b["bytes"]
                   for rows in paths.values() for a, b in zip(rows, rows[1:])):
            continue
        verified += 1
        # TCP requires growing reverse ACKs as evidence. Only the sending
        # direction belongs in this socket's PPE-to-payload comparison.
        direction = stream["mode"]
        rows = paths[direction]
        total[direction] += rows[-1]["bytes"] - rows[0]["bytes"]
    if enabled and verified != len(run["traffic"]["sockets"]):
        issues.append("PPE missing, ambiguous, reused, misrouted or stalled on test flows")
    if not enabled and any(
        matched(row, stream["flow"], direction, udp)
        for w in windows for row in w["ppe"] for stream in run["traffic"]["sockets"]
        for direction in ("up", "down")
    ):
        issues.append("unexpected PPE binding in control")
    seconds = windows[-1]["uptime"] - windows[0]["uptime"]
    result = {"ppe_growing_streams": verified}
    for direction in sorted(needed):
        result[f"ppe_{direction}_mbps"] = total[direction] * 8 / seconds / 1e6
    if run["before"]["wed"] == "Y":
        # Each queue is programmed through WLAN, WED's WPDMA mirror, and
        # WED's receive ring. A fixed queue length is invariant across a run.
        # Require all three views so an absent or stale ring cannot pass merely
        # because the traffic counters elsewhere happen to move.
        snapshots = [[w[key] for key in RX_RING_REGS] for w in windows]
        if any(len(set(row)) != 1 for row in snapshots):
            issues.append("RX ring capacity differs across WLAN, WED mirror or data ring")
        for row, window in zip(snapshots, windows):
            if not matches_capacity(run["identity"], row[0], window["memory"]):
                issues.append("AX3000T allocation and programmed capacity mismatch")
        if len({tuple(row) for row in snapshots}) != 1:
            issues.append("RX ring capacity changed during capture")
        for direction, keys in [("up", ["WED_RTQM_Q2B_MIB"]),
                                ("down", ["WED_WDMA_RX_MIB(0)", "WED_WDMA_RX_MIB(1)"])]:
            deltas = []
            for a, b in zip(windows, windows[1:]):
                diff = [b[k] - a[k] for k in keys]
                if min(diff) < 0 or enabled and direction in needed and sum(diff) == 0:
                    issues.append(f"WED {direction} MIB decreased or stalled")
                deltas.append(sum(diff))
            result[f"wed_{direction}_mib_delta"] = sum(deltas)
        if any(w["WED_RX_BM_ERR_STS"] or w["memory"].get("running", 1) != 1 for w in windows):
            issues.append("RX BM error or WED stopped")
        for key in CAPACITY:
            if len({w["memory"].get(key) for w in windows}) > 1:
                issues.append(f"WED capacity changed: {key}")
    elif any("WED_RTQM_Q2B_MIB" in w or w["memory"].get("running") for w in windows):
        issues.append("WED observer still active in control")
    return result


def cpu(a, b, key):
    ticks = [y - x for x, y in zip(a[key], b[key], strict=True)]
    require(len(ticks) == 8 and min(ticks) >= 0 and sum(ticks) > 0, "invalid CPU counters")
    busy = sum(ticks) - ticks[3] - ticks[4]
    return busy / 100, 100 * busy / sum(ticks)  # USER_HZ=100 on the target


def summarize(run):
    plan = run["plan"]
    before, after = run["before"], run["after"]
    for observed in (before, after):
        verify_build(run["identity"], run["image"], observed)
    issues = []
    for key in ("boot", "wed", "hfo", "first", "alerts", "taint"):
        if before[key] != after[key]:
            issues.append(f"{key} changed during capture")
    require(before["wed"] in ("Y", "N") and before["hfo"] in ("0", "1"), "unknown offload state")
    idle, load, cool = run["idle"], run["load"], run["cool"]
    require(len(idle) == plan["idle"] + 1 and len(load) == plan["seconds"] + 1
            and len(cool) == plan["cool"], "incomplete sampling window")
    setup = load[0]["uptime"] - idle[-1]["uptime"]
    require(0 <= setup <= 15, "invalid iperf3 setup window")
    if abs(load[-1]["uptime"] - load[0]["uptime"] - plan["seconds"]) > 0.5:
        issues.append("CPU sampling duration differs from workload")
    for group in (idle, load, [load[-1]] + cool):
        if any(not 0.5 <= b["uptime"] - a["uptime"] <= 1.5 for a, b in zip(group, group[1:])):
            issues.append("missed sample or stalled observer")
    values = {"total_kib": idle[0]["MemTotal"], "setup_s": setup}
    for phase, rows in (("idle", idle), ("load", load), ("cool", cool)):
        require(all(0 < r["MemAvailable"] <= r["MemTotal"] == idle[0]["MemTotal"] for r in rows),
                "invalid memory counters")
        used = [r["MemTotal"] - r["MemAvailable"] for r in rows]
        values[phase + "_used_kib"] = median(used)
        values[phase + "_peak_kib"] = max(used)
        values[phase + "_available_kib"] = median(r["MemAvailable"] for r in rows)
        values[phase + "_min_available_kib"] = min(r["MemAvailable"] for r in rows)
        # Some of these counters overlap, e.g. Slab includes SUnreclaim.
        # Retain their individual distributions without adding them to used.
        for key in MEMINFO:
            counters = [r[key] for r in rows if key in r]
            if counters:
                require(len(counters) == len(rows) and min(counters) >= 0, f"invalid {key} window")
                values[f"{phase}_{key}_kib"] = median(counters)
                values[f"{phase}_{key}_peak_kib"] = max(counters)
    values["recovered_used_kib"] = cool[-1]["MemTotal"] - cool[-1]["MemAvailable"]
    for key in ("cpu", "cpu0", "cpu1"):
        values["idle_" + key + "_pct"] = cpu(idle[0], idle[-1], key)[1]
        values["load_" + key + "_pct"] = cpu(load[0], load[-1], key)[1]
    sockets = run["traffic"]["sockets"]
    expected = plan["streams"] * (2 if plan["mode"] == "both" else 1)
    require(len(sockets) == len({tuple(s["flow"]) for s in sockets}) == expected,
            "missing or duplicate iperf3 data stream")
    directions = {"up", "down"} if plan["mode"] == "both" else {plan["mode"]}
    stats = run["traffic"]["stats"]
    require(set(stats) == directions, "missing receiver")
    for direction, row in stats.items():
        require(row["bytes"] > 0 and abs(row["seconds"] - plan["seconds"]) < 1,
                "missing or truncated traffic")
        values[direction + "_mbps"] = row["bytes"] * 8 / row["seconds"] / 1e6
        require(sum(s["mode"] == direction for s in sockets) == plan["streams"],
                "missing or ambiguous sender direction, recapture the window")
        if plan["protocol"] == "udp":
            require(0 <= row["lost_packets"] <= row["packets"] > 0, "invalid UDP counters")
            values[direction + "_loss_pct"] = row["lost_packets"] * 100 / row["packets"]
            values[direction + "_jitter_ms"] = row["jitter_ms"]
        else:
            values[direction + "_retransmits"] = row["retransmits"]
    values["cpu_s_per_gib"] = cpu(load[0], load[-1], "cpu")[0] * 2**30 / sum(s["bytes"] for s in stats.values())
    latencies = run["connect_ms"]
    times = sorted(ms for ms in latencies if ms is not None)
    require(len(latencies) == (plan["seconds"] - 2) * 10 and times and times[0] > 0,
            "missing TCP latency samples")
    for p in (50, 95, 99, 100):
        values[f"connect_p{p}_ms"] = times[ceil(len(times) * p / 100) - 1]
    values["connect_errors"] = len(latencies) - len(times)
    values["max_probe_lag_ms"] = run["max_probe_lag_ms"]
    if values["max_probe_lag_ms"] >= 100:
        issues.append("probe delayed by a full period")
    if values["connect_errors"]:
        issues.append("failed or timed out TCP probes")
    values.update(forwarding(run, [load[i] for i in flow_times(plan["seconds"])], issues))
    for direction in directions:
        values[f"{direction}_ppe_to_payload_rate_ratio"] = (
            values[f"ppe_{direction}_mbps"] / values[f"{direction}_mbps"]
        )
    require(all(isfinite(value) for value in values.values()), "nonfinite measurement")
    return dict(wed=before["wed"], hfo=before["hfo"], metrics=values, issues=sorted(set(issues)))


def flow_times(seconds):
    return (seconds // 4, seconds // 2, 3 * seconds // 4)


def cell(wed, hfo):
    return ("1" if wed == "Y" else "0") + hfo


def identity(run):
    before = run["before"]
    snapshot = run["load"][flow_times(run["plan"]["seconds"])[0]]
    memory = snapshot["memory"]
    return dict(sha256=run["image"], ops=run["identity"]["ops"], kernel=before["kernel"], wed=before["wed"], hfo=before["hfo"],
                files={k: before.get(k) for k in BUILD_IDS}, rx_cnt=snapshot.get(RX_RING_REGS[0]),
                capacity={k: memory.get(k) for k in CAPACITY})


def windows(runs, controls, factorial=False):
    require(runs and len(runs) % 4 == 0, "expected complete four-window blocks")
    require(all(r["plan"] == runs[0]["plan"] and r["traffic"]["version"] == runs[0]["traffic"]["version"]
                for r in runs), "mixed test plans or iperf3 versions")
    identities, builds, boots, ends, results = {}, {}, {}, {}, []
    for index, run in enumerate(runs):
        before = run["before"]
        arm = "ABBA"[index % 4]
        if factorial:
            arm = cell(before["wed"], before["hfo"])
        require(controls or before["wed"] == "Y" and before["hfo"] == "1", "HFO+WED required for driver comparison")
        image = identity(run)
        require(identities.setdefault(arm, image) == image, "mixed images or switches within arm")
        boot = before["boot"]
        require(builds.setdefault(run["image"], run["identity"]) == run["identity"], "different manifests for one image")
        installed = run["image"]
        require(boots.setdefault(boot, installed) == installed, "different images within one boot")
        require(run["idle"][0]["uptime"] > ends.get(boot, -1), "overlapping or reordered runs")
        ends[boot] = run["cool"][-1]["uptime"]
        results.append(summarize(run))
    return identities, results


def factors(runs):
    """Within-image WED/HFO contrasts. Each block has one window per cell."""
    cells, results = windows(runs, controls=True, factorial=True)
    require(set(cells) == {"00", "01", "10", "11"}, "missing WED/HFO cell")
    for key in ("sha256", "ops", "kernel", "files"):
        require(all(cell[key] == cells["00"][key] for cell in cells.values()), "mixed builds in switch experiment")
    for key in ("rx_cnt", "capacity"):
        require(cells["10"][key] == cells["11"][key], "WED capacity changed with HFO")
    blocks = []
    for i in range(0, len(results), 4):
        block = {cell(r["wed"], r["hfo"]): r["metrics"] for r in results[i:i + 4]}
        require(len(block) == 4, "duplicate WED/HFO cell in block")
        require(len({m["total_kib"] for m in block.values()}) == 1, "MemTotal changed within block")
        blocks.append(block)
    metrics = {}
    for key in ("idle_used_kib", "load_used_kib", "load_peak_kib", "recovered_used_kib"):
        series = {name: [] for name in ("wed_only", "hfo_only", "interaction", "combined")}
        for block in blocks:
            base, wed, hfo, both = (block[cell][key] for cell in ("00", "10", "01", "11"))
            series["wed_only"].append(wed - base)
            series["hfo_only"].append(hfo - base)
            series["interaction"].append(both - wed - hfo + base)
            series["combined"].append(both - base)
        metrics[key] = {name: dict(deltas=values, median_delta=median(values)) for name, values in series.items()}
    return dict(plan=runs[0]["plan"], cells=cells, metrics=metrics, issues=[r["issues"] for r in results])


def compare(runs, controls=False):
    """ABBA, preserving both orientations and reporting within-arm spread."""
    identities, results = windows(runs, controls)
    metrics = [r["metrics"] for r in results]
    output = {}
    for key in sorted(set.intersection(*(set(m) for m in metrics))):
        a, b = [], []
        for index in range(0, len(metrics), 4):
            x, y, z, w = (m[key] for m in metrics[index:index + 4])
            a.extend([x, w])
            b.extend([y, z])
        deltas = [y - x for x, y in zip(a, b)]
        spread = max(abs(t[i] - t[i + 1]) for t in (a, b) for i in range(0, len(t), 2))
        output[key] = dict(a=median(a), b=median(b), b_minus_a=deltas,
                           median_delta=median(deltas), max_repeat_gap=spread,
                           unresolved=min(deltas) <= spread and max(deltas) >= -spread)
    return dict(plan=runs[0]["plan"], arms=identities, metrics=output,
                issues=[r["issues"] for r in results])


def soak(runs):
    """Reduce ordered captures as they arrive. Never fit across boots or workloads."""
    issues, boots, history = [], [], set()
    previous = None
    for index, run in enumerate(runs, 1):
        summary = summarize(run)
        metrics = summary["metrics"]
        before = run["before"]
        boot = before["boot"]
        require(boot == run["after"]["boot"], "capture crosses a reboot")
        start, end = run["idle"][0]["uptime"], run["cool"][-1]["uptime"]
        require(isfinite(start) and isfinite(end) and end > start, "invalid capture interval")
        profile = identity(run)
        if not previous or boot != previous["boot"]:
            require(boot not in history, "out-of-order boot sequence")
            if previous:
                issues.append(f"window {index}: boot changed")
            history.add(boot)
            group = dict(first_window=index, image=profile, total_kib=metrics["total_kib"],
                         first_s=start, last_s=start, sampled_s=0, load_s=0, max_gap_s=0,
                         received_bytes=0, probe_errors=0, max_connect_ms=0, workloads=[])
            boots.append(group)
        else:
            require(group["image"] == profile and group["total_kib"] == metrics["total_kib"],
                    "image, switches or capacity changed during soak")
            require(start > group["last_s"], "overlapping or reordered runs")
            group["max_gap_s"] = max(group["max_gap_s"], start - group["last_s"])
            for key in ("first", "alerts", "taint"):
                if previous[key] != before[key]:
                    issues.append(f"window {index}: {key} changed between captures")
        previous = run["after"]
        issues.extend(f"window {index}: {msg}" for msg in summary["issues"])
        group["last_s"] = end
        group["sampled_s"] += end - start
        group["load_s"] += run["load"][-1]["uptime"] - run["load"][0]["uptime"]
        group["received_bytes"] += sum(row["bytes"] for row in run["traffic"]["stats"].values())
        group["probe_errors"] += metrics["connect_errors"]
        group["max_connect_ms"] = max(group["max_connect_ms"], metrics["connect_p100_ms"])
        plan = dict(run["plan"], iperf=run["traffic"]["version"])
        series = next((s for s in group["workloads"] if s["plan"] == plan), None)
        if series is None:
            series = dict(plan=plan, points=[])
            group["workloads"].append(series)
        series["points"].append((index, end, metrics["recovered_used_kib"]))

    require(boots, "empty soak")
    for group in boots:
        group["span_s"] = group["last_s"] - group["first_s"]
        for series in group["workloads"]:
            points = series["points"]
            # Keep failed windows visible. A trend in an invalid series cannot qualify a build.
            series["recovered_kib_per_hour"] = None
            if len(points) >= 2:
                _, times, used = zip(*points)
                series["recovered_kib_per_hour"] = 3600 * linear_regression(times, used).slope
    return dict(boots=boots, issues=issues)
