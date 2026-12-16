# LuCI 候选：单一审查入口

所有 LuCI 页面、浏览器交互、CGI 及 LuCI 专用 RPC 的后续提交统一沿用
`migration/luci-unified`。下表是合并审查入口前各阶段的不可变锚点，
并非 30 个仍需逐次落地的先决补丁。历史 PR 的评论、检查和分支保留；
如需确认测试对应的源码，请按表中原提交而不是当前文件读取。
**尚未完成整站迁移，不改变默认镜像。**

## 后续增量（同一 PR）

| 组件 | 验收 | 决策 |
| --- | --- | --- |
| 防火墙 IP 集、文件选择与表格复制回归 | [详细记录](../luci-ipsets/README.md) | [0084](../../decisions/0084-luci-ipsets.md) |
| 源 NAT 与四个入口的旧配置转换 | [详细记录](../luci-snat/README.md) | [0085](../../decisions/0085-luci-snat.md) |
| 端口转发与反射区 | [详细记录](../luci-forwards/README.md) | [0086](../../decisions/0086-luci-forwards.md) |
| 通信规则 | [详细记录](../luci-traffic/README.md) | [0087](../../decisions/0087-luci-traffic.md) |
| 区域与默认策略 | [详细记录](../luci-zones/README.md) | [0088](../../decisions/0088-luci-zones.md) |
| 旧版自定义规则 | [详细记录](../luci-custom/README.md) | [0089](../../decisions/0089-luci-custom.md) |
| 交换机 | [详细记录](../luci-switch/README.md) | [0090](../../decisions/0090-luci-switch.md) |
| DNS | [详细记录](../luci-dns/README.md) | [0091](../../decisions/0091-luci-dns.md) |
| DHCP | [详细记录](../luci-dhcp/README.md) | [0092](../../decisions/0092-luci-dhcp.md) |
| 管理连接 | [详细记录](../luci-peer/README.md) | [0093](../../decisions/0093-luci-peer.md) |
| 网络接口 | [详细记录](../luci-interfaces/README.md) | [0094](../../decisions/0094-luci-interfaces.md) |
| 无线网络 | [首批](../luci-wireless/README.md) · [复验和 42 个入口](../luci-wireless/verification/README.md) | [0095](../../decisions/0095-luci-wireless.md) |
| 首页无线与 DSL | [原版与首版对照、复验缺项](../luci-overview-radios/README.md) | [0097](../../decisions/0097-luci-overview-radios.md) |

## 原有验收索引

