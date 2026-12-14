/* Only linked into the diagnostic copies, never the timed or packaged programs. */
#include "../udhcpc/meter.c"
#include <unistd.h>

static unsigned forks;

pid_t __real_fork(void);

pid_t __wrap_fork(void)
{
    pid_t pid = __real_fork();
    if (pid > 0)
        forks++;
    return pid;
}

__attribute__((destructor))
static void details(void)
{
    long anon = kilobytes("/proc/self/smaps_rollup", "Pss_Anon:");
    long file = kilobytes("/proc/self/smaps_rollup", "Pss_File:");
    fprintf(stderr, "io %u %ld %ld\n", forks, anon, file);
}

#ifdef CGI_PRODUCER
#include <fcntl.h>

/* The Rust worker changes its process image rather than returning to
 * main. Sample immediately before that call. Preserve a diagnostic-only
 * output descriptor across stderr redirection but NOT across exec. */
static int sink = -1;
__attribute__((constructor))
static void save_sink(void)
{
    sink = fcntl(STDERR_FILENO, F_DUPFD_CLOEXEC, 3);
}

void producer_snapshot(void)
{
    unsigned long long count = calls, bytes = requested;
    long rss = kilobytes("/proc/self/smaps_rollup", "Rss:");
    long pss = kilobytes("/proc/self/smaps_rollup", "Pss:");
    long peak = kilobytes("/proc/self/status", "VmHWM:");
    long anon = kilobytes("/proc/self/smaps_rollup", "Pss_Anon:");
    long file = kilobytes("/proc/self/smaps_rollup", "Pss_File:");
    dprintf(sink, "alloc %llu %llu %ld %ld %ld\nio %u %ld %ld\n",
            count, bytes, rss, pss, peak, forks, anon, file);
}
#endif
