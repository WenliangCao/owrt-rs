# SPDX-License-Identifier: GPL-2.0-only
include $(TOPDIR)/rules.mk

PKG_NAME:=owrt-udhcpc
PKG_VERSION:=0.1.0
PKG_RELEASE:=$(if $(V1_PACKAGE_RELEASE),$(V1_PACKAGE_RELEASE),1)
PKG_LICENSE:=GPL-2.0-only
PKG_MAINTAINER:=owrt-control-plane-rs project
PKG_BUILD_DIR:=$(BUILD_DIR)/$(PKG_NAME)-$(PKG_VERSION)
PKG_BUILD_PARALLEL:=1

V1_CARGO?=cargo
V1_CARGO_HOME?=$(HOME)/.cargo
V1_RUSTUP_HOME?=$(HOME)/.rustup
OWRT_COMPONENTS_SOURCE?=$(CURDIR)/../../../components
RUST_TARGET:=aarch64-unknown-linux-musl
# The SDK sees this package Makefile, not changes in the adjacent checkout.
# Invalidate prepare when any input changes; never walk a Cargo target tree.
PKG_FILE_DEPENDS:=$(OWRT_COMPONENTS_SOURCE)/udhcpc/Cargo.toml \
	$(OWRT_COMPONENTS_SOURCE)/udhcpc/Cargo.lock \
	$(OWRT_COMPONENTS_SOURCE)/udhcpc/src \
	$(OWRT_COMPONENTS_SOURCE)/udhcpc/platform \
	$(OWRT_COMPONENTS_SOURCE)/platform/Cargo.toml \
	$(OWRT_COMPONENTS_SOURCE)/platform/src

include $(INCLUDE_DIR)/package.mk

define Package/owrt-udhcpc
  SECTION:=net
  CATEGORY:=Network
  TITLE:=Standalone Rust DHCPv4 client (inert)
  DEPENDS:=@(aarch64)
  EXTRA_DEPENDS:=busybox (>=1.37.0-r6)
endef

define Package/owrt-udhcpc/description
 Provides /usr/sbin/udhcpc-rs only. Leaves the BusyBox applet, default
 callback, netifd scripts, boot sequence and running interfaces unchanged.
endef

define Package/owrt-udhcpc-use
  SECTION:=net
  CATEGORY:=Network
  TITLE:=Select the Rust DHCPv4 client for subsequent starts (opt-in)
  DEPENDS:=@(aarch64) +owrt-udhcpc
  ALTERNATIVES:=200:/sbin/udhcpc:/usr/sbin/udhcpc-rs
endef

define Package/owrt-udhcpc-use/description
 Opt-in OpenWrt apk alternative for /sbin/udhcpc. Remove this selector
 first to return to the BusyBox fallback. No service is restarted.
endef

define Build/Prepare
	$(INSTALL_DIR) $(PKG_BUILD_DIR)/udhcpc $(PKG_BUILD_DIR)/platform
	$(CP) $(OWRT_COMPONENTS_SOURCE)/udhcpc/Cargo.toml $(OWRT_COMPONENTS_SOURCE)/udhcpc/Cargo.lock \
		$(OWRT_COMPONENTS_SOURCE)/udhcpc/src $(OWRT_COMPONENTS_SOURCE)/udhcpc/platform $(PKG_BUILD_DIR)/udhcpc/
	$(CP) $(OWRT_COMPONENTS_SOURCE)/platform/Cargo.toml \
		$(OWRT_COMPONENTS_SOURCE)/platform/src $(PKG_BUILD_DIR)/platform/
endef

define Build/Configure
endef

define Build/Compile
	+RUSTUP_HOME="$(V1_RUSTUP_HOME)" \
	CARGO_HOME="$(V1_CARGO_HOME)" \
	CARGO_BUILD_TARGET="$(RUST_TARGET)" \
	CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$(TARGET_CC_NOCACHE)" \
	RUSTFLAGS="-Dwarnings --remap-path-prefix=$(PKG_BUILD_DIR)=/build --remap-path-prefix=$(V1_CARGO_HOME)=/cargo -Clink-arg=-fuse-ld=$(TARGET_LINKER) -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs" \
	$(V1_CARGO) build --release --locked --manifest-path $(PKG_BUILD_DIR)/udhcpc/Cargo.toml
endef

define Package/owrt-udhcpc/install
	$(INSTALL_DIR) $(1)/usr/sbin
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/udhcpc/target/$(RUST_TARGET)/release/udhcpc-rs $(1)/usr/sbin/
endef

define Package/owrt-udhcpc-use/install
	$(INSTALL_DIR) $(1)/sbin
endef

$(eval $(call BuildPackage,owrt-udhcpc))
$(eval $(call BuildPackage,owrt-udhcpc-use))
