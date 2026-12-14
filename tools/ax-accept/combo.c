#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <net/if.h>
#include <sys/ioctl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static long micros(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t)) return -1;
    return t.tv_sec * 1000000L + t.tv_nsec / 1000;
}

static void make_dir(const char *path) {
    if (mkdir(path, 0755) && errno != EEXIST) {
        perror(path);
        exit(10);
    }
}

static void fixture(void) {
    make_dir("/tmp");
    make_dir("/tmp/run");
    make_dir("/tmp/run/ubus");
    make_dir("/var");
    make_dir("/var/run");
    make_dir("/var/run/ubus");
    make_dir("/www");
    make_dir("/etc");
    make_dir("/etc/config");
    make_dir("/usr");
    make_dir("/usr/share");
    make_dir("/usr/share/rpcd");
    make_dir("/usr/share/rpcd/acl.d");

    FILE *f = fopen("/www/a", "w");
    if (!f || fputs("ok\n", f) < 0 || fclose(f)) exit(11);
    f = fopen("/etc/config/rpcd", "w");
    if (!f || fclose(f)) exit(12);
    f = fopen("/usr/share/rpcd/acl.d/fixture.json", "w");
    if (!f || fputs("{\"unauthenticated\":{\"read\":{\"ubus\":{\"luci\":[\"getVersion\",\"getFeatures\"]}}}}\n", f) < 0 || fclose(f)) exit(13);
}

static pid_t start(const char *path, char *const argv[]) {
    pid_t p = fork();
    if (p < 0) exit(14);
    if (!p) {
        execv(path, argv);
        _exit(126);
    }
    return p;
}

static int alive(pid_t p) {
    int status;
    pid_t r = waitpid(p, &status, WNOHANG);
    return r == 0;
}

static void stop(pid_t p) {
    if (p <= 0) return;
    kill(p, SIGTERM);
    for (int i = 0; i < 20; ++i) {
        if (waitpid(p, NULL, WNOHANG) == p) return;
        usleep(10000);
    }
    kill(p, SIGKILL);
    waitpid(p, NULL, 0);
}

static int send_all(int fd, const char *buf, size_t len) {
    while (len) {
        ssize_t n = send(fd, buf, len, 0);
        if (n <= 0) return -1;
        buf += n;
        len -= (size_t)n;
    }
    return 0;
}

static int http(const char *method, int cancel, const char *label, const char *needle) {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return 20;
    struct timeval tv = {.tv_sec = 0, .tv_usec = 300000};
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
    struct sockaddr_in addr = {
        .sin_family = AF_INET,
        .sin_port = htons(8080),
        .sin_addr.s_addr = htonl(INADDR_LOOPBACK),
    };
    if (connect(fd, (struct sockaddr *)&addr, sizeof addr)) {
        close(fd);
        return 21;
    }
    char body[512];
    const char *request;
    if (!strcmp(method, "static")) {
        request = "GET /a HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    } else {
        int n = snprintf(body, sizeof body,
            "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"call\",\"params\":[\"00000000000000000000000000000000\",\"luci\",\"%s\",{}]}",
            method);
        if (n < 0 || (size_t)n >= sizeof body) return 22;
        static char request_buf[1024];
        n = snprintf(request_buf, sizeof request_buf,
            "POST /ubus HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s",
            n, body);
        if (n < 0 || (size_t)n >= sizeof request_buf) return 23;
        request = request_buf;
    }
    if (send_all(fd, request, strlen(request))) {
        close(fd);
        return 24;
    }
    if (cancel) {
        close(fd);
        puts("cancel");
        return 0;
    }
    long start_us = micros();
    char response[32768];
    size_t used = 0;
    while (used + 1 < sizeof response) {
        ssize_t n = recv(fd, response + used, sizeof response - used - 1, 0);
        if (n < 0) { close(fd); return 25; }
        if (!n) break;
        used += (size_t)n;
    }
    close(fd);
    if (used + 1 == sizeof response) return 25;
    response[used] = 0;
    char *body_start = strstr(response, "\r\n\r\n");
    if (!body_start || strncmp(response, "HTTP/1.0 200 ", 13) || !strstr(body_start + 4, needle)) return 25;
    if (!strcmp(method,"static")) {
        if (strcmp(body_start + 4,"ok\n")) return 25;
    } else {
        if (!strstr(body_start + 4,"\"result\":[0,{")) return 25;
        printf("reply %s %s\n", label, body_start + 4);
    }
    printf("%s %ld\n", label, micros() - start_us);
    return 0;
}

int main(int argc, char **argv) {
    if (argc != 4) return 2;
    int fd=socket(AF_INET,SOCK_STREAM,0);
    struct ifreq req={.ifr_name="lo"};
    if (fd<0 || ioctl(fd,SIOCGIFFLAGS,&req)) return 13;
    req.ifr_flags|=IFF_UP;
    if (ioctl(fd,SIOCSIFFLAGS,&req)) return 13;
    close(fd);
    umask(022);
    fixture();
    pid_t bus = start(argv[1], (char *const[]){argv[1], NULL});
    usleep(60000);
    pid_t rpc = start(argv[2], (char *const[]){argv[2], NULL});
    usleep(150000);
    pid_t web = start(argv[3], (char *const[]){argv[3], "-f", "-h", "/www", "-p", "127.0.0.1:8080", "-u", "/ubus", NULL});
    usleep(100000);
    int rc = alive(bus) && alive(rpc) && alive(web);
    if (rc) rc = !http("static", 0, "static", "ok\n");
    if (rc) rc = !http("getVersion", 0, "version", "\"revision\":");
    if (rc) rc = !http("getVersion", 1, "cancel", "");
    if (rc) rc = !http("getVersion", 0, "version_after_cancel", "\"revision\":");
    if (rc) rc = !http("getFeatures", 0, "features", "\"firewall\":");
    stop(web);
    stop(rpc);
    stop(bus);
    return rc ? 0 : 26;
}
