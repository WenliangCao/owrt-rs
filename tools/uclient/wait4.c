/* Host observer only. Do not fork the measured child from a Python heap:
 * wait4 can otherwise reflect the parent interpreter's resident high water. */
#define _GNU_SOURCE
#include <errno.h>
#include <inttypes.h>
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static int64_t now(void)
{
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t))
        return -1;
    return (int64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

int main(int argc, char **argv)
{
    if (argc < 2)
        return 2;
    struct rusage usage;
    int status;
    const char *path = argv[1];
    argv[1] = "wget";
    const int64_t start = now();
    pid_t pid = fork();
    if (pid < 0)
        return 3;
    if (!pid) {
        execv(path, argv + 1);
        _exit(127);
    }
    while (wait4(pid, &status, 0, &usage) < 0)
        if (errno != EINTR)
            return 4;
    const int64_t end = now();
    if (start < 0 || end < start || !WIFEXITED(status))
        return 5;
    const long us = (usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) * 1000000L
        + usage.ru_utime.tv_usec + usage.ru_stime.tv_usec;
    printf("%d %ld %" PRId64 " %ld\n", WEXITSTATUS(status), us, end - start, usage.ru_maxrss);
    return 0;
}
