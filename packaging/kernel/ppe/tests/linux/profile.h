/* SPDX-License-Identifier: GPL-2.0-only */
/* Optional one-vCPU QEMU icount work screen, not an A53 benchmark.
 * Don't run correctness tests or fault-injection instrumentation here. */
enum workload {
	NEW_BIND, NEW_RULE, RELEARN, ACTIVE, BOUND, MISS, SPARSE,
	MANY_CHILDREN, LIMITED, MANY_REBIND, MANY_IDLE, MANY_ACTIVE,
};

static struct {
	u16 index;
	struct mtk_foe_entry learned;
} working[1024];

static int segment(struct lab *l, enum workload op, int runs, u16 index, u64 *duration)
{
	u32 *p = slot(l, 0, index), before = l->regs[0].reads;
	struct seq_file m = { .buf = a_buf, .size = sizeof(a_buf) };
	struct flow_cls_offload req = { .command = FLOW_CLS_STATS, .cookie = 11 };
	u64 start = ktime_get_ns();
	int i, reads;

	for (i = 0; i < runs; i++) {
		u32 j = i * 193 % ARRAY_SIZE(working);

		switch (op) {
		case NEW_BIND:
		case NEW_RULE:
			REQUIRE(!command(l, 0, 11, FLOW_CLS_REPLACE, 0, NULL));
			if (op == NEW_BIND) {
				memcpy(p, &learned, stride);
				l->rx(0, skb, index, 0);
				REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
			}
			REQUIRE(!command(l, 0, 11, FLOW_CLS_DESTROY, 0, NULL));
			REQUIRE(!(*p & MTK_FOE_IB1_STATE));
			break;
		case RELEARN:
			memcpy(p, &learned, stride);
			l->rx(0, skb, index, 0);
			REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
			break;
		case ACTIVE:
		case MANY_CHILDREN:
			REQUIRE(!l->tc(&req, 0));
			break;
		case BOUND:
		case MISS:
			l->rx(0, skb, index, 0);
			break;
		case LIMITED:
			l->check(skb, index);
			break;
		case SPARSE:
			m.count = 0;
			REQUIRE(!l->dump(0, &m, true) && m.count && m.count < m.size);
			break;
		case MANY_REBIND:
			p = slot(l, 0, working[j].index);
			memcpy(p, &working[j].learned, stride);
			l->rx(0, skb, working[j].index, 0);
			REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *p) == MTK_FOE_STATE_BIND);
			break;
		case MANY_ACTIVE:
		case MANY_IDLE:
			req.cookie = 100 + j;
			REQUIRE(!l->tc(&req, 0));
			break;
		}
	}
	*duration = ktime_get_ns() - start;
	switch (op) {
	case NEW_BIND: case RELEARN: case ACTIVE: case SPARSE:
	case MANY_REBIND: case MANY_ACTIVE:
		reads = 1;
		break;
	case MANY_CHILDREN:
		reads = 256;
		break;
	default:
		reads = 0;
		break;
	}
	REQUIRE(l->regs[0].reads - before == runs * reads);
	cond_resched();
	return 0;
}

/* Warm both, then AA + ABBA/BAAB; the AA control measures noise from
 * e.g. guest scheduling. Keep the kernel log out of the measured span. */
static int measure(enum workload op, const char *name, int runs, u16 index)
{
	u64 t[6];
	int i, j;

	REQUIRE(!segment(&c_lab, op, runs, index, t));
	REQUIRE(!segment(&rust_lab, op, runs, index, t));
	for (i = 0; i < 8; i++) {
		for (j = 0; j < ARRAY_SIZE(t); j++) {
			int side = j < 2 ? 0 : (i & 1) ^ (j == 3 || j == 4);

			REQUIRE(!segment(side ? &rust_lab : &c_lab, op, runs, index, &t[j]));
		}
		pr_info("PPE-LAB icount %s %d %d %llu %llu %llu %llu %llu %llu\n",
			name, runs, i, t[0], t[1], t[2], t[3], t[4], t[5]);
	}
	return 0;
}

