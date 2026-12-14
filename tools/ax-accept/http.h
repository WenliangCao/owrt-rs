#include <arpa/inet.h>
#include <net/if.h>
#include <sys/ioctl.h>
static int http_test(void) {
    int fd=socket(AF_INET,SOCK_STREAM,0);
    struct ifreq req={.ifr_name="lo"};
    if(fd<0 || ioctl(fd,SIOCGIFFLAGS,&req)) return 10;
    req.ifr_flags|=IFF_UP;
    if(ioctl(fd,SIOCSIFFLAGS,&req)) return 11;
    close(fd);
    pid_t child=fork();
    if(child<0) return 12;
    if(!child){execl("/uhttpd","uhttpd","-f","-p","127.0.0.1:8080","-h","/www",NULL);_exit(126);}
    usleep(60000);
    struct sockaddr_in a={.sin_family=AF_INET,.sin_port=htons(8080),.sin_addr.s_addr=htonl(INADDR_LOOPBACK)};
    const char msg[]="GET /a HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    for(int i=0;i<3;i++){
        long start=micros();
        fd=socket(AF_INET,SOCK_STREAM,0);
        if(fd<0||connect(fd,(void*)&a,sizeof a)||write(fd,msg,sizeof(msg)-1)!=(int)sizeof(msg)-1)return 13;
        if(i==1){close(fd);puts("cancel");continue;}
        char buf[2048]; int n=0,k;
        while((k=read(fd,buf+n,sizeof(buf)-1-n))>0)n+=k;
        close(fd);buf[n]=0;
        char *p=strstr(buf,"\r\n\r\n");
        if(k<0 || !p || !strstr(buf," 200 ") || strcmp(p+4,"ok\n"))return 14;
        printf("static %ld\n",micros()-start);
    }
    if(kill(child,SIGTERM)||waitpid(child,NULL,0)!=child)return 15;
    return 0;
}
