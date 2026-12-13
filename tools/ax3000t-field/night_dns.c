/* Single loopback DNS question, known A answer, repeated over UDP and TCP. */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <unistd.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <sys/time.h>
static long us(void){struct timespec t; clock_gettime(CLOCK_MONOTONIC,&t); return t.tv_sec*1000000L+t.tv_nsec/1000;}
int main(int argc,char **argv){
    unsigned char answer[]={192,0,2,10};
    if(argc==2){
        if(!strcmp(argv[1],"53"))answer[3]=53;
        else if(!strcmp(argv[1],"54"))answer[3]=54;
        else return 1;
    }
    struct sockaddr_in a={.sin_family=AF_INET,.sin_port=htons(1053),.sin_addr.s_addr=htonl(INADDR_LOOPBACK)};
    unsigned char q[]={0,28,1,2,1,0,0,1,0,0,0,0,0,0,5,'n','i','g','h','t',4,'t','e','s','t',0,0,1,0,1};
    for(int i=0;i<12;++i){
        int tcp=i%2; long t=us();
        int fd=socket(AF_INET,tcp?SOCK_STREAM:SOCK_DGRAM,0);
        struct timeval tv={.tv_sec=1};
        if(fd<0 || setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&tv,sizeof tv) || connect(fd,(void*)&a,sizeof a))return 2;
        int off=tcp?0:2, len=sizeof q-off;
        if(write(fd,q+off,len)!=len)return 3;
        unsigned char buf[512]; unsigned short size;
        if(tcp && (recv(fd,&size,2,MSG_WAITALL)!=2 || ntohs(size)>512))return 4;
        int n=recv(fd,buf,tcp?ntohs(size):512,tcp?MSG_WAITALL:0);
        if(n<44 || (tcp && n!=ntohs(size)) || memcmp(buf,q+2,2) || !(buf[2]&128) || (buf[3]&15) || buf[6] || buf[7]!=1 || memcmp(buf+12,q+14,16) || memcmp(buf+n-4,answer,4))return 5;
        printf("answer %d %d %d %ld\n",i,tcp,n,us()-t); close(fd);
    }
    return 0;
}