| 历史 PR | 阶段证据 | 原提交 |
| --- | --- | --- |
| [#47](https://github.com/WenliangCao/owrt-rs/pull/47) | [登录、会话、菜单与变更确认](../native-luci/README.md) | [9ba1b86c0c4f](https://github.com/WenliangCao/owrt-rs/commit/9ba1b86c0c4f672e65fda48c4afa6d95b360f5bb) |
| [#50](https://github.com/WenliangCao/owrt-rs/pull/50) | [概览与租约](../luci-status/README.md) | [63511dc20405](https://github.com/WenliangCao/owrt-rs/commit/63511dc204052d73196eea831888558d2fce5779) |
| [#52](https://github.com/WenliangCao/owrt-rs/pull/52) | [系统和内核日志](../luci-logs/README.md) | [7ae547337643](https://github.com/WenliangCao/owrt-rs/commit/7ae5473376437b6b9152d93f15770ac9d3ff9c91) |
| [#53](https://github.com/WenliangCao/owrt-rs/pull/53) | [LuCI RPC 命令边界](../rpcd-luci-exec/README.md) | [4034cd3ef621](https://github.com/WenliangCao/owrt-rs/commit/4034cd3ef62156b302e9de833b5a1c8339b18312) |
| [#54](https://github.com/WenliangCao/owrt-rs/pull/54) | [进程](../luci-processes/README.md) | [e6aee294b7f5](https://github.com/WenliangCao/owrt-rs/commit/e6aee294b7f53f434e8c7f51be4a4fc26ce5968b) |
| [#57](https://github.com/WenliangCao/owrt-rs/pull/57) | [LuCI RPC 数据与时区](../rpcd-luci-data/README.md) | [c8ba0d933ec7](https://github.com/WenliangCao/owrt-rs/commit/c8ba0d933ec721c5bcada7c299c1080b92287b65) |
| [#58](https://github.com/WenliangCao/owrt-rs/pull/58) | [路由、邻居和规则状态](../luci-routes/README.md) | [e9305b245d2c](https://github.com/WenliangCao/owrt-rs/commit/e9305b245d2c87c478ef7e0c01301fdb08bd6e42) |
| [#60](https://github.com/WenliangCao/owrt-rs/pull/60) | [实时负载](../luci-realtime/README.md) | [01a4575d4b5d](https://github.com/WenliangCao/owrt-rs/commit/01a4575d4b5dade82903656ce2f1c5318b4cd156) |
| [#61](https://github.com/WenliangCao/owrt-rs/pull/61) | [带宽、信号与速率](../luci-interface-graphs/README.md) | [2e6eae53e0cf](https://github.com/WenliangCao/owrt-rs/commit/2e6eae53e0cf9228023d102be7038542ab258081) |
| [#62](https://github.com/WenliangCao/owrt-rs/pull/62) | [实时连接](../luci-connections/README.md) | [28676a5aead7](https://github.com/WenliangCao/owrt-rs/commit/28676a5aead781a0333c9b9aa3c31c66c56b1fad) |
| [#63](https://github.com/WenliangCao/owrt-rs/pull/63) | [nftables 状态](../luci-firewall-status/README.md) | [dfc774e8e861](https://github.com/WenliangCao/owrt-rs/commit/dfc774e8e861a64789beab66633f9d425d73aad8) |
| [#64](https://github.com/WenliangCao/owrt-rs/pull/64) | [旧防火墙状态](../luci-legacy-status/README.md) | [643659f7bc32](https://github.com/WenliangCao/owrt-rs/commit/643659f7bc326817a6dc13db42d1edfdc1c1b2dd) |
| [#65](https://github.com/WenliangCao/owrt-rs/pull/65) | [信道分析](../luci-channel-analysis/README.md) | [b067ec26e468](https://github.com/WenliangCao/owrt-rs/commit/b067ec26e46833c1250a5bf5d5206d2ecef9f2d7) |
| [#66](https://github.com/WenliangCao/owrt-rs/pull/66) | [系统属性和 NTP](../luci-system/README.md) | [7ce8ba4e2b65](https://github.com/WenliangCao/owrt-rs/commit/7ce8ba4e2b65ece6317eb32fc1b8bccc5ab60f89) |
| [#67](https://github.com/WenliangCao/owrt-rs/pull/67) | [启动项与定时任务](../luci-services/README.md) | [4a80f177a2ba](https://github.com/WenliangCao/owrt-rs/commit/4a80f177a2bab8ea964a8cd112f39be701e83c5f) |
| [#68](https://github.com/WenliangCao/owrt-rs/pull/68) | [SSH 与 Web 服务配置](../luci-settings/README.md) | [b4d951542871](https://github.com/WenliangCao/owrt-rs/commit/b4d951542871d5a9922918723da0b5923986ddf2) |
| [#69](https://github.com/WenliangCao/owrt-rs/pull/69) | [密码](../luci-identity/README.md) | [84dfc824cea8](https://github.com/WenliangCao/owrt-rs/commit/84dfc824cea89335184dafe5fd2339c9f2aaded7) |
| [#70](https://github.com/WenliangCao/owrt-rs/pull/70) | [SSH 公钥](../luci-sshkeys/README.md) | [67679d46bd39](https://github.com/WenliangCao/owrt-rs/commit/67679d46bd3960c9db4eb666718f61bca752db3a) |
| [#71](https://github.com/WenliangCao/owrt-rs/pull/71) | [软件源公钥](../luci-repokeys/README.md) | [a36a1b3058b5](https://github.com/WenliangCao/owrt-rs/commit/a36a1b3058b542998ff8c36839ff7d0ce53645c9) |
| [#72](https://github.com/WenliangCao/owrt-rs/pull/72) | [重启与重连](../luci-reboot/README.md) | [944e219c96a6](https://github.com/WenliangCao/owrt-rs/commit/944e219c96a69e2b940960cec01ebe0f2f962c21) |
| [#73](https://github.com/WenliangCao/owrt-rs/pull/73) | [LED 设置](../luci-leds/README.md) | [f6039bd29dde](https://github.com/WenliangCao/owrt-rs/commit/f6039bd29dde2d0aa6246d945902d316e1ee9f9f) |
| [#74](https://github.com/WenliangCao/owrt-rs/pull/74) | [挂载与 SWAP](../luci-mounts/README.md) | [d01318037b06](https://github.com/WenliangCao/owrt-rs/commit/d01318037b0696040211314289f724893e13f6fb) |
| [#75](https://github.com/WenliangCao/owrt-rs/pull/75) | [备份与固件页面](../luci-flash/README.md) | [67ebad29143f](https://github.com/WenliangCao/owrt-rs/commit/67ebad29143f41e3d92ce61b0c07c35c076675af) |
| [#76](https://github.com/WenliangCao/owrt-rs/pull/76) | [ASU 配置](../luci-attended-config/README.md) | [ea3769659081](https://github.com/WenliangCao/owrt-rs/commit/ea3769659081c009bac72cbde6841664e8616e23) |
| [#77](https://github.com/WenliangCao/owrt-rs/pull/77) | [ASU 概览](../luci-attended-overview/README.md) | [705e895f9fae](https://github.com/WenliangCao/owrt-rs/commit/705e895f9faead3a5fba3594fdb908538d83626d) |
| [#78](https://github.com/WenliangCao/owrt-rs/pull/78) | [升级通知](../luci-upgrade-notice/README.md) | [7ab6059fb6f4](https://github.com/WenliangCao/owrt-rs/commit/7ab6059fb6f4207b96dd1a26dc27ce552d4f099c) |
| [#79](https://github.com/WenliangCao/owrt-rs/pull/79) | [包管理代理](../luci-package-call/README.md) | [cc231babbc13](https://github.com/WenliangCao/owrt-rs/commit/cc231babbc1361377dc4eee0a3e1ee30aa41c9dd) |
| [#80](https://github.com/WenliangCao/owrt-rs/pull/80) | [软件包页面](../luci-software/README.md) | [a12f5e60707a](https://github.com/WenliangCao/owrt-rs/commit/a12f5e60707ad9c5e6bbd4d297351dfd5844c024) |
| [#81](https://github.com/WenliangCao/owrt-rs/pull/81) | [网络诊断](../luci-diagnostics/README.md) | [24ca1082b445](https://github.com/WenliangCao/owrt-rs/commit/24ca1082b4456328cad1cf7ab5ebf52f7012ee94) |
| [#82](https://github.com/WenliangCao/owrt-rs/pull/82) | [静态路由与策略规则](../luci-static-routing/README.md) | [30dac4fb34d5](https://github.com/WenliangCao/owrt-rs/commit/30dac4fb34d586b0121faa5bbe35ffb3c706ac59) |

## 完整性核查

以 `4e099f8d93581a6b982babdff54588fa8ff59e05` 为原始公共基线。
28 个页面及 CGI 阶段（31 个提交）止于 #82，两个 LuCI RPC 阶段
（2 个提交）止于 #57。两个尖端都直接作为集成提交的父对象，未挑选部分
文件、压缩历史或重建旧截图。除本索引外，对应基线净变化 456 个文件：
网页线 438 个、RPC 线 19 个，唯一重叠文件是决策索引，保留双方所有行。
其中已有验收目录内文件共 254 个，保留原始 Git 对象。可在包含两段历史的
仓库中独立核对：

```sh
a=30dac4fb34d586b0121faa5bbe35ffb3c706ac59
b=c8ba0d933ec721c5bcada7c299c1080b92287b65
base=$(git merge-base "$a" "$b")
git rev-list --count "$a" "$b" "^$base"
tree=$(git merge-tree --write-tree "$a" "$b")
git diff --shortstat "$base" "$tree"
git diff --name-only "$base" "$tree" -- docs/reviews | wc -l
git diff --exit-code "$a" "$tree" -- components/luci
git diff --exit-code "$b" "$tree" -- components/rpcd
```

预期 33 个提交、合成树 `049b49268f07bd544e25a5971f61e3ead0558632`、
456 个文件及 254 个验收文件，最后两项无差异。后续提交仍在同一分支追加，
不会把新结果倒写为历史阶段已通过。

## 如何解读

- 按表内各阶段的范围分开阅读：原版差分、回放画面、主机测试、Filogic SDK
  与 QEMU 客机测试分别支持不同结论。历次包含/未包含的选项、替身、
  画面差异、体积代价与真机计划见各自记录。没有重新宣称 30 批都在同一
  最终二进制上完整重测。
- 不包含独立的系统服务启动、LED 驱动入口、网络命令和启动脚本 PR。
  保留原系统服务与未迁移前端资源并不等于已消除其运行时依赖。
- 这不是合并、发布、部署或设备验收。后续仍须按页面补齐剩余职责、
  在同一候选根回归并按项目规则另行授权同板验收。
