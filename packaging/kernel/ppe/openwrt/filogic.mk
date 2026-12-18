# SPDX-License-Identifier: GPL-2.0-only
# Included only in the explicitly generated Rust source tree, before BuildTarget.
ifeq ($(TARGET_BUILD),1)
ifneq ($(DUMP),1)
ppe_dir := $(TOPDIR)/target/linux/mediatek/owrt-ppe
KERNEL_FILE_DEPENDS += $(ppe_dir)
KERNEL_MAKE_FLAGS += OWRT_PPE=rust

define Kernel/Prepare
	test "$(SUBTARGET)" = filogic
	test -z "$(call qstrip,$(CONFIG_EXTERNAL_KERNEL_TREE))$(call qstrip,$(CONFIG_KERNEL_GIT_CLONE_URI))$(QUILT)"
	grep -qx 'CONFIG_TARGET_mediatek_filogic_DEVICE_xiaomi_mi-router-ax3000t=y' $(TOPDIR)/.config
	(cd $(ppe_dir) && sha256sum --strict --quiet -c MANIFEST)
	$(call Kernel/Prepare/Default)
	$(ppe_dir)/stage.sh $(LINUX_DIR)
endef

# Equal Kconfig does not imply interchangeable kernels. OpenWrt derives the
# kernel APK version and every kmod dependency from .vermagic. Recompute from
# the *fresh* config hash on every configure, not the previous tagged value.
define Kernel/Configure
	$(call Kernel/Configure/Default)
	cat $(LINUX_DIR)/.vermagic $(ppe_dir)/MANIFEST | $(MKHASH) md5 > $(LINUX_DIR)/.vermagic.ppe
	mv $(LINUX_DIR)/.vermagic.ppe $(LINUX_DIR)/.vermagic
endef

define Kernel/CompileImage
	$(call Kernel/CompileImage/Default)
	grep -Eq ' [Tt] owrt_ppe_command$$$$' $(LINUX_DIR)/System.map
	$(call Kernel/CompileImage/Initramfs)
endef
endif
endif
