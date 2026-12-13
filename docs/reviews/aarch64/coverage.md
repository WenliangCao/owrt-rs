# 装了什么，哪些部分还不是 Rust

[结论和路线图](README.md) · [如何重建所有行](lab.md)

## 以发布物为准，而不是以目录名为准

把 [#23 的修订版本](https://github.com/WenliangCao/owrt-rs/pull/23/commits/3efe074e8b61caad5f8af0f27e48c454a9d83618) 当作线索，不依赖它的 CSV。这里直接比较 [v0.4.1 对应源码](https://github.com/WenliangCao/owrt-rs/tree/0779ba252728b38761843698ed1c226c7aa588bb)、该版 AX3000T 的 sysupgrade、官方同型号同版本 sysupgrade 和本研究的主干基点 `98ac07f5d60b0ca0d619a31575445569624ba326`。

- [包清单](data/packages.tsv)来自两个 SquashFS 内的 `lib/apk/db/installed`，不是 SDK 中可能编译的包。发布版 165 个、原厂 OpenWrt 159 个，并集 166 个。APK 有元包，也有不属于任何包的镜像生成文件；`owned_paths` 只算发布版按 `F/R` 登记的路径。跨包替换按实际路径算。比如官方 `wpad-basic-mbedtls` 和本版 `wpad-mbedtls` 不能共用符号和大小结论。
- 仅计普通文件和符号链接，排除设备节点 `dev/console`，不解引用链接。发布版 1,151 项，官方 1,094 项，并集 1,153 项：1,074 内容或链接目标相同，18 不同，59 发布版独有，2 官方独有。此比较不包含属主、权限、xattr、目录和压缩布局。镜像与清单的 SHA-256 见 [run.py](../../../tools/aarch64/run.py)。
- 逐路径对照发布版 `manifest.json`：11 个 Rust ELF 原位替换 `fw4`、`logd`、`netifd`、`procd`、`reload_config`、`rpcd`、`ubusd`、`uci`、`dnsmasq`、`odhcpd`、`uhttpd`；11 个恢复副本均与官方同一路径哈希一致。`usr/libexec/owrt-stock` 下共 13 项，包含这 9 个原 ELF、2 个原脚本和另 2 个集成文件。不把它们重复计为正常运行的 C。`platform`、`ubus` 等 Rust 共用代码不是另两个被替换的程序。
- **同名不是同一执行面。** `uci` CLI 已替换，`libuci.so` 仍供动态客户使用；Rust 的 ubus 支持与 `bin/ubus`、`libubus.so` 并存。启动入口 `sbin/init`、`askfirst`、`udevtrigger`、`upgraded` 等辅助程序不是 Rust `sbin/procd`。`odhcp6c` 客户端也不是 `odhcpd`。旧 rpcd 插件和 uhttpd 模块在盘不代表 Rust 路径会装载它们。不能把它们的潜在收益直接算给 Rust。
- `mt76.ko` 是清单定义的替换内核模块，已分别检查发布版、官方版哈希；它是已打补丁的驱动，不是第十二个 Rust 程序。`packaging/kernel` 从发布版到基点只改了 mt76 README、增加了 911 补丁；发布清单指定的是 910。[911 的实验](../../decisions/0021-mt7915-obss-beacon-duty-cycle-filter.md)没有自动进入发布物。
- 基点不是发布版：下面两条 Git 统计会得到 `components` 下 384→393 个 Rust 文件、13 个一级目录下 125 条 Rust 差异路径。测试也在统计中。没有把今天的 Rust 代码当作昨天的镜像性能。

```sh
a=0779ba252728b38761843698ed1c226c7aa588bb
b=98ac07f5d60b0ca0d619a31575445569624ba326
for pin in "$a" "$b"; do git ls-tree -r --name-only "$pin" components | grep -c '\.rs$'; done
git diff --name-only "$a" "$b" -- components | grep '\.rs$' | cut -d/ -f2 | sort | uniq -c
git diff --name-only "$a" "$b" -- packaging/kernel
```

## 两条互相纠错的筛选线

**从镜像向内。** [对象清单](data/objects.tsv)检查所有 173 个 ELF 的机器类型、小端与 64 位标记。49 个程序、49 个库或插件、11 个替换、9 个恢复 ELF 和 55 个内核模块。在 118 个用户态 ELF 的 `PT_GNU_EH_FRAME` 里，从已知编码的查找表和 FDE 两次计算起点，逐条核对是否落在可执行文件段内。没有把节名或导出符号当作全部代码。

|类别|地址区间|区间字节累加|形状初筛命中|
|---|---:|---:|---:|
|程序|7,052|2,425,744|372|
|库或插件|6,382|1,750,728|375|
|恢复 ELF|1,542|554,172|82|
|Rust 已替换|13,602|8,275,784|791|
|内核模块（独立算法）|1,855|587,344|119|

- [筛选器](../../../tools/aarch64/atlas.py)找局部后向分支和 RET，排除识别到的 BL/BLR、BR/SVC、跳出区间的直接分支。13,434 个非 Rust、非恢复用户区间中有 747 个命中。区间不等于函数；可能切分、重叠、遗漏或包含嵌入数据。共享返回尾也可能产生后向边。分支非热度，遇到调用也不等于不可优化。模块用非空函数符号、按节号/地址/长度去重；未施加重定位，名称常已匿名化。未加载模块。
- 反例：BusyBox 仅有 2 个 FDE、104 B，libc 只有 22 个 FDE，却有 1,612 个已定义的 FUNC。wpad 有 3,600 个 FDE，命中 208 个。**不能用 FDE 数作覆盖率**。另按非 Rust 用户 ELF 中 4,868 个有长度的动态函数符号再筛，含别名和恢复库，命中 267 个；其中[68 项](data/linked.tsv)满足非恢复定义与非恢复客户未定义 FUNC 同名。与 FDE 不相加。[指定符号导入者](data/edges.tsv)还列出无后向边、未导出或零导入的候选。两者都不是动态调用图，不捕获内联、dlsym、静态链接或符号被其他提供者抢占的全部情况。
- 其余路径按优先级归类：218 链接、175 脚本、59 ucode/模板、91 JS、7 `lib/firmware` 数据（含 `regulatory.db`），另 424 归入其他。扩展名、首行和标准目录是启发式，不声称每个文本文件都被准确判型。这里另有上述 4 个非 ELF 恢复文件，合计 `173+218+175+59+91+7+424+4=1,151`。

**从源包向下。** [47 个输入的配方、文件名及 SHA-256](../../../tools/aarch64/sources.tsv)来自 [OpenWrt 981c978e](https://github.com/openwrt/openwrt/tree/981c978eff636fc7d81f0ed17b00e2a6317c949a)、[Filogic feeds](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/feeds.buildinfo)、[packages](https://github.com/openwrt/packages/tree/093d551675b1119a06ef224d419905e8d6b2af1a)、[LuCI](https://github.com/openwrt/luci/tree/75a306df84a020c57a631ef5b4c02ace56d93387) 对应快照。输入单位是源码树或归档，不与 APK 一一对应。包括已部分替换包，以免漏掉其中仍部署的 C 库；不把整个源包算成未改写。

- [逐包统计](data/shape.tsv)：83,314 个 C/H 文件、1,932 个 `.s/.S`。解析 14,511 个 C/H，余 68,803 个仅登记。Linux 限于 arm64、crypto、kernel、lib、mm、net、security、SquashFS/UBIFS、部分网络/存储/平台驱动等；backports 限于无线栈及相关头；U-Boot、OpenWrt、LuCI 仅取相关目录。精确前缀见 [ROOTS](../../../tools/aarch64/shapes.py)；其他归档全取 C/H，包括测试、示例和未选编译单元。
- 在打 OpenWrt 补丁、配置、预处理和链接**之前**查询语法树。7,122 个文件出现解析错误，常涉及宏或内核扩展。167,505 个定义节点，30,568 个内部含错误或无法取名；定义体中计 42,638 个循环。满足节点无错且有名、有循环、无解析到的调用和内联汇编者有 1,549 个；其他节点出错的文件中也可能有合格节点。这不是 1,549 项可交付优化，更不是逐函数人工审读。
- `nla_find`、`adler32_z` 有宏或语法不确定性，`ucv_type` 没有循环，三者都逃过源码初筛，仍凭二进制和调用语义入选。反向例子是可见的 `script_hexlify` 源码定义没有发布动态符号。`atlas.py::check_local_hex` 在发布 `usr/sbin/odhcp6c` 找到 `0x40a66c` 起 80 B 的匿名 FDE、指向 `0x40ef02` 的小写表、每轮两次取同一输入和四处直接 BL（`40ac38/40aca0/40c200/40c3d0`）。这是强静态归因，**不当作执行了这个私有入口**。同工具链抽取版为 76 B，两者不可互换。

## 各层取舍与未验证机会

下表是工程判断。已运行项仅限[实验页](lab.md)逐一列出的对象；其余是待验证的候选或停止条件。特别是 68 条同名导入线索，按提供者分组而非按“热门程度”排序。

|层和提供者|可以独立写完的小块 / 为什么不全写|下一步或停止条件|
|---|---|---|
|musl（21 条）、libgcc（4 条）、BusyBox|字节串、分类、数值转换、定长位运算可以独立实现。`memcpy.S/memset.S` 已在 musl `src/string/aarch64/`；不能拿纯 C 拷贝作为现状。`atoi/atol`、`strverscmp`、数学转换依赖溢出、字符串结束和舍入合同。|先看 5 个实测 libc 入口；`memchr` 有 9 个非恢复导入者，下一项应先确认每个调用点的合法可读范围。不动动态加载器、线程、TLS、信号、libgcc 算术 ABI 或整套 applet。|
|libubox（8）、ubus、UCI、jshn、jsonfilter、JSON-C、Jansson（5）|blob 标记、JSON 类型获取、扫描和局部比较可以单独写；uloop 中形似循环的路径还管取消、嵌套回调和链表一致性。`jshn.c:315–334 avl_strcmp_var` 对第一个不同字节中的 `=` 做归零，不等于按第一个 `=` 切串。|先计环境规模和比较前缀，比较预索引与逐字符优化，不能混入少启动一个进程的收益。Jansson 访问器先查空值、所有权、引用计数及错误号。|
|ucode（3）、LuCI、rpcd 插件、uhttpd 扩展、cgi-io、lucihttp|标记读取、UTF-8 扫描、转义、HTML/URL 局部编码有界；JS 通常在客户端执行，不是路由器 CPU。VM 的字符串可能内联，GC、模块注册与异常不能简化为一次指针读取。|只测过类型读取和一个 VM 负载。先证明哪套插件真的载入。保持输出、转义、次序、权限和错误行为，停止对整个 VM/模板层的改写。|
|libnl-tiny（4）、libmnl（2）、libnftnl（2）、nft、iw、ethtool、libiwinfo（5）|长度/掩码/对齐容易独立写。回调设置、所有权、批操作、内核应答次序不是这种原语。`iwinfo_utils.c:47–78` 中 dBm↔mW 用浮点迭代和截断，不能拿粗略查表替换。|先验证每条 netlink 线索的真实调用。若 C 合并循环已足够就保留 C。无线读数保持舍入、单位和错误语义。|
|wpad、odhcp6c、pppd/PPPoE、uclient（2）|速率数组、位数、十六进制输出能脱离状态机。`driver_nl80211.c:6843,7056` 的位计数用于能力判断，不是每个包都做。PPP 用户态协商与内核转发不是一个工作量。|测长短选项、早退分布。不要改租约/重试顺序、认证、漫游、超时或会话状态。超时和地址族 setter 不值得单独引入分发。|
|mbedcrypto（10）、mbedTLS（2）、Dropbear、ustream、usign、证书与随机源|包括免时序泄漏的比较/复制、ASN.1、协商状态。通用短路比较不是常数时间替代品。熵来源和阻塞语义不可用纯计算替换。|只做清点，不做自制密码后端。若有独立测量，先对比经上游验证的实现与功能选择，要求单独的安全审查。|
|apk、zlib、owut、签名与更新链|能独立替换校验内圈；封装分流决定它是否执行。数据搬运、验证、解压和持久化有不同瓶颈。|只执行离线内存流。既有 CRC 指令和已绕开的 Adler 分列，不削弱签名检查、回滚、压缩错误和断电恢复。|
|procd 辅助、ubox、日志、初始化、fstools、MTD/UBI、引导工具|构造器可全写。挂载、看门狗、服务控制、追踪与隔离、写入屏障、坏块和掉电语义远超字节循环。|保留现成边界。无真实 I/O 数据时不碰启动、持久化、恢复或引导链。U-Boot 归档含工具，不代表设备当前引导固件。|
|内核、模块、mt76、MAC、PPP、Netfilter、GPIO、热管理及各类固件|校验、位图、掩码可在理论上局部优化，但上下文、抢占、DMA 顺序、内核 SIMD 规则和卸载决定实际适用性。`sha1-ce.ko`、`sha512-arm64.ko` 等已是专门后端线索。|只读静态对象和部分源码。先区分 CPU、[硬件转发和无线卸载](../../platform/mt7981b/hardware-engines-and-datapath.md)。不把协处理器固件或规则数据当 AArch64 用户程序。|

## 复核账本

[八份完整输出的哈希](data/SHA256SUMS)随研究提交，原始约 23 MiB 的 TSV 由入口本地重建，不入库。`files.tsv` 含 1,153 行路径内容标识；`dependencies.tsv` 有 372 个非 Rust 用户态 NEEDED 条目；`imports.tsv` 有 6,808 条对象/未定义函数同名关系；`exports.tsv` 有 4,868 条符号检查。`user-ranges.tsv`、`modules-ranges.tsv` 给出每段相对位置、长度、回跳/调用/离开/返回计数。`sources-by-file.tsv`、`sources-by-function.tsv` 可从归档追到路径、定义起止行、名字与筛选结果。行数不含标题。

这不是对所有 OpenWrt feeds、目标、版本、私有固件、已安装扩展、overlay、构建主机工具或未来配置的穷尽证明。也未重建未裁剪的 vmlinux、全量补丁后的编译数据库或每个 LTO 内联点。下一轮扩大覆盖的前提是同配置调试符号、实际激活快照和非敏感输入分布；仅增加语法树计数并不能弥补这些缺口。
