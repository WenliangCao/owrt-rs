# SPDX-License-Identifier: GPL-2.0-only
"""Select real callers from the release and the candidate mt76 trees."""
from pathlib import Path
import hashlib
import sys


mt, output = map(Path, sys.argv[1:])
if hashlib.sha256((mt / 'mcu.c').read_bytes()).hexdigest() != (
        'e0c3fc3323c0482afbd3a943676e5091e5832da4a1e2f711303183f886f4c79a'):
    sys.exit('Unknown mt76 MCU source')
mac = (mt / 'mt7915/mac.c').read_text()
mmio = (mt / 'mt7915/mmio.c').read_text()
dma = (mt / 'mt7915/dma.c').read_text()
wed = (mt / 'wed.c').read_text()
tx = (mt / 'tx.c').read_text()
connac = (mt / 'mt76_connac_mac.c').read_text()


def function(src, start):
    offset = src.index(start)
    body = src[offset:src.index('\n}', offset) + 2]
    if not body.startswith('static '):
        body = 'static ' + body
    return body + '\n'


with output.open('w') as f:
    for path, names in [('mt76.h', ('MT76_TOKEN_FREE_THR',)),
                        ('mt7915/mt7915.h', ('MT7915_TOKEN_SIZE', 'MT7915_HW_TOKEN_SIZE'))]:
        for line in (mt / path).read_text().splitlines():
            if line.startswith('#define ') and line.split()[1] in names:
                f.write(line + '\n')
    f.write(function(tx, 'void __mt76_set_tx_blocked('))
    f.write(function(tx, 'int mt76_token_consume('))
    f.write(function(connac, 'void mt76_connac2_tx_token_put('))
    f.write(function(wed, 'int mt76_wed_offload_enable('))
    if 'mt7915_wed_sync(' in mmio:
        f.write('#define CANDIDATE 1\n')
        f.write(function((mt / 'mt7915/mt7915.h').read_text(), 'static inline void mt7915_block_mcu('))
        start = mmio.index('enum {\n\tFE_IDLE,')
        f.write(mmio[start:mmio.index('\n};', start) + 3] + '\n')
        f.write(function(mmio, 'static void mt7915_mmio_wed_reset_complete('))
        f.write(function(mmio, 'int mt7915_wed_sync('))
        f.write(function(dma, 'static int mt7915_wed_quiesce('))
        f.write(function(dma, 'void mt7915_wed_stall('))
        f.write('#define fe_done mt7915_mmio_wed_reset_complete\n')
    else:
        f.write('#define CANDIDATE 0\n')
        f.write(function(wed, 'void mt76_wed_reset_complete('))
        f.write(function(wed, 'void mt76_wed_dma_reset('))
        f.write('#define fe_done mt76_wed_reset_complete\n')
    f.write(function(mmio, 'static int mt7915_mmio_wed_reset('))
    f.write(function(dma, 'int mt7915_dma_start('))
    f.write(function(dma, 'int mt7915_dma_reset('))
    f.write(function(dma, 'void mt7915_dma_cleanup('))
    f.write('static void mt76_unregister_device(struct mt76_dev *dev);\n')
    f.write('static void mt76_unregister_phy(struct mt76_phy *phy);\n')
    init = (mt / 'mt7915/init.c').read_text()
    f.write(function(init, 'static void mt7915_unregister_ext_phy('))
    if 'static void mt7915_cancel_recovery(' in init:
        f.write(function(init, 'static void mt7915_cancel_recovery('))
    f.write(function(init, 'static void mt7915_stop_hardware('))
    f.write(function(init, 'void mt7915_unregister_device('))
    f.write(function(mac, 'static int\nmt7915_mac_restart('))
    f.write(function(mac, 'static void\nmt7915_mac_full_reset('))
    f.write(function(mac, 'void mt7915_mac_reset_work('))
    f.write(function(wed, 'int mt76_wed_dma_setup('))
    f.write(function((mt / 'dma.c').read_text(), 'static int\nmt76_dma_tx_queue_skb_raw('))
    f.write(function((mt / 'mt7915/mcu.c').read_text(), 'static int\nmt7915_mcu_send_message('))
    mcu = (mt / 'mcu.c').read_text()
    f.write(function(mcu, 'struct sk_buff *mt76_mcu_get_response('))
    f.write(function(mcu, 'int mt76_mcu_skb_send_and_get_msg('))
    util = (mt / 'util.h').read_text()
    f.write('int __mt76_worker_fn(void *ptr);\n')
    f.write(function(util, 'static inline int\nmt76_worker_setup('))
    f.write(function((mt / 'mac80211.c').read_text(), 'int mt76_register_phy('))
    f.write(function((mt / 'mac80211.c').read_text(), 'int mt76_register_device('))
    f.write(function((mt / 'mac80211.c').read_text(), 'void mt76_unregister_device('))
    f.write(function((mt / 'mac80211.c').read_text(), 'void mt76_unregister_phy('))
    f.write(function((mt / 'mac80211.c').read_text(), 'int __mt76_set_channel('))
    testmode = (mt / 'testmode.c').read_text()
    f.write(function(testmode, 'static void\nmt76_testmode_free_skb('))
    f.write(function(testmode, 'static void\nmt76_testmode_tx_stop('))
