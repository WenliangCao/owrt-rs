/* Redirect only the input operation. No socket is created. */
#include <stdint.h>
#include <assert.h>
#include <arpa/inet.h>
#include <errno.h>
#include <string.h>
#include <sys/socket.h>
static const uint8_t *fixture;
static size_t length;
static ssize_t input(int fd,struct msghdr *m,int flags) {
    (void)fd;(void)flags;
    if (!fixture) { errno=EAGAIN; return -1; }
    struct sockaddr_in6 addr={.sin6_family=AF_INET6,.sin6_addr={.s6_addr={0xfe,0x80}}};
    addr.sin6_addr.s6_addr[15]=1;
    assert(m->msg_namelen>=sizeof(addr));
    memcpy(m->msg_name,&addr,sizeof(addr));
    assert(m->msg_controllen>=CMSG_SPACE(sizeof(int)));
    struct cmsghdr *h=CMSG_FIRSTHDR(m);
    *h=(struct cmsghdr){.cmsg_level=IPPROTO_IPV6,.cmsg_type=IPV6_HOPLIMIT,.cmsg_len=CMSG_LEN(sizeof(int))};
    const int hop=255;
    memcpy(CMSG_DATA(h),&hop,sizeof(hop));
    assert(m->msg_iovlen==1 && m->msg_iov[0].iov_len>=length);
    memcpy(m->msg_iov[0].iov_base,fixture,length);
    fixture=NULL;
    return (ssize_t)length;
}
#define recvmsg input
#include "ra.c"
void prepare_ra(unsigned holdoff,int cap) {
    ra_holdoff_interval=holdoff;
    ra_options=cap ? RA_RDNSS_DEFAULT_LIFETIME : 0;
    ra_addr.s6_addr[15]=1;
    ra_hoplimit=ra_mtu=ra_reachable=ra_retransmit=0;
}
int receive_ra(const uint8_t *data,size_t len) {
    fixture=data;length=len;
    return ra_process();
}
