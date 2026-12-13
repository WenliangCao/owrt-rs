/* The pinned packet.c is retained down to sendto()/safe_write().
 * Never create a live socket or route this synthetic output. */
extern int fixture_send(const void *src, unsigned len, uint32_t dest);
#undef socket
#undef bind
#undef connect
#undef setsockopt_reuseaddr
#undef setsockopt_bindtodevice
#undef sendto
#undef safe_write
#undef close
#define socket(...) 101
#define bind(...) 0
#define connect(...) 0
#define setsockopt_reuseaddr(...) ((void)0)
#define setsockopt_bindtodevice(...) 0
#define sendto(fd, ptr, len, flags, addr, size) fixture_send(ptr, len, dest_nip)
#define safe_write(fd, ptr, len) fixture_send(ptr, len, dest_nip)
#define close(...) ((void)0)
