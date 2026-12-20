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
struct ppe_check { u32 before, after, equal; };
struct ppe_sample { u32 ib1, now, mib[4]; };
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
int owrt_ppe_command(void *eth, void *cls, u32 cmd, u64 cookie, int index,
		     void *dev0, struct ppe_stats *stats);
u16 owrt_ppe_next(void *p, u16 start, u32 bound, struct ppe_line *line);

int ppe_os_alloc(void *p, size_t state_size, size_t foe, size_t mib);
void *ppe_os_lock(void *p);
void ppe_os_unlock(void *p);
void *ppe_os_load(void *p, u32 children, u32 id);
u32 ppe_os_insert(void *p, u32 slot, const void *value, size_t size);
u32 ppe_os_prepare(void *p, const void *value, size_t size, void **out_ptr);
void *ppe_os_take(void *p, u32 children, u32 id);
void ppe_os_erase_free(void *p, u32 children, u32 id);
void ppe_os_free(void *mem);
void ppe_os_salt(void *p, u64 *out);
struct ppe_soc ppe_os_soc(void *p);
u32 ppe_os_read(void *p, u32 reg);
void ppe_os_write(void *p, u32 reg, u32 value);
int ppe_os_poll(void *p, u32 serial_us);
int ppe_os_mib(void *p, u16 slot, u32 serial_us, u32 read_words, u32 *out);
void ppe_os_flush(void *p);
void ppe_os_sleep(void);
u32 ppe_os_now(void *p);
u32 ppe_os_dma(void *p, u32 mib);
void ppe_os_fence(void);
void ppe_os_clear(void *p);
void ppe_os_header(void *p, u16 slot, u32 value);
u32 ppe_os_ib1(void *p, u16 slot);
u16 ppe_os_find(void *p, u16 start, u16 end, u32 mask);
struct ppe_check ppe_os_compare(void *p, u16 slot, const u32 *key, u32 words);
u32 ppe_os_body(void *p, u16 slot, u32 *out, u32 words);
u32 ppe_os_unbound(void *p, u16 slot, u32 shift, u32 *out, u32 *now_out);
int ppe_os_commit(void *p, u16 slot, const u32 *key, u32 words,
		  const struct ppe_image *img);
int ppe_os_sample(void *p, u16 slot, const u32 *key, u32 flags,
		  struct ppe_sample *out);
int ppe_os_invalidate(void *p, u16 slot, const u32 *key, u32 words, u32 flush);
void ppe_os_publish(void *p, u16 slot, const struct ppe_image *img, u32 flush);
int ppe_os_mac(void *skb, struct ppe_frame *out);
void *ppe_os_device(void *eth, u8 index, u32 populated);
int ppe_os_rule(void *eth, void *cls, struct ppe_match *out,
		struct ppe_action *actions, u32 max);
int ppe_os_action(void *cls, u32 index, struct ppe_action *out);
int ppe_os_path(void *eth, void *cls, u32 index, const u8 *dst, struct ppe_output *out);
int ppe_os_acquire(u8 index);
void ppe_os_release(int lease);
#endif
