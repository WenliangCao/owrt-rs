"""Synthetic NETSYS v2 fixtures and a local iperf3 smoke test. Never run SSH."""

import asyncio
from hashlib import sha256
from ipaddress import ip_address
import json
from pathlib import Path
import shlex
import shutil
import socket
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import bench
import snapshot
from evidence import BUILD_IDS, RX_RING_REGS, compare, factors, ppe_row, sample, soak, summarize


CLIENT = "192.0.2.77:45678"
NAT = "203.0.113.15:49221"
SERVER = "198.51.100.2:5201"
UP = f"000ab IPv4 orig={CLIENT}->{SERVER} new={NAT}->{SERVER} ib1=20400005 ib2=00f08203"
DOWN = f"000ff IPv4 orig={SERVER}->{NAT} new={SERVER}->{CLIENT} ib1=20400006 ib2=00fa910c"


STOCK = "mtk_soc_wed_ops"
COMPACT = "mtk_soc_wed_ops_wed_rs_v2_512_4096_1"


def identity(ops="mtk_soc_wed_ops_wed_rs_v2_1536_12288_0"):
    return dict(image="f" * 64, ops=ops, diagnostic=False, kernel="6.12.112",
                files={name: sha256((name + "\n").encode()).hexdigest() for name in BUILD_IDS})


def synthetic(kib=100000, boot="a"):
    def row(t):
        ticks = [t * 10, t * 2, t * 3, t * 76, t, t * 3, t * 5, 0]
        return dict(cpu=[2 * v for v in ticks], cpu0=ticks, cpu1=ticks, MemTotal=250000,
                    MemAvailable=250000 - kib, uptime=t + 100, ppe=[], memory={})

    load = [row(t + 2) for t in range(9)]
    ids = {}

    def name(value):
        return ids.setdefault(value, len(ids))

    for t in (2, 4, 6):
        load[t].update(sample(f"""{UP} packets={t} bytes={t * 100}
{DOWN} packets={t} bytes={t * 1024}
WED_WDMA_RX_MIB(0) {t:08x}
WED_WDMA_RX_MIB(1) 00000000
WED_RTQM_Q2B_MIB {10*t:08x}
WED_RX_BM_ERR_STS 00000000
memory running 1
memory rx_bm_head 4095
memory tx_tokens 4096
memory rx_bm_slots 65536
memory rx_init_tail 12288
memory rx0_slots 1536
memory rx1_slots 1536
WPDMA_RX0_CNT 00000600
WPDMA_RX1_CNT 00000600
WED_WPDMA_RING_RX_DATA(0)_CNT 00000600
WED_WPDMA_RING_RX_DATA(1)_CNT 00000600
WED_RING_RX_DATA(0)_CNT 00000600
WED_RING_RX_DATA(1)_CNT 00000600
""", name))
    meta = dict(boot=boot * 64, kernel="6.12.112", alerts="0", first="[0.000000]", wed="Y", hfo="1", taint="0")
    build = identity()
    meta.update(build["files"])
    return dict(before=meta, after=dict(meta), image=build["image"], identity=build,
                plan=dict(protocol="tcp", mode="up", streams=1, idle=2, seconds=8, cool=2),
                load=load, idle=[row(t) for t in range(3)], cool=[row(11), row(12)],
                connect_ms=list(range(1, 61)), max_probe_lag_ms=0,
                traffic=dict(version="iperf 3.20", sockets=[dict(flow=[0, 1], mode="up")],
                             stats=dict(up=dict(seconds=8, bytes=2**30, retransmits=0))))


