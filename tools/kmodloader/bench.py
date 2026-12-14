"""Frozen host comparison. Matched direct C objects account for allocations;
the executable's actual kernel time is deliberately outside this experiment."""
from contextlib import chdir
import os
from pathlib import Path
import tempfile

from replay import EARLY, MOD, PPP, LOADED, published
from measure import compare, execute, memory

LAUNCHES = 24


def benchmark(work, source):
    if hasattr(os, "sched_getaffinity"):
        os.sched_setaffinity(0, {min(os.sched_getaffinity(0))})
    os.environ["MEASURE"] = "1"    # Don't transfer module bytes on timed paths.
    os.environ["POSIXLY_CORRECT"] = "1"
    os.environ["LC_ALL"] = "C"
    for key in ("RESULTS", "FIXTURE_ROOTS"):
        os.environ.pop(key, None)
    results, counts = {}, {}

    def record(label, args):
        def job(variant, lang):
            return [work / variant / lang / args[0], *args[1:]], None
        a, b = [job("host", lang) for lang in ("c", "rust")]
        if execute(*a) != execute(*b):
            raise ValueError(f"{label} preflight mismatch")
        for lang, plain in zip(("c", "rust"), (a, b)):
            counts[f"{label}/{lang}"] = memory(plain, job("meter", lang))
        results[label] = compare(label, [a] * LAUNCHES, [b] * LAUNCHES, LAUNCHES)

    with tempfile.TemporaryDirectory(dir=work) as d, chdir(d):
        published(Path(d), source)
        record("early", EARLY)
        record("full", ("kmodloader",))
        query = ("modinfo", "mt7915e")
        record("query", query)
        record("ppp", PPP)
        (MOD / "modules.builtin").unlink()
        (MOD / "modules.builtin.modinfo").unlink()
        record("query-no-builtin", query)
        record("ppp-no-builtin", PPP)
        record("empty", ("lsmod",))
        Path("proc/modules").write_bytes(LOADED)
        record("loaded", ("lsmod",))
    return {"time": results, "memory": counts}
