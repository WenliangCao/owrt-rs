# SPDX-License-Identifier: GPL-2.0-only
# Included only after the explicit selection, not by normal release builds.
ifneq ($(CONFIG_ARM64),y)
$(error Rust PPE requires ARM64)
endif
ifeq ($(CONFIG_CPU_BIG_ENDIAN),y)
$(error Rust PPE requires a little-endian target)
endif
ifneq ($(filter y,$(CONFIG_CFI_CLANG) $(CONFIG_SHADOW_CALL_STACK) $(CONFIG_ARM64_BTI_KERNEL) $(CONFIG_ARM64_PTR_AUTH_KERNEL)),)
$(error Rust PPE has not qualified this control-flow protection profile)
endif
ccflags-y += -DOWRT_RUST_PPE
ccflags-y += -DPPE_WED_GENERATION_ID=$(if $(wildcard $(src)/wed_rs/wed.mk),1,0)
mtk_eth-y := $(filter-out mtk_ppe.o mtk_ppe_offload.o mtk_ppe_debugfs.o,$(mtk_eth-y))
mtk_eth-y += ppe_rs/core.o ppe_rs/bridge.o ppe_rs/tc.o ppe_rs/debug.o

ppe_src := $(src)/ppe_rs
ppe_deps := $(wildcard $(ppe_src)/src/*.rs) $(ppe_src)/sections.lds $(ppe_src)/ppe.mk
quiet_cmd_ppe = PPE-RS  $@
# Kbuild wraps if_changed in set -e. Never replace an old object on a
# failed version check, compilation, relocatable link or symbol audit.
      cmd_ppe = cargo -V | grep -Fq huacnlee/cargo; \
	rustc -V | grep -Fq 'rustc 1.100.1 '; \
	rustc --edition=2024 --crate-name=mtk_ppe_rs --crate-type=lib \
	--target=aarch64-unknown-none-softfloat $(if $(PPE_SYSROOT),--sysroot=$(PPE_SYSROOT)) \
	--emit=obj -Dwarnings -Cpanic=abort -Copt-level=2 -Cforce-frame-pointers=yes \
	-Cforce-unwind-tables=no -Cno-redzone=yes -Crelocation-model=static \
	$< -o $@.tmp; \
	$(LD) -r -T $(ppe_src)/sections.lds $@.tmp -o $@.next; \
	$(NM) -u $@.next > $@.imports; \
	awk '$$NF !~ /^(ppe_os_[a-z0-9_]+|memcpy|memcmp|memset|memmove)$$/ { print; exit 1 }' $@.imports; \
	mv -f $@.next $@

targets += ppe_rs/core.o
clean-files += ppe_rs/core.o.tmp ppe_rs/core.o.next ppe_rs/core.o.imports
$(obj)/ppe_rs/core.o: $(ppe_src)/src/lib.rs $(ppe_deps) FORCE
	$(call if_changed,ppe)
