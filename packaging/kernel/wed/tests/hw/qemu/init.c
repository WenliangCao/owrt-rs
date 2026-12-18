// SPDX-License-Identifier: GPL-2.0-only
/* PID 1 in an isolated virt guest. The module tests run during insertion. */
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
	int fd = open("/wed_irq_test.ko", O_RDONLY);
	if (fd < 0 || syscall(SYS_finit_module, fd, "", 0) || close(fd) ||
	    syscall(SYS_delete_module, "wed_irq_test", O_NONBLOCK)) {
		printf("WED-FAIL module operation errno=%d\n", errno);
		return 1;
	}
	puts("WED-IRQ-PASS");
	reboot(RB_POWER_OFF);
	return 0;
}
