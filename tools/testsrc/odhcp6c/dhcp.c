/* Exercise the original offer/reply handlers and full iovec builder with
 * deterministic interface properties. No external I/O or live sockets. */
#include <sys/socket.h>
#include <sys/ioctl.h>
#include <net/if.h>
#include <arpa/inet.h>
#include <stdio.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <assert.h>

size_t sent_bytes;
static int quiet;
static ssize_t output(int fd, const struct msghdr *m, int flags) {
    (void)fd;(void)flags;
    sent_bytes=0;
    if (!quiet) printf("P ");
    for(size_t j=0;j<m->msg_iovlen;j++){
        const struct iovec *v=&m->msg_iov[j];
        const uint8_t *p=v->iov_base;
        /* Preserve the materialized payload in the no-I/O measurement. */
        __asm__ volatile("" : : "r" (p) : "memory");
        sent_bytes+=v->iov_len;
        if(!quiet)for(size_t k=0;k<v->iov_len;k++)printf("%02x",p[k]);
    }
    if(!quiet)putchar('\n');
    return (ssize_t)sent_bytes;
}
static int fake_ioctl(unsigned long command,struct ifreq *ifr) {
    if (command==SIOCGIFINDEX) ifr->ifr_ifindex=3;
    else if (command==SIOCGIFHWADDR) {
        uint8_t mac[6]={2,0,0,0,0,1};
        memcpy(ifr->ifr_hwaddr.sa_data,mac,6);
    } else assert(0);
    return 0;
}
#define sendmsg output
#define socket(...) (900)
#define setsockopt(...) (0)
#define bind(...) (0)
#define close(...) (0)
#define fcntl(...) (0)
#define ioctl(fd,command,arg) fake_ioctl(command,(struct ifreq*)(arg))
#define gethostname(buf,len) snprintf(buf,len,"router.test")
#include "dhcpv6.c"

void prepare_dhcp(int pd) {
    if (pd) assert(config_set_request_prefix(56,1));
    assert(init_dhcpv6("wan6")==0);
}
void send_dhcp(unsigned type) {
    uint8_t xid[3]={1,2,3};
    dhcpv6_send(type,xid,0);
}
void benchmark_output(void) { quiet=1; }
int receive_dhcp(unsigned type,uint8_t *data,size_t len) {
    struct sockaddr_in6 from={.sin6_family=AF_INET6};
    from.sin6_addr.s6_addr[0]=0xfe;from.sin6_addr.s6_addr[1]=0x80;from.sin6_addr.s6_addr[15]=1;
    assert(len>=4);
    uint8_t xid[3]={1,2,3};
    if (!dhcpv6_response_is_valid(data,(ssize_t)len,xid,type,&from.sin6_addr)) return 0;
    if (type==1) {
        int ok=dhcpv6_handle_advert(type,1,data+4,data+len,&from);
        return ok>0 && dhcpv6_commit_advert()>0;
    }
    return dhcpv6_handle_reply(type,1,data+4,data+len,&from)>0;
}
