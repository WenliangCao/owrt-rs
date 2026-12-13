/* Capture script.c's argv/env boundary, never exec a callback or fork. */
#include <arpa/inet.h>
#include <unistd.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <assert.h>
static int compare(const void *a,const void *b) {
    return strcmp(*(const char *const *)a,*(const char *const *)b);
}
static void capture(const char *path,char *const *args) {
    printf("E %s %s %s\n",path,args[1],args[2]);
    size_t n=0;
    while (environ && environ[n]) n++;
    qsort(environ,n,sizeof(char*),compare);
    for(size_t i=0;i<n;i++) printf("%s\n",environ[i]);
    puts(".");
}
#define signal(...) ((void)0)
#define execv capture
static pid_t attempt(void);
static int cancelled, attempts, count_only;
#define fork() attempt()
#define kill(pid,sig) ((void)++cancelled)
#define _exit(x) return
#include <script.c>
static pid_t attempt(void) {
    if (!count_only) return 0;
    attempts++;
    assert(strcmp(action,"bound")==0);
    return 100+attempts;
}
void overlap(void) {
    count_only=1;
    script_init("/lib/netifd/dhcpv6.script","wan6");
    script_call("bound",10,true);
    script_call("ra-updated",1,false);
    printf("%d %d bound\n",attempts,cancelled);
}
void show_blob(void);
void show(const char *status) {
    show_blob();
    assert(!clearenv());
    script_init("/lib/netifd/dhcpv6.script","wan6");
    script_call(status,0,false);
}
