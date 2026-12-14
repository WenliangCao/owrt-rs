#define _GNU_SOURCE
#include <sys/resource.h>
#include <sys/wait.h>
#include <sys/prctl.h>
#include <unistd.h>
#include <sched.h>
#include <sys/mount.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <errno.h>

static long micros(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t)) exit(125);
    return t.tv_sec*1000000L + t.tv_nsec/1000;
}
#include "http.h"
static int value(const char *file, const char *key) {
    FILE *f=fopen(file,"r"); char line[256]; int v=-1;
    if (!f) return -1;
    while (fgets(line,sizeof line,f)) if (!strncmp(line,key,strlen(key))) {
        if (sscanf(line+strlen(key),"%d",&v)!=1) v=-1;
        break;
    }
    fclose(f); return v;
}
static int sample(long dt) {
    int m=value("/proc/meminfo","MemAvailable:"), t=value("/sys/class/thermal/thermal_zone0/temp","");
#ifdef REHEARSE
    t=50000;
    if (dt>10000) {
        const char *mode=getenv("INJECT");
        if (mode && !strcmp(mode,"missing")) t=-1;
        if (mode && !strcmp(mode,"hot")) t=61000;
        if (mode && !strcmp(mode,"low")) m=71000;
        if (mode && !strcmp(mode,"death")) _exit(123);
    }
#endif
    printf("sample %ld %d %d\n",dt,m,t);
    static int last;
    int stop=m<=71680 || t<0 || t>=60000 || (last && last-m>2048);
    last=m; return stop;
}
static long usec(struct timeval v) { return v.tv_sec*1000000L+v.tv_usec; }
int main(int argc,char **argv) {
    setbuf(stdout,NULL);
    if(argc<2 || sample(0)) return 125;
    if(unshare(CLONE_NEWNET|CLONE_NEWPID|CLONE_NEWNS|CLONE_NEWIPC|CLONE_NEWUTS)) {perror("ns");return 125;}
    if(mount(NULL,"/",NULL,MS_REC|MS_PRIVATE,NULL)) return 125;
    const char *libs[]={"libc.so","libgcc_s.so.1","libubox.so.20260213","libuci.so.20250120","libvalidate.so","libjson_script.so.20260213","libblobmsg_json.so.20260213","libjson-c.so.5","libubus.so.20251202","libnl-tiny.so.1",NULL};
    for(int i=0;libs[i];i++) {
        char src[256],dst[128];
#ifdef REHEARSE
        snprintf(src,sizeof src,"%s/owrt-cdiff/shipped/lib/%s",getenv("AX_HOME"),libs[i]);
#else
        snprintf(src,sizeof src,"/lib/%s",libs[i]);
#endif
        snprintf(dst,sizeof dst,"root/lib/%s",libs[i]);
        if(i>=5 && strcmp(argv[1],"http") && strcmp(argv[1],"combo")) continue;
        if(i==7){
#ifdef REHEARSE
            snprintf(src,sizeof src,"%s/owrt-cdiff/shipped/usr/lib/%s",getenv("AX_HOME"),libs[i]);
#else
            snprintf(src,sizeof src,"/usr/lib/%s",libs[i]);
#endif
        }
        if(i==9){
#ifdef REHEARSE
            snprintf(src,sizeof src,"/usr/lib/%s",libs[i]);
#else
            snprintf(src,sizeof src,"/usr/lib/%s",libs[i]);
#endif
        }
        if(mount(src,dst,NULL,MS_BIND,NULL) || mount(NULL,dst,NULL,MS_BIND|MS_REMOUNT|MS_RDONLY,NULL)) {perror("lib");return 125;}
    }
    int lifetime[2]; if(pipe(lifetime)) return 125;
    signal(SIGPIPE,SIG_IGN); signal(SIGHUP,SIG_IGN);
    long start=micros(); pid_t p=fork(); if(p<0) return 125;
    if(!p) {
        close(lifetime[1]);
        if(prctl(PR_SET_PDEATHSIG,SIGKILL) || getpid()!=1) _exit(125);
        char c; if(read(lifetime[0],&c,1)!=1) _exit(125);
        close(lifetime[0]);
        struct rlimit file={65536,65536};
        if(chroot("root") || chdir("/") || setrlimit(RLIMIT_FSIZE,&file) || prctl(PR_SET_NO_NEW_PRIVS,1,0,0,0)) _exit(125);
        if(!strcmp(argv[1],"empty")) {usleep(50000);_exit(0);}
#ifdef REHEARSE
        if(!strcmp(argv[1],"stall")) {if(!fork()) setsid();sleep(6);_exit(1);}
#endif
        if(!strcmp(argv[1],"http")) _exit(http_test());
        if(!strcmp(argv[1],"combo")) {
            execl("combo", "combo", "./ubusd", "./rpcd", "./uhttpd", (char *)NULL);
            _exit(126);
        }
        execv(argv[1],argv+1); _exit(126);
    }
    close(lifetime[0]);
    int fail=write(lifetime[1],"x",1)!=1, status; struct rusage ru;
    close(lifetime[1]);
    while(!fail) {
        pid_t r=wait4(p,&status,WNOHANG,&ru);
        if(r==p) break;
        long dt=micros()-start;
        if(r<0 || dt>1000000 || getppid()==1 || sample(dt) || ferror(stdout)) {fail=1;break;}
        usleep(5000);
    }
    if(fail) {kill(p,SIGKILL);waitpid(p,&status,0);puts("abort");return 124;}
    int rc=WIFEXITED(status)?WEXITSTATUS(status):127;
    printf("exit %d %ld %ld %ld\n",rc,micros()-start,usec(ru.ru_utime)+usec(ru.ru_stime),ru.ru_maxrss);
    return sample(micros()-start)?125:rc;
}
