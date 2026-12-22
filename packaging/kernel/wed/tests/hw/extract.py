# SPDX-License-Identifier: GPL-2.0-only
"""Compile the pinned driver functions verbatim against the MMIO recorder."""
import hashlib
import re
import sys
from pathlib import Path

linux, out = map(Path, sys.argv[1:])
mtk = linux / 'drivers/net/ethernet/mediatek'
oracle = hashlib.sha256((mtk / 'mtk_wed.c').read_bytes()).hexdigest()
headers = {
    '54e78000e22ef94cfa0ff213d87679761cebf6e2905cf7f725e2ae77fe38680b':
        '462247b61283179486ed3ada7e0120089e02c4ee5ea7b0f627ffb359a9bb54e3',
    '063055184a6e490351a4993fcdeb904e64fb4c04754b64e36b57c53bee8d075c':
        'cec59dbefa3a24453c5df4ab7bb5d09df7173703aa906d372c9eeb585e99aaff',
}
if oracle not in headers:
    sys.exit('Unrecognized WED reference source')
for path, digest in (
    (mtk / 'mtk_wed.c', oracle),
    (mtk / 'mtk_wed_regs.h', headers[oracle]),
    (mtk / 'mtk_wed.h', 'a6a6aaf0adc608bb9814ba0cc48395c0af10c678ca5c093eca0c44bd1b403869'),
    (linux / 'include/linux/soc/mediatek/mtk_wed.h', '4abd4da5c5950c88ed55089e4a983e1160d8e5405123a277181b0aa7d321f11e'),
):
    if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        sys.exit(f'Unrecognized OpenWrt 25.12.6/.7 input: {path}')

header = (linux / 'include/linux/soc/mediatek/mtk_wed.h').read_text()
private = (mtk / 'mtk_wed.h').read_text()
source = (mtk / 'mtk_wed.c').read_text()


def section(text, start, end):
    pos = text.index(start)
    return text[pos:text.index(end, pos)]


(out / 'declarations.h').write_text(
    section(header, '#define MTK_WED_TX_QUEUES', 'struct mtk_wed_ops {')
    + section(header, 'static inline bool mtk_wed_get_rx_capa', 'static inline bool mtk_wed_is_amsdu_supported')
    + section(private, 'struct mtk_wed_soc_data {', 'struct mtk_wdma_info {')
    + section(private, 'static inline bool mtk_wed_is_v1', 'static inline void\nwed_w32')
    + section(source, '#define MTK_PCIE_BASE', 'static struct mtk_wed_hw *hw_list')
    + section(source, 'static const struct mtk_wed_soc_data mt7622_data', 'static void\nwed_m32')
    + '\n'.join(re.findall(r'^#define MTK_WED_MIOD_COUNT\b.*|^#define MTK_WFMDA_RX_DMA_EN\b.*', source, re.M))
    + '\n'
)

names = '''amsdu_init hwrro_init rx_buffer_hw_init set_ext_int set_512_support
check_wfdma_rx_fill bus_init set_wpdma hw_init_early rro_cfg rro_hw_init
route_qm_hw_init hw_init configure_irq dma_enable start_hw_rro rro_rx_ring_setup
msdu_pg_rx_ring_setup ind_rx_ring_setup start irq_get irq_set_mask'''.split()
with (out / 'reference.h').open('w') as dest:
    print(section(source, 'static struct mtk_wed_hw *\nmtk_wed_assign(',
                  'static int\nmtk_wed_amsdu_buffer_alloc('), file=dest)
    print(section(source, 'static void\nwdma_m32', 'static void\nwdma_clr'), file=dest)
    for name in names:
        pattern = rf'^static (?:int|void|u32)\nmtk_wed_{name}\(.*?^}}'
        body, = re.findall(pattern, source, re.S | re.M)
        print(body, file=dest)

# The same C field projections and window accessors are used by the Rust path.
bridge = Path('../../hw/bridge.c').read_text()
(out / 'bridge.h').write_text(re.sub(r'^#include .*$', '', bridge, flags=re.M))

# Keep allocation limits and register programming coupled in the replay.
dma = Path('../../dma/mod.rs').read_text()
(out / 'capacity.rs').write_text('\n'.join(re.findall(r'^pub\(crate\) const .*;', dma, re.M)))
