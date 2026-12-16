# PPE 源码交付：候选开关与验证边界

**不是正式镜像。** 本轮沿用 [86aa4d6c](https://github.com/WenliangCao/owrt-rs/commit/86aa4d6c8d9533c590c964330794525064109895)
的驱动，补 OpenWrt 构建入口、配套内核依赖和成套包检查。研究树不修改正式配方、公共工作流、已有源码、
WED 或仓库默认选择。配置范围仅限 AX3000T 原厂布局 + AN8855，不适用于
MT7531 实装机、ubootmod 或其他 Filogic 板。

## 交付边界

* [正式流程](../../RELEASE.md) 的 ImageBuilder 取现成 FIT。
  [输入锁](../../../packaging/image/ax3000t-fit-inputs.json) 和
  [构建检查](../../../tools/ci_build_image.sh) 要求保持原内核载荷。
  普通 PR 绿灯、用户态 APK、`OWRT_PPE=rust` 环境变量都不能改变它。
  本入口不是绕过正式审计的发布路径。
* [生成 A/B 和回退树](../../../packaging/kernel/ppe/README.md)：
  `c` 使用原 `target/linux/mediatek/Makefile`，`rust` 在新树里接入
  `Kernel/Prepare` → `KERNEL_MAKE_FLAGS` → `Kernel/Configure` 和最终
  `System.map` 检查。源码通过哈希固定为 OpenWrt `981c978e`，Linux
  `6.12.112`。两侧均含 mt76 `39c960c3` + 项目 910 补丁与外置包 Kconfig 依赖；不含 #84。
  所有运行时和对象级候选的区别见 [0106](../../decisions/0106-ppe-flow-ownership.md)。
* 原版三对象对应的 TC、RX、流归属、桥、各协议、DSA/WDMA、统计、
  debugfs、启动/MTU/复位/停止均有候选实现。[既有证据](README.md) 有明确
  的模拟边界。识别隧道描述符不等于新增硬件卸载；保留软件路径。
  现阶段没有找到整项未实现的原版接口，不据此宣称兼容性或性能已达标。

## 同配置的两棵干净源码树

[命令与输入](../../../packaging/kernel/ppe/README.md)：
`tests/openwrt-build.sh ARCHIVE_DIR NEW_TREE c|rust`，主机 x86-64 Linux，
官方 SDK 交叉工具链 GCC 14.3.0、rustc 1.100.1 / huacnlee cargo，
`SOURCE_DATE_EPOCH=1792273538`。使用 OpenWrt 自身的 prepare、configure、
modules、image、Filogic FIT 和 package 规则。未修改发行流程，无运行时开关。
两侧各应用 638 个 Linux 补丁（上游 637 + 1 个外置包 Kconfig 选择），
154 个 mac80211、98 个 mt76 补丁。普通 PR CI 不执行这些内核步骤。

| 检查 | 原 C | Rust 候选 |
|---|---:|---:|
| Linux Image，B | 13,137,928 | 13,137,928 |
| FIT，B | 4,296,748 | 4,301,944 |
| vmlinux text / data / bss，B | 10,197,388 / 2,680,296 / 305,456 | 10,205,364 / 2,680,328 / 305,456 |
| `kernel` APK 版本中的 32 位十六进制串 | `2276c6ea0cfd6d5e597cea5b467fdc77` | `27ff1e189b6d0fa44eac6c9a9f17e502` |
| 驱动入口 | `mtk_foe_entry_commit` | `owrt_ppe_command` |

Rust 相对 C，vmlinux text 增加 7,976 B，data 增加 32 B，bss 不变。
Image 长度相同但内容不同，压缩后 FIT 增加 5,196 B。
这些是成品大小，不是运行内存、CPU、延迟或卸载收益。

两臂的 OpenWrt 配置、Linux `.config.set` 与 `.config`、原始 DTB、
`Module.symvers` 均逐字节一致。编译时启用的 20 项 Rust 输入清单与初版相同。
两侧的内建 Ethernet 还分别有 119,654 / 127,646 B 的 text（复链对象测量，
不是最后链接后的 vmlinux 差额，不能与上表相加）。

* H（官方 25.12.6）、V（仓库 v0.4.1）的 Image 均为 13,271,048 B，FIT 分别为 4,351,800 / 4,351,864 B。
  两个源码构建均不是分发版的全部可选 kmod 配置，不能把对 H/V 的差额
  归于 PPE。四个 FIT 的启动选择、AArch64 类型、加载地址/入口
  `0x48000000`、压缩方式与两段 CRC32 / SHA1 均核对。源码 FIT 解压
  等于自身完整 Image；设备树排序后与 V 一致。不是签名验证。
* 预装选择 53/53 对齐 H 及 V；另外 22 个 kmod 仅构建。每臂实际构建
  1 个 kernel APK 和 75 个 kmod APK；检查每个 kmod 严格依赖本臂
  `kernel=6.12.112~<标识>-r1`。分别核对预装、含可选包两套 kmod
  依赖和 ELF 全局未定义名与内核及模块导出名的闭包。检查包中记录的
  文件摘要、文件集合和符号链接目标，而不是安装或绕过信任策略。
  `kernel` 是依赖 libc 的虚拟包，带内建模块清单与元数据；真正的内核在 FIT。
* 76 个 APK 共 2,140,138 / 2,140,099 B。原包 76/76 不同，不能混装。
  对两侧 `apk adbdump` 结果，只将内核版本及对应依赖归一为 ABI 并移除
  `info.hashes`，保留包内每个载荷的散列、链接目标、权限和其他字段，
  按包名比较后 76/76 一致。两套 122 个模块和 3 个固件另做原始文件比较。
* 已装包对照包括 55 个模块的 name / vermagic / depends、53 个清单、
  42 个 modules.d 文件、6 个 modules-boot.d 链接、1 个 sysctl 文件和
  3 个 MT7981 固件文件。另核 H、V 的 WO 固件、对应包清单与源码选择，
  不声称已重建 linux-firmware。另核 5 个直接非内核依赖的选择及包存在：
  eip197-mini-firmware、hostapd-common、iw、wifi-scripts、wireless-regdb。
  不代表用户态全依赖或服务验收。
* 两臂的预装 55 个 .ko 均逐字节一致，共 2,973,304 B、1,240 个不同的全局
  未定义名；含可选包 122 个 .ko 仍逐字节一致，共 3,907,664 B、1,599 个名。
  H/V 各 55 个 .ko，2,982,128 / 2,982,256 B、各 1,242 个名。两份公开
  镜像间仅 mt76.ko 字节不同；单板与 V 逐字节相同的只有 36/55。
* `kmod-thermal` 的文件清单在 H、V 和两套源码包中均为空，温控内建。
  mt7915e 同时导入 `mtk_soc_wed_ops` 和原诊断接口。静态名字、打包和链接
  都不能证明内核能启动、模块能加载或软硬件数据通路正常。

本轮 SHA256。模块集合对按文件名排序的 `sha256sum` 行再散列，
包元数据口径见[复验工具](../../../packaging/kernel/ppe/tests/openwrt-check.py)。

```
909ddd3a12031b7bee44bad669fae1b39cdbb13932d5365e018079c3e72aee18  OpenWrt .config
4773447dc52d2acb98d3a6651f1d81e6a03ba340be3b5d9f6d3ce1e3d4db2755  Linux .config.set
685936c30d19f32d819ddacc170e6d3a095208fd4554b88ef659bae3348755e4  Linux .config
21237c9db54d12bda6dbb9b0d1718bf08aa7d0651168fe7d1109b95f490e2a8e  raw source DTB
973ade17827824be2789c3fc7fd5679ed7acaa1e7ae6dc14ed56c76951003a39  Linux Module.symvers
0f5587f7be3951fc4aa3f63c47190e0b08fc9ea0a3b8769c29ed45336251d57e  C Image
b94d5a9ce04050fa2ad2b547a863f9e0ba3cc4d0f5157ced885a66b963e1accf  Rust Image
daa339c97536c1b9706ffba4bbc177f5d40f029d9b18d7c7b4688cfba48e1b0b  C FIT
b029e12665cedc74e0280a8015204432f0f6a7fba99a9c0ffcd92f4e1efe0083  Rust FIT
59d97c1a50797998e5d0d3a24fa419e15f64f87ef3902219f176a11647e75053  55 modules
b960bb52ca7072b10986bca54fc0477104a195476fc3f2303c66fa4aedc62f91  122 modules
c40ddcf11700afd688808f1e59c7a2d3ac20bb8a44fb58aef3cf2eb342af3c85  normalized APK metadata
```

## 为什么要补齐单板配置

[发行版 config.buildinfo](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/config.buildinfo)
为多板配置，选择 ALL_KMODS 且关闭 KALLSYMS。首套完整 Rust 构建沿用
884769a9 的单板配置，53 个预装包名完全匹配，但对比 V 的 55 个模块，
8 个的 GLOBAL UND 引用集合不同。不是 8 个模块加载失败，而是不同内核
配置下编译出的功能不同。

* 还原 TC ingress、Flower、mirred、pedit、csum、vlan 等配套模块。
  原生 nft flowtable 直接走 `TC_SETUP_FT`，并不因缺 `cls_flower.ko`
  就失效。需要独立验证的是 `TC_SETUP_BLOCK` 这一条外部调用路径。
  `tc` 用户态命令不是本轮构建产物。
* 还原 bridge/netdev、连接跟踪事件及标签、XFRM 选择。
  预检发现 netlink 配方请求的 GLUE_CT 依赖 NFLOG 或 NFQUEUE，二者都不选时
  生成器会静默去掉这一项。补为可选包，并在编译前检查最终 Kconfig。
  即使包标成 `m` 仍可引入内建代码，不能按“没有预装”推断成本为零。两臂均按
  `builder@buildhost` 和发布版 KALLSYMS 设置构建，保留 DEBUG_FS。
* 还原外置 mt7915e 自己声明的内核依赖，见 [0106](../../decisions/0106-ppe-flow-ownership.md)。
  只给隐藏的 `WANT_DEV_COREDUMP` 赋值会被 Linux 配置生成器丢弃。
  新增板级补丁只表达外置包的选择关系，原 WED、mt76 代码不变。
* H、V 的 `etc/modules.d/nf-flow` 都含旧名 `nf_flow_table_hw`，两者都没有
  独立同名模块。Linux 6.12.112 把 `nf_flow_table_offload.o` 编入
  `nf_flow_table.ko`。保留上游清单，核对实际 `nf_flow_table_offload_setup`
  导出，不补一份空模块。V 另含 `07-owrt-s4` 与 `S98` 的运行期配置，
  所以磁盘上的 `mt7915e` 预装行一致不等于上电后 WED 或 HFO 已经启用。

## 未对齐的发行版范围

* `grep -cE '^CONFIG_[[:alnum:]_]+=[ym]$'`：同一 SDK 的 Linux 配置 2,548 项，
  初版单板 1,212 项，本次 1,295 项。初版到本轮增加 70 个 m、15 个 y，
  去掉 KALLSYMS 和 KALLSYMS_UNCOMPRESSED。编译前核对 39 项：
  37 项与 SDK 的 y/m 一致，另有 KALLSYMS 关闭及单板外置包标志。
* 与公开 V 比，55 个预装模块中有 53 个的全局导入、导出集合均相同。
  `nf_conntrack.ko` 少 5 个导入、6 个导出；`nf_nat.ko` 少 1 个导入、
  1 个导出，均无新增。SDK 的 `CONFIG_OPENVSWITCH=m` 间接选中
  `NF_CONNTRACK_OVS`、`NF_NAT_OVS`，`NF_CONNTRACK_PPTP=m` 选中
  `NF_CT_PROTO_GRE`。Linux `net/netfilter/Makefile` 对应的三个对象与 SDK
  Module.symvers 对上这 7 项导出。独立核对 H/V 导入导出集合一致。
  [源版本](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/feeds.buildinfo)
  中的 [Open vSwitch 配方](https://github.com/openwrt/packages/blob/093d551675b1119a06ef224d419905e8d6b2af1a/net/openvswitch/Makefile)
  属额外软件源。H、V 没有预装这两个可选模块，不等于原内核不含辅助代码。
  单板验证不通过硬塞隐藏选项伪造一致；检查器对两者以外的差异及新增符号报错。
* 预装 `kernel` 包内建名录 H/V 各 251 项，源码两侧各 248 项，
  均含 `mtk_eth.ko` 和 `an8855.ko`。差额是 `bsg.ko`、
  `extcon-core.ko`、`swconfig.ko`。AN8855 这里用 DSA，不把旧交换机
  框架的缺失算成 PPE 的优化。内建模块元数据按条目和重数核对，差异仅为
  这三项的许可行及一份重复的 `8250_base.license=GPL`。SDK 额外启用
  SERIAL_8250_PCILIB，`8250_port.c` 和 `8250_pcilib.c` 均带许可行。
* 以上属单板与发行版的配置差异；不是 C/Rust 选择带来的差异。
  正式替代前需在同一完整发行版软件源与配置下重建两臂，复查含 Open vSwitch、
  PPTP/GRE 和未预装模块在内的全部依赖，不能沿用旧 ABI 的包。

## 初版筛查（884769a9，不是本轮配置）

| 项目 | 实际观察 |
|---|---|
| 源码和配置 | 导出 SDK 路径后直接运行上游 defconfig，`include/toplevel.mk` 的 `ifdef SDK` 忽略 Linux 包，缺 `kmod-nf-flow`、`kmod-nft-offload`。隔离 SDK / IB / STAGING_DIR / ARCH / CROSS_COMPILE 后恢复，两臂及全新 C 回退树的 .config 逐字节相同。无额外软件源，保留上游 12 条非本批包的可选依赖提示。 |
| 选择与内容 | Rust 的 20 项构建输入重新生成一致，C 回退树无 Rust 目录，板级 Makefile 与初始 C 相同。原生 prepare 应用 637 个 Linux 补丁、再核对 10 个依赖文件；mac80211 154 个和 mt76 98 个补丁（含 910）实际应用。 |
| 编译 | 在官方 Filogic SDK 工具链、源码树生成的内核配置下，编译整个内建 Ethernet 目录并复链。Rust 有 `owrt_ppe_command` 和原 WED 入口，三份旧 PPE 对象不再出现。NET_MEDIATEK_SOC、NET_MEDIATEK_SOC_WED、DEBUG_FS 为 y；NF_FLOW_TABLE、NF_FLOW_TABLE_INET、NFT_FLOW_OFFLOAD 为 m。 |
| 包版本 | 两次 Rust configure 的内核包标识均为 `de5137796dd259e0dc292a4410e218b7`，未加源清单的配置摘要为 `3a1c831e26f6d75979cfd968b3c202d0`。实际展开的 kernel、kmod-nf-flow 和 kmod-nft-offload 三份配方均指向 `6.12.112~de5137796dd259e0dc292a4410e218b7-r1`。配方不是打包结果。 |
| DTB | 解包官方 25.12.6、仓库 v0.4.1 的 sysupgrade，FIT 不同、压缩内核 SHA1 均为 `6012b7015c4b3c207f32fbcf1c4cfab791b9a2b0`。实际运行 OpenWrt 设备树目标：MT7531 节点 disabled、AN8855 保留、`bootargs-append` 为前置空格加 `loglevel=4`。与 v0.4.1 按 `dtc -q -I dtb -O dts -s` 排序后逐字节相同；原始 DTB 不同。 |

初版中间输入 SHA256：

```
a3acb6d1e6ef66ca980f07077d9eda47f8ab02c78f334cc644072e05236dee6b  OpenWrt .config
87ca71cf447a3488610883fa86ff6bcd4d0eeaf05a9314a6041cea611e6f4dbd  Linux .config.set
5515659c982d9dae2285414aed52a1dbf100877799fdd2cdeddc95f803124227  Rust MANIFEST
21237c9db54d12bda6dbb9b0d1718bf08aa7d0651168fe7d1109b95f490e2a8e  source DTB
5ebbe0671eabe9b16f08573a6bc26192d7552e7447aadbc4c8a090c5b2ee1f3f  v0.4.1 DTB
9e00e08e586d6639d583d6179d7203fbbb3229663bf78b583e5af16b2375e21c  both sorted DTS
```

## 上板前后的正常工作负载（未执行）

1. 在获准的正式构建环境重新集成匹配的内核、模块、固件、用户态与根文件系统，
   验证完整镜像、签名、分区容量、全包依赖和两次干净构建一致性。
   这些是独立门槛，不能把本页编译结果当作已签名、可恢复的 sysupgrade。
2. 另获授权的操作者确认[救援与硬件](../../RUNBOOK_AX3000T_RECOVERY.md)。
   以 H=官方、V=现用镜像核对业务；先 A/A，再 A/B/B/A 和 B/A/A/B。
   同板固定温度、频点和端点；先无 HFO，再 HFO、HFO + WED，逐组只改一项。
   [时间窗、采样命令与判据](qualification.md)适用于这批配对。
3. 每次 DHCP、DNS、首个 TCP 后再观察至少 22 秒连续访问。比较有线
   IPv4 NAT、IPv6 路由、VLAN、PPPoE、桥及双频无线；对齐 HW_OFFLOAD、
   BIND 和 MIB，另取不读调试表的窗口。记录吞吐、尾延迟、丢包、CPU、
   整机内存、回收、重关联和 24/72 小时稳态。真机缺证据的字段保持未决。
4. 出现管理或持续业务中断、命中下降、资源持续增长等即停止；由操作者
   按手册恢复上一份已确认整机镜像和配置，再验 DHCP/DNS、首 TCP、
   持续访问和 A/A 窗口。原厂引导不会自动回退。`owrt-recover-c` 是用户态
   恢复，不能替换内建 PPE；不得在运行中混换模块或 DMA 状态。
