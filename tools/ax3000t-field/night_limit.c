/* External supervisor. The namespace launcher and init both use PDEATHSIG. */
#define _GNU_SOURCE
#include <signal.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>
#include <errno.h>
#include <time.h>
#include <stdio.h>
int main(int argc, char **argv) {
    if (argc < 3) return 125;
    int seconds = atoi(argv[1]);
    if (seconds < 1 || seconds > 45) return 125;
    sigset_t set;
    sigemptyset(&set);
    sigaddset(&set, SIGCHLD);
    if (sigprocmask(SIG_BLOCK, &set, NULL)) return 125;
    pid_t pid = fork();
    if (pid < 0) return 125;
    if (!pid) {
        if (sigprocmask(SIG_UNBLOCK, &set, NULL)) _exit(125);
        execv(argv[2], argv+2);
        _exit(125);
    }
    struct timespec limit = {seconds, 0};
    int status;
    int expired = sigtimedwait(&set, NULL, &limit) != SIGCHLD;
    if (expired) kill(pid, SIGKILL);
    while (waitpid(pid, &status, 0) < 0) if (errno != EINTR) return 125;
    if (expired) return 124;
    return WIFEXITED(status) ? WEXITSTATUS(status) : 128+WTERMSIG(status);
}
