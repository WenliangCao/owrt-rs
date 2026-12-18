// SPDX-License-Identifier: GPL-2.0-only
/* Linux devres implementation for the FE/PPE ownership boundary. No flow
 * policy, allocation sizes, reset decisions or register logic live here.
 */
#include "fe.h"
#include "table.h"

struct fe_table {
	void *cpu;
	dma_addr_t dma;
	size_t bytes;
	bool retained;
};

static void fe_release_table(struct device *dev, void *res)
{
	struct fe_table *table = res;

	if (!table->retained)
		dma_free_coherent(dev, table->bytes, table->cpu, table->dma);
}

void *fe_ppe_table_alloc(struct device *dev, size_t bytes,
			 dma_addr_t *addr, gfp_t gfp)
{
	struct fe_table *table;

	table = devres_alloc(fe_release_table, sizeof(*table), gfp);
	if (!table)
		return NULL;
	table->cpu = dma_alloc_coherent(dev, bytes, addr, gfp);
	if (!table->cpu) {
		devres_free(table);
		return NULL;
	}
	table->dma = *addr;
	table->bytes = bytes;
	table->retained = false;
	devres_add(dev, table);
	return table->cpu;
}

static void fe_hold_table(struct device *dev, void *res, void *unused)
{
	struct fe_table *table = res;

	/* devres_for_each_res holds devres_lock: no sleeping or allocation. */
	table->retained = true;
}

void fe_quarantine_tables(struct device *dev)
{
	/* Unbind is not vetoable. Keep one provider reference and every
	 * table mapping until power cycle; never free memory still targeted by
	 * a stuck engine. This is an emergency leak, not a recovery success.
	 */
	get_device(dev);
	devres_for_each_res(dev, fe_release_table, NULL, NULL, fe_hold_table, NULL);
	dev_crit(dev, "PPE did not quiesce after reset; retaining tables until power cycle\n");
}
