/* Exercise the release zlib wrapper selection on a deterministic private buffer. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include "zlib.h"

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    void *lib = dlopen("libz.so.1", RTLD_LOCAL | RTLD_NOW);
    if (!lib) return 3;
    __typeof__(&inflateInit2_) begin = dlsym(lib, "inflateInit2_");
    __typeof__(&inflate) step = dlsym(lib, "inflate");
    __typeof__(&inflateEnd) end = dlsym(lib, "inflateEnd");
    Dl_info info;
    if (!begin || !step || !end || !dladdr((void *)step, &info)) return 4;
    unsigned char input[8192], output[8192];
    z_stream s = {0};
    s.next_in = input;
    s.avail_in = fread(input, 1, sizeof(input), stdin);
    s.next_out = output;
    s.avail_out = sizeof(output);
    if (begin(&s, atoi(argv[1]), ZLIB_VERSION, sizeof(s)) != Z_OK) return 5;
    int status = step(&s, Z_FINISH);
    if (status != Z_STREAM_END || s.avail_in || s.total_out != 4096) return 6;
    for (unsigned i = 0; i < s.total_out; ++i)
        if (output[i] != (unsigned char)(i*197 + 41)) return 7;
    if (end(&s) != Z_OK) return 8;
    printf("%lx\n", (unsigned long)(uintptr_t)info.dli_fbase);
    return 0;
}
