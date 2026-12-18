# MT7981B Frame Engine：同配置 OpenWrt 源码对照

本批 FE 驱动实现固定在 [f874e0c2](https://github.com/WenliangCao/owrt-rs/commit/f874e0c28479e0346a453ad97d408856c4b15080)。[复跑入口](../../../packaging/kernel/fe/openwrt/README.md)；
[内核与包对照](openwrt-pair.json)；[离线整包对照](openwrt-images.json)。这里只审计正常源码构建、配套制品与临时组包，不是完整发行构建或真机验收。

[驱动边界与有意差异](../../decisions/0110-frame-engine.md)；[尚待执行的同板验收卡](board.md)。

## 精简配置：两个变体

- C 与 Rust 分别从 OpenWrt 25.12.6 `981c978e` 生成独立源码树。Linux 6.12.112、Filogic SDK GCC 14.3.0、AX3000T 原分区布局 + AN8855、mt76 `39c960c3` + 项目 910 补丁及配置相同。Rust 用仓库规定的 Cargo 和 rustc 1.100.1，目标为 `aarch64-unknown-none-softfloat`。Rust FE 的 46 项输入与该提交一致；C 树未注入 FE 包。
- 构建走原板级打补丁、Kconfig、Kbuild、FIT 和 APK 规则。两侧保留 C PPE 和 C WED 算法；Rust FE 带其配套的消费者生命周期改动。比较的是这一整套替换，不是单独一个 .o，也不是同时换掉 PPE、WED 后的结果。
- 检查最终 System.map 中 `mtk_probe`、`mtk_napi_tx` 的定义类型（C 局部、Rust 全局），仅 Rust 有 `fe_os_allocate`；两侧有 TC、PPE 和 WED 入口。核对 FIT 默认配置、入口和加载地址、CRC32 与 SHA-1 字段；解出的 LZMA 内容与该树的 Image、FDT 与该树的 DTB 逐字节相同。这不是发布签名验证。

## 精简配置：实测大小（字节）

| 产物或区段 | C | Rust | Rust − C |
|---|---:|---:|---:|
| vmlinux text（GNU size） | 10,197,388 | 10,221,952 | +24,564 |
| data | 2,680,296 | 2,680,432 | +136 |
| bss | 305,456 | 305,520 | +64 |
| Image | 13,137,928 | 13,203,464 | +65,536 |
| 内核 LZMA | 4,267,017 | 4,276,302 | +9,285 |
| FIT（含 DTB） | 4,296,324 | 4,305,608 | +9,284 |

`__start_rodata − _text` 从 9,699,328 变为 9,764,864，`_end − _text` 从 13,500,416 变为 13,565,952；`_edata − _text` 正好是上表的 Image 长度。两臂相差一个 64 KiB 对齐单位，不是所有空间都变成了指令，也不能拿它推算运行时内存、吞吐或 CPU。动态分配申请量、分配器实际占用、页池及在途 DMA 还要分别测量。

## 一致项与差异

1. OpenWrt .config、内核 .config.set 和最终 .config、原始 DTB（27,891 B）、vDSO、Module.symvers 分别同字节。保留 DWARF 和 GNU Build ID，检查 C 及汇编的 vDSO 编译目录均已映射。
2. 每套生成 1 个 kernel 标识包 + 75 个 kmod APK：53 个预选，22 个可选。仅统一各自的内核包版本字段并去掉包自身的 info.hashes，保留文件路径、内容摘要和依赖检查，76 份元数据一致。两侧配套的 122 个 .ko 和 mt7981 的 ROM patch、WA、WM 三个文件同字节。预选 55 个模块有 1,240 个不同全局导入，全集 122 个有 1,599 个；检查的是静态符号闭包，没在板上加载。
3. **两套 APK 不得混装。** OpenWrt 构建的 kernel 包不包含完整内核镜像；它约束 kmod 依赖。即使配置相同，Rust 树也将候选输入清单纳入包版本。原始 APK 不是同字节，也没有做跨版本复用。
4. H（官方 25.12.6）和 V（项目 v0.4.1）只作外部对照，不是 C 与 Rust 的唯一差异。H/V 的内核压缩载荷相同，构建 DTB 规范化后与 V 一致。两棵精简源码树相对 H/V 都少 bsg、extcon-core、swconfig 三项内建记录；nf_conntrack 和 nf_nat 的可选 Open vSwitch/PPTP 相关符号集也较窄。因此本批不声称与发行版全量模块 ABI 一致。

## 已链接的回调表

仅检查符号存在会漏掉“函数编进了内核、但没有注册”的情况。按各自 vmlinux 中的地址及长度，从最终 Image 读取三张回调表。用 `mtk_open` 排除 DSA 同名的局部表，把 phylink 的 6 个 Rust 适配入口映射到对应的 C 入口。按非空槽位与函数名对照：netdev 16/16，ethtool 16/16，phylink 6/6。精简配置未选择 `NET_POLL_CONTROLLER`，两侧都没有注册该回调。表项一致不证明执行行为一致。

## 模块和卸载接线

不只检查全套模块的导入是否能由某个文件满足。对每个 `.ko` 从 ELF 读取全局导入、导出与 `.modinfo`，找出实际提供模块，核对直接依赖，再从本包的 APK 依赖图检查逐项可达。先查预装，再连同可选包一起查；不能靠恰好装了别的包补齐依赖。这里只查静态声明，不会执行加载。

两个公开镜像和配套包的 `etc/modules.d/nf-flow` 都列有 `nf_flow_table_hw`，但没有同名单独模块。锁定的 OpenWrt `package/kernel/linux/modules/netfilter.mk` 仍保留该名字；Linux 6.12.112 的 `net/netfilter/Makefile` 实际将 `nf_flow_table_offload.o` 编入 `nf_flow_table.ko`。故不能凭旧名单判定硬件卸载缺失。检查该模块提供 `nf_flow_table_offload_setup`，并核对 `nf_flow_table_inet.ko` 对它的 3 条 ARM64 指针重定位，分别对应 inet、IPv4、IPv6；另一端还要在最终 Image 的 netdev 表里看到 `mtk_eth_setup_tc`。没有修改上游自动加载清单，未验证实机加载顺序、流表命中或回退。

## Linux 固件包补充验证

内核对照之外，另外从 OpenWrt 锁定的 linux-firmware 20260221 归档，用原安装规则单独打包 2 个 APK。它们不依赖 FE 的内核版本号，不计入上述 76 个包。比较归档、APK 清单及暂存文件、H 和 V 镜像中的载荷：

| 包（20260221-r1） | 文件 | 字节 | SHA-256 |
|---|---|---:|---|
| mt7981-wo-firmware | mt7981_wo.bin | 2,454,304 | `2d69d4cb56d4808727e8ab1bf9a9abfc61657f9803c284bf39017f1872af9dd1` |
| eip197-mini-firmware | ifpp.bin | 100 | `960cc0b964bb0dc76deb9132d6a087c3c1005552dcf726323a64c9f08bf46f8c` |
| eip197-mini-firmware | ipue.bin | 108 | `3d5bdc2ed1ce3e2b776039222ed94cec1aeb791e86f1cafd3b5208d5004bea9b` |

三份固件字节均匹配。这是预编译固件的打包验证，不是重新编译固件，也没有加载 WO 或启动卸载。

## 离线组包与回读

C 和 Rust 各在另一棵新源码树重新构建一遍，重算的 [内核与包 JSON](openwrt-pair.json) 与首次记录逐字节相同。再用 H、V 各自公开镜像中的用户态分别试装，不互相借用内核或模块。两侧各使用自己的 1 个内核标识与 53 个预选 kmod，加上相同的 2 个独立固件包。SDK 的 APK 解算器仅使用这批包新建临时本地索引，只请求原 world 约束中对应的 39 项，17 项由依赖关系补齐。核对安装后的 56 个包身份、依赖、168 个归属路径、链接和脚本；未联网，也没有执行钩子或包脚本。

**V 里的一个真实组包差异：** `owrt-control-plane` 以优先级 100 替换了 `mt76.ko`。首次离线试装时，内核及模块包记录更新了，该文件却仍归旧包所有，内容也不是新模块。两套源码构建在打包前都已应用同一 910 补丁。仅在 V 的临时副本中，先将控制包重打为独立实验版本 `0.4.1_p134-r0`，取消这一个重复的替换、文件和清单项，保留对 mt76 的版本依赖、用户态程序和恢复材料。检查新包版本、world 中的包摘要和清单。此后两个用户态中该文件唯一所有者都是 `kmod-mt76-core`，并核对了实际模块字节。没有强制覆盖文件、卸载控制包或修改正式配方。

| 根文件系统 | 包数 | 文件系统记录 | C SquashFS | Rust SquashFS | C 临时整包 | Rust 临时整包 |
|---|---:|---:|---:|---:|---:|---:|
| H | 159 | 1,221 | 5,052,906 | 5,052,926 | 9,359,648 | 9,369,888 |
| V | 165 | 1,293 | 10,205,884 | 10,205,940 | 14,510,368 | 14,520,608 |

表中长度均为字节。每个变体与用户态的组合都用新的临时目录独立组包两次，分别得到相同的 SquashFS 与 sysupgrade 摘要。先核对内核 FIT、板名、升级元数据和补齐后的根分区，再解出 SquashFS 比对所有路径、类型、权限、内容和符号链接。记录数不含单独核对的 `dev/console`，该节点由 SquashFS 伪定义生成，不在宿主机创建设备。

同一用户态下，C/Rust 的文件集合相同；扣除分别按真实包 ID 校验的已安装数据库、脚本归档和 world，余下的内容摘要相同。相对原镜像，离线试装额外保留 56 个脚本记录。压缩长度会受 APK 记录和填充影响，不能当作驱动代码增量。公开源仍指向原 ABI，不能用作本构建的模块源。

### 可选模块的后续安装

在回读后的临时副本上，再建一个只含 22 个可选 kmod 的独立索引，不放内核或预装包。仅请求 11 个不被其他可选包依赖的包，解算器自动带入另 11 个。H/V × C/Rust 四套均完整解析、装入并核对 113 个新归属路径和 66 条新增脚本记录。既有载荷不变；这批可选包未写入上述临时整包，也未执行脚本或加载模块。H/V 的 `mt76.ko` 本体不同，另核对两份原模块的 170 个全局导入和 126 个导出名集合一致。

## 精简配置与 PPE 对照的交叉检查

独立核对 [#127 的固定版本](https://github.com/WenliangCao/owrt-rs/blob/8fdf0be15f537d38784e5ac3a74c535dc2b56744/docs/reviews/ppe/release.md)。板级配置、997 补丁、源归档及 910 补丁锁一致。12 个 SHA-256 匹配：3 份配置、DTB、Module.symvers、C Image 与 C FIT、55 和 122 个模块的集合摘要、归一化的 76 包摘要，以及独立 WO 和 EIP197 两个 APK。C 的包版本标识也相同。这支持把该固定的 C 构建作为共同参照，不支持把两个候选的体积差值相加。更换 PPE、WED、mt76、内核配置或工具链仍要重新做相应的组合构建。

## 完整 Filogic Linux 配置：C PPE + C WED

[内核、模块和包](openwrt-sdk-pair.json) · [两套用户态离线回读](openwrt-sdk-images.json) · [构建命令](../../../packaging/kernel/fe/openwrt/README.md#full-filogic-linux-configuration)

精简配置没启用 `NET_POLL_CONTROLLER`，还少了发行内核和可选模块的部分功能。追加一对全新源码树，用 SDK 仅提供已解析的 Linux 配置文本，不用它的内核或模块产物。在打过补丁的内核上重新跑 Kconfig。与 SDK 对照的 2,652 个赋值中，只有外置 MT7915E 选择器和四项固定的 rustc 探测值不同，没有打开 Linux 原生 `CONFIG_RUST`。首次编译 Btrfs 时 SDK 搜索的目标头文件目录不存在，现先按常规布局创建空目录。保留 Btrfs 和原有警告检查。

| 产物或区段 | C FE | Rust FE | Rust − C |
|---|---:|---:|---:|
| vmlinux text（GNU size） | 10,338,229 | 10,362,793 | +24,564 |
| data | 2,700,712 | 2,704,944 | +4,232 |
| bss | 317,072 | 317,072 | 0 |
| Image | 13,271,048 | 13,336,584 | +65,536 |
| 内核 LZMA | 4,323,537 | 4,332,596 | +9,059 |
| FIT（含 DTB） | 4,352,844 | 4,361,900 | +9,056 |
| H SquashFS | 5,054,486 | 5,054,490 | +4 |
| H 临时整包 | 9,421,088 | 9,431,328 | +10,240 |
| V SquashFS | 10,207,400 | 10,207,456 | +56 |
| V 临时整包 | 14,571,808 | 14,582,048 | +10,240 |

单位为字节。三份配置、DTB、vDSO、Module.symvers 分别同字节。`__start_rodata − _text` 从 9,830,400 变为 9,895,936，`_end − _text` 从 13,697,024 变为 13,762,560。GNU `size` 的 data 差额 4,232 包含 `.rodata`（WA）4,096、`.data` 128 与 `__bug_table` 8，不能当作运行时分配量。不要把精简配置的大小或包版本号用于此处。

- **内核。** 两侧保留全部 251 项内建记录，13,967 行 Module.symvers 都与官方 SDK 原文件同字节。内核未启用 MODVERSIONS，这不验证运行时 ABI。三张表共 39 个非空回调（17 + 16 + 6）逐槽匹配，包括这次随 netconsole 选择的 `mtk_poll_controller`。netconsole 是可选模块，不预装。
- **编译与打包。** 逐个计算 1,141 个树内模块的 SHA-256，按 Kbuild 顺序汇总，两侧一致。这不是打包数量。每侧只打 1 个 kernel 标识 + 77 个 kmod APK；78 份归一化元数据一致。打包的 126 个模块（含树外模块）及 3 份 mt76 固件同字节；比精简配置多 netconsole、nf_conntrack_pptp、nf_nat_pptp 和 xt_CT。预选 53 包的 55 个模块有 1,242 个全局导入，全集有 1,623 个。逐个模块核对其提供者及 APK 依赖可达性。
- **对照公开镜像。** 预装 55 个模块与 V 逐个同字节，与 H 仅差预期的 910 版 mt76.ko。此前 nf_conntrack、nf_nat 的导入导出差异不再存在。包 ID 仍按新构建计算，不能用旧模块源或跨臂混装。
- **离线回读。** 每臂用前述新打的 56 个预选包在 H、V 的独立副本中组包两次，分别复现。H 和 V 的新包所管路径中，变动载荷分别为 1（mt76.ko）和 0；包数据库、脚本、world 及 V 的控制包归属调整另计。读回后，每套只请求 13 个可选包，带出全部 24 个，核对 121 条路径和 72 条额外脚本。没有运行脚本或加载模块。

首批不是一次跑通：Rust 树建好上述目录后沿用原参数续编；C 树在编译期间本地构建脚本被编辑，模块编完后 shell 的下一段读取偏移错了。复核工具链、ABI 和后续打包段相同后，单独续跑该段和完整读回。两组离线读回重复不等于两次干净内核构建。

**不能把 SDK 配置直接当成发布内核。** 从 H 解出的未压缩 Image 与 SDK 配置 C 版等长，但有 44,425 字节不同，其中只有 40 字节是两个 GNU Build ID。用 H 自带公钥核验 [官方模块索引](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/kmods/6.12.112-1-f0a7348f9cb959e1bf4d0447669b031e/packages.adb)，从索引匹配的 kmod-ikconfig 提取原始配置（不加载模块）。SDK 只多了 `CONFIG_RD_XZ=y` 和 `CONFIG_DECOMPRESS_XZ=y`。前者改回未选、后者删除后，配置文件的 SHA-256 与原始发布版 `20fc0db04b4384d91bd3f8a608d7d8842f267f07a46d6ed0f20d94759ecaec45` 相同。仅此不能推定所有差异均已解释。

## 完整 SDK 配置：同时选用 Rust PPE 和 WED

[内核、模块和包](openwrt-stack-pair.json) · [离线回读](openwrt-stack-images.json) · [复验命令](../../../packaging/kernel/fe/openwrt/README.md#full-configuration-with-selectable-rust-ppe-and-wed)

围绕两棵全新的 OpenWrt 源码树构建内核与模块，不复用早期 SDK 对象链接结果。两侧都选用 [PPE 8fdf0be1](https://github.com/WenliangCao/owrt-rs/commit/8fdf0be15f537d38784e5ac3a74c535dc2b56744) 和 [WED 856e95de](https://github.com/WenliangCao/owrt-rs/commit/856e95dea629f2be720e46fd08db15ccdbd59032)。表中的 C 仅指 FE 算法，含配套提供者必需的接口改动，不能当作全 C。单位为字节。

| 产物或区段 | C FE | Rust FE | Rust − C |
|---|---:|---:|---:|
| vmlinux text（GNU size） | 10,370,551 | 10,395,115 | +24,564 |
| data | 2,692,440 | 2,692,504 | +64 |
| bss | 317,072 | 317,072 | 0 |
| Image | 13,336,584 | 13,336,584 | 0 |
| 内核 LZMA | 4,338,315 | 4,345,601 | +7,286 |
| FIT（含 DTB） | 4,367,620 | 4,374,908 | +7,288 |
| H SquashFS | 5,056,538 | 5,056,526 | −12 |
| H 临时整包 | 9,431,328 | 9,441,568 | +10,240 |
| V SquashFS | 10,209,508 | 10,209,576 | +68 |
| V 临时整包 | 14,582,048 | 14,592,288 | +10,240 |

- **只换 FE。** 两侧 `__start_rodata − _text` 都是 9,895,936，`_end − _text` 都是 13,762,560。虽然 `.text` 增加 24,576、`.altinstructions` 减少 12、`.data` 增加 64，未压缩 Image 同长。此前单独替换 FE 的 +65,536 是越过对齐边界，不能固定加到其他组合上。
- **直接比较整组。** 同一 SDK 配置、DTS 和工具链下，全 C → 全 Rust，FIT 4,352,844 → 4,374,908（+22,064），Image +65,536。GNU text +56,886，data −8,208，bss 不变。data 含 `.rodata` −8,192、`.data` +64 和 `__bug_table` −80；不等于少用 8 KiB RAM。直接比产物，不把独立 PR 的压缩差额相加。
- **内核。** 两侧仍各有 39 个非空回调，三个配置、DTB、vDSO、1,141 个树内模块也与全 C 同字节。13,969 行导出记录在本对内同字节。相对全 C，13,966 行不变，WED 操作表名带上 `_wed_rs_v2_1536_12288_0`，另加 `mtk_wed_ax3000t_profile` 和 `mtk_wed_radio_isolated` 两个接口。JSON 的 `exported_rows` 是原始行数；`sdk_exports` 是严格核对并还原三项预期变化后的对照行数。
- **无线模块必须配套。** 维持 WED 原容量，不选 922。先核对 58 个提供者输入，再核对 910 和 919/920/921/923 打完后的 17 个无线源文件。相对全 C，126 个打包模块只变动 `mt76.ko`、`mt76-connac-lib.ko` 和 `mt7915e.ko`；三者合计多 7,088 字节。分别核对导入、导出增删清单，`.modinfo` 含 `wed_enable:bool` 与 H/V 相同。模块参数仍在不代表 WED 已启用。每个模块的提供者必须可从自身 APK 依赖到达。
- **配套包。** 只换 FE 时，78 份归一化元数据、126 个打包模块和 3 份 mt76 固件同字节。每侧分别从 H 和 V 开始，两轮组包读回可复现；各核对 56 包和 168 条路径，归属载荷变化恰是上述 3 个无线模块。再从独立临时索引解算全部 24 个可选包。内核包 ID 均独立，不混装，不发布。

## AX3000T 实机首测（2026-12-18）

固件 `owrt-0.5.0-fe-test2`：v0.5.0 正式版只换内核 FIT。内核由 v0.5 的 Rust WED 树加
`OWRT_PPE=rust` 和 `OWRT_FE=rust`（`wed-ppe` 变体）重编，build-id `d2afc8f9…`；FIT 中的内核
等于 `vmlinux.debug` 的 objcopy，含 `T mtk_probe`、`T mtk_napi_tx`，不含 C 的
`mtk_foe_entry_commit`。根文件系统、CONTROL、元数据、设备树和 55 个 .ko 与 v0.5.0 逐字节相同。
上机前在 QEMU 启动同一内核，并按本 PR 的 `full.sh`（stock 变体）跑出 `FE-IMAGE-PAIR-PASS`：
C、Rust 的 `fe-direct` 各 32 项通过且摘要一致，载荷和 QDMA 摘要一致，XDP 只差预期的两处。

刷机前检查同 [RELEASE.md](../../RELEASE.md) 第 4 步。另装了一次性有线回滚保护：只在该 build-id
下、开机 180 秒后检查 WAN 并 ping 外网，三次失败就刷回 v0.5.0；结束后已拆除。保留配置刷入，
80 秒回来。顺序：S4 关测量 → 开 S4（带 120 秒无客户端自动关回的保护）→ 测量并观察 3 分钟 →
关 S4。测速用 Mac（经路由器 Wi-Fi）的 `networkQuality -v`。

| | v0.5.0（C FE/PPE） | test2（Rust WED + PPE + FE） |
|-|-|-|
| 链路 | — | eth0 2500base-x 到 AN8855，WAN 1 Gbps，驱动名 `mtk_soc_eth` |
| 回滚保护 | — | 180 秒时 `wired WAN ok` |
| S4 关：上行 / 下行（Mbps） | 392–423 / 399–411 | 348–519 / 343–451（3 次） |
| S4 关：响应性（RPM） | 563–768 | 503–709 |
| S4 开：上行 / 下行（Mbps） | 429–580 / 263–419（PPE 试验时 6 次） | 384–518 / 351–378（3 次） |
| S4 开：响应性（RPM） | 477–787 | 685–885 |
| S4 开：PPE 绑定 | ppe0 19 条 | ppe0 11 条（v4 2 / v6 9），333,204 包 / 323 MB |
| `MIB table busy` | 0 | 0 |
| eth0 / br-lan / wan 错误 | — | 0 / 0 / 0；eth0 收发丢包 0 |
| 3 分钟 ping 外网 | — | 1/180 丢失，平均 9.5 ms |

* 区间互相重叠，这个样本量分不出 C 与 Rust 的吞吐差别；上游是公寓墙口，单次波动大。
* AN8855 `p05_FlowControlDrop` 开机后为 597，此后整场测试不再增长；尚未在 v0.5.0 上取同一计数对照。
* 切换 S4 时有 6 条 `WARNING`，调用链是 rmmod → mt7915e → mt76，和 PPE 试验中已知的
  `page_pool` 卸载告警同类，与 FE 无关；其余时段内核日志无告警、复位或超时。
* 未做：有线台架吞吐、尾延迟、复位恢复、长期稳定性和内存斜率。测试后保持 test2、S4 关。

## 尚未证明

上面的实机首测只覆盖一块板、一次开机、几分钟的 Wi-Fi 流量。没有重新构建完整用户态，也没有
提供匹配的新 kmod 源、签名或可发布镜像。没有测量有线台架吞吐、时延分布、掉包、CPU、内存和
长稳。这里的差值只属于该构建配置，不能替代同板、同负载 C/Rust 对照。默认发布仍用 C。
