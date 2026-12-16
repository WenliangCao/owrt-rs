/* SPDX-License-Identifier: GPL-2.0-only */
struct mtk_eth *fe_os_irq_owner(struct napi_struct *napi, bool tx);
struct napi_struct *fe_os_irq_napi(struct mtk_eth *eth, bool tx);
void fe_os_irq_event(struct mtk_eth *eth, bool tx);
void fe_os_irq_mask(struct mtk_eth *eth, bool tx, u32 offset, u32 bits, bool enable);
void fe_os_irq_running(struct mtk_eth *eth, bool running);
void fe_os_irq_log(struct mtk_eth *eth, bool tx, int done, u32 status, u32 mask);
bool fe_os_irq_complete(struct napi_struct *napi, int done);
void fe_os_irq_poll_enter(void);
void fe_os_irq_poll_exit(void);
void fe_os_irq_drain(void);
void fe_os_irq_cancel_dim(struct mtk_eth *eth, bool tx);
struct mtk_eth *fe_os_irq_dim_owner(struct work_struct *work, bool tx);
void fe_os_irq_moderation(struct mtk_eth *eth, bool tx, u32 *usec, u32 *packets);
void fe_os_irq_dim_lock(struct mtk_eth *eth);
void fe_os_irq_dim_unlock(struct mtk_eth *eth, bool tx);
