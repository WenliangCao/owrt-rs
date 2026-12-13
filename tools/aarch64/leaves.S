/* Private laboratory symbols, LP64 little-endian ordinary memory, not MMIO.
 * No x18, preserved registers, SP adjustment, indirect calls or optional
 * crypto/CRC instructions. No runtime diversion; called by the test gate.
 */
#if !defined(__aarch64__) || !defined(__AARCH64EL__) || !defined(__LP64__)
#error The experiment is for little-endian LP64 AArch64 only
#endif
.arch armv8-a
.text
.macro begin name
    .p2align 2
    .global asm_\name
    .hidden asm_\name
    .type asm_\name, %function
asm_\name:
    .cfi_startproc
.endm
.macro end name
    .cfi_endproc
    .size asm_\name, .-asm_\name
.endm

/* Compare valid n-byte objects; return the exact unsigned byte difference.
 * More bytes may be fetched inside n than in musl. Not for secret data.
 */
begin memcmp
1:  cmp     x2, #8
    b.lo    2f
    ldr     x3, [x0], #8
    ldr     x4, [x1], #8
    eor     x5, x3, x4
    sub     x2, x2, #8
    cbz     x5, 1b
    rbit    x5, x5
    clz     x5, x5
    and     x5, x5, #56
    lsr     x3, x3, x5
    lsr     x4, x4, x5
    and     w3, w3, #255
    sub     w0, w3, w4, uxtb
    ret
2:  cbz     x2, 4f
3:  ldrb    w3, [x0], #1
    ldrb    w4, [x1], #1
    subs    w5, w3, w4
    b.ne    5f
    subs    x2, x2, #1
    b.ne    3b
4:  mov     w5, wzr
5:  mov     w0, w5
    ret
end memcmp

/* Equality bytes are 0xff or 0; each halfword shifts to two nibbles.
 * The highest nonzero nibble is the last matching byte in memory.
 */
begin memrchr
    add     x3, x0, x2
    dup     v0.16b, w1
