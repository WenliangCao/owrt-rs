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
| [0054](0054-rpcd-luci-exec.md) | LuCI RPC 直接传 argv，挂载探测失败保留配置 | 候选 |
| [0056](0056-rpcd-luci-data.md) | LuCI 版本和时区导出为独立数据；按类型解析 UCI | 候选 |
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
| [0049](0049-native-luci.md) | LuCI 原生 CGI、Rust 浏览器交互和视觉差分，尚未覆盖所有页面 | 仅隔离验证 |
| [0052](0052-luci-status.md) | LuCI 概览、会话内预订、变更审核与应用 | 仅隔离验证，概览展示和采样见 0136 |
| [0053](0053-luci-logs.md) | LuCI 系统与内核日志、无 Shell 的回退入口和原有授权边界 | 仅隔离验证 |
| [0055](0055-luci-processes.md) | LuCI 进程表、单次操作及会话授权 | 仅隔离验证 |
| [0057](0057-luci-routes.md) | LuCI 文本及 JSON 路由、邻居和策略表 | 仅隔离验证 |
| [0061](0061-luci-realtime.md) | LuCI 实时负载图、窗口去重和暂停恢复 | 仅隔离验证 |
| [0062](0062-luci-interface-graphs.md) | LuCI 实时带宽、无线信号与 PHY 速率 | 仅隔离验证 |
| [0063](0063-luci-connections.md) | LuCI 活动连接、过滤、服务名与可选反查 | 仅隔离验证 |
| [0064](0064-luci-firewall-status.md) | LuCI nftables 状态、命令权限与表达式展示 | 仅隔离验证 |
| [0065](0065-luci-legacy-status.md) | LuCI 旧表状态、双栈检查和按动作分权 | 仅隔离验证 |
| [0066](0066-luci-channel-analysis.md) | LuCI 信道分析、按频段的观测与刷新 | 仅隔离验证 |
| [0067](0067-luci-system.md) | LuCI 系统属性、分包暂存与时区数据的所有权 | 仅隔离验证 |
| [0068](0068-luci-services.md) | LuCI 启动项、开机脚本与计划任务的权限和回读 | 仅隔离验证 |
| [0069](0069-luci-settings.md) | LuCI HTTP(S) 与 SSH 实例、绑定和 UCI 暂存 | 仅隔离验证 |
| [0040](0040-native-config-validation.md) | 可选的 UCI 配置验证、原生注册和独立恢复 | 默认关闭 |
| [0042](0042-native-kmodloader.md) | 六个内核模块入口、ubox 所有权、独立回退与挂载前边界 | 可选，默认关闭 |
| [0070](0070-luci-identity.md) | LuCI 路由器密码、表单边界和一次性请求 | 仅隔离验证 |
| [0071](0071-luci-sshkeys.md) | LuCI SSH 公钥、原始文件保留和按行操作 | 仅隔离验证 |
| [0072](0072-luci-repokeys.md) | LuCI 软件源公钥、目录选择与文件操作权限 | 仅隔离验证 |
| [0073](0073-luci-reboot.md) | LuCI 重启请求、确认边界和重连 | 仅隔离验证 |
| [0074](0074-luci-leds.md) | LuCI LED 配置、会话与驱动边界 | 仅隔离验证 |
| [0075](0075-luci-mounts.md) | LuCI 挂载点、即时操作与配置日志 | 仅隔离验证 |
| [0076](0076-luci-flash.md) | LuCI 备份、更新文件与一次性审查 | 仅隔离验证 |
| [0077](0077-luci-attended-config.md) | LuCI 值守式升级配置、分组字段及会话日志 | 仅隔离验证 |
| [0078](0078-luci-attended-overview.md) | LuCI 值守式升级概览、构建与本地票据边界 | 仅隔离验证 |
| [0079](0079-luci-upgrade-notice.md) | LuCI 状态首页升级通知、偏好与一次性检查 | 仅隔离验证 |
| [0080](0080-luci-package-call.md) | LuCI 软件包查询、写入代理与并发锁 | 仅隔离验证 |
| [0081](0081-luci-software.md) | LuCI 软件页、源配置、上传确认及队列复验 | 仅隔离验证 |
| [0082](0082-luci-diagnostics.md) | LuCI 网络诊断、双权限检查与增量输出 | 仅隔离验证 |
| [0083](0083-luci-static-routing.md) | LuCI 静态路由与策略规则的会话编辑和有序复制 | 仅隔离验证 |
| [0084](0084-luci-ipsets.md) | LuCI 防火墙 IP 集、文件操作及表格复制顺序 | 仅隔离验证 |
| [0085](0085-luci-snat.md) | LuCI 源 NAT、旧 SNAT 转换及共享目录占位符 | 仅隔离验证 |
| [0086](0086-luci-forwards.md) | LuCI 端口转发、反射区与共享 NAT 表单 | 仅隔离验证 |
| [0087](0087-luci-traffic.md) | LuCI 通信规则、可见行边界与目标切换 | 仅隔离验证 |
| [0088](0088-luci-zones.md) | LuCI 区域、默认策略与双配置包编辑 | 仅隔离验证 |
| [0089](0089-luci-custom.md) | LuCI 旧防火墙自定义规则与固定文件编辑 | 仅隔离验证 |
| [0090](0090-luci-switch.md) | LuCI 旧交换机端口、VLAN 与会话内绑定迁移 | 仅隔离验证 |
| [0091](0091-luci-dns.md) | LuCI 多实例 DNS 与资源记录编辑 | 仅隔离验证 |
| [0092](0092-luci-dhcp.md) | LuCI DHCP 租约、服务实例与网络启动 | 仅隔离验证 |
| [0093](0093-luci-peer.md) | LuCI 管理连接回程与应用配置前的连通性提示 | 仅隔离验证 |
| [0094](0094-luci-interfaces.md) | LuCI 网络接口、设备、桥 VLAN 与地址池 | 仅隔离验证 |
| [0095](0095-luci-wireless.md) | LuCI 无线网络、扫描、加入和关联站 | 仅隔离验证 |
| [0097](0097-luci-overview-radios.md) | LuCI 首页的 DSL、无线、站点与会话写入 | 仅隔离候选 |
| [0048](0048-native-system.md) | 独立原生系统入口：IPv4 与 netifd 命令 | 仅离线候选 |
| [0100](0100-native-ppp-generic-setup.md) | PPP 通用启动通知和有序参数 | 仅隔离候选 |
| [0101](0101-native-log-settings-default.md) | 一次性日志配置默认值与完成标记 | 仅隔离候选 |
| [0102](0102-native-ipv6-subnet-selection.md) | 同一快照内聚合 IPv6 子网并选择优先地址 | 仅隔离候选 |
| [0103](0103-native-ppp-provider.md) | PPP provider 外层、注册及四类协议启动编排 | 仅隔离候选 |
| [0104](0104-native-apk-alternatives.md) | 已安装系统的 APK alternatives 优先级与链接发布 | 仅隔离候选 |
| [0105](0105-native-defaults-registry.md) | 已迁移首启钩子的单一验签、生成和分发登记 | 仅隔离候选 |
| [0106](0106-wed-rust-candidate-and-failure-boundary.md) | WED Rust 候选及 DMA 故障边界 | 2026-12-17 实机手机级对照通过，未完成台架资格验收 |
| [0107](0107-procd-ujail-notice-holding.md) | procd 与 ujail 暂存通知信号直到目标能接收 | 生效 |
| [0108](0108-v05-native-full-release.md) | v0.5 全原生发布与 arm64 构建流水线 | 生效（内核一条由 0111 替代） |
| [0109](0109-ppe-flow-ownership.md) | PPE 流归属与内核边界（`OWRT_PPE=rust` 显式选择，默认 C） | 2026-12-18 实机首测通过（Wi-Fi 流量走 WED + Rust PPE），未完成台架资格验收 |
| [0110](0110-frame-engine.md) | MT7981B Frame Engine 的 Rust 归属和交付边界（显式选择，默认 C） | 2026-12-18 实机首测通过（与 Rust WED、PPE 同开），未完成台架资格验收 |
| [0111](0111-release-rust-kernel-stack.md) | 发布内核改用 Rust WED + PPE + FE（v0.6.0 起；源码默认仍 C） | 生效 |
| [0112](0112-dnsmasq-upstream-udp-pool.md) | .7 默认 DNS 私有 UDP 连接与 Rust 本地源复用的有意差异 | 本次迁移保留 Rust 传输合同 |
| [0113](0113-repository-license.md) | 仓库许可证 GPL-2.0-only；luci 保持 Apache-2.0，链接 ring 的 httpd/uclient 用 GPL-2.0-or-later | 生效 |
| [0114](0114-luci-flow-detail.md) | 连接行详情与键盘排序 | 生效（0133 纳入主线） |
| [0115](0115-luci-log-timeline.md) | 系统与内核日志的事件视图与筛选 | 生效（0133 纳入主线） |
| [0116](0116-luci-firmware-check.md) | 升级检查、构建轮询与弹窗焦点 | 生效（0133 纳入主线） |
| [0117](0117-luci-settings-directory.md) | 设置目录、搜索别名和移动端返回 | 生效（0133 纳入主线） |
| [0118](0118-luci-scheduled-tasks.md) | 定时任务快捷操作和原文编辑 | 生效（0133 纳入主线） |
| [0119](0119-luci-search.md) | 授权菜单、最近记录和租约定位 | 部分有效，终端定位见 0136 |
| [0120](0120-luci-radio.md) | 实验界面无线观测、扫描关闭与无频点重试 | 生效（0133 纳入主线） |
| [0121](0121-luci-operations.md) | 进程快照筛选、诊断显示与授权导航 | 生效（0133 纳入主线） |
| [0122](0122-luci-mobile-console.md) | 手机控制台、嵌套搜索和底栏收起 | 生效（0133 纳入主线） |
| [0123](0123-luci-routing-snapshot.md) | 两种路由快照的筛选、键盘排序和原文查看 | 生效（0133 纳入主线） |
| [0124](0124-luci-interface-editor.md) | 接口读数、网桥 VLAN、键盘和变更审核 | 生效（0133 纳入主线） |
| [0125](0125-luci-live-results.md) | 实测无线、租约和命令结果 | 生效（0133 纳入主线） |
| [0126](0126-netifd-policy.md) | 双栈策略规则的顺序、接口生存期与删除范围 | 生效（0133 纳入主线） |
| [0127](0127-odhcpd-boot6.md) | DHCPv6 网络引导地址及配置重载 | 生效（0133 纳入主线） |
| [0128](0128-netifd-bridge-vlan.md) | 静态网桥 VLAN 与主端口 | 生效（0133 纳入主线） |
| [0129](0129-luci-ax3000t-model.md) | 概览设备识别、链路状态和视角 | 部分有效，渲染与指示灯见 0134、0135 |
| [0130](0130-luci-confirmation.md) | 配置确认结果与部分撤销后的刷新 | 生效（0133 纳入主线） |
| [0131](0131-luci-overview-pause.md) | 实验界面概览的快照提示、手动暂停与文档可见性 | 部分有效，刷新与后台采样见 0134、0136 |
| [0132](0132-luci-graph-presentation.md) | 实验版实时图的空白区、设备名和可见性 | 生效（0133 纳入主线） |
| [0133](0133-homelab-luci-default.md) | 新界面成为默认 LuCI，并带入 0126–0128 | 生效 |
| [0134](0134-luci-console-views.md) | 概览改为浏览器绘制的六个视图 | 部分有效，模型、上行计数及概览入口见 0135、0136 |
| [0135](0135-luci-ax3000t-console.md) | AX3000T 外观、网口联动与单 WAN 概览 | 部分有效，采样和时间轴见 0136 |
| [0136](0136-luci-wan-history.md) | 概览入口、单 WAN 历史和本地时间轴 | 生效 |
