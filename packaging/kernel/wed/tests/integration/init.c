// SPDX-License-Identifier: GPL-2.0-only
/* PID 1 of the isolated virt guest. No radios or firmware are present. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <sys/mount.h>
#include <sched.h>
#include <stdio.h>
#include <string.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <sys/wait.h>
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

#ifdef WED_PRODUCT
/* The guest has only lo. Linux accepts an unsupported offload hook here,
 * so flags offload alone is deliberately insufficient for qualification. */
enum nft_result { REJECT = -2, ACCEPT = -1, SOFTWARE = 0, OFFLOAD = 1 };

static void nft(const char *command, enum nft_result expected)
{
	int channel[2], status;
	char output[2048];
	size_t len = 0;
	pid_t child;

	CHECK(!pipe2(channel, O_CLOEXEC));
	child = fork();
	CHECK(child >= 0);
	if (!child) {
		close(channel[0]);
		CHECK(dup2(channel[1], 1) == 1);
		execl("/nft", "nft", "-s", command, (char *)NULL);
		perror("nft");
		_exit(127);
	}
	close(channel[1]);
	for (;;) {
		ssize_t n = read(channel[0], output + len, sizeof(output) - 1 - len);

		CHECK(n >= 0);
		if (!n)
			break;
		len += n;
		CHECK(len < sizeof(output) - 1);
	}
	close(channel[0]);
	CHECK(waitpid(child, &status, 0) == child && WIFEXITED(status));
	if (expected == REJECT) {
		CHECK(WEXITSTATUS(status) == 1);
		return;
	}
	CHECK(!WEXITSTATUS(status));
	output[len] = 0;
	if (expected >= 0) {
		CHECK(strstr(output, "flowtable ft") && strstr(output, "hook ingress"));
		CHECK(strstr(output, "{ lo }") || strstr(output, "{ \"lo\" }"));
		CHECK(!!strstr(output, "flags offload") == expected);
	}
}

static void parallel_tables(void)
{
	pid_t children[2];
	int status;

	for (int i = 0; i < 2; i++) {
		children[i] = fork();
		CHECK(children[i] >= 0);
		if (!children[i]) {
			CHECK(!unshare(CLONE_NEWNET));
			nft("add table inet fw4; add flowtable inet fw4 ft { hook ingress priority 0; "
			    "devices = { wedpeer }; flags offload; }", ACCEPT);
			nft("delete table inet fw4", ACCEPT);
			_exit(0);
		}
	}
	for (int i = 0; i < 2; i++) {
		CHECK(waitpid(children[i], &status, 0) == children[i]);
		CHECK(WIFEXITED(status) && !WEXITSTATUS(status));
	}
}

/* Run the actual observer on the packaged tools and kernel. The guest has
 * no radio. The N/Y setting and flowtable flags alone cannot prove offload. */
static void observe(void)
{
	int status;
	pid_t child = fork();

	CHECK(child >= 0);
	if (!child) {
		int fd = open("/request", O_RDONLY);

		CHECK(fd >= 0 && dup2(fd, 0) == 0);
		execle("/bin/busybox", "busybox", "ash", "/read.sh", "", (char *)NULL,
		       (char *[]){ "PATH=/bin:/", NULL });
		_exit(127);
	}
	CHECK(waitpid(child, &status, 0) == child && WIFEXITED(status) && !WEXITSTATUS(status));
}

static void flowtables(int release)
{
	for (int hw = SOFTWARE; hw <= OFFLOAD; hw++) {
		nft(hw ? "add table inet fw4; add flowtable inet fw4 ft { hook ingress priority 0; devices = { lo }; flags offload; }" :
			 "add table inet fw4; add flowtable inet fw4 ft { hook ingress priority 0; devices = { lo }; }", ACCEPT);
		nft("add chain inet fw4 forward { type filter hook forward priority 0; }"
		    "; add rule inet fw4 forward meta l4proto tcp flow add @ft", ACCEPT);
		nft("list flowtable inet fw4 ft", hw);
		puts("WED-OBSERVE-BEGIN");
		observe();
		puts("WED-OBSERVE-END");
		nft("delete table inet fw4", ACCEPT);
	}
	if (release) {
		puts("WED-FLOWTABLE-PASS");
		return;
	}
	/* Compare C and Rust in the same bind. Reverse teardown for the
	 * second table, so NETDEV_UNREGISTER must unbind each callback. */
	load("wed_tc", 0);
	/* Force the last port to reject the bind, then retry identical names. */
	nft("add table inet fw4; add flowtable inet fw4 ft { hook ingress priority 0; "
	    "devices = { wedtest0, wedtest1, wedtest2 }; flags offload; }", REJECT);
	nft("add table inet fw4; add flowtable inet fw4 ft { hook ingress priority 0; "
	    "devices = { wedtest0, wedtest1 }; flags offload; }", ACCEPT);
	nft("add table inet second; add flowtable inet second ft2 { hook ingress priority 1; "
	    "devices = { wedtest0, wedtest1 }; flags offload; }", ACCEPT);
	nft("delete table inet fw4", ACCEPT);
	parallel_tables();
	unload("wed_tc");
	nft("delete table inet second", ACCEPT);
	puts("WED-FLOWTABLE-PASS");
}
#endif

static const char * const modules[] = {
	"compat", "cfg80211", "mac80211", "mt76", "mt76_connac_lib", "mt7915e",
#ifdef WED_PRODUCT
	"libcrc32c", "nfnetlink", "nf_defrag_ipv4", "nf_defrag_ipv6", "nf_conntrack",
	"nf_nat", "nf_tables", "nf_flow_table", "nf_flow_table_inet", "nft_flow_offload"
#endif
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
	int release = !access("/release", F_OK);

	CHECK(getpid() == 1);
	/* The unmodified Filogic kernel has no PL011 console. */
	if (!access("/dev/kmsg", F_OK)) {
		int log = open("/dev/kmsg", O_WRONLY);

		CHECK(log >= 0 && dup2(log, 1) == 1 && dup2(log, 2) == 2);
	}
	setbuf(stdout, NULL);
	/* No regulatory.db or userspace firmware helper in this guest. */
	CHECK(!mount("proc", "/proc", "proc", 0, NULL));
#ifdef WED_PRODUCT
	CHECK(!mount("sysfs", "/sys", "sysfs", 0, NULL));
#endif
	int fallback = open("/proc/sys/kernel/firmware_config/ignore_sysfs_fallback", O_WRONLY);
	CHECK(fallback >= 0 && write(fallback, "1", 1) == 1 && !close(fallback));
	for (round = 0; round < 3; round++) {
		for (i = 0; i < COUNT; i++) {
			if (!release && !round && i == 3) {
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
			if (!release && !round && i == 4) {
				puts("WED-ABI-BEGIN");
				load("other_connac", ENOENT);
				puts("WED-ABI-END");
			}
			load(modules[i], 0);
		}
		check_modules(round, 1);
#ifdef WED_PRODUCT
		flowtables(release);
#endif
		while (i--)
			unload(modules[i]);
		check_modules(round, 0);
	}
	puts("WED-MODULES-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
