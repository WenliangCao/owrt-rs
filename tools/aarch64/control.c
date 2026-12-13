/* Algorithm controls: same register algebra doesn't require writing assembly. */
#include <arm_neon.h>
#include <linux/netlink.h>
#include <stddef.h>
#include <stdint.h>

typedef unsigned char u8;

int alt_memcmp(const u8 *a, const u8 *b, size_t n) {
    for (; n >= 8; n -= 8, a += 8, b += 8) {
        uint64_t x, y;
        __builtin_memcpy(&x, a, 8);
        __builtin_memcpy(&y, b, 8);
        if (x != y) {
            unsigned k = __builtin_ctzll(x ^ y) & 56;
            return (u8)(x >> k) - (u8)(y >> k);
        }
    }
    for (size_t i = 0; i < n; ++i)
        if (a[i] != b[i]) return a[i] - b[i];
    return 0;
}

const u8 *alt_memrchr(const u8 *p, int c, size_t n) {
    while (n >= 16) {
        n -= 16;
        uint8x16_t m = vceqq_u8(vld1q_u8(p + n), vdupq_n_u8((u8)c));
        uint8x8_t h = vshrn_n_u16(vreinterpretq_u16_u8(m), 4);
        uint64_t v = vget_lane_u64(vreinterpret_u64_u8(h), 0);
        if (v) return p + n + 15 - __builtin_clzll(v) / 4;
    }
    while (n) if (p[--n] == (u8)c) return p + n;
    return NULL;
}

void alt_script_hexlify(u8 *out, const u8 *p, size_t n) {
    static const u8 hex[] = "0123456789abcdef";
    if ((uintptr_t)out - (uintptr_t)p >= n && (uintptr_t)p - (uintptr_t)out >= 2*n) {
        uint8x16_t lut = vld1q_u8(hex);
        for (; n >= 16; p += 16, out += 32, n -= 16) {
            uint8x16_t v = vld1q_u8(p);
            uint8x16x2_t t = {{
                vqtbl1q_u8(lut, vshrq_n_u8(v, 4)),
                vqtbl1q_u8(lut, vandq_u8(v, vdupq_n_u8(15)))
            }};
            vst2q_u8(out, t);
        }
    }
    while (n--) {
        *out++ = hex[*p >> 4];
        *out++ = hex[*p++ & 15];
    }
    *out = 0;
}

struct nlattr *alt_nla_find(struct nlattr *a, int len, int type) {
    while ((size_t)len >= sizeof(*a) && a->nla_len >= sizeof(*a)
           && a->nla_len <= (size_t)len) {
        if ((a->nla_type & NLA_TYPE_MASK) == type) return a;
        unsigned step = NLA_ALIGN(a->nla_len);
        a = (struct nlattr *)((u8 *)a + step);
        len -= step;
    }
    return NULL;
}

unsigned long alt_adler32_z(unsigned long seed, const u8 *p, size_t n) {
    const uint8x16_t weights = {16,15,14,13,12,11,10,9,8,7,6,5,4,3,2,1};
    unsigned long a = seed & 65535, b = (seed >> 16) & 65535;
    if (n == 1) {
        a += *p;
        if (a >= 65521) a -= 65521;
        b += a;
        if (b >= 65521) b -= 65521;
    } else {
        if (!p) return 1;
        do {
            size_t k = n < 65536 ? n : 65536;
            n -= k;
            for (; k >= 16; k -= 16, p += 16) {
                uint8x16_t v = vld1q_u8(p);
                uint16x8_t t = vmull_u8(vget_low_u8(v), vget_low_u8(weights));
                b += 16*a + vaddlvq_u16(vmlal_high_u8(t, v, weights));
                a += vaddlvq_u8(v);
            }
            while (k--) {
                a += *p++;
                b += a;
            }
            a %= 65521;
            b %= 65521;
        } while (n);
    }
    return a | (b << 16);
}

int alt_cw2ecw(unsigned cw) {
    return cw ? 32 - __builtin_clz(cw) : 0;
}

static uint8x16_t flag(uint8x16_t a) {
    a = vandq_u8(a, vdupq_n_u8(127));
    return vorrq_u8(a, vorrq_u8(vceqq_u8(a, vdupq_n_u8(12)), vceqq_u8(a, vdupq_n_u8(18))));
}

int alt_olbc_rates(const u8 *p) {
    return vmaxvq_u8(vmaxq_u8(flag(vld1q_u8(p)), flag(vld1q_u8(p+16)))) <= 22;
}
