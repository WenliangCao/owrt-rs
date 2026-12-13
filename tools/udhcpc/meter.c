/* Test-only link-time counters for the two offline replay executables.
 * No global injection or tracing; only direct allocation relocations in
 * the measured binary are counted. The ordinary timing runs omit this file.
 */
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>

static unsigned long long calls, requested;

void *__real_malloc(size_t);
void *__real_calloc(size_t, size_t);
void *__real_realloc(void *, size_t);

void *__wrap_malloc(size_t size)
{
    calls++;
    requested += size;
    return __real_malloc(size);
}
void *__wrap_calloc(size_t n, size_t size)
{
    calls++;
    requested += n * size;
    return __real_calloc(n, size);
}
void *__wrap_realloc(void *ptr, size_t size)
{
    calls++;
    requested += size;
    return __real_realloc(ptr, size);
}

static long kilobytes(const char *file, const char *entry)
{
    FILE *f = fopen(file, "r");
    long value = -1;
    char line[256];
    if (!f) return value;
    while (fgets(line, sizeof(line), f)) {
        if (strncmp(entry, line, strlen(entry)) == 0) {
            value = strtol(line + strlen(entry), NULL, 10);
            break;
        }
    }
    fclose(f);
    return value;
}

__attribute__((destructor))
static void report(void)
{
    unsigned long long count = calls, bytes = requested;
    long rss = kilobytes("/proc/self/smaps_rollup", "Rss:");
    long pss = kilobytes("/proc/self/smaps_rollup", "Pss:");
    long peak = kilobytes("/proc/self/status", "VmHWM:");
    fprintf(stderr, "alloc %llu %llu %ld %ld %ld\n", count, bytes, rss, pss, peak);
}
