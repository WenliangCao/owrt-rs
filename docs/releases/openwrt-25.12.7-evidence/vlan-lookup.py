#!/usr/bin/env python3
"""Replay a released leaf C function on ordinary IEEE VLAN IDs, not a network or driver."""
import hashlib
from pathlib import Path
import subprocess as sp
import sys
import tempfile

HEAD=r'''
#include <stdio.h>
#include <stdint.h>
#include <assert.h>
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
#define htons(x) ((uint16_t)__builtin_bswap16((uint16_t)(x)))
#else
#define htons(x) ((uint16_t)(x))
#endif
#define ntohs(x) htons(x)
#define ETH_P_8021Q 0x8100
#define ETH_P_PPP_SES 0x8864
#define VLAN_VID_MASK 0x0fff
struct vlan_ethhdr {uint16_t h_vlan_TCI;};
struct pppoe_hdr {uint16_t sid;};
struct sk_buff {unsigned char vlan_present; uint16_t vlan_tci,vlan_proto,protocol; struct vlan_ethhdr v; struct pppoe_hdr p;};
struct flow_offload_tuple {struct {uint16_t id,proto;} encap[2];};
#define skb_vlan_tag_present(s) ((s)->vlan_present)
#define skb_vlan_tag_get(s) ((s)->vlan_tci)
#define skb_vlan_tag_get_id(s) ((s)->vlan_tci & VLAN_VID_MASK)
#define skb_mac_header(s) (&(s)->v)
#define skb_network_header(s) (&(s)->p)
'''
MAIN=r'''
int main(void){
 unsigned n=0,same=0,distinct=0;
 for(unsigned vid=1;vid<=4094;vid++) for(unsigned prio=0;prio<8;prio++) for(unsigned dei=0;dei<2;dei++){
   unsigned tci=vid | prio<<13 | dei<<12;
   unsigned vid2=1+(vid%4094), tci2=vid2 | ((prio+3)%8)<<13 | (!dei)<<12;
   for(unsigned mode=0;mode<4;mode++){
     struct sk_buff s={.vlan_present=mode!=1,.vlan_tci=tci,.vlan_proto=htons(ETH_P_8021Q),
        .protocol=htons(mode==0?0x0800:mode==3?ETH_P_PPP_SES:ETH_P_8021Q),
        .v={htons(mode==1?tci:tci2)},.p={htons(1234)}};
     struct flow_offload_tuple a={0},b={0};old_tuple(&s,&a);new_tuple(&s,&b);
     assert(a.encap[0].proto==htons(ETH_P_8021Q)&&a.encap[0].id==tci);
     assert(b.encap[0].proto==a.encap[0].proto&&b.encap[0].id==vid);
     if(mode==2){assert(a.encap[1].id==tci2 && b.encap[1].id==vid2);
        assert(a.encap[1].proto==htons(ETH_P_8021Q)&&a.encap[1].proto==b.encap[1].proto);}
     else if(mode==3){assert(a.encap[1].id==1234 && b.encap[1].id==1234 &&
        a.encap[1].proto==htons(ETH_P_PPP_SES) && b.encap[1].proto==a.encap[1].proto);}
     else {assert(a.encap[1].proto==0 && b.encap[1].proto==0);}
     ++n; if(a.encap[0].id==b.encap[0].id&&a.encap[1].id==b.encap[1].id)++same;else ++distinct;
   }
 }
 printf("%u ordinary tag representations; %u tuples unchanged, %u changed; no packet transmission\n",n,same,distinct);
 return 0;
}
'''
text=HEAD
for kind,root,expected in zip(('old','new'),sys.argv[1:],('1e743975f730d2073714b3a671dfc5ec87f09076f53ce1b0da20bc3a0cceb4a0','5c3d9b4492618f70d549cdbbe07302cb3e1e4e1da9fb39cc6ce7e71decc80e6f')):
    src=(Path(root)/'net/netfilter/nf_flow_table_ip.c').read_bytes()
    if hashlib.sha256(src).hexdigest()!=expected:raise ValueError('not the checked release file: '+kind)
    # Nested switch/if closes have indentation; only the outer brace is at column zero.
    start=src.decode().index('static void nf_flow_tuple_encap(')
    stop=src.decode().index('\n}\n',start)+3
    text+=src.decode()[start:stop].replace('nf_flow_tuple_encap',kind+'_tuple',1)
if len(sys.argv)!=3:raise SystemExit('old and new patched kernel roots required')
with tempfile.TemporaryDirectory() as w:
    src=Path(w)/'compare.c';exe=Path(w)/'compare'
    src.write_text(text+MAIN)
    sp.run(['cc','-std=gnu11','-O2','-Wall','-Wextra','-Werror',str(src),'-o',str(exe)],check=True)
    sp.run([str(exe)],check=True)
