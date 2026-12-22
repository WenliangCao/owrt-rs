# AX3000T · OpenWrt 25.12.7 迁移与验收账本

**这是候选版，不是发布公告。** 范围是原厂分区的 Xiaomi AX3000T / MT7981B；不访问或刷写路由器。仓库已有 v0.6.0 真机记录来自 25.12.6，不是本候选的运行记录。

## 当前候选：审核修订与重验

[审核响应、两次完整构建、四套系统重验及本轮性能数据](openwrt-25.12.7-evidence/reviewed-products.md)。精确生产 SHA `4ce49d66` 的两份 18,872,608 B sysupgrade 逐字节相同，SHA-256 `37adf55e0cb377bfd5c5f40d2501a3abe45265477df6f0da929ff8eaf05479b8`。正式四方验收再次成功；没有板上性能、冷启动或掉电验证结论。

## 首次候选的整机证据（65dc7174）

[四套完整系统最终报告与实测表](openwrt-25.12.7-evidence/final-products.md)。独立 A/B 从零编译的 18,872,608 字节 sysupgrade 全部相同，SHA-256 `bfb228c3d0d1526164ee0641fc03d2010fdf695327aba0872869332218d04505`；比迁移前精确 main 增加 51,200 字节。所有 24 个原版 LuCI feed 包、22 个 ELF/Wasm 及 8 份原始收据一致。四套整机虚拟启动、配置自动传播、双栈续租维持既有 TCP、测试模式兼容性与合成配置恢复通过。此结果不等于真机验证；没有硬件性能提升结论。以下保留早期实验、反例、边界及判断依据。

## 复现输入

| 输入 | 25.12.6 / 旧版 | 25.12.7 / 新版 |
|---|---|---|
| OpenWrt 发布标签（剥离 tag 后） | `64900e756efa667774214f9c6b17c113222e01f7` | `9b2171e9c4934faed2e074f9075c26686b55b505` |
| 目标内核与无线 backports | Linux 6.12.112；6.18.55 | Linux 6.12.122；6.18.67 |
| 根文件系统 | 159 个正式包 | 159 个正式包；112 个版本变化，54 项依赖声明变化 |
| 官方 sysupgrade / FIT / SquashFS (B) | 9,410,848 / 4,351,800 / 5,054,464 | 9,462,048 / 4,369,736 / 5,080,064 |
| 官方 sysupgrade SHA-256 | `286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043` | `1d09340f9311d2b689733c04cb917d8e4934a4ff0dc40f24ed99f4a6e9d30f1a` |

分支基于 `1f4266b270a38d71bd28ef2a438f5fc5514404e8`。同时保留两个尺度：上表是官方 C 对照；项目此前**已发布**的 v0.6.0 镜像为 18,667,808 B（FIT 4,374,316；SquashFS 14,284,800），SHA-256 `3cfca10ee024f20bf0df16afa7722fe8f3f0ff33a25bdf97e79985e64d47b99c`。v0.6.0 与迁移前最新 main 不是同一个源码提交，不能把两者测量差额归因于本 PR。

[输入账本](../../manifests/ax3000t-stock-openwrt-25.12.7)：`source.tsv` 以完整 Git blob 和路径覆盖 OpenWrt 1,353 项变化（不折叠重命名）；`linux.tsv.gz` 比较两份正式 tar 的文件内容、链接及模式，5,341 项；`backports.tsv` 2,879→2,881 文件，221 个路径变化；`projects.tsv.gz` 覆盖五个 feed 的全部路径变化（439/1,364/22/2/0）及 odhcpd、libubox、uhttpd、ucode、iwinfo、owut，共 1,887 项。zlib 两份经过发布 SHA 检查的完整源码包共有 254 个路径变化，并另行将旧版 4 个补丁全部应用后对照实际 ARM 构建选项。`packages.tsv` 是完整包清单，不是部分 release notes。`dnsmasq-patched.tsv` 是应用各版 OpenWrt 补丁后，真实 2.93 源树的 13 个不同源文件。`firmware.tsv` 记录两个官方根中全部 7 个无线/卸载/监管数据文件的字节数和双 SHA。**列出路径并不等于给每行代码的功能作了证明。**

