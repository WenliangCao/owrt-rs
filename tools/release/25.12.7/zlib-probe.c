/* SPDX-License-Identifier: GPL-2.0-only
 * Dynamically loaded *installed* libz; compile a small native musl caller in
 * the isolated ARM test environment, not into any firmware. The workload is
 * an ordinary repetitive configuration/status dataset with sparse variation. */
#define _POSIX_C_SOURCE 200809L
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

enum { DATA = 512 * 1024, N = 32 };
static unsigned char raw[DATA], decoded[DATA], compressed[2 * DATA];
static uint64_t ns(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t)) exit(2);
    return (uint64_t)t.tv_sec * 1000000000U + t.tv_nsec;
}
int main(int argc, char **argv) {
    if (argc != 3) return 2;
    void *lib = dlopen("libz.so.1", RTLD_NOW);
    if (!lib) { fprintf(stderr, "%s\n", dlerror()); return 3; }
    const char *(*version)(void) = dlsym(lib, "zlibVersion");
    int (*encode)(unsigned char *, unsigned long *, const unsigned char *, unsigned long, int) = dlsym(lib, "compress2");
    int (*decode)(unsigned char *, unsigned long *, const unsigned char *, unsigned long) = dlsym(lib, "uncompress");
    if (!version || !encode || !decode) return 4;
    for (size_t i = 0; i < DATA; ++i)
        raw[i] = (unsigned char)((i % 251 < 237 ? (i & 31U) : (i / 89U)) + ((i >> 12) & 7U));
    unsigned long size = sizeof(compressed);
    if (!strcmp(argv[1], "encode")) {
        if (encode(compressed, &size, raw, sizeof(raw), 6)) return 5;
        FILE *out = fopen(argv[2], "wb");
        if (!out || fwrite(compressed, 1, size, out) != size || fclose(out)) return 6;
        printf("libz=%s stream_bytes=%lu\n", version(), size);
    } else if (!strcmp(argv[1], "decode")) {
        FILE *in = fopen(argv[2], "rb");
        if (!in) return 7;
        size = fread(compressed, 1, sizeof(compressed), in);
        if (!size || !feof(in) || fclose(in)) return 8;
        unsigned long dst = DATA;
        if (decode(decoded, &dst, compressed, size) || dst != DATA || memcmp(raw, decoded, DATA)) return 9;
        uint64_t t = ns();
        for (size_t i = 0; i < N; ++i) {
            dst = DATA;
            if (decode(decoded, &dst, compressed, size) || dst != DATA) return 10;
        }
        t = ns() - t;
        if (memcmp(raw, decoded, DATA)) return 11;
        printf("%s %u %llu\n", version(), DATA * N, (unsigned long long)t);
    } else return 12;
    return dlclose(lib) ? 13 : 0;
}
