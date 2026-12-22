// SPDX-License-Identifier: GPL-2.0-only
/* Differential replay of the exact selected C and Rust callers. We test
 * bytes, returned deltas and ordering, not a checksum over a second model. */
#include "lab.h"
#include <linux/uio.h>
#include <linux/kthread.h>
#include <linux/vmalloc.h>
#include "mtk_eth_soc.h"
#include "mtk_ppe_regs.h"

#define REQUIRE(condition) do { if (!(condition)) { \
	pr_err("PPE-LAB FAIL v%u case=%u line=%d: %s\n", version, serial, \
	       __LINE__, #condition); return -EINVAL; } } while (0)
#define KEY(field, id) do { \
	dissector.used_keys |= BIT_ULL(FLOW_DISSECTOR_KEY_##id); \
	dissector.offset[FLOW_DISSECTOR_KEY_##id] = offsetof(struct keys, field); \
} while (0)

struct keys {
	struct flow_dissector_key_control ctrl;
	struct flow_dissector_key_meta meta;
	struct flow_dissector_key_basic basic;
	struct flow_dissector_key_eth_addrs eth;
	struct flow_dissector_key_ipv4_addrs v4;
	struct flow_dissector_key_ipv6_addrs v6;
	struct flow_dissector_key_ports ports;
	struct flow_dissector_key_vlan vlan;
};

#define ACTIONS 14
static struct keys key, mask;
static struct flow_dissector dissector;
static struct flow_rule *rule;
static struct mtk_foe_entry learned;
static struct sk_buff *skb;
static unsigned int serial, version, stride, count, lines, writes, stats, failures, recycled;
static const u8 mac[12] = { 2, 1, 2, 3, 4, 5, 6, 6, 7, 8, 9, 10 };
static char a_buf[2048], b_buf[2048];

static void build(u32 seed, int family, bool ipv6, int tags)
{
	struct flow_action_entry *a = rule->action.entries;
	bool udp = seed & 1;
	u32 type = ipv6 ? MTK_PPE_PKT_TYPE_IPV6_ROUTE_5T : MTK_PPE_PKT_TYPE_IPV4_HNAPT;
	u8 *frame;
	int i, n = 0;
	u16 vid = 1 + seed % 4094;

	memset(&key, 0, sizeof(key));
	memset(&mask, 0, sizeof(mask));
	memset(&dissector, 0, sizeof(dissector));
	memset(&learned, 0, sizeof(learned));
	rule->match = (struct flow_match) { .dissector = &dissector, .key = &key, .mask = &mask };
	rule->action.num_entries = ACTIONS;
	memset(a, 0, sizeof(*a) * ACTIONS);
	KEY(ctrl, CONTROL);
	KEY(meta, META);
	KEY(basic, BASIC);
	key.basic.ip_proto = udp ? IPPROTO_UDP : IPPROTO_TCP;
	key.ports.src = htons(1000 + (seed % 61000));
	key.ports.dst = htons(443 + (seed & 31));
	key.v4.src = htonl(0x0a000000 | (seed & 0x00ffffff));
	key.v4.dst = htonl(0xc0000201 + (seed >> 24));
	for (i = 0; i < 4; i++) {
		key.v6.src.s6_addr32[i] = htonl(0x20010db8 + seed + i * 0x420f0013u);
		key.v6.dst.s6_addr32[i] = htonl(0x20010000 - seed + i * 0xc018a901u);
	}
	if (!family) {
		KEY(eth, ETH_ADDRS);
		memcpy(key.eth.dst, mac, ETH_ALEN);
		memcpy(key.eth.src, mac + ETH_ALEN, ETH_ALEN);
		if (seed & 4) {
			KEY(vlan, VLAN);
			key.vlan.vlan_tpid = htons(ETH_P_8021Q);
			key.vlan.vlan_id = vid;
		}
	} else {
		KEY(ports, PORTS);
		if (family == 4) {
			key.ctrl.addr_type = FLOW_DISSECTOR_KEY_IPV4_ADDRS;
			KEY(v4, IPV4_ADDRS);
		} else {
			key.ctrl.addr_type = FLOW_DISSECTOR_KEY_IPV6_ADDRS;
			KEY(v6, IPV6_ADDRS);
		}
		for (i = 0; i < 3; i++) {
			a[n].id = FLOW_ACTION_MANGLE;
			a[n].mangle.htype = FLOW_ACT_MANGLE_HDR_TYPE_ETH;
			a[n].mangle.offset = i * 4;
			memcpy(&a[n++].mangle.val, mac + i * 4, 4);
		}
		if (family == 4) {
			a[n].id = FLOW_ACTION_MANGLE;
			a[n].mangle.htype = FLOW_ACT_MANGLE_HDR_TYPE_IP4;
			a[n].mangle.offset = seed & 8 ? 12 : 16;
			a[n++].mangle.val = htonl(0xc6336407 + seed);
			a[n].id = FLOW_ACTION_MANGLE;
			a[n].mangle.htype = udp ? FLOW_ACT_MANGLE_HDR_TYPE_UDP : FLOW_ACT_MANGLE_HDR_TYPE_TCP;
			a[n].mangle.mask = seed & 8 ? 0xffff0000 : 0xffff;
			a[n].mangle.offset = (seed & 24) == 16 ? 2 : 0;
			a[n++].mangle.val = htonl(0x333301bb ^ seed);
			a[n++].id = FLOW_ACTION_CSUM;
		}
	}
	a[n++].id = FLOW_ACTION_VLAN_POP;
	if (tags & 1) {
		a[n].id = FLOW_ACTION_PPPOE_PUSH;
		a[n++].pppoe.sid = (u16)(seed | 1);
	}
	for (i = 0; i < (tags >> 1); i++) {
		a[n].id = FLOW_ACTION_VLAN_PUSH;
		a[n].vlan.proto = htons(ETH_P_8021Q);
		a[n++].vlan.vid = 1 + (vid + i) % 4094;
	}
	a[n++].id = FLOW_ACTION_REDIRECT;
	BUG_ON(n > ACTIONS);
	rule->action.num_entries = n;
	learned.ib1 = BIT(28) | (udp ? BIT(30) : 0) |
		(type << (version == 1 ? 25 : 23)) | (seed & 0x0000ffff);
	if (ipv6) {
		for (i = 0; i < 4; i++) {
			learned.ipv6.src_ip[i] = ntohl(key.v6.src.s6_addr32[i]);
			learned.ipv6.dest_ip[i] = ntohl(key.v6.dst.s6_addr32[i]);
		}
		learned.ipv6.src_port = ntohs(key.ports.src);
		learned.ipv6.dest_port = ntohs(key.ports.dst);
	} else {
		learned.ipv4.orig.src_ip = ntohl(key.v4.src);
		learned.ipv4.orig.dest_ip = ntohl(key.v4.dst);
		learned.ipv4.orig.src_port = ntohs(key.ports.src);
		learned.ipv4.orig.dest_port = ntohs(key.ports.dst);
	}
	frame = skb_mac_header(skb);
	memcpy(frame, mac, sizeof(mac));
	skb->protocol = key.vlan.vlan_tpid ?: htons(ipv6 ? ETH_P_IPV6 : ETH_P_IP);
	put_unaligned_be16(ntohs(skb->protocol), frame + 12);
	put_unaligned_be16(0xa000 | vid, frame + 14);
}

static int command(struct lab *l, int n, u64 cookie, int op, int out,
		   struct flow_stats *delta)
{
	struct flow_cls_offload f = { .command = op, .cookie = cookie, .rule = rule };
	int rc;

	rule->action.entries[rule->action.num_entries - 1].dev = l->dev[out];
	rc = l->tc(&f, n);
	if (delta)
		*delta = f.stats;
	return rc;
}

static int both(int n, u64 cookie, int op, int out, int expected)
{
	int a = command(&c_lab, n, cookie, op, out, NULL);
	int b = command(&rust_lab, n, cookie, op, out, NULL);

	if (a != b || a != expected)
		pr_err("PPE-LAB command %d: C=%d Rust=%d expected=%d\n", op, a, b, expected);
	REQUIRE(a == b && a == expected);
	return 0;
}

static int sample(int n, u64 cookie, u64 bytes, u64 packets)
{
	struct flow_stats a, b;
	unsigned long before = jiffies;
	int err;

	err = command(&c_lab, n, cookie, FLOW_CLS_STATS, 0, &a);
	REQUIRE(!err);
	err = command(&rust_lab, n, cookie, FLOW_CLS_STATS, 0, &b);
	REQUIRE(!err);
	if (a.bytes != b.bytes || a.pkts != b.pkts || a.bytes != bytes || a.pkts != packets)
		pr_err("PPE-LAB count C=%llu/%llu Rust=%llu/%llu expected=%llu/%llu\n",
		       a.bytes, a.pkts, b.bytes, b.pkts, bytes, packets);
	REQUIRE(a.bytes == b.bytes && a.pkts == b.pkts && a.bytes == bytes && a.pkts == packets);
	REQUIRE(b.lastused - a.lastused <= jiffies - before);
	stats++;
	return 0;
}

static int dump(int n, bool bound)
{
	struct seq_file a = { .buf = a_buf, .size = sizeof(a_buf) };
	struct seq_file b = { .buf = b_buf, .size = sizeof(b_buf) };

	REQUIRE(!c_lab.dump(n, &a, bound));
	REQUIRE(!rust_lab.dump(n, &b, bound));
	REQUIRE(a.count && a.count < a.size && b.count < b.size);
	/* C carries the previous owner's slot counters into a subsequent
	 * UNB debug line. These must not be attributed to an unowned way. */
	if (!bound && (a.count != b.count || memcmp(a.buf, b.buf, a.count))) {
		const char *suffix = " packets=0 bytes=0\n";
		char *end;

		a.buf[a.count] = b.buf[b.count] = 0;
		end = strstr(a.buf, " packets=");
		REQUIRE(end && strstr(a.buf, " UNB ") && strstr(b.buf, " UNB "));
		REQUIRE(!memcmp(a.buf, b.buf, end - a.buf));
		REQUIRE(!strcmp(b.buf + (end - a.buf), suffix));
		recycled++;
		return 0;
	}
	if (a.count != b.count || memcmp(a.buf, b.buf, a.count))
		pr_err("PPE-LAB debug C=%.*s Rust=%.*s", (int)a.count, a.buf, (int)b.count, b.buf);
	REQUIRE(a.count == b.count && !memcmp(a.buf, b.buf, a.count));
	lines++;
	return 0;
}

static int lifecycle(int n, enum operation op, int mtu)
{
	struct registers *a = &c_lab.regs[n], *b = &rust_lab.regs[n];
	int i;

	a->writes = b->writes = 0;
	REQUIRE(!c_lab.life(n, op, mtu));
	REQUIRE(!rust_lab.life(n, op, mtu));
	REQUIRE(a->writes && a->writes <= ARRAY_SIZE(a->log) && a->writes == b->writes);
	for (i = 0; i < a->writes; i++) {
		if (memcmp(&a->log[i], &b->log[i], sizeof(a->log[i])))
			pr_err("PPE-LAB op=%u write=%d C=%x:%08x Rust=%x:%08x\n",
			       op, i, a->log[i].offset, a->log[i].data,
			       b->log[i].offset, b->log[i].data);
		REQUIRE(a->log[i].offset == b->log[i].offset && a->log[i].data == b->log[i].data);
	}
	writes += a->writes;
	return 0;
}

static u32 *slot(struct lab *l, int n, unsigned int id)
{
	return l->foe[n] + id * stride;
}

static int exercise(u32 seed, int n, int family, bool v6, int tags, int path)
{
	unsigned int index, i;
	u32 *a, *b;
	u64 cookie = 0xa5a5a5a500000000ULL | seed;
	int out = (seed >> 10) % (version == 1 ? 2 : 3);
	bool debug = !(serial % 31);

	build(seed, family, v6, tags);
	c_lab.now = rust_lab.now = seed;
	c_lab.wifi = rust_lab.wifi = path == 1 ? (seed >> 2) % (version == 1 ? 2 : 3) : -1;
	c_lab.dsa = rust_lab.dsa = path == 2 ? seed % 6 : -1;
	c_lab.wcid = rust_lab.wcid = seed;
	c_lab.queue = rust_lab.queue = seed >> 7;
	c_lab.bss = rust_lab.bss = seed >> 12;
	c_lab.amsdu = rust_lab.amsdu = seed & 1;
	REQUIRE(!both(n, cookie, FLOW_CLS_REPLACE, out, 0));
	REQUIRE(!both(0, cookie, FLOW_CLS_REPLACE, out, -EEXIST));
	index = c_lab.hash(&learned) + (seed & (version == 1 ? 1 : 3));
	a = slot(&c_lab, n, index);
	b = slot(&rust_lab, n, index);
	memcpy(a, &learned, stride);
	memcpy(b, &learned, stride);
	if (debug)
		REQUIRE(!dump(n, false));
	c_lab.rx(n, skb, index, 0);
	rust_lab.rx(n, skb, index, 0);
	if (FIELD_GET(MTK_FOE_IB1_STATE, *a) != MTK_FOE_STATE_BIND || memcmp(a, b, stride)) {
		pr_err("PPE-LAB kind=%d v6=%d tags=%d path=%d slot=%u seed=%x\n",
		       family, v6, tags, path, index, seed);
		for (i = 0; i < stride / 4; i++)
			if (a[i] != b[i])
				pr_err("PPE-LAB word=%u C=%08x Rust=%08x\n", i, a[i], b[i]);
	}
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *a) == MTK_FOE_STATE_BIND);
	REQUIRE(!memcmp(a, b, stride));
	c_lab.regs[n].values[0] = rust_lab.regs[n].values[0] = seed;
	c_lab.regs[n].values[1] = rust_lab.regs[n].values[1] = 0x00aa1234;
	c_lab.regs[n].values[2] = rust_lab.regs[n].values[2] = 0x00010203;
	c_lab.regs[n].values[3] = rust_lab.regs[n].values[3] = 0x76543210;
	if (debug)
		REQUIRE(!dump(n, true));
	c_lab.now = rust_lab.now = seed + 3;
	REQUIRE(!sample(n, cookie, (version == 3 ? 0x00aa123400000000ULL :
				    0x123400000000ULL) | seed, version == 3 ?
				    0x7654321000010203ULL : 0x1020300aaULL));
	REQUIRE(!sample(n, cookie, 0, 0));
	REQUIRE(!both(0, cookie, FLOW_CLS_DESTROY, out, 0));
	REQUIRE(!both(0, cookie, FLOW_CLS_DESTROY, out, -ENOENT));
	REQUIRE(!both(0, cookie, FLOW_CLS_STATS, out, -ENOENT));
	REQUIRE(!memcmp(a, b, stride));
	REQUIRE(!(*a & MTK_FOE_IB1_STATE));
	for (i = 0; i < 3; i++)
		REQUIRE(!c_lab.acquired[i] && !rust_lab.acquired[i]);
	count++;
	return 0;
}

