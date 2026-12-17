// SPDX-License-Identifier: GPL-2.0-only
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <unistd.h>

int main(void)
{
	if (getpid() != 1)
		return 1;
	setbuf(stdout, NULL);
	for (int i = 0; i < 2; i++) {
		int fd = open("/ppe_lifecycle.ko", O_RDONLY);
		if (fd < 0 || syscall(SYS_finit_module, fd, "", 0) || close(fd) ||
		    syscall(SYS_delete_module, "ppe_lifecycle", O_NONBLOCK)) {
			printf("PPE-HW-FAIL module errno=%d\n", errno);
			return 1;
		}
	}
	puts("PPE-HW-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
