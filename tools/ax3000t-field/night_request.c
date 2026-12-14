#include <arpa/inet.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <time.h>
#include <sys/socket.h>
static long us(void){struct timespec t; clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec*1000000L+t.tv_nsec/1000;}
int main(int argc, char **argv){
 int half=argc==2 && !strcmp(argv[1],"short")?1:8;
 const char body[]="{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"call\",\"params\":[\"00000000000000000000000000000000\",\"luci\",\"getFeatures\",{}]}";
 struct sockaddr_in a={.sin_family=AF_INET,.sin_port=htons(8080),.sin_addr.s_addr=htonl(INADDR_LOOPBACK)};
 char buf[32768],hdr[1024];
 int n=snprintf(hdr,sizeof hdr,"POST /ubus HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: %zu\r\nConnection: close\r\n\r\n%s",strlen(body),body);
 for(int i=0;i<half*2+1;i++){
  alarm(3); long t=us();int s=socket(AF_INET,SOCK_STREAM,0);
  if(s<0||connect(s,(void*)&a,sizeof a)||write(s,hdr,n)!=n)return 2;
  if(i==half){close(s);puts("cancel");continue;}
  int used=0,k;
  while((k=read(s,buf+used,sizeof(buf)-1-used))>0)used+=k;
  if(k<0||used==sizeof(buf)-1)return 3;
  long elapsed=us()-t;close(s);buf[used]=0;
  char *p=strstr(buf,"\r\n\r\n");if(!p||!strstr(buf," 200 "))return 4;
  printf("reply %ld %s\n",elapsed,p+4);
 }
 return 0;
}
