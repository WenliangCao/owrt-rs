/* Additional J3 process tests, not part of the timing path. */
#include <poll.h>

static void dry(void) {
    const int marks[]={1024,3023,6144,8192,12288,16384,19418,20480,24576,
                       28672,32768,36864,38836,58254,77672,97090,100000};
    for (unsigned i=0;i<sizeof marks/sizeof *marks;++i) {
        fill(marks[i]);
        memory("dry");
    }
    query(0,0);
    memory("end");
}

static void varying(void) {
    FILE *f=fopen("/tmp/test/lengths.csv","r");
    char row[128];
    check(f && fgets(row,sizeof row,f));
    int n=0, len, count;
    while (fscanf(f,"%d,%d",&len,&count)==2) {
        check(len>=61 && len<=241 && count>=1 && count<=3023-n);
        for (int i=0;i<count;++i) sizes[n++]=len-37;
    }
    fclose(f);
    check(n==3023);
    const int marks[]={3023,6046,12092,18138,21161,30230,45345,63483,96736};
    for (unsigned i=0;i<sizeof marks/sizeof *marks;++i) {
        fill(marks[i]);
        memory("mixed");
        reads(0);
    }
}

static void paused(int overload) {
    int out[2],status;
    int baseline=fds(), start=sent;
    check(!pipe2(out,O_CLOEXEC));
    pid_t reader=fork();
    check(reader>=0);
    if (!reader) {
        check(dup2(out[1],1)==1);
        execl("/sbin/logread","logread","-f","-l","1",(char *)NULL);
        _exit(127);
    }
    close(out[1]);
    for (int i=0;i<100 && fds()==baseline;++i) usleep(10000);
    check(fds()==baseline+1);
    check(!kill(reader,SIGSTOP));
    check(waitpid(reader,&status,WUNTRACED)==reader && WIFSTOPPED(status));
    memory("pause");
    int steps[]={2048,16384,32768,37888,39424,40960};
    for (unsigned i=0;i<(overload ? sizeof steps/sizeof *steps : 1);++i) {
        fill(start+steps[i]);
        memory("blocked");
        query(1,0);
    }
    check(!kill(reader,SIGCONT));
    int got=0, first=0, last=0, jumps=0;
    char buf[8192];
    int have=0;
    struct pollfd p={.fd=out[0],.events=POLLIN};
    long stop=ns(CLOCK_MONOTONIC)+3000000000L;
    while (ns(CLOCK_MONOTONIC)<stop && last<sent && got<120000) {
        int ready=poll(&p,1,1500);
        check(ready>=0);
        if (!ready) break;
        int bytes=read(out[0],buf+have,sizeof buf-have);
        check(bytes>=0);
        if (!bytes) break;
        have+=bytes;
        char *from=buf, *end;
        while ((end=memchr(from,'\n',buf+have-from))) {
            char line[256];
            int len=end-from+1;
            check(len>0 && len<256);
            memcpy(line,from,len);
            line[len]=0;
            char *tag=strstr(line,"j3-");
            check(tag);
            int id=atoi(tag+3);
            check(id>=start && id<=sent);
            validate(line,id);
            if (!got) first=id;
            else if (last+1!=id) {
                printf("jump %d %d\n",last,id);
                ++jumps;
            }
            ++got;
            last=id;
            from=end+1;
        }
        have-=from-buf;
        memmove(buf,from,have);
        check(have<256);
    }
    memory("resume");
    int exited=waitpid(reader,&status,WNOHANG);
    check(exited>=0);
    if (!exited) {
        check(!kill(reader,SIGTERM));
        check(waitpid(reader,&status,0)==reader);
    }
    close(out[0]);
    printf("follow %d %d %d %d %d %d %d %d %d\n",start,sent,got,first,last,jumps,have,!!exited,status);
    for (int i=0;i<100 && fds()!=baseline;++i) usleep(10000);
    memory("closed");
    check(fds()==baseline);
    query(100,0);
    query(0,0);
}

static void follows(void) {
    fill(1);
    paused(0);
    paused(1);
    fill(sent+1);
    query(1,0);
    memory("end");
}

/* Check a separate non-stream reply path and stream admission status. */
static void call(int lines,int stream) {
    char req[96],row[512];
    if (lines) snprintf(req,sizeof req,"{\"lines\":%d,\"stream\":%s,\"oneshot\":true}",lines,stream?"true":"false");
    else strcpy(req,stream?"{\"stream\":true,\"oneshot\":true}":"{\"stream\":false}");
    int out[2];
    check(!pipe2(out,O_CLOEXEC));
    pid_t child=fork();
    check(child>=0);
    if (!child) {
        check(dup2(out[1],1)==1);
        execl("/bin/ubus","ubus","-t","3","call","log","read",req,(char *)NULL);
        _exit(127);
    }
    close(out[1]);
    FILE *f=fdopen(out[0],"r");
    check(f);
    int count=0;
    while (fgets(row,sizeof row,f)) {
        char *tag=strstr(row,"j3-");
        if (tag) {
            char expected[76];
            int id=sent-(lines?lines:sent)+1+count;
            int len=message(expected,id);
            check(!strncmp(tag,expected,len) && tag[len]=='"');
            ++count;
        }
    }
    check(!ferror(f));
    fclose(f);
    int status;
    check(waitpid(child,&status,0)==child && WIFEXITED(status));
    printf("bus %d %d %d %d %d %d\n",sent,lines,stream,count,WEXITSTATUS(status),fds());
}