static int negative(void)
{
	int i;

	for (i = 0; i < 11; i++) {
		int expected = -EOPNOTSUPP;

		build(23, i == 8 ? 0 : 4, false, i == 9 ? 5 : 0);
		c_lab.wifi = rust_lab.wifi = -1;
		c_lab.dsa = rust_lab.dsa = -1;
		switch (i) {
		case 0: dissector.used_keys &= ~BIT_ULL(FLOW_DISSECTOR_KEY_META); break;
		case 1: dissector.used_keys &= ~BIT_ULL(FLOW_DISSECTOR_KEY_CONTROL); break;
		case 2: dissector.used_keys &= ~BIT_ULL(FLOW_DISSECTOR_KEY_BASIC); break;
		case 3: dissector.used_keys &= ~BIT_ULL(FLOW_DISSECTOR_KEY_PORTS); break;
		case 4: key.ctrl.addr_type = 0x7fff; break;
		case 5: rule->action.entries[0].id = FLOW_ACTION_DROP; break;
		case 6: rule->action.entries[3].mangle.offset = 15; expected = -EINVAL; break;
		case 7: rule->action.entries[4].mangle.offset = 3; expected = -EINVAL; break;
		case 8: key.vlan.vlan_tpid = htons(ETH_P_8021AD); break;
		case 9: break; /* 2 VLAN pushes plus PPPoE */
		case 10:
			c_lab.wifi = rust_lab.wifi = 1;
			c_lab.fault = rust_lab.fault = 1;
			expected = -ENODEV;
			break;
		}
		REQUIRE(!both(0, 1, FLOW_CLS_REPLACE, 0, expected));
		REQUIRE(!both(0, 1, FLOW_CLS_DESTROY, 0, -ENOENT));
		c_lab.fault = rust_lab.fault = 0;
		failures++;
	}
	return 0;
}

