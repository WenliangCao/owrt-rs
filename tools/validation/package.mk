# Run the actual Prepare/install recipes with basic SDK macros in a fresh
# directory. Inspect (don't run) the compiler command; use the independently
# built AArch64 artifact, never the canonical SDK release workspace.
TOPDIR := $(SCRATCH)
INCLUDE_DIR := $(SCRATCH)
BUILD_DIR := $(SCRATCH)/build
INSTALL_DIR := install -d
INSTALL_BIN := install -m755
CP := cp -a
include Makefile
$(file >$(SCRATCH)/compile.txt,$(Build/Compile))
artifact := /tmp/owrt-build/$(PKG_NAME)/uci/target/$(RUST_TARGET)/release/uci-rs
probe:
	$(Build/Prepare)
	$(subst $(artifact),$(INPUT),$(call Package/owrt-uci/install,$(SCRATCH)/out))
