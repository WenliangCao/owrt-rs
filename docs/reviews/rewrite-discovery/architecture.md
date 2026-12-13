# 哪一层已经是 Rust？

[决策摘要](README.md) · [实验证据](evidence.md) · [候选卡](candidates.md) · [复现](reproduce.md)

**结论：11 个标准入口已换，不等于 11 条端到端路径都换了。** 最值得接管的是跨进程拼装状态的那一段。DHCP 客户端和服务器、ubus 服务和命令行、fw4 和 nft、Web 服务和页面、无线管理和数据面、PID 1 和最早期 init 都是不同对象。

## 固定研究基线和两个制品

日期 2026-12-13。仅研究 Xiaomi AX3000T，AN8855、原厂引导、mediatek/filogic、aarch64_cortex-a53。这里的“完整”指两个同型号镜像的全部普通文件及链接、V 的安装数据库/内核索引和 M 的工作树范围，不是所有 OpenWrt feeds、所有硬件、未知 overlay 或所有函数的动态覆盖。

|代号|固定身份|用途及不可推论|
|---|---|---|
|V|[v0.4.1 发布页](https://github.com/WenliangCao/owrt-rs/releases/tag/v0.4.1) / [0779ba25](https://github.com/WenliangCao/owrt-rs/tree/0779ba252728b38761843698ed1c226c7aa588bb)|14,571,808 B，SHA256 `e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38`。镜像内 r33311-981c978eff、Linux 6.12.112。本文绝对路径指提取的 V；组件源码行号默认 V。|
|O|[同机型官方 OpenWrt 25.12.6 镜像目录](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/)，[仓库清单](../../../manifests/release-25.12.6.json)|9,410,848 B，SHA256 `286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043`。是整机组成对照，不是故意只改一个变量的语言对照。|
|M|[main c44ebfd9](https://github.com/WenliangCao/owrt-rs/tree/c44ebfd90907cc9168a7dfcb5eb016a98c281b8b)|本研究的源码清点 pin。相对 V，`components/` 中 113 个对象有变化，包括 111 个 Rust 源文件；不能把本地 main 重新构建物当 V。|
|D|[研究分支 282b7048 的记录](https://github.com/WenliangCao/owrt-rs/blob/282b7048b9cad732e0ee973d0d840699ac850768/docs/platform/mt7981b/RESEARCH_LOG_20261208.md)|包含 V 上测得的基线和**另行安装过的实验** E1/E2/E4/E5/E6。不能据此称 V 含 911、复用缓冲或跳过 renew。|
|P17|[PR #17](https://github.com/WenliangCao/owrt-rs/pull/17)，[比较时 bac8f99d](https://github.com/WenliangCao/owrt-rs/tree/bac8f99d8197aa8cf2a5e01a6b578491dee19905)|已通过 [4e0189f2](https://github.com/WenliangCao/owrt-rs/commit/4e0189f2466689b23777beb75d5b7b313ea6cf30) 合入，**不在 V**；已有内部微优化不重复归功。历史数字另标 H，来自 [archive/docs-20261212](https://github.com/WenliangCao/owrt-rs/tree/8c5e4295171afb1c4d331a1c338ee1da89ddf8d2/docs/reviews)。|

判定顺序：发布物 SHA → 取 Sysupgrade 内 root → 清点内容及符号链接 → 核对 V 的 `manifest.json`、`build-inputs.json` 和 O 的对应原件 → 读守护进程入口、脚本、调用关系和历史真机记录。不是从 APK 名、Cargo 目录数、文件后缀或进程名猜。V 中 11/11 常规入口与清单中替换 SHA 一致，11/11 备份与 O 原入口逐字节相同；另核对 dnsmasq init/ACL 及两份备份、12 项平台配置/链接、1 项模块覆盖。备份包含 9 个 ELF、2 个脚本和上述 2 项集成文件。保留 [C 恢复路径](../../RUNBOOK_AX3000T_RECOVERY.md)。制品的 `flashed:false` 不是运行时探针；[发布验收](../../releases/v0.4.1.md)另有 11 个入口生效、保留配置升级的记录。CLI 不是常驻进程；**此刻哪版在跑、加载哪些模块、覆盖层改了什么均未访问和断言**。

六个 SDK 入口（uci、reload_config、fw4、logd、uhttpd、rpcd）+ 四个 core 入口（procd、ubusd、netifd、odhcpd）+ 独立冻结的 dnsmasq。dnsmasq 的 [PGO 产品 pin](https://github.com/WenliangCao/owrt-rs/tree/ec224265325e0a8af81d5aa6f82cb2d35274b26c) 233 项输入逐一验 SHA，V 无差异；M 有 45 项不同（包括共用依赖）。不能沿用 v0.4.0 的旧冻结判断或拿当前源码的局部优化代替已发布数值。见 [逐路径差异](data/source-delta.json) 和 [冻结决策](../../decisions/0020-frozen-dnsmasq-stock-cargo.md)。

### 研究中途 #17、#18 合入后，什么变了？

开始时 main 为 [fc31d52b](https://github.com/WenliangCao/owrt-rs/tree/fc31d52b7e1cd81375a53bed5bc1b31dc8765db6)。#17 合入改变 147 个路径，[#18](https://github.com/WenliangCao/owrt-rs/pull/18) 再变 22 个（重叠 2 个）。按 M 重新清点：相对开始时共 167 个路径不同，98 个 .rs 修改、25 个新增，packaging/ 无变化。送审前 GitHub 最新正常发布仍是 2026-12-06 的 v0.4.1，不能由合入推断部署。

[#17 的源码阅读账](../engineering-rust.csv)覆盖的是[另一份树](../engineering-review.json)：以 SHA-256 逐文件复核，刚合入 #17 时 496 条中 488 条一致，8 条不同（6 个 netifd，加 odhcpd/dhcpv6.rs、rpcd/luci.rs），这 8 条与研究开始时的 main 一致。#18 改动了 11 个 .rs，到 M 是 **479 条一致，17 条不同**。具体路径见 [source-delta.json](data/source-delta.json)，不将静态阅读结论自动移植到不同对象。

- [#18 的状态机证据](../state-machines/README.md)涉及 procd 队列、实例、触发、netifd 协议回调及 HTTP 请求体等。空参数和 handler checkup 的边界修正不同于默认设备重连加速；下一轮要保留这些状态和失败次序，不能从 V 的行号直接动 M。
- R4/R6/P/S：上游事件脚本和设备清单没有被 #17 的 Rust 内部优化替代。M [netifd main.rs](https://github.com/WenliangCao/owrt-rs/blob/c44ebfd90907cc9168a7dfcb5eb016a98c281b8b/components/netifd/src/main.rs#L2890-L2960) 仍有双向成员查找和 Up/updated 门；[interface.rs](https://github.com/WenliangCao/owrt-rs/blob/c44ebfd90907cc9168a7dfcb5eb016a98c281b8b/components/netifd/src/interface.rs#L155) 已降低每次比较与状态格式化的成本，重测后再决定是否索引。N 的 netlink.rs 不在这次合入差异内。
- C/F/U/L/Y：M 已有 UCI 输出、摘要、fw4 设备集合、ubus 编解码/转发、HTTP/RPC、日志窗口/背压、DNS 缓存和 DHCP **服务端**文件处理改动，不能再算下一轮新收益。仍需验证的是提交次数、WAN 客户端事件、同轮页面请求、日志表示及端到端尾部。`data/transactions.csv`、`guest.csv` 等仍来自 V；从 M 做实现时必须补同版基准和组合回归。

### 送审基线与清点快照的差异

送审前再查到 [main f6c19c19](https://github.com/WenliangCao/owrt-rs/tree/f6c19c19ece0b4eebc8ec449cd8577e4cd4be943)，含 [#20 并发与所有权](../concurrency/README.md) 和 [#21 资源准入](../resource-bounds/README.md)。整树 1,148 个路径、496 个 .rs。相对 M 共 35 个路径变化，其中 21 个 .rs（19 个在 components/，另 2 个在工具中），没有 packaging/ 差异。`git diff --name-status c44ebfd90907cc9168a7dfcb5eb016a98c281b8b f6c19c19ece0b4eebc8ec449cd8577e4cd4be943` 可复核。下列源清单仍固定 M，**不是**把后来的 21 个文件说成相同状态，更不把它们回填到 V。

启动下一轮时另核对 [0031 的资源合同](../../decisions/0031-resource-admission.md)。U 需要考虑 HTTP 聚合、RPC 延后任务和 ubus 连接所有权，F/P 需要考虑 procd hotplug 准入，C 需要重测 UCI 文件和解析边界，Y 需要区分 DNS 诊断积压与实际查询。不要把已有队列限额、错误处理或回收机制再列为新收益，也不能按“少处理了请求”给优化记分。

## 清点结果与查表办法

|清单|分母和口径|如何判读|
|---|---|---|
|[image.csv](data/image.csv) · [totals.json](data/totals.json)|V 933 普通文件 + 218 链接，O 881 + 213；并集 1,153 = 同内容 1,074 + V 新 59 + 变 18 + V 缺 2|路径相对 `/`，比较字节或链接目标，不比较 mtime、权限、xattr、目录及设备结点。`immediate_edges` 是链接目标、ELF 的 DT_NEEDED、模块 depends、shell 的解释器/点入、或 ucode 的字面 import，不是运行时完整追踪。|
|[packages.csv](data/packages.csv)|读取 `/lib/apk/db/installed`：V 165、O 159，并集 166（O 独有 wpad-basic-mbedtls）；V 的 1,102 路径有登记，49 未登记|正依赖 token 504/504 找到候选 provider；保留原始约束和替换信息，不重跑求解器。按 APK 归属统计原始 B，非压缩占用。不能用构建输入列表代替。|
|[services.csv](data/services.csv) · [scripts.csv](data/scripts.csv)|28 个 init，26 个 S、11 个 K 链接；183 shell、60 ucode/模板、91 JS 的文件级索引|每行给出归类，脚本还列标记首次出现的行号，供追溯；含注释/死分支，不是调用次数。无匹配不证明无动态调用。|
|[builtins.csv](data/builtins.csv)|251 行 `modules.builtin`，另有 55 个独立 .ko（见 image）|前者其名虽以 .ko 结尾却是内建索引；family 是便于导航的连续区段，不是设备探测。都不能代替 `/proc/modules`、中断及硬件计数。|
|[sources.csv](data/sources.csv) · [rust-files.csv](data/rust-files.csv)|M 1,137 项、496 个 .rs；按最近 manifest 归类 438，另 58 个探针（40 dnsmasq、16 audit、2 其他工具）|17 个 Cargo 清单 = 11 产品 + 3 库 + fuzz、benchmark 和 owrt-tools；普通依赖按路径/外部分列。文件归属含测试，**不是**链接图、编译证明或逐函数签字。|

`rust-files.csv` 只列 M 中的路径，按同路径 Git blob 比较，不推断重命名。相对 V 的 473 个 `.rs`，M 有 **361 同内容、109 修改、26 新增**（共 496）；另有 3 个旧路径已删除，故不在表中。变化中的 `components/` 占 102 修改、9 新增，即上文的 111 个；其余 7 修改、17 新增都在 `tools/`，删除在 `docs/`（2）和 `tools/`（1）。相对研究起点 `fc31d52b` 是 373 同内容、98 修改、25 新增、0 删除。`engineering_csv_hash` 是另一项 SHA-256 核验，不代表相对 V 的变化。[独立逐路径校验和负控](reproduce.md#只核对源码分类)不需要镜像。

V 的 933 个普通文件按互斥规则：Rust 标准入口 11，其他可执行 ELF 58，动态库/插件 ELF 49，模块 55，shell 183，ucode/模板 60，JS 91，JSON 42，数据/其他 384。设置、词典、ACL、固件和索引不是待翻译的代码。另有 119 个链接指向 BusyBox；这是共享 applet，不是 119 份可删除二进制。未登记不等于可删（rc 链接、包索引等）。优先以 manifest 覆盖身份区分原包、标准入口、恢复件，而非按路径猜语言。

## 逐入口边界

“已替换”只表示该入口在 V 的约定范围由 Rust 实现，**不承诺所有上游功能等价**。混合栈见下表；[现状与合同入口](../../COMPONENTS.md)、[合同](../../contracts/)负责精确约束。未写明的 V 普通工具/库默认仍是上游实现或数据，不是项目的 Rust 替换。

|已替换入口|Rust 负责到哪里|仍在边界之外；下一步|
|---|---|---|
|`/sbin/procd`|PID 1 后半段、rcS、监管/respawn、触发、hotplug、system/service 对象|早期 `/sbin/init`、preinit、ujail、kmodloader、validate_data、脚本仍在。保留隔离和失败语义；只量触发重复。|
|`/sbin/ubusd`|对象、订阅、通知、排队、Unix socket、FD 转交|`/bin/ubus` CLI、libubus/ubox 和 C/ucode 调用者仍在。减少往返，不将服务合成一个进程。|
|`/sbin/netifd`|接口/设备状态、IP、netlink、proto-shell 监管、wireless 调度与 hotplug|udhcpc、odhcp6c、pppd、shell/ucode、wpad、内核未替换。优先 R6/R4/P；[proto-shell 合同](../../contracts/netifd-proto-shell.md)。|
|`/usr/sbin/odhcpd`|LAN RA、DHCPv6、控制与租约，复用 netifd 的 Netlink|不是 WAN odhcp6c；ND、转发表、设备生命周期由内核及 netifd 协作。优先 N。|
|`/usr/sbin/dnsmasq`|DNS 缓存/转发、上游健康、DHCPv4 服务和 relay 等冻结范围|不是 WAN udhcpc；1,407 行 init 和租约脚本、resolv 文件、进程监督仍存在。F/T 的候选是外侧重载和尾延迟，不另写服务器。|
|`/sbin/fw4`|配置读取、解析、生成、状态、reload 判别和查询（`fw3` 链接也走这里）|`nft` + libnftables/libnftnl/libmnl、内核原子提交和实际转发没换；原 ucode 模板供兼容/恢复。F 看入口前重复工作。|
|`/sbin/uci`|CLI 和组件内共享 UCI 库|C 的 libuci ABI、ucode 绑定、shell 中反复 exec 仍在；C/S 盯事务与持久化。|
|`/sbin/reload_config`|包变化检测、摘要、运行时基线与配置事件|`ucitrack` 和服务触发树仍在。不能消灭外部文件变化或把不同提交随意合并。|
|`/sbin/rpcd`|会话、ACL、UCI、文件、LuCI、iwinfo 等约定对象移入 Rust|原插件 .so 留存不表示 Rust daemon 在 dlopen 它们。外部操作和无线数据源仍在；U 先去请求而非重写插件。|
|`/usr/sbin/uhttpd`|HTTP、TLS、静态文件、CGI 调度、ubus 桥、背压|CGI 程序/ucode、LuCI、浏览器、客户端网络仍在。不能把 HTTPS 时延都算给 CGI。|
|`/sbin/logd`|收集、内存环、查询及跟随|logread、远端输出、文件后端配置与内核日志不是同一成本。L 先测真实占用。|

共享 Rust：`components/platform` 持有系统 ABI、进程/信号、文件和 IPC 适配；`components/ubus` 提供 blob、JSON、连接和事件接口；`components/uci` 同时提供库和程序；dnsmasq 独立平台层和产品构建边界保留。不是所有产品都链接所有库，依赖以 sources 表为准。11 个入口的 DT_NEEDED 均为空不表示移除了 C 运行时或所有原库。**直接 ELF 使用者**含恢复件，libubox 50、libubus 22、libjson-c 16、libuci 9、libnl-tiny 8、libucode 5；还有显式插件、脚本加载及包 ABI。只替换 ubus CLI 或 libuci 的一个消费者，不能进账整库。

## 从开机到每个包

1. **冷启**：原厂引导 → FIT 内核/设备树 → SPI NAND + UBI、SquashFS、UBIFS overlay → C init 和 `/etc/preinit`/`/lib/preinit/`（挂载、failsafe、熵、板级配置）→ procd、ubusd、rc。V `components/procd/src/rcs.rs:28–31,118,200` 区分启动串行与普通 rc 并行度 8；S 链接按字节序排，脚本返回不代表子服务已 ready。S00 sysfixtime/urngd → S10 boot/system → S11 sysctl → S12 log/rpcd → S19 dnsmasq/dropbear/firewall/wpad → S20 network → S25 packet_steering → S35 odhcpd → S50 cron/uhttpd → S80 ucitrack → S94 GPIO、S95 done、S96 LED → S98 owrt-s4/sysntpd → S99 bootcount、datapath、ubihealthd、urandom_seed。radius 无 S，umount 只有 K。用 DHCP 成功、双栈 DNS、客户端首个 HTTPS 以及最后一次断流衡量可用性，不能以 S95 代替。
2. **WAN**：UCI → netifd 启动协议脚本 → `proto_run_command` 注册受监管客户端 → 事件脚本（R4/R6）→ jshn 环境→JSON→ubus CLI→blob→ubusd→netifd → rtnetlink、resolver、接口通知、异步 hotplug。PPP 单独走 `proto/ppp.sh`、pppd + pppoe.so、PPP 内核、ppp-up/down/ppp6-up；不走 DHCPv4 常规分母。镜像只有 dhcp、dhcpv6、ppp 三个外部 proto 文件；脚本中出现 MAP、DS-Lite、6rd 或 464XLAT 名称不代表插件已安装、主线支持或可以删回退。
3. **配置传播**：UCI staging/commit 和 reload 是两个动作。reload_config → config.change → procd/ucitrack 的订阅、定时器及服务命令；无线、network、dhcp、odhcpd 可形成多跳。接口变化还可能独立触发相同服务。`/etc/hotplug.d/iface/00-netstate`、`20-firewall` 与 `/etc/init.d/packet_steering` 不共用一条“一事件必刷新”规则。见[事件判定](evidence.md#events)。
4. **LAN / 控制面**：客户端 DHCPv4 → dnsmasq → lease 文件、名称发布和脚本；DHCPv6/RA → odhcpd → 租约、netlink、更新文件。DNS 命中走本地，未命中受上游 RTT/重试影响。LuCI JS → HTTP/TLS → CGI 或 JSON-RPC → ACL/ubus → rpcd/procd/netifd 等；另有日志订阅、无线扫描、配置写入、升级。管理页轮询是客户端负载，不是设备的固定空闲税。
5. **无线**：热插拔校准/探测、UCI、netifd + wireless 脚本、hostap ucode、wpad 多调用映像（hostapd 与 wpa_supplicant 各进程/可能各带 ujail）→ nl80211/cfg80211/mac80211 → mt76、mt7915e 与固件。管理帧可唤醒主机；数据卸载正常并不消除管理负载。V 只覆盖 `mt76.ko`（910 滞留 A-MSDU 修复），`mt7915e.ko` 与 O 一致；不要把过往 900、D 的 911 或另一个内核源 pin 当成交付件。
6. **数据面**：LAN 交换可在 AN8855 完成；经 CPU 的首包、例外和本地流量走 mtk_eth/mt76、NAPI、bridge/VLAN、路由、nftables/conntrack/NAT、队列及驱动。合格转发流建立后可走 flowtable/PPE，无线还涉及 WED；不是每个包依次走所有层。fw4 生成规则而非逐包执行，ubus 不在快速路径。单测 DNS、Wi-Fi↔有线、WAN NAT、公网和本机终结连接不可互代。参见 Linux 6.12 [flowtable](https://docs.kernel.org/6.12/networking/nf_flowtable.html)、[NAPI](https://docs.kernel.org/6.12/networking/napi.html) 和[本机通路](../../platform/mt7981b/hardware-engines-and-datapath.md)。

## 余下组件处置账

下表覆盖 packages 里的 **23 个 lane、165 个 V 包**，一包一类，按调用路径再关联候选。计数不表示一包一进程。脚本的 scope 另列：R4/6、S/P、C、F、L、U、W+A 是调查边界，不是整组替代；recovery 不移除，PPP 按启用计，lifecycle 包括早启/默认迁移/升级，service 是其余服务或事件入口，management 是其他管理/UI，support 是共用函数与按需工具。完整成员和字节由上述 CSV 定位。

|lane（V 包数）|逐类检查和保留理由|
|---|---|
|base 6、boot 3|base-files、BusyBox/ash、ubox、熵及 seed、早期 init、ujail/seccomp、udevtrigger、kmodloader。内置 applet、登录、failsafe、权限隔离不是可剪的常驻热点；削减调用者，不复制一棵 Rust coreutils。|
|bus 7、cfg 4、libs 5|libubox/ubus、blobmsg/json_script、udebug、uci、jsonfilter、jshn、musl、libgcc、zlib、json-c、libucode。R4/R6 让最热链不再需要文本往返；保留通用 CLI、C ABI 和冷路径。|
|product 1|owrt-control-plane 含标准入口、恢复与集成。保留回滚边界；按 B 验证链接与尺寸，不给共享代码预记收益。|
|wan 2、ppp 6|netifd、odhcp6c，pppd/PPPoE、slhc/ppp 模块。先改 R6/R4 事件生产；不改租约计时器/认证，PPP 需要实际链路重协商归因。|
|names 2、log 1|dnsmasq/odhcpd 集成，logd/logread 控制。先查生成配置和日志内存，不重复开发 daemon。|
|forward 5、netfilter 13|firewall4、nftables-json、jansson、mnl/nftnl、nfnetlink、defrag、ct、nat、flowtable、nft 表达式/拒绝/配额。保留内核与 libnftables 原子事务；F 针对重复触发，T 计流和排队。|
|radio 7、rf 9|固件、mac80211、cfg80211、mt76、wpad-mbedtls、wifi-scripts、iw/iwinfo、ethtool、libnl-tiny、regdb。W 避免源头工作，A 按需启动，S/P 去多余重配。保留协议、校准、区域与认证栈。|
|board 8、kcrypto 24|板级/GPIO、kernel、CRC、加密模块、EIP197 固件。以板型和真实消费者约束；K 仅针对确认闲置的加速实例，不替换密码学实现。|
|rpc 7、web 5、ui 19、vm 12|rpcd 插件、uhttpd-mod-ubus、cgi-io、liblucihttp、JS/模板/i18n、ucode 的 fs/rtnl/nl80211/ubus/uci/uloop/uclient 等。U 在同一发起轮合并；恢复件、运行时 VM 和升级页保留。|
|crypto 5、update 7、flash 7|Dropbear、px5g、mbedTLS/证书、uclient、apk、owut、usign、FIT 校验、fwtool、fstools、MTD/UBI、引导环境。交互/维护/首启为主，保留可信升级、恢复、闪存健康；无持续 CPU 证据，不能拿偶发峰值当全天收益。|

**缺口有边界**：设备运行期的 cron/额外安装包、短命任务、动态对象、模块活动、专用硬件内部队列、实际 PSS 和坏块/写放大没有从 ROM 推断。镜像未见 netmon 或 WireGuard 插件，故不以二者为基线。需要[独立采样](field.md)才能翻转处置；若版本变动，先重建清单和接线，再迁移排名。
