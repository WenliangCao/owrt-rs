/* Run as a child of night_ring_inside.sh in an isolated release root. */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define check(ok) do { if (!(ok)) { fprintf(stderr,"line %d: %s (errno=%d)\n",__LINE__,#ok,errno); exit(2); } } while (0)

static int worker, sock, sent, lap;
static clockid_t daemon_clock;
static long ns(clockid_t clock) {
    struct timespec t;
    check(!clock_gettime(clock, &t));
    return t.tv_sec*1000000000L+t.tv_nsec;
}

static FILE *proc(const char *name) {
    char path[64];
    snprintf(path,sizeof path,"/proc/%d/%s",worker,name);
    FILE *f=fopen(path,"r");
    check(f);
    return f;
}

static int fds(void) {
    char path[64];
    snprintf(path,sizeof path,"/proc/%d/fd",worker);
    DIR *dir=opendir(path);
    check(dir);
    int count=0;
    while (readdir(dir)) ++count;
    closedir(dir);
    return count-2;
}

static void memory(const char *phase) {
    int anon=-1,rssanon=-1,hwm=-1;
    long faults=-1;
    char line[1024];
    FILE *f=proc("smaps_rollup");
    while (fgets(line,sizeof line,f)) sscanf(line,"Anonymous: %d",&anon);
    fclose(f);
    f=proc("status");
    while (fgets(line,sizeof line,f)) {
        sscanf(line,"RssAnon: %d",&rssanon);
        sscanf(line,"VmHWM: %d",&hwm);
    }
    fclose(f);
    f=proc("stat");
    check(fgets(line,sizeof line,f));
    check(sscanf(strrchr(line,')')+1," %*c %*d %*d %*d %*d %*d %*u %ld",&faults)==1);
    fclose(f);
    check(anon>=0 && rssanon>=0 && hwm>=0);
    printf("mem %s %d %d %d %d %ld %d\n",phase,sent,anon,rssanon,hwm,faults,fds());
}

static int sizes[3023];

/* Unless varying(), exactly 75 bytes after priority removal. The retained record is 108 B. */
static int message(char *body, int id) {
    int len=sizes[0]?sizes[((id-1)*2237)%3023]:75;
    check(snprintf(body,76,"j3-%06d-",id)==10);
    memset(body+10,'x',len-10);
    body[len]=0;
    return len;
}

static void fill(int end) {
    check(end<=120000 && end>=sent);
    char raw[256]="<14>";
    while (sent<end) {
        int len=4+message(raw+4,sent+1);
        check(send(sock,raw,len,0)==len);
        ++sent;
    }
    usleep(20000); /* drain the last few datagrams before the validating read */
}

static void validate(char *line,int id) {
    char expected[256];
    int len=message(expected,id);
    char *p=strstr(line,"j3-");
    if (!p || strncmp(p,expected,len) || strcmp(p+len,"\n")) {
        fprintf(stderr,"expected %d, got %.120s\n",id,line);
        exit(3);
    }
}

static void query(int lines,int trial) {
    char arg[16], line[256];
    int retained=sent<=lap?sent:lap-(sent%lap!=0);
    int count=lines && lines<retained?lines:retained;
    snprintf(arg,sizeof arg,"%d",lines);
    long self=ns(CLOCK_PROCESS_CPUTIME_ID);
    long cpu=ns(daemon_clock), start=ns(CLOCK_MONOTONIC);
    int out[2];
    check(!pipe2(out,O_CLOEXEC));
    pid_t child=fork();
    check(child>=0);
    if (!child) {
        check(dup2(out[1],1)==1);
        execl("/sbin/logread","logread","-l",arg,(char *)NULL);
        _exit(127);
    }
    close(out[1]);
    FILE *f=fdopen(out[0],"r");
    check(f);
    int got=0;
    while (fgets(line,sizeof line,f)) {
        if (sizes[0] && !lines && !got) {
            char *tag=strstr(line,"j3-");
            check(tag);
            count=sent-atoi(tag+3)+1; /* independently verify the start offline */
        }
        validate(line,sent-count+(++got));
    }
    check(!ferror(f));
    fclose(f);
    int status;
    struct rusage client;
    check(wait4(child,&status,0,&client)==child && status==0);
    long elapsed=ns(CLOCK_MONOTONIC)-start;
    cpu=ns(daemon_clock)-cpu;
    self=ns(CLOCK_PROCESS_CPUTIME_ID)-self;
    long client_us=(client.ru_utime.tv_sec+client.ru_stime.tv_sec)*1000000L
                  +client.ru_utime.tv_usec+client.ru_stime.tv_usec;
    printf("read %d %d %d %d %ld %ld %ld %ld\n",sent,lines,trial,got,elapsed,cpu,client_us,self);
    check(got==count);
}

static void reads(int trials) {
    for (int i=0;i<=trials;++i) {
        query(1,i);
        query(100,i);
        query(0,i);
    }
    memory("read");
}

static void occupancy(int trials) {
    int short_ring=lap<3023;
    int marks[]={64,128,1024,2048,3023,4096,6144,8192,12288,16384};
    for (unsigned i=0;i<sizeof marks/sizeof *marks && marks[i]<lap;++i) {
        fill(marks[i]);
        memory("fill");
        if (sent==3023 || (short_ring && sent==128)) reads(trials);
    }
    fill(lap);
    memory("full");
    reads(trials);
    fill(lap+1);
    memory("wrap1");
    query(0,0);
    fill(2*lap);
    memory("full2");
    query(0,0);
    fill(2*lap+lap/2);
    memory("wrap2");
    reads(trials);
    fill(4*lap+lap/2);
    memory("wrap4");
    query(0,0);
    memory("end");
}

#include "night_ring_controls.h"

int main(int argc,char **argv) {
    struct stat st;
    check(argc==4 && getppid()==2 && getenv("OWRT_BENCH_NAMESPACE"));
    check(!stat("/proc/kmsg",&st) && S_ISFIFO(st.st_mode));
    setvbuf(stdout,NULL,_IOLBF,0);
    worker=atoi(argv[1]);
    lap=(atoi(argv[2])*1024-1)/108;
    check(worker>2 && (lap==151 || lap==19418));
    check(!clock_getcpuclockid(worker,&daemon_clock));
    struct sockaddr_un address={.sun_family=AF_UNIX,.sun_path="/dev/log"};
    sock=socket(AF_UNIX,SOCK_DGRAM|SOCK_CLOEXEC,0);
    check(sock>=0 && !connect(sock,(struct sockaddr *)&address,sizeof address));
    memory("base");
    if (!strcmp(argv[3],"pilot")) occupancy(0);
    else if (!strcmp(argv[3],"measure")) occupancy(8);
    else if (!strcmp(argv[3],"dry")) dry();
    else if (!strcmp(argv[3],"mixed")) varying();
    else if (!strcmp(argv[3],"slow")) follows();
    else if (!strcmp(argv[3],"boundary")) boundary();
    else if (!strcmp(argv[3],"slots")) slots();
    else if (!strcmp(argv[3],"pressure")) pressure(0);
    else if (!strcmp(argv[3],"rescue")) pressure(1);
    else if (!strcmp(argv[3],"fragments")) fragments();
    else return 4;
    close(sock);
    return 0;
}
