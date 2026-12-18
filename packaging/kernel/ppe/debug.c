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

static void emit_line(struct seq_file *m, u16 slot, const struct ppe_line *r)
{
	static const char * const states[] = { "INV", "UNB", "BND", "FIN" };
	static const char * const names[] = {
		"IPv4 5T", "IPv4 3T", "UNKNOWN", "DS-LITE",
		"IPv6 3T", "IPv6 5T", "UNKNOWN", "6RD",
	};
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
}

/* One logical row per seq_file record. A full table must not require
 * buffering the complete dump (or rereading it on each buffer growth).
 * The copy belongs to this open file and never holds an engine lock.
 */
struct ppe_view {
	struct mtk_ppe *ppe;
	struct ppe_line line;
	u16 pending; /* slot + 1 */
	bool bound;
};

static void *view_start(struct seq_file *m, loff_t *pos)
{
	struct ppe_view *v = m->private;

	if (*pos < 0 || *pos >= MTK_PPE_ENTRIES)
		return NULL;
	/* seq_read_iter advances once *before* checking the reader's
	 * remaining space. Keep the unconsumed row over a page boundary. */
	if (v->pending != *pos + 1) {
		*pos = owrt_ppe_next(v->ppe, *pos, v->bound, &v->line);
		v->pending = *pos < MTK_PPE_ENTRIES ? *pos + 1 : 0;
	}
	return v->pending ? pos : NULL;
}

static void *view_next(struct seq_file *m, void *cursor, loff_t *pos)
{
	++*pos;
	return view_start(m, pos);
}

static void view_stop(struct seq_file *m, void *cursor) {}

static int view_show(struct seq_file *m, void *cursor)
{
	struct ppe_view *v = m->private;

	emit_line(m, *(loff_t *)cursor, &v->line);
	if (!seq_has_overflowed(m))
		v->pending = 0;
	return 0;
}

static const struct seq_operations view_ops = {
	.start = view_start, .next = view_next, .stop = view_stop, .show = view_show,
};

static int open_view(struct inode *inode, struct file *file, bool bound)
{
	struct ppe_view *v = __seq_open_private(file, &view_ops, sizeof(*v));

	if (!v)
		return -ENOMEM;
	v->ppe = inode->i_private;
	v->bound = bound;
	return 0;
}

static int entries_open(struct inode *inode, struct file *file)
{
	return open_view(inode, file, false);
}

static int bind_open(struct inode *inode, struct file *file)
{
	return open_view(inode, file, true);
}

static const struct file_operations entries_fops = {
	.owner = THIS_MODULE, .open = entries_open, .read = seq_read,
	.llseek = seq_lseek, .release = seq_release_private,
};
static const struct file_operations bind_fops = {
	.owner = THIS_MODULE, .open = bind_open, .read = seq_read,
	.llseek = seq_lseek, .release = seq_release_private,
};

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