static int screen(void)
{
	u32 seed = 0x65101234;
	u16 index;
	int i;

	REQUIRE(num_online_cpus() == 1 && version == 2);
	stride = 96;
	REQUIRE(!lifecycle(0, START, 0));
	build(seed, 4, false, 0);
	index = c_lab.hash(&learned);
	REQUIRE(!measure(NEW_BIND, "create-bind-destroy", 512, index));
	REQUIRE(!measure(NEW_RULE, "add-destroy", 512, index));
	memcpy(slot(&c_lab, 0, index), &learned, stride);
	memcpy(slot(&rust_lab, 0, index), &learned, stride);
	REQUIRE(!measure(MISS, "rx-unmatched", 2048, index));
	build(seed + 4, 4, false, 0);
	REQUIRE(index / 16 != c_lab.hash(&learned) / 16);
	REQUIRE(!both(0, 12, FLOW_CLS_REPLACE, 0, 0));
	REQUIRE(!measure(MISS, "rx-other-rule", 2048, index));
	REQUIRE(!both(0, 12, FLOW_CLS_DESTROY, 0, 0));
	build(seed, 4, false, 0);
	REQUIRE(!both(0, 11, FLOW_CLS_REPLACE, 0, 0));
	c_lab.rx(0, skb, index, 0);
	rust_lab.rx(0, skb, index, 0);
	REQUIRE(!memcmp(slot(&c_lab, 0, index), slot(&rust_lab, 0, index), stride));
	REQUIRE(!measure(ACTIVE, "stats-active", 1024, index));
	REQUIRE(!measure(RELEARN, "rx-relearn", 512, index));
	REQUIRE(!measure(BOUND, "rx-already-bound", 2048, index));
	REQUIRE(!measure(LIMITED, "rx-limited", 4096, index));
	REQUIRE(!measure(SPARSE, "debug-one", 4, index));
	REQUIRE(!both(0, 11, FLOW_CLS_DESTROY, 0, 0));

	/* Use independent sets so C does not lose siblings here. */
	build(0x79810012, 0, false, 0);
	REQUIRE(!both(0, 11, FLOW_CLS_REPLACE, 0, 0));
	for (i = 0; i < 256; i++) {
		u32 *a = slot(&c_lab, 0, 4 * i), *b = slot(&rust_lab, 0, 4 * i);

		learned.ipv4.orig.src_ip++;
		memcpy(a, &learned, stride);
		memcpy(b, &learned, stride);
		c_lab.rx(0, skb, 4 * i, 0);
		rust_lab.rx(0, skb, 4 * i, 0);
		REQUIRE(FIELD_GET(MTK_FOE_IB1_STATE, *a) == MTK_FOE_STATE_BIND);
		REQUIRE(!memcmp(a, b, stride));
	}
	REQUIRE(!measure(MANY_CHILDREN, "stats-256-children", 4, 0));
	REQUIRE(!both(0, 11, FLOW_CLS_DESTROY, 0, 0));

	memset(population, 0, sizeof(population));
	seed = 0x7981cafe;
	for (i = 0; i < ARRAY_SIZE(working); i++) {
		do {
			seed = seed * 1664525u + 1013904223u;
			build(seed, 4, false, 0);
			index = c_lab.hash(&learned);
		} while (population[index / 4]);
		population[index / 4] = 1;
		working[i].index = index;
		working[i].learned = learned;
		REQUIRE(!both(0, 100 + i, FLOW_CLS_REPLACE, 0, 0));
	}
	REQUIRE(!measure(MANY_IDLE, "stats-idle-1024", 1024, 0));
	REQUIRE(!measure(MANY_REBIND, "rx-relearn-1024", 1024, 0));
	REQUIRE(!measure(MANY_ACTIVE, "stats-active-1024", 1024, 0));
	for (i = 0; i < ARRAY_SIZE(working); i++) {
		index = working[i].index;
		REQUIRE(!memcmp(slot(&c_lab, 0, index), slot(&rust_lab, 0, index), stride));
		REQUIRE(!both(0, 100 + i, FLOW_CLS_DESTROY, 0, 0));
	}
	REQUIRE(!lifecycle(0, STOP, 0));
	return 0;
}
