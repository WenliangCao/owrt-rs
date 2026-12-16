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

static void test(unsigned int ring, unsigned int n, int coherent, int split)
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
	if (split) {
		int repost = enabled("/sys/module/wed_rx_test/parameters/repost");
		unsigned int first, last;

		action("split");
		first = mappings() - baseline - 3;
		CHECK(first == pages + (repost ? 0 : n / 4));
		action("repeat");
		last = mappings() - baseline - 3;
		CHECK(last == pages + (repost ? 0 : n / 2));
		printf("WED RX R=%u N=%u repost=%d split pages %u -> %u -> %u\n",
		       ring, n, repost, pages, first, last);
	} else {
		action("run");
	}
	action("reset");
	CHECK(mappings() >= baseline + 3 && mappings() <= baseline + 3 + 2 * 321);
	if (patched && !split) {
		unsigned int held;

		action("exhaust");
		held = mappings();
		CHECK(held >= baseline + 3 + ring + 32);
		action("stall");
		CHECK(mappings() == held);
		action("reset");
	}
	action("repost");
	if (!split) {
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

int main(void)
{
	if (getpid() != 1)
		return 1;
	setbuf(stdout, NULL);
	CHECK(!mount("sysfs", "/sys", "sysfs", 0, NULL));
	CHECK(!mount("debugfs", "/debug", "debugfs", 0, NULL));
	CHECK(!chdir("/debug/dma-api"));
	CHECK(value("nr_total_entries") > 13827);
	test(1536, 0, COHERENT, 0);
	for (int split = 0; split < 2; split++) {
		test(1536, 12288, COHERENT, split);
		test(512, 4096, COHERENT, split);
	}
	puts("WED-MT76-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
