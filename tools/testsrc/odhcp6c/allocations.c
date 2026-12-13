/* Test-only linker counters. Count direct calls from the measured object
 * files, not private allocations in dynamically linked libraries. */
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <inttypes.h>

static _Atomic uint64_t requests, bytes, releases;
static _Atomic int phase;
static _Atomic(void *) marker;
static void record(size_t amount) {
    if (phase != 2) return;
    atomic_fetch_add_explicit(&requests, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&bytes, amount, memory_order_relaxed);
}
extern void *__real_malloc(size_t);
extern void *__real_realloc(void *,size_t);
extern void *__real_calloc(size_t,size_t);
extern int __real_posix_memalign(void **,size_t,size_t);
extern void __real_free(void *);

void *__wrap_malloc(size_t n) {
    void *p = __real_malloc(n);
    /* Both fixtures deliberately allocate these unique sizes exactly
     * once, outside the timed interval. Fail closed on missing or extra
     * markers, rather than silently counting test-harness allocations. */
    if (n == 65521 || n == 65519) {
        if (!p || phase != (n == 65521 ? 0 : 2)) abort();
        marker = p;
        phase++;
    } else {
        record(n);
    }
    return p;
}
void *__wrap_calloc(size_t n, size_t width) {
    record(n*width);
    return __real_calloc(n,width);
}
void *__wrap_realloc(void *ptr, size_t n) {
    record(n);
    return __real_realloc(ptr,n);
}
int __wrap_posix_memalign(void **p, size_t align, size_t n) {
    record(n);
    return __real_posix_memalign(p,align,n);
}
void __wrap_free(void *p) {
    if (p && marker == p) {
        marker = NULL;
        phase++;
    } else if (phase == 2) {
        atomic_fetch_add_explicit(&releases, 1, memory_order_relaxed);
    }
    __real_free(p);
}
__attribute__((destructor))
static void report(void) {
    if (phase != 4) abort();
    fprintf(stderr, "allocations %" PRIu64 " %" PRIu64 " %" PRIu64 "\n",
            requests, bytes, releases);
}
