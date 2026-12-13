/* Synthetic Linux/glibc callback lab only; never linked into netifd or
 * installed on the router. Compile once with -DCOUNTERS -fPIC -shared
 * and once without. Timing runs never load the allocation counter. */
#define _GNU_SOURCE
#include <errno.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#ifdef COUNTERS
#include <stdatomic.h>

struct counts {
    _Atomic uint64_t images;
    _Atomic uint64_t calls;
    _Atomic uint64_t bytes;
};

static struct counts *counts;

__attribute__((constructor))
static void start(void)
{
    char *value = getenv("WAN_MEASURE_FD");
    if (!value)
        return;
    int fd = atoi(value);
    struct stat s;
    if (fd < 3 || fstat(fd, &s) || !S_ISREG(s.st_mode) || s.st_size != sizeof(*counts))
        _exit(80);
    void *p = mmap(NULL, sizeof(*counts), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (p == MAP_FAILED)
        _exit(81);
    counts = p;
    atomic_fetch_add_explicit(&counts->images, 1, memory_order_relaxed);
}

static void count(size_t n)
{
    if (counts) {
        atomic_fetch_add_explicit(&counts->calls, 1, memory_order_relaxed);
        atomic_fetch_add_explicit(&counts->bytes, n, memory_order_relaxed);
    }
}

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);

void *malloc(size_t n)
{
    count(n);
    return __libc_malloc(n);
}

void *calloc(size_t n, size_t m)
{
    count(n * m);
    return __libc_calloc(n, m);
}

void *realloc(void *old, size_t n)
{
    count(n);
    return __libc_realloc(old, n);
}

#else
/* A tiny parent avoids counting a forked Python process's high-water RSS
 * against the callback. wait4 includes CPU of waited-for descendants; maxrss
 * is the largest individual high-water mark, not a simultaneous PSS sum. */
static int64_t monotonic(void)
{
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t))
        exit(82);
    return t.tv_sec * INT64_C(1000000000) + t.tv_nsec;
}

int main(int argc, char **argv)
{
    if (argc < 3)
        return 2;
    int n = atoi(argv[1]);
    if (n < 1 || n > 100)
        return 2;
    for (int i = 0; i < n; ++i) {
        struct rusage usage;
        int status;
        int64_t before = monotonic();
        pid_t pid = fork();
        if (pid == -1)
            return 3;
        if (!pid) {
            execv(argv[2], &argv[2]);
            _exit(4);
        }
        pid_t result;
        do {
            result = wait4(pid, &status, 0, &usage);
        } while (result == -1 && errno == EINTR);
        int64_t elapsed = monotonic() - before;
        if (result != pid || !WIFEXITED(status) || WEXITSTATUS(status))
            return 5;
        int64_t cpu = (usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) * INT64_C(1000000)
            + usage.ru_utime.tv_usec + usage.ru_stime.tv_usec;
        printf("%" PRId64 ",%" PRId64 ",%ld,%ld,%ld,%ld\n", cpu, elapsed,
            usage.ru_maxrss, usage.ru_minflt, usage.ru_nvcsw, usage.ru_nivcsw);
    }
    return 0;
}
#endif
