/* Private stdin fixture: complete synthetic replies only. No service or config. */
#include "dnsmasq.h"

int main(void)
{
    static struct daemon state;
    daemon = &state;
    unsigned short row[2];
    while (fread(row, sizeof(row), 1, stdin) == 1) {
        unsigned short type = ntohs(row[0]);
        size_t length = ntohs(row[1]);
        union { struct dns_header header; unsigned char data[65535]; } packet;
        if (length < sizeof(struct dns_header) || fread(packet.data, length, 1, stdin) != 1)
            return 1;
        struct rrlist filter = {type, NULL};
        daemon->filter_rr = type ? &filter : NULL;
        size_t ends = rrfilter(&packet.header, &length, type ? RRFILTER_CONF : RRFILTER_EDNS0);
        /* rrfilter counts both the start and the end pointer per match. */
        if (ends % 2 || length > ntohs(row[1])) return 2;
        row[0] = htons(ends / 2);
        row[1] = htons(length);
        if (fwrite(row, sizeof(row), 1, stdout) != 1 || fwrite(packet.data, length, 1, stdout) != 1)
            return 3;
    }
    return ferror(stdin) || fflush(stdout);
}
