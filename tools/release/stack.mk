# SPDX-License-Identifier: GPL-2.0-only
# Release kernel stack (decision 0111): Rust WED (tree patches from
# packaging/kernel/wed/openwrt.sh) + Rust PPE + Rust FE, staged WED -> PPE -> FE.
# wed-tree.sh includes this after owrt-ppe/build.inc and owrt-fe/build.inc, so
# these definitions replace theirs. Same recipe as the fe-test2 device trial.
ifeq ($(TARGET_BUILD),1)
ifneq ($(DUMP),1)
define Kernel/Prepare
	test "$(SUBTARGET)" = filogic
	test -z "$(call qstrip,$(CONFIG_EXTERNAL_KERNEL_TREE))$(call qstrip,$(CONFIG_KERNEL_GIT_CLONE_URI))$(QUILT)"
	grep -qx 'CONFIG_TARGET_mediatek_filogic_DEVICE_xiaomi_mi-router-ax3000t=y' $(TOPDIR)/.config
	(cd $(ppe_dir) && sha256sum --strict --quiet -c MANIFEST)
	(cd $(fe_dir) && sha256sum --strict --quiet -c MANIFEST)
	$(call Kernel/Prepare/Default)
	$(ppe_dir)/stage.sh $(LINUX_DIR)
	$(fe_dir)/stage.sh $(LINUX_DIR)
endef
define Kernel/Configure
	$(call Kernel/Configure/Default)
	cat $(LINUX_DIR)/.vermagic $(ppe_dir)/MANIFEST $(fe_dir)/MANIFEST | $(MKHASH) md5 > $(LINUX_DIR)/.vermagic.stack
	mv $(LINUX_DIR)/.vermagic.stack $(LINUX_DIR)/.vermagic
endef
define Kernel/CompileImage
	$(call Kernel/CompileImage/Default)
	grep -Eq ' [Tt] owrt_ppe_command$$$$' $(LINUX_DIR)/System.map
	grep -Eq '^[0-9a-f]+ T mtk_napi_tx$$$$' $(LINUX_DIR)/System.map
	grep -Eq '^[0-9a-f]+ T mtk_probe$$$$' $(LINUX_DIR)/System.map
	$(call Kernel/CompileImage/Initramfs)
endef
endif
endif
