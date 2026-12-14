/* Test-only link-time counters. No interposition in a running process.
 * Count direct executable allocation requests, NOT calls within shared
 * objects, the post-clone child, loader, or kernel. Totals are not RSS. */
#define _GNU_SOURCE
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static size_t requests, bytes;
static pid_t parent;

static void record(size_t amount)
{
    ++requests;
    bytes += amount;
}

__attribute__((constructor))
static void startup(void)
{
    parent = getpid();
}

__attribute__((destructor))
static void finished(void)
{
    if (getpid() == parent)
        fprintf(stderr, "DIRECT %zu %zu\n", requests, bytes);
}

void *__real_malloc(size_t);
void *__wrap_malloc(size_t size)
{
    record(size);
    return __real_malloc(size);
}
void *__real_calloc(size_t, size_t);
void *__wrap_calloc(size_t count, size_t size)
{
    record(count * size);
    return __real_calloc(count, size);
}
void *__real_realloc(void *, size_t);
void *__wrap_realloc(void *ptr, size_t size)
{
    record(size);
    return __real_realloc(ptr, size);
}
int __real_posix_memalign(void **, size_t, size_t);
int __wrap_posix_memalign(void **out, size_t align, size_t size)
{
    record(size);
    return __real_posix_memalign(out, align, size);
}
char *__real_strdup(const char *);
char *__wrap_strdup(const char *s)
{
    record(strlen(s) + 1);
    return __real_strdup(s);
}
char *__real_strndup(const char *, size_t);
char *__wrap_strndup(const char *s, size_t n)
{
    record(strnlen(s, n) + 1);
    return __real_strndup(s, n);
}
int __wrap_asprintf(char **out, const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    int len = vasprintf(out, fmt, ap);
    va_end(ap);
    if (len >= 0)
        record((size_t)len + 1);
    return len;
}
