/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_FE_TABLE_H
#define OWRT_FE_TABLE_H
#include <linux/dma-mapping.h>

void *fe_ppe_table_alloc(struct device *dev, size_t bytes,
			 dma_addr_t *addr, gfp_t gfp);

/* Forced into exactly the selected PPE allocation TU. Neither provider
 * explicitly frees its device-managed FOE/MIB allocations. Preserve normal
 * devres lifetime, including partial probe unwind, but allow a failed final
 * stop to quarantine the active mappings instead of returning them to RAM.
 */
#ifdef FE_PPE_TABLE_OWNER
#define dmam_alloc_coherent fe_ppe_table_alloc
#endif
#endif
