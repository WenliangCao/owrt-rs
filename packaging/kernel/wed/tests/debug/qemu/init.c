// SPDX-License-Identifier: GPL-2.0-only
/* Runs only as PID 1 in the unprivileged QEMU guest. */
#include <errno.h>
#include <fcntl.h>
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
	printf("WED-FAIL line %d: %s errno=%d\n", __LINE__, #test, errno); \
	_exit(1); } } while (0)
#define LEN(a) (sizeof(a) / sizeof((a)[0]))
#define ACTION "/sys/module/wed_mock/parameters/action"
static char c[16384], rust[16384];

static size_t contents(const char *path, char *text, size_t chunk)
{
	int fd = open(path, O_RDONLY);
	CHECK(fd >= 0);
	size_t used = 0;
	for (;;) {
		CHECK(used + chunk < sizeof(c));
		ssize_t n = read(fd, text + used, chunk);
		CHECK(n >= 0);
		if (!n)
			break;
		used += n;
	}
	text[used] = 0;
	CHECK(close(fd) == 0);
	return used;
}

static void send_value(const char *path, const char *value)
{
	int fd = open(path, O_WRONLY);
	CHECK(fd >= 0);
	CHECK(write(fd, value, strlen(value)) == (ssize_t)strlen(value));
	CHECK(close(fd) == 0);
}

static void compare(int version)
{
	const char *names[] = { "txinfo", "rxinfo", "amsdu", "rtqm", "rro" };
	int count = version == 1 ? 1 : version == 2 ? 2 : 5;
	size_t bytes = 0;
	for (int n = 0; n < count; n++) {
		char a[64], b[64];
		snprintf(a, sizeof(a), "wed0/%s", names[n]);
		snprintf(b, sizeof(b), "wed1/%s", names[n]);
		size_t size = contents(a, c, 4096);
		CHECK(size && contents(b, rust, 37) == size && !memcmp(c, rust, size));
		if (!strcmp(names[n], "amsdu"))
			CHECK(size > 4096); /* seq_file growth and repeated show */
		int fd = open(b, O_RDONLY);
		CHECK(fd >= 0 && lseek(fd, size - 23, SEEK_SET) == size - 23);
		CHECK(read(fd, rust, 23) == 23 && !memcmp(c + size - 23, rust, 23));
		CHECK(close(fd) == 0);
		bytes += size;
	}
	CHECK(contents("wed1/memory", rust, 64));
	CHECK(strstr(rust, "running 1\n"));
	CHECK(strstr(rust, "wo_tx_mapped 5\nwo_tx_peak 21\n"));
	CHECK(strstr(rust, version == 3 ? "tx_bm_desc_bytes 524288\n" : "tx_bm_desc_bytes 65536\n"));
	CHECK(strstr(rust, version == 1 ? "rx_bm_desc_bytes 0\n" : "rx_bm_desc_bytes 524288\n"));
	CHECK(strstr(rust, version == 3 ? "rro_bm_desc_bytes 524288\n" : "rro_bm_desc_bytes 0\n"));
	send_value("wed1/regidx", "0x10");
	send_value("wed1/regval", "0xabcde123");
	CHECK(contents("wed1/regidx", rust, 64) && !strcmp(rust, "16\n"));
	CHECK(contents("wed1/regval", rust, 64) && !strcmp(rust, "0xabcde123\n"));
	printf("WED v%d matched %d files, %zu bytes\n", version, count, bytes);
}

/* The fixture's action waits for a paused regmap callback before proceeding.
 * Use one read syscall so that active debugfs access completes before removal.
 */
static void overlap(const char *action)
{
	pid_t pid = fork();
	CHECK(pid >= 0);
	if (!pid) {
		int fd = open("wed1/txinfo", O_RDONLY);
		CHECK(fd >= 0 && read(fd, rust, sizeof(rust)) > 0);
		CHECK(close(fd) == 0);
		_exit(0);
	}
	send_value(ACTION, action);
	int status;
	CHECK(waitpid(pid, &status, 0) == pid && status == 0);
}

static void lifetime(void)
{
	int fds[] = { open("wed1/txinfo", O_RDONLY), open("wed1/memory", O_RDONLY),
		      open("wed1/regidx", O_RDWR), open("wed1/regval", O_RDWR) };
	for (int i = 0; i < LEN(fds); i++)
		CHECK(fds[i] >= 0);
	send_value(ACTION, "fail");
	CHECK(read(fds[0], rust, 1) == -1 && errno == EIO);
	CHECK(read(fds[1], rust, 1) == -1 && errno == EIO);
	CHECK(read(fds[3], rust, 1) == -1 && errno == EIO);
	send_value(ACTION, "resume");
	/* Leave data buffered in seq_file and simple_attr at removal. */
	for (int i = 0; i < LEN(fds); i++)
		CHECK(read(fds[i], rust, 1) == 1);
	send_value(ACTION, "pause");
	overlap("detach");
	CHECK(!contents("wed1/txinfo", rust, 64) && !contents("wed1/memory", rust, 64));
	send_value(ACTION, "reattach");
	overlap("remove");
	for (int i = 0; i < LEN(fds); i++) {
		CHECK(read(fds[i], rust, 1) == -1 && errno == EIO);
		if (i < 2)
			CHECK(lseek(fds[i], 0, SEEK_SET) == -1 && errno == EIO);
		else
			CHECK(write(fds[i], "0", 1) == -1 && errno == EIO);
		CHECK(close(fds[i]) == 0);
	}
}

int main(void)
{
	if (getpid() != 1)
		return 1;
	setbuf(stdout, NULL);
	CHECK(mount("sysfs", "/sys", "sysfs", 0, NULL) == 0);
	CHECK(mount("debugfs", "/debug", "debugfs", 0, NULL) == 0);
	CHECK(chdir("/debug") == 0);
	for (int v = 1; v <= 3; v++) {
		char params[32];
		snprintf(params, sizeof(params), "version=%d", v);
		int fd = open("/wed_mock.ko", O_RDONLY);
		CHECK(fd >= 0 && syscall(SYS_finit_module, fd, params, 0) == 0);
		CHECK(close(fd) == 0);
		compare(v);
		lifetime();
		CHECK(syscall(SYS_delete_module, "wed_mock", O_NONBLOCK) == 0);
	}
	puts("WED-DEBUGFS-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
