/* Common AAPCS64 gateway to zero-to-three integer/pointer argument calls.
 * Count guest PCs strictly after gate_call and strictly before gate_exit.
 */
.arch armv8-a
.text
.global gate, gate_call, gate_exit, cal1, cal6
.type gate, %function
gate:
    .cfi_startproc
    stp x29, x30, [sp, #-16]!
    .cfi_def_cfa_offset 16
    .cfi_offset x29, -16
    .cfi_offset x30, -8
    mov x29, sp
    mov x16, x0
    mov x0, x1
    mov x1, x2
    mov x2, x3
gate_call:
    blr x16
gate_exit:
    ldp x29, x30, [sp], #16
    .cfi_restore x29
    .cfi_restore x30
    .cfi_def_cfa_offset 0
    ret
    .cfi_endproc
.size gate, .-gate
.type cal1, %function
cal1:
    ret
.size cal1, .-cal1
.type cal6, %function
cal6:
    mov w0, #2
1:  subs w0, w0, #1
    b.ne 1b
    ret
.size cal6, .-cal6
.section .note.GNU-stack,"",%progbits

/* Take all addresses in assembly. No incompatible C declarations or calls.
 * Order matches diff.c: REF / ALT / ASM; the image column uses dlsym. */
.section .data.rel.ro,"aw",%progbits
.balign 8
.global provider
.type provider, %object
provider:
    .xword ref_memcmp, alt_memcmp, asm_memcmp
    .xword ref_memrchr, alt_memrchr, asm_memrchr
    .xword ref_script_hexlify, alt_script_hexlify, asm_script_hexlify
    .xword ref_nla_ok, 0, asm_nla_ok
    .xword ref_nlmsg_ok, 0, asm_nlmsg_ok
    .xword ref_nla_find, alt_nla_find, asm_nla_find
    .xword ref_ucv_type, 0, asm_ucv_type
    .xword ref_adler32_z, alt_adler32_z, asm_adler32_z
    .xword ref_cw2ecw, alt_cw2ecw, asm_cw2ecw
    .xword ref_olbc_rates, alt_olbc_rates, asm_olbc_rates
    .xword ref_strlen, 0, asm_strlen
    .xword ref_strcmp, 0, asm_strcmp
    .xword ref_strncmp, 0, asm_strncmp
.size provider, .-provider
