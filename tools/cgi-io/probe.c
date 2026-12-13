/* Harmless fixture: report argv boundaries or emit a synthetic archive.
 * Never calls sysupgrade, a shell, or an external program. */
#include <stdio.h>
#include <poll.h>
#include <stdlib.h>
#include <sys/file.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    char cwd[4];
    if (!getcwd(cwd, sizeof(cwd)) || strcmp(cwd, "/"))
        return 2;
#ifdef COMPLETION
    /* Fixed, short consumer workloads, not elapsed-time assertions.
     * The only output is a private completion marker or short fixed reply. */
    if (argc == 2 && !strcmp(argv[1], "cleanup")) {
        close(STDOUT_FILENO);
        poll(NULL, 0, 250);
        FILE *marker = fopen(COMPLETION, "wx");
        return marker ? fclose(marker) : 1;
    }
    if (argc == 2 && !strcmp(argv[1], "deadline")) {
        /* After EOF the HTTP timer still owns this direct producer. A
         * private lock lives exactly as long as our open file. */
        FILE *marker = fopen(COMPLETION, "wx");
        if (!marker || flock(fileno(marker), LOCK_EX | LOCK_NB) ||
            write(STDOUT_FILENO, "ready", 5) != 5)
            return 1;
        close(STDOUT_FILENO);
        poll(NULL, 0, 5000);
        fputs("expired", marker);
        return fclose(marker);
    }
    if (argc == 2 && !strcmp(argv[1], "tail")) {
        pid_t child = fork();
        if (child != 0)
            return child < 0;
        poll(NULL, 0, 250);
        return write(STDOUT_FILENO, "tail", 4) != 4;
    }
#endif
    if (getenv("PROBE_PID")) {
        printf("%ld", (long)getpid());
        return 0;
    }
    if (argc == 3 && !strcmp(argv[0], "/sbin/sysupgrade") &&
        !strcmp(argv[1], "--create-backup") && !strcmp(argv[2], "-")) {
        fwrite("fixture\0archive", 1, 15, stdout);
        return 0;
    }
    for (int i = 1; i < argc; i++)
        fwrite(argv[i], 1, strlen(argv[i]) + 1, stdout);
    fflush(stdout);
    fputs("stderr", stderr);
    return 0;
}
