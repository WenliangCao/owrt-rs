/* Private working directory: "hosts", "opts" and an anonymous lease file.
 * No service, network interfaces, configuration scripts or packet processing. */
#include "dnsmasq.h"
#include <assert.h>
#ifdef NDEBUG
#error DHCP file oracle requires assertions
#endif

int main(int argc, char **argv)
{
  assert(argc == 4);
  int n = atoi(argv[1]), extra = atoi(argv[2]), base = atoi(argv[3]);
  assert(n >= 0 && n <= 150);
  char a0[] = "test", a1[] = "-C", a2[] = "/dev/null", a3[] = "--no-hosts",
    a4[] = "--no-resolv", a5[] = "--log-facility=-", a6[] = "--leasefile-ro",
    a7[] = "--dhcp-host=192.0.2.253,main", a8[] = "--dhcp-hostsfile=hosts",
    a9[] = "--dhcp-optsfile=opts";
  char *args[] = {a0,a1,a2,a3,a4,a5,a6,a8,a9,base ? a7 : NULL,NULL};
  rand_init();
  read_opts(9 + !!base, args, "dhcp-files");
  assert(daemon->log_file && !strcmp(daemon->log_file, "-"));
  assert(!log_start(NULL, -1));
  assert(option_bool(OPT_LEASE_RO) && !daemon->lease_change_command);
  for (int pass = 0; pass < 2; pass++)
    {
      reread_dhcp();
      for (struct dhcp_config *h = daemon->dhcp_conf; h; h = h->next)
        {
          assert(h->hostname && have_config(h, CONFIG_ADDR));
          printf("H %s %s\n", inet_ntoa(h->addr), h->hostname);
        }
      for (struct dhcp_opt *o = daemon->dhcp_opts; o; o = o->next)
        printf("O %d %.*s\n", o->opt, o->len, (char *)o->val);
    }
  lease_init(100);
  FILE *f = daemon->lease_stream = tmpfile();
  assert(f);
  for (int i = 0; i < n; i++)
    {
      struct in_addr ip = {.s_addr = htonl(0xc0000201u + i*137%n)};
      struct dhcp_lease *lease = lease4_allocate(ip);
      unsigned char hw[] = {2,0,0,0,0,i}, id[] = {1,i};
      unsigned char agent[] = {i,255}, vendor[] = {0xab,i};
      char host[8];
      assert(lease);
      snprintf(host, sizeof(host), "h%u", (unsigned char)i);
      lease_set_hwaddr(lease, hw, i%2 ? NULL : id, 6, 1, i%2 ? 0 : 2, 100, 0);
      lease_set_expires(lease, 43200, 100);
      lease_set_hostname(lease, host, 0, NULL, NULL);
      if (extra && !(i%2)) lease_set_agent_id(lease, agent, 2);
      if (extra && !(i%3)) lease_set_vendorclass(lease, vendor, 2);
    }
  lease_update_file(100);
  assert(!ferror(f));
  rewind(f);
  for (int c; (c = getc(f)) != EOF; )
    putchar(c);
  assert(!ferror(f) && !fclose(f));
  return 0;
}
