# 决策索引

规则的优先级见 [AGENTS.md](../../AGENTS.md)。“部分有效”的决策，以文首说明为准。

| 编号 | 主题 | 状态 |
|---|---|---|
| [0001](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/decisions/0001-first-contract-is-config-change-dispatch.md) | 首个合同选 reload-config | 已被 0022 取代 |
| [0002](0002-correct-dotted-name-contract-boundary.md) | 含点配置文件名以 `uci show` 的实际结果为准 | 有效 |
| [0003](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/decisions/0003-delegate-uci-normalization-in-r1.md) | reload-config 调用外部 `uci`/`md5sum` | 已被 0022 取代 |
| [0004](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/decisions/0004-use-a-reboot-volatile-bind-mount-switch.md) | bind mount 开关 | 已被 0022 取代 |
| [0005](0005-commit-the-runtime-baseline-atomically.md) | `config.md5` 原子提交；另见 [0047](0047-native-entropy.md) 熵服务、种子与就绪边界（仅候选） | 有效 |
| [0006](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/decisions/0006-use-a-no-disassembly-device-validation-profile.md) | 无拆机验证边界 | 已被 0022 取代，硬件边界并入第 6 条 |
| [0007](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/decisions/0007-r05-boot-enable-and-syslog-trace.md) | reload-config 开机接管 | 已被 0022 取代 |
| [0008](0008-replace-logd-with-rust-and-own-ubus-library.md) | logd 与自有 ubus 库 | 部分有效 |
| [0009](0009-replace-uhttpd-with-rust-httpd.md) | httpd 与 rustls；另见 [0041](0041-native-cgi-io.md) 原生 CGI 与 [0043](0043-native-uclient.md) 原生下载（均仅显式选择） | 部分有效 |
| [0010](0010-port-firewall4-to-rust.md) | fw4 | 部分有效 |
| [0011](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/decisions/0011-rpcd-plugin-layer-in-rust.md) | rpcd 插件层 | 已被 0013、0014 取代 |
| [0012](0012-uci-library-and-cli-in-rust.md) | uci 库与命令行 | 部分有效 |
| [0013](0013-rpcd-core-objects-in-rust.md) | rpcd 核心对象 | 部分有效 |
| [0014](0014-rpcd-plugin-objects-and-netlink-read-side.md) | rpcd 插件对象与 nl80211 | 部分有效 |
| [0015](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/decisions/0015-ubusd-replacement-not-executed.md) | 不替换 ubusd | 已被 0022 取代 |
| [0016](0016-reboot-verification-and-rescue-boundary.md) | 重启验证与救援边界 | 部分有效 |
| [0017](0017-release-profile-opt3-static.md) | `opt-level 3` + 静态链接 | 部分有效 |
| [0018](0018-canonical-build-host-ci.md) | 正式产物由 CI 构建；另见 [0045](0045-native-fwtool.md) 可选原生 fwtool（默认关闭） | 有效 |
| [0019](0019-full-wpad-for-80211v.md) | 完整 wpad | 有效 |
| [0020](0020-frozen-dnsmasq-stock-cargo.md) | 冻结产品由 spec 声明 Cargo 种类 | 有效 |
| [0021](0021-mt7915-obss-beacon-duty-cycle-filter.md) | 2.4 GHz 邻区信标过滤 | 补丁有效，未接入镜像 |
| [0022](0022-current-engineering-rules.md) | 清理旧规定 | 有效 |
| [0023](0023-odhcpd-observable-differences.md) | odhcpd-rs 与 C 的已接受差异 | 有效 |
| [0024](0024-procd-service-list-respawn-fields.md) | `service list` 多两个重启状态字段；另见 [0044](0044-native-ujail.md) 独立原生 ujail（默认关闭）；[0050](0050-native-init.md) 服务入口与声明、[0051](0051-native-steering.md) 数据包转向、[0058](0058-native-uhttpd.md) uhttpd 启动与证书发布（仅隔离候选） | 有效 |
| [0025](0025-set-password-needs-both-arguments.md) | `luci.setPassword` 缺参数时拒绝执行 | 有效 |
| [0026](0026-readded-radio-starts-again.md) | 拆除期间重新加回的 radio 自动启动 | 有效 |
| [0027](0027-changed-route-is-not-deleted.md) | 增减选项后不再误删静态路由 | 有效 |
| [0031](0031-resource-admission.md) | 后台工作与同步回复的资源准入及过载错误 | 有效 |
| [0059](0059-native-led.md) | LED 一次性设备操作、触发器和状态恢复 | 仅隔离候选 |
| [0060](0060-native-boot-units.md) | S00/K90 时钟、S11 内核参数及只关机入口 | 仅隔离候选 |
| [0096](0096-native-network-init.md) | S19 防火墙与 S20 网络注册、重载、停止和关机 | 仅隔离候选 |
| [0098](0098-native-dropbear-init.md) | S19/K50 Dropbear 声明、身份与会话操作 | 仅隔离候选 |
| [0033](0033-recovery-after-partial-publication.md) | 局部写入失败后的恢复与通知；启动存储与重置事务见 [0046](0046-native-fstools.md) | 有效 |
| [0034](0034-netifd-encodable-prefix-offsets.md) | netifd 子网偏移必须可编码 | 有效 |

| [0035](0035-s4-idempotent-p1l.md) | S4 已满足的 P1l 列表不重复写入 | 有效 |
| [0036](0036-wan-dhcp-events.md) | WAN DHCP 回调的独立解释器入口、回退和成对恢复；同一 netifd 的原生无线控制面、回退与共享边界见 [0039](0039-native-wireless.md) | 可选，默认关闭 |
| [0037](0037-native-odhcp6c.md) | 选装原生 odhcp6c：RA 偏好、事件合同与独立恢复 | 可选，默认关闭 |
| [0038](0038-udhcpc-native.md) | 可选原生 udhcpc 的租约归属、时钟与退出 | 仅显式选择 |
| [0040](0040-native-config-validation.md) | 可选的 UCI 配置验证、原生注册和独立恢复 | 默认关闭 |
| [0042](0042-native-kmodloader.md) | 六个内核模块入口、ubox 所有权、独立回退与挂载前边界 | 可选，默认关闭 |
| [0048](0048-native-system.md) | 独立原生系统入口：IPv4 与 netifd 命令 | 仅离线候选 |
| [0100](0100-native-ppp-generic-setup.md) | PPP 通用启动通知和有序参数 | 仅隔离候选 |
| [0101](0101-native-log-settings-default.md) | 一次性日志配置默认值与完成标记 | 仅隔离候选 |
| [0102](0102-native-ipv6-subnet-selection.md) | 同一快照内聚合 IPv6 子网并选择优先地址 | 仅隔离候选 |
| [0103](0103-native-ppp-provider.md) | PPP provider 外层、注册及四类协议启动编排 | 仅隔离候选 |
| [0104](0104-native-apk-alternatives.md) | 已安装系统的 APK alternatives 优先级与链接发布 | 仅隔离候选 |
| [0105](0105-native-defaults-registry.md) | 已迁移首启钩子的单一验签、生成和分发登记 | 仅隔离候选 |
