/* VM-only: execute an unchanged applet and account child usage with wait4.
 * No mounts, device operations, host API, generated firmware or test bypass. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static long long usec(void)
{
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts))
        exit(23);
    return 1000000LL * ts.tv_sec + ts.tv_nsec / 1000;
}

static long long ticks(struct timeval t)
{
    return 1000000LL * t.tv_sec + t.tv_usec;
}

int main(int argc, char **argv)
{
    if (argc < 5 || access("/owrt-guest-fstools", F_OK) || getppid() != 1)
        return 125;
    int count = atoi(argv[2]), expected = atoi(argv[3]);
    if (count < 1 || count > 32)
        return 126;
    int sink = open("/dev/null", O_RDWR | O_CLOEXEC);
    if (sink < 0)
        return 22;
    long long user = 0, system = 0, start = usec();
    long peak = 0, vcsw = 0, ivcsw = 0, minor = 0, major = 0;
    for (int i = 0; i < count; ++i) {
        struct rusage usage;
        int status = 0;
        pid_t pid = fork();
        if (pid == 0) {
            if (dup2(sink, 0) != 0 || dup2(sink, 1) != 1 || dup2(sink, 2) != 2)
                _exit(126);
            execv(argv[4], argv + 4);
            _exit(127);
        }
        if (pid < 0 || wait4(pid, &status, 0, &usage) != pid ||
            !WIFEXITED(status) || WEXITSTATUS(status) != expected) {
            fprintf(stderr, "benchmark %s failed: %d\n", argv[1], status);
            return 24;
        }
        user += ticks(usage.ru_utime);
        system += ticks(usage.ru_stime);
        vcsw += usage.ru_nvcsw;
        ivcsw += usage.ru_nivcsw;
        minor += usage.ru_minflt;
        major += usage.ru_majflt;
        if (usage.ru_maxrss > peak)
            peak = usage.ru_maxrss;
    }
    printf("FS:cost %s %d %lld %lld %lld %ld %ld %ld %ld %ld\n",
           argv[1], count, usec() - start, user, system, peak, vcsw, ivcsw, minor, major);
    return 0;
}
