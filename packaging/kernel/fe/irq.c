// SPDX-License-Identifier: GPL-2.0-only
/* IRQ/NAPI and net_dim primitives. FE mask selection lives in Rust. */
#include "fe.h"
#include "irq.h"

static_assert(MTK_TX_DONE_INT == BIT(28) && MTK_INT_STATUS2 == 8);
static_assert((MTK_GDM1_AF | MTK_GDM2_AF) == 0x30000000);
static_assert(IRQ_HANDLED == 1);

struct mtk_eth *fe_os_irq_owner(struct napi_struct *napi, bool tx)
{
	return tx ? container_of(napi, struct mtk_eth, tx_napi) :
		    container_of(napi, struct mtk_eth, rx_napi);
}

struct napi_struct *fe_os_irq_napi(struct mtk_eth *eth, bool tx)
{
	return tx ? &eth->tx_napi : &eth->rx_napi;
}

void fe_os_irq_event(struct mtk_eth *eth, bool tx)
{
	if (tx)
		eth->tx_events++;
	else
		eth->rx_events++;
}

void fe_os_irq_mask(struct mtk_eth *eth, bool tx, u32 offset, u32 bits, bool enable)
{
	/* MT7628 puts both halves in the same word. Serialize by address,
	 * not by direction, so a concurrent RMW cannot lose the other half.
	 */
	spinlock_t *lock = tx || offset == eth->soc->reg_map->tx_irq_mask ?
			   &eth->tx_irq_lock : &eth->rx_irq_lock;
	unsigned long flags;

	spin_lock_irqsave(lock, flags);
	/* Poll completion can race the last close. Check liveness under the
	 * same lock that serializes the final mask write.
	 */
	if (!enable || READ_ONCE(eth->fe_running))
		mtk_m32(eth, bits, enable ? bits : 0, offset);
	spin_unlock_irqrestore(lock, flags);
}

void fe_os_irq_running(struct mtk_eth *eth, bool running)
{
	WRITE_ONCE(eth->fe_running, running);
}

void fe_os_irq_log(struct mtk_eth *eth, bool tx, int done, u32 status, u32 mask)
{
	if (unlikely(netif_msg_intr(eth)))
		dev_info(eth->dev, "done %s %d, intr 0x%08x/0x%x\n",
			 tx ? "tx" : "rx", done, mtk_r32(eth, status), mtk_r32(eth, mask));
}

bool fe_os_irq_complete(struct napi_struct *napi, int done)
{
	return napi_complete_done(napi, done);
}

void fe_os_irq_poll_enter(void) { rcu_read_lock(); }
void fe_os_irq_poll_exit(void) { rcu_read_unlock(); }
void fe_os_irq_drain(void) { synchronize_net(); }

void fe_os_irq_flush_dim(struct mtk_eth *eth, bool tx)
{
	struct dim *dim = tx ? &eth->tx_dim : &eth->rx_dim;

	/* No more samples after napi_disable. Flush instead of abandoning
	 * DIM_APPLY_NEW_PROFILE with the NIC still on the previous profile.
	 * An ordinary reopen does not reinitialize the hardware.
	 */
	flush_work(&dim->work);
	WRITE_ONCE(dim->state, DIM_START_MEASURE);
}

struct mtk_eth *fe_os_irq_dim_owner(struct work_struct *work, bool tx)
{
	struct dim *dim = container_of(work, struct dim, work);

	return tx ? container_of(dim, struct mtk_eth, tx_dim) :
		    container_of(dim, struct mtk_eth, rx_dim);
}

void fe_os_irq_moderation(struct mtk_eth *eth, bool tx, u32 *usec, u32 *packets)
{
	struct dim *dim = tx ? &eth->tx_dim : &eth->rx_dim;
	struct dim_cq_moder profile;

	profile = tx ? net_dim_get_tx_moderation(dim->mode, dim->profile_ix) :
		       net_dim_get_rx_moderation(dim->mode, dim->profile_ix);
	*usec = profile.usec;
	*packets = profile.pkts;
}

void fe_os_irq_dim_lock(struct mtk_eth *eth)
{
	spin_lock_bh(&eth->dim_lock);
}

void fe_os_irq_dim_unlock(struct mtk_eth *eth, bool tx)
{
	struct dim *dim = tx ? &eth->tx_dim : &eth->rx_dim;

	spin_unlock_bh(&eth->dim_lock);
	WRITE_ONCE(dim->state, DIM_START_MEASURE);
}
