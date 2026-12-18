# SPDX-License-Identifier: GPL-2.0-only
# This include is present only in the explicitly prepared Rust source arm.
ifeq ($(TARGET_BUILD),1)
ifneq ($(DUMP),1)
fe_dir := $(TOPDIR)/target/linux/mediatek/owrt-fe
KERNEL_FILE_DEPENDS += $(fe_dir)
KERNEL_MAKE_FLAGS += OWRT_FE=rust FE_SYSROOT="$(FE_SYSROOT)"

define Kernel/Prepare
	test "$(SUBTARGET)" = filogic
	test -z "$(call qstrip,$(CONFIG_EXTERNAL_KERNEL_TREE))$(call qstrip,$(CONFIG_KERNEL_GIT_CLONE_URI))$(QUILT)"
	grep -qx 'CONFIG_TARGET_mediatek_filogic_DEVICE_xiaomi_mi-router-ax3000t=y' $(TOPDIR)/.config
	(cd $(fe_dir) && sha256sum --strict --quiet -c MANIFEST)
	$(call Kernel/Prepare/Default)
	$(fe_dir)/stage.sh $(LINUX_DIR)
endef

# Equal Kconfig does not imply interchangeable kernels. OpenWrt sets
# .vermagic from fresh config during every Kernel/Configure/Default.
# Discriminate Rust candidates and all dependent APKs without changing C.
define Kernel/Configure
	$(call Kernel/Configure/Default)
	cat $(LINUX_DIR)/.vermagic $(fe_dir)/MANIFEST | $(MKHASH) md5 > $(LINUX_DIR)/.vermagic.fe
	mv $(LINUX_DIR)/.vermagic.fe $(LINUX_DIR)/.vermagic
endef

define Kernel/CompileImage
	$(call Kernel/CompileImage/Default)
	grep -Eq '^[0-9a-f]+ T mtk_napi_tx$$$$' $(LINUX_DIR)/System.map
	grep -Eq '^[0-9a-f]+ T mtk_probe$$$$' $(LINUX_DIR)/System.map
	$(call Kernel/CompileImage/Initramfs)
endef
endif
endif
