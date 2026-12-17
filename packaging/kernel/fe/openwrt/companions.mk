# SPDX-License-Identifier: GPL-2.0-only
# Included last, only in opt-in FE builds with #84 and/or #127.
ifeq ($(TARGET_BUILD),1)
ifneq ($(DUMP),1)
pe_dir := $(TOPDIR)/target/linux/mediatek/owrt-stack
pe_fe := $(wildcard $(TOPDIR)/target/linux/mediatek/owrt-fe/MANIFEST)
pe_wed := $(wildcard $(pe_dir)/wed/install.py)
pe_ppe := $(wildcard $(pe_dir)/ppe/stage.sh)
KERNEL_FILE_DEPENDS += $(pe_dir)
ifneq ($(pe_ppe),)
KERNEL_MAKE_FLAGS += OWRT_PPE=rust PPE_SYSROOT="$(FE_SYSROOT)"
endif

# The order is part of the ABI. WED owns the public layout, PPE the flow
# provider. Only the Rust FE arm adds its stage and owns the DMA tables.
define Kernel/Prepare
	test "$(SUBTARGET)" = filogic
	test -z "$(call qstrip,$(CONFIG_EXTERNAL_KERNEL_TREE))$(call qstrip,$(CONFIG_KERNEL_GIT_CLONE_URI))$(QUILT)"
	grep -qx 'CONFIG_TARGET_mediatek_filogic_DEVICE_xiaomi_mi-router-ax3000t=y' $(TOPDIR)/.config
	(cd $(pe_dir) && sha256sum --strict --quiet -c MANIFEST && sha256sum --strict --quiet -c PROVIDERS)
	$(if $(pe_fe),(cd $(fe_dir) && sha256sum --strict --quiet -c MANIFEST))
	$(call Kernel/Prepare/Default)
	$(if $(pe_wed),python3 -B $(pe_wed) --linux $(LINUX_DIR))
	$(if $(pe_ppe),$(pe_ppe) $(LINUX_DIR))
	$(if $(pe_fe),$(fe_dir)/stage.sh $(LINUX_DIR))
	$(if $(and $(pe_wed),$(FE_SYSROOT)),echo 'wed_rustc += --sysroot=$(FE_SYSROOT)' >> $(LINUX_DIR)/drivers/net/ethernet/mediatek/Makefile)
endef

# Neither arm may satisfy the public, FE-only or other joint arm's kmods.
define Kernel/Configure
	$(call Kernel/Configure/Default)
	cat $(LINUX_DIR)/.vermagic $(pe_dir)/MANIFEST $(pe_fe) | $(MKHASH) md5 > $(LINUX_DIR)/.vermagic.stack
	mv $(LINUX_DIR)/.vermagic.stack $(LINUX_DIR)/.vermagic
endef
endif
endif
