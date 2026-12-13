/* Same protocol as components/uci/examples/validation.rs. Link to the real
 * DSO; no part of the production parser or evaluator is reproduced here. */
#include <stdio.h>
#include <dlfcn.h>
#include <stdlib.h>
#include "libvalidate.h"

int main(int argc, char **argv)
{
#ifdef RELEASE_DSO
    /* The stripped image has no section table. Also, it is the CLI,
     * not libvalidate.so, that pulls in the UCI provider. */
    void *uci = dlopen("libuci.so.20250120", RTLD_NOW | RTLD_GLOBAL);
    void *lib = uci ? dlopen("libvalidate.so", RTLD_NOW | RTLD_LOCAL) : NULL;
    __typeof__(&dt_parse) parse = lib ? dlsym(lib, "dt_parse") : NULL;
    if (!parse) {
        fprintf(stderr, "%s\n", dlerror());
        return 2;
    }
#else
    __typeof__(&dt_parse) parse = dt_parse;
#endif
    char *rule = NULL, *value = NULL;
    size_t r = 0, v = 0;
    unsigned long long sum = 0;
    unsigned count = argc > 1 ? strtoul(argv[1], NULL, 10) : 1;
    while (getdelim(&rule, &r, 0, stdin) >= 0) {
        if (getdelim(&value, &v, 0, stdin) < 0)
            return 2;
        for (unsigned i = 0; i < count; ++i) {
            int kind = parse(rule, value);
            if (argc == 1) printf("#%d\n", kind);
            sum += kind;
        }
    }
    if (argc > 1) printf("%llu\n", sum);
    free(rule);
    free(value);
    return ferror(stdin) || ferror(stdout);
}
