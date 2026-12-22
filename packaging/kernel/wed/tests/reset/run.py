#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Replay reset, stop and detach directly against the patched Linux driver."""
import difflib
import hashlib
import itertools
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
DRIVER = HERE.parents[1]


def extract(src, start, end):
    left = src.index(start)
    return src[left:src.index(end, left)]


def build(linux, tmp):
    eth = linux / 'drivers/net/ethernet/mediatek'
    source = eth / 'mtk_wed.c'
    regs = eth / 'mtk_wed_regs.h'
    oracle = hashlib.sha256((eth / 'mtk_wed.c').read_bytes()).hexdigest()
    headers = {
        '54e78000e22ef94cfa0ff213d87679761cebf6e2905cf7f725e2ae77fe38680b':
            '462247b61283179486ed3ada7e0120089e02c4ee5ea7b0f627ffb359a9bb54e3',
        '063055184a6e490351a4993fcdeb904e64fb4c04754b64e36b57c53bee8d075c':
            'cec59dbefa3a24453c5df4ab7bb5d09df7173703aa906d372c9eeb585e99aaff',
    }
    if oracle not in headers:
        sys.exit('Unrecognized WED reference source')
    for path, digest in (
        (source, oracle),
        (regs, headers[oracle]),
        (eth / 'mtk_wed_wo.h', 'fbb0ab4c28c6a60c2672d523bf973a23cd907b6f5329ec51739c282113c7d7e1'),
        (eth / 'mtk_wed.h', 'a6a6aaf0adc608bb9814ba0cc48395c0af10c678ca5c093eca0c44bd1b403869'),
        (linux / 'include/linux/soc/mediatek/mtk_wed.h',
         '4abd4da5c5950c88ed55089e4a983e1160d8e5405123a277181b0aa7d321f11e'),
    ):
        if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            sys.exit(f'Unrecognized OpenWrt 25.12.6/.7 input: {path}')
    public = (linux / 'include/linux/soc/mediatek/mtk_wed.h').read_text()
    private = (eth / 'mtk_wed.h').read_text()
    wo = (eth / 'mtk_wed_wo.h').read_text()
    code = source.read_text()
    (tmp / 'types.inc').write_text(
        extract(public, '#define MTK_WED_TX_QUEUES', 'enum mtk_wed_bus_tye')
        + extract(private, 'struct mtk_eth;', 'struct mtk_wed_amsdu {')
        + extract(wo, '#define MTK_WED_MODULE_ID_WO', '#define MT7981_FIRMWARE_WO')
    )
    (tmp / 'soc.inc').write_text(
        extract(private, 'static inline bool mtk_wed_is_v1', 'static inline void\nwed_w32')
        + extract(public, 'static inline bool mtk_wed_get_rx_capa', 'static inline bool mtk_wed_is_amsdu_supported')
        + extract(code, '#define MTK_PCIE_BASE', 'static struct mtk_wed_hw *hw_list')
        + extract(code, 'static const struct mtk_wed_soc_data mt7622_data', 'static void\nwed_m32')
    )
    (tmp / 'reset.inc').write_text(
        extract(code, 'static u32\nmtk_wed_read_reset', 'void mtk_wed_fe_reset(')
        + extract(code, 'static void\nmtk_wed_dma_disable', 'static void\n__mtk_wed_detach')
        + extract(code, 'static int\nmtk_wed_rx_reset', 'static int\nmtk_wed_ring_alloc')
    )
    subprocess.run(['cc', '-std=gnu11', '-O2', '-Wall', '-Werror', '-fsanitize=undefined',
                    '-fno-sanitize-recover=all', '-I', eth, '-I', tmp, HERE / 'fixture.c',
                    '-o', tmp / 'c'], check=True)
    with (tmp / 'regs.rs').open('wb') as output:
        subprocess.run([sys.executable, DRIVER / 'regs.py', regs], stdout=output, check=True)
    shutil.copyfile(HERE / 'fixture.rs', tmp / 'fixture.rs')
    shutil.copyfile(DRIVER / 'reset.rs', tmp / 'reset.rs')
    version = subprocess.check_output(['cargo', '-V'], text=True).strip()
    print(version)
    if 'huacnlee/cargo' not in version:
        sys.exit('Require huacnlee/cargo')
    subprocess.run(['rustc', '--edition=2024', '-Dwarnings', '-Copt-level=2', '-Cpanic=abort',
                    tmp / 'fixture.rs', '-o', tmp / 'rust'], check=True)


