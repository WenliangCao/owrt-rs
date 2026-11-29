# 0020：冻结的 dnsmasq 产品用原版 Cargo 重建（2026-11-29）

## 背景

release-image 要按 v0.3.3 spec 从源码重建已验收的 dnsmasq：ELF `882ce65b…`，PGO profile `72f89eb4…`。在 main 5f27cf3f 上跑（run 46272507207），PGO 编译报了 3099 条 "no profile data available"，符号里 crate 消歧串对不上。

在 oracle 上对照测了 `-C metadata`，条件是同一份冻结源码（0e077f25）、同一个 rustc 1.98.1、同一路径：

| Cargo | owrt_platform `-C metadata` |
|---|---|
| 原版 1.98.1 | `6d0a554ea52e77ba` |
| 原版 1.100.0 | `6d0a554ea52e77ba` |
| huacnlee/cargo 0.103.0-1 | `024e11096cd31d69` |

共享构建目录的 fork 自己改了 `-C metadata` 的算法，v0 符号名随之改变。这样一来，用 stock Cargo 训练出的 profile 用不上，已验收的 ELF 也无法逐字节重现。

## 决策（用户 2026-11-29 同意）

只有冻结产品的重建使用原版 Cargo，其余所有构建继续使用 huacnlee/cargo。

- release-image 把仓库钉定通道（`rust-toolchain.toml`，现为 1.100.0）的 rustup Cargo 设为 `OWRT_FROZEN_CARGO`。
- `ci-build-dnsmasq` 拿到它时：
  - 要求 `cargo -V` 是原版（不含 huacnlee）；
  - 直接调用这个 Cargo，不经过 `tools/cargo.sh`。适配器的作用只是选 fork 和绑定 RUSTC，而 RUSTC 已经绑到冻结通道的真实 rustc；
  - 在 plan 里记 `stock_cargo: true`，pgo-cargo 包装器按这个字段检查 Cargo 种类。
- 没设这个变量时，行为和以前一样，必须是 fork。
- 是否接受产物仍由 `reference_elf_sha256` 判定：不逐字节一致就失败。

## 后果

- `dnsmasq-pgo-candidate` 工作流仍用 fork。将来训练新 profile 时，训练和使用必须用同一种 Cargo，否则会再次出现这次的不匹配。
- 冻结产品的构建目录是原主机上的绝对路径（`/home/ubuntu/…`）。workflow 会先为 runner 建好这个目录的父目录，并让各级祖先目录可进入。
