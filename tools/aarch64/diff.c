/* Test fixture. No sockets, sysfs, system configuration, or real messages. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <limits.h>
#include <linux/netlink.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

typedef unsigned char u8;
typedef uintptr_t W;
typedef void (*fn)(void);

extern W gate(fn, W, W, W);
extern void cal1(void), cal6(void);
enum { CMP, RCHR, HEX, ATTR, MSG, FIND, TAG, ADLER, CW, OLBC, LEN, STR, STRN, K };
enum { IMAGE, REF, ALT, ASM, V };
extern const fn provider[K][V-1];
static const char *role[V] = {"image", "ref", "alt", "asm"};
static struct {
    const char *name, *dso;
    fn impl[V];
    unsigned tests;
} ops[K] = {
#define ROW(k, lib) {#k,lib,{NULL},0}
    ROW(memcmp, "libc.so"),
    ROW(memrchr, "libc.so"),
    ROW(script_hexlify, NULL),
    ROW(nla_ok, "libnl-tiny.so.1"),
    ROW(nlmsg_ok, "libnl-tiny.so.1"),
    ROW(nla_find, "libnl-tiny.so.1"),
    ROW(ucv_type, "libucode.so.20230711"),
    ROW(adler32_z, "libz.so.1"),
    ROW(cw2ecw, NULL),
    ROW(olbc_rates, NULL),
    ROW(strlen, "libc.so"),
    ROW(strcmp, "libc.so"),
    ROW(strncmp, "libc.so"),
};
static int trace;

static void check(int ok, const char *msg) {
    if (!ok) {
        fprintf(stderr, "fixture failed: %s\n", msg);
        exit(2);
    }
}

static void bind_image(void) {
    for (int i = 0; i < K; ++i) {
        for (int v = REF; v < V; ++v) ops[i].impl[v] = provider[i][v-1];
        if (!ops[i].dso) continue;
        void *lib = dlopen(ops[i].dso, RTLD_LOCAL | RTLD_NOW);
        if (!lib) { fprintf(stderr, "missing: %s\n", dlerror()); exit(2); }
        fn p = (fn)dlsym(lib, ops[i].name);
        Dl_info info;
        check(p && dladdr((void *)p, &info) && info.dli_fbase, ops[i].name);
        fprintf(stderr, "image\t%s\t%s\t%lx\n", ops[i].name, info.dli_fname,
                (W)p - (W)info.dli_fbase);
        ops[i].impl[IMAGE] = p;
    }
}

static W call(int op, int v, const char *label, W a, W b, W c) {
    fn p = ops[op].impl[v];
    if (trace) printf("%s\t%s\t%s\t%lx\n", ops[op].name, label, role[v], (W)p);
    errno = EDOM;
    W r = gate(p, a, b, c);
    check(errno == EDOM, "errno");
    return (op == CMP || op == ATTR || op == MSG || op == TAG || op == CW || op == OLBC || op == STR || op == STRN) ? (uint32_t)r : r;
}

static void mismatch(int op, int v) {
    fprintf(stderr, "mismatch %s %s case %u\n", ops[op].name, role[v], ops[op].tests);
    exit(3);
}

static void values(int op, const char *label, W a, W b, W c) {
    ++ops[op].tests;
    W expected = call(op, REF, label, a, b, c);
    for (int v = 0; v < V; ++v)
        if (v != REF && ops[op].impl[v] && call(op, v, label, a, b, c) != expected)
            mismatch(op, v);
}
#define TEST(k, l, a, b, c) values(k, l, (W)(a), (W)(b), (W)(c))

static size_t cap;
static u8 *arena(void) {
    size_t ps = (size_t)sysconf(_SC_PAGESIZE);
    cap = 40 * ps;
    u8 *base = mmap(NULL, cap + 2 * ps, PROT_NONE, MAP_ANONYMOUS | MAP_PRIVATE, -1, 0);
    check(base != MAP_FAILED && !mprotect(base + ps, cap, PROT_READ | PROT_WRITE), "mmap");
    return base + ps;
}

static void fill(u8 *p, size_t n) {
    for (size_t i = 0; i < n; ++i) p[i] = (u8)(i * 197 + 41);
}

static void strings(u8 *x, u8 *y) {
    for (unsigned n = 0; n <= 128; ++n) {
        for (unsigned d = 0; d < 16; ++d) {
            u8 *p = x + cap - n - d, *q = y + cap - n - (d * 7 % 16);
            fill(p, n);
            memcpy(q, p, n);
            TEST(CMP, "", p, q, n);
            TEST(CMP, "", p, p, n);
            for (unsigned i = 0; i < n; ++i) {
                q[i] ^= 0xa5;
                TEST(CMP, "", p, q, n);
                q[i] = p[i];
            }
            memset(p, 0x80, n);
            TEST(RCHR, "", p, 0xff, n);
            for (unsigned i = 0; i < n; ++i) {
                p[i] = 0xff;
                TEST(RCHR, "", p, -1, n);
                TEST(RCHR, "", p, 511, n);
            }
        }
        fill(x, n);
        memcpy(y, x, n);
        TEST(CMP, "", x, y, n);
        TEST(RCHR, "", x, 0x81, n);
    }
    for (int a = 0; a < 256; ++a) {
        fill(x, 32);
        memcpy(y, x, 32);
        x[7] = a;
        y[8] ^= 0xff;
        TEST(RCHR, "", x, a, 32);
        for (int b = 0; b < 256; ++b) {
            y[7] = b;
            TEST(CMP, "", x, y, 32);
        }
    }
    for (int n = 255; n <= 4096; n = 2*n+1) {
        fill(x, n);
        memcpy(y, x, n);
        TEST(CMP, "", x, y, n);
        TEST(RCHR, "", x, INT_MIN, n);
    }
}

static void hex_case(const char *label, u8 *src, size_t n, u8 *a, u8 *b,
                     size_t len, size_t offset, int alias) {
    ++ops[HEX].tests;
    for (int v = REF; v < V; ++v) {
        u8 *out = (v == REF ? a : b);
        memset(out, 0x5c, len);
        if (alias) memcpy(out + offset, src, n);
        u8 *dst = out + len - 2*n - 1;
        call(HEX, v, label, (W)dst, (W)(alias ? out + offset : src), n);
        if (dst[2*n] != 0 || (v != REF && memcmp(a, b, len))) mismatch(HEX, v);
    }
}

static void hex(u8 *x, u8 *y, u8 *z) {
    for (size_t n = 0; n <= 256; ++n) {
        u8 *p = x + cap - n;
        fill(p, n);
        size_t m = 2*n + 1 + 16;
        hex_case("", p, n, y + cap - m, z + cap - m, m, 0, 0);
        for (size_t i = 0; i + n <= m && n <= 65; ++i)
            hex_case("", p, n, y, z, m, i, 1);
    }
}

static size_t chain(u8 *p, unsigned count) {
    size_t m = 0;
    for (unsigned i = 0; i < count; ++i) {
        struct nlattr *a = (void *)(p + m);
        a->nla_len = 4 + i % 23;
        a->nla_type = (i + 1) | ((i % 4) << 14);
        m += NLA_ALIGN(a->nla_len);
    }
    return m;
}

static void attributes(u8 *x) {
    struct nlattr *a = (void *)(x + cap - sizeof(*a));
    struct nlmsghdr *h = (void *)(x + cap - sizeof(*h));
    for (int n = 0; n <= 65535; ++n) {
        a->nla_len = n;
        for (int i = -1; i <= 1; ++i) TEST(ATTR, "", a, n+i, 0);
        h->nlmsg_len = n;
        for (int i = -1; i <= 1; ++i) TEST(MSG, "", h, n+i, 0);
    }
    for (int i = 0; i < 16; ++i) {
        if (i < 4) TEST(ATTR, "", x+cap, i, 0);
        TEST(MSG, "", x+cap, i, 0);
    }
    h->nlmsg_len = UINT_MAX;
    TEST(MSG, "", h, INT_MAX, 0);
    for (int n = 0; n <= 64; ++n) {
        size_t m = chain(x, n);
        u8 *p = x + cap - m;
        memcpy(p, x, m);
        for (int i = 0; i <= n+1; ++i) TEST(FIND, "", p, m, i);
        TEST(FIND, "", p, m, 0x4001);
        if (n >= 2) {
            ((struct nlattr *)(p+4))->nla_type = 0xc001;
            TEST(FIND, "", p, m, 1);
        }
    }
}

static void tags(u8 *x) {
    TEST(TAG, "", NULL, 0, 0);
    for (W i = 0; i < 65536; ++i) {
        uint32_t *p = (void *)(x + cap - 4);
        *p = (uint32_t)(0x15ad0000 | i);
        TEST(TAG, "", p, 0, 0);
        for (unsigned t = 1; t <= 3; ++t) TEST(TAG, "", i*4+t, 0, 0);
    }
}

static void checksums(u8 *x) {
    const size_t edges[] = {5551,5552,5553,65535,65536,65537,131072,131073};
    const W seeds[] = {0, 1, 65520, 0xdeadbeef, 0xfff0fff0, ULONG_MAX, 0xabcd000000000001};
    for (int d = 0; d < 2; ++d) {
        if (d) memset(x, 255, cap); else fill(x, cap);
        for (size_t k = 0; k < sizeof(seeds)/sizeof(*seeds); ++k) {
            TEST(ADLER, "", seeds[k], NULL, 0);
            for (size_t n = 0; n <= 256; ++n) TEST(ADLER, "", seeds[k], x+cap-n, n);
            for (size_t j = 0; j < sizeof(edges)/sizeof(*edges); ++j)
                TEST(ADLER, "", seeds[k], x+cap-edges[j], edges[j]);
        }
    }
}

static void wireless(u8 *x) {
    for (unsigned v = 0; v <= 65535; ++v) TEST(CW, "", v, 0, 0);
    for (int i = 16; i < 32; ++i) {
        TEST(CW, "", 1U << i, 0, 0);
        TEST(CW, "", (1U << i)-1, 0, 0);
    }
    TEST(CW, "", UINT_MAX, 0, 0);
    for (int d = 0; d < 16; ++d) {
        u8 *p = x + cap - 32 - d;
        for (int lane = 0; lane < 32; ++lane) {
            memset(p, 0x82, 32);
            for (int k = 0; k < 256; ++k) {
                p[lane] = k;
                TEST(OLBC, "", p, 0, 0);
            }
        }
        fill(p, 32);
        TEST(OLBC, "", p, 0, 0);
    }
}

static void cstrings(u8 *x, u8 *y) {
    for (unsigned n = 0; n <= 256; ++n) {
        u8 *a = x + cap - n - 1, *b = y + cap - n - 1;
        memset(a, 0x81, n);
        a[n] = 0;
        memcpy(b, a, n+1);
        TEST(LEN, "", a, 0, 0);
        TEST(STR, "", a, b, 0);
        TEST(STRN, "", a, b, n);
        TEST(STRN, "", a, b, n+16);
        TEST(STRN, "", a+1, b+1, n);
        for (unsigned i = 0; i < n; ++i) {
            b[i] = i & 1 ? 0 : 0xff;
            TEST(STR, "", a, b, 0);
            TEST(STR, "", b, a, 0);
            TEST(STRN, "", a, b, i);
            TEST(STRN, "", a, b, i+1);
            TEST(STRN, "", b, a, n+1);
            b[i] = a[i];
        }
    }
}

static void sample(u8 *x, u8 *y, u8 *z) {
    printf("cal\tone\tgate\t%lx\n", (W)cal1);
    gate(cal1, 0, 0, 0);
    printf("cal\tsix\tgate\t%lx\n", (W)cal6);
    gate(cal6, 0, 0, 0);
    const int sizes[] = {0, 1, 6, 8, 15, 16, 17, 32, 63, 64, 256, 1500};
    for (unsigned i = 0; i < sizeof(sizes)/sizeof(*sizes); ++i) {
        int n = sizes[i];
        char l[32];
        memset(x, 0x5a, n);
        memcpy(y, x, n);
        snprintf(l, sizeof(l), "equal-%d", n);
        TEST(CMP, l, x, y, n);
        snprintf(l, sizeof(l), "miss-%d", n);
        TEST(RCHR, l, x, 0, n);
        if (n) {
            y[0] = 0;
            snprintf(l, sizeof(l), "first-%d", n);
            TEST(CMP, l, x, y, n);
            snprintf(l, sizeof(l), "last-%d", n);
            TEST(RCHR, l, x, 0x5a, n);
        }
        snprintf(l, sizeof(l), "bytes-%d", n);
        hex_case(l, x, n, y, z, 2*n+17, 0, 0);
        TEST(ADLER, l, 1, x, n);
        x[n] = 0;
        memcpy(y, x, n+1);
        snprintf(l, sizeof(l), "aligned-%d", n);
        TEST(LEN, l, x, 0, 0);
        TEST(STR, l, x, y, 0);
        TEST(STRN, l, x, y, n);
        if (n) {
            y[0] = 0x80;
            snprintf(l, sizeof(l), "first-%d", n);
            TEST(STR, l, x, y, 0);
            TEST(STRN, l, x, y, n);
        }
    }
    for (int i = 1; i <= 64; i *= 4) {
        size_t n = chain(x, i);
        char l[32];
        snprintf(l, sizeof(l), "hit-first-%d", i);
        TEST(FIND, l, x, n, 1);
        snprintf(l, sizeof(l), "hit-last-%d", i);
        TEST(FIND, l, x, n, i);
        snprintf(l, sizeof(l), "absent-%d", i);
        TEST(FIND, l, x, n, 300);
    }
    *(uint32_t *)x = 20;
    TEST(ATTR, "full", x, 20, 0);
    TEST(ATTR, "empty", x, 0, 0);
    TEST(MSG, "full", x, 20, 0);
    TEST(MSG, "empty", x, 0, 0);
    TEST(TAG, "inline", 3, 0, 0);
    TEST(TAG, "null", 0, 0, 0);
    TEST(TAG, "heap", x, 0, 0);
    const unsigned cw[] = {0, 1, 3, 15, 31, 1023, 65535};
    for (unsigned i = 0; i < sizeof(cw)/sizeof(*cw); ++i) {
        char label[32];
        snprintf(label, sizeof(label), "cw-%u", cw[i]);
        TEST(CW, label, cw[i], 0, 0);
    }
    memset(x, 0x82, 32);
    TEST(OLBC, "all-basic", x, 0, 0);
    x[31] = 18;
    TEST(OLBC, "late-18", x, 0, 0);
    x[3] = 0x8c;
    TEST(OLBC, "fourth-12", x, 0, 0);
    x[0] = 24;
    TEST(OLBC, "early-24", x, 0, 0);
}

int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "pipe")) {
        fputc('Q', stdout);
        _exit(0);
    }
    bind_image();
    u8 *x = arena(), *y = arena(), *z = arena();
    trace = argc == 2 && !strcmp(argv[1], "trace");
    if (trace) {
        sample(x, y, z);
        return 0;
    }
    strings(x, y);
    hex(x, y, z);
    attributes(x);
    tags(x);
    checksums(x);
    wireless(x);
    cstrings(x, y);
    for (int i = 0; i < K; ++i) printf("%s\t%u\n", ops[i].name, ops[i].tests);
}