def run(tmp, operation, version, rro, present=1, fail=0, state=0, fifo=1):
    args = list(map(str, (operation, version, rro, present, fail, state, fifo)))
    c, rust = [subprocess.check_output([tmp / binary, *args], text=True).splitlines()
               for binary in ('c', 'rust')]
    result = int(rust.pop())
    expected = 0
    if operation == 'reset':
        # C resets descriptors before stopping TX. Rust moves the write past
        # the WPDMA reset and retains both pools when quiescence is unknown.
        assert c.pop(0) == 'tx'
        if state:
            expected = -5
        if 'release_again' in c:
            c.remove('release_again')
    tx_ready = True
    split = c.index('wo 14 6 1') if 'wo 14 6 1' in c else len(c) - 1
    tx_polls = sum(e.startswith('poll ') for e in c[:split])
    polls = [entry for entry in c if entry.startswith('poll ')]
    for i, poll in enumerate(polls):
        if not (fail >> i) & 1:
            continue
        _, bank, reg, mask, _, _, _ = poll.split()
        # WDMA, WED_RESET and RRO page failures have no later hardware ACK.
        # Prefetch BUSY at first poll invokes the hard reset fallback. At
        # the second poll the driver has already taken the index reset path.
        if (bank == 'd' or int(reg) in (0x008, 0x068, 0xe58, 0xea8, 0xf00)
                or (int(reg) == 0x00c and int(mask) in (0x08, 0x80))
                or (int(reg) in (0x7b4, 0x950) and poll in polls[:i])):
            expected = -110
            if i < tx_polls:
                tx_ready = False
    if operation == 'reset':
        if tx_ready:
            c.insert(split, 'tx')
        if expected == -110:
            c = [e for e in c if e not in ('wo 14 2 1', 'rx', 'release')]
    if operation == 'wo':
        if state == 3:
            c.insert(-1, 'stop_cpu')  # C returns early on a failed send.
        if state == 255:
            expected = -110  # CPU reset readback failure.
    if c != rust or result != expected:
        print(*args, f'expected {expected}, got {result}', file=sys.stderr)
        print('\n'.join(difflib.unified_diff(c, rust, 'C', 'Rust', lineterm='')), file=sys.stderr)
        sys.exit(1)
    return len(polls)


def exercise(tmp):
    comparisons = 0
    subprocess.run([tmp / 'rust', 'reject', '2', '0', '1', '0', '0', '1'], check=True,
                   stdout=subprocess.DEVNULL)
    for version, rro in ((1, 0), (2, 0), (3, 0), (3, 1)):
        for op in ('stop', 'deinit', 'reset', 'wo', 'alone'):
            if op == 'wo' and not (version == 2 or rro):
                continue
            args = (tmp, op, version, rro)
            polls = run(*args)
            comparisons += 1
            if op == 'reset':
                for present, fifo in itertools.product(range(4), (0, 2, 100)):
                    run(*args, present=present, fifo=fifo)
                    comparisons += 1
            for i in range(polls):
                first = 1 << i
                followup = run(*args, fail=first)
                comparisons += 1
                # Timeouts can introduce additional polls on the fallback path.
                for j in range(i + 1, followup):
                    run(*args, fail=first | 1 << j)
                    comparisons += 1
            if polls:
                run(*args, fail=(1 << 64) - 1)
                comparisons += 1
            if version == 2 or rro:
                states = {'wo': (3, 255), 'reset': (2, 6)}
                for state in states.get(op, ()):
                    run(*args, state=state)
                    comparisons += 1
    print(f'WED stop/reset C differential: {comparisons} traces passed')


if __name__ == '__main__':
    if not __debug__ or len(sys.argv) != 2:
        sys.exit('Usage: python3 run.py /path/to/patched/linux-6.12.112')
    with tempfile.TemporaryDirectory(prefix='wed-reset-') as directory:
        build(Path(sys.argv[1]).resolve(), Path(directory))
        exercise(Path(directory))