/* Real Linux seq_file buffer growth, cursor restarts and short reads.
 * Only inode->i_private and the file handles are fixtures. */
static ssize_t stream_read(struct file *f, char *buf, size_t count)
{
	struct kvec vec = { .iov_base = buf, .iov_len = count };
	struct iov_iter iter;
	struct kiocb io;
	ssize_t ret;

	init_sync_kiocb(&io, f);
	io.ki_pos = f->f_pos;
	iov_iter_kvec(&iter, ITER_DEST, &vec, 1, count);
	ret = seq_read_iter(&io, &iter);
	f->f_pos = io.ki_pos;
	return ret;
}

static int stream_table(void)
{
	struct handle { struct inode inode; struct file file; };
	struct handle *h = kcalloc(2, sizeof(*h), GFP_KERNEL);
	const size_t cap = 384 * MTK_PPE_ENTRIES;
	char *expected = vmalloc(cap), *buf = kmalloc(PAGE_SIZE, GFP_KERNEL);
	struct lab *sides[] = { &c_lab, &rust_lab };
	size_t bytes = 0, sizes[2] = {};
	unsigned int reads[2] = {};
	int rc = -ENOMEM, i;

	if (!h || !expected || !buf)
		goto out;
	for (i = 0; i < 2; i++) {
		struct file *f = &h[i].file;
		struct lab *l = sides[i];
		size_t pos = 0;
		ssize_t n;

		rc = l->open_bind(&h[i].inode, f);
		if (rc)
			goto out;
		rc = -EINVAL;
		reads[i] = l->regs[0].reads;
		while ((n = stream_read(f, buf, PAGE_SIZE - 3)) > 0) {
			if (n > cap - pos)
				goto close;
			if (!i)
				memcpy(expected + pos, buf, n);
			else if (n > bytes - pos || memcmp(expected + pos, buf, n))
				goto close;
			pos += n;
			cond_resched();
		}
		if (n || (i && pos != bytes) || pos < 128 * MTK_PPE_ENTRIES)
			goto close;
		bytes = pos;
		reads[i] = l->regs[0].reads - reads[i];
		sizes[i] = ((struct seq_file *)f->private_data)->size;
		if (seq_lseek(f, 0, SEEK_SET) || stream_read(f, buf, 127) != 127 ||
		    memcmp(expected, buf, 127))
			goto close;
		rc = 0;
close:
		f->f_op->release(&h[i].inode, f);
		if (rc)
			goto out;
	}
	pr_info("PPE-LAB seq bytes=%zu buffer-C=%zu buffer-Rust=%zu MIB-C=%u MIB-Rust=%u\n",
		bytes, sizes[0], sizes[1], reads[0], reads[1]);
	if (sizes[1] > PAGE_SIZE || reads[1] != MTK_PPE_ENTRIES)
		rc = -EINVAL;
out:
	kfree(buf);
	vfree(expected);
	kfree(h);
	return rc;
}

