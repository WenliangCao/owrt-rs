# SPDX-License-Identifier: GPL-2.0-only
"""Build test headers from the actual pre- and post-patch mt76 source trees."""
import hashlib
from pathlib import Path
import re
import sys


linux, reference, mt, dest = map(Path, sys.argv[1:])
roots = {'linux': linux, 'mt76': reference}
for line in Path(__file__).with_name('sources.sha256').read_text().splitlines():
    digest, name = line.split()
    prefix, rel = name.split('/', 1)
    path = roots[prefix] / rel
    if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        sys.exit(f'Unrecognized OpenWrt 25.12.6 input: {path}')

wed = (linux / 'include/linux/soc/mediatek/mtk_wed.h').read_text()
header, dma, tx, bm, regs = ((mt / name).read_text() for name in
                             ['mt76.h', 'dma.c', 'tx.c', 'wed.c', 'dma.h'])
connac = (mt / 'mt76_connac.h').read_text()
mt7915, queues, mmio = ((mt / 'mt7915' / name).read_text() for name in
                        ['mt7915.h', 'dma.c', 'mmio.c'])


def part(source, start, stop):
    offset = source.index(start)
    return source[offset:source.index(stop, offset)]


def function(source, name):
    pattern = rf'^(?:static (?:inline )?)?(?:[\w ]+\s+\*?)\s*{name}\(.*?^}}'
    text, = re.findall(pattern, source, re.M | re.S)
    if not text.startswith('static '):
        return text.split('{', 1)[0].rstrip() + ';\n' + text + '\n'
    return text + '\n'


def defines(source, regex):
    return ''.join(line + '\n' for line in source.splitlines()
                   if re.match(r'#define (' + regex + r')\s+', line))


(dest / 'types.h').write_text(
    defines(header, 'MT_RX_BUF_SIZE')
    + defines(mt7915, 'MT7915_(?:RX_RING_SIZE|RX_MCU_RING_SIZE|WED_RX_TOKEN_SIZE)')
    + defines(wed, 'MTK_WED_RX_QUEUES')
    + part(header, '#define MT_QFLAG_WED_RING', '#define __MT_NPU_Q')
    + part(header, '#define mt76_for_each_q_rx', '#define mt76_dereference')
    + part(header, 'enum mt76_wed_type {', 'enum mt76_hwrro_mode {')
    + part(header, 'enum mt76_rxq_id {', 'enum mt76_band_id {')
    + part(mt7915, 'enum mt7915_rxq_id {', 'enum mt7916_rxq_id {')
    + part(header, 'struct mt76_queue_buf {', 'struct mt76_tx_info {')
    + part(header, 'struct mt76_queue_entry {', 'struct mt76_mcu_ops {')
    + part(header, '#define RRO_IND_DATA1_MAGIC_CNT_MASK', 'struct mt76_rx_tid {')
    + defines(regs, 'MT_RING_SIZE')
    + part(regs, '#define MT_DMA_CTL_SD_LEN1', '#if IS_ENABLED')
    + part(regs, 'struct mt76_desc {', 'enum mt76_qsel {')
    + part(regs, 'enum mt76_dma_wed_ind_reason {', 'int mt76_dma_rx_poll(')
    + part(wed, 'struct mtk_wed_bm_desc {', 'enum mtk_wed_bus_tye {')
    + part(header, 'static inline bool mt76_queue_is_wed_tx_free(',
           'static inline bool mt76_queue_is_npu_txfree(')
)

with (dest / 'rx.h').open('w') as out:
    def emit(*code):
        print(*code, file=out, sep='\n')

    emit(function(header, 'mt76_chip'),
         part(connac, 'static inline bool is_mt7915(', 'static inline bool is_mt7996('),
         function(header, 'mt76_queue_is_npu_txfree'),
         function(wed, 'mtk_wed_get_rx_capa'), function(regs, 'mt76_dma_should_drop_buf'))
    emit('#ifdef __KERNEL__', function(header, 'mt76_queue_is_rx'),
         function(header, 'mt76_get_page_pool_buf'),
         function(header, 'mt76_put_page_pool_buf'),
         function((mt / 'mac80211.c').read_text(), 'mt76_create_page_pool'), '#endif')
    for name in ('mt76_alloc_rxwi', '__mt76_get_rxwi', 'mt76_get_rxwi',
                 'mt76_put_rxwi', 'mt76_free_pending_rxwi'):
        emit(function(dma, name))
    if 'mt76_wed_direct_rx(' in header:
        emit('#define DIRECT_RX 1', function(header, 'mt76_wed_direct_rx'),
             function(tx, 'mt76_rx_token_pop'), function(tx, 'mt76_wed_rx_take'))
    else:
        emit('#define DIRECT_RX 0')
    for name in ('mt76_rx_token_consume', 'mt76_rx_token_release'):
        emit(function(tx, name))
    for name in ('mt76_wed_release_rx_buf', 'mt76_wed_init_rx_buf'):
        emit(function(bm, name))
    # Keep the actual offline transition but stub ring MMIO.
    emit('static ' + part(bm, 'int mt76_wed_dma_setup(', 'type = FIELD_GET(')
         .replace('int ret = 0, type, ring;', '').replace('u16 flags;', '')
         .replace('flags = q->flags;', ''), 'return 0;\n}')
    if 'mt76_wed_dma_cleanup(' in dma:
        emit('#define WED_CLEANUP 1', function(dma, 'mt76_dma_alloc_desc'))
    else:
        emit('#define WED_CLEANUP 0')
    for name in ('mt76_dma_add_rx_buf', 'mt76_dma_get_rxdmad_c_buf',
                 'mt76_dma_get_buf', 'mt76_dma_dequeue',
                 'mt76_dma_rx_fill_buf', 'mt76_dma_alloc_queue'):
        emit(function(dma, name))
    emit('#ifdef __KERNEL__', function(dma, 'mt76_dma_rx_fill'),
         function(dma, 'mt76_dma_rx_cleanup'))
    if 'mt76_wed_dma_cleanup(' in dma:
        emit(function(dma, 'mt76_dma_rx_reset'), function(dma, 'mt76_wed_dma_cleanup'))
        reset = queues[queues.index('int mt7915_dma_reset('):]
        emit('static void clear_posted(struct mt76_dev *m) { int i;',
             part(reset, 'mt76_for_each_q_rx(&dev->mt76, i)', 'if (force)')
             .replace('&dev->mt76', 'm').replace('m.q_rx[i]', '&m->q_rx[i]'), '}')
    if 'mt76_wed_repost(' in dma:
        emit('#define REPOST 1', function(dma, 'mt76_wed_repost'))
    else:
        emit('#define REPOST 0')
    emit('#define mt76_dma_read_dma_idx(q,i) 0', function(dma, 'mt76_add_fragment'),
         function(dma, 'mt76_dma_rx_process'))
    emit('#else')
    # Real queue sizing and token arithmetic, with callbacks for allocation.
    emit('static int negotiate(struct mt7915_dev *dev, bool pci) {',
         'struct mtk_wed_device *wed = &dev->mt76.mmio.wed;',
         part(mmio, 'wed->wlan.rx_nbuf =', 'wed->wlan.rx_size ='),
         'return 1;\n}')
    start = queues.index('int mt7915_dma_init(')
    queues = queues[start:]
    emit('static int allocate(struct mt7915_dev *dev) {',
         part(queues, 'struct mt76_dev *mdev = &dev->mt76;', 'mt7915_dma_config(dev);'),
         part(queues, '/* event from WA */', 'ret = mt76_init_queues('),
         'return 0;\n}', '#endif')