static void boundary(void) {
    fill(lap);
    memory("full");
    call(0,0);
    memory("refused");
    call(1,0);
    call(6096,0);
    call(6097,0);
    fill(lap+1);
    call(100,0);
    query(1,0);
    memory("end");
}

static void wait_for_fds(int count) {
    for (int j=0;j<100 && fds()!=count;++j) usleep(10000);
    check(fds()==count);
}

static void slots(void) {
    pid_t readers[64];
    int baseline=fds(),status;
    fill(1);
    call(1,1);
    wait_for_fds(baseline);
    for (int i=0;i<64;++i) {
        readers[i]=fork();
        check(readers[i]>=0);
        if (!readers[i]) {
            check(freopen("/dev/null","w",stdout));
            execl("/sbin/logread","logread","-f","-l","1",(char *)NULL);
            _exit(127);
        }
        wait_for_fds(baseline+i+1);
        if (i==0) query(1,0);
    }
    memory("limit");
    call(1,1);
    fill(2);
    call(1,0);
    for (int i=0;i<64;++i) {
        check(!kill(readers[i],SIGTERM));
        check(waitpid(readers[i],&status,0)==readers[i]);
        if (i==0) {
            wait_for_fds(baseline+63);
            call(1,1);
            query(1,0);
        }
    }
    wait_for_fds(baseline);
    query(1,0);
    memory("end");
}

/* A new full stream may be refused while healthy tail reads still fit. */
static void try_full_read(pid_t release) {
    int out[2],status;
    check(!pipe2(out,O_CLOEXEC));
    long start=ns(CLOCK_MONOTONIC);
    pid_t child=fork();
    check(child>=0);
    if (!child) {
        check(dup2(out[1],1)==1);
        alarm(release?9:4);
        execl("/sbin/logread","logread","-l","0",(char *)NULL);
        _exit(127);
    }
    close(out[1]);
    if (release) {
        struct pollfd p={.fd=out[0],.events=POLLIN};
        int wait=poll(&p,1,2000);
        check(wait>=0);
        printf("holding %d %d %ld\n",wait,fds(),ns(CLOCK_MONOTONIC)-start);
        check(!kill(release,SIGKILL));
        check(waitpid(release,&status,0)==release && WIFSIGNALED(status));
    }
    FILE *f=fdopen(out[0],"r");
    check(f);
    int retained=sent<=lap?sent:lap-(sent%lap!=0), got=0;
    char row[256];
    while (fgets(row,sizeof row,f)) validate(row,sent-retained+(++got));
    check(!ferror(f));
    fclose(f);
    check(waitpid(child,&status,0)==child);
    printf("attempt %d %d %d %d %ld\n",sent,got,status,fds(),ns(CLOCK_MONOTONIC)-start);
}

static void pressure(int rescue) {
    int baseline=fds(),status;
    fill(1);
    pid_t reader=fork();
    check(reader>=0);
    if (!reader) {
        check(freopen("/dev/null","w",stdout));
        execl("/sbin/logread","logread","-f","-l","1",(char *)NULL);
        _exit(127);
    }
    wait_for_fds(baseline+1);
    check(!kill(reader,SIGSTOP));
    check(waitpid(reader,&status,WUNTRACED)==reader && WIFSTOPPED(status));
    int marks[]={18000,19418,20000,24000};
    for (unsigned i=rescue?3:0;i<sizeof marks/sizeof *marks;++i) {
        fill(marks[i]);
        memory("held");
        call(0,1);
        wait_for_fds(baseline+1);
        try_full_read(rescue?reader:0);
        query(1,0);
    }
    if (!rescue) {
        check(!kill(reader,SIGKILL));
        check(waitpid(reader,&status,0)==reader && WIFSIGNALED(status));
    }
    wait_for_fds(baseline);
    call(0,1);
    wait_for_fds(baseline);
    try_full_read(0);
    memory("end");
}

/* Only feed the private FIFO created by night_lab.sh. Never open the kernel log. */
static void fragments(void) {
    struct stat mock,bound;
    int pipe_fd=open("/dev/mock",O_WRONLY|O_CLOEXEC|O_NOFOLLOW);
    check(pipe_fd>=0 && !fstat(pipe_fd,&mock) && S_ISFIFO(mock.st_mode));
    check(!stat("/proc/kmsg",&bound) && bound.st_dev==mock.st_dev && bound.st_ino==mock.st_ino);
    char chunk[256*80];
    for (int i=0;i<256;++i) {
        char *line=chunk+i*80;
        memcpy(line,"<14>",4);
        message(line+4,i+81);
        line[79]='\n';
    }
    fill(1);
    for (int i=1;i<80;++i) {
        char line[80]="<14>";
        message(line+4,i+1);
        line[79]='\n';
        check(write(pipe_fd,line,i)==i);
        usleep(10000);
        query(1,0);
        check(write(pipe_fd,line+i,80-i)==80-i);
        ++sent;
        usleep(10000);
        query(1,0);
    }
    query(0,0);
    check(write(pipe_fd,chunk,sizeof chunk)==sizeof chunk);
    sent+=256;
    usleep(20000);
    query(0,0);
    close(pipe_fd);
    memory("end");
}