生成和检查的入口位于 [qualification](../../tools/release/25.12.7)。`inventory.py` 拒绝非官方数据库；`source-ledger.py {linux,backports,projects,zlib} INPUT LEDGER --check` 复查快照，对 git 项目使用完整 SHA，对 tar 包先核验原始 SHA 再逐成员比较。五个 feed 的 SHA 同时受正式 `feeds.conf.default` 和源码构建脚本约束，不跟踪浮动分支。25.12.7 发行标识 `r33553-be3d18fc70`、epoch `1797698925` 与 tag SHA 不是同一标识。

[平台内核实证：NAND、VLAN、交换机、GPIO](openwrt-25.12.7-evidence/platform-kernel.md) 从实际发布源码、板型 DTS 和 Rust FE 消费者追踪十份文件；保留原版底层实现与不适用硬件的理由分别列出。

## 原版同步与依赖闭包

隔离的原生 ARM CI 使用仓库现有入口 `make image VERSION=25.12.7`，提供新工作目录 `OWRT_25127_WORK`、冻结训练文件 `OWRT_PGO_PROFILE` 与 `OWRT_PGO_SHA256`。它从空目录完成七个编译目标，或逐项核实同一源码 SHA 的阶段收据，再组装、解包并重验实际 sysupgrade；显式旧版本继续走以前的配方。

从新发行树重新构建，不把已发布项目镜像解包覆盖到新根。保留产品的差异：完整 `wpad-mbedtls` 替代 `wpad-basic-mbedtls`，另选 ethtool 和四个既有简体中文翻译。最终两份全量镜像均由 164 个原版包与 1 个记录实际文件所有权的项目包构成。内核包由构建自动生成，不是可选 Kconfig 符号。核验器检查完整包集合、同名原包版本、wpad/hostapd 配对、各语言包对应的 LuCI 版本、模块唯一所有者和准确的 kernel ABI。官方 .7 根实际为 55 个 .ko 且全部由匹配 ABI 的原生 kmod 所有；定制内核不得混装官方 ABI 的模块。

