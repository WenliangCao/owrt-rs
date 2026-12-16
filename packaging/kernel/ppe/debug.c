// SPDX-License-Identifier: GPL-2.0-only
/* Kernel-specific formatting (%pI4h, %pI6, %pM) and debugfs file lifetime. */
#include <net/ipv6.h>
#include "bridge.h"

static void addr(struct seq_file *m, const u32 *words, bool v6, bool ports, u16 port)
{
	if (v6) {
		__be32 ip[4];

		ipv6_addr_cpu_to_be32(ip, words);
		seq_printf(m, "%pI6", ip);
	} else {
		seq_printf(m, "%pI4h", words);
	}
	if (ports)
		seq_printf(m, ":%u", port);
}

int ppe_os_line(void *file, u16 slot, const struct ppe_line *r)
{
	static const char * const states[] = { "INV", "UNB", "BND", "FIN" };
	static const char * const names[] = {
		"IPv4 5T", "IPv4 3T", "UNKNOWN", "DS-LITE",
		"IPv6 3T", "IPv6 5T", "UNKNOWN", "6RD",
	};
	struct seq_file *m = file;
	const char *kind = r->code < ARRAY_SIZE(names) ? names[r->code] : "UNKNOWN";

	seq_printf(m, "%05x %s %7s orig=", slot, states[r->state & 3], kind);
	if (r->known) {
		addr(m, r->src, r->v6, r->have_ports, r->ports >> 16);
		seq_puts(m, "->");
		addr(m, r->dst, r->v6, r->have_ports, r->ports);
	} else {
		seq_puts(m, "(null)->(null)");
	}
	if (r->nat) {
		seq_puts(m, " new=");
		addr(m, r->translated, false, r->have_ports, r->translated[2] >> 16);
		seq_puts(m, "->");
		addr(m, r->translated + 1, false, r->have_ports, r->translated[2]);
	}
	seq_printf(m, " eth=%pM->%pM etype=%04x vlan=%u,%u ib1=%08x ib2=%08x packets=%llu bytes=%llu\n",
		   r->smac, r->dmac, r->etype, r->vlan1, r->vlan2, r->ib1, r->ib2,
		   r->counts.packets, r->counts.bytes);
	return seq_has_overflowed(m);
}

static int entries_show(struct seq_file *m, void *unused)
{
	return owrt_ppe_dump(m->private, m, 0);
}
DEFINE_SHOW_ATTRIBUTE(entries);

static int bind_show(struct seq_file *m, void *unused)
{
	return owrt_ppe_dump(m->private, m, 1);
}
DEFINE_SHOW_ATTRIBUTE(bind);

void ppe_linux_debug(struct mtk_ppe *p, int index)
{
	struct dentry *root;
	char name[8];

	snprintf(name, sizeof(name), "ppe%d", index);
	root = debugfs_create_dir(name, NULL);
	if (IS_ERR_OR_NULL(root))
		return;
	os(p)->debug = root;
	debugfs_create_file("entries", 0444, root, p, &entries_fops);
	debugfs_create_file("bind", 0444, root, p, &bind_fops);
}