static int empty_table(void)
{
	struct lab *l = &rust_lab;
	struct seq_file m = { .buf = b_buf, .size = sizeof(b_buf) };
	u32 locks = l->locks;

	REQUIRE(!l->dump(0, &m, false) && !m.count);
	REQUIRE(l->locks - locks == MTK_PPE_ENTRIES / 64);
	pr_info("PPE-LAB empty-scan-locks=%u\n", l->locks - locks);
	return 0;
}

/* A peer in a four-way set is not a stale child. Use C's own hash to
 * find a real population of the complete table, then destroy all cookies.
 * The fake hardware does not age or overwrite a way behind either driver. */
static u8 population[MTK_PPE_ENTRIES / 4];
static int collisions(void)
{
	u32 seed = 0x7981cafe, tries, i, used = 0, left = 0;
	u32 rows = rust_lab.reclaim, children = rust_lab.atomic;

	c_lab.wifi = rust_lab.wifi = c_lab.dsa = rust_lab.dsa = -1;
	memset(population, 0, sizeof(population));
	for (tries = 0; used != MTK_PPE_ENTRIES && tries < 500000; tries++) {
		u32 *a, *b;
		u16 base, id;

		seed = seed * 1664525u + 1013904223u;
		build(seed, 4, false, 0);
		base = c_lab.hash(&learned);
		REQUIRE(!(base & 3));
		if (population[base / 4] == 4)
			continue;
		id = base + population[base / 4]++;
		a = slot(&c_lab, 0, id);
		b = slot(&rust_lab, 0, id);
		REQUIRE(!both(0, id + 1, FLOW_CLS_REPLACE, 0, 0));
		memcpy(a, &learned, stride);
		memcpy(b, &learned, stride);
		c_lab.rx(0, skb, id, 0);
		rust_lab.rx(0, skb, id, 0);
		REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *a) == MTK_FOE_STATE_BIND);
		REQUIRE(!memcmp(a, b, stride));
		used++;
		if (is_power_of_2(used) && used >= 1024) {
			c_lab.usage(0);
			rust_lab.usage(0);
		}
		if (!(used & 63))
			cond_resched();
	}
	REQUIRE(used == MTK_PPE_ENTRIES);
	REQUIRE(!stream_table());
	REQUIRE(rust_lab.reclaim - rows == used && rust_lab.atomic == children);
	/* Saturated hardware must not impose a new software admission cap. */
	for (i = 1; i <= 64; i++)
		REQUIRE(!both(0, used + i, FLOW_CLS_REPLACE, 0, 0));
	for (i = 1; i <= 64; i++)
		REQUIRE(!both(0, used + i, FLOW_CLS_DESTROY, 0, 0));
	for (i = 0; i < used; i++) {
		REQUIRE(!both(0, i + 1, FLOW_CLS_DESTROY, 0, 0));
		REQUIRE(!(*slot(&rust_lab, 0, i) & MTK_FOE_IB1_STATE));
		if (*slot(&c_lab, 0, i) & MTK_FOE_IB1_STATE)
			left++;
		if (!(i & 63))
			cond_resched();
	}
	REQUIRE(left == 3 * used / 4);
	pr_info("PPE-LAB ways=%u tries=%u after-destroy C=%u Rust=0\n", used, tries, left);
	REQUIRE(!lifecycle(0, STOP, 0) && !lifecycle(0, START, 0));
	return 0;
}

static int stale_counter(void)
{
	struct flow_stats a, b;
	u32 id, *p, *q;

	build(0x65101234, 4, false, 0);
	id = c_lab.hash(&learned);
	p = slot(&c_lab, 0, id);
	q = slot(&rust_lab, 0, id);
	memcpy(p, &learned, stride);
	memcpy(q, &learned, stride);
	REQUIRE(!both(0, 19, FLOW_CLS_REPLACE, 1, 0));
	c_lab.rx(0, skb, id, 0);
	rust_lab.rx(0, skb, id, 0);
	c_lab.regs[0].values[0] = rust_lab.regs[0].values[0] = 1234;
	REQUIRE(!sample(0, 19, 1234, 0));
	*p = *q = 0;
	REQUIRE(!sample(0, 19, 0, 0));
	REQUIRE(!command(&c_lab, 0, 19, FLOW_CLS_STATS, 0, &a));
	REQUIRE(!command(&rust_lab, 0, 19, FLOW_CLS_STATS, 0, &b));
	REQUIRE(a.bytes == 1234 && b.bytes == 0);
	REQUIRE(!both(0, 19, FLOW_CLS_DESTROY, 1, 0));
	pr_info("PPE-LAB repeated-expiry delta C=%llu Rust=%llu\n", a.bytes, b.bytes);
	return 0;
}

/* Distinct cookies can carry the same tuple. Removing the oldest first
 * exposes quadratic walks that a random-key load test would conceal. */
static int duplicates(void)
{
	const u32 total = 1024;
	u32 i, id, *a, *b, before, loads;

	build(0x56781234, 4, false, 0);
	id = c_lab.hash(&learned);
	a = slot(&c_lab, 0, id);
	b = slot(&rust_lab, 0, id);
	for (i = 1; i <= total; i++)
		REQUIRE(!both(0, i, FLOW_CLS_REPLACE, i & 1, 0));
	memcpy(a, &learned, stride);
	memcpy(b, &learned, stride);
	c_lab.rx(0, skb, id, 0);
	rust_lab.rx(0, skb, id, 0);
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *a) == MTK_FOE_STATE_BIND);
	REQUIRE(!memcmp(a, b, stride));
	before = rust_lab.loads;
	for (i = 1; i < total; i++)
		REQUIRE(!both(0, i, FLOW_CLS_DESTROY, i & 1, 0));
	loads = rust_lab.loads - before;
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *a) == MTK_FOE_STATE_BIND);
	REQUIRE(!memcmp(a, b, stride));
	c_lab.regs[0].values[0] = rust_lab.regs[0].values[0] = 123;
	REQUIRE(!sample(0, total, 123, 0));
	REQUIRE(!both(0, total, FLOW_CLS_DESTROY, 0, 0));
	REQUIRE(!(*a & MTK_FOE_IB1_STATE) && !memcmp(a, b, stride));
	pr_info("PPE-LAB duplicates=%u oldest-first-loads=%u software-rules=16448\n",
		total, loads);
	REQUIRE(loads < 16 * total);
	return 0;
}

/* These are learned bridge children, NOT new tunnel TC actions. Exercise
 * all supported hardware decoders with nonzero reserved words. */
