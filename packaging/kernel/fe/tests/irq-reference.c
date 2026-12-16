// SPDX-License-Identifier: GPL-2.0-only
/* Stock FE IRQ bodies are appended verbatim by irq-host.sh. */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <assert.h>

typedef uint32_t u32;
struct napi_struct { bool tx; };
struct mtk_reg_map {
	u32 tx_irq_status, tx_irq_mask;
	struct { u32 irq_status, irq_mask; } pdma;
};
struct mtk_soc_data {
	const struct mtk_reg_map *reg_map;
	u32 caps;
	struct { u32 irq_done_mask; } rx;
};
struct mtk_eth {
	const struct mtk_soc_data *soc;
	struct napi_struct rx_napi, tx_napi;
	void *dev;
};

#define container_of(p, type, field) ((type *)((char *)(p) - offsetof(type, field)))
#define MTK_TX_DONE_INT (UINT32_C(1) << 28)
#define MTK_QDMA 1
#define MTK_HAS_CAPS(caps, flag) (((caps) & (flag)) == (flag))
#define unlikely(expr) (expr)
#define netif_msg_intr(...) 0
#define dev_info(...) ((void)0)

enum { TX_STATUS = 3, RX_STATUS = 4, RX_DONE = 1 << 16 };
static const struct mtk_reg_map regmap = {
	.tx_irq_status = TX_STATUS,
	.pdma.irq_status = RX_STATUS,
};
static const struct mtk_soc_data soc = {
	.reg_map = &regmap, .caps = MTK_QDMA, .rx.irq_done_mask = RX_DONE,
};
struct step { int done; bool pending; };
static struct {
	const struct step *steps;
	unsigned used, reads, acks, completions, rearms, stats;
	unsigned budgets;
	bool pending, accept, tx;
} model;

static u32 mtk_r32(struct mtk_eth *eth, u32 offset)
{
	(void)eth;
	model.reads++;
	assert(offset == (model.tx ? TX_STATUS : RX_STATUS));
	return model.pending ? (model.tx ? MTK_TX_DONE_INT : RX_DONE) : 0;
}
static void mtk_w32(struct mtk_eth *eth, u32 value, u32 offset)
{
	(void)eth;
	assert(offset == (model.tx ? TX_STATUS : RX_STATUS));
	assert(value == (model.tx ? MTK_TX_DONE_INT : RX_DONE));
	model.pending = false;
	model.acks++;
}
static int fake_poll(int budget)
{
	const struct step next = model.steps[model.used++];
	model.budgets = model.budgets * 10 + budget;
	model.pending = next.pending;
	return next.done;
}
static int mtk_poll_tx(struct mtk_eth *eth, int budget)
{
	(void)eth;
	assert(model.tx);
	return fake_poll(budget);
}
static int mtk_poll_rx(struct napi_struct *napi, int budget, struct mtk_eth *eth)
{
	(void)napi;
	(void)eth;
	assert(!model.tx);
	return fake_poll(budget);
}
static bool napi_complete_done(struct napi_struct *napi, int done)
{
	(void)done;
	assert(napi->tx == model.tx);
	model.completions++;
	return model.accept;
}
static void mtk_rx_irq_enable(struct mtk_eth *eth, u32 mask)
{
	(void)eth;
	assert(!model.tx && mask == RX_DONE);
	model.rearms++;
}
static void mtk_tx_irq_enable(struct mtk_eth *eth, u32 mask)
{
	(void)eth;
	assert(model.tx && mask == MTK_TX_DONE_INT);
	model.rearms++;
}
static void mtk_handle_status_irq(struct mtk_eth *eth)
{
	(void)eth;
	model.stats++;
}

static int mtk_napi_rx(struct napi_struct *, int);
static int mtk_napi_tx(struct napi_struct *, int);

static void trial(bool tx, bool accept, unsigned budget, const struct step *steps)
{
	struct mtk_eth eth = {.soc = &soc, .rx_napi.tx = false, .tx_napi.tx = true};
	int rc;

	model.used = model.acks = model.budgets = model.reads = model.rearms = model.stats = 0;
	model.completions = 0;
	model.tx = tx;
	model.accept = accept;
	model.pending = false;
	model.steps = steps;
	rc = tx ? mtk_napi_tx(&eth.tx_napi, budget) : mtk_napi_rx(&eth.rx_napi, budget);
	printf("%d %u %u %u %u %u\n", rc, model.used, model.acks, model.budgets,
	       model.completions, model.rearms);
}
int main(void)
{
	const struct step rx_drain[] = {{2, true}, {1, false}};
	const struct step rx_full[] = {{2, true}, {2, true}};
	const struct step tx_pin[] = {{2, true}};
	const struct step tx_missed[] = {{1, false}};

	trial(false, true, 4, rx_drain);
	trial(false, true, 4, rx_full);
	trial(true, true, 8, tx_pin);
	trial(true, false, 8, tx_missed);
	return 0;
}
