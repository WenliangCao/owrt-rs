/* Test-only adapter to the exact published AArch64 JSON-to-blobmsg DSO.
 * No daemon, package script, or live ubus request is involved. */
#include <dlfcn.h>
#include <stdio.h>
#include <libubox/blobmsg_json.h>

int main(int argc, char **argv)
{
    if (argc != 2)
        return 2;
    void *lib = dlopen("libblobmsg_json.so.20260213", RTLD_NOW | RTLD_LOCAL);
    if (!lib) {
        fprintf(stderr, "%s\n", dlerror());
        return 2;
    }
    __typeof__(&blob_buf_init) init = dlsym(lib, "blob_buf_init");
    __typeof__(&blob_buf_free) release = dlsym(lib, "blob_buf_free");
    __typeof__(&blobmsg_add_json_from_string) encode = dlsym(lib, "blobmsg_add_json_from_string");
    struct blob_buf b = {};
    if (!init || !release || !encode || init(&b, 0) || !encode(&b, argv[1]))
        return 2;
    int ok = fwrite(blob_data(b.head), blob_len(b.head), 1, stdout) == 1;
    release(&b);
    return ok ? 0 : 2;
}
