// SPDX-License-Identifier: GPL-2.0-only
#include <fcntl.h>
#include <errno.h>
#include <stdio.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <unistd.h>
#define CHECK(test) do { if (!(test)) { perror(#test); _exit(1); } } while (0)

static unsigned int count(const char *name)
{
	FILE *f = fopen(name, "r");
	unsigned int n;

	CHECK(f && fscanf(f, "%u", &n) == 1);
	CHECK(!fclose(f));
	return n;
}

static unsigned int mapped(void)
{
	CHECK(!count("error_count"));
	return count("nr_total_entries") - count("num_free_entries");
}

int main(void)
{
	int fd;
	unsigned int before;

	CHECK(getpid() == 1);
	setbuf(stdout, NULL);
	CHECK(!mount("debugfs", "/debug", "debugfs", 0, NULL));
	CHECK(!chdir("/debug/dma-api"));
	before = mapped();
	fd = open("/wed_life.ko", O_RDONLY);
	CHECK(fd >= 0 && !syscall(SYS_finit_module, fd, "", 0));
	CHECK(!close(fd));
	CHECK(!syscall(SYS_delete_module, "wed_life", O_NONBLOCK));
	CHECK(mapped() == before);
	/* Last case intentionally leaves DMA pinned until guest poweroff. */
	fd = open("/wed_life.ko", O_RDONLY);
	CHECK(fd >= 0 && !syscall(SYS_finit_module, fd, "quarantine=1", 0));
	CHECK(!close(fd));
	CHECK(mapped() >= before + 2048);
	CHECK(syscall(SYS_delete_module, "wed_life", O_NONBLOCK) < 0 &&
	      errno == EWOULDBLOCK);
	printf("WED pinned on failure %u mappings\n", mapped() - before);
	puts("WED-LIFE-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
