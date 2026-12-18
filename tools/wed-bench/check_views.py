"""Run the BusyBox observer over the paired v2 seq_file dumps from tests/debug."""
from pathlib import Path
import subprocess
import sys
import tempfile

from evidence import RX_RING_REGS, require, sample


def observe(source, driver):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "ppe0").mkdir()
        (root / "ppe0/bind").touch()
        (root / "wed0").mkdir()
        expected = {}
        for view in ("txinfo", "rxinfo"):
            data = (source / f"{driver}-{view}").read_text()
            (root / "wed0" / view).write_text(data)
            for line in data.splitlines():
                if not line or line.startswith("="):
                    continue
                *parts, value = line.split()
                key = "_".join(parts)
                if key in keys and (view == "rxinfo" or key.startswith("WED_WDMA_RX_MIB")):
                    require(key not in expected, f"duplicate {key}")
                    expected[key] = int(value, 16)
        require(expected.keys() == keys, f"missing driver counters {keys - expected.keys()}")
        memory = {}
        if driver == "rust":
            data = (source / "rust-memory").read_text()
            (root / "wed0/memory").write_text(data)
            memory = {k: int(v) for k, v in (line.split() for line in data.splitlines())}
            require(memory["running"] == 1 and memory["rx_bm_slots"] == 8192, "wrong synthetic view")
        script = Path(__file__).with_name("read.sh").read_text().replace("/sys/kernel/debug/", f"{root}/")
        result = subprocess.check_output(["busybox", "ash", "-c", 'awk() { busybox awk "$@"; }\n' + script,
                                          "sh", "192.0.2.1:5201"], input="flows\n", text=True)
        require(result.endswith("END\n"), "truncated response")
        row = sample(result[:-4], None)
        actual = {k: v for k, v in row.items() if k.startswith(("WED_", "WPDMA_"))}
        require(actual == expected and row["memory"] == memory, f"{driver} observer disagrees with seq_file")
        print(f"{driver}: {len(actual)} WED counters and {len(memory)} memory fields matched")


keys = {"WED_WDMA_RX_MIB(0)", "WED_WDMA_RX_MIB(1)", "WED_RTQM_Q2B_MIB", "WED_RX_BM_PTR", "WED_RX_BM_ERR_STS"}
keys.update(reg.removesuffix("CNT") + suffix for reg in RX_RING_REGS for suffix in ("CNT", "CIDX", "DIDX"))
if __name__ == "__main__":
    for variant in ("c", "rust"):
        observe(Path(sys.argv[1]), variant)
