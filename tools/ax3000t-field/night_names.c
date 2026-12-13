/* Fixed questions and synthetic answers in the private lab only. */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <stdio.h>
#include <string.h>
#include <sys/time.h>
#include <unistd.h>
#include <time.h>
static long micros(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec*1000000L+t.tv_nsec/1000;
}
int main(int argc, char **argv) {
    int remote = argc==2 && !strcmp(argv[1],"lease");
    struct sockaddr_in a = {.sin_family=AF_INET,.sin_port=htons(remote?53:1053)};
    inet_pton(AF_INET,remote?"192.0.2.1":"127.0.0.1",&a.sin_addr);
    for (int i=0;i<(remote?1:12);i++) {
        int ptr=i%2, edns=(i/2)%2;
        unsigned char q[128]={1,2,1,0,0,1,0,0,0,0,0,edns};
        const char *name=remote?"\005night\004test":ptr?"\00210\0012\0010\003192\007in-addr\004arpa":"\005alias\004test";
        int n=12+strlen(name)+1;
        memcpy(q+12,name,strlen(name));
        q[n+1]=ptr?12:1; q[n+3]=1; n+=4;
        if(edns){q[n+2]=41; q[n+3]=4; q[n+4]=208; n+=11;}
        unsigned char buf[1500];
        long start=micros();
        int fd=socket(AF_INET,SOCK_DGRAM,0);
        struct timeval tv={.tv_sec=1};
        if(fd<0 || setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&tv,sizeof tv) || connect(fd,(void*)&a,sizeof a) || write(fd,q,n)!=n)return 2;
        int len=recv(fd,buf,sizeof buf,0);
        close(fd);
        if(len<12 || memcmp(buf,q,2) || !(buf[2]&128) || (buf[3]&15) || buf[7]!=(remote||ptr?1:2) || buf[11]!=edns)return 3;
        int first=!!memmem(buf,len,"\005first",6), other=!!memmem(buf,len,"\005other",6);
        if(ptr && first+other!=1)return 4;
        if(!ptr && !memmem(buf,len,remote?"\300\000\002\001":"\300\000\002\012",4))return 5;
        if(!ptr && !remote && !first)return 6;
        printf("lookup %d %d %d %d %ld\n",i,ptr,edns,first,micros()-start);
    }
    return 0;
}
