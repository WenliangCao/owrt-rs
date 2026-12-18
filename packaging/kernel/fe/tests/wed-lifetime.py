#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Exercise the stock-WED FE flow functions from the staged kernel C."""
import subprocess
import sys
from pathlib import Path
import tempfile

source = Path(sys.argv[1]).read_text()
actions = source[source.index("int mtk_wed_flow_add(int index)"):
                 source.index("static int\nmtk_wed_setup_tc_block_cb")]
retire = source[source.index("\tfe_wed_lease[hw->index] = 0;"):
                source.index("\tmtk_wed_deinit(dev);", source.index("\tfe_wed_lease[hw->index] = 0;"))]
stub = r'''
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#define U32_MAX UINT32_MAX
#define ARRAY_SIZE(a) (sizeof(a) / sizeof(a[0]))
struct mtk_wed_device {
	struct {
		int (*offload_enable)(struct mtk_wed_device *);
		void (*offload_disable)(struct mtk_wed_device *);
	} wlan;
	int enables, disables, status;
};
struct mtk_wed_hw { struct mtk_wed_device *wed_dev; unsigned num_flows; int index; };
static struct mtk_wed_hw *hw_list[2], *fe_wed_transition;
static int fe_wed_lease[2], hw_lock;
static void mutex_lock(int *lock) { assert(!(*lock)++); }
static void mutex_unlock(int *lock) { assert((*lock)-- == 1); }
static void mtk_wed_set_ext_int(struct mtk_wed_device *dev, bool en) { assert(dev && en && hw_lock); }
static int enable(struct mtk_wed_device *dev) { assert(hw_lock); dev->enables++; return dev->status; }
static void disable(struct mtk_wed_device *dev) { assert(hw_lock); dev->disables++; }
'''
cases = r'''
int main(void) {
	struct mtk_wed_device a = { .wlan = {enable, disable} };
	struct mtk_wed_device b = { .wlan = {enable, disable} };
	struct mtk_wed_hw slot = { &a, 0, 0 };
	assert(mtk_wed_flow_add(-1) == -ENODEV);
	assert(mtk_wed_flow_add(2) == -ENODEV);
	assert(mtk_wed_flow_add(0) == -ENODEV);
	hw_list[0] = &slot;
	fe_wed_lease[0] = 4;
	assert(mtk_wed_flow_add(0) == 4);
	assert(mtk_wed_flow_add(0) == 4);
	assert(slot.num_flows == 2 && a.enables == 1);
	retire_client(&slot, &a);
	fe_wed_transition = &slot;
	assert(mtk_wed_flow_add(0) == -ENODEV);
	mtk_wed_flow_remove(4);
	assert(slot.num_flows == 0 && a.disables == 1);
	slot.wed_dev = &b;
	fe_wed_transition = NULL;
	fe_wed_lease[0] = 8;
	assert(mtk_wed_flow_add(0) == 8);
	mtk_wed_flow_remove(4);
	assert(slot.num_flows == 1 && b.disables == 0);
	mtk_wed_flow_remove(8);
	mtk_wed_flow_remove(8);
	assert(slot.num_flows == 0 && b.enables == 1 && b.disables == 1);
	b.status = 1;
	assert(mtk_wed_flow_add(0) == -ETIMEDOUT && slot.num_flows == 0);
	b.status = -EIO;
	assert(mtk_wed_flow_add(0) == -EIO && slot.num_flows == 0);
	slot.num_flows = U32_MAX;
	assert(mtk_wed_flow_add(0) == -EOVERFLOW && slot.num_flows == U32_MAX);
	slot.num_flows = 0;
	b.wlan.offload_enable = NULL;
	assert(mtk_wed_flow_add(0) == 8 && slot.num_flows == 0);
	mtk_wed_flow_remove(8);
	assert(b.disables == 1);
}
'''
# Compile only user-space harness with substitute Linux primitive dependencies.
with tempfile.TemporaryDirectory() as tmp:
    c = Path(tmp) / "test.c"
    binary = c.with_suffix("")
    c.write_text(stub + actions +
                 "static void retire_client(struct mtk_wed_hw *hw, struct mtk_wed_device *dev) {\n"
                 "mutex_lock(&hw_lock);\n" + retire + "mutex_unlock(&hw_lock);\n}\n" + cases)
    subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-O2",
                    str(c), "-o", str(binary)], check=True)
    subprocess.run([str(binary)], check=True)
print("WED generation: detach/late release, next binding, exactly-once disable, errors, overflow, missing callback pass")
