/* GPL-2.0-only. Synthetic, local link-cycle fixture for the pinned OpenWrt producer.
 * This TU admits only the fixed RTM_NEWLINK and PIO fixtures below.
 * The exercised RA path substitutes recv, sendto, socket, alarm and entropy. */
#include <assert.h>
#include <linux/rtnetlink.h>
#include <unistd.h>
#include <time.h>
static time_t clock_s = 1000;
static int monotonic(clockid_t id, struct timespec *t) {
    (void)id;
    *t = (struct timespec){ .tv_sec = clock_s };
    return 0;
}
#define clock_gettime monotonic
#define main unused_odhcp6c_main
#include "odhcp6c.c"
#undef main

static unsigned draws;
static int random_id(void *out, size_t n) {
    assert(n == 8);
    memset(out, 0, n);
    ((uint8_t *)out)[7] = ++draws;
    return (int)n;
}
static int pending = -1;
static bool paired;
static ssize_t link_input(int fd, void *data, size_t n, int flags) {
    (void)fd; (void)flags;
    if (pending == -1) { errno = EAGAIN; return -1; }
    struct {
        struct nlmsghdr hdr;
        struct ifinfomsg msg;
    } frame = {
        .hdr = { .nlmsg_len = sizeof(frame), .nlmsg_type = RTM_NEWLINK },
        .msg = { .ifi_index = 3, .ifi_flags = pending ? 0x10000 : 0 }
    };
    assert(n >= sizeof(frame));
    memcpy(data, &frame, sizeof(frame));
    pending = paired ? 1 : -1;
    paired = false;
    return sizeof(frame);
}
#define recv link_input
#define sendto(...) (0)
#define alarm(...) (0)
#define socket(...) (-1)
#define odhcp6c_random random_id
#include "router.c"

int main(void) {
    uint8_t prefix[] = {
        134,0,0,0,64,128,7,8,0,0,0,0,0,0,0,0,
        3,4,64,192,0,0,14,16,0,0,7,8,0,0,0,0,
        0x20,1,0x0d,0xb8,0x12,0x34,0x56,0x78,0,0,0,0,0,0,0,0
    };
    config_dhcp_reset();
    config_dhcp = config_dhcp_get();
    config_dhcp->log_level = 0;
    if_index = 3;
    ra_ifid_mode = RA_IFID_RANDOM;
    ra_holdoff_interval = 3;
    pending = 1;
    assert(!ra_link_up());
    for (unsigned i = 0; i <= 20; ++i) {
        if (i) {
            clock_s += 3;
            pending = 0;
            paired = i > 10;
            assert(ra_link_up());
            if (i <= 10) {
                pending = 1;
                assert(ra_link_up());
            }
            assert(pending == -1 && !nocarrier);
        }
        receive_ra(prefix, sizeof(prefix));
        size_t bytes;
        const struct odhcp6c_entry *e = odhcp6c_get_state(STATE_RA_PREFIX, &bytes);
        assert(bytes == sizeof(*e) && e->target.s6_addr[15] == 1);
    }
    size_t bytes;
    ++clock_s;
    prefix[22] = 0; prefix[23] = 90;
    prefix[26] = 0; prefix[27] = 45;
    receive_ra(prefix, sizeof(prefix));
    const struct odhcp6c_entry *e = odhcp6c_get_state(STATE_RA_PREFIX, &bytes);
    assert(bytes == sizeof(*e) && e->preferred == 45 && e->valid == 90);
    ++clock_s;
    prefix[23] = 150; prefix[27] = 75;
    receive_ra(prefix, sizeof(prefix));
    e = odhcp6c_get_state(STATE_RA_PREFIX, &bytes);
    assert(bytes == sizeof(*e) && e->preferred == 75 && e->valid == 150);
    ++clock_s;
    prefix[23] = prefix[27] = 0;
    receive_ra(prefix, sizeof(prefix));
    odhcp6c_get_state(STATE_RA_PREFIX, &bytes);
    assert(bytes == 0);
    ++clock_s;
    prefix[23] = 10; prefix[27] = 5;
    receive_ra(prefix, sizeof(prefix));
    clock_s += 9;
    odhcp6c_expire(false);
    e = odhcp6c_get_state(STATE_RA_PREFIX, &bytes);
    assert(bytes == sizeof(*e) && e->valid == 1 && e->target.s6_addr[15] == 1);
    ++clock_s;
    odhcp6c_expire(false);
    odhcp6c_get_state(STATE_RA_PREFIX, &bytes);
    assert(bytes == 0);
    printf("cycles=20 coalesced=10 draws=%u address_counts=1,1,1,0,1,0\n", draws);
}