static int learned_types(void)
{
	static const u8 types[] = {
		MTK_PPE_PKT_TYPE_IPV4_HNAPT, MTK_PPE_PKT_TYPE_IPV4_ROUTE,
		MTK_PPE_PKT_TYPE_IPV4_DSLITE, MTK_PPE_PKT_TYPE_IPV6_ROUTE_3T,
		MTK_PPE_PKT_TYPE_IPV6_ROUTE_5T, MTK_PPE_PKT_TYPE_IPV6_6RD,
	};
	unsigned int shift = version == 1 ? 25 : 23;
	int i, j;

	c_lab.wifi = rust_lab.wifi = c_lab.dsa = rust_lab.dsa = -1;
	for (i = 0; i < ARRAY_SIZE(types); i++) {
		u32 *a = slot(&c_lab, 0, 123), *b = slot(&rust_lab, 0, 123);
		u32 *words = (u32 *)&learned;

		build(0x77990011 + i, 0, types[i] >= 4, i % 4);
		words[0] = (words[0] & ~GENMASK(27, shift)) | (types[i] << shift);
		for (j = types[i] >= 4 ? 10 : 4; j < stride / 4; j++)
			words[j] = 0xa53aff00 + j;
		REQUIRE(!both(0, 68, FLOW_CLS_REPLACE, 0, 0));
		memcpy(a, &learned, stride);
		memcpy(b, &learned, stride);
		c_lab.rx(0, skb, 123, 0);
		rust_lab.rx(0, skb, 123, 0);
		REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *a) == MTK_FOE_STATE_BIND);
		REQUIRE(!memcmp(a, b, stride));
		REQUIRE(!dump(0, true));
		REQUIRE(!both(0, 68, FLOW_CLS_DESTROY, 0, 0));
		REQUIRE(!(*a & MTK_FOE_IB1_STATE) && !memcmp(a, b, stride));
		count++;
	}
	return 0;
}

static int late_reuse(void)
{
	struct lab *l = &rust_lab;
	int family, f;

	for (family = 0; family <= 4; family += 4) {
		u32 id, *p;

		build(0x798123, family, false, 1);
		id = c_lab.hash(&learned);
		p = slot(l, 0, id);
		REQUIRE(!command(l, 0, 69, FLOW_CLS_REPLACE, 0, NULL));
		for (f = 3; f <= 5; f++) {
			memcpy(p, &learned, stride);
			l->fault = f;
			l->rx(0, skb, id, 0);
			REQUIRE(!l->fault);
			REQUIRE(*p == (f == 5 ? 0 : learned.ib1 | (f == 4 ? MTK_FOE_IB1_STATIC : 0)));
			REQUIRE(p[1] == (learned.ipv4.orig.src_ip ^ (f == 3 ? 0x80000000 : 0)));
		}
		/* A failed revalidation cannot leave a provisional child behind. */
		memcpy(p, &learned, stride);
		l->rx(0, skb, id, 0);
		REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
		REQUIRE(!command(l, 0, 69, FLOW_CLS_DESTROY, 0, NULL));
		REQUIRE(!(*p & MTK_FOE_IB1_STATE));
	}
	pr_info("PPE-LAB late-reuse=6 retry=2\n");
	return 0;
}

/* Reuse one physical slot between two revoke batches, first during
 * replacement and then during destruction. Neither test sleeps in RX. */
static void reuse_tail(void)
{
	struct lab *l = &rust_lab;
	u32 *p = slot(l, 0, 0);

	learned.ipv4.orig.src_ip++;
	memcpy(p, &learned, stride);
	l->rx(0, skb, 0, 0);
}

static int bridge_interleave(void)
{
	struct lab *l = &rust_lab;
	u32 *p = slot(l, 0, 0);
	u32 i;
	struct flow_stats delta;

	build(0x77990011, 0, false, 0);
	REQUIRE(!command(l, 0, 88, FLOW_CLS_REPLACE, 0, NULL));
	l->between = reuse_tail;
	for (i = 0; i < 128; i++) {
		learned.ipv4.orig.src_ip++;
		memcpy(slot(l, 0, i), &learned, stride);
		l->rx(0, skb, i, 0);
	}
	l->pause_after = 2; /* existence check, admit + first revoke */
	REQUIRE(!command(l, 0, 89, FLOW_CLS_REPLACE, 1, NULL));
	REQUIRE(!l->pause_after && FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
	for (i = 1; i < 128; i++)
		REQUIRE(!(*slot(l, 0, i) & MTK_FOE_IB1_STATE));
	REQUIRE(!command(l, 0, 88, FLOW_CLS_DESTROY, 0, NULL));
	l->regs[0].values[0] = 196;
	REQUIRE(!command(l, 0, 89, FLOW_CLS_STATS, 1, &delta) && delta.bytes == 196);
	for (i = 1; i < 128; i++) {
		learned.ipv4.orig.src_ip++;
		memcpy(slot(l, 0, i), &learned, stride);
		l->rx(0, skb, i, 0);
	}
	l->pause_after = 1;
	REQUIRE(!command(l, 0, 89, FLOW_CLS_DESTROY, 1, NULL));
	REQUIRE(!l->pause_after && *p == learned.ib1);
	for (i = 1; i < 128; i++)
		REQUIRE(!(*slot(l, 0, i) & MTK_FOE_IB1_STATE));
	*p = 0;
	l->between = NULL;
	pr_info("PPE-LAB bridge-reuse replace-owned=196 destroy-fallback=1\n");
	return 0;
}

static int bridge_children(void)
{
	struct flow_stats delta;
	int i;
	u32 *p;
	struct lab *l = &rust_lab;

	u32 rows = l->reclaim, children = l->atomic, locks;

	build(0x1234, 0, false, 0); /* tag with nonzero PCP and VID */
	REQUIRE(!command(l, 0, 51, FLOW_CLS_REPLACE, 0, NULL));
	skb_push(skb, ETH_HLEN); /* WED: MAC header is at data */
	for (i = 0; i < 2048; i++) {
		learned.ipv4.orig.src_ip++;
		p = slot(l, 0, i);
		memcpy(p, &learned, stride);
		l->rx(0, skb, i, 0);
		REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
	}
	l->usage(0);
	REQUIRE(l->reclaim - rows == 1 && l->atomic - children == 2048);
	*slot(l, 0, 2047) = 0; /* head */
	*slot(l, 0, 1024) = 0; /* middle */
	*slot(l, 0, 0) = 0;    /* tail */
	locks = l->locks;
	l->regs[0].values[0] = 612;
	REQUIRE(!command(l, 0, 51, FLOW_CLS_STATS, 0, &delta));
	REQUIRE(delta.bytes == 612 && l->locks - locks == 128);
	REQUIRE(!command(l, 0, 51, FLOW_CLS_STATS, 0, &delta));
	REQUIRE(!delta.bytes);
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *slot(l, 0, 3)) == MTK_FOE_STATE_BIND);
	locks = l->locks;
	REQUIRE(!command(l, 0, 52, FLOW_CLS_REPLACE, 1, NULL));
	REQUIRE(l->locks - locks == 33); /* cookie check + 32 revoke batches */
	for (i = 0; i < 2048; i++)
		REQUIRE(!(*slot(l, 0, i) & MTK_FOE_IB1_STATE));
	REQUIRE(!command(l, 0, 51, FLOW_CLS_DESTROY, 0, NULL));
	p = slot(l, 0, 0);
	memcpy(p, &learned, stride);
	l->fault = 2;
	l->rx(0, skb, 0, 0);
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_UNBIND);
	l->fault = 0;
	l->rx(0, skb, 0, 0);
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
	REQUIRE(!command(l, 0, 52, FLOW_CLS_DESTROY, 1, NULL));
	REQUIRE(!(*p & MTK_FOE_IB1_STATE));
	skb_pull(skb, ETH_HLEN);
	pr_info("PPE-LAB bridge-children=2048 expired=3 replaced=1 retry=1 stats-batches=128 revoke-batches=32\n");
	return 0;
}

