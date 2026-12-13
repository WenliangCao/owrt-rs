/* Offline adapter, GPL-2.0-only. Compile with the pinned sources, not a
 * running daemon. Only the checked-in generator supplies input to this probe. */
#include <assert.h>
#include <time.h>
#include <stdint.h>
static uint64_t fake_ms;
static int monotonic(clockid_t id, struct timespec *t) {
    (void)id;
    *t = (struct timespec){.tv_sec = fake_ms / 1000, .tv_nsec = (fake_ms % 1000) * 1000000};
    return 0;
}
#define main unused_odhcp6c_main
#define clock_gettime monotonic
#include "odhcp6c.c"
#undef main
#undef clock_gettime
#include <inttypes.h>

_Static_assert(sizeof(struct odhcp6c_entry) == 60, "state budget");
_Static_assert(sizeof(struct dhcpv6_server_cand) == 192, "candidate budget");
_Static_assert(sizeof(struct odhcp6c_request_prefix) == 24, "hint budget");
void prepare_dhcp(int pd);
void benchmark_output(void);
void send_dhcp(unsigned type);
int receive_dhcp(unsigned type, uint8_t *data, size_t length);
void prepare_ra(unsigned holdoff, int cap);
int receive_ra(const uint8_t *data, size_t length);
void show(const char *action);
void overlap(void);
extern size_t sent_bytes;
static uint64_t ns(void) {
    struct timespec t;
    assert(clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &t) == 0);
    return 1000000000ULL * t.tv_sec + t.tv_nsec;
}
static void reset(void) {
    for (unsigned i = 0; i < _STATE_MAX; ++i)
        odhcp6c_clear_state(i);
    config_dhcp_reset();
    config_dhcp = config_dhcp_get();
    config_dhcp->log_level = 0;
    bound = false;
    last_update = 0;
    fake_ms = 1000000;
}
static void allocation_marker(size_t size) {
    void *control = malloc(size);
    __asm__ volatile("" : : "r" (control) : "memory");
    free(control);
}
static void benchmark(int scenario, uint32_t count) {
    uint8_t p[64] = {134,0,0,0,64,0,7,8,0,0,0,0,0,0,0,0,
        25,3,0,0,0,0,3,132,32,1,13,184,0,0,0,0,0,0,0,0,0,0,0,83,
        31,3,0,0,0,0,3,132,3,108,97,98,4,116,101,115,116,0,0,0,0,0,0,0};
    size_t size = scenario == 5 ? sizeof(p) : 16;
    unsigned changed = 0;
    reset();
    prepare_ra(60,1);
    prepare_dhcp(1);
    benchmark_output();
    receive_ra(p,size);
    int instrument = getenv("ODHCP6C_ALLOCATIONS") != NULL;
    if (instrument) allocation_marker(65521);
    uint64_t start = ns();
    for (uint32_t i=0; i<count; i++) {
        if (scenario == 9) {
            void *control = malloc(16);
            __asm__ volatile("" : : "r" (control) : "memory");
            free(control);
        } else if (scenario == 2) {
            send_dhcp(1);
            changed += sent_bytes;
        } else {
            if (scenario == 1 || scenario == 4) fake_ms += 60000;
            if (scenario == 3 || scenario == 5) fake_ms += 10000;
            if (scenario == 4) p[5] ^= 8;
            changed += receive_ra(p,size);
        }
    }
    uint64_t elapsed = ns()-start;
    if (instrument) allocation_marker(65519);
    printf("%d %u %u %" PRIu64 "\n",scenario,count,changed,elapsed);
}

int main(int argc, char **args) {
    if (argc == 2 && !strcmp(args[1],"overlap")) {
        reset();
        overlap();
        return 0;
    }
    if (argc == 3) {
        benchmark(atoi(args[1]),(uint32_t)strtoul(args[2],NULL,10));
        return 0;
    }
    reset();
    for (;;) {
        char operation;
        unsigned param;
        char data[4096];
        int n=scanf(" %c %u %4095s",&operation,&param,data);
        if (n==EOF) break;
        assert(n==3);
        if (operation=='Z') {
            reset();
            prepare_ra(param,atoi(data));
            continue;
        }
        if (operation=='S') {
            prepare_dhcp(atoi(data));
            send_dhcp(param);
            continue;
        }
        if (operation=='P' || operation=='M') {
            /* The actual dispatcher's DHCPV6_REBIND arm clears both fields
             * before calling the iovec writer; otherwise one would compare
             * a non-reachable Rebind-with-server-id against a real packet. */
            if (param==DHCPV6_MSG_REBIND) {
                odhcp6c_clear_state(STATE_SERVER_ID);
                odhcp6c_clear_state(STATE_SERVER_ADDR);
            }
            send_dhcp(param);
            continue;
        }
        uint8_t raw[1536];
        size_t len=strlen(data)/2;
        assert(len <= sizeof(raw) && 2*len == strlen(data));
        for(size_t i=0;i<len;i++){
            unsigned byte;
            assert(sscanf(&data[2*i],"%2x",&byte)==1);
            raw[i]=(uint8_t)byte;
        }
        if (operation=='R') {
            fake_ms=1000000ULL+1000ULL*param;
            printf("R %d\n",receive_ra(raw,len));
            show("ra-updated");
        } else {
            assert(operation=='D');
            int ok=receive_dhcp(param,raw,len);
            printf("D %d\n",ok);
            if (param!=1 && ok>0) {
                bound=true;
                show(param==11?"informed":param==5?"updated":"bound");
            }
        }
    }
    return 0;
}
