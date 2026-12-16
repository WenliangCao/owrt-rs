// SPDX-License-Identifier: GPL-2.0-only
/* Run only in the disposable test guest. Audit all live DMA mappings from PID 1. */
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(test) do { if (!(test)) { \
	printf("WED-FAIL %d %s errno=%d\n", __LINE__, #test, errno); \
	_exit(1); } } while (0)

static unsigned int value(const char *path)
{
	unsigned int n;
	FILE *file = fopen(path, "r");

	CHECK(file && fscanf(file, "%u", &n) == 1 && !fclose(file));
	return n;
}

static unsigned int mappings(void)
{
	CHECK(!value("error_count"));
	return value("nr_total_entries") - value("num_free_entries");
}

static void action(const char *text)
{
	int fd = open("/sys/module/wed_rx_test/parameters/action", O_WRONLY);

	CHECK(fd >= 0 && write(fd, text, strlen(text)) == (ssize_t)strlen(text));
	CHECK(!close(fd));
}

static int enabled(const char *path)
{
	FILE *mode = fopen(path, "r");
	int c;

	CHECK(mode);
	c = getc(mode);
	CHECK((c == 'Y' || c == 'N') && !fclose(mode));
	return c == 'Y';
}

static unsigned int field(FILE *file, const char *expected)
{
	char name[64];
	unsigned int n;

	CHECK(fscanf(file, "%63s %u", name, &n) == 2 && !strcmp(name, expected));
	return n;
}

static void snapshot(unsigned int ring, unsigned int n, unsigned int pages,
		     unsigned int extra_pages)
{
	unsigned int live = n ? n + 2 * ring - 2 : 0;
	int direct = n && enabled("/sys/module/wed_rx_test/parameters/direct");
	FILE *file = fopen("/debug/wed-rx/rx-memory", "r");
	unsigned int total = 0;
	char extra;

	CHECK(file);
	CHECK(field(file, "rx_token_limit") == (n ? live + 2 : 0));
	CHECK(field(file, "rx_token_rxwi_count") == (direct ? 0 : live));
	CHECK(field(file, "rx_token_rxwi_bytes") == (direct ? 0 : live * 64));
	CHECK(field(file, "rx_token_direct_count") == (direct ? live : 0));
	CHECK(field(file, "rx_token_pages") == (n ? pages : 0));
	CHECK(!field(file, "rxwi_cache_count"));
	CHECK(!field(file, "rxwi_cache_bytes"));
	for (int i = 0; i < 2; i++) {
		unsigned int held, released, mapped;
#define RX(key) field(file, i ? "rx1_" key : "rx0_" key)
		CHECK(RX("ring_slots") == ring);
		CHECK(RX("queued") == ring - 1);
		CHECK(RX("desc_bytes") == ring * 16);
		CHECK(RX("entry_requested_bytes") == (direct ? 0 : ring * 40));
		CHECK(RX("page_pool_size") == 256);
		held = RX("page_pool_hold");
		released = RX("page_pool_release");
		CHECK(RX("page_pool_inflight") == held - released);
		mapped = RX("page_pool_dma_pages");
		CHECK(mapped == held - released);
		CHECK(mapped == (ring + (i ? 0 : n)) / 2 + (i ? extra_pages : 0));
		CHECK(!RX("page_pool_alloc_cache"));
		CHECK(!RX("page_pool_recycled"));
		total += mapped;
#undef RX
	}
	CHECK(fscanf(file, " %c", &extra) == EOF && !ferror(file) && !fclose(file));
	CHECK(total == pages);
	printf("WED snapshot direct=%d live=%u mapped=%u\n", direct, live, total);
}

enum workload { REFILL, DROP, DELIVER, COPY, FALLBACK, LIMIT, OVER };

static void test(unsigned int ring, unsigned int n, int coherent, enum workload mode)
{
	unsigned int baseline = mappings();
	unsigned int pages = ring + n / 2;
	int fd = open("/wed_rx_test.ko", O_RDONLY);
	int patched;
	char params[96];

	snprintf(params, sizeof(params), "ring=%u npkt=%u coherent=%d", ring, n, coherent);
	CHECK(fd >= 0 && !syscall(SYS_finit_module, fd, params, 0));
	CHECK(!close(fd));
	patched = enabled("/sys/module/wed_rx_test/parameters/cleanup");
	action("post");
	snapshot(ring, n, mappings() - baseline - (n ? 3 : 2), 0);
	if (!n) {
		CHECK(mappings() == baseline + 2 + pages);
		action("detach");
		CHECK(mappings() == baseline + 2);
		CHECK(!syscall(SYS_delete_module, "wed_rx_test", O_NONBLOCK));
		CHECK(mappings() == baseline);
		printf("WED disabled coherent=%d, %u mappings at first fill, all returned\n",
		       coherent, pages + 2);
		return;
	}
	/* Two WFDMA rings, one BM array and the two page pools. */
	CHECK(mappings() == baseline + 3 + pages);
	if (mode >= DELIVER) {
		/* Without replacement pages the smaller BAND1 pool has only
		 * 256 pages total, including the split page at its cursor. */
		static const char *const actions[] = {
			[DELIVER] = "deliver", [COPY] = "copy", [FALLBACK] = "fallback",
			[LIMIT] = "limit", [OVER] = "over",
		};
		int copied = mode == COPY || mode == LIMIT;
		unsigned int resident = copied && ring == 512 ? 513 : 514;
		unsigned int held, drained;
		unsigned int extra = copied ? 0 : n / 4;

		action(actions[mode]);
		snapshot(ring, n, pages + extra, extra);
		CHECK(mappings() == baseline + 3 + pages + extra);
		action("reset");
		held = mappings() - baseline - 3;
		if (copied)
			CHECK(held == resident);
		else
			CHECK(held >= n / 2 && held <= n / 2 + 2 * 321);
		action("drain");
		drained = mappings() - baseline - 3;
		CHECK(drained == resident);
		printf("WED RX held skbs=%u pages %u -> %u -> %u -> %u\n",
		       n / 2, pages, pages + extra, held, drained);
	} else if (mode == DROP) {
		int repost = enabled("/sys/module/wed_rx_test/parameters/repost");
		unsigned int first, last;

		action("split");
		snapshot(ring, n, pages + (repost ? 0 : n / 4), repost ? 0 : n / 4);
		first = mappings() - baseline - 3;
		CHECK(first == pages + (repost ? 0 : n / 4));
		action("repeat");
		last = mappings() - baseline - 3;
		CHECK(last == pages + (repost ? 0 : n / 2));
		printf("WED RX R=%u N=%u repost=%d split pages %u -> %u -> %u\n",
		       ring, n, repost, pages, first, last);
	} else {
		action("concurrent");
		action("run");
	}
	if (mode < DELIVER)
		action("reset");
	CHECK(mappings() >= baseline + 3 && mappings() <= baseline + 3 + 2 * 321);
	if (patched && mode == REFILL) {
		unsigned int held;

		action("exhaust");
		held = mappings();
		CHECK(held >= baseline + 3 + ring + 32);
		action("stall");
		CHECK(mappings() == held);
		action("reset");
	}
	action("repost");
	if (mode == REFILL || mode == COPY) {
		action("retain");
		action("reset");
		action("repost");
	}
	if (patched) {
		unsigned int before = mappings();

		action("stall");
		CHECK(mappings() == before);
	}
	action("detach");
	CHECK(mappings() == baseline + (patched ? 1 : 3));
	CHECK(!syscall(SYS_delete_module, "wed_rx_test", O_NONBLOCK));
	CHECK(mappings() == baseline);
	printf("WED RX coherent=%d, %u mappings at first fill, all returned\n",
	       coherent, pages + 3);
}

int main(int argc, char **argv)
{
	if (getpid() != 1)
		return 1;
	setbuf(stdout, NULL);
	CHECK(!mount("sysfs", "/sys", "sysfs", 0, NULL));
	CHECK(!mount("debugfs", "/debug", "debugfs", 0, NULL));
	CHECK(!chdir("/debug/dma-api"));
	CHECK(value("nr_total_entries") > 13827);
	if (argc == 2 && !strcmp(argv[1], "factors")) {
		/* Vary only one capacity from the full 1536/12288 reference. */
		for (unsigned int r = 512; r <= 1024; r += 512)
			test(r, 12288, COHERENT, DROP);
		for (unsigned int n = 4096; n <= 8192; n += 4096)
			test(1536, n, COHERENT, DROP);
		puts("WED-FACTORS-PASS");
		reboot(RB_POWER_OFF);
		return 0;
	}
	if (argc == 2 && !strcmp(argv[1], "held")) {
		test(1536, 12288, COHERENT, DELIVER);
		test(512, 4096, COHERENT, DELIVER);
		puts("WED-HELD-PASS");
		reboot(RB_POWER_OFF);
		return 0;
	}
	if (argc == 2 && (!strcmp(argv[1], "copybreak") || !strcmp(argv[1], "boundary"))) {
		int boundary = !strcmp(argv[1], "boundary");
		enum workload last = boundary ? OVER : FALLBACK;

		for (enum workload mode = boundary ? LIMIT : COPY; mode <= last; mode++) {
			test(1536, 12288, COHERENT, mode);
			test(512, 4096, COHERENT, mode);
		}
		puts(boundary ? "WED-BOUNDARY-PASS" : "WED-COPY-PASS");
		reboot(RB_POWER_OFF);
		return 0;
	}
	CHECK(argc == 1);
	test(1536, 0, COHERENT, REFILL);
	for (enum workload mode = REFILL; mode <= DROP; mode++) {
		test(1536, 12288, COHERENT, mode);
		test(512, 4096, COHERENT, mode);
	}
	puts("WED-MT76-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