#if PPE_WED_GENERATION_ID
static int generations(void)
{
	struct lab *sides[] = { &c_lab, &rust_lab };
	int i;

	build(0x798123, 4, false, 1);
	for (i = 0; i < 2; i++) {
		struct lab *l = sides[i];
		u32 old = l->generation << 2 | 2;

		l->wifi = 2;
		REQUIRE(!command(l, 0, 111, FLOW_CLS_REPLACE, 0, NULL));
		REQUIRE(l->acquired[2] == 1);
		l->acquired[2] = 0; /* simulated WED detach/reattach */
		l->generation++;
		REQUIRE(!command(l, 0, 112, FLOW_CLS_REPLACE, 0, NULL));
		REQUIRE(!command(l, 1, 111, FLOW_CLS_DESTROY, 0, NULL));
		REQUIRE(l->stale == old && l->acquired[2] == 1);
		REQUIRE(!command(l, 1, 112, FLOW_CLS_DESTROY, 0, NULL));
		REQUIRE(!l->acquired[2]);
		l->wifi = -1;
	}
	pr_info("PPE-LAB wed-generation=2 stale-id-preserved=2\n");
	return 0;
}
#endif

static int faults(void)
{
	struct lab *l = &rust_lab;
	struct registers *r = &l->regs[0];
	u32 id, *p, reads, locks;
	int i;

	build(12345, 4, false, 1);
	for (i = 0; i < 3; i++) {
		l->wifi = i;
		l->fault = 2; /* allocation fails after acquisition */
		REQUIRE(command(l, 0, 100, FLOW_CLS_REPLACE, 0, NULL) == -ENOMEM);
		REQUIRE(!l->acquired[i]);
		l->fault = 0;
		REQUIRE(!command(l, 0, 100, FLOW_CLS_REPLACE, 0, NULL));
		REQUIRE(l->acquired[i] == 1);
		REQUIRE(!command(l, 1, 100, FLOW_CLS_DESTROY, 0, NULL));
		REQUIRE(!l->acquired[i]);
	}
	l->wifi = -1;
	REQUIRE(!command(l, 0, 100, FLOW_CLS_REPLACE, 1, NULL));
	id = c_lab.hash(&learned);
	p = slot(l, 0, id);
	memcpy(p, &learned, stride);
	reads = r->reads;
	l->rx(0, skb, 0xffff, 0);
	l->rx(0, skb, 0x4000, 0);
	*p |= MTK_FOE_IB1_STATIC;
	locks = l->locks;
	l->rx(0, skb, id, 0xfffc);
	*p &= ~MTK_FOE_IB1_STATIC;
	l->rx(0, skb, id, (u16)(0xfffc + HZ / 10 - 1));
	REQUIRE(r->reads == reads && l->locks - locks == 1);
	r->hold = true;
	l->rx(0, skb, id, (u16)(0xfffc + HZ / 10));
	REQUIRE(r->reads == reads + 1);
	for (i = 0; i < 64; i++)
		l->rx(0, skb, id, 0);
	REQUIRE(r->reads == reads + 1 && *p == learned.ib1);
	r->hold = false;
	r->words[MTK_PPE_MIB_SER_CR / 4] = 0;
	l->rx(0, skb, id, 0);
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
	/* A different generation has reused our slot; do not invalidate it. */
	p[1] ^= 0x80000000;
	REQUIRE(!command(l, 0, 100, FLOW_CLS_DESTROY, 1, NULL));
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
	r->busy = true;
	REQUIRE(l->life(0, STOP, 0) == -ETIMEDOUT);
	REQUIRE(command(l, 0, 100, FLOW_CLS_REPLACE, 1, NULL) == -EBUSY);
	*p = 0x40000000;
	REQUIRE(l->life(0, START, 0) == -ETIMEDOUT);
	REQUIRE(*p == 0x40000000);
	r->busy = false;
	REQUIRE(!l->life(0, START, 0) && !*p);
	pr_info("PPE-LAB leases=3 rollback=3 serial-backpressure=64 busy-recovery=1\n");
	return 0;
}

static void complete_late(struct registers *r, u32 bytes)
{
	memset(&r->words[MTK_PPE_MIB_SER_R0 / 4], 0, sizeof(r->values));
	r->words[MTK_PPE_MIB_SER_R0 / 4] = bytes;
	r->words[MTK_PPE_MIB_SER_CR / 4] = 0;
	r->hold = false;
}