1:  cmp     x2, #16
    b.lo    2f
    ldr     q1, [x3, #-16]!
    cmeq    v1.16b, v1.16b, v0.16b
    shrn    v1.8b, v1.8h, #4
    fmov    x4, d1
    sub     x2, x2, #16
    cbz     x4, 1b
    clz     x4, x4
    add     x3, x3, #15
    sub     x0, x3, x4, lsr #2
    ret
2:  and     w1, w1, #255
3:  cbz     x2, 4f
    ldrb    w4, [x3, #-1]!
    sub     x2, x2, #1
    cmp     w4, w1
    b.ne    3b
    mov     x0, x3
    ret
4:  mov     x0, xzr
    ret
end memrchr

/* odhcp6c: lower case and NUL, including zero input. Overlap must observe
 * even the first half-byte store before re-reading the same input byte. */
begin script_hexlify
    adrp    x4, .Lhex
    add     x4, x4, :lo12:.Lhex
    cmp     x2, #16
    b.lo    2f
    sub     x3, x0, x1
    cmp     x3, x2
    b.lo    2f
    neg     x3, x3
    cmp     x3, x2, lsl #1
    b.lo    2f
    ldr     q0, [x4]
    movi    v1.16b, #15
1:  ldr     q2, [x1], #16
    ushr    v3.16b, v2.16b, #4
    and     v4.16b, v2.16b, v1.16b
    tbl     v3.16b, {v0.16b}, v3.16b
    tbl     v4.16b, {v0.16b}, v4.16b
    st2     {v3.16b, v4.16b}, [x0], #32
    sub     x2, x2, #16
    cmp     x2, #16
    b.hs    1b
2:  cbz     x2, 4f
3:  ldrb    w3, [x1]
    lsr     w3, w3, #4
    ldrb    w3, [x4, x3]
    strb    w3, [x0], #1
    ldrb    w3, [x1], #1
    and     w3, w3, #15
    ldrb    w3, [x4, x3]
    strb    w3, [x0], #1
    subs    x2, x2, #1
    b.ne    3b
4:  strb    wzr, [x0]
    ret
end script_hexlify

/* libnl-tiny checks. Preserve the reference's int -> size_t conversion.
 * Search domain: complete padded arrays. Not an input validator. */
.macro ok name load header
begin \name
    sxtw    x1, w1
    cmp     x1, #\header
    b.lo    1f
    \load   w0, [x0]
    cmp     w0, #\header
    ccmp    x1, x0, #0, hs
    cset    w0, hs
    ret
1:  mov     w0, wzr
    ret
end \name
.endm
ok nla_ok, ldrh, 4
ok nlmsg_ok, ldr, 16

begin nla_find
1:  sxtw    x1, w1
    cmp     x1, #4
    b.lo    2f
    ldrh    w3, [x0]
    cmp     w3, #4
    ccmp    x1, x3, #0, hs
    b.lo    2f
    ldrh    w4, [x0, #2]
    and     w4, w4, #0x3fff
    cmp     w4, w2
    b.eq    3f
    add     w3, w3, #3
    and     w3, w3, #-4
    add     x0, x0, x3
    sub     w1, w1, w3
    b       1b
2:  mov     x0, xzr
3:  ret
end nla_find

/* ucode: immediate tags first, then null, then the low four header bits. */
begin ucv_type
    ands    w1, w0, #3
    b.ne    1f
    cbz     x0, 2f
    ldr     w1, [x0]
    and     w1, w1, #15
1:  mov     w0, w1
2:  ret
end ucv_type

/* Adler-32. One vector contributes sum(bytes) to a, and 16*a_before
 * plus dot(bytes,[16..1]) to b. Reduce each 64 KiB in 64-bit registers.
 * Keep zlib's distinct one-byte adjustment even for noncanonical seeds.
 */
begin adler32_z
    mov     w6, #65521
    and     w3, w0, #65535
    lsr     w4, w0, #16
    cmp     x2, #1
    b.eq    6f
    cbz     x1, 7f
    adrp    x5, .Lweights
    ldr     q0, [x5, :lo12:.Lweights]
1:  mov     x5, #65536
    cmp     x2, x5
    csel    x5, x2, x5, lo
    sub     x2, x2, x5
2:  cmp     x5, #16
    b.lo    3f
    ldr     q1, [x1], #16
    umull   v2.8h, v0.8b, v1.8b
    umlal2  v2.8h, v0.16b, v1.16b
    uaddlv  h3, v1.16b
    uaddlv  s2, v2.8h
    add     x4, x4, x3, lsl #4
    umov    w7, v3.h[0]
    fmov    w8, s2
    add     x3, x3, x7
    add     x4, x4, x8
    sub     x5, x5, #16
    b       2b
3:  cbz     x5, 4f
    ldrb    w7, [x1], #1
    add     x3, x3, x7
    add     x4, x4, x3
    sub     x5, x5, #1
    b       3b
4:  udiv    x7, x3, x6
    udiv    x8, x4, x6
    msub    x3, x7, x6, x3
    msub    x4, x8, x6, x4
    cbnz    x2, 1b
5:  orr     x0, x3, x4, lsl #16
    ret
6:  ldrb    w7, [x1]
    add     w3, w3, w7
    subs    w7, w3, w6
    csel    w3, w7, w3, hs
    add     w4, w4, w3
    subs    w7, w4, w6
    csel    w4, w7, w4, hs
    b       5b
7:  mov     w0, #1
    ret
end adler32_z

/* hostapd capability conversion. CLZ(0) = 32 on AArch64. */
begin cw2ecw
    clz     w1, w0
    mov     w0, #32
    sub     w0, w0, w1
    ret
end cw2ecw

/* Just the final 32-byte predicate from ap_list_beacon_olbc.
 * Not the interface state, policy, channel, or ERP checks. */
begin olbc_rates
    ldp     q0, q1, [x0]
    movi    v2.16b, #127
    movi    v3.16b, #12
    movi    v4.16b, #18
    and     v0.16b, v0.16b, v2.16b
    and     v1.16b, v1.16b, v2.16b
    cmeq    v5.16b, v0.16b, v3.16b
    cmeq    v6.16b, v1.16b, v3.16b
    cmeq    v3.16b, v0.16b, v4.16b
    cmeq    v4.16b, v1.16b, v4.16b
    umax    v0.16b, v0.16b, v1.16b
    orr     v5.16b, v5.16b, v6.16b
    orr     v3.16b, v3.16b, v4.16b
    orr     v5.16b, v5.16b, v3.16b
    orr     v0.16b, v0.16b, v5.16b
    umaxv   b0, v0.16b
    umov    w0, v0.b[0]
    cmp     w0, #22
    cset    w0, ls
    ret
end olbc_rates

/* Short string alternative: one byte at a time, never past the first NUL.
 * Negative control for the assumption that fewer instructions on a tiny
 * input imply fewer instructions on a long one. */
begin strlen
    mov     x1, x0
1:  ldrb    w2, [x1], #1
    cbnz    w2, 1b
    sub     x0, x1, x0
    sub     x0, x0, #1
    ret
end strlen

begin strcmp
1:  ldrb    w2, [x0], #1
    ldrb    w3, [x1], #1
    cmp     w2, w3
    ccmp    w2, #0, #4, eq
    b.ne    1b
    sub     w0, w2, w3
    ret
end strcmp

begin strncmp
    cbz     x2, 3f
1:  ldrb    w3, [x0], #1
    ldrb    w4, [x1], #1
    subs    w5, w3, w4
    b.ne    2f
    cbz     w3, 2f
    subs    x2, x2, #1
    b.ne    1b
2:  mov     w0, w5
    ret
3:  mov     w0, wzr
    ret
end strncmp

.section .rodata
.balign 16
.Lhex:     .ascii "0123456789abcdef"
.Lweights: .byte 16,15,14,13,12,11,10,9,8,7,6,5,4,3,2,1
.section .note.GNU-stack,"",%progbits
