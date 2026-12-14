/* VM-only launch benchmark. Jailer and payload are unmodified. */
#define _GNU_SOURCE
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

static void batch(const char *test, int row, char tag, int runs)
{
    char *jail = tag == 'R' ? "/sbin/ujail-rs" : "/sbin/ujail-c";
    char *argv[40] = { jail };
    char paths[12][48];
    int n = 1;
    if (!strcmp(test, "caps")) {
        argv[n++] = "-C";
        argv[n++] = "/etc/capabilities/wpad.json";
    } else {
        argv[n++] = "-p";
        if (!strcmp(test, "aliases")) {
            for (int i = 0; i < 12; ++i) {
                snprintf(paths[i], sizeof(paths[i]), "/bin/true:/bin/alias%d", i);
                argv[n++] = "-r";
                argv[n++] = paths[i];
            }
        }
    }
    argv[n++] = "--";
    argv[n++] = "/bin/true";
    argv[n] = NULL;
    int sink = open("/dev/null", O_WRONLY | O_CLOEXEC);
    if (sink < 0)
        exit(22);
    long long cpu = 0, start = usec();
    long peak = 0;
    for (int i = 0; i < runs; ++i) {
        struct rusage usage;
        int status = 0;
        pid_t pid = fork();
        if (pid == 0) {
            if (dup2(sink, 1) != 1 || dup2(sink, 2) != 2)
                _exit(126);
            execv(jail, argv);
            _exit(127);
        }
        if (pid < 0 || wait4(pid, &status, 0, &usage) != pid ||
            !WIFEXITED(status) || WEXITSTATUS(status)) {
            fprintf(stderr, "benchmark %s %c failed: %d\n", test, tag, status);
            exit(24);
        }
        cpu += ticks(usage.ru_utime) + ticks(usage.ru_stime);
        if (usage.ru_maxrss > peak)
            peak = usage.ru_maxrss;
    }
    long long wall = usec() - start;
    close(sink);
    printf("BENCH %s %d %c %d %lld %lld %ld\n", test, row, tag, runs, wall, cpu, peak);
}

int main(void)
{
    const char *tests[] = {"caps", "mount", "aliases"};
    const char *order = "CRCCCRRCCRRCCRRCCRRCCRRC"; /* warm, calibrate, ABBA x5 */
#ifdef UJAIL_CONTIGUOUS
    /* Original schedule: retained for replication, including failed controls. */
    for (int i = 0; i < 3; ++i)
        for (int j = 0; order[j]; ++j)
            batch(tests[i], j, order[j], j < 2 ? 1 : 8);
#else
    /* Same rows per case; give each case each position eight times. */
    for (int j = 0; order[j]; ++j)
        for (int i = 0; i < 3; ++i)
            batch(tests[(i + j) % 3], j, order[j], j < 2 ? 1 : 8);
#endif
    return 0;
}
