/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_PPE_LINUX_H
#define OWRT_PPE_LINUX_H

#include <linux/debugfs.h>
#include <linux/siphash.h>
#include <linux/xarray.h>
#include "../mtk_eth_soc.h"
#include "ppe_abi.h"

struct ppe_linux {
	struct mtk_ppe ppe;
	spinlock_t lock;
	bool closed;
	struct ppe_soc soc;
	struct xarray rules, children;
	void *state;
	dma_addr_t foe_dma, mib_dma;
	hsiphash_key_t salt;
	struct dentry *debug;
};

static inline struct ppe_linux *os(void *ppe)
{
	return container_of((struct mtk_ppe *)ppe, struct ppe_linux, ppe);
}

extern struct mutex ppe_tc_lock;
void ppe_linux_debug(struct mtk_ppe *ppe, int index);
#endif
