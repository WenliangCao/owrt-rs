"""Small offline consistency checks for the published, synthetic measurements."""
import csv
from collections import Counter
import io
import itertools
from pathlib import Path
import sys
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parent))
import measure
import mutations
from replay import REPO

DATA = REPO/"docs/reviews/wan-dhcp-events"


def rows(name):
    with (DATA/name).open() as f:
        return list(csv.DictReader(f))


class Evidence(unittest.TestCase):
    def test_wire_and_projection(self):
        old = rows("../roadmap-execution/data/wan.csv")
        replay = rows("replay.csv")
        self.assertEqual(len(old),47)
        self.assertEqual(len(replay),110)
        self.assertEqual(len(set((r["family"],r["case"]) for r in replay)),110)
        self.assertEqual(Counter((r["family"],r["engine"]) for r in replay),
                         {("4","native"):28,("6","native"):68,("4","stock"):7,("6","stock"):7})
        for a,b in zip(old,replay):
            self.assertEqual([a[k] for k in ("family","case","event","messages","wire_bytes","wire_sha256")],
                             [b[k] for k in ("family","case","action","publishes","wire_bytes","wire_sha256")])
            self.assertEqual(b["engine"],"native")
        projections = rows("handler.csv")
        self.assertEqual([r.pop("target") for r in projections],["host","aarch64-unknown-linux-musl"])
        self.assertEqual(projections[0],projections[1])
        result = projections[0]
        requests = sum(int(r["publishes"]) for r in replay)
        self.assertEqual((requests,int(result["up_steps"]),int(result["dynamic"]),int(result["withdrawals"])),
                         (155,576,28,31))
        self.assertEqual(sum(int(r["publishes"]) for r in replay if r["engine"]=="native"),126)
        self.assertEqual(requests,int(result["up_steps"])//6+
                         int(result["dynamic"])+int(result["withdrawals"]))
        wire = rows("transport.csv")
        self.assertEqual([r.pop("target") for r in wire],["host","aarch64-unknown-linux-musl"])
        self.assertEqual(wire[0],wire[1])
        self.assertEqual((int(wire[0]["packets"]),int(wire[0]["trials"])),(requests,3*requests))

    def test_verification_controls(self):
        lost = rows("faults.csv")
        self.assertEqual([r.pop("target") for r in lost],["host"]*19+["arm"]*19)
        self.assertEqual(lost[:19],lost[19:])
        attempts = {r["case"]:(int(r["sent"]),int(r["exit"])) for r in lost}
        self.assertEqual(len(attempts),19)
        for k in ("connect","lookup"):
            self.assertEqual(attempts[k],(2,0))
        for k in ("error-status","lost-ack"):
            self.assertEqual(attempts[k],(3,0))
        self.assertEqual(attempts["no-stock-exec"],(0,1))
        changes = [list(r.values()) for r in rows("mutations.csv")]
        expected = [[name,test,"pass","assertion"] for name,*_,test in mutations.EDITS]
        self.assertEqual(changes,expected+[["consume","Plan::commit","compiled","E0382"]])
        guest = rows("guest.csv")
        self.assertEqual(len(guest),24)
        self.assertEqual(len({(r["case"],r["impl"]) for r in guest}),24)
        native = [r for r in guest if r["impl"]=="native"]
        self.assertEqual(len(native),8)
        for r in native:
            n = int(r["case"]=="v6-map-e")
            self.assertEqual((int(r["clone"]),int(r["execve"])),(n,n))
        size = {r["version"]:r for r in rows("size.csv")}
        self.assertEqual(set(size),{"main","minimal","plain","native"})
        self.assertEqual(size["minimal"]["elf_sha256"],size["main"]["elf_sha256"])
        self.assertEqual(int(size["native"]["recovery_B"]),10660)
        self.assertEqual(int(size["native"]["elf_B"])-int(size["main"]["elf_B"]),77824)
        self.assertEqual(int(size["native"]["rootfs_B"])-int(size["main"]["rootfs_B"]),31100)

    def test_balanced_raw_samples(self):
        arms = tuple(measure.VERSIONS)
        orders = list(itertools.permutations(arms))
        samples,counts = {},{}
        for r in rows("profiles.csv"):
            case,version = r["case"],r["impl"]
            block,leg,i = (int(r[k]) for k in ("block","leg","i"))
            order = orders[block]
            self.assertEqual((order+order[::-1])[leg],version)
            groups = samples.setdefault(case,{}).setdefault(version,[[[],[]] for _ in orders])
            data = groups[block][int(leg>=3)]
            self.assertEqual(len(data),i)
            data.append([int(r[k]) for k in ("cpu_us","wall_ns","maxrss_KiB","minflt","voluntary","preemptions")])
        self.assertEqual(len(samples),7)
        for r in rows("allocations.csv"):
            data = counts.setdefault(r["case"],{}).setdefault(r["impl"],[])
            self.assertEqual(len(data),int(r["i"]))
            data.append([int(r[k]) for k in ("helpers","malloc_calls","requested_B")])
        self.assertEqual(counts.keys(),samples.keys())
        for case in samples:
            for version in arms:
                self.assertEqual(len(counts[case][version]),3)
                for pair in samples[case][version]:
                    self.assertEqual(list(map(len,pair)),[3,3])
        out = io.StringIO()
        measure.summary(samples,counts,out)
        self.assertEqual(out.getvalue(),(DATA/"profile-summary.csv").read_text())
        for row in rows("profile-summary.csv"):
            if row["impl"]!="native":
                self.assertGreater(float(row["paired_native_saving_us"]),float(row["floor_us"]))


if __name__=="__main__":
    unittest.main()
