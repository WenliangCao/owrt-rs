# 0108：v0.5 全原生发布与构建流水线（2026-12-18）

## 状态

生效（“Rust WED 内核”一条自 v0.6.0 起由 [0111](0111-release-rust-kernel-stack.md) 替代）。替代 v0.4.x 的“11 个程序、其余组件默认关闭或不进镜像”的候选规则，仅适用于 v0.5 起的 AX3000T 镜像。v0.4.x 仍由 `release-image` 构建（只响应 `v0.4.*` 标签）。

## 决策

v0.5 镜像以 v0.4.1 的 `sysupgrade` 镜像为底，按 0.5.0-preview.1 的方式组装（布局 `native-full`），即每个 Rust 程序装在它替换的路径上：

- 11 个核心程序：fw4、uhttpd、logd、netifd、procd、reload_config、uci、ubusd、odhcpd、rpcd、dnsmasq；
- 原生 shell（#136）、LuCI（#83）、netifd 回调与 Wi-Fi 解释器；
- udhcpc、odhcp6c、validate_data、kmodloader、urngd、ujail、uclient-fetch、fwtool、cgi-io、fstools；
- Rust WED 内核与同一内核 ABI 的全部模块（#84）。WED 默认关闭（`owrt-s4 off`），与 0106 的资格验收状态一致。

不再运行的 C 原件保留在 `/usr/libexec/owrt-stock-preview`。`owrt-recover-c` 拒绝此布局，恢复方式是刷回 v0.4.1。

dnsmasq 不再沿用 v0.4.1 的冻结 ELF，改用当前源码做 PGO：

- 训练场景与 [v0.4.1 计划](../reviews/v041-dnsmasq-pgo/plan.json)相同（DNS UDP/TCP 命中、未命中、混合，DHCP 6 和 150 客户端，启动、换配置、HUP）；
- 在同一 CI 作业、同一路径下完成插桩、训练和使用，避免符号与 profile 不匹配；
- 仍为 static-pie，与 v0.4.1 相同。

2026-12-18 在路由器上用 [`tools/dnsmasq/device_ab.sh`](../../tools/dnsmasq/device_ab.sh) 做了 3 轮对照：

| 构建 | UDP 命中 qps | UDP 未命中 qps | TCP 命中 qps |
| --- | --- | --- | --- |
| v0.4.1 冻结（PGO） | 40.4k | 3.00k | 21.9k |
| main + PGO | 40.0k | 3.04k | 21.7k |
| main 普通构建 | 35.5k | 2.75k | 18.5k |

main + PGO 的速度与冻结版相同，并包含冻结点之后的 91 个提交（审计修复等）。

## 构建

[`release-v05`](../../.github/workflows/release-v05.yml) 在 GitHub arm64 runner 上原生构建，步骤如下：

1. [`wed-tree.sh`](../../tools/release/wed-tree.sh)：OpenWrt 树，约 3 小时，按输入哈希缓存；
2. [`dnsmasq-pgo.sh`](../../tools/release/dnsmasq-pgo.sh)：dnsmasq profile，按输入哈希缓存；
3. [`programs.sh`](../../tools/release/programs.sh)：其余程序；
4. [`assemble.sh`](../../tools/release/assemble.sh)：组装镜像。

缓存使同一提交的两次构建得到相同镜像。`publish_tag` 输入把同一次运行的产物发布为 prerelease，真机验收后再转为正式版。

## 代价

- 镜像不再由 SDK 包和 APK 管理，`apk` 不认识这些替换，升级只用整镜像 `sysupgrade`（与 v0.4.x 相同）。
- 冷构建约 4 小时。
