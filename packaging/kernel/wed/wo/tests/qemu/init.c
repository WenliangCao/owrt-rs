// SPDX-License-Identifier: GPL-2.0-only
/* PID 1 for the disposable two-CPU ARM64 guest. */
#define _GNU_SOURCE
#include <sched.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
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

static void put(const char *name, const char *text)
{
	int fd = open(name, O_WRONLY);

	CHECK(fd >= 0);
	CHECK(write(fd, text, strlen(text)) == (ssize_t)strlen(text));
	CHECK(!close(fd));
}

static void action(const char *text)
{
	put("/sys/module/wed_wo_test/parameters/action", text);
}

static void pressure(int enabled)
{
	put("/debug/fail_page_alloc/probability", enabled ? "100" : "0");
}

static void test(unsigned int coherent, int fallback)
{
	unsigned int baseline = mappings();
	char args[32];
	int fd = open("/wed_wo_test.ko", O_RDONLY);

	snprintf(args, sizeof(args), "coherent=%u", coherent);
	CHECK(fd >= 0 && !syscall(SYS_finit_module, fd, args, 0));
	CHECK(!close(fd));
	action("reference");
	CHECK(mappings() == baseline);
	action("failures");
	CHECK(mappings() == baseline);
	for (int cycle = 0; cycle < 2; cycle++) {
		action("attach");
		CHECK(mappings() == baseline + 262);
		action("oom");
		CHECK(mappings() == baseline + 262);
		action("request");
		CHECK(mappings() == baseline + 262);
		for (int burst = 0; burst < 2; burst++) {
			action("fill");
			CHECK(mappings() == baseline + 514);
			action("scatter");
			CHECK(mappings() == baseline + 514);
			if (cycle) {
				for (int i = 0; i < 3; i++) {
					action("back-to-back");
					CHECK(mappings() == baseline + 514);
				}
			}
			action("recover");
			CHECK(mappings() == baseline + (fallback ? 264 : 283));
			action("settle");
			CHECK(mappings() == baseline + 262);
		}
		action("retry");
		CHECK(mappings() == baseline + 514);
		action("recover");
		CHECK(mappings() == baseline + (fallback ? 264 : 283));
		action("settle");
		CHECK(mappings() == baseline + 262);
		if (!cycle && coherent) {
			action("sweep");
			CHECK(mappings() == baseline + 262);
		}
		if (!cycle && !coherent) {
			/* Change allocator conditions while the radio is attached. */
			pressure(!fallback);
			action("switch");
			CHECK(mappings() == baseline + 514);
			pressure(fallback);
			action("recover");
			action("settle");
			CHECK(mappings() == baseline + 262);
			action("partial");
			CHECK(mappings() == baseline + 512);
			pressure(!fallback);
			action("finish");
			CHECK(mappings() == baseline + 514);
			pressure(fallback);
			action("recover");
			action("settle");
			CHECK(mappings() == baseline + 262);
		}
		action("pending");
		CHECK(mappings() == baseline + 262);
		if (cycle) {
			action("failed-stop");
			CHECK(mappings() == baseline + 262);
		}
		action("detach");
		CHECK(mappings() == baseline);
	}
	CHECK(!syscall(SYS_delete_module, "wed_wo_test", O_NONBLOCK));
	CHECK(mappings() == baseline);
	printf("WED WO coherent=%u fallback=%d two cycles with normal and failed TX growth, "
	       "mapping deltas 0 -> 262 -> (514 -> %d -> 262)x3 -> 0\n",
	       coherent, fallback, fallback ? 264 : 283);
}

int main(void)
{
	if (getpid() != 1)
		return 1;
	setbuf(stdout, NULL);
	cpu_set_t cpus;
	CPU_ZERO(&cpus);
	CPU_SET(0, &cpus);
	CHECK(!sched_setaffinity(0, sizeof(cpus), &cpus));
	CHECK(!mount("sysfs", "/sys", "sysfs", 0, NULL));
	CHECK(!mount("debugfs", "/debug", "debugfs", 0, NULL));
	CHECK(!chdir("/debug/dma-api"));
	CHECK(value("nr_total_entries") > 514);
	put("/debug/fail_page_alloc/min-order", "3");
	put("/debug/fail_page_alloc/verbose", "0");
	put("/debug/fail_page_alloc/times", "-1");
	test(0, 0);
	test(1, 0);
	puts("WED WO forcing order-0 fallback for page fragments");
	pressure(1);
	test(0, 1);
	test(1, 1);
	pressure(0);
	puts("WED-WO-FALLBACK-PASS");
	puts("WED-WO-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
