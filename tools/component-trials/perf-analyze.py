#!/usr/bin/env python3
"""Summarise perf-snap.sh output.

  perf-analyze.py window A B     CPU and memory per component between snapshots
  perf-analyze.py boot S         start times after boot from one snapshot
Processes are grouped by name; kernel threads are folded into classes
(napi/<dev>, kworker, ksoftirqd, other kernel).
"""
import re
import sys

HZ = 100


def load(path):
    s = {"p": {}, "mem": {}, "if": {}}
    for line in open(path):
        f = line.split()
        if not f:
            continue
        k = f[0]
        if k == "p" and len(f) >= 13:
            # comm may contain spaces: parse the fixed fields from the right
            pid, name, exe = f[1], "_".join(f[2:-10]), f[-10]
            ut, st, cut, cst, start, thr, rss, anon, fil = map(int, f[-9:])
            s["p"][pid] = dict(name=name, exe=exe, cpu=ut + st, start=start, thr=thr, rss=rss, anon=anon, file=fil)
        elif k == "mem":
            s["mem"][f[1].rstrip(":")] = int(f[2])
        elif k == "if" and len(f) >= 4:
            s["if"][f[1]] = (f[2] == "true", int(f[3]))
        elif k in ("cpu", "cpu0", "cpu1"):
            v = list(map(int, f[1:9]))
            s[k] = (sum(v) - v[3] - v[4], sum(v))
        elif k in ("time", "ctxt", "intr", "processes"):
            s[k] = int(f[1])
        elif k == "uptime":
            s[k] = float(f[1])
        elif k == "version":
            s[k] = f[1] if len(f) > 1 else "?"
    return s


def group(p):
    n = p["name"]
    if p["exe"] == "-":  # kernel thread
        if n.startswith("napi/"):
            return "k:" + re.sub(r"-\d+$", "", n)
        for prefix in ("kworker", "ksoftirqd", "mt76-tx", "irq/"):
            if n.startswith(prefix):
                return "k:" + prefix.rstrip("/")
        return "k:other"
    return n


def window(a, b):
    dt = b["time"] - a["time"]
    print(f"version {b.get('version')}  window {dt} s")
    for k in ("cpu", "cpu0", "cpu1"):
        busy = b[k][0] - a[k][0]
        tot = b[k][1] - a[k][1]
        print(f"{k:5} busy {100 * busy / tot:6.2f} %")
    print(f"ctxt/s {(b['ctxt'] - a['ctxt']) / dt:9.1f}  intr/s {(b['intr'] - a['intr']) / dt:9.1f}  forks {b['processes'] - a['processes']}")
    m = b["mem"]
    print("mem kB " + " ".join(f"{k}={m[k]}" for k in ("MemAvailable", "MemFree", "Cached", "AnonPages", "Slab", "SUnreclaim", "PageTables", "KernelStack")))
    cpu, mem = {}, {}
    for pid, p in b["p"].items():
        g = group(p)
        prev = a["p"].get(pid)
        same = prev and prev["start"] == p["start"]
        cpu[g] = cpu.get(g, 0) + p["cpu"] - (prev["cpu"] if same else 0)
        e = mem.setdefault(g, [0, 0, 0])
        e[0] += 1
        e[1] += p["rss"]
        e[2] += p["anon"]
    # Processes that exited inside the window are only visible through their
    # parent's cutime; report the whole-system share they leave unexplained.
    total = (b["cpu"][0] - a["cpu"][0])
    print(f"{'component':28} {'cpu_s':>7} {'cpu%':>6} {'procs':>5} {'rss_kB':>7} {'anon_kB':>7}")
    for g in sorted(cpu, key=lambda g: -cpu[g]):
        n, rss, anon = mem[g]
        if cpu[g] == 0 and anon < 200:
            continue
        print(f"{g:28} {cpu[g] / HZ:7.2f} {100 * cpu[g] / HZ / dt / 2:6.2f} {n:5} {rss:7} {anon:7}")
    seen = sum(cpu.values())
    print(f"{'(exited/unattributed)':28} {(total - seen) / HZ:7.2f} {100 * (total - seen) / HZ / dt / 2:6.2f}")


def boot(s):
    up = s["uptime"]
    print(f"version {s.get('version')}  uptime {up:.1f} s")
    for i, (isup, u) in sorted(s["if"].items()):
        print(f"if {i:5} up_at {up - u:6.1f} s" if isup else f"if {i:5} down")
    first = {}
    for p in s["p"].values():
        if p["exe"] != "-":
            first[p["name"]] = min(first.get(p["name"], 1 << 60), p["start"])
    for n in ("procd", "ubusd", "logd", "rpcd", "netifd", "odhcpd", "dnsmasq", "uhttpd", "hostapd", "wpa_supplicant", "dropbear", "ntpd", "urngd"):
        if n in first:
            print(f"start {n:15} {first[n] / HZ:6.2f} s")


if __name__ == "__main__":
    if sys.argv[1] == "window":
        window(load(sys.argv[2]), load(sys.argv[3]))
    elif sys.argv[1] == "boot":
        boot(load(sys.argv[2]))
    else:
        sys.exit(__doc__)