[第一次完整源码根的真实失败](https://github.com/WenliangCao/owrt-rs/actions/runs/50803708714/job/156783986915)：七个原生构建目标和项目 Rust 用户态编译结束，解包发现四个简中包都不在安装数据库，严格校验阻止了镜像成为候选。发行 `luci.mk` 将这四个包设为隐藏，`LUCI_LANG_zh_Hans` 决定 `zh-cn` 包是否真的进入配置；只给每个包写 `=y` 会被正式 `make defconfig` 消掉。配方现在同时选择该语言并在真实标准化后逐项检查全部请求；四包少一个或多装其他语言都拒绝。保留真实 APK 版本、依赖和所有权核对，不从滚动镜像临时下载包绕过它。 [真正发行 Kconfig 的正反对照](https://github.com/WenliangCao/owrt-rs/actions/runs/50836078494/job/156895600278)：在同一正式源码及同一组包上，只关闭该语言就从 4/4 退回 0/4；修复后 164 个请求选择全部被保留，只启用了这四个简中域。验证包本身和整镜像仍由完整重建负责。

新账本 `package-contracts.tsv` 还按实际安装的包逐个匹配架构、完整依赖及虚拟提供者，只允许定制 kernel 的精确版本令牌与官方不同。2026-12-21 查到同名 .7 公共镜像站的 LuCI 中文包已是 26.354.63118~5387366，而该版正式固件内的 LuCI 为 26.351.65177~4574ce5；不能用前者凑齐产品包数。四个翻译从发行 feed 锁定点重新生成；原版配方登记未带版本的 `libc <对应 app>` 及各自的 `-any` 提供者。另行检查各翻译实际安装版本与其 app 和 luci-base 完全相同，不伪造 `=` 依赖。继承旧组合包实际登记的八项拆分组件互斥依赖，防止 APK 把旧版独立实现与新组合包叠装。

主要变化包括 BusyBox 1.37.0-r6→r8、Dropbear 2025.89-r3→2026.95-r2、wpad/hostapd 同上游提交 r6→r11、dnsmasq 2.93-r1→r6、libubox/ucode/odhcpd/owut 的新源码版本、iw 依赖的内核无线栈和 6.12.122 内核模块。主产品继续使用 Rust 守护程序，保留的原生文件必须来自同一 .7 构建。真实的两个官方镜像里，7 个已装硬件/监管文件每个都逐字节相同，即使 linux-firmware 的来源已变为 20261019-r3；不要把来源更新写成 MT7981 固件内容升级，更不能写成无线性能提升。

对压缩前后读回的文件还检查用户态 ELF 图：这是从 ELF program headers 读取解释器、DT_NEEDED 及库搜索路径，即便发布时移除了 section headers 也能工作；绝对符号链接只按固件根解析。正式 .7 根含 106 个不重复的 AArch64 可执行/动态对象，57 个带解释器，370 条直接 NEEDED 引用均可解析；已发布 v0.6.0 为 128 / 58 / 372。该静态检查不能独立证明导出符号语义或 IPC；此次最终完整固件读回 **131 个不同对象 / 61 个带解释器 / 382 条直接依赖**；[逐文件核对](openwrt-25.12.7-evidence/installed-paths.md)。设备树在适配前验证官方 DTB，完成后从真实 FIT 提取、精确匹配项目已发布的 AN8855 DTB，另验所选交换机和分区没有变化。两种哈希不能互换；详见[逐项结果](openwrt-25.12.7-evidence/firmware-receipts.md)。

## Rust 组件的取舍

| 组件 | 校对后的决策 |
|---|---|
| WED | 两个实际 patched Linux + mt76 树对照；重做 WED/FE 挂接补丁以遵守 .7 的 NAPI/注册次序。修正已分配接收 ring 的复位范围、v3 成对描述符、v2 保留缓冲寄存器、仅 RX1 配置下 WDMA 的 TX0 分配/错误传播。既有 Rust 失败回滚和所有者清理保留。不是调小 ring 换取未经测量的「加速」。|
| FE 搭配原版 WED | [.7 首轮完整 FE 重放](https://github.com/WenliangCao/owrt-rs/actions/runs/50810438260/job/156807049183) 中，IRQ、TX/RX 和 4,625 个 MDIO/调度/时钟轨迹均过，**原版 WED 初始化链接测试失败**。根因是旧 FE 适配补丁有仅凭行号的插入；尽管零 fuzz、hash 稳定，新 WED 文件行数变化仍把语句放错位置。对三个适配阶段以已验证的 .6 结果与 .7 原版做双向三方移植，要求两种顺序字节相同，再生成有上下文的独立 .7 补丁并重新锁定中间产物。[修复后在 06235dc8 重放](https://github.com/WenliangCao/owrt-rs/actions/runs/50811855446/job/156812588031)：完整 FE 成功，stock WED 挂接与有序挂接两个分支均通过；最终世代的 detach、晚到释放、重新绑定和仅一次 disable 也通过。原版 WED 可选而非产品默认，但不能留下坏的回退路径。|
| PPE | 上游两个关键更新：清除未更新的子项而非父项；冲突时只清除指定硬件槽。Rust 的子项按实际槽和已记录所有者清除（`flow.rs`），不照搬 C 链表算法。重新锁定 stock/WED 下 TC 输入、C 兼容中间产物；正式构建中 .ko 必须来自同一个 kernel ABI。|
| Frame Engine / mt76 / mac80211 | .7 把 NAPI 加入提前到 netdev 注册前，并在失败时配对撤销；Rust 保留已有次序。新 mt7915 0300 是真正的 WLAN 驱动状态变更：迁移站点改变接收 WTBL 选择，移除或失败时恢复旧条目。它属于未重写的 mt76，走完整新 patchset；不能用补丁成功套用证明漫游。AX3000T 实际 DTB 的两个官方提取结果相同，不能由此推出驱动行为不变。|
| init / netifd / 无线 | 去掉空旧 bridge 的 ifname 时要保留显式 device。重新固定 59 个脚本中变化的 2 个，拒绝脚本名相同但内容漂移。在 .7 份无线设备 JSON、mac80211 驱动脚本和 ucode helper 必须成套匹配；不混合接受 .6 与 .7 指纹。AX3000T 路径按实际 sysfs 的 macaddress 定位 PHY、区分显式 0 dBm 与 auto、跳过未变的天线设置，对固定频率和 40 MHz 模式遵循新接口。别的硬件上的 EHT/6 GHz 先交给完整新原版 handler，不能一半 Rust、一半脚本地调无线电。|
| procd / ubus / rpcd / logd | 对齐原版内核事件来源与完整消息边界、传递 hotplug 环境的类型/名称及 ASYNC 控制，保留的是 procd 自身的继承环境；调用方只获得明确允许的变量，不保留其余输入。libubox 的具名 blob 变更在 Rust 中已有 extended 标志判断；不另造 ABI。ubus、rpcd、logd 没有因源码清单就修改其协议；应由真正的 C/Rust 服务交叉发包验证。|
| uhttpd / CGI / LuCI | 与原版 `-W`、服务初始化参数配套，同时保留全局限制；活动的不同客户端不会因首个限流者永久饥饿。解析标准 chunk 扩展。JSON-RPC list 先整体验证最多 512 个对象路径，重复路径先后顺序不变、只查一次，输出字节/条数限制另算。LuCI 使用新的发行资源版本与对应数据，原版页面与翻译继续来自同一 feed。实际安装的 LuCI 模块里，去掉翻译，仅无线编辑器、rpcd 特性列表和 Bootstrap CSS 三个源路径变化：在 mac80211、5 GHz、自动选频同时成立时显示 acs_exclude_dfs；浏览器和服务器验证都读同一 channel。rpcd 的 odhcpd 无输出时不再把字段写死为 false，多行特性表合并，负特性仍按原语义。CSS 从原版资源直接同步；页面能加载不代表板上 LuCI 快取与配置回滚已验证。|
| iwinfo / 无线扫描 | 仅换 C 库不够：rpcd-rs 有独立的 nl80211 后端。共享信息元素迭代器只接收完整字段；HE/EHT 能力按 .7 的小端语义解读；保留最先收到的 323 个合法 BSS，仍消耗完整 netlink dump，按需申请空间。323 是正式 ARM C 结构的 76 字节 × 323 落在 24 KiB 公开缓冲区的结果，不是 Rust 的内部结构大小。额外设备名随官方 iwinfo 数据更新。新增公开头 ABI 和 400 个正常 BSS 输入的 CI 检查，不能代替真实扫台。|
| zlib / owut / wpad | zlib 1.3.2-r2 退出旧的 ARMv8 CMake 选择器与下游 inflate 路径，不能因版本新就断言更快。旧 v0.6.0 与 .6 官方 libz 文件相同；用实际安装的 libz 交叉编码/解码同一正常数据流、记录计时，不能代替 AX3000T。owut 以明确的 append/replace/disable 区分附加源与发行源，跟随原版更新，不调用实际升级。完整 wpad 的 BSS 解绑先取消其自身计时器，正常测量上报按所有者和 token 路由；Rust 管理面没有接替关联/漫游的状态机，保留这套原版行为。|
| DNS / DHCPv4 | 旧 Rust 租约通知原样读取 option 12；.7 的原版使用已校验名称、优先 option 81，固定名称场景保留原域，否则取短名。Rust 改用同一决策。主机名规则只在完整标签处匹配，显式通配除外。旧 C 的 SIGHUP 遍历可重用 nameblock 与 Rust 的独立配置世代/索引不是同一结构；不照搬链表，不宣称同等性能。TFTP 的缓存补丁消除全局上次 transfer 指针；Rust 读取使用活动 transfer 的文件和偏移。此处比较不是对完整转发、DNSSEC、TFTP 功能的笼统覆盖。|
| odhcpd / odhcp6c / udhcpc | odhcpd 的 NA/PD 子项在 Rust 已按父类型、长度区分，路由与租约生命周期不套用 C 链表。NDP/relay/hybrid、odhcpd DHCPv4、reconfigure 在现有 Rust 配置边界未实现或不宣告。Rust 默认对不支持的模式按原有合同显式拒绝，**不会自动切换**。保留的 .7 官方 odhcpd-ipv6only 提供它实际编译的 IPv6 功能，本身也不是 DHCPv4 服务器；备份 C 文件不等于这些模式在当前默认运行。BusyBox DHCP 头部和 Rust 先检查长度的 Packet 读取没有同一指针路径。WAN DHCP 两个事件脚本继续与实际首行、参数和 ubus 契约配对。|
| 其余已有实现 | uclient 的读窗口已是 16 KiB；按原版更新底层 TLS 库，不据此宣称性能有提升。UCI/validate、fw4、fstools、fwtool、ujail、entropy、system/init、reload-config、platform 继续原有业务路径，其原版依赖/备份来自同一新根。这里不是声明它们均已完成真机测试，也不因更换上游发布号而重写未变接口。|

### 审核补遗：构建入口

普通 main 提交不再自动触发迁移期 ARM 控制、旧基线、包选择、分阶段测试、WAN 或单独训练；这些入口仍保留手动运行。完整固件的双构建以实际更新的冻结 PGO 输入或手动启动，不读取过时标记。四成品对照可用显式 run ID 和源码 SHA 手动触发，工作分支也可提交一份真实收据；不把分支名当产物身份。原有资料暂留，未打新 tag、未删除文件；如另行退役，按 AGENTS.md 先创建索引可取回的归档标签。

### 审核补遗：产品契约与范围

[36 项 dnsmasq 补丁逐项处置](openwrt-25.12.7-evidence/dnsmasq-patches.md) 区分原版已带修复、Rust 已覆盖、不适用、有意保留与审核后实现。procd 现整体拒绝含非字符串的 hotplug env 数组，普通 `ASYNC=0` 仍返回“不支持”。HTTP 的负数 `-W` 回到自动限制，0 仍明确关闭该限制。

新源码走既有 .6 构建入口时，**共用 Rust 程序不冻结成历史 .6 字节**。该行为包括 VHT40+/EHT40+ 映射、uhttpd 初始化在 EC 默认使用 P-384、procd hotplug 白名单及上面的兼容修复；本 PR 不改已发布 .6，也不因此声称用这份新源码从头重建的 .6 行为已通过整机验收。Rust 天线设置在物理 PHY 变化时也会重新应用，即使天线位掩码没变，这是让新目标 PHY 收到既有设置的范围差别，不是“与上游只比掩码完全相同”。

## 历史阶段验收与反例（最终结果见本文开头）

1. [只读权限的原生 ARM 驱动验收](https://github.com/WenliangCao/owrt-rs/actions/runs/50801872666/job/156777761598)：71 次 C/Rust DMA 状态转换、437 个 MMIO 事件、185,540,608 个描述符字节、4,687 个失败场景、256 轮 RX 复位；1,087 组停机/复位、1,029 组槽位、288 种启动输入/918,680 个事件。四套 WED×PPE/FE 源码预映像另行独立检查。软件 trace 不会测得 DMA 总线、真实 IRQ、尾延迟或掉电恢复。
2. [ARM 真实进程比较](https://github.com/WenliangCao/owrt-rs/actions/runs/50805800968/job/156791235365)，`b97a99b9`：正式 .7 根、正式 v0.6.0 根和「仅替换两个程序的 .7 根」三者交叉，9/9 组 ubus 客户端/服务端通过；108 次 UCI 命令查得相同的预期值。平衡六种执行顺序，每组 n=18，中位如下。这里的候选**不是完整新固件**，包含 chroot 和进程启动，不是板上微基准，也不是升级因果证据。

   | UCI 配置段数 | .7 原版 | v0.6.0 | 两程序候选 |
   |---|---:|---:|---:|
   | 128，墙钟 ms / CPU µs | 1.358 / 1179 | 1.056 / 873 | 1.056 / 897 |
   | 1,024，墙钟 ms / CPU µs | 4.166 / 4018 | 2.659 / 2524 | 1.853 / 1703 |

   最大 RSS 含启动器，三者分别显示同一数值（13,588 / 13,844 KiB），**不**可用来比较守护进程内存。仅这一组测量，不选「最快」实现。[增加迁移前 main 控制的重复测量](https://github.com/WenliangCao/owrt-rs/actions/runs/50808303131/job/156799651471)：从 1f4266b2 单独编译 UCI/ubusd 并置入 v0.6.0 的独立副本，记录 ELF SHA。16/16 IPC 组合、576 次 UCI 查询，24 种执行顺序，每组 n=72。128 段：.7 原版/v0.6.0/迁移前两程序/候选两程序分别 **1.370 / 1.055 / 1.060 / 1.061 ms**；1,024 段 **4.369 / 2.813 / 2.044 / 2.051 ms**。最新 main 控制与候选接近；不能将旧 v0.6.0 到候选的差异归功于本次迁移。
3. [完整源码构建配置](../../.github/workflows/firmware-25-12-7.yml)：两个相互独立的干净 ARM runner 构建，必须是同一 head、同一 epoch，重建所有原版包及 Rust/Wasm/PGO 产品，使用真实 APK 安装、更换所有权并回读打包的 sysupgrade。DNS PGO 是计时工作负载产生的输入而非确定性函数：单独的原生 ARM 作业训练并记录 profile SHA，两套独立编译器必须各自验证并使用这一份精确输入（绝不共享构建产物或缓存）。重训不能保证得到同一份 profile，不等于相同输入复建。构建结束后从真实 Kbuild 的 .o.cmd 归档读出源码与头文件依赖，与 5,341 个 Linux 路径求交；「没在这次编译中见到」不等于代码无关，编译也不等于板上加载。独立比较内核/包清单、所有者和整个最终镜像字节，不能用文件名或单次编译代替。发布工作流和已发布 .6 标签不动；本流程不签发正式发行物、不上传发布、不自动合并。审核后使用手动入口或工作分支上真正更新冻结的 PGO 输入来重建；旧 `qualification-run` 只留下历史，不再触发。
4. 新版 VM 试验使用独立的正式 .7 armsr 通用 ARM64 kernel，完整的各自用户态加一个末尾的 rc.d 观察脚本，测试归档**排除 Filogic .ko**（两个不同目标的模块 ABI 不可互换）；启动 /sbin/init，核对 PID 1，读 UCI，并调用真实 system/service/network 对象。无网卡、无硬盘，更没有 Filogic 外设；旧/新根均用同一通用 kernel 不代表通过可写 UBI、配置迁移或 AX3000T 启动。第一次使用未压缩 cpio 已实证通用内核执行 /sbin/init；若误把 Filogic .ko 放入通用内核，连官方 .7 根的 cfg80211 都会卡死。修正后上列 349c00bc CI 中**三个根均进入真实 PID 1，达到末尾 rc.d 并通过 IPC 判据**。两程序混合根不是最终固件，因此还另设运行真实匹配 kernel/root 的 VM 与成品验证门槛。首轮匹配镜像在 210 秒内没有看到 v0.6.0 收据。后续查明是观察器消息优先级低于产品控制台阈值而被过滤（见下方更正），不代表产品未完成启动。

v0.6.0 到迁移前 main 还包含 26 个提交、82 个文件，PPE 也有变化。除上述两程序快检，[精确旧 main 的独立清洁构建、组装与回读已通过](https://github.com/WenliangCao/owrt-rs/actions/runs/50810429569/job/156806853855)，包括旧主线专属的 WED/PPE/FE 和用户态，不借用 v0.6.0 的 kernel。旧 main 整份固件 18,821,408 B，SHA-256 `59d30574ee16205096d4563d6babfd74841c0db0f7fd494cb892b9c5e5fd767e`，根 `d9352fd9ed2b6a74510807eaa8fa014d71c82c8cd1470f95d38e25c1860cd37d`；比已发布 v0.6.0 大 153,600 B，这不是 .7 升级带来的增长。运行证据与仅成功构建分开计数。

**同板门槛仍须逐项取证。** 软件双构建和四套成品的运行结果已在页首列明，不代填同板吞吐、尾延迟、CPU/RSS、长稳或性能改进。虚拟机卡住必须报告在何阶段，不把临时改变的测试环境描述成板上缺陷。真机只供设备拥有者另行决定：先备份并确认可恢复，再在非日用环境以同板/同配置、固定温度和 S4 状态测试 2.4/5 GHz 关联/漫游、DHCP/DNS/规则重载、断链/重连、同端口有线与 Wi-Fi 流量、PPE/WED 计数和资源峰值；用原版、迁移前 main、候选记录原始数据和样本数。没有授权不执行这些步骤。

### 发布内核 ABI 与产品入口的额外验收

- [6.12.122 原版 WED 后端的 FE 绑定/退出与包描述符差分已通过](https://github.com/WenliangCao/owrt-rs/actions/runs/50811855446/job/156812588031)：独立于默认 Rust WED 构建。真实代码既能编译，绑定世代的 detach/late-release 等有方向的行为检查也通过；不是板上测量。
- 在 target SDK 实际编译 PPE C、Rust 双实现的外置测试模块，仅在已校验的 .7 Filogic 内核/断网无磁盘 ARM 虚拟机加载。资格门以 192 条正常路由/桥接规则的完整描述符、统计和销毁，与四路同时学习的桥流为比较对象，不把模拟 MMIO 或本机耗时写成硬件测速。
- 全产品常用入口是 `make image VERSION=25.12.7`；在隔离原生 ARM CI 指定 `OWRT_25127_WORK` 即可。源码带有真实合成流量训练计数的冻结副本；也可显式提供 `OWRT_PGO_PROFILE` 与 `OWRT_PGO_SHA256`，但必须与冻结数据逐字节相同。原 .6 的无参数入口保留，旧工作的结果不冒充此入口。两个干净源构建均须经过这个入口。
- [正式三组匹配启动](https://github.com/WenliangCao/owrt-rs/actions/runs/50819134934/job/156837975775)：正式 .7、已发布 v0.6.0 和明确只换了两个程序的 .7 控制组，各自的匹配内核、完整模块和对应根均在无网卡 RAM 客户机达到了 late rcS 以及 system/service/network IPC（3/3）。不能将第三个对照混作完整新固件，更不等于验证了 AX3000T 真机。

### 原版应用与发行信任库：按真正安装内容核对

[原版应用双版本索引及可复查脚本](openwrt-25.12.7-evidence/)：BusyBox 1.37.0 两端同一官方源包，两版分别应用 16/30 个发行补丁；2,882 个路径中 19 个实际变化。两个正式 SquashFS 中的 BusyBox 都为 421,909 B；长度相同不等于代码没变。Dropbear 从完整 2025.89 到 2026.95，旧版 17 个、新版 8 个发行补丁；两棵真正打过补丁的树 961→967 个路径，其中 96 个有差异。成品 SSH 服务程序 213,987→238,867 B。发行的 S19 服务入口不改；新版会话用方括号区分 IPv6 地址和端口，继续使用原版程序，不在 Rust 编造第二套 SSH 状态机。这里只核对源码/普通服务集成，不评价密码算法。PPP 包版本变化来自可选 PPTP 配置的更新；实际原厂 AX3000T 两个根均未安装该选项文件，不能当作此机型默认 PPPoE 数据面变化。

两版设备上实际安装的系统 CA bundle 为 181,603→178,673 B，121→118 个互不重复的公开证书；按 DER 身份新增 0、删除 3。新链接仍指向 `/etc/ssl/certs/ca-certificates.crt`，Rust uclient 没有内嵌旧证书清单，默认枚举系统目录的 .crt。信任输入更换不等于所有外部站点互操作已经验证。

[正式 .7 / 已发布 v0.6.0 的实际 WAN 用户态对照](https://github.com/WenliangCao/owrt-rs/actions/runs/50815329442)：两组都使用产品自身 netifd、DHCP 客户端、事件脚本、ubus、BusyBox DNS 查询和 fw4；各观察到 2 次正式 DHCP ACK。初次与续租后 A/AAAA 均正确，同一条 TCP 连接在续租后继续读写；实际 fw4 规则都引用了该 WAN 接口。两份 root 都在各自隔离的客户端/对端网络空间，绝不触及真实 WAN。采用宿主通用 ARM 内核，不表示 Filogic 转发、IPv6 PD、真实速率或冷启动已验证。本阶段之后，同一门槛也已覆盖迁移前 main 和新产品（见页首最终报告）。

### 已知旧版行为与当前资格界线

- [真实 Filogic SDK 与 6.12.122 正式内核](https://github.com/WenliangCao/owrt-rs/actions/runs/50816445696/job/156829317693)：在原版打补丁的 C 与 Rust 代码组成的同一外置测试模块内，192 个正常转发用例与同一 bridge 的 4 路同时学习流均通过，模块成功卸载，客户机关机。首次测试曾把 IPv6 流错配到 IPv4 规则，原版 C 正确拒绝；修正测试输入的地址族，未改生产驱动来迎合测试。
- [早期使用旧观察器的记录](https://github.com/WenliangCao/owrt-rs/actions/runs/50815953179/job/156825870055)：当时最后可见的是 procd/S10boot/模块及部分 ubus 对象。下方的重测证明这仅是观察盲区。正式门槛要求三组匹配启动成功，不设历史例外；任一实际候选超时、模块错误或服务缺失均不能通过。预先归档的 `unqualified-source-image` 不是发布或复现证据。
- [常规 HTTPS 的真实反例](https://github.com/WenliangCao/owrt-rs/actions/runs/50816438009)：同一正常 PEM 输入，正式 .7 能完成受信 GET，旧 Rust uhttpd 启动时不能解析 PEM 私钥。Rust 现沿用 rustls 自带的 PEM 证书链与密钥读取接口，同时保留原版 px5g DER 路径和既有协议/校验设置。用实际安装的客户端和服务器检查 DER 与 PEM 链，PEM 链必须由服务端发送中间证书；切勿把旧版的已知缺口说成通过。
- [操作人同板验收单](openwrt-25.12.7-evidence/board-handoff.md)：记录条件、指标、原始结果和停止准则，不要求现在动设备。没有该 PR 的同板数据。

[修复后 ARM 原生对照](https://github.com/WenliangCao/owrt-rs/actions/runs/50817550596)：官方 .7 与临时换上真实候选 uhttpd/uclient-fetch 的 .7 根均使用正常验证条件，对 DER 和含中间证书的 PEM 链成功返回相同 57 字节。已发布 v0.6.0 的 DER 成功，PEM 的历史拒绝被单列为“不支持”，不算通过；新候选不允许使用该历史结果。这一成对替换验证的是服务/客户端契约，并非新成品或真实硬件。


**旧版“启动超时”更正及重测：** [跟踪未改变行为的 S10](https://github.com/WenliangCao/owrt-rs/actions/runs/50817550556/job/156831378387) 明确看到全部 UCI 默认迁移和 reload 正常完成；后续沉默不是卡在这些步骤。源码确认 Linux 控制台在消息优先级数值大于等于 console_loglevel 时不输出，而项目 S10system 将等级设置为 4。仅给验收器的两条 printk 收据加上可见优先级（不改配置/固件/服务、不强行开启所有日志），[相同旧内核和完整根](https://github.com/WenliangCao/owrt-rs/actions/runs/50818573523/job/156834868957) 实测 console_loglevel=4，约 31.6 秒 guest 时钟后真实 PID1、末尾 rcS 和 system/service/network IPC 通过。此前 210 秒是**观测假阴性**，不是已确认的启动故障。正常匹配验收再次严格要求三个根逐一成功；任何一个实际失败都不能通过。上述秒数来自虚拟机，不是板上启动时间。

**WAN6 的「有地址」与「业务可用」：** [原版 .7](https://github.com/WenliangCao/owrt-rs/actions/runs/50820848680/job/156842707632) 和 [已发布 .6](https://github.com/WenliangCao/owrt-rs/actions/runs/50820848680/job/156842707618) 的安装用户态分别拿到真实 IA_NA 地址；初次 UBUS 已报告地址，但内核仍有 `tentative`，此时绑定 TCP 会得到 `EADDRNOTAVAIL`。不关闭/缩短 DAD，等待普通内核判定可用后，两组均实际完成 1 个 DHCPv6 RENEW、2 个 REPLY；同一 IPv6 TCP socket 在续租以后继续收发。每种产品各一次轨迹，UBUS 报地址至 DAD 可用分别为 1,977 / 1,216 ms，不是 RX、路由器或性能优劣结论。要与查 AAAA、IPv6 PD、DS-Lite、实物 WAN 分开。

**守护进程资源测量口径：** CLI 的 `wait4` 峰值包括启动器，不能代替 ubusd。独立探针按各产品轮换顺序启动全新真实 ubusd，用固定官方 .7 客户端预热，再做 64 次正常 IPC list；读取的只是这个子进程自身的 `smaps_rollup`（PSS/RSS/私有页）与 Linux `schedstat`（服务端实际占用 CPU 时间），记录每次原始计数及中位数。这不是整机 RAM、能耗或 MT7981 的速度。

[ubusd 实测首批](https://github.com/WenliangCao/owrt-rs/actions/runs/50822438476/job/156850771406)：每组四次新进程，各跑 64 个普通 IPC 查询。原版 .7／发布 v0.6.0／精确旧 main 两程序／候选两程序的 PSS 中位数分别为 912／500／554／556 KiB，服务端 CPU 48.7／59.4／48.4／52.4 微秒/次。后两枚 ubusd 的 SHA **完全相同**（`a4d4f0a51682aa971e3c4c0e230846ca05ad450dab01f2741e457c9b31cfab33`）；这约 4 微秒的差异不能归为升级速度变化。1,024 段 UCI 中位数两者都为 1.032 ms，各 72 个样本。

[实际九程序 WAN 混合集成](https://github.com/WenliangCao/owrt-rs/actions/runs/50823878206/job/156853212338)：真实 Rust netifd、两个 DHCP 客户端、ubusd、UCI、fw4、系统工具、uhttpd、uclient 和两份原生回调一起运行于 .7 原版根；每个入口独立 SHA 可查。IPv4 2×ACK，IPv6 1×RENEW／2×REPLY，两个已建立的 TCP socket 各自跨过续租，还分别完成 A/AAAA、fw4、DER 和 PEM 链。它仍不是全量 .7 候选或板上 ISP。