class Replay(unittest.TestCase):
    def test_capture_rejects_foreign_build_before_traffic(self):
        args = SimpleNamespace(peer=ip_address("192.0.2.2"), bed="fixture", protocol="tcp", mode="both",
                               streams=1, seconds=8, idle=1, cool=1, mbps=0, datagram=1200, port=5201,
                               probe_port=5202, image="f" * 64, identity=identity())

        async def request(action):
            self.assertEqual(action, "metadata")
            return "boot " + "a" * 64 + "\nkernel 6.12.112\nnotes " + "b" * 64

        with self.assertRaisesRegex(ValueError, "mismatched notes"):
            asyncio.run(bench.capture(args, request))

    def test_replay_requires_matching_build_at_both_ends(self):
        for stage in ("before", "after"):
            for field in BUILD_IDS:
                run = synthetic()
                del run[stage][field]
                with self.assertRaisesRegex(ValueError, "missing or mismatched"):
                    summarize(run)
                run[stage][field] = "a" * 64
                with self.assertRaisesRegex(ValueError, "missing or mismatched"):
                    summarize(run)
        with self.assertRaisesRegex(ValueError, "duplicate metadata"):
            bench.metadata("notes A\nnotes B")
        run = synthetic()
        run["image"] = "b" * 64
        with self.assertRaisesRegex(ValueError, "wrong sysupgrade"):
            summarize(run)

    def test_meminfo_breakdown(self):
        run = synthetic()
        for index, row in enumerate(run["load"]):
            row.update(Slab=1000 + index, SUnreclaim=900)
        metrics = summarize(run)["metrics"]
        self.assertEqual(metrics["load_Slab_kib"], 1004)
        self.assertEqual(metrics["load_Slab_peak_kib"], 1008)
        self.assertEqual(metrics["load_SUnreclaim_kib"], 900)
        self.assertEqual(metrics["load_used_kib"], 100000)
        run["load"][4].pop("Slab")
        with self.assertRaisesRegex(ValueError, "invalid Slab window"):
            summarize(run)

    def test_image_cannot_change_across_windows_in_one_boot(self):
        runs = [synthetic() for _ in range(4)]
        for index, run in enumerate(runs):
            for row in run["idle"] + run["load"] + run["cool"]:
                row["uptime"] += index * 20
        self.assertFalse(any(compare(runs)["issues"]))
        for run in runs[1:3]:
            run["identity"]["image"] = run["image"] = "d" * 64
        with self.assertRaisesRegex(ValueError, "different images within one boot"):
            compare(runs)

    def test_ipv4_nat_and_cpu(self):
        result = summarize(synthetic())
        self.assertFalse(result["issues"])
        metrics = result["metrics"]
        self.assertEqual(metrics["ppe_growing_streams"], 1)
        self.assertEqual(metrics["wed_up_mib_delta"], 40)
        self.assertEqual(metrics["connect_p95_ms"], 57)
        self.assertEqual(metrics["connect_p99_ms"], 60)
        self.assertEqual(metrics["load_cpu_pct"], 23)
        self.assertEqual(metrics["cpu_s_per_gib"], 3.68)
        self.assertEqual(metrics["up_mbps"], 1073.741824)

    def test_ipv6(self):
        peer = "2001:0db8:0001:0000:0000:0000:0000:0001:5201"
        client = "2001:0db8:0002:0000:0000:0000:0000:0001:57678"
        row = ppe_row(f"00abc IPv6 orig={peer}->{client} ib1=62d00006 ib2=00fa910c packets=9 bytes=8100", lambda x: x)
        self.assertEqual(row["orig"][0], (ip_address("2001:db8:1::1"), 5201))
        self.assertEqual(row["new"], row["orig"])
        self.assertTrue(row["udp"])

    def test_reject_false_bidirectional_pairs(self):
        for change in (
            lambda rows: rows.pop(),
            lambda rows: rows.append(dict(rows[0])),
            lambda rows: rows.__setitem__(1, dict(rows[0], slot=543)),
            lambda rows: rows[0].update(slot=543),
            lambda rows: rows[0].update(udp=True),
            lambda rows: rows[1].update(ib2=0x1000),  # WDMA0 without WINFO
            lambda rows: rows[1].update(orig=[1, 44]),  # wrong NAT address or port
            lambda rows: rows[1].update(new=[1, 99]),  # other station
            lambda rows: rows[1].update(bytes=2),
            lambda rows: rows[1].update(packets=6),
        ):
            with self.subTest(change=change):
                run = synthetic()
                change(run["load"][4]["ppe"])
                result = summarize(run)
                self.assertTrue(result["issues"])
                self.assertEqual(result["metrics"]["ppe_growing_streams"], 0)

    def test_tcp_ack_growth_is_required_but_excluded_from_data_rate(self):
        run = synthetic()
        run["plan"]["mode"] = "both"
        run["traffic"]["sockets"].append(dict(flow=[3, 1], mode="down"))
        run["traffic"]["stats"]["down"] = dict(seconds=8, bytes=2**30, retransmits=0)
        for t in (2, 4, 6):
            rows = run["load"][t]["ppe"]
            rows.extend([dict(rows[0], slot=3, orig=[3, 1], new=[4, 1], bytes=t * 500),
                         dict(rows[1], slot=4, orig=[1, 4], new=[1, 3], bytes=t * 2000)])
        result = summarize(run)
        self.assertFalse(result["issues"])
        self.assertEqual(result["metrics"]["ppe_up_mbps"], 100 * 8 / 1e6)
        self.assertEqual(result["metrics"]["ppe_down_mbps"], 2000 * 8 / 1e6)
        run["load"][4]["ppe"][2]["bytes"] = 1000
        self.assertEqual(summarize(run)["metrics"]["ppe_growing_streams"], 1)
        run["traffic"]["sockets"][0]["mode"] = "both"
        with self.assertRaisesRegex(ValueError, "sender direction"):
            summarize(run)

    def test_udp_down_only(self):
        run = synthetic()
        run["plan"].update(protocol="udp", mode="down")
        for t in (2, 4, 6):
            run["load"][t]["ppe"].pop(0)
            run["load"][t]["ppe"][0]["udp"] = True
            run["load"][t]["WED_RTQM_Q2B_MIB"] = 0
        run["traffic"]["sockets"][0]["mode"] = "down"
        run["traffic"]["stats"] = dict(down=dict(seconds=8, bytes=12000, packets=100, lost_packets=3, jitter_ms=8))
        result = summarize(run)
        self.assertFalse(result["issues"])
        self.assertEqual(result["metrics"]["down_loss_pct"], 3)

    def test_transient_stall_and_reset(self):
        for key in ("WED_WDMA_RX_MIB(0)", "WED_RTQM_Q2B_MIB", "WED_RX_BM_ERR_STS"):
            run = synthetic()
            run["load"][4][key] = 1
            self.assertTrue(summarize(run)["issues"])
        for key in ("alerts", "first", "taint", "boot", "wed", "hfo"):
            run = synthetic()
            run["after"][key] = "changed"
            self.assertTrue(summarize(run)["issues"])
        run = synthetic()
        run["connect_ms"][1] = None
        self.assertTrue(summarize(run)["issues"])

    def test_bad_windows(self):
        run = synthetic()
        run["load"].pop()
        with self.assertRaises(ValueError):
            summarize(run)
        run = synthetic()
        run["traffic"]["sockets"] = []
        with self.assertRaises(ValueError):
            summarize(run)
        run = synthetic()
        run["load"][4].pop("WED_WDMA_RX_MIB(1)")
        with self.assertRaises(KeyError):
            summarize(run)

    def test_reject_mismatched_or_missing_rx_ring_capacity(self):
        run = synthetic()
        self.assertFalse(summarize(run)["issues"])
        run["load"][4]["WED_RING_RX_DATA(1)_CNT"] = 512
        self.assertIn("RX ring capacity differs across WLAN, WED mirror or data ring",
                      summarize(run)["issues"])
        run = synthetic()
        for index in (2, 4, 6):
            run["load"][index].update(dict.fromkeys(RX_RING_REGS, 0))
        self.assertIn("AX3000T allocation and programmed capacity mismatch", summarize(run)["issues"])
        for index in (2, 4, 6):
            run["load"][index].update(dict.fromkeys(RX_RING_REGS, 512))
        self.assertTrue(summarize(run)["issues"])
        for index in (2, 4, 6):
            run["load"][index]["memory"].update(rx0_slots=512, rx1_slots=512, rx_init_tail=4096)
        self.assertTrue(summarize(run)["issues"])
        run["identity"] = identity(COMPACT)
        self.assertFalse(summarize(run)["issues"])
        for index in (2, 4, 6):
            run["load"][index]["memory"].clear()
        self.assertTrue(summarize(run)["issues"])
        for index in (2, 4, 6):
            run["load"][index].update(dict.fromkeys(RX_RING_REGS, 1536))
        self.assertTrue(summarize(run)["issues"])
        run["identity"] = identity(STOCK)
        self.assertFalse(summarize(run)["issues"])
        run = synthetic()
        run["load"][4].pop("WPDMA_RX1_CNT")
        with self.assertRaises(KeyError):
            summarize(run)

    def test_reject_foreign_layout_and_missing_rust_capacity(self):
        run = synthetic()
        run["identity"] = identity("mtk_soc_wed_ops_wed_rs_v2_1536_8192_0")
        self.assertTrue(summarize(run)["issues"])
        run["identity"] = identity()
        for t in (2, 4, 6):
            run["load"][t]["memory"].clear()
        self.assertTrue(summarize(run)["issues"])
        run["identity"] = identity("unknown")
        with self.assertRaisesRegex(ValueError, "unknown WED ABI"):
            summarize(run)
        runs = [synthetic(boot=boot) for boot in "abcd"]
        for r in runs[1:3]:
            r["identity"] = identity("mtk_soc_wed_ops_wed_rs_v2_1536_12288_1")
        with self.assertRaisesRegex(ValueError, "different manifests"):
            compare(runs)

    def test_diagnostic_pair(self):
        normal = identity()
        files = {**normal["files"], "mt76.ko": "a" * 64}
        diag = dict(normal, image="b" * 64, diagnostic=True, files=files)
        bench.verify_pair(normal, diag)
        for bad in (dict(diag, ops=COMPACT), dict(diag, kernel="other"),
                    dict(diag, image=normal["image"]), dict(diag, diagnostic=1),
                    dict(diag, files=normal["files"]), dict(diag, files=dict(files, notes="c" * 64)),
                    dict(diag, files={k: v for k, v in files.items() if k != "mt76.ko"})):
            with self.assertRaises(ValueError):
                bench.verify_pair(normal, bad)

    def test_reject_diagnostic_or_ambiguous_traffic(self):
        run = synthetic()
        for flag in (None, True, 0, "false"):
            run["identity"]["diagnostic"] = flag
            with self.assertRaisesRegex(ValueError, "diagnostic profile"):
                summarize(run)

    def test_setup_boundary(self):
        run = synthetic()
        for row in run["load"] + run["cool"]:
            row["uptime"] += 2.0
        report = summarize(run)
        self.assertEqual(report["metrics"]["setup_s"], 2.0)
        self.assertFalse(report["issues"])
        run["load"][-1]["uptime"] += 0.7
        self.assertIn("CPU sampling duration differs from workload", summarize(run)["issues"])

    def test_soak_tracks_gaps_and_separates_boots_and_workloads(self):
        runs = [synthetic(100000 + i * 10) for i in range(5)]
        for i, run in enumerate(runs):
            for row in run["idle"] + run["load"] + run["cool"]:
                row["uptime"] += i * 600
        for run in runs[1::2]:
            run["plan"]["mbps"] = 100
            run["cool"][-1]["MemAvailable"] -= 5000
        result = soak(iter(runs))
        self.assertFalse(result["issues"])
        group, = result["boots"]
        self.assertEqual(group["span_s"], 2412)
        self.assertEqual(group["sampled_s"], 60)
        self.assertEqual(group["load_s"], 40)
        self.assertEqual(group["max_gap_s"], 588)
        self.assertEqual(group["received_bytes"], 5 * 2**30)
        self.assertEqual(len(group["workloads"]), 2)
        for series in group["workloads"]:
            self.assertAlmostEqual(series["recovered_kib_per_hour"], 60)
        runs[2]["connect_ms"][0] = None
        for meta in ("before", "after"):
            runs[3][meta]["alerts"] = "1"
        result = soak(runs + [synthetic(boot="b")])
        self.assertEqual(result["boots"][0]["probe_errors"], 1)
        self.assertIn("window 4: alerts changed between captures", result["issues"])
        self.assertIn("window 6: boot changed", result["issues"])
        self.assertIsNone(result["boots"][1]["workloads"][0]["recovered_kib_per_hour"])
        with self.assertRaisesRegex(ValueError, "order"):
            soak([runs[1], runs[0]])
        with self.assertRaisesRegex(ValueError, "boot sequence"):
            soak([runs[0], synthetic(boot="b"), runs[1]])
        runs[-1]["image"] = "5" * 64
        with self.assertRaisesRegex(ValueError, "image"):
            soak(runs)

    def test_abba(self):
        runs = [synthetic(kib, boot) for kib, boot in zip([100000, 96000, 97000, 100001], "abcd")]
        metrics = compare(runs)["metrics"]
        self.assertEqual(metrics["load_used_kib"]["b_minus_a"], [-4000, -3001])
        self.assertEqual(metrics["load_used_kib"]["max_repeat_gap"], 1000)
        self.assertFalse(metrics["load_used_kib"]["unresolved"])
        self.assertTrue(metrics["up_mbps"]["unresolved"])
        with self.assertRaises(ValueError):
            compare([runs[0]] * 4)
        runs[0]["plan"]["mode"] = "both"
        with self.assertRaises(ValueError):
            compare(runs)

    def test_switch_contrasts(self):
        runs = []
        for i, kib in enumerate((100000, 101000, 130000, 130800, 130900, 130000, 101000, 100000)):
            run = synthetic(kib, "abcdefgh"[i])
            wed, hfo = (("N", "0"), ("N", "1"), ("Y", "0"), ("Y", "1"))[min(i, 7 - i)]
            for meta in (run["before"], run["after"]):
                meta.update(wed=wed, hfo=hfo)
            for t in (2, 4, 6):
                row = run["load"][t]
                if wed == "N":
                    row["memory"].clear()
                    for key in list(row):
                        if key.startswith(("WED_", "WPDMA_")):
                            del row[key]
                if wed == "N" or hfo == "0":
                    row["ppe"].clear()
            runs.append(run)
        result = factors(runs)
        self.assertFalse(any(result["issues"]))
        for values in result["metrics"].values():
            self.assertEqual(values["wed_only"]["median_delta"], 30000)
            self.assertEqual(values["hfo_only"]["median_delta"], 1000)
            self.assertEqual(values["interaction"]["deltas"], [-200, -100])
            self.assertEqual(values["combined"]["median_delta"], 30850)
        runs[0], runs[4] = runs[4], runs[0]
        with self.assertRaisesRegex(ValueError, "duplicate WED/HFO"):
            factors(runs)
        runs[0], runs[4] = runs[4], runs[0]
        runs[0]["identity"]["image"] = runs[0]["image"] = "3" * 64
        with self.assertRaisesRegex(ValueError, "mixed builds"):
            factors(runs[:4])
        runs[0]["identity"]["image"] = runs[0]["image"] = runs[1]["image"]
        for t in (2, 4, 6):
            runs[2]["load"][t]["memory"]["rx_init_tail"] = 8192
        with self.assertRaisesRegex(ValueError, "capacity changed"):
            factors(runs[:4])

    def test_accidental_fallback(self):
        runs = [synthetic(boot=boot) for boot in "abcd"]
        for run in runs[1:3]:
            run["before"]["hfo"] = run["after"]["hfo"] = "0"
            for t in (2, 4, 6):
                run["load"][t]["ppe"].clear()
        with self.assertRaises(ValueError):
            compare(runs)
        self.assertFalse(any(compare(runs, controls=True)["issues"]))
        runs[1]["load"][4]["ppe"].append(runs[0]["load"][4]["ppe"][0])
        self.assertTrue(any(compare(runs, controls=True)["issues"]))


