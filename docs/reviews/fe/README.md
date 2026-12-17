# MT7981B Frame Engine：同配置 OpenWrt 源码对照

本批实现固定在 [f874e0c2](https://github.com/WenliangCao/owrt-rs/commit/f874e0c28479e0346a453ad97d408856c4b15080)。[复跑入口](../../../packaging/kernel/fe/openwrt/README.md)；
[机器可读结果](openwrt-pair.json)。这里只审计正常源码构建及其配套制品，不是完整发行镜像或真机验收。

## 两个变体

- C 与 Rust 分别从 OpenWrt 25.12.6 `981c978e` 生成独立源码树。Linux 6.12.112、Filogic SDK GCC 14.3.0、AX3000T 原分区布局 + AN8855、mt76 `39c960c3` + 项目 910 补丁及配置相同。Rust 用仓库规定的 Cargo 和 rustc 1.100.1，目标为 `aarch64-unknown-none-softfloat`。Rust FE 的 46 项输入与该提交一致；C 树未注入 FE 包。
- 构建走原板级打补丁、Kconfig、Kbuild、FIT 和 APK 规则。两侧保留 C PPE 和 C WED 算法；Rust FE 带其配套的消费者生命周期改动。比较的是这一整套替换，不是单独一个 .o，也不是同时换掉 PPE、WED 后的结果。
- 检查最终 System.map 中 `mtk_probe`、`mtk_napi_tx` 的定义类型（C 局部、Rust 全局），仅 Rust 有 `fe_os_allocate`；两侧有 TC、PPE 和 WED 入口。核对 FIT 默认配置、入口和加载地址、CRC32 与 SHA-1 字段；解出的 LZMA 内容与该树的 Image、FDT 与该树的 DTB 逐字节相同。这不是发布签名验证。

## 实测大小（字节）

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

## Linux 固件包补充验证

内核对照之外，另外从 OpenWrt 锁定的 linux-firmware 20260221 归档，用原安装规则单独打包 2 个 APK。它们不依赖 FE 的内核版本号，不计入上述 76 个包。比较归档、APK 清单及暂存文件、H 和 V 镜像中的载荷：

| 包（20260221-r1） | 文件 | 字节 | SHA-256 |
|---|---|---:|---|
| mt7981-wo-firmware | mt7981_wo.bin | 2,454,304 | `2d69d4cb56d4808727e8ab1bf9a9abfc61657f9803c284bf39017f1872af9dd1` |
| eip197-mini-firmware | ifpp.bin | 100 | `960cc0b964bb0dc76deb9132d6a087c3c1005552dcf726323a64c9f08bf46f8c` |
| eip197-mini-firmware | ipue.bin | 108 | `3d5bdc2ed1ce3e2b776039222ed94cec1aeb791e86f1cafd3b5208d5004bea9b` |

三份固件字节均匹配。这是预编译固件的打包验证，不是重新编译固件，也没有加载 WO 或启动卸载。

## 尚未证明

未生成可刷写的完整 rootfs 或发布签名。没有在实体板上运行本批内核、测试模块加载或测量 HFO/WED、时延、掉包、CPU、内存和长稳。这里的差值只属于该构建配置，不能替代同板、同负载 C/Rust 对照。默认发布仍用 C，不部署。
