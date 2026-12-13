/* Offline transport for the *temporary*, hash-pinned BusyBox build.
 * The upstream CLI, state machine, option encoder/decoder, fill_envp(),
 * script ordering and packet.c output serializers are not reimplemented.
 * Input: P index hexadecimal-BOOTP; D index ms; T; S signum ms;
 * B renewals index; F fail-the-next-send; H next-hook-ms.
 * The driver supplies only a synthetic, closed environment.
 */
#define SLOTS 16
static struct dhcp_packet sample[SLOTS];
static unsigned size_at[SLOTS], slot_id, repeated, half, fail_send, delay_hook;
static unsigned sends, hooks, items, next_id;
static unsigned long long msec;
static int signo, bench;

static void emit_hex(const void *src, size_t count)
{
    size_t i;
    const unsigned char *b = src;
    for (i = 0; i < count; ++i) printf("%02x", b[i]);
}

int fixture_send(const void *src, unsigned len, uint32_t dest);
int fixture_send(const void *src, unsigned len, uint32_t dest)
{
    sends++;
    if (!bench) {
        printf("F %llu %08x ", msec, ntohl(dest));
        emit_hex(src, len);
        putchar('\n');
    }
    if (fail_send) {
        fail_send = 0;
        errno = ENETUNREACH;
        return -1;
    }
    return (int)len;
}

static int fixture_spawn(char **args)
{
    char **p;
    if (!args[0] || !args[1] || args[2]) abort();
    hooks++;
    if (!bench) printf("H %llu %s %s", msec, args[0], args[1]);
    for (p = environ; *p; ++p) {
        char *eq = strchr(*p, '=');
        /* Only the environment created by the original fill_envp(). */
        if (!eq || !((*p)[0] >= 'a' && (*p)[0] <= 'z')) continue;
        items++;
        if (!bench) {
            printf(" %.*s=", (int)(eq - *p), *p);
            emit_hex(eq + 1, strlen(eq + 1));
        }
    }
    if (!bench) putchar('\n');
    msec += delay_hook;
    delay_hook = 0;
    return 17; /* a failed callback must not cause a second invocation */
}

static int fixture_link(int *index, uint8_t *mac)
{
    const unsigned char fixed[6] = {2, 0, 0, 0, 0, 7};
    *index = 7;
    memcpy(mac, fixed, 6);
    return 0;
}

static int fixture_recv(struct dhcp_packet *dest)
{
    if (!size_at[slot_id]) abort();
    *dest = sample[slot_id];
    dest->xid = client_data.xid;
    return size_at[slot_id];
}

static int fixture_wait(struct pollfd *p, int timeout)
{
    char op;
    unsigned arg, delta, i;
    char data[1257];
    signo = 0;
    p[0].revents = p[1].revents = 0;
    for (;;) {
        if (repeated) {
            if (!half) { half = 1; msec += timeout; return 0; }
            half = 0;
            repeated--;
            p[1].revents = POLLIN;
            return 1;
        }
        if (scanf(" %c", &op) != 1) op = 'Q';
        switch (op) {
        case 'P':
            if (scanf("%u %1256s", &arg, data) != 2 || arg >= SLOTS ||
                (strlen(data) & 1) || strlen(data) < 480) abort();
            size_at[arg] = strlen(data) / 2;
            for (i = 0; i < size_at[arg]; i++) {
                if (sscanf(data + 2*i, "%2hhx", (uint8_t *)&sample[arg] + i) != 1) abort();
            }
            break;
        case 'S':
            if (scanf("%d %u", &signo, &delta) != 2) abort();
            msec += delta;
            p[0].revents = POLLIN;
            return 1;
        case 'D':
            if (scanf("%u %u", &slot_id, &delta) != 2 || slot_id >= SLOTS) abort();
            msec += delta;
            p[1].revents = POLLIN;
            return 1;
        case 'T':
            msec += timeout;
            return 0;
        case 'B':
            if (scanf("%u %u", &repeated, &slot_id) != 2 || slot_id >= SLOTS) abort();
            break;
        case 'F': fail_send = 1; break;
        case 'H':
            if (scanf("%u", &delay_hook) != 1) abort();
            break;
        case 'Q':
            if (bench) printf("M %llu %u %u %u\n", msec, sends, hooks, items);
            signo = SIGTERM;
            p[0].revents = POLLIN;
            return 1;
        default: abort();
        }
    }
}

#undef bb_info_msg
#undef bb_simple_info_msg
#undef bb_error_msg
#undef write_pidfile
#undef remove_pidfile
#undef monotonic_sec
#undef monotonic_us
#undef spawn_and_wait
#undef poll
#define bb_info_msg(...) ((void)0)
#define bb_simple_info_msg(...) ((void)0)
#define bb_error_msg(...) ((void)0)
#define write_pidfile(...) ((void)0)
#define remove_pidfile(...) ((void)0)
#define monotonic_sec() (1000u + (unsigned)(msec / 1000))
#define monotonic_us() 0
#define rand() (0x04030201 + next_id++)
#define spawn_and_wait(args) fixture_spawn(args)
#define udhcp_sp_setup() do { bench = getenv("BENCH") != NULL; clearenv(); } while (0)
#define udhcp_sp_fd_set(...) ((void)0)
#define udhcp_sp_read() signo
#define udhcp_read_interface(name, index, ip, mac) fixture_link(index, mac)
#define poll(p, count, timeout) fixture_wait(p, timeout)
#define sleep(t) ((void)(msec += 1000u * (t)))
#define openlog(...) ((void)0)
