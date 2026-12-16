// SPDX-License-Identifier: GPL-2.0-only
/* PID 1 of the isolated virt guest. No radios or firmware are present. */
#include <errno.h>
#include <fcntl.h>
#include <sys/mount.h>
#include <stdio.h>
#include <string.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(expr) do { if (!(expr)) { perror(#expr); _exit(1); } } while (0)

static void load(const char *name, int expected)
{
	int fd = open(name, O_RDONLY);
	int result;

	printf("load %s\n", name);
	CHECK(fd >= 0);
	result = syscall(SYS_finit_module, fd, "", 0);
	CHECK(expected ? result == -1 && errno == expected : !result);
	CHECK(!close(fd));
}

static void unload(const char *name)
{
	int retries = 100;

	printf("unload %s\n", name);
	while (syscall(SYS_delete_module, name, O_NONBLOCK)) {
		CHECK(errno == EAGAIN && retries-- > 0);
		usleep(10000);
	}
}

static const char * const modules[] = {
	"compat", "cfg80211", "mac80211", "mt76", "mt76_connac_lib", "mt7915e"
};
#define COUNT (sizeof(modules) / sizeof(modules[0]))

/* module_total_size() after successful init excludes the freed init sections. */
static void check_modules(int round, int loaded)
{
	static unsigned int bytes[COUNT];
	unsigned int seen[COUNT] = {};
	char line[512], name[64];
	FILE *fp = fopen("/proc/modules", "r");
	unsigned int size, i;

	CHECK(fp);
	while (fgets(line, sizeof(line), fp)) {
		CHECK(sscanf(line, "%63s %u", name, &size) == 2);
		for (i = 0; i < COUNT; i++) {
			if (strcmp(name, modules[i]))
				continue;
			CHECK(loaded && !seen[i] && size && strstr(line, " Live "));
			if (!round) {
				bytes[i] = size;
				printf("WED-module-bytes %s %u\n", name, size);
			}
			CHECK(bytes[i] == size);
			seen[i] = 1;
		}
	}
	CHECK(feof(fp) && !ferror(fp) && !fclose(fp));
	for (i = 0; i < COUNT; i++)
		CHECK(seen[i] == loaded);
}

int main(void)
{
	int i, round;

	CHECK(getpid() == 1);
	/* The unmodified Filogic kernel has no PL011 console. */
	if (!access("/dev/kmsg", F_OK)) {
		int log = open("/dev/kmsg", O_WRONLY);

		CHECK(log >= 0 && dup2(log, 1) == 1 && dup2(log, 2) == 2);
	}
	setbuf(stdout, NULL);
	/* No regulatory.db or userspace firmware helper in this guest. */
	CHECK(!mount("proc", "/proc", "proc", 0, NULL));
	int fallback = open("/proc/sys/kernel/firmware_config/ignore_sysfs_fallback", O_WRONLY);
	CHECK(fallback >= 0 && write(fallback, "1", 1) == 1 && !close(fallback));
	for (round = 0; round < 3; round++) {
		for (i = 0; i < COUNT; i++) {
			if (!round && i == 3) {
				/* A matching stack from the other build must fail
				 * at the kernel ops import, even with stripped modules. */
				puts("WED-ABI-BEGIN");
				load("other_core", 0);
				load("other_connac", 0);
				load("other_frontend", ENOENT);
				unload("mt76_connac_lib");
				unload("mt76");
				puts("WED-ABI-END");
			}
			if (!round && i == 4) {
				puts("WED-ABI-BEGIN");
				load("other_connac", ENOENT);
				puts("WED-ABI-END");
			}
			load(modules[i], 0);
		}
		check_modules(round, 1);
		while (i--)
			unload(modules[i]);
		check_modules(round, 0);
	}
	puts("WED-MODULES-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
