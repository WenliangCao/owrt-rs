# 0020：用原版 Cargo 验收的 dnsmasq 产品，重建时继续用原版 Cargo（2026-11-29）

## 背景

release-image 要按 v0.3.3 spec（`native-25.12.6.json`）从源码重建已验收的 dnsmasq：ELF `b2192268…`，PGO profile `72f89eb4…`，构建目录在 `/home/ubuntu/…`。这个产品当初是用原版 Cargo 1.98.1 构建的。

在 main 5f27cf3f 上，构建改用 huacnlee/cargo 之后（run 46272507207），PGO 编译报了 3099 条 "no profile data available"，符号里的 crate 消歧串对不上。

在 oracle 上对照测了 `-C metadata`，条件是同一份冻结源码（0e077f25）、同一个 rustc 1.98.1、同一路径：

| Cargo | owrt_platform `-C metadata` |
|---|---|
| 原版 1.98.1 | `6d0a554ea52e77ba` |
| 原版 1.100.0 | `6d0a554ea52e77ba` |
| huacnlee/cargo 0.103.0-1 | `024e11096cd31d69` |

共享构建目录的 fork 改了 `-C metadata` 的算法，v0 符号名随之改变。所以用原版 Cargo 验收的产品，fork 无法逐字节重现，它的 profile 也用不上。反过来同样成立：audit110-r3 的 dnsmasq（`native-audit110-r3.json`，ELF `882ce65b…`）是用 fork 构建和验收的，用原版 Cargo 也重现不了。

## 决策（用户 2026-11-29 同意：只有冻结构建用原版最新 Cargo）

Cargo 的种类由产品的 spec 声明，不由调用方决定。

- `dnsmasq_build.cargo: "stock"` 表示这个产品是用原版 Cargo 验收的。`native-25.12.6.json` 已设置这一项。没有这个字段时一律使用 fork（例如 audit110-r3）。
- spec 声明 stock 时，调用方必须用 `OWRT_FROZEN_CARGO` 提供原版 Cargo 的路径，没提供就立即报错。release-image 和 `make ci-image` 用的都是仓库钉定通道（`rust-toolchain.toml`，现为 1.100.0）的 rustup Cargo。
- 构建时：
  - 要求 `cargo -V` 是原版（不含 huacnlee）；
  - 直接调用这个 Cargo，不经过 `tools/cargo.sh`。适配器的作用只是选 fork 和绑定 RUSTC，而 RUSTC 已经绑到冻结通道的真实 rustc；
  - 在 plan 里记录 `stock_cargo`，pgo-cargo 包装器按这个字段检查 Cargo 种类。
- 是否接受产物仍由 `reference_elf_sha256` 判定。

## 验证

run 46278726405：原版 Cargo 1.100.0 + rustc 1.98.1 重建出 `b2192268615d7be8…`，`matches_accepted_reference: true`。

## 后果

- 以后升级 `rust-toolchain.toml` 时，如果新版原版 Cargo 改了 metadata 算法，v0.3.3 的重建会在 ELF 哈希门禁处失败，而不是悄悄产出不一样的产物。到那时改用冻结通道自带的 Cargo（`rustup which --toolchain <冻结通道> cargo`）即可。
- v033 这一组都声明了 stock：`frozen-v033`、`use-v033`（用的是同一个原版训练的 profile `72f89eb4`）和 `generate-v033`。`dnsmasq-pgo-candidate` 工作流也提供 `OWRT_FROZEN_CARGO`。没声明 stock 的 spec 会忽略它，继续用 fork，新训练出来的候选 profile 也是 fork 的。训练和使用 profile 必须用同一种 Cargo。
- v032 这一组（profile `d4779d76`）早于 fork 的引入，多半也是原版 Cargo 构建的，但还没有实测，暂不标 stock。以后要重建它时，先验证再标。
- 构建目录是原主机上的绝对路径。workflow 会先为 runner 建好它的父目录，并让各级祖先目录可进入。