def fixture(root, script, active):
    for file, data in {
        "sys/kernel/notes": "notes",
        "dt/model": "model",
        "dt/chosen/bootargs-append": "bootargs-append",
        "dt/soc/fixture/mdio-bus/switch@1f/status": "status",
        **{f"lib/firmware/mediatek/{name}": name for name in BUILD_IDS if name.endswith(".bin")},
        **{f"lib/modules/6.12.112/{name}": name for name in BUILD_IDS if name.endswith(".ko")},
        "sys/module/mt7915e/parameters/wed_enable": "Y" if active else "N",
        "sys/kernel/debug/wed0/txinfo": "WED_WDMA_RX_MIB(0)     000000a1\nWED_RING_TX(0) BASE 45abcdef" if active else "",
        "sys/kernel/debug/wed0/rxinfo": ("WED_RTQM_Q2B_MIB       00aabbcc\n"
                                       "WED_RING_RX_DATA(0) CNT 00000600\n"
                                       "WED_RING_RX_DATA(1) CNT 00000600\n"
                                       "WED_WPDMA_RING_RX_DATA(0) CNT 00000600\n"
                                       "WED_WPDMA_RING_RX_DATA(1) CNT 00000600\n"
                                       "WPDMA_RX0 CNT              00000600\n"
                                       "WPDMA_RX1 DIDX          000000ef") if active else "",
        "sys/kernel/debug/wed0/memory": "running 1\nrx_init_tail 4096" if active else "",
        "sys/kernel/debug/ppe0/bind": "\n".join(
            line.replace(" IPv4 ", " BND IPv4 5T ").replace(" ib1=", " eth=PRIVATE etype=0800 vlan=0,0 ib1=")
            + " packets=17 bytes=1492" for line in (UP, DOWN, UP.replace(SERVER, "192.0.2.1:5201"))
        ) if active else "",
    }.items():
        path = root / file
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(data + "\n")
    script = script.replace("/sys/kernel/debug/", f"{root}/sys/kernel/debug/").replace("/sys/module/", f"{root}/sys/module/")
    script = script.replace("/sys/kernel/notes", f"{root}/sys/kernel/notes").replace("/lib/modules/", f"{root}/lib/modules/")
    script = script.replace("/sys/firmware/devicetree/base", f"{root}/dt").replace("/lib/firmware/", f"{root}/lib/firmware/")
    flags = "flags offload;" if active else ""
    return ("uname() { echo 6.12.112; }\n"
            "awk() { busybox awk \"$@\"; }\n"
            f"nft() {{ printf 'flowtable ft {{\\n{flags}\\n}}\\n'; }}\n"
            "dmesg() { echo '[    0.000000] boot'; }\n" + script)


