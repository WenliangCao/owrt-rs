/* Disposable Linux VM only. Observe the policy of this ordinary payload.
 * Never set privileges, alter control settings, or read host material. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <sys/syscall.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <unistd.h>

#define CHECK(expr) do { if (!(expr)) { \
    fprintf(stderr, "probe %s:%d: %s (%d)\n", mode, __LINE__, #expr, errno); \
    return 40; \
} } while (0)

static unsigned long long status(const char *key)
{
    FILE *f = fopen("/proc/self/status", "r");
    char line[256];
    if (!f)
        return UINT64_MAX;
    while (fgets(line, sizeof(line), f)) {
        if (!strncmp(line, key, strlen(key))) {
            fclose(f);
            return strtoull(line + strlen(key), NULL, 16);
        }
    }
    fclose(f);
    return UINT64_MAX;
}

static int contents(const char *file, const char *want)
{
    char buf[64];
    int fd = open(file, O_RDONLY | O_CLOEXEC);
    if (fd < 0)
        return 0;
    ssize_t n = read(fd, buf, sizeof(buf));
    close(fd);
    return n == (ssize_t)strlen(want) && !memcmp(buf, want, n);
}

static int readonly(const char *file)
{
    struct statvfs f;
    return statvfs(file, &f) == 0 && (f.f_flag & ST_RDONLY);
}

static volatile sig_atomic_t caught;
static void handle(int sig)
{
    caught = sig;
}

int main(int argc, char **argv)
{
    const char *mode = argc > 1 ? argv[1] : "none";
    struct utsname name;
    struct stat st;

    if (!strcmp(mode, "pid-quota")) {
        CHECK(contents("/etc/ujail-guest", "DISPOSABLE\n"));
        CHECK(argc == 3 && (!strcmp(argv[2], "0") || !strcmp(argv[2], "1") ||
                            !strcmp(argv[2], "128")));
        rlim_t quota = strtoul(argv[2], NULL, 10);
        struct rlimit lim = { quota, quota };
        CHECK(setrlimit(RLIMIT_FSIZE, &lim) == 0);
        execl("/sbin/ujail", "ujail", "-p", "-P", "/tmp/limited.pid", "--",
              "/bin/probe", "marker", NULL);
        return 2;
    }
    if (!strcmp(mode, "inherited-ignore")) {
        CHECK(contents("/etc/ujail-guest", "DISPOSABLE\n"));
        CHECK(signal(SIGCHLD, SIG_IGN) != SIG_ERR);
        execl("/sbin/ujail", "ujail", "-p", "--", "/bin/sh", "-c", "exit 27", NULL);
        return 2;
    }
    if (!strcmp(mode, "pause")) {
        usleep(20000);
        return 0;
    }
    if (!strcmp(mode, "caps")) {
        CHECK(argc == 3 || argc == 4);
        if (argc == 4) {
            unsigned id = (unsigned)strtoul(argv[3], NULL, 10);
            CHECK(getuid() == id && getgid() == id);
            CHECK(geteuid() == id && getegid() == id);
            CHECK(prctl(PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) == 1);
        }
        uint64_t expected = strtoull(argv[2], NULL, 16);
        CHECK(status("CapInh:") == expected);
        CHECK(status("CapPrm:") == expected);
        CHECK(status("CapBnd:") == expected);
        CHECK(status("CapAmb:") == expected);
        CHECK(status("CapEff:") == expected);
    } else if (!strcmp(mode, "ntpd")) {
        CHECK(prctl(PR_CAPBSET_READ, 25, 0, 0, 0) == 1); /* SYS_TIME */
        CHECK(prctl(PR_CAPBSET_READ, 10, 0, 0, 0) == 1); /* NET_BIND_SERVICE */
        CHECK(prctl(PR_CAPBSET_READ, 21, 0, 0, 0) == 0);
        CHECK(!stat("/var/run/ubus/ubus.sock", &st) && S_ISSOCK(st.st_mode));
        CHECK(!access("/bin/ubus", X_OK));
    } else if (!strcmp(mode, "files")) {
        CHECK(getpid() == 1);
        CHECK(!uname(&name) && !strcmp(name.nodename, "test-uts"));
        CHECK(prctl(PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) == 1);
        CHECK(contents("/sample", "shared\n"));
        CHECK(readonly("/sample") && readonly("/proc/sys") && readonly("/sys"));
        CHECK(open("/sample", O_WRONLY) == -1 && errno == EROFS);
        CHECK(!readonly("/out"));
        int fd = open("/out/result", O_CREAT | O_WRONLY, 0600);
        CHECK(fd >= 0);
        CHECK(write(fd, "ok", 2) == 2 && close(fd) == 0);
        CHECK(!stat("/dev/null", &st) && S_ISCHR(st.st_mode));
        CHECK(!access("/dev/shm", W_OK));
        CHECK(getenv("KEEP_ME") && !strcmp(getenv("KEEP_ME"), "value with spaces"));
        CHECK(!getenv("NOT_IMPORTED"));
    } else if (!strcmp(mode, "root-ro")) {
        CHECK(readonly("/"));
        CHECK(open("/new", O_CREAT | O_WRONLY, 0600) == -1 && errno == EROFS);
    } else if (!strcmp(mode, "credentials")) {
        CHECK(getuid() == 65534 && getgid() == 65534);
        CHECK(geteuid() == 65534 && getegid() == 65534);
        CHECK(status("CapEff:") == 0);
    } else if (!strcmp(mode, "map")) {
        unsigned a, b, c;
        FILE *f = fopen("/proc/self/uid_map", "r");
        CHECK(f && fscanf(f, "%u %u %u", &a, &b, &c) == 3);
        fclose(f);
        CHECK(a == 0 && b == 65534 && c == 1 && getuid() == 0);
    } else if (!strcmp(mode, "fd")) {
        CHECK(fcntl(9, F_GETFD) == -1 && errno == EBADF);
    } else if (!strcmp(mode, "log")) {
        CHECK(!stat("/dev/log", &st) && S_ISSOCK(st.st_mode));
        CHECK(!stat("/var/run/ubus/ubus.sock", &st) && S_ISSOCK(st.st_mode));
        CHECK(!access("/var/run/dnsmasq", W_OK));
    } else if (!strcmp(mode, "joined-root")) {
        CHECK(!uname(&name) && !strcmp(name.nodename, "test-join"));
        CHECK(contents("/sample", "shared\n") && readonly("/sample"));
        CHECK(getpid() != 1);
    } else if (!strcmp(mode, "join")) {
        CHECK(!uname(&name) && !strcmp(name.nodename, "test-join"));
    } else if (!strcmp(mode, "filter")) {
        CHECK(prctl(PR_GET_SECCOMP, 0, 0, 0, 0) == 2);
        CHECK(syscall(SYS_getpriority, 0, 0) == -1 && errno == EPERM);
    } else if (!strcmp(mode, "net")) {
        CHECK(getpid() == 1 && isatty(0) && isatty(1) && isatty(2));
        CHECK(!stat("/dev/console", &st) && S_ISCHR(st.st_mode));
        CHECK(readonly("/proc/sys") && !readonly("/proc/sys/net"));
        CHECK(readonly("/dev/resolv.conf.d"));
        CHECK(!uname(&name) && !strcmp(name.nodename, "vm"));
        puts("network-ready");
        fflush(stdout);
        char answer[32];
        CHECK(fgets(answer, sizeof(answer), stdin) && !strcmp(answer, "done\n"));
    } else if (!strcmp(mode, "oci")) {
        struct rlimit lim;
        CHECK(getpid() == 1);
        CHECK(!uname(&name) && !strcmp(name.nodename, "oci-host"));
        CHECK(!getrlimit(RLIMIT_NOFILE, &lim) && lim.rlim_cur == 32 && lim.rlim_max == 64);
        CHECK(getenv("FROM_BUNDLE") && !strcmp(getenv("FROM_BUNDLE"), "1"));
        CHECK(prctl(PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) == 1);
        CHECK(readonly("/") && readonly("/public") && readonly("/sample"));
        CHECK(contents("/sample", "shared\n"));
        CHECK(!stat("/hidden", &st) && S_ISREG(st.st_mode) && st.st_size == 0 && (st.st_mode & 0777) == 0);
        CHECK(open("/hidden", O_RDONLY) == -1 && errno == EACCES);
        CHECK(status("CapEff:") == 0);
        CHECK(!stat("/dev/lab-null", &st) && S_ISCHR(st.st_mode));
    } else if (!strcmp(mode, "restrictions")) {
        CHECK(!uname(&name) && !strcmp(name.domainname, "guest-scope"));
        CHECK(prctl(PR_GET_SECCOMP, 0, 0, 0, 0) == 2);
        CHECK(syscall(SYS_getpriority, 0, 0) == -1 && errno == EPERM);
        /* A one-process cgroup is already full with the ordinary payload.
         * Make one attempt. Reap any unexpected child before reporting failure. */
        pid_t pid = fork();
        if (pid == 0)
            _exit(0);
        if (pid > 0) {
            waitpid(pid, NULL, 0);
            return 40;
        }
        CHECK(errno == EAGAIN);
    } else if (!strcmp(mode, "blocked-device")) {
        CHECK(open("/dev/zero", O_RDONLY) == -1 && errno == EPERM);
        CHECK(open("/dev/null", O_RDONLY) >= 0);
    } else if (!strcmp(mode, "ready") || !strcmp(mode, "ignore")) {
        signal(SIGTERM, !strcmp(mode, "ready") ? handle : SIG_IGN);
        signal(SIGUSR1, handle);
        puts("probe-ready");
        fflush(stdout);
        for (int i = 0; i < 250 && !caught; ++i)
            usleep(20000);
        return caught == SIGUSR1 ? 42 : caught == SIGTERM ? 43 : 44;
    } else if (!strcmp(mode, "marker")) {
        puts("PAYLOAD-STARTED");
        return 0;
    } else {
        return 41;
    }
    printf("observed %s\n", mode);
    return 0;
}
