#!/usr/bin/env python3
"""Check denominators and summaries; render measurements without hand transcription."""

import argparse
import json
from pathlib import Path

from bench import CASES, METRICS, ORDER, summarize
from fixture import require


def render(folder):
    benchmark = json.loads((folder / "bench.json").read_text())
    matrix = json.loads((folder / "matrix.json").read_text())
    require(benchmark["order"] == ORDER and benchmark["columns"] == METRICS, "ABBA metadata")
    lines = [
        "# 下载端实测表",
        "",
        "从 [bench.json](bench.json) 和 [matrix.json](matrix.json) 生成，"
        "参见 [方法、限制与结论](README.md)。每格 C → Rust，时间列另列配对变化"
        "和同侧重复差异；**●** 仅表示该次主机计时通过 [冻结门槛](PLAN.md)。"
        "○ 表示无法判定，不代表没有代价。RSS 是 wait4 的进程峰值，不作时间判定。"
        "两边各取 14 个样本的中位数；配对比例另按每轮均值计算，再取 7 轮中位数。",
    ]

    def timing(row, scale):
        flag = "●" if row["resolved"] else "○"
        return (
            f"{row['c'] / scale:.3f} → {row['rust'] / scale:.3f} "
            f"{flag} {row['pct']:+.1f}% / {row['max_median_AA_pct']:.1f}%"
        )

    for key in ["shared", "separate"]:
        series = benchmark[key]
        require(list(series) == CASES, f"{key}: changed or missing case")
        lines.extend(
            [
                "",
                f"## {key}：x86-64，单次命令",
                "",
                "|负载|CPU ms（变化 / 噪声）|墙钟 ms（变化 / 噪声）|RSS KiB|",
                "|---|---:|---:|---:|",
            ]
        )
        allocations = [
            "",
            "独立诊断，未混入计时：glibc 统计累计分配、峰值及 malloc/calloc/realloc 次数；"
            "末两列为 AArch64 用户态 QEMU 下向 stdout 成功写入的次数、打开系统 CA "
            "bundle 的次数。TLS 测试使用同一份临时 CA，并非不做验证。",
            "",
            "|负载|累计堆 B|峰值堆 B|分配次数|guest 写|guest bundle|",
            "|---|---:|---:|---:|---:|---:|",
        ]
        for case, record in series.items():
            raw = record["raw"]
            require(
                len(raw) == 7
                and all(len(r) == 4 for r in raw)
                and all(
                    len(s) == 3 and all(isinstance(n, int) and n >= 0 for n in s) and s[1] > 0
                    for r in raw
                    for s in r
                ),
                (key, case, "incomplete measurements"),
            )
            stats = {name: summarize(raw, i) for i, name in enumerate(METRICS)}
            require(stats == record["summary"], (key, case, "summary differs from raw data"))
            cpu, wall, rss = (stats[n] for n in METRICS)
            lines.append(
                f"|{case}|{timing(cpu, 1000)}|{timing(wall, 1e6)}|{rss['c']:g} → {rss['rust']:g}|"
            )
            ctrl, alt = (record["diagnostic"][n] for n in ["control", "native"])
            values = [
                f"{ctrl[k]} → {alt[k]}"
                for k in ["heap_total_B", "heap_peak_B", "calls", "stdout_writes", "bundle_opens"]
            ]
            allocations.append("|" + "|".join([case, *values]) + "|")
        lines.extend(allocations)
    sizes = {k: v["bytes"] for k, v in matrix["squashfs"].items()}
    lines += [
        "",
        "## 受控用户空间 SquashFS",
        "",
        "差值只相对相同主线的 baseline，不把 public_repack 与 Rust 增量混算。"
        "双次一致指两次独立压缩的长度和 SHA-256 均相同，不是两次完整固件构建。",
        "",
        "|配置|B|相对 baseline，B|双次一致|",
        "|---|---:|---:|---|",
    ]
    for key, size in sizes.items():
        check = "是" if key in matrix["repeated_identical"] else "单次"
        lines.append(f"|{key}|{size:,}|{size - sizes['baseline']:+,}|{check}|")
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("folder", type=Path)
    print(render(p.parse_args().folder), end="")
