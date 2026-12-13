/* Differential for the original ubus serialization path. No libubus I/O:
 * only its type definitions and libubox blob/blobmsg functions are needed. */
#define WITH_UBUS
#include <assert.h>
#include <ubus.c>
const char *ubus_strerror(int code) {
    (void)code;
    return "probe failure";
}

void show_blob(void) {
    /* Compare common externally queryable states, not transient dispatcher
     * names during the original synthetic receive handler call. */
    dhcpv6_set_state(odhcp6c_is_bound() ? DHCPV6_BOUND_PROCESSING : DHCPV6_SOLICIT);
    assert(states_to_blob() == UBUS_STATUS_OK);
    printf("B ");
    const uint8_t *bytes = blob_data(b.head);
    for (size_t i = 0; i < blob_len(b.head); ++i)
        printf("%02x", bytes[i]);
    putchar('\n');
    blob_buf_free(&b);
}
