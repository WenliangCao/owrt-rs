#include <arpa/inet.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <time.h>
#include <sys/socket.h>
static long us(void){struct timespec t; clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec*1000000L+t.tv_nsec/1000;}
int main(int argc, char **argv){
 if(argc!=2)return 1;
 int half=1;
 char body[256];snprintf(body,sizeof body,"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"call\",\"params\":[\"00000000000000000000000000000000\",\"luci\",\"%s\",{}]}",argv[1]);
 struct sockaddr_in a={.sin_family=AF_INET,.sin_port=htons(8080),.sin_addr.s_addr=htonl(INADDR_LOOPBACK)};
 char buf[32768],hdr[1024];
 int n=snprintf(hdr,sizeof hdr,"POST /ubus HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: %zu\r\nConnection: close\r\n\r\n%s",strlen(body),body);
 if(!strcmp(argv[1],"static")){n=snprintf(hdr,sizeof hdr,"GET /a HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n");half=0;}
 for(int i=0;i<half*2+1;i++){
  alarm(3); long t=us();int s=socket(AF_INET,SOCK_STREAM,0);
  if(s<0||connect(s,(void*)&a,sizeof a)||write(s,hdr,n)!=n)return 2;
  if(half&&i==half){close(s);puts("cancel");continue;}
  int used=0,k;
  while((k=read(s,buf+used,sizeof(buf)-1-used))>0)used+=k;
  if(k<0||used==sizeof(buf)-1)return 3;
  long elapsed=us()-t;close(s);buf[used]=0;
  char *p=strstr(buf,"\r\n\r\n");if(!p||!strstr(buf," 200 "))return 4;
  printf("reply %ld %s\n",elapsed,p+4);
 }
 return 0;
}
