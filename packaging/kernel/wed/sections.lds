/* SPDX-License-Identifier: GPL-2.0-only */
/* The stable bare-metal target splits functions and statics by default.
 * Fold them as Kbuild does with -Zfunction-sections=n, before vmlinux. */
SECTIONS {
	.text : { *(.text .text.*) }
	.rodata : { *(.rodata .rodata.*) }
	.data : { *(.data .data.*) }
	.bss : { *(.bss .bss.*) }
}
