/* SPDX-License-Identifier: MIT OR Apache-2.0
 * Guest-only observability. No entropy reads, traces of payloads or path
 * parameters. Only fixed workload IDs, counters and statuses reach fd 3. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static void check(int ok)
{
    if (!ok) {
        dprintf(3, "LAB probe_error %d\n", errno);
        _exit(80);
    }
}

static uint64_t usec(struct timeval t)
{
    return t.tv_sec * 1000000ULL + t.tv_usec;
}

static uint64_t now(void)
{
    struct timespec t;
    check(clock_gettime(CLOCK_MONOTONIC, &t) == 0);
    return t.tv_sec * 1000000ULL + t.tv_nsec / 1000;
}

static long tasks(void)
{
    FILE *f = fopen("/proc/stat", "r");
    long n = -1;
    char line[256];
    check(f != NULL);
    while (fgets(line, sizeof(line), f))
        if (sscanf(line, "processes %ld", &n) == 1) break;
    fclose(f);
    check(n >= 0);
    return n;
}

static const char *const cmd = "/usr/bin/getrandom";

static void bench(int variant, int block, int slot)
{
    const char *args[] = { "1", "512", "65536" };
    for (int kind = 0; kind < 6; ++kind) {
        if (kind >= 3) {
            FILE *config = fopen("/etc/config/system", "w");
            check(config != NULL);
            fputs("config system\n", config);
            if (kind != 4)
                fputs("  option urandom_seed '/etc/custom.seed'\n", config);
            check(fclose(config) == 0);
            if (kind == 3)
                check(unlink("/etc/urandom.seed") == 0 || errno == ENOENT);
            else
                check(access("/etc/urandom.seed", F_OK) == 0);
        }
        struct rusage ru;
        long previous = tasks();
        uint64_t start = now();
        pid_t child = fork();
        check(child >= 0);
        if (!child) {
            close(3);
            if (kind < 3)
                execl(cmd, cmd, args[kind], (char *)NULL);
            else if (kind < 5)
                execl("/sbin/urandom_seed", "/sbin/urandom_seed", (char *)NULL);
            else
                execl("/bin/sh", "/bin/sh", "/preload", (char *)NULL);
            _exit(127);
        }
        int status;
        check(wait4(child, &status, 0, &ru) == child);
        uint64_t elapsed = now() - start;
        check(WIFEXITED(status) && WEXITSTATUS(status) == 0);
        dprintf(3, "LAB cost %d %d %d %d %llu %llu %ld %ld %ld %ld\n",
                variant, block, slot, kind,
                (unsigned long long)(usec(ru.ru_utime) + usec(ru.ru_stime)),
                (unsigned long long)elapsed, ru.ru_maxrss, ru.ru_nvcsw, ru.ru_nivcsw, tasks() - previous);
    }
}

static long field(pid_t pid, const char *file, const char *name)
{
    char path[80], line[256];
    snprintf(path, sizeof(path), "/proc/%d/%s", pid, file);
    FILE *stream = fopen(path, "r");
    long value = -1;
    if (stream) {
        while (fgets(line, sizeof(line), stream))
            if (!strncmp(line, name, strlen(name))) {
                value = strtol(line + strlen(name), NULL, 10);
                break;
            }
        fclose(stream);
    }
    return value;
}

/* Accumulated process CPU before the ready-idle window. Use the
 * per-process clock, not the wall time of ash's readiness checks. */
static long process_ns(pid_t pid)
{
    clockid_t clock;
    struct timespec value;
    if (clock_getcpuclockid(pid, &clock) || clock_gettime(clock, &value))
        return -1;
    return value.tv_sec * 1000000000L + value.tv_nsec;
}

static void idle(pid_t pid, int variant)
{
    long before = field(pid, "status", "voluntary_ctxt_switches:");
    long a = field(pid, "schedstat", "");
    long cpu_before = process_ns(pid);
    check(kill(pid, 0) == 0);
    struct timespec t = { 2, 0 };
    while (nanosleep(&t, &t)) check(errno == EINTR);
    long cpu_after = process_ns(pid);
    long b = field(pid, "schedstat", "");
    long after = field(pid, "status", "voluntary_ctxt_switches:");
    long rss = field(pid, "status", "VmRSS:");
    long pss = field(pid, "smaps_rollup", "Pss:");
    long high = field(pid, "status", "VmHWM:");
    check(rss > 0 && high >= rss);
    dprintf(3, "LAB idle %d %ld %ld %ld %ld %ld %ld %ld\n",
            variant, rss, pss, high, before < 0 || after < 0 ? -1 : after-before,
            a < 0 || b < 0 ? -1 : b-a, cpu_before,
            cpu_before < 0 || cpu_after < 0 ? -1 : cpu_after-cpu_before);
}

int main(int argc, char **argv)
{
    if (argc < 2 || getpid() == 1 || access("/etc/entropy-disposable", F_OK)) return 78;
    if (!strcmp(argv[1], "freq")) {
        uint64_t rate;
        __asm__ volatile ("mrs %0, cntfrq_el0" : "=r"(rate));
        dprintf(3, "LAB frequency %llu\n", (unsigned long long)rate);
    } else if (argc == 5 && !strcmp(argv[1], "cost")) {
        bench(atoi(argv[2]), atoi(argv[3]), atoi(argv[4]));
    } else if (argc == 4 && !strcmp(argv[1], "idle")) {
        check(atoi(argv[2]) > 1);
        idle(atoi(argv[2]), atoi(argv[3]));
    } else if (!strcmp(argv[1], "daemon")) {
        /* ash background jobs inherit ignored INT. Test the normal procd
         * dispositions, not a job-control artifact. */
        signal(SIGINT, SIG_DFL);
        signal(SIGTERM, SIG_DFL);
        sigset_t empty;
        check(sigemptyset(&empty) == 0 && sigprocmask(SIG_SETMASK, &empty, NULL) == 0);
        close(3);
        execl("/sbin/urngd", "/sbin/urngd", "-S", (char *)NULL);
        return 127;
    } else if (!strcmp(argv[1], "lock") || !strcmp(argv[1], "short")
               || !strcmp(argv[1], "interrupted")) {
        /* Do not inspect payloads. Model contention or a file size limit
         * in this one guest process; neither survives a fresh launch. */
        if (!strcmp(argv[1], "lock")) {
            int dir = open("/etc", O_DIRECTORY | O_RDONLY);
            check(dir >= 0 && flock(dir, LOCK_EX | LOCK_NB) == 0);
        } else {
            struct rlimit lim = { 127, 127 };
            signal(SIGXFSZ, !strcmp(argv[1], "short") ? SIG_IGN : SIG_DFL);
            check(setrlimit(RLIMIT_FSIZE, &lim) == 0);
        }
        close(3);
        execl("/sbin/urandom_seed", "/sbin/urandom_seed", (char *)NULL);
        return 127;
    } else if (!strcmp(argv[1], "tty")) {
        /* Never use the guest console as a random sink. The master has
         * terminal attributes, but no reader and no connection to serial. */
        int tty = posix_openpt(O_RDWR | O_NOCTTY);
        check(tty >= 0 && isatty(tty) && dup2(tty, STDOUT_FILENO) == STDOUT_FILENO);
        close(3);
        execl(cmd, cmd, "1", (char *)NULL);
        return 127;
    } else return 79;
    return 0;
}
