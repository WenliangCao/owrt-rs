# 0109：PPE 流归属与内核边界

**适用范围**：只约束 [ARM64 PPE 候选](../../packaging/kernel/ppe/README.md)，默认关闭。
不改变 WED 配置、系统发布或同板验收规则。[板上既有测量](../platform/mt7981b/hardware-engines-and-datapath.md)
指出约 4.16 MiB 双 PPE 表相关开销和 HFO+WED 下的排队风险。空闲时一次观察到
ppe1 没有条目，不足以证明其不可达；两个引擎、每引擎 16,384 个槽位及 MIB
均保留。候选不凭空给 WDMA 加 QDMA 调度，不把 WED 或空口积压归功于 PPE。

## 责任与选择

* `mtk_eth_soc.c` 管 FE 供电、DMA 启停、GMAC/NAPI、MTU 和重置时序；
  `mtk_ppe.h` 为原 Ethernet 与 WED 保留调用面。被选中时，`mtk_ppe.c`、
  `mtk_ppe_offload.c` 与 `mtk_ppe_debugfs.c` 的对象全部退出链接。
  原 C 则独立进入测试 oracle，不作为运行时回退，也不存二份表。
* `bridge.c`、`tc.c`、`debug.c` 是固定版本 Linux ABI 适配：devres、
  coherent DMA、单词读写、屏障、XArray、锁、flow_block、dissector、
  net_device 路径和 seq_file。无寄存器策略或 FOE 编码。Rust 仅
  `platform.rs` 跨 unsafe 边界。业务层拒绝 unsafe，不能持有 skb、DMA
  表或 net_device 的引用。无自制内存分配器与可睡眠 RX 调用。
* TC 的 cookie 在整个 Ethernet 设备内唯一；软件规则与物理流不是一回事。
  `classifier` 一趟编译匹配和动作。仅原版接受的 L2、IPv4 NAPT、
  IPv6 5T 规则可安装；识别其余硅片类型是为了解码、调试和派生桥子流。
  不能把 DS-Lite、6RD 的调试或模板支持说成新增 TC 隧道卸载。
* 旧实现以同一个硬件哈希组追踪多个正等待绑定的规则；这里硬件哈希只确定
  合法组，单独用带密钥的软件索引定位完整键。cookie 索引和待绑定键指向
  XArray 的非零 ID，父桥用槽号双向挂接独立子流。无两份所有权、无持久裸
  指针。没有静态限制软件规则数到 FOE 容量。高压分配失败时保留软件路径。