static int serial_port(void)
{
	struct lab *l = &rust_lab;
	struct registers *r = &l->regs[0];
	struct flow_stats stats;
	unsigned int i, reads;
	u32 id, other, *p, *q;
	u64 a, b;

	build(0x43f57892, 4, false, 0);
	id = c_lab.hash(&learned);
	p = slot(l, 0, id);
	q = slot(&c_lab, 0, id);
	memcpy(p, &learned, stride);
	memcpy(q, &learned, stride);
	REQUIRE(!both(0, 301, FLOW_CLS_REPLACE, 0, 0));
	c_lab.rx(0, skb, id, 0);
	l->rx(0, skb, id, 0);
	REQUIRE(!memcmp(p, q, stride) && FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
	c_lab.regs[0].hold = true;
	a = ktime_get_ns();
	REQUIRE(!command(&c_lab, 0, 301, FLOW_CLS_STATS, 0, &stats));
	a = ktime_get_ns() - a;
	complete_late(&c_lab.regs[0], 0);
	REQUIRE(!command(&c_lab, 0, 301, FLOW_CLS_DESTROY, 0, NULL));

	build(0x67187095, 4, false, 0);
	other = c_lab.hash(&learned);
	REQUIRE(id != other);
	q = slot(l, 0, other);
	memcpy(q, &learned, stride);
	REQUIRE(!command(l, 0, 302, FLOW_CLS_REPLACE, 1, NULL));
	l->rx(0, skb, other, 0);
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *q) == MTK_FOE_STATE_BIND);
	reads = r->reads;
	r->hold = true;
	b = ktime_get_ns();
	REQUIRE(!command(l, 0, 301, FLOW_CLS_STATS, 0, &stats) && !stats.bytes);
	b = ktime_get_ns() - b;
	for (i = 0; i < 64; i++)
		REQUIRE(!command(l, 0, 302, FLOW_CLS_STATS, 0, &stats) && !stats.bytes);
	REQUIRE(r->reads == reads + 1);
	complete_late(r, 777);
	r->values[0] = 333;
	REQUIRE(!command(l, 0, 302, FLOW_CLS_STATS, 0, &stats) && stats.bytes == 333);
	REQUIRE(!command(l, 0, 301, FLOW_CLS_STATS, 0, &stats) && stats.bytes == 777);
	REQUIRE(!command(l, 0, 301, FLOW_CLS_STATS, 0, &stats) && !stats.bytes);

	/* Old completion arrives after software ID, tuple and slot reuse. */
	r->hold = true;
	REQUIRE(!command(l, 0, 302, FLOW_CLS_STATS, 0, &stats));
	REQUIRE(!command(l, 0, 302, FLOW_CLS_DESTROY, 0, NULL));
	REQUIRE(!command(l, 0, 303, FLOW_CLS_REPLACE, 1, NULL));
	memcpy(q, &learned, stride);
	complete_late(r, 999);
	l->rx(0, skb, other, 0);
	REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *q) == MTK_FOE_STATE_BIND);
	REQUIRE(!command(l, 0, 303, FLOW_CLS_STATS, 0, &stats) && !stats.bytes);
	*q = (*q & ~MTK_FOE_IB1_STATE) | FIELD_PREP(MTK_FOE_IB1_STATE, MTK_FOE_STATE_FIN);
	REQUIRE(!command(l, 0, 303, FLOW_CLS_STATS, 0, &stats));
	REQUIRE(!command(l, 0, 303, FLOW_CLS_DESTROY, 0, NULL));
	REQUIRE(!(*q & MTK_FOE_IB1_STATE));

	r->hold = true;
	REQUIRE(!command(l, 0, 301, FLOW_CLS_STATS, 0, &stats));
	REQUIRE(!l->life(0, STOP, 0));
	REQUIRE(l->life(0, START, 0) == -ETIMEDOUT);
	complete_late(r, 555);
	REQUIRE(!l->life(0, START, 0));
	REQUIRE(!command(l, 0, 301, FLOW_CLS_STATS, 0, &stats) && !stats.bytes);
	REQUIRE(!command(l, 0, 301, FLOW_CLS_DESTROY, 0, NULL));
	pr_info("PPE-LAB late=777+333 reuse-discard=999 restart-discard=555 timeout-ns C=%llu Rust=%llu\n", a, b);
	return 0;
}

struct contest {
	struct completion hot, cold;
	u16 index;
	u32 hits, misses;
};

static int observe(void *arg)
{
	struct contest *race = arg;
	struct lab *l = &rust_lab;
	int rc = 0;

	while (!kthread_should_stop()) {
		struct flow_cls_offload req = { .command = FLOW_CLS_STATS, .cookie = 200 };

		l->rx(0, skb, race->index, 0);
		rc = l->tc(&req, 1);
		if (!rc) {
			if (!race->hits++)
				complete(&race->hot);
		} else if (rc == -ENOENT) {
			if (!race->misses++)
				complete(&race->cold);
		} else {
			while (!kthread_should_stop())
				schedule_timeout_interruptible(1);
			return rc;
		}
		cond_resched();
	}
	return 0;
}

/* On one CPU the TC owner cycles a single cookie, including stop/start.
 * The other independently receives an skb and reads stats. Only the
 * learner's header changes between iterations, never the active tuple. */
static int churn(void)
{
	struct contest race = {};
	struct lab *l = &rust_lab;
	struct task_struct *worker;
	u32 *p;
	int i, rc = -EINVAL;

	REQUIRE(num_online_cpus() == 2);
	build(0x65101234, 4, false, 0);
	race.index = c_lab.hash(&learned);
	p = slot(l, 0, race.index);
	memcpy(p, &learned, stride);
	REQUIRE(!command(l, 0, 200, FLOW_CLS_REPLACE, 0, NULL));
	init_completion(&race.hot);
	init_completion(&race.cold);
	worker = kthread_create(observe, &race, "ppe-observe");
	REQUIRE(!IS_ERR(worker));
	migrate_disable();
	kthread_bind(worker, smp_processor_id() ^ 1);
	wake_up_process(worker);
	if (!wait_for_completion_timeout(&race.hot, 10 * HZ) ||
	    FIELD_GET(MTK_FOE_IB1_STATE, READ_ONCE(*p)) != MTK_FOE_STATE_BIND ||
	    command(l, 0, 200, FLOW_CLS_DESTROY, 0, NULL) ||
	    !wait_for_completion_timeout(&race.cold, 10 * HZ))
		goto stop;
	for (i = 1; i <= 4096; i++) {
		if (command(l, 0, 200, FLOW_CLS_REPLACE, 0, NULL))
			goto stop;
		if (!(i % 256)) {
			if (l->life(0, RESET, 0) || l->life(0, STOP, 0) || l->life(0, START, 0))
				goto stop;
			/* The reset slot is INVALID; publish its header last. */
			memcpy(p + 1, &learned.data, stride - sizeof(*p));
			smp_wmb();
		}
		WRITE_ONCE(*p, learned.ib1);
		l->rx(0, skb, race.index, 0);
		if (FIELD_GET(MTK_FOE_IB1_STATE, READ_ONCE(*p)) != MTK_FOE_STATE_BIND)
			goto stop;
		if (!(i % 64)) {
			struct seq_file m = { .buf = b_buf, .size = sizeof(b_buf) };

			if (l->dump(0, &m, true) || !m.count || m.count >= m.size)
				goto stop;
			cond_resched();
		}
		if (command(l, 0, 200, FLOW_CLS_DESTROY, 0, NULL) ||
		    (READ_ONCE(*p) & MTK_FOE_IB1_STATE))
			goto stop;
	}
	rc = 0;
stop:
	rc |= kthread_stop(worker);
	migrate_enable();
	REQUIRE(!rc && race.hits && race.misses);
	REQUIRE(command(l, 0, 200, FLOW_CLS_STATS, 1, NULL) == -ENOENT);
	pr_info("PPE-LAB churn=4096 resets=16 dumps=64 reader-hit=%u reader-miss=%u\n",
		race.hits, race.misses);
	return 0;
}

