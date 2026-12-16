/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_PPE_ABI_H
#define OWRT_PPE_ABI_H
#ifdef __KERNEL__
#include <linux/types.h>
#else
#include <stddef.h>
#include <stdint.h>
typedef uint8_t u8;
typedef int8_t s8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64;
#endif

/* Types shared with src/platform.rs. None contains a Linux pointer. */
struct ppe_soc {
	u8 version, offload, stride, ways, accounting, old_boundary, engines, reserved;
};
struct ppe_counts { u64 bytes, packets; };
struct ppe_stats { struct ppe_counts delta; u32 idle, reserved; };
struct ppe_image { u32 word[32]; };
struct ppe_match {
	u32 flags, count, src[4], dst[4], ports;
	u8 mac[12];
	u16 tpid, vid;
	u8 family, proto;
	s8 ingress;
	u8 reserved;
};
struct ppe_action { u32 op, offset, mask, value; };
struct ppe_output { u8 wireless, index; s8 dsa; u8 queue, bss, amsdu; u16 wcid; };
struct ppe_frame { u8 mac[12]; u16 proto, vid; };
struct ppe_line {
	struct ppe_counts counts;
	u32 src[4], dst[4], ports, translated[3], ib1, ib2;
	u8 smac[6], dmac[6];
	u16 etype, vlan1, vlan2;
	u8 state, code, v6, have_ports, nat, known;
};
enum ppe_op { PPE_START, PPE_STOP, PPE_RESET, PPE_MTU, PPE_REMOVE };
enum ppe_tc { PPE_REPLACE, PPE_DESTROY, PPE_STATS };
enum ppe_fields {
	PPE_META = 1, PPE_CONTROL = 2, PPE_BASIC = 4,
	PPE_ADDRESS = 8, PPE_PORTS = 16, PPE_VLAN = 32
};
enum ppe_action_op {
	PPE_OTHER, PPE_ETH, PPE_IP4, PPE_L4, PPE_TO, PPE_CSUM,
	PPE_PUSH, PPE_POP, PPE_PPPOE
};

int owrt_ppe_probe(void *p);
int owrt_ppe_lifecycle(void *p, u32 op, int mtu);
int owrt_ppe_command(void *eth, void *cls, u32 cmd, u64 cookie, int index);
void owrt_ppe_rx(void *p, void *skb, u16 slot, u16 tick, u16 interval);
int owrt_ppe_dump(void *p, void *file, u32 bound);

int ppe_os_alloc(void *p, size_t state_size, size_t foe, size_t mib);
void *ppe_os_lock(void *p);
void ppe_os_unlock(void *p);
void *ppe_os_load(void *p, u32 children, u32 id);
void *ppe_os_new(void *p, u32 children, u32 id, size_t size, u32 *assigned);
void *ppe_os_take(void *p, u32 children, u32 id);
void ppe_os_free(void *mem);
u32 ppe_os_hash(void *p, const u8 *bytes, size_t len);
struct ppe_soc ppe_os_soc(void *p);
u32 ppe_os_read(void *p, u32 reg);
void ppe_os_write(void *p, u32 reg, u32 value);
int ppe_os_poll(void *p, u32 serial);
void ppe_os_sleep(void);
u32 ppe_os_now(void *p);
u32 ppe_os_dma(void *p, u32 mib);
void ppe_os_fence(void);
void ppe_os_clear(void *p);
void ppe_os_header(void *p, u16 slot, u32 value);
u32 ppe_os_ib1(void *p, u16 slot);
u32 ppe_os_body(void *p, u16 slot, struct ppe_image *out, u32 words);
void ppe_os_publish(void *p, u16 slot, const struct ppe_image *img);
int ppe_os_mac(void *skb, struct ppe_frame *out);
void *ppe_os_device(void *eth, u8 index);
int ppe_os_match(void *eth, void *cls, struct ppe_match *out);
int ppe_os_action(void *cls, u32 index, struct ppe_action *out);
int ppe_os_path(void *eth, void *cls, u32 index, const u8 *dst, struct ppe_output *out);
void ppe_os_report(void *cls, const struct ppe_stats *stats);
int ppe_os_acquire(u8 index);
void ppe_os_release(int lease);
int ppe_os_line(void *file, u16 slot, const struct ppe_line *line);
#endif
