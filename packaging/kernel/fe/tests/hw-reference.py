#!/usr/bin/env python3
"""Extract the pinned C watchdog algorithm and produce its register corpus."""
import itertools
from pathlib import Path
import random
import re
import sys

mode, path = sys.argv[1:]
src = Path(path).read_text()
if mode == "corpus":
    # Registers are the MT7981's mt7986_reg_map plus the fixed FE MAC FSMs.
    # Cover each fault, priority, individual suppressors, and unrelated bits.
    snapshots = [
        {},
        {0x4a04: 2},
        {0x4a04: 2, 0x4a30: 128},
        {0x4a04: 2, 0x1a0: 1 << 16},
        {0x4a04: 2, 0x1a4: 1},
        {0x4a04: 2, 0x1b0: 1 << 24},
        {0x4634: 1, 0x228: 1 << 16},
        {0x4634: 1, 0x22c: 1 << 31},
        {0x4634: 1, 0x228: 1 << 16, 0x1010c: 1 << 24},
        {0x4634: 1, 0x228: 1 << 16, 0x1c24: 1},
        {0x4634: 1, 0x228: 1 << 16, 0x4708: 1},
        {0x1a0: 1, 0x220: 1 << 16},
        {0x1a0: 1, 0x220: 1 << 16, 0x4238: 1 << 6},
        {0x1a0: 1, 0x220: 1 << 16, 0x4238: 1},
        {0x1a0: 1, 0x220: 1 << 16, 0x4634: 1, 0x228: 1 << 16, 0x4a04: 2},
        {0x1a0: 1 << 31, 0x4a04: 2, 0x4a30: 1 << 31, 0x4634: 1, 0x228: 1 << 16},
    ]

    def emit(last, counts, snapshot):
        words = [last, *counts]
        for reg, value in snapshot.items():
            words += [reg, value]
        print(" ".join(f"{word:x}" for word in words))

    for (last, index), counts, case in itertools.product(
        ((7, 7), (7, 8)), itertools.product(range(3), repeat=3), snapshots
    ):
        emit(last, counts, {**case, 0x480c: index})
    rng = random.Random(7981)
    for _ in range(512):
        case = rng.choice(snapshots).copy()
        case[0x480c] = rng.randrange(3)
        reg = rng.choice((0x4a04, 0x4a30, 0x1a0, 0x4634, 0x228, 0x4238))
        case[reg] = case.get(reg, 0) | 1 << rng.randrange(32)
        emit(rng.randrange(3), [rng.randrange(3) for _ in range(3)], case)
elif mode == "c":
    start = src.index("static bool mtk_hw_check_dma_hang(")
    original = src[start:src.index("\n}", start) + 2]
    start = src.index("static const struct mtk_reg_map mt7986_reg_map")
    reg_map = src[start:src.index("\n};", start) + 3]

    def get(field):
        return re.search(rf"\.{field}\s*=\s*(0x[0-9a-f]+)", reg_map)[1]

    wd = re.search(r"\.wdma_base\s*=\s*\{\s*\[0\]\s*=\s*(0x[0-9a-f]+)", reg_map)[1]
    print(r"""
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef uint32_t u32;
#define MTK_SOC_MT7628 1
#define MTK_HAS_CAPS(caps, mask) ((caps) & (mask))
#define BIT(n) (1u << (n))
#define GENMASK(high, low) ((UINT32_MAX >> (31 - (high))) & (UINT32_MAX << (low)))
#define FIELD_GET(mask, value) (((value) & (mask)) >> __builtin_ctz(mask))
""")
    header = Path(path).with_suffix(".h").read_text()
    for symbol in ("MTK_TX_DMA_BUSY", "MTK_CDM_TXFIFO_RDY", "MTK_FE_GDM1_FSM",
                   "MTK_FE_GDM2_FSM", "MTK_MAC_FSM", "MTK_FE_CDM1_FSM"):
        print(re.search(rf"^#define\s+{symbol}\b[^\n]*", header, re.M)[0])
    print(r"""
struct mtk_reg_map {
    u32 wdma_base[3], pse_oq_sta, gdm1_cnt;
    struct { u32 qtx_cfg; } qdma;
    struct { u32 adma_rx_dbg0; } pdma;
};
struct mtk_soc_data { const struct mtk_reg_map *reg_map; int caps; };
struct mtk_eth {
    const struct mtk_soc_data *soc;
    struct {
        u32 wdidx;
        uint8_t wdma_hang_count, qdma_hang_count, adma_hang_count;
    } reset;
};
static unsigned nregs, ntrace;
static u32 keys[32], values[32], trace[64];
static u32 mtk_r32(struct mtk_eth *eth, u32 reg) {
    (void)eth;
    if (ntrace >= 64) abort();
    trace[ntrace++] = reg;
    for (unsigned i = nregs; i > 0; --i)
        if (keys[i - 1] == reg) return values[i - 1];
    return 0;
}
""")
    print(original)
    print(f"""
static const struct mtk_reg_map regs = {{
    .wdma_base = {{ {wd} }}, .pse_oq_sta = {get('pse_oq_sta')}, .gdm1_cnt = {get('gdm1_cnt')},
    .qdma.qtx_cfg = {get('qtx_cfg')}, .pdma.adma_rx_dbg0 = {get('adma_rx_dbg0')},
}};
""")
    print(r"""
int main(void) {
    char line[2048];
    const struct mtk_soc_data soc = { .reg_map = &regs };
    while (fgets(line, sizeof(line), stdin)) {
        const char *delim = " \n";
        u32 data[68];
        unsigned n = 0;
        for (char *word = strtok(line, delim); word; word = strtok(NULL, delim)) {
            if (n >= 68) abort();
            data[n++] = strtoul(word, NULL, 16);
        }
        if (n < 4 || (n & 1)) abort();
        struct mtk_eth eth = { .soc = &soc, .reset = { data[0], data[1], data[2], data[3] } };
        nregs = 0;
        ntrace = 0;
        for (unsigned i = 4; i < n; i += 2) {
            keys[nregs] = data[i]; values[nregs++] = data[i + 1];
        }
        bool fired = mtk_hw_check_dma_hang(&eth);
        printf("%d %x %x %x %x |", fired, eth.reset.wdidx, eth.reset.wdma_hang_count,
               eth.reset.qdma_hang_count, eth.reset.adma_hang_count);
        for (unsigned i = 0; i < ntrace; i++) printf(" %x", trace[i]);
        puts("");
    }
}
""")
else:
    raise SystemExit("expected corpus or c")
