/* Staged ubox oracle only. Kernel actions are replaced, not intercepted by
 * LD_PRELOAD or a wrapper that could accidentally reach a real syscall. */
#include <errno.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <libubox/ulog.h>

static int threshold = LOG_DEBUG;

void ulog_open(int channels, int facility, const char *ident) {}
void ulog_threshold(int t) { threshold = t; }
void ulog(int priority, const char *fmt, ...)
{
    if (priority > threshold)
        return;
    va_list ap;
    fprintf(stderr, "%d:", priority);
    va_start(ap, fmt);
    vfprintf(stderr, fmt, ap);
    va_end(ap);
}

static int result(void)
{
    static size_t step;
    const char *s = getenv("RESULTS");
    char c = s && step < strlen(s) ? s[step] : 0;
    step++;
    errno = c == 'e' ? EEXIST : c == 'i' ? EINTR :
            c == 'p' ? EPERM : c == 'f' ? EIO : 0;
    return errno ? -1 : 0;
}

static int fixture_insert(const void *image, size_t size, const char *opts)
{
    if (!getenv("MEASURE")) {
        printf("I%zu:", size);
        fwrite(image, 1, size, stdout);
        fwrite(opts, 1, strlen(opts) + 1, stdout);
    }
    return result();
}

static int fixture_remove(const char *name, int flags)
{
    printf("R%d:", flags);
    fwrite(name, 1, strlen(name) + 1, stdout);
    return result();
}
