#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""A normal DHCPv6 IA_NA lease, a real renew and the same IPv6 TCP socket.
The ordinary peer advertises no prefix delegation; do not infer IA_PD or
real ISP behavior. No synthetic UBUS event, frame injection, or host route.
"""
import ipaddress
import json
import socket
import sys
import time

LINK=ipaddress.ip_network('2001:db8:18::/64')
FIRST=int(ipaddress.ip_address('2001:db8:18::10'))
LAST=int(ipaddress.ip_address('2001:db8:18::30'))

def check(dest, ns, start, wait, guest, call, exchange):
    def events(kind='reply'):
        data=(dest/'dhcp.log').read_text(errors='replace').lower().splitlines()
        # dnsmasq's --log-dhcp reports 'DHCPREPLY(owsrv0) ...' for IPv6;
        # do not confuse it with the v4 DHCPACK or an unsolicited RA.
        return sum(('dhcp'+kind+'(owsrv0)') in line for line in data)
    def address():
        st=json.loads(guest('/bin/ubus','-t','1','call','network.interface.wan6','status'))
        for entry in st.get('ipv6-address',[]):
            v=ipaddress.ip_address(entry['address'])
            if st.get('up') and v in LINK and FIRST<=int(v)<=LAST:return str(v)
        return None
    a=wait(address,60,'installed DHCPv6 client must acquire an actual IA_NA pool address')
    t0=time.monotonic()
    def ready():
        rows=json.loads(call('ip','-j','-6','addr','show','dev','owwan0'))
        return any(v.get('local')==a and not v.get('tentative') and not v.get('dadfailed') and not v.get('deprecated')
                   for row in rows for v in row.get('addr_info',[]))
    # The published C and Rust products both report the leased IA_NA before
    # Linux finishes DAD (real EADDRNOTAVAIL). Never bypass DAD or change
    # the runner's timing; wait for its own kernel's usable address state.
    wait(ready,15,'leased source address must actually complete normal DAD')
    to_ready=round(1000*(time.monotonic()-t0))
    wait(lambda:events()>0,4,'peer replied to initial DHCPv6 request')
    # Bind the acquired address, not a simultaneous RA-derived address. The
    # connection is required to remain usable across an ordinary WAN6 renew.
    route=json.loads(call('ip','-j','-6','route','get','2001:db8:18::1','from',a))[0]
    if route.get('dev')!='owwan0':raise ValueError(('wrong IPv6 route',route))
    start('tcp6',ns+[sys.executable,'-u','-c',"""import socket
with socket.create_server(('2001:db8:18::1',18081),family=socket.AF_INET6) as s:
 print('ready',flush=True)
 with s.accept()[0] as c:
  while d:=c.recv(1024):c.sendall(d)
"""])
    wait(lambda:b'ready' in (dest/'tcp6.log').read_bytes(),4,'IPv6 peer echo socket')
    with socket.socket(socket.AF_INET6,socket.SOCK_STREAM) as sock:
        sock.settimeout(5);sock.bind((a,0));sock.connect(('2001:db8:18::1',18081));exchange(sock,b'initial-IPv6-TCP\n')
        n=events();rn=events('renew');guest('/bin/ubus','call','network.interface.wan6','renew')
        wait(lambda:events()>n and events('renew')>rn,30,'real DHCPv6 RENEW and a second REPLY on the peer')
        wait(lambda:address()==a,6,'unchanged leased address after renew');exchange(sock,b'same-IPv6-TCP-after-renew\n')
    return {'configured_peer':'ordinary RA and stateful DHCPv6, IA_NA only','lease':a,'ubus_address_to_dad_ready_ms':to_ready,'same_tcp_across_renew':True,'dhcpv6_replies':events(),'dhcpv6_renews':events('renew'),'route_dev':route['dev'],'prefix_delegation':'not exercised'}
