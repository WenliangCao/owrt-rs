// SPDX-License-Identifier: GPL-2.0-only
/* PID 1 in the guest. Account mappings independently with Linux DMA-API debug. */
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
	printf("WED-FAIL line %d %s errno=%d\n", __LINE__, #test, errno); \
	_exit(1); } } while (0)

static unsigned int value(const char *name)
{
	FILE *file = fopen(name, "r");
	unsigned int count;

	CHECK(file && fscanf(file, "%u", &count) == 1);
	CHECK(!fclose(file));
	return count;
}

static unsigned int mappings(void)
{
	CHECK(!value("error_count"));
	return value("nr_total_entries") - value("num_free_entries");
}

static void action(const char *text)
{
	int fd = open("/sys/module/wed_dma_test/parameters/action", O_WRONLY);
	CHECK(fd >= 0);
	CHECK(write(fd, text, strlen(text)) == (ssize_t)strlen(text));
	CHECK(!close(fd));
}

static void test(unsigned int v, unsigned int coherent)
{
	char params[64];
	unsigned int baseline = mappings();
	/* TX mappings and BM, four ring pairs, v3 A-MSDU. */
	unsigned int persistent = (v == 3 ? 16384 + 32 : 2048) + 1 + 8;
	/* RX BM and v3 RRO pages and BM. mt76 callback is a stub. */
	unsigned int rx = v == 3 ? 258 : 1;
	int fd = open("/wed_dma_test.ko", O_RDONLY);

	snprintf(params, sizeof(params), "version=%u coherent=%u", v, coherent);
	CHECK(fd >= 0 && !syscall(SYS_finit_module, fd, params, 0));
	CHECK(!close(fd));
	action("faults");
	CHECK(mappings() == baseline);
	action("allocate");
	CHECK(mappings() == baseline + persistent + rx);
	action("reset");
	CHECK(mappings() == baseline + persistent);
	action("detach");
	CHECK(mappings() == baseline);
	CHECK(!syscall(SYS_delete_module, "wed_dma_test", O_NONBLOCK));
	CHECK(mappings() == baseline);
	printf("WED DMA v%u coherent=%u faults=6 mappings %u -> %u -> 0\n",
	       v, coherent, persistent + rx, persistent);
}

int main(void)
{
	if (getpid() != 1)
		return 1;
	setbuf(stdout, NULL);
	CHECK(!mount("sysfs", "/sys", "sysfs", 0, NULL));
	CHECK(!mount("debugfs", "/debug", "debugfs", 0, NULL));
	CHECK(!chdir("/debug/dma-api"));
	CHECK(value("nr_total_entries") > 16683);
	for (int v = 2; v <= 3; v++) {
		test(v, 0);
		test(v, 1);
	}
	puts("WED-DMA-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
