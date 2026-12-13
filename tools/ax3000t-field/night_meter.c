#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <sys/wait.h>
static long us(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t)) exit(2);
    return t.tv_sec*1000000L+t.tv_nsec/1000;
}
int main(void) {
    char line[1024];
    for (int full=0;full<=1;++full) for(int i=0;i<20;++i) {
        long start=us();
        FILE *f=popen(full?"exec logread -l 0":"exec logread -l 1","r");
        if (!f) return 2;
        int count=0,last=0;
        while(fgets(line,sizeof line,f)) {
            char *p=strstr(line,"row-");
            if(!p) return 3;
            int value=atoi(p+4);
            if(count && value!=last+1) return 4;
            last=value; ++count;
        }
        if(pclose(f)!=0 || last!=128 || count!=(full?92:1)) return 5;
        printf("meter %d %d %d %ld\n",full,i,count,us()-start);
    }
    return 0;
}
