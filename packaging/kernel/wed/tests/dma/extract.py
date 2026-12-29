# SPDX-License-Identifier: GPL-2.0-only
"""Use unmodified C bodies from the OpenWrt-patched kernel as the DMA oracle."""
import hashlib
import re
import sys
from pathlib import Path

linux, out = map(Path, sys.argv[1:])
mtk = linux / 'drivers/net/ethernet/mediatek'
api_path = linux / 'include/linux/soc/mediatek/mtk_wed.h'
oracle = hashlib.sha256((mtk / 'mtk_wed.c').read_bytes()).hexdigest()
headers = {
    '54e78000e22ef94cfa0ff213d87679761cebf6e2905cf7f725e2ae77fe38680b':
        '462247b61283179486ed3ada7e0120089e02c4ee5ea7b0f627ffb359a9bb54e3',
    '063055184a6e490351a4993fcdeb904e64fb4c04754b64e36b57c53bee8d075c':
        'cec59dbefa3a24453c5df4ab7bb5d09df7173703aa906d372c9eeb585e99aaff',
}
if oracle not in headers:
    sys.exit('Unrecognized WED reference source')
for path, expected in (
    (mtk / 'mtk_wed.c', oracle),
    (mtk / 'mtk_wed.h', 'a6a6aaf0adc608bb9814ba0cc48395c0af10c678ca5c093eca0c44bd1b403869'),
    (mtk / 'mtk_wed_regs.h', headers[oracle]),
    (api_path, '4abd4da5c5950c88ed55089e4a983e1160d8e5405123a277181b0aa7d321f11e'),
):
    if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
        sys.exit(f'Expected OpenWrt 25.12.6/.7 reference source at {path}')
api = api_path.read_text()
private = (mtk / 'mtk_wed.h').read_text()
source = (mtk / 'mtk_wed.c').read_text()


def part(text, start, end):
    left = text.index(start)
    return text[left:text.index(end, left)]


# The test-only union makes old and new names available at the same offset.
# The implementation keeps only the pointer to the first private order-0 page.
assert api.count('struct mtk_wed_buf *pages;') == 2
api = api.replace('struct mtk_wed_buf *pages;',
                  'union { struct mtk_wed_buf *pages; struct page *first; };')
(out / 'types.inc').write_text(
    part(api, '#define MTK_WED_TX_QUEUES', 'struct mtk_wed_ops {')
    + part(private, 'struct mtk_wed_soc_data {', 'struct mtk_wdma_info {')
    + part(private, 'static inline bool mtk_wed_is_v1', 'static inline void\nwed_w32')
    + part(source, '#define MTK_PCIE_BASE', 'static struct mtk_wed_hw *hw_list')
    + part(source, 'static const struct mtk_wed_soc_data mt7622_data', 'static void\nwed_m32')
    + part(source, '#define MTK_WED_MIOD_COUNT', 'static int\nmtk_wed_rro_alloc')
)

functions = '''amsdu_buffer_alloc amsdu_free_buffer tx_buffer_alloc free_tx_buffer
hwrro_buffer_alloc rx_buffer_alloc hwrro_free_buffer free_rx_buffer free_ring
free_rx_rings free_tx_rings rro_ring_alloc rro_alloc ring_reset ring_alloc
wdma_rx_ring_setup wdma_tx_ring_setup tx_ring_setup txfree_ring_setup rx_ring_setup'''.split()
with (out / 'reference.inc').open('w') as dest:
    for name in functions:
        body, = re.findall(rf'^static (?:int|void)\nmtk_wed_{name}\(.*?^}}', source, re.S | re.M)
        print(body, file=dest)

bridge = Path('../../dma/bridge.c').read_text()
(out / 'bridge.inc').write_text(re.sub(r'^#include .*$', '', bridge, flags=re.M))