@unittest.skipUnless(shutil.which("busybox"), "requires BusyBox")
class Observer(unittest.TestCase):
    def test_quiescent_snapshot(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            script = fixture(root, Path(__file__).with_name("read.sh").read_text(), True)
            debug = root / "sys/kernel/debug"
            capacity = "running 1\nrx_init_tail 4096\nrx0_slots 512\nrx1_slots 512\ntx_tokens 4096\nrx_bm_slots 65536\n"
            (debug / "wed0/memory").write_text(capacity)
            data = ("rx_token_limit 5120\nrx_token_rxwi_count 0\nrx_token_rxwi_bytes 0\n"
                    "rx_token_direct_count 5118\nrx_token_pages 2560\nrxwi_cache_count 0\nrxwi_cache_bytes 0\n")
            for index, pages in enumerate((2304, 256)):
                for key, value in dict(ring_slots=512, queued=511, desc_bytes=8192, entry_requested_bytes=0,
                                       page_pool_size=256, page_pool_hold=pages - 1, page_pool_release=2**32 - 1,
                                       page_pool_inflight=pages, page_pool_dma_pages=pages,
                                       page_pool_alloc_cache=0, page_pool_recycled=0).items():
                    data += f"rx{index}_{key} {value}\n"
            for phy in ("phy0", "phy1"):
                path = debug / "ieee80211" / phy / "mt76/rx-memory"
                path.parent.mkdir(parents=True)
                path.write_text(data)
            text = subprocess.check_output(["busybox", "ash", "-c", script, "sh", ""],
                                           input="metadata\nsnapshot\nmetadata\n", text=True)
            def analyze(raw, ops=COMPACT):
                return snapshot.analyze(raw, dict(identity(ops), diagnostic=True), "f" * 64)

            with self.assertRaisesRegex(ValueError, "slot layout"):
                analyze(text, COMPACT[:-1] + "0")
            with self.assertRaisesRegex(ValueError, "diagnostic profile"):
                snapshot.analyze(text, identity(COMPACT), "f" * 64)
            report = analyze(text)
            self.assertEqual(report["live_tokens"], 5118)
            self.assertEqual(report["mapped_data_kib"], 10240)
            self.assertEqual(report["descriptor_bytes"], 16384)
            self.assertEqual(report["paired_token_pages"], 2558)
            self.assertEqual(report["single_token_pages"], 2)
            self.assertEqual(report["unattributed_pages"], 0)
            spread = (text.replace("rx1_page_pool_dma_pages 256", "rx1_page_pool_dma_pages 1312")
                      .replace("rx1_page_pool_inflight 256", "rx1_page_pool_inflight 1312")
                      .replace("rx1_page_pool_hold 255", "rx1_page_pool_hold 1311")
                      .replace("rx1_page_pool_recycled 0", "rx1_page_pool_recycled 15")
                      .replace("rx1_page_pool_alloc_cache 0", "rx1_page_pool_alloc_cache 16")
                      .replace("rx_token_pages 2560", "rx_token_pages 3584"))
            report = analyze(spread)
            self.assertEqual(report["single_token_pages"], 2050)
            self.assertEqual(report["paired_token_pages"], 1534)
            self.assertEqual(report["cached_pages"], 31)
            self.assertEqual(report["unattributed_pages"], 1)
            for bad in (text.replace("rx_token_pages 2560", "rx_token_pages 2558"),
                        text.replace("rx0_page_pool_recycled 0", "rx0_page_pool_recycled 1"),
                        spread.replace("rx1_page_pool_size 256", "rx1_page_pool_size 14")):
                with self.assertRaises(ValueError):
                    analyze(bad)
            for field in ("rx0_page_pool_dma_pages 2304", "rx_token_limit 5120", "rx1_ring_slots 512",
                          "memory tx_tokens 4096", "rx0_desc_bytes 8192"):
                with self.assertRaises(ValueError):
                    analyze(text.replace(field, field + "0"))

            for bad in (text.replace("wed Y", "wed N"), text.replace("direct_count 5118", "direct_count 0"),
                        text.replace("memory ", ""), text.replace("hfo 1", "hfo 0", 1)):
                with self.assertRaises(ValueError):
                    analyze(bad)
            stock = text.replace("".join(f"memory {line}\n" for line in capacity.splitlines()), "")
            stock = (stock.replace("slots 512", "slots 1536").replace("limit 5120", "limit 15360")
                     .replace("desc_bytes 8192", "desc_bytes 24576").replace("entry_requested_bytes 0", "entry_requested_bytes 61440")
                     .replace("direct_count 5118", "direct_count 0").replace("rxwi_count 0", "rxwi_count 5000")
                     .replace("rxwi_bytes 0", "rxwi_bytes 320000"))
            self.assertEqual(analyze(stock, STOCK)["rxwi_allocated_bytes"], 320000)
            control = (stock.replace("wed Y", "wed N").replace("rxwi_count 5000", "rxwi_count 0")
                       .replace("rxwi_bytes 320000", "rxwi_bytes 0").replace("limit 15360", "limit 0")
                       .replace("rx_token_pages 2560", "rx_token_pages 0"))
            self.assertEqual(analyze(control, STOCK)["live_tokens"], 0)

    def test_busybox(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = fixture(Path(tmp), Path(__file__).with_name("read.sh").read_text(), True)
            result = subprocess.run(["busybox", "ash", "-c", script, "sh", SERVER], input="metadata\nflows\n",
                                    text=True, capture_output=True, check=True)
            meta, flows, _ = result.stdout.split("END\n")
            self.assertEqual(bench.metadata(meta)["hfo"], "1")
            values = sample(flows, lambda v: v)
            self.assertEqual(len(values["ppe"]), 2)
            self.assertEqual(values["memory"]["rx_init_tail"], 4096)
            self.assertEqual(values["WED_WDMA_RX_MIB(0)"], 161)
            self.assertEqual(values["WED_RING_RX_DATA(0)_CNT"], 1536)
            self.assertEqual(values["WED_WPDMA_RING_RX_DATA(1)_CNT"], 1536)
            self.assertEqual(values["WPDMA_RX0_CNT"], 1536)
            self.assertEqual(values["WPDMA_RX1_DIDX"], 239)
            self.assertNotIn("PRIVATE", result.stdout)
            self.assertNotIn("45abcdef", result.stdout)
            self.assertNotIn("192.0.2.1:", result.stdout)

    @unittest.skipUnless(shutil.which("iperf3"), "requires iperf3 3.20")
    def test_local_transport(self):
        for peer, family in (("127.0.0.1", socket.AF_INET), ("::1", socket.AF_INET6)):
            with self.subTest(peer=peer):
                asyncio.run(self.exercise(peer, family))

    async def exercise(self, peer, family):
        # No SSH subprocess, no target device. Keep loopback-only endpoints.
        listener = await asyncio.start_server(lambda _, writer: writer.close(), peer, 0)
        async with listener:
            for protocol in ("tcp", "udp"):
                for mode in ("up", "down", "both"):
                    with self.subTest(protocol=protocol, mode=mode), tempfile.TemporaryDirectory() as tmp:
                        with socket.socket(family) as s:
                            s.bind((peer, 0))
                            port = s.getsockname()[1]
                        server = await asyncio.create_subprocess_exec("iperf3", "-s", "-1", "-B", peer, "-p", str(port),
                                                                      stdout=subprocess.DEVNULL)
                        args = SimpleNamespace(router="fixture", peer=ip_address(peer), port=port,
                                               probe_port=listener.sockets[0].getsockname()[1], image="f" * 64, identity=identity(),
                                               bed="loopback", protocol=protocol, mode=mode, streams=2,
                                               seconds=8, idle=1, cool=1, mbps=2, datagram=1200)
                        spawn = asyncio.create_subprocess_exec

                        async def local(*cmd, **opts):
                            if cmd[0] == "ssh":
                                sh, flag, script, arg0, target = shlex.split(cmd[-1])
                                return await spawn("busybox", "ash", flag, fixture(Path(tmp), script, False),
                                                   arg0, target, **opts)
                            self.assertEqual(cmd[0], "iperf3")
                            return await spawn(*cmd, **opts)

                        try:
                            with patch.object(asyncio, "create_subprocess_exec", local):
                                run = await bench.record(args)
                            self.assertNotIn(peer, json.dumps(run))
                            self.assertEqual(run["plan"]["ip"], 4 if family == socket.AF_INET else 6)
                            self.assertFalse(summarize(run)["issues"])
                            self.assertEqual(await asyncio.wait_for(server.wait(), 3), 0)
                        finally:
                            if server.returncode is None:
                                server.kill()
                                await server.wait()


if __name__ == "__main__":
    unittest.main()
