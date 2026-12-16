/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef PPE_LAB_H
#define PPE_LAB_H
#include <linux/module.h>
#include <linux/platform_device.h>
#include <linux/dma-mapping.h>
#include <linux/iopoll.h>
#include <linux/debugfs.h>
#include <linux/if_vlan.h>
#include <net/dst_metadata.h>
#include <net/dsa.h>
#include <net/pkt_cls.h>
#include <net/flow_offload.h>
#include <net/ipv6.h>

enum operation { START, STOP, RESET, MTU };

struct registers {
	u32 words[256];
	struct { u32 offset, data; } log[128];
	u32 writes;
	u32 values[4]; /* next MIB result */
	u32 reads;
	bool busy, hold;
};

struct lab {
	struct registers regs[3];
	void *foe[3];
	struct net_device *dev[3];
	u32 now, reclaim, atomic, locks, loads, generation, stale;
	int wifi, dsa, acquired[3], fault;
	u8 queue, bss, amsdu;
	u16 wcid;
	unsigned int pause_after;
	void (*between)(void);
	int (*init)(unsigned int version);
	void (*exit)(void);
	int (*life)(int n, enum operation op, int mtu);
	int (*tc)(struct flow_cls_offload *f, int n);
	int (*block)(void);
	int (*setup)(struct net_device *dev, enum tc_setup_type type, void *data);
	int (*dump)(int n, struct seq_file *m, bool bound);
	int (*open_bind)(struct inode *inode, struct file *file);
	void (*check)(struct sk_buff *skb, u16 slot);
	void (*rx)(int n, struct sk_buff *skb, u16 slot, u16 tick);
	unsigned int (*hash)(void *entry);
	void (*usage)(int n);
};
extern struct lab c_lab, rust_lab;
int ppe_test_netfilter(struct sk_buff *skb);
#endif
