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
