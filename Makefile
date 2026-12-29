# Single entry point for the repository. Each crate stays independent (the
# OpenWrt package Makefiles copy crate directories one by one), so there is no
# root Cargo workspace on purpose.
COMPONENTS := platform ubus uci reload-config udhcpc logd httpd fw4 rpcd ubusd netifd procd ujail dnsmasq/platform dnsmasq odhcpd odhcp6c
COMPONENTS += fwtool
COMPONENTS += luci luci/browser
VERSION ?= 25.12.6
COMPONENTS += uclient uclient/shared fstools
COMPONENTS += init

.PHONY: check-netlink-consts check-rlimit-consts test check-rust check-target fmt-check check-tools check-benchmark check-toolchain check-toolchain-negative check-abi build apk image ci-image

# Host tooling (gates, release, device windows, benchmark analysis) is the
# tools/owrt-tools crate; tools/owrt-tools.sh builds it and runs a subcommand.
# Its own tests run as part of `make test`.
OWRT_TOOLS := sh tools/owrt-tools.sh
COMPONENTS += entropy system

test:
	@$(OWRT_TOOLS) rust-check test

check-rust:
	@$(OWRT_TOOLS) rust-check check

# Exercise shipping cfg branches. Clang compiles ring's freestanding C on
# x86 hosts. The actual SDK link and image checks stay in release-image.
check-target:
	@set -e; for c in $(COMPONENTS); do \
		echo "checking aarch64 musl: $$c"; \
		CC_aarch64_unknown_linux_musl=clang CARGO_INCREMENTAL=0 RUSTFLAGS=-Dwarnings \
		sh tools/cargo.sh check --release --locked --target aarch64-unknown-linux-musl \
		  --manifest-path components/$$c/Cargo.toml; \
	done

fmt-check:
	@$(OWRT_TOOLS) rust-check fmt-check

build:
	@$(OWRT_TOOLS) rust-check build

# rust-toolchain.toml is the single source of truth. tools/toolchain_identity.sh
# resolves the compiler Cargo will actually use -- $CARGO, $RUSTC, the wrappers
# and config overrides included -- and fails if it is not the pinned one.
check-toolchain:
	@id=$$(sh tools/toolchain_identity.sh) || exit 1; \
	echo "$$id" | grep -E '^(channel|cargo_version|rustc_version|official)=' | sed 's/=/: /'; \
	channel=$$(echo "$$id" | sed -n 's/^channel=//p'); \
	for c in $(addprefix components/,$(COMPONENTS)) tools/benchmark tools/owrt-tools; do \
		have=$$(sed -n 's/^rust-version = "\(.*\)"/\1/p' $$c/Cargo.toml); \
		[ "$$have" = "$$channel" ] || { echo "$$c: rust-version $$have != $$channel" >&2; exit 1; }; \
	done; \
	echo "toolchain: pinned and consistent"

# Negative half of the pin: overrides a release must refuse. No SDK, no device.
check-toolchain-negative:
	@sh tools/toolchain_negative_test.sh

# The kernel constants netifd-rs hard-codes, against the real UAPI headers.
# A wrong constant is not a compile error and often not a runtime error either
# -- it silently sets the wrong option. Needs a C compiler whose <linux/*.h>
# match the target; pass CC="gcc -I<sdk include>" on a build host.
check-netlink-consts:
	sh tools/check_netlink_consts.sh components/netifd/src "$(CC)"

# The RLIMIT_* numbers procd-rs hard-codes. Same failure mode, and these are
# architecture-dependent, so the CC must be the target's.
check-rlimit-consts:
	sh tools/check_rlimit_consts.sh components/procd/src/sys.rs "$(CC)"

# Selected C layout assumptions. Missing SDK exits 2 (not run).
check-abi:
	@sh tools/check_abi.sh

check-tools:
	@python3 -B tools/check_host_scripts.py
	@sh tools/native_trial_guard_selftest.sh
	@sh tools/check_network_config_selftest.sh
	@bash tools/netifd_config_diff.sh --selftest
	@python3 -B tools/check_python.py
	@python3 -BOO tools/audit/check_receipts.py

# The load generator must reject failed requests and count every operation
# (the fw4 CLI and isolated.sh gate tests are integration tests of the crate).
# Full namespace/rollback gates additionally run on the image's build host.
check-benchmark:
	$(OWRT_TOOLS) rust-check test --benchmark
	$(OWRT_TOOLS) rust-check check --benchmark
	$(OWRT_TOOLS) rust-check build --benchmark
	$(CC) -std=c11 -Wall -Wextra -Werror -fsyntax-only tools/benchmark/stack_config_cycle.c
	$(CC) -Wall -Wextra -Werror -fsyntax-only tools/benchmark/ns_exec.c
	$(CC) -Wall -Wextra -Werror -fsyntax-only tools/benchmark/socket_constants.c

# Legacy differential build targets (non-canonical since decision 0018;
# requires OWRT_ALLOW_LEGACY_RELEASE=1, use `ci-image` for canonical builds).
apk:
	sh tools/release.sh apk $(VERSION)

ifeq ($(VERSION),25.12.7)
# Use the actual complete OS source builder. Historical .6 releases below
# retain their original recipes; an unqualified .7 build never falls back.
image:
	bash tools/release/25.12.7/build-product.sh
else
image:
	sh tools/release.sh image $(VERSION)
endif

# Same as the release-image GitHub workflow, on this machine (x86_64 Linux with rustup):
ci-image:
	OPENWRT_VERSION=$(VERSION) sh tools/ci_build_image.sh work
	OPENWRT_VERSION=$(VERSION) OWRT_CORE_INCLUDE_ODHCPD=1 sh tools/ci_build_core.sh work
	OPENWRT_VERSION=$(VERSION) OWRT_FROZEN_CARGO=$$(rustup which --toolchain "$$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)" cargo) $(OWRT_TOOLS) ci-build-dnsmasq work
	OPENWRT_VERSION=$(VERSION) sh tools/ci_integrate_image.sh work
