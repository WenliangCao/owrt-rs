# SPDX-License-Identifier: GPL-2.0-only
ifneq ($(CONFIG_ARM64),y)
$(error Rust FE requires ARM64)
endif
ifneq ($(filter y,$(CONFIG_CPU_BIG_ENDIAN) $(CONFIG_CFI_CLANG) $(CONFIG_SHADOW_CALL_STACK) $(CONFIG_ARM64_BTI_KERNEL) $(CONFIG_ARM64_PTR_AUTH_KERNEL)),)
$(error Rust FE requires the qualified little-endian Filogic ABI)
endif

ccflags-y += -DOWRT_RUST_FE
ifneq ($(wildcard $(src)/wed_rs/wed.mk),)
ccflags-y += -DFE_WED_HANDSHAKE=1
else
ccflags-y += -DOWRT_FE_WED_LEASE
mtk_eth-y := $(patsubst mtk_wed.o,mtk_wed_fe.o,$(mtk_eth-y))
mtk_eth-y := $(patsubst mtk_wed_debugfs.o,mtk_wed_debugfs_fe.o,$(mtk_eth-y))
mtk_eth-y := $(patsubst mtk_ppe_offload.o,mtk_ppe_offload_fe.o,$(mtk_eth-y))
mtk_eth-y := $(patsubst ppe_rs/tc.o,ppe_rs/tc_fe.o,$(mtk_eth-y))
endif
# Only the two hash-locked table allocation translation units see this
# override, and exactly one is linked. FE, WED and other Linux allocations
# are untouched. The object test checks the import in the selected provider.
fe_table_flags := -DFE_PPE_TABLE_OWNER -include $(src)/fe_rs/table.h
CFLAGS_mtk_ppe.o += $(fe_table_flags)
CFLAGS_ppe_rs/bridge.o += $(fe_table_flags)
mtk_eth-y := $(patsubst mtk_ppe_debugfs.o,mtk_ppe_debugfs_fe.o,$(mtk_eth-y))
mtk_eth-y := $(filter-out mtk_eth_soc.o,$(mtk_eth-y))
mtk_eth-y += fe_rs/core.o fe_rs/ops.o fe_rs/probe.o fe_rs/control.o fe_rs/irq.o fe_rs/hw.o \
	fe_rs/link.o fe_rs/stats.o fe_rs/tx.o fe_rs/rx.o fe_rs/dma.o fe_rs/table.o

fe_src := $(src)/fe_rs
fe_deps := $(wildcard $(fe_src)/src/*.rs) $(fe_src)/sections.lds $(fe_src)/imports.awk $(fe_src)/fe.mk
quiet_cmd_fe = FE-RS   $@
# if_changed runs with set -e. Do not replace an old object or its .cmd on
# a rustc, relocatable link or freestanding import audit failure.
      cmd_fe = cargo -V | grep -Fq huacnlee/cargo; \
	rustc -V | grep -Fq 'rustc 1.100.1 '; \
	rustc --edition=2024 --crate-name=mtk_fe_rs --crate-type=lib \
	--target=aarch64-unknown-none-softfloat $(if $(FE_SYSROOT),--sysroot=$(FE_SYSROOT)) \
	--emit=obj -Dwarnings -Cpanic=abort -Copt-level=2 -Cforce-frame-pointers=yes \
	-Cforce-unwind-tables=no -Cno-redzone=yes -Crelocation-model=static \
	$< -o $@.tmp; \
	$(LD) -r -T $(fe_src)/sections.lds $@.tmp -o $@.next; \
	$(NM) -u $@.next > $@.imports; \
	awk -f $(fe_src)/imports.awk $@.imports; \
	mv -f $@.next $@

targets += fe_rs/core.o
clean-files += fe_rs/core.o.tmp fe_rs/core.o.next fe_rs/core.o.imports
$(obj)/fe_rs/core.o: $(fe_src)/src/lib.rs $(fe_deps) FORCE
	$(call if_changed,fe)
