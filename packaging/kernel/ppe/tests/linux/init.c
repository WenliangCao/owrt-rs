// SPDX-License-Identifier: GPL-2.0-only
/* PID 1 for an offline disposable virt guest. Not linked into the product. */
#define _GNU_SOURCE
#include <fcntl.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <stdio.h>
#include <unistd.h>

int main(void)
{
	int fd, kmsg;
	if (getpid() != 1)
		return 1;
	mkdir("/dev", 0755);
	mknod("/dev/kmsg", S_IFCHR | 0600, makedev(1, 11));
	kmsg = open("/dev/kmsg", O_WRONLY);
	fd = open("/ppe_lab.ko", O_RDONLY);
	if (fd < 0 || syscall(SYS_finit_module, fd, "", 0) < 0)
		dprintf(kmsg, "<3>PPE-LAB load: %m\n");
	else if (syscall(SYS_delete_module, "ppe_lab", O_NONBLOCK) < 0)
		dprintf(kmsg, "<3>PPE-LAB unload: %m\n");
	else
		dprintf(kmsg, "<5>PPE-LAB-UNLOADED\n");
	close(fd);
	close(kmsg);
	reboot(RB_POWER_OFF);
	return 1;
}
