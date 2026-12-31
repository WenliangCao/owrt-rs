# 0137：撤回 homelab 风格的 LuCI（2026-12-31）

## 状态

生效。

## 决策

主线整个撤销 #153、#155、#156，LuCI 回到此前与上游外观一致的 Rust 界面。实机试看后，用户决定不采用 homelab 风格。

撤销包括这三个 PR 带入的网络改动：netifd 的策略路由规则（`rule`/`rule6`）、静态网桥 VLAN（`bridge-vlan`）和独立无线设备跟踪，
以及 odhcpd 的 `boot6`。这些配置重新属于[不支持的配置](../contracts/netifd.md)。以后需要时单独提出。

决策 0114–0134 随之失效，原文见[归档索引](../ARCHIVE.md)。0135、0136 只存在于实验分支
[`experiment/luci-homelab-style-rewrite`](https://github.com/WenliangCao/owrt-rs/tree/experiment/luci-homelab-style-rewrite)。
这些编号不再使用。

## 例外

保留 #153 中重新冻结的 25.12.7 dnsmasq PGO 计数。它对应 #152 改许可证后的源码树；换回旧计数，固件构建会在输入核对时失败。

## 影响

`v0.7.0-preview.1` 已发布的镜像不变，仍带 homelab 界面和上述网络改动。
