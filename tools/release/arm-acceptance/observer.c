/* SPDX-License-Identifier: GPL-2.0-only
 * Isolated .6 reference diagnostic only. Exec the real /sbin/init as PID 1.
 * Keep a private inherited kmsg descriptor so a missing userland /dev node
 * cannot suppress the observation. No device, network or filesystem export. */
#define _GNU_SOURCE
#include <dirent.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>
static void readf(const char *p, char *out, size_t cap) {
 int f=open(p,O_RDONLY);ssize_t n=f<0?-1:read(f,out,cap-1);
 if(f>=0)close(f);
 if(n<0)n=0;
 out[n]=0;
 for(ssize_t i=0;i<n;i++)if(out[i]=='\n'||out[i]=='\r'||!out[i])out[i]=' ';
}
static void processes(int logfd) {
 char levels[80];readf("/proc/sys/kernel/printk",levels,sizeof levels);
 dprintf(logfd,"<3>OWRT-REF current console log levels: %s\n",levels);
 DIR *d=opendir("/proc");
 if(!d){ dprintf(logfd,"<3>OWRT-REF no procfs in observer root\n");return; }
 struct dirent *e;
 while((e=readdir(d))) {
  if(e->d_name[0]<'1'||e->d_name[0]>'9'||strlen(e->d_name)>12)continue;
  char p[320],args[96],name[32],chan[80];
  snprintf(p,sizeof p,"/proc/%s/cmdline",e->d_name);readf(p,args,sizeof args);
  if(!*args)continue; /* kernel workers have no cmdline */
  snprintf(p,sizeof p,"/proc/%s/comm",e->d_name);readf(p,name,sizeof name);
  snprintf(p,sizeof p,"/proc/%s/wchan",e->d_name);readf(p,chan,sizeof chan);
  dprintf(logfd,"<3>OWRT-REF task %s %s [%s] %s\n",e->d_name,name,chan,args);
 }
 closedir(d);
 const char *files[]={"/dev/console","/dev/null","/dev/kmsg","/tmp/qa-s99.entered","/tmp/run/ubus/ubus.sock",NULL};
 for(int i=0;files[i];i++){struct stat st;dprintf(logfd,"<3>OWRT-REF file %s exists=%d\n",files[i],!stat(files[i],&st));}
}
static void probe(int fd) {
 if(chdir("/proc/1/root")<0 || chroot(".")<0 || chdir("/")<0){dprintf(fd,"<3>OWRT-REF cannot enter PID1 root\n");_exit(1);}
 processes(fd);
 int status=0;pid_t child=fork();
 if(!child){
  dup2(fd,STDOUT_FILENO);dup2(fd,STDERR_FILENO);alarm(4);
  execl("/bin/ubus","ubus","-t","2","list",(char*)NULL);_exit(126);
 }
 if(child>0 && waitpid(child,&status,0)==child) dprintf(fd,"<3>OWRT-REF installed ubus list status=%d\n",status);
 _exit(0);
}
int main(void) {
 if(getpid()!=1)return 2;
 int f=open("/qa-kmsg",O_WRONLY|O_CLOEXEC);
 if(f<0)return 3;
 pid_t p=fork();
 if(p<0)return 4;
 if(!p){
  unsigned delays[]={10,2,2,2,4,8,16,32,55};
  for(unsigned i=0;i<sizeof delays/sizeof *delays;i++){
   sleep(delays[i]);dprintf(f,"<3>OWRT-REF passive sample %u\n",i+1);
   pid_t child=fork();if(!child)probe(f);if(child>0)(void)waitpid(child,NULL,0);
  }
  _exit(0);
 }
 dprintf(f,"<3>OWRT-REF exec original PID1\n");
 execl("/sbin/init","/sbin/init",(char*)NULL);return 5;
}
