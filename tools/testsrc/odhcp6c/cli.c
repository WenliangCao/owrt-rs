/* GPL-2.0-only. Exercise the pinned command-line entry, including
 * getopt_long itself. Force the first open to fail before any real I/O
 * can start. Do NOT pass untrusted input or arbitrary command lines. */
#include <assert.h>
#include <fcntl.h>
#include <signal.h>
#include <syslog.h>
#include <unistd.h>
#define main parse_argv
#define WITH_UBUS
#include "odhcp6c.h"
#include "ubus.h"
#define script_call(...) abort()
#define ubus_dhcp_event(...) abort()
#define open(...) (-1)
#define daemon(...) (-1)
#define signal(...) ((void)0)
#define openlog(...) ((void)0)
#define setlogmask(...) ((void)0)
#include "odhcp6c.c"
#undef main

void prepare_dhcp(int pd);
void send_dhcp(unsigned type);
int main(int argc, char **argv) {
    int result = parse_argv(argc,argv);
    /* 4 is the expected initialization failure; 1 is usage/error. */
    assert(result == 4 && ifname && strcmp(ifname,"wan6")==0);
    const struct config_dhcp *d = config_dhcp;
    printf("%u %u %u %u %u %u %u %u %u %u %u\t",
           d->ia_na_mode,d->ia_pd_mode,d->release,d->allow_slaac_only,
           d->stateful_only_mode,d->strict_rfc7550,d->dscp,d->sk_prio,
           d->message_rtx[CONFIG_DHCP_SOLICIT].timeout_max,d->log_level,
           !!(d->client_options & DHCPV6_IGNORE_OPT_UNICAST));
    prepare_dhcp(0);
    send_dhcp(dhcpv6_get_ia_mode() == DHCPV6_STATELESS ? 11 : 1);
    return 0;
}