* 每个引擎一把 BH 锁。TC 互斥量 → 引擎锁；不持两个引擎锁，不在引擎锁内
  调 WED、seq_printf 或睡眠。硬件学习位与计数器由设备修改；
  [DMA 一致性不代表顺序](https://docs.kernel.org/6.12/core-api/dma-api-howto.html)。
  双读 IB1，DMA 读屏障，提交前重验 UNBIND 键，体部含 MIB 位，wmb 后
  单写 BIND、dma_wmb、刷新缓存。硬件不是锁参加者；最后重验和发布之间
  仍需板上验证，不声称凭双读获得原子事务。
* 规则先验证再借 WED，失败按 RAII 归还；原 WED 返回零代表成功，归还
  原来的索引。#84 返回带代际的非负 ID，原样归还。debugfs 与 TC 共享
  一个破坏性串行读端口，但累计显示和上次 TC 后新增量分开。一次超时后
  端口未恢复前不发第二次读；结果归属不确定时不能跨代记账。
* `Down → Running → Quiescing → Down / Stuck`；停机保留仍由 TC 持有
  的规则，清掉硬件归属。卡死时不得覆盖活跃 DMA，重启先确认 idle，
  GMAC 失败转 PDMA。移除时先停监控/重置工作、停止接口、关闭入口、
  等待 debugfs、回收规则和 WED，再释放 devres。不得视作热切换方案。

## 有意差异与反例

以 [真实内核中的离线夹具](../../packaging/kernel/ppe/tests/linux/cases.c) 为证，
并区分原版没有保证、但候选必须安全处理的输入：

| 调用方 | 差异与保守选择 | 回归入口 |
|---|---|---|
| RX / FLOW_CLS_DESTROY | 同组新匹配不丢另一个 way 的 cookie。仅当前身份匹配时才无效化；拒绝无效状态、静态位和越界槽。 | collisions、faults |
| TC stats / debugfs | 过期流不重复报增量；新 UNB 槽不继承旧流统计，旧版文本其余字段仍比对。 | stale_counter、dump |
| L2 / WED RX | VLAN 从实际 MAC 偏移取，WED 未 pull 与 GMAC 已 pull 都能读。过期子流只拆自己；同键替换先撤旧绑定，删旧 cookie 不影响新规则。 | bridge_children、exercise |
| WED / TC | 分配失败也归还 WED。未知动作、不可安全解释的掩码、缺失 key、无 redirect、越界输出等不发布错误的卸载。 | negative、faults |
| FE / MIB | 先清旧代 MIB 再发布；忙时不强行绑定。序列完成未知时允许遗漏该错误区间，不向下一个所有者计费。 | lifecycle、faults |

上线前仍须通过 [故障与同板门槛](../reviews/ppe/qualification.md)。
尤其需确认 MIB/缓存时序、重置后的 WED 指向、debugfs 读取成本与并发卸载；
虚机不模拟 MediaTek 硅片。

## 读清端口与调试接口

原 C 用 single_open 输出整个表。seq_file 缓冲装不下时会从头开始，连
已经执行的破坏性读也重复执行。候选改成一行一条记录，按物理槽位递增，
每个打开文件只留一条未消费的副本；short read、溢出重试和定位不持引擎锁。
同一动态表在两次 read 之间可能变化，不承诺全表某个时刻的原子快照。
测试 stream_table 使用真正的 seq_read_iter，验证完整文本、首段回绕和
寄存器请求次数。门槛是静态输入逐字节相同，不能仅比对行数。

FE 等待仍用原 1 s 可睡眠轮询。持 BH 锁的单次 MIB 命令改用 1,000 μs
名义预算（约 50 次 20 μs 延时，不是精确的墙钟上界），把超时建模为
未完成事务；不覆盖前一命令。仍是同一个 owner 的迟到结果只补一次；
丢掉归属、跨代或纯清零请求只能排空，不能记给下一条。复位后未恢复不得
覆盖 DMA；恢复须重试。BIND→FIN 仍保留可撤销的同键归属。参见
serial_port、faults、churn。预算属于保守的实验参数，并非硅片时序保证。
若板上正常流量出现超时、硬件命中下降或漏计，阻止发布并重审该预算。

## 查找、发布与批间并发

1. 规则存在与否由 TC 互斥量维护，挂在 XArray 中，目录只存稳定 ID。
   物理槽、TC cookie、软件 ID 三者没有数值对应关系。一个规则至多在
   一个待绑定索引中。每 16 个槽为一组软件摘要；硬件 2/4/8 路组不跨界。
   一个区域只有一条路由时，ID 异或直接给出唯一候选，不免除硬件组、
   类型、协议和完整地址端口比较。发生碰撞再将首条也编入带密钥散列。
   相同元组按最新优先，已知 ID 以双向链接常数次拆除，无需再扫链。
2. 运行中通过 release/acquire 发布独立存储地址。16 位回绕时钟只用
   Relaxed 原子竞争限速名额，不能授予访问 DMA 或更改 owner 的权限。
   即使入口与 stop 交错，仍要在 BH 锁下检查 Running；对象的最终生存期
   由 Ethernet/WED 排空回调后再释放的 devres 契约保证。禁止把整个
   Storage 转成独占借用，原子区域允许另一个 CPU 同时读写。
3. 单次花费不得随桥的子流总数线性增长而长时间关闭 BH。每批最多
   16 个子流统计，重取锁后确认 ID，重入造成的遍历不超过 16,384 次；
   统计是观察而非事务，期间新增项可等下次读取。替换/销毁先切断旧的
   待绑定键，再分批撤销（每批最多 64），只在最后一次刷缓存之后释放
   租约。TC 互斥量固定 cookie 和前驱，批间 RX 只能减少旧规则的子流。
4. 绑定的早期读只够挑选动作；临时子流分配、MIB 等待或旧槽拆除后，
   重新在 DMA 屏障间比较键与 UNBOUND 状态，失败撤销临时分配。
   这仍不保证硬件在最后检查和写入之间不会复用同槽，必须同板验证。

## 源码构建边界

[显式入口](../../packaging/kernel/ppe/openwrt/prepare.sh) 只创建新的
AX3000T 原厂布局 + AN8855 研究树。C、Rust 共享设备树策略、mt76 910 与
同一配置；只有后者在目标的 `BuildTarget` 展开之前引入
[构建规则](../../packaging/kernel/ppe/openwrt/filogic.mk)。不能只把一个 make
变量交给使用预编译内核的 ImageBuilder，也不能把内建驱动当作可替换 APK。

单板不能只按已安装的 kmod 名称还原。发布配置还编译大量 `m` 包，有些会
选中内核内建能力。两侧共同恢复 TC ingress / Flower、连接跟踪事件、标签、
桥、netdev 和 XFRM 的配套包，只编译不预装。外置 mt7915e 的
`mt7915/Kconfig` 原本会选择 `WANT_DEV_COREDUMP`，上游包却直接传
`CONFIG_MT7915E=m` 给外部 Kbuild，没有走该选择。单板树通过
[显式依赖](../../packaging/kernel/ppe/openwrt/997-mt7915e-external.patch)
让这个包选择相同接口；继续遵守 `ALLOW_DEV_COREDUMP`，不构建第二份无线
驱动，也不为满足隐藏依赖而引入无关硬件。该选择进入 `.config.set`；
校验 mt7915e 实际导入的 WED 与诊断接口。没有触发、读取或收集设备转储。

同一个 C 内核换构建目录以后，两个 GNU Build ID 和 FIT 都变了。
OpenWrt `REPRODUCIBLE_DEBUG_INFO` 通过 `iremap` 让 KCFLAGS 从
`-fmacro-prefix-map` 改用 [GCC 的文件路径映射](https://gcc.gnu.org/onlinedocs/gcc-14.3.0/gcc/Overall-Options.html)，
但内核的预处理汇编另走 KAFLAGS。只在生成的两棵树应用相同映射，保留调试信息；
不删除、覆盖或在比较前抹去 [GNU Build ID](https://sourceware.org/binutils/docs/ld/Options.html)。
复验分别读 ARM64 vDSO 中 C 和汇编对象的 DWARF 编译目录，
再比较两个不同目录的完整同臂构建物。这个约束不依赖选择哪套 PPE。

OpenWrt 的 `.vermagic` 默认只反映配置项。同配置替换内建实现时，仍可能让
包管理器误把两侧的模块视为同一套。每轮 Rust configure 都从刚生成的配置值
和源清单生成独立包标识；不改 Linux uname 或模块内的 vermagic 字符串。
这是包依赖隔离，不是签名或内核运行时保护。仅在匹配的树里重编所有模块。
[实测与未验收项](../reviews/ppe/release.md)。
