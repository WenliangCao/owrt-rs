// SPDX-License-Identifier: GPL-2.0-only
/* ARM64 initramfs init. No NIC, disk, persistent writes or host module loads. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <sched.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

#define CHECK(test) do { if (!(test)) { \
	dprintf(1, "PPE-DEBUG-FAIL line %d %s (%d)\n", __LINE__, #test, errno); \
	reboot(RB_POWER_OFF); _exit(1); } } while (0)

static char reference[8 * 1024 * 1024];

static void command(const char *s)
{
	int fd = open("/debug/scenario", O_WRONLY);

	CHECK(fd >= 0 && write(fd, s, strlen(s)) == (ssize_t)strlen(s));
	CHECK(close(fd) == 0);
}

static unsigned int calls(void)
{
	char buf[32] = {};
	int fd = open("/debug/scenario", O_RDONLY);

	CHECK(fd >= 0 && read(fd, buf, sizeof(buf) - 1) > 0);
	CHECK(close(fd) == 0);
	return strtoul(buf, NULL, 10);
}

static void view(const char *scenario, const char *name, unsigned int expected)
{
	char path[64], buf[7919];
	unsigned int lines = 0;
	size_t len = 0, offset = 0;
	struct stat st;
	ssize_t n;
	int a, b;

	command(scenario);
	snprintf(path, sizeof(path), "/debug/ppe0/%s", name);
	a = open(path, O_RDONLY);
	snprintf(path, sizeof(path), "/debug/ppe1/%s", name);
	b = open(path, O_RDONLY);
	CHECK(a >= 0 && b >= 0 && fstat(b, &st) == 0 && (st.st_mode & 0777) == 0444);
	while ((n = read(a, reference + len, sizeof(reference) - len)) > 0)
		len += n;
	CHECK(n == 0 && len < sizeof(reference));
	while ((n = read(b, buf, sizeof(buf))) > 0) {
		CHECK(offset + n <= len && !memcmp(reference + offset, buf, n));
		for (ssize_t i = 0; i < n; ++i)
			lines += buf[i] == '\n';
		offset += n;
	}
	CHECK(n == 0 && offset == len && lines == expected);
	if (len && expected < 16384) {
		CHECK(lseek(a, 11, SEEK_SET) == 11 && lseek(b, 11, SEEK_SET) == 11);
		CHECK(read(a, reference, 173) == 173 && read(b, buf, 173) == 173);
		CHECK(!memcmp(reference, buf, 173));
	}
	CHECK(close(a) == 0 && close(b) == 0);
	unsigned int transactions = calls();
	CHECK(expected ? transactions > expected : transactions == 0);
	dprintf(1, "PPE-DEBUG %s %s bytes=%zu rows=%u mib=%u\n",
		scenario, name, len, lines, transactions);
}

static void join(pid_t child)
{
	int status;

	CHECK(waitpid(child, &status, 0) == child && status == 0);
}

static void detach(void)
{
	const char *path = "/debug/ppe1/entries";
	int stale = open(path, O_RDONLY), status;
	pid_t reader, remover;
	char buf[32];

	CHECK(stale >= 0);
	command("6");
	CHECK(read(stale, buf, sizeof(buf)) == 0);
	command("7");
	reader = fork();
	CHECK(reader >= 0);
	if (!reader) {
		int fd = open(path, O_RDONLY);
		CHECK(fd >= 0 && read(fd, buf, sizeof(buf)) > 0);
		_exit(0);
	}
	command("8");
	remover = fork();
	CHECK(remover >= 0);
	if (!remover) {
		command("9");
		_exit(0);
	}
	/* Once unlinked the full proxy rejects a seek on another old FD.
	 * The removal itself must still be waiting for the active read.
	 */
	while (lseek(stale, 0, SEEK_SET) == 0)
		sched_yield();
	CHECK(errno == EIO);
	CHECK(waitpid(remover, &status, WNOHANG) == 0);
	command("10");
	join(reader);
	join(remover);
	CHECK(open(path, O_RDONLY) < 0 && errno == ENOENT);
	command("11");
	CHECK(read(stale, buf, sizeof(buf)) < 0 && errno == EIO);
	int fresh = open(path, O_RDONLY);
	CHECK(fresh >= 0 && read(fresh, buf, sizeof(buf)) > 0);
	CHECK(close(fresh) == 0 && close(stale) == 0);
}

int main(void)
{
	int fd = open("/ppe_views.ko", O_RDONLY);

	CHECK(mount("debugfs", "/debug", "debugfs", 0, 0) == 0);
	CHECK(fd >= 0 && syscall(SYS_finit_module, fd, "", 0) == 0);
	CHECK(close(fd) == 0);
	view("1", "entries", 24);
	view("1", "bind", 8);
	view("2", "entries", 96);
	view("2", "bind", 32);
	view("3", "entries", 96);
	view("3", "bind", 32);
	view("4", "entries", 0);
	view("4", "bind", 0);
	view("5", "entries", 16384);
	view("5", "bind", 16384);
	detach();
	CHECK(syscall(SYS_delete_module, "ppe_views", O_NONBLOCK) == 0);
	CHECK(access("/debug/ppe1", F_OK) == -1 && errno == ENOENT);
	dprintf(1, "PPE-DEBUG-PASS\n");
	reboot(RB_POWER_OFF);
	return 1;
}
