// SPDX-License-Identifier: GPL-2.0-only
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <unistd.h>
#define CHECK(test) do { if (!(test)) { perror(#test); _exit(1); } } while (0)

static unsigned int counter(const char *name)
{
	FILE *f = fopen(name, "r");
	unsigned int n;

	CHECK(f && fscanf(f, "%u", &n) == 1);
	CHECK(!fclose(f));
	return n;
}

static unsigned int mappings(void)
{
	CHECK(!counter("error_count"));
	return counter("nr_total_entries") - counter("num_free_entries");
}

static void load(const char *name, const char *args)
{
	int fd = open(name, O_RDONLY);

	CHECK(fd >= 0 && !syscall(SYS_finit_module, fd, args, 0));
	CHECK(!close(fd));
}

static void pinned(void)
{
	CHECK(syscall(SYS_delete_module, "wed_life", O_NONBLOCK) < 0 &&
	      errno == EWOULDBLOCK);
}

static void radio(const char *args)
{
	load("/wed_radio.ko", args);
	pinned();
	CHECK(!syscall(SYS_delete_module, "wed_radio", O_NONBLOCK));
}

int main(void)
{
	unsigned int before, after, i;

	CHECK(getpid() == 1);
	setbuf(stdout, NULL);
	CHECK(!mount("debugfs", "/debug", "debugfs", 0, NULL));
	CHECK(!chdir("/debug/dma-api"));
	before = mappings();
	load("/wed_life.ko", "split=1");
	radio("wed_enable=0 expected=0");
	radio("mismatch=1 expected=0");
	radio("mismatch=2 expected=0");
	radio("mismatch=3 expected=0");
	CHECK(mappings() == before);
	radio("");
	for (i = 0; i < 8; i++) {
		radio("domain=0");
		radio("domain=1 slot=1");
		CHECK(mappings() == before);
	}
	CHECK(!syscall(SYS_delete_module, "wed_life", O_NONBLOCK));
	CHECK(mappings() == before);
	load("/wed_life.ko", "split=1 fail_attach=1");
	radio("expected=-133");
	pinned();
	after = mappings();
	CHECK(after >= before + 2048);
	radio("retry=1 expected=-133");
	radio("retry=1 mismatch=1 expected=-133");
	radio("retry=1 wed_enable=0 expected=-133");
	CHECK(mappings() == after);
	/* PCI0 spills into slot 1. Its isolation must not block PCI1 in slot 2. */
	radio("domain=0 slot=1 poison=1");
	pinned();
	radio("domain=0 retry=1 expected=-133");
	radio("domain=0 retry=1 wed_enable=0 expected=-133");
	radio("domain=1 slot=2 poison=1");
	pinned();
	radio("domain=1 retry=1 expected=-133");
	radio("domain=1 retry=1 wed_enable=0 expected=-133");
	CHECK(mappings() >= after + 4096);
	printf("WED isolated AXI and PCI0/1 with %u held mappings\n", mappings() - before);
	puts("WED-RELOAD-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
