# 发布与维护

当前发布版：**[v0.6.0](releases/v0.6.0.md) / OpenWrt 25.12.6**（2026-12-18），由
[`release-v05`](../.github/workflows/release-v05.yml) 构建，布局与流程见[决策 0108](decisions/0108-v05-native-full-release.md)，内核见[决策 0111](decisions/0111-release-rust-kernel-stack.md)。
预览版：[v0.7.0-preview.1](releases/v0.7.0-preview.1.md) / OpenWrt 25.12.7（2026-12-29，prerelease，未刷真机），由
[`firmware-25-12-7`](../.github/workflows/firmware-25-12-7.yml) 构建。25.12.7 的迁移候选、输入清单与验证边界见[独立审计账本](releases/openwrt-25.12.7-audit.md)。
下文“镜像里有什么”和“构建”描述的是 v0.4.x 的 11 程序镜像（`release-image`，只响应 `v0.4.*` 标签）。
适用范围固定为原厂 bootloader、AN8855 硬件版本的 Xiaomi AX3000T。
恢复步骤见[救援手册](RUNBOOK_AX3000T_RECOVERY.md)，各版本内容见 [releases/](releases/)。
v0.3.3 以前的逐版发布记录见 [ARCHIVE.md](ARCHIVE.md)。

## 镜像里有什么

配方是 [native-25.12.6.json](../packaging/image/native-25.12.6.json)，说明见
[镜像 README](../packaging/image/README.md)。

- 11 个 Rust 程序直接装在标准路径（见[组件一览](COMPONENTS.md)），由统一 APK `owrt-control-plane` 管理。
  dnsmasq 连同它的 init 与 ACL 一起替换。
- 替换的内核模块 `mt76.ko`、硬件卸载开关 `owrt-s4`、Wi-Fi 数据通路调优、DNS 上游容错配置。
- 官方包替换：完整 wpad（[0019](decisions/0019-full-wpad-for-80211v.md)）、ethtool；四个 LuCI 中文包。
- `/usr/libexec/owrt-stock/` 保留 13 份 C 原件，供 `owrt-recover-c` 使用。
- 其余文件、内核和固件元数据与固定 SHA-256 的官方镜像一致。

身份记录在 `/usr/share/owrt-control-plane/release.json`（`layout: native-eleven`）。
`/etc/owrt-control-plane-layout` 的值 `native-nine-v1` 表示“已完成首次布局迁移”，不是组件数量；
改它会误触发迁移、覆盖用户的服务启停选择。

**不要卸载 `owrt-control-plane`。** `apk del` 会删掉 PID 1 和恢复材料，下次无法启动。
升级只用完整镜像的 `sysupgrade`，不支持在线替换 APK。

## 构建

正式产物只由 [release-image](../.github/workflows/release-image.yml) 构建（[0018](decisions/0018-canonical-build-host-ci.md)）。
编译器版本以 `rust-toolchain.toml` 为准，Cargo 用 `tools/install_cargo.sh` 安装并核验的 huacnlee/cargo。

| 阶段 | 入口 |
|---|---|
| 六个 SDK 包与中间镜像 | `tools/ci_build_image.sh` |
| procd、ubusd、netifd、odhcpd | `tools/ci_build_core.sh` |
| dnsmasq（冻结源码 + PGO） | `owrt-tools ci-build-dnsmasq` |
| `mt76.ko` | `tools/ci_build_mt76.sh` |
| 整合与内容审计 | `tools/ci_integrate_image.sh` |

```sh
gh workflow run release-image.yml --ref <分支> -f openwrt_version=25.12.6
```

手动触发只生成 artifact；推送 `v*` 标签会构建并创建 prerelease。`make ci-image` 在 x86_64 Linux 上跑同一条链。
`make apk`、`make image` 是旧六组件研究入口，不用于发布。

**参考哈希。** 配方为每个程序固定 `reference_elf_sha256`，重建不一致就失败。改了源码或编译选项后，
先用 CI 产出新 ELF，验收后再更新配方。

**dnsmasq 是单独冻结的。** 它从配方中的 `source_commit` 构建，不读当前检出；主线的 dnsmasq、
`components/ubus`、`components/platform` 改动不会自动进入镜像。收录改动需要用 `dnsmasq-pgo-candidate`
重新训练并冻结，v0.4.1 的做法见 [v041-dnsmasq-pgo](reviews/v041-dnsmasq-pgo/)。
流程分三个阶段，由 `dnsmasq-pgo-candidate` 的 `stage` 参数选择，只能在 `main` 或 `release/*` 上运行：

| 阶段 | 产物 |
|---|---|
| `generate` | 插桩版，只用于在 oracle 上训练 |
| `candidate-use` | 用训练结果构建的候选，送真机验收 |
| `frozen-use` | 写入验收过的 ELF 哈希，正式构建必须重现它 |

发布前执行下面的命令，确认没有漏掉该收录的修复（v0.4.0 漏过一次）：

```sh
git log --oneline <source_commit>..HEAD -- components/dnsmasq components/ubus components/platform
```

`rust-toolchain.toml`、`tools/cargo.sh`、dnsmasq 打包文件（含其 README）也在冻结输入里，改动前先查
`manifests/dnsmasq-pgo-frozen-v041.json` 的 `source_files`。

## 发布步骤

1. 在 `release/vX.Y.Z` 分支更新配方、版本说明，开 PR，CI 通过。
2. 同一提交跑两次 `release-image`，镜像、APK 和清单应逐字节一致。
3. 隔离验收：改动组件的 [C 对照测试](C_DIFFERENTIALS.md)，以及在 aarch64 Linux 上跑 `owrt-tools native-image-check`（配置恢复、首次迁移、C 恢复、
   APK 重装）。它们不能代替真机。
4. **征得用户明确同意后**刷机。刷前核对：离线配置备份可读、回退镜像和哈希在手、待刷镜像哈希、
   `sysupgrade -T` 通过；按[不支持的配置](contracts/netifd.md#不支持的配置)里的命令检查，
   输出是 `nothing unsupported`（没有结论也不刷）。使用保留配置的 `sysupgrade`。管理通道是 Wi-Fi，改动可能断网时要有自动回滚，
   并以客户端连通为准。
5. 刷后确认：11 个程序身份、双频 Wi-Fi、DHCP、DNS、IPv4/IPv6、LuCI、`owrt-s4 status`、内核无告警，
   并观察一段时间。失败按救援手册回退。
6. 合并、打标签。发布附件必须与真机验收过的镜像哈希一致，说明改完再从 prerelease 转为 Latest。
   标签不移动，附件不替换。
7. 更新 `private/router-config-latest/`、`private/images/`、README、本页和救援手册里的版本与哈希。

报告里没做的项目写“未做”，不要从旧版本的通过记录推断。

## 跟进新的 OpenWrt 版本

先引入精确的新镜像和对应源码，在新 rootfs 上跑全部差分测试，再新增软件包列表和配方。
C 原件身份、依赖包版本、脚本、内核 ABI（`mt76.ko` 的 vermagic）和恢复语义都要逐项复核，
只改下载版本号不够。
