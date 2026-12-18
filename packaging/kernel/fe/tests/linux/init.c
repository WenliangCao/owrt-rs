// SPDX-License-Identifier: GPL-2.0-only
/* PID 1 only in the NIC-less, diskless test guest. */
#define _GNU_SOURCE
#include <fcntl.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <unistd.h>

int main(void)
{
	int fd;

	if (getpid() != 1)
		return 1;
	mkdir("/dev", 0755);
	mknod("/dev/kmsg", S_IFCHR | 0600, makedev(1, 11));
	fd = open("/dev/kmsg", O_WRONLY);
	if (fd >= 0) {
		static const char ready[] = "<5>FE-GUEST-READY\n";

		if (write(fd, ready, sizeof(ready) - 1) < 0)
			return 1;
		close(fd);
	}
	reboot(RB_POWER_OFF);
	return 1;
}
