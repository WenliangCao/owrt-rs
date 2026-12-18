# SPDX-License-Identifier: GPL-2.0-only
# GCC-built 6.12 kernel, with one freestanding ARM64 Rust object. No libstd,
# unwinding, SIMD context, userspace atomics, bindgen or Rust module loader.
mtk_eth-y += wed_rs/core.o wed_rs/access.o wed_rs/bridge.o wed_rs/hw/bridge.o \
	wed_rs/dma/bridge.o wed_rs/wo/bridge.o
mtk_eth-$(CONFIG_DEBUG_FS) += wed_rs/debug/bridge.o

wed_sources := $(wildcard $(src)/wed_rs/*.rs $(src)/wed_rs/*/*.rs)
wed_rustc := rustc --edition=2024 --crate-name=mtk_wed_rs --crate-type=lib \
	--target=aarch64-unknown-none-softfloat --emit=obj -Dwarnings \
	-Cpanic=abort -Copt-level=2 -Cforce-frame-pointers=yes \
	-Cforce-unwind-tables=no -Cno-redzone=yes -Crelocation-model=static \
	$(if $(CONFIG_DEBUG_FS),--cfg wed_debugfs)
quiet_cmd_wed = WED-RS  $@
# if_changed appends a command-cache write under set -e. Keep each step a
# separate command so an intermediate failure cannot publish a stale object.
      cmd_wed = cargo -V | grep -Fq huacnlee/cargo; $(wed_rustc) $< -o $@.tmp; \
	$(LD) -r -T $(src)/wed_rs/sections.lds $@.tmp -o $@.new; \
	rm -f $@.tmp; mv -f $@.new $@

targets += wed_rs/core.o
$(obj)/wed_rs/core.o: $(src)/wed_rs/lib.rs $(wed_sources) $(src)/wed_rs/sections.lds FORCE
	$(call if_changed,wed)
