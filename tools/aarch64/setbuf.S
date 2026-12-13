/* Same constructor side effect, same libc/CRT responsibilities. */
.arch armv8-a
.text
.type start, %function
start:
    .cfi_startproc
    adrp x0, :got:stdout
    ldr  x0, [x0, :got_lo12:stdout]
    ldr  x0, [x0]
    mov  x1, xzr
    adrp x16, :got:setbuf
    ldr  x16, [x16, :got_lo12:setbuf]
    br   x16
    .cfi_endproc
.size start, .-start
.section .init_array, "aw",%init_array
.balign 8
.xword start
.section .note.GNU-stack,"",%progbits
