// SPDX-License-Identifier: GPL-2.0-only
/* Narrow guest instruction census. One TCG vCPU, no guest memory reads.
 * Count only PCs near the linked FE; no banking on a host sampling clock.
 */
#include <qemu-plugin.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

QEMU_PLUGIN_EXPORT int qemu_plugin_version = QEMU_PLUGIN_VERSION;
static uint64_t lower;
static uint64_t count[0x40000 / 4];

static void hit(unsigned int cpu, void *data)
{
	if (!cpu)
		++*(uint64_t *)data;
}

static void translate(qemu_plugin_id_t id, struct qemu_plugin_tb *block)
{
	size_t n = qemu_plugin_tb_n_insns(block);

	for (size_t i = 0; i < n; ++i) {
		struct qemu_plugin_insn *insn = qemu_plugin_tb_get_insn(block, i);
		uint64_t delta = qemu_plugin_insn_vaddr(insn) - lower;

		if (!(delta & 3) && delta / 4 < sizeof(count) / sizeof(count[0]))
			qemu_plugin_register_vcpu_insn_exec_cb(insn, hit,
				QEMU_PLUGIN_CB_NO_REGS, &count[delta / 4]);
	}
}

static void finish(qemu_plugin_id_t id, void *data)
{
	char line[80];

	for (size_t i = 0; i < sizeof(count) / sizeof(count[0]); ++i) {
		if (!count[i])
			continue;
		snprintf(line, sizeof(line), "%016" PRIx64 " %" PRIu64 "\n",
			 lower + i * 4, count[i]);
		qemu_plugin_outs(line);
	}
}

QEMU_PLUGIN_EXPORT int qemu_plugin_install(qemu_plugin_id_t id,
					  const qemu_info_t *info, int argc, char **argv)
{
	char *end;

	if (argc != 1 || strcmp(info->target_name, "aarch64") ||
	    !info->system_emulation || info->system.max_vcpus != 1)
		return -1;
	if (strncmp(argv[0], "base=", 5))
		return -1;
	lower = strtoull(argv[0] + 5, &end, 16);
	if (!lower || *end)
		return -1;
	lower -= 0x20000;
	qemu_plugin_register_vcpu_tb_trans_cb(id, translate);
	qemu_plugin_register_atexit_cb(id, finish, NULL);
	return 0;
}
