// SPDX-License-Identifier: GPL-2.0-only
/* Include table.c unchanged except for substitution of Linux declarations.
 * Model per-device reverse devres release and independently check frees.
 */
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef uint64_t dma_addr_t;
typedef unsigned int gfp_t;
struct device;
typedef void (*release_t)(struct device *, void *);
struct resource {
	release_t release;
	void *ptr;
};
struct device {
	struct resource res[5];
	int count, pins, errors, freed;
	bool fail_dma;
};
static bool fail_metadata;
static unsigned int metadata;
static release_t handler;
static unsigned char memory[5][16];

static void *devres_alloc(release_t release, size_t n, gfp_t flags)
{
	assert(!flags);
	if (fail_metadata)
		return NULL;
	handler = release;
	++metadata;
	return malloc(n);
}
static void devres_free(void *res)
{
	assert(metadata > 0);
	--metadata;
	free(res);
}
static void devres_add(struct device *dev, void *p)
{
	assert(dev->count < 5 && handler);
	dev->res[dev->count++] = (struct resource){handler, p};
}
static void devres_for_each_res(struct device *dev, release_t release, void *match,
				void *arg, void (*fn)(struct device *, void *, void *), void *data)
{
	assert(!match && !arg);
	for (int i = dev->count; i--;)
		if (dev->res[i].release == release)
			fn(dev, dev->res[i].ptr, data);
}
static void *dma_alloc_coherent(struct device *dev, size_t bytes, dma_addr_t *dma, gfp_t flags)
{
	assert(!flags && bytes == 16);
	*dma = (dma_addr_t)dev->count << 12; /* address zero is valid */
	return dev->fail_dma ? NULL : memory[dev->count];
}
static void dma_free_coherent(struct device *dev, size_t bytes, void *cpu, dma_addr_t dma)
{
	assert(cpu == memory[dev->count] && bytes == 16 && dma == (dma_addr_t)dev->count << 12);
	++dev->freed;
}
static void get_device(struct device *dev) { ++dev->pins; }
static void dev_crit(struct device *dev, const char *msg) { assert(msg); ++dev->errors; }

#include "table-body.h"

static void unrelated(struct device *dev, void *ptr)
{
	assert(ptr == dev && dev->count == 4);
}

int main(void)
{
	for (int stuck = 0; stuck < 2; ++stuck) {
		struct device dev = {};
		dma_addr_t dma;
		fail_metadata = true;
		assert(!fe_ppe_table_alloc(&dev, 16, &dma, 0));
		fail_metadata = false;
		dev.fail_dma = true;
		assert(!fe_ppe_table_alloc(&dev, 16, &dma, 0));
		assert(!dev.count && !metadata);
		dev.fail_dma = false;
		for (int i = 0; i < 4; ++i)
			assert(fe_ppe_table_alloc(&dev, 16, &dma, 0) == memory[i]);
		dev.res[dev.count++] = (struct resource){ unrelated, &dev };
		if (stuck)
			fe_quarantine_tables(&dev);
		while (dev.count) {
			struct resource *r = &dev.res[--dev.count];
			r->release(&dev, r->ptr);
			if (r->release != unrelated)
				devres_free(r->ptr);
		}
		assert(!metadata && dev.pins == stuck && dev.errors == stuck);
		assert(dev.freed == (stuck ? 0 : 4));
	}
	puts("FE-TABLE-PASS: two allocation failures, normal 4/4, retained 0/4 freed");
}
