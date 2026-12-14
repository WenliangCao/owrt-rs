"""Frozen ABBA schedule; require complete observations before making comparisons."""
from fractions import Fraction
from statistics import median

CASES = ("get1", "get512", "get65536", "rotate_create", "keep_default", "preinit")
FIELDS = ("cpu_us", "elapsed_us", "peak_kib", "voluntary", "involuntary", "tasks")
SLOTS = [(variant, block, slot, kind)
         for block in range(3) for slot, variant in enumerate((0, 1, 1, 0))
         for kind in range(len(CASES))]


def require(test, message):
    if not test:
        raise ValueError(message)


def stats(values):
    m = median(values)
    mad = median(abs(n - m) for n in values)
    return {"median": m, "mad": mad, "blocks": [median(values[i:i+2]) for i in (0, 2, 4)]}


def costs(rows):
    observed = [tuple(map(int, row.split()[1:])) for row in rows if row.startswith("cost ")]
    require([r[:4] for r in observed] == SLOTS, "incomplete, duplicated or reordered ABBA case")
    require(all(len(r) == 10 and min(r[4:]) >= 0 and min(r[5:7]) > 0 and r[-1] > 0
                for r in observed), "bad cost counters")
    result = {}
    for kind, workload in enumerate(CASES):
        result[workload] = {}
        for i, field in enumerate(FIELDS, 4):
            a, b = [stats([r[i] for r in observed if r[3] == kind and r[0] == variant])
                    for variant in (0, 1)]
            summary = {"release": a, "native": b}
            result[workload][field] = summary
            if field not in ("cpu_us", "elapsed_us"):
                continue
            if min(a["median"], b["median"]) == 0:
                summary["direction"] = "unresolved"
                continue
            gate = max(Fraction(1, 20), *(3 * Fraction(v["mad"]) / Fraction(v["median"]) for v in (a, b)))
            ratio = Fraction(b["median"]) / Fraction(a["median"]) - 1
            effects = [y - x for x, y in zip(a["blocks"], b["blocks"])]
            ok = abs(ratio) > gate and all(d * ratio > 0 for d in effects)
            summary.update(floor_pct=float(round(100 * gate, 2)), change_pct=float(round(100 * ratio, 2)),
                           direction=("lower" if ratio < 0 else "higher") if ok else "unresolved")
    return result


def accounting(rows):
    result = {}
    for row in rows:
        if row.startswith("allocation "):
            _, name, calls, size = row.split()
            require(name not in result and min(int(calls), int(size)) >= 0, "bad allocation")
            result[name] = [int(calls), int(size)]
    require(list(result) == ["C", "Rust", "create", "keep", "preinit"] and
            result["create"][0] > 0 and result["create"][1] > 0, "incomplete allocations")
    return result


def validate(rows, scenario):
    require(rows[:6] == ["sys", "dev", "disk", "ready", "fs", "mounted"], "missing guest guard")
    rows = [r for r in rows[6:] if not r.startswith("at ")]
    if scenario == "counts":
        require(rows[-1:] == ["counted"] and len(rows) == 6, "allocation guest incomplete")
        return accounting(rows)
    frequency = "frequency 62500000" if scenario == "health" else "frequency 24000000"
    require(rows[:1] == [frequency], "unexpected counter frequency")
    if scenario == "bench":
        require(rows[-1:] == ["measured"] and len(rows) == 74, "benchmark incomplete")
        return costs(rows)

    def app(n):
        return [f"cli {n} 24", f"normal {n} 13"]

    def live(n):
        return [f"idle {n}", f"service {n} TERM 0", f"service {n} INT 0"]

    expected = [frequency]
    if scenario in ("baseline", "dual", "health"):
        expected.extend(app(0) + live(0))
    if scenario in ("dual", "health"):
        expected.extend(["pivot native", "pivot stock", "selected 1"])
    if scenario != "baseline":
        expected.extend(app(1))
        if scenario == "health":
            expected.extend(["health 1 9 255"] * 2)
        else:
            expected.extend(live(1))
        expected.extend(["faults 3", "safe 40"])
    if scenario != "health":
        expected.append("procd 0")
    if scenario != "baseline":
        expected.extend(["controls 27", "volume 16"])
    if scenario in ("dual", "health"):
        expected.extend(app(2) + ["restored 1"])
    expected.append("accepted")
    fixed = []
    for row in rows:
        if row.startswith("idle "):
            who, rss, pss, high, switches, cost, start, delta = map(int, row.split()[1:])
            require(0 < rss <= high and min(pss, switches, cost, start, delta) >= -1, "bad idle counters")
            fixed.append(f"idle {who}")
        else:
            fixed.append(row)
    require(fixed == expected, f"incomplete {scenario} guest: {fixed!r}")
    return rows
