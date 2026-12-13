/* Offline: feed each synthetic notify_proto JSON line to OpenWrt's actual
 * blobmsg converter. The result includes the length-prefixed root attr. */
#include <dlfcn.h>
#include <stdio.h>
#include <libubox/blobmsg_json.h>

int main(void)
{
    /* V's stripped DSOs have no section table. Use the guest loader directly. */
    void *lib = dlopen("libblobmsg_json.so.20260213", RTLD_NOW);
    if (!lib) return 4;
    __typeof__(&blob_buf_init) init = dlsym(lib, "blob_buf_init");
    __typeof__(&blob_buf_free) release = dlsym(lib, "blob_buf_free");
    __typeof__(&blobmsg_add_json_from_string) parse = dlsym(lib, "blobmsg_add_json_from_string");
    if (!init || !release || !parse) return 5;
    char line[131072];
    while (fgets(line, sizeof(line), stdin)) {
        struct blob_buf b = {0};
        if (init(&b, 0) || !parse(&b, line))
            return 2;
        size_t len = blob_raw_len(b.head);
        if (fwrite(b.head, 1, len, stdout) != len)
            return 3;
        release(&b);
    }
    return ferror(stdin) || fflush(stdout);
}
