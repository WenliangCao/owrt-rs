/* SPDX-License-Identifier: GPL-2.0-only */
/* Collect Rust per-function sections before the kernel's final link. */
SECTIONS {
	.text : { *(.text .text.*) }
	.rodata : { *(.rodata .rodata.*) }
	.data : { *(.data .data.*) }
	.bss : { *(.bss .bss.*) }
}
