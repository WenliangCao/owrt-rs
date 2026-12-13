/* Harmless fixture: report argv boundaries or emit a synthetic archive.
 * Never calls sysupgrade, a shell, or an external program. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    char cwd[4];
    if (!getcwd(cwd, sizeof(cwd)) || strcmp(cwd, "/"))
        return 2;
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
