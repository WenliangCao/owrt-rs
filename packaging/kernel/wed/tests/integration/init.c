// SPDX-License-Identifier: GPL-2.0-only
/* PID 1 of the isolated virt guest. No radios or firmware are present. */
#include <errno.h>
#include <fcntl.h>
#include <sys/mount.h>
#include <stdio.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <unistd.h>

#define CHECK(expr) do { if (!(expr)) { perror(#expr); _exit(1); } } while (0)

int main(void)
{
	static const char * const modules[] = {
		"compat", "cfg80211", "mac80211", "mt76", "mt76_connac_lib", "mt7915e"
	};
	int i, round;

	CHECK(getpid() == 1);
	setbuf(stdout, NULL);
	/* No regulatory.db or userspace firmware helper in this guest. */
	CHECK(!mount("proc", "/proc", "proc", 0, NULL));
	int fallback = open("/proc/sys/kernel/firmware_config/ignore_sysfs_fallback", O_WRONLY);
	CHECK(fallback >= 0 && write(fallback, "1", 1) == 1 && !close(fallback));
	for (round = 0; round < 3; round++) {
		for (i = 0; i < sizeof(modules) / sizeof(modules[0]); i++) {
			int fd = open(modules[i], O_RDONLY);

			printf("load %s\n", modules[i]);
			CHECK(fd >= 0 && !syscall(SYS_finit_module, fd, "", 0));
			CHECK(!close(fd));
		}
		while (i--) {
			int retries = 100;

			printf("unload %s\n", modules[i]);
			while (syscall(SYS_delete_module, modules[i], O_NONBLOCK)) {
				CHECK(errno == EAGAIN && retries-- > 0);
				usleep(10000);
			}
		}
	}
	puts("WED-MODULES-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
