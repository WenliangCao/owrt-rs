"""Private, synthetic endpoints only. No inspection of the running host."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

LAB = Path(__file__).resolve().parent / "ax3000t-field"
CAPTURE = ["sh", str(LAB / "capture.sh")]


class FieldTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def cli(self, *args, fail=False):
        result = subprocess.run([sys.executable, "-I", "-B", LAB / "analyze.py", *map(str, args)],
                                capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 2 if fail else 0, result.stderr)
        if not fail:
            return json.loads(result.stdout)
        self.assertFalse(result.stdout)

    def endpoint(self, i):
        tree = self.root / str(i)

        def put(name, data):
            file = tree / "proc" / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(data)

        put("uptime", f"{100+10*i} 200\n")
        put("sys/kernel/random/boot_id", "private-boot-id\n")
        put("stat", f"cpu {10+70*i} 0 0 95 0 0 {10+30*i} 0 {50*i} 0\n"
                    f"ctxt {200+i}\nsoftirq {100+i} 0 2\n")
        put("meminfo", "MemAvailable: 92100 kB\n")
        for pid, name, start, user in [(1, "procd", 1, 15*i),
                                       (2, "mt76-tx phy0", 10, 40*i),
                                       (3, "private ) task", 11, 0),
                                       (4, "logd", 14+i, 999*i), (5+i, "new", 17, 1000)]:
            stat = ["S"] + ["0"]*22
            for key, value in [(10, i), (14, user), (16, i*500), (22, start), (24, 12)]:
                stat[key-3] = str(value)
            put(f"{pid}/stat", f"{pid} ({name}) " + " ".join(stat) + "\n")
            put(f"{pid}/status", "VmHWM: 1024 kB\nRssAnon: 44 kB\n")
            if pid != 3:
                put(f"{pid}/smaps_rollup", "Pss: 54 kB\n")
        (tree / "fixture-only").touch()
        data = subprocess.check_output([*CAPTURE, "--fixture", tree], text=True,
                                       env={"DETAIL": "1"}, timeout=10)
        self.assertNotIn("private ) task", data)
        path = self.root / f"{i}.txt"
        path.write_text(data)
        return path

    def test_explicit_mode_and_fixture_required(self):
        for inputs in [[], ["--fixture", self.root], ["--approved-local"]]:
            p = subprocess.run([*CAPTURE, *inputs], env={}, capture_output=True, timeout=10)
            self.assertEqual((p.returncode, p.stdout), (2, b""))

    def test_cells_refuses_without_approval(self):
        out = self.root / "cells"
        p = subprocess.run(["sh", str(LAB / "cells.sh"), str(out), CAPTURE[1]], env={},
                           capture_output=True, timeout=10)
        self.assertEqual((p.returncode, p.stdout, out.exists()), (2, b"", False))

    def test_window(self):
        a, b = self.endpoint(0), self.endpoint(1)
        result = self.cli("window", a, b, 100)
        self.assertNotIn("private", json.dumps(result))
        self.assertEqual([result[k] for k in ("matched", "appeared", "gone")], [3, 2, 2])
        self.assertEqual((result["busy_ms_s"], result["residual_ms_s"]), (100, 45))
        self.assertEqual(result["stable_only"]["mt76-tx"]["cpu_ticks"], 40)
        self.assertEqual(result["endpoints"][0]["memory"]["mt76-tx"]["pss_kib"], 54)
        self.assertIsNone(result["endpoints"][0]["memory"]["other"]["pss_kib"])
        b.write_text(b.read_text().replace("cpu 80", "cpu 20"))
        self.assertEqual(self.cli("window", a, b, 100)["residual_ms_s"], -15)

    def test_background_services_are_not_hidden_in_other(self):
        tree = self.endpoint(0).with_suffix("")
        for pid, name in [(20, "netmon.sh"), (21, "crond"), (22, "kworker/u4:1-mt76"),
                          (23, "netmon.sh.bak")]:
            stat = (tree / "proc/1/stat").read_text()
            (tree / f"proc/{pid}").mkdir()
            (tree / f"proc/{pid}/stat").write_text(stat.replace("1 (procd)", f"{pid} ({name})"))
        data = subprocess.check_output([*CAPTURE, "--fixture", tree], text=True, env={}, timeout=10)
        names = {p[1]: p[3] for p in map(str.split, data.splitlines()) if p[0] == "p"}
        self.assertEqual([names[p] for p in ("20", "21", "22", "23")],
                         ["netmon", "crond", "kworker", "other"])
        path = self.root / "services.txt"
        path.write_text(data)
        # The analyzer must know every class the sampler can emit.
        later = self.root / "later.txt"
        later.write_text(data.replace("begin 100", "begin 110").replace("end 100", "end 110"))
        stable = self.cli("window", path, later, 100)["stable_only"]
        self.assertLessEqual({"netmon", "crond", "kworker"}, stable.keys())

    def test_invalid_window(self):
        a, b = self.endpoint(0), self.endpoint(1)
        self.cli("window", b, a, 100, fail=True)
        self.cli("window", a, b, 0, fail=True)
        original = b.read_text()
        for old, new in [("boot-id", "other"), ("cpu 80", "cpu 1"), ("end 110", ""),
                         ("p 1 1", "p 1 3"), ("ctxt 201", "ctxt 99"),
                         ("end 110", "ctxt 201\nend 110"), ("begin 110", "begin nan")]:
            self.assertIn(old, original)
            b.write_text(original.replace(old, new))
            self.cli("window", a, b, 100, fail=True)

    def test_blocks(self):
        csv = self.root / "blocks"
        data = "phase,block,order,v1,v2,v3,v4\n"
        for i in range(6):
            data += f"AA,{i},ABBA,10,10,10,10\n"
            data += f"AB,{i}," + ("BAAB,7,10,10,7\n" if i%2 else "ABBA,10,7,7,10\n")
        csv.write_text(data)
        result = self.cli("blocks", csv, 1, 0.1)
        self.assertEqual(result["interval95"], [3, 3])
        self.assertEqual(result["direction"], "lower cost")
        self.assertEqual(self.cli("blocks", csv, 3, 0.1)["direction"], "unresolved")
        self.cli("blocks", csv, 1, 0.5, fail=True)
        for malformed in [data + "AA,0,ABBA,1,1,1,1\n", data.rsplit("\n", 2)[0],
                          data.replace("ABBA", "AABB"), data.replace("10,", "NaN,")]:
            csv.write_text(malformed)
            self.cli("blocks", csv, 1, 0.1, fail=True)

    def test_exact_decimal_thresholds(self):
        csv = self.root / "decimal"

        def classify(a, b, noise="0.10", reference="0.10", effect="0.30", resolution="0.10"):
            data = "phase,block,order,v1,v2,v3,v4\n"
            for i in range(6):
                order = "ABBA" if i % 2 == 0 else "BAAB"
                for phase, left, right in [("AA", noise, reference), ("AB", a, b)]:
                    costs = ",".join(left if side == "A" else right for side in order)
                    data += f"{phase},{i},{order},{costs}\n"
            csv.write_text(data)
            return self.cli("blocks", csv, effect, resolution)["direction"]

        for a in ("0.399999999", "0.40"):
            self.assertEqual(classify(a, "0.1"), "unresolved")
            self.assertEqual(classify("0.1", a), "unresolved")
        self.assertEqual(classify("0.400000001", "0.1"), "lower cost")
        self.assertEqual(classify("0.1", "0.400000001"), "higher cost")
        self.assertEqual(classify("0.50", "0.1", "0.50"), "unresolved")
        self.assertEqual(classify("0.50", "0.1", "0.499999999"), "lower cost")
        self.cli("blocks", csv, "0.30", "0.100000001", fail=True)
        for a, b in [("0.40", "0.10"), ("0.10", "0.40")]:
            self.assertEqual(classify(a, b, "0.50", "0.20", "0.09", "0.03"), "unresolved")

    def test_decimal_power_boundaries(self):
        csv = self.root / "decimal"
        data = "elapsed_s,watts\n0,2\n0.1,2\n0.2,2\n0.3,2\n0.4,2\n"
        csv.write_text(data)
        result = self.cli("energy", csv, "0.4", "0.1")
        self.assertEqual((result["joules"], result["mean_w"]), (0.8, 2))
        self.cli("energy", csv, "0.4", "0.099999999", fail=True)
        for old, new in [("0.3", "0.300000001"), ("0.3", "0.2"), ("0.3", "0.19"),
                         ("0,2\n", ""), ("0.4,2\n", ""), ("0.3", "3e-1")]:
            csv.write_text(data.replace(old, new))
            self.cli("energy", csv, "0.4", "0.1", fail=True)

        samples = "elapsed_s,watts\n" + "".join(f"{i//10}.{i%10},2\n" for i in range(0, 221, 11))
        csv.write_text(samples)
        self.assertEqual(self.cli("energy", csv, "22", "1.1")["joules"], 44)
        csv.write_text(samples.replace("20.9,", "20.900000001,"))
        self.cli("energy", csv, "22", "1.1", fail=True)

    def test_deadlines_and_power(self):
        csv = self.root / "lab"
        csv.write_text("slot,rtt_ms\n0,1\n1,timeout\n2,10\n3,13\n")
        result = self.cli("probes", csv, 4, 20)
        self.assertEqual(result["timeouts"], 1)
        self.assertEqual(result["adjacent_abs_delta_ms"]["p95"], 3)
        self.cli("probes", csv, 5, 20, fail=True)
        self.cli("probes", csv, 4, 11, fail=True)
        csv.write_text("slot,rtt_ms\n0,timeout\n")
        self.assertIsNone(self.cli("probes", csv, 1, 20)["success_ms"])
        csv.write_text("elapsed_s,watts\n0,1\n1,3\n3,2\n")
        self.assertEqual(self.cli("energy", csv, 3, 2)["joules"], 7)
        self.cli("energy", csv, 3, 1, fail=True)
        self.cli("energy", csv, 4, 2, fail=True)


if __name__ == "__main__":
    unittest.main()