/* Ordinary release API qualification on the verified .7 C oracle only.
 * Four simultaneous learned streams must remain distinct while the bridge
 * is up, and all must disappear on its single administrative removal. */
static int release7_normal(void)
{
	unsigned int i, seed = 0x79817u;
	u32 *a, *b;
	const u64 cookie = 0x7981b;

	stride = 96; /* MT7981, NETSYS v2 */
	REQUIRE(version == 2);
	REQUIRE(!c_lab.block() && !rust_lab.block());
	REQUIRE(!lifecycle(0, START, 0) && !lifecycle(1, START, 0));
	for (i = 0; i < 192; i++) {
		serial++;
		seed = seed * 1664525u + 1013904223u;
		/* A routed IPv4 rule must learn IPv4; routed IPv6 must learn IPv6. */
		REQUIRE(!exercise(seed, i % 2, i % 4 < 2 ? 0 : i % 4 == 2 ? 4 : 6,
				 i & 1, (i / 6) % 4, (i / 24) % 3));
	}
	build(0x2933u, 0, false, 0);
	c_lab.wifi = rust_lab.wifi = -1;
	c_lab.dsa = rust_lab.dsa = -1;
	REQUIRE(!both(0, cookie, FLOW_CLS_REPLACE, 0, 0));
	for (i = 0; i < 4; i++) {
		learned.ipv4.orig.src_ip++;
		a = slot(&c_lab, 0, 84 + i);
		b = slot(&rust_lab, 0, 84 + i);
		memcpy(a, &learned, stride);
		memcpy(b, &learned, stride);
		c_lab.rx(0, skb, 84 + i, 0);
		rust_lab.rx(0, skb, 84 + i, 0);
	}
	for (i = 0; i < 4; i++) {
		a = slot(&c_lab, 0, 84 + i);
		b = slot(&rust_lab, 0, 84 + i);
		REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *a) == MTK_FOE_STATE_BIND);
		REQUIRE(!memcmp(a, b, stride));
	}
	REQUIRE(!both(0, cookie, FLOW_CLS_DESTROY, 0, 0));
	for (i = 0; i < 4; i++) {
		a = slot(&c_lab, 0, 84 + i);
		b = slot(&rust_lab, 0, 84 + i);
		REQUIRE(!(*a & MTK_FOE_IB1_STATE) && !memcmp(a, b, stride));
	}
	REQUIRE(!lifecycle(0, STOP, 0) && !lifecycle(1, STOP, 0));
	pr_info("PPE-LAB release7 flows=192 bridge-streams=4 adjacent-ways=4\n");
	return 0;
}

static int run(void)
{
	u32 seed = 0x79810012;
	unsigned int i;
	int n;

	stride = version == 1 ? 80 : version == 2 ? 96 : 128;
	REQUIRE(!c_lab.block() && !rust_lab.block());
	for (n = 0; n < version; n++) {
		REQUIRE(!lifecycle(n, START, 0));
		for (i = 0; i < 128; i++)
			REQUIRE(!lifecycle(n, MTU, 68 + 73 * i));
	}
	REQUIRE(!negative());
	REQUIRE(!learned_types());
	for (i = 0; i < 1440; i++) {
		serial++;
		seed = seed * 1664525u + 1013904223u;
		REQUIRE(!exercise(i < 720 ? seed : rol32(seed, 13), (i / 60) % version, i % 4 < 2 ? 0 : i % 4 == 2 ? 4 : 6,
				i % 2, (i / 4) % 5, (i / 20) % 3));
		cond_resched();
	}
	if (version == 2) {
		REQUIRE(!empty_table());
		REQUIRE(!collisions());
		REQUIRE(!duplicates());
		REQUIRE(!stale_counter());
		REQUIRE(!bridge_children());
		REQUIRE(!bridge_interleave());
		REQUIRE(!late_reuse());
		REQUIRE(!faults());
#if PPE_WED_GENERATION_ID
		REQUIRE(!generations());
#endif
		REQUIRE(!serial_port());
		REQUIRE(!churn());
		REQUIRE(!ppe_test_netfilter(skb));
	}
	for (n = 0; n < version; n++) {
		REQUIRE(!lifecycle(n, RESET, 0));
		REQUIRE(!lifecycle(n, STOP, 0));
		REQUIRE(!lifecycle(n, START, 0));
		REQUIRE(!lifecycle(n, STOP, 0));
	}
	return 0;
}

#include "profile.h"

static int __init test(void)
{
	int err = -ENOMEM;

	rule = flow_rule_alloc(ACTIONS);
	if (!rule)
		return err;
	skb = alloc_skb(128, GFP_KERNEL);
	if (!skb)
		goto out;
	skb_put_zero(skb, 32);
	skb_reset_mac_header(skb);
	skb_pull(skb, ETH_HLEN);
	for (version = 1; version <= 3; version++) {
		if ((IS_ENABLED(PPE_SCREEN) || IS_ENABLED(PPE_RELEASE7_NORMAL)) && version != 2)
			continue;
		err = c_lab.init(version);
		if (err)
			break;
		err = rust_lab.init(version);
		if (!err) {
			err = IS_ENABLED(PPE_RELEASE7_NORMAL) ? release7_normal() :
			      IS_ENABLED(PPE_SCREEN) ? screen() : run();
			if (version == 2) {
				c_lab.usage(0);
				rust_lab.usage(0);
			}
			rust_lab.exit();
		}
		c_lab.exit();
		if (err)
			break;
	}
	kfree_skb(skb);
out:
	kfree(rule);
	if (!err && IS_ENABLED(PPE_RELEASE7_NORMAL))
		pr_info("PPE-LAB-RELEASE7-PASS\n");
	else if (!err && IS_ENABLED(PPE_SCREEN))
		pr_info("PPE-LAB-SCREEN-PASS\n");
	else if (!err)
		pr_info("PPE-LAB-PASS FOE=%u stats=%u debug=%u register_writes=%u rejected=%u stale_unbound_corrected=%u\n",
			count, stats, lines, writes, failures, recycled);
	return err;
}

static void __exit done(void) {}
module_init(test);
module_exit(done);
MODULE_LICENSE("GPL");
