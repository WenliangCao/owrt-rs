// SPDX-License-Identifier: GPL-2.0-only
#include <fcntl.h>
#include <stdio.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <unistd.h>

int main(void)
{
	int fd;

	if (getpid() != 1)
		return 1;
	setbuf(stdout, NULL);
	fd = open("/wed_recovery.ko", O_RDONLY);
	if (fd < 0 || syscall(SYS_finit_module, fd, "", 0) || close(fd) ||
	    syscall(SYS_delete_module, "wed_recovery", O_NONBLOCK)) {
		perror("WED-FAIL recovery module");
		return 1;
	}
	puts("WED-RECOVERY-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
