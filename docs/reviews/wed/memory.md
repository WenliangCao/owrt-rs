# AX3000T 的 WED、mt76 与 HFO 内存账本

**ARM64 QEMU 中，双频 RX 首填数据页从 30 MiB 降至 10 MiB。关闭 WED 仍需 6 MiB，因此 WED 相对软件路径的首填增量分别为 24 MiB 和 4 MiB。** 等容量下，可选的 mt76 补丁 922 在原容量省去 1,105,792 B 的 RXWI 和软件槽申请。容量单变量实验把 RX 环首填从 1,536 缩到 512 时少映射 4 MiB，把 BM 首填从 12,288 缩到 4,096 时少映射 16 MiB。这些页数由虚拟机实测，不代表路由器的整机可用内存变化。两项可以独立测试。保留 4,096 个 TX 缓冲和默认 RX 容量，直到台架验证较小的 RX 容量无退化。

## 我现在的模型

对照 OpenWrt 25.12.6，Linux 6.12.112，mt76 `39c960c3ada5` 加上 OpenWrt 补丁和发布版 910。主对象为 MT7981B、WED v2、DBDC 两条数据队列、ARM64 4 KiB 页。设备开关的净影响约为新增 RX 页 + 8 MiB TX 页 + WED 专有环与 WO + 分配器和流量带来的差额。静态内存、随 FE 初始化的 PPE 和软件路径本来就有的队列单列。

历史 `archive/docs-20261212:docs/reviews/NETWORK_OFFLOAD_20261018_RESULT.md` 在 HFO+WED 负载下记录可用内存少约 29.7 MiB。[另一次同机观察](../ax3000t-field/RESULTS.md)关闭 WED 后多约 35 MB，自然波动约 ±3 MB。前者同时改变 HFO 和 WED，后者涉及不同启动年龄及无线模块重载。两者与 RX 和 TX 的约 32 MiB 新增数据页同量级，均不足以校准几十 KiB 的改动。尚无候选的实机内存或速度结论。

[OpenWrt #23692 的建议](https://github.com/openwrt/openwrt/issues/23692#issuecomment-4963302984)同时缩小 WED 环、无线环和 RX Token 池，[报告者确认有效](https://github.com/openwrt/openwrt/issues/23692#issuecomment-6961310878)。没有提供等价的 AX3000T 延迟、吞吐和长稳数据。本文把 `N=8R` 当作待测假设。软件的 ID 容量与描述符字段允许其它比例，设备在其它比例下是否仍然稳定尚待验证。

## 两个数据页池

`mt7915/mmio.c` 确定 BM 初始包数 `N` 和 65,536 个 BM 描述符。`mt7915/dma.c` 把每条已启用 WED 的无线数据环长度 `R` 加入 16 位 RX 令牌空间。`mt76_dma_rx_fill_buf` 每环只投放 `R−1` 个缓冲，另留一槽区分空满。`mt76_wed_init_rx_buf` 从 MAIN 页池再取 `N` 个。每个分片 2,048 B，留出 skb 的 320 B 尾部后可同步 1,728 B。两个池独立分片，页数为 `ceil((R−1+N)/2)+ceil((R−1)/2)`。在受测偶数档等于 `R + N/2`。

| 冷启动首填 | 关闭 WED | 原容量 | 缩容试验 |
| --- | ---: | ---: | ---: |
| 每条数据环 `R` | 1,536 | 1,536 | 512 |
| RX BM 首填 `N` | 0 | 12,288 | 4,096 |
| 共享 RX IDR 的活跃项 / 上限 | 无 | 15,358 / 15,360 | 5,118 / 5,120 |
| MAIN / BAND1 映射页数 | 768 / 768 | 6,912 / 768 | 2,304 / 256 |
| 数据页总计 | 6 MiB | 30 MiB | 10 MiB |
| DMA API 映射增量，含两个无线环及启用时的 BM 描述符区 | 1,538 | 7,683 | 2,563 |
| IDR 节点数，Linux 用户态测试构建 | 0 | 245 | 83 |
| RXWI 申请，采用原版布局时 | 0 | 982,912 B | 327,552 B |
| 每槽软件项申请，采用原版布局时 | 120 KiB | 120 KiB | 40 KiB |

[ARM64 夹具](../../../packaging/kernel/wed/tests/mt76/qemu/mock.c)使用提取的 mt76 收发队列函数。Linux 实际执行 DMA、page_pool、IDR 和内存分配。设备、寄存器、完成和部分复位调用由夹具驱动。PID 1 从 DMA API debug 独立计数，内核另核对两个池的 `hold−release`、`dma_mapped`、每个活动 ID、片段偏移和描述符地址。原版、920+921+923、再叠加 922 和单独的片段复用实验各跑相干与非相干两种 DMA 设置，每种设置跑关闭、两档容量、两档人为分散片段，共 40 次模块加载。每次卸载回到加载前的映射数。原版夹具直接给出 `R,N` 以隔离变量，原版镜像不可直接选择缩容。

原版布局的 `mt76_txwi_cache` 为 40 B，按 64 B 缓存行申请，经 `rxwi_cache` 回收。`mt76_queue_entry` 是 40 B。922 在已协商的 MT7981 v2 普通数据 RX 队列中，按 ID 从 `idr_remove` 取得唯一片段，省去两份元数据。页池已保存映射，片段的页内偏移补全地址。对照构建中，原容量和缩容的两项申请分别从 1,105,792 B 和 368,512 B 降至 0。其它设备、硬件 RRO 和带非零 `buf_offset` 的投放保留 RXWI。软件队列始终保留槽表。直接令牌队列若已失去 WED，不允许原地切成软件队列。

[补丁 922](../../../packaging/kernel/wed/mt76/optional/922-mt76-ax3000t-rx-fragments.patch)在 `rx_token_lock` 下使用原有 IDR。每个 ID 保存低两位为 00 的 RXWI 指针或 `xa_tag_pointer(ptr, 1)` 的直接片段。Linux 6.12 的 XArray 允许标记 1，避开内部节点标记 2。直接片段必须至少按 4 B 对齐，普通 RXWI 来自对齐的 `kzalloc`。回收不依赖设备当前的型号或版本。混合令牌、两个线程争取相同 ID、重复完成、先释放再重用 ID 都有离线用例。旧描述符在 ID 已重用后迟到仍需靠硬件停机协议排除，16 位 ID 不含代数。

### 可选的运行时内存快照

[诊断补丁](../../../packaging/kernel/wed/tests/mt76/diagnostic.patch)在 `mt76` debugfs 目录增加只读 `rx-memory`。它使用 C/Rust 两套相同的 `mt76` 源码接口，读取 RX token 上限、IDR 中 RXWI 与直接片段的数量和 RXWI `ksize`、RXWI cache，以及 MAIN/BAND1 两个数据环的槽表、描述符、page-pool inflight、DMA 映射页、分配缓存和软件槽表的请求字节数。后者根据队列长度与元素大小计算，因为 `q->entry` 是 `devm_kzalloc` 返回的内部地址，不能传给 `ksize`。只有 `cross.sh --diagnostic` 显式选择此补丁。`apply-diagnostic.sh` 只接受两个私有 source root，因此不会修改板端树。

[产品头文件复验](../../../packaging/kernel/wed/tests/mt76/product-reader.sh)在每组独立目录先编译原模块，再就地打诊断补丁重编。在本次三组 OpenWrt 工具链和配置下，`mt76.ko` 的 `size` 所报 text 分别为 69,027 → 71,067 B、70,131 → 72,171 B 和 71,151 → 73,191 B。增量都是 2,040 B，data 和 BSS 不变。导出符号、许可与命名空间均与各自产品一致。性能镜像保持无读取接口。复现时在完成 `cross.sh` 后运行以下命令。

```bash
packaging/kernel/wed/tests/mt76/product-reader.sh "$work/products"/{c,rust,compact}
```

2026-12-16 另在独立目录复用各自性能组的内核、工具链和未改动模块，重建诊断模块、APK、SquashFS 和 sysupgrade，三组各启动两次 ARM64 virt。`cross.sh --diagnostic` 验证了三组 staging，受构建机空间限制，本轮使用增量重打包，未从空目录跑完三套诊断工具链。每档[配对检查](../../../packaging/kernel/wed/README.md#带-rx-快照的产品镜像)均通过。六次启动的 `mt76` 装载量均为 86,016 B，与各自性能组相同。此结果不包括读取时分配的内存，也未在产品客体中探测无线设备。

| 诊断组 | sysupgrade 字节 | sysupgrade SHA-256 |
| --- | ---: | --- |
| 同源 C | 9,062,688 | `3f7ca4685c607d19cce9fd7262cbaa50541aa1b51a99da96c138230b1ad128a7` |
| Rust 等容量 | 9,072,928 | `10a065f12ce40df542970c4ce786e3b9f27467023490a6fc46a5cf2cf2769c4d` |
| Rust 缩容和直接片段 | 9,072,928 | `1423f9eb301f0bc365134ac31a124589906cd4b5fb0fe5285e3e89c22794104f` |

读取前临时申请 `8 × rx_token_limit` 字节，原容量为 120 KiB，缩容为 40 KiB。持 `rx_token_lock` 复制活跃 ID 的片段地址，解锁后排序去重，拒绝重复片段和非 2 KiB 对齐地址。只输出页数，释放临时表。`rx_token_pages` 统计至少有一个片段仍在 IDR 的页，另一半可能已交给 skb。`page_pool->dma_mapped` 在 RCU 读侧计数。`page_pool_recycled` 用生产者与消费者的游标差和满环判定，逐槽统计非空指针会把延迟清零的旧槽算进去。各读数没有共同的锁。它只能在停止流量且没有 reset、detach 或 teardown 并发时读取一次，不能用于延迟、PPS 或吞吐采样。输出是分配账本的观测值，不等于整机可用内存。该接口依赖 Linux 6.12 的 `struct page_pool` 计数与 `dma_mapped` XArray、mt76 的 `rx_token_lock`、`rx_token`、`rxwi_cache` 和两个固定 RX 队列。改动这些字段布局或锁协议的 backport 必须重新编译和审查，不能把输出 ABI 视作稳定内核接口。

Oracle 上的 [ARM64 QEMU 测试](../../../packaging/kernel/wed/tests/mt76/qemu/run.sh)从补丁提取同一读取函数，在调试内核注册 `wed-rx/rx-memory`，由 PID 1 打开并逐项核对。常规组 8 次启动共 40 次首填快照。8 次无 WED 对照为 1,536 页，其余按两档与两种元数据布局各取 8 次。两个池的映射合计分别为 7,680 和 2,560 页，与 DMA API debug 扣除描述符后的计数相同。IDR 中分别有 15,358 和 5,118 项，直接片段布局中 RXWI 与软件槽表均为零。另有 2 次单变量、4 次持包和 4 次小包复制启动。原容量首填和持包后的活跃 ID 均为 15,358 个，分别分布在 7,680 和 10,752 页，即只有一个活跃 ID 的页从 2 页增至 6,146 页。测试没有 MT7981 硬件，也未测锁争用。真机验收需在原版和 Rust 等容量、同一停止窗口各读一次 `ieee80211/phy*/mt76/rx-memory`，把 RX token、两页池映射页和 `MemAvailable` 与 `/proc/buddyinfo`、`wed0/memory` 同时保存，并在卸载后确认页池与映射回到基线。

[补丁 923](../../../packaging/kernel/wed/mt76/923-mt76-wed-rx-ordering.patch)先用 `READ_ONCE` 确认完成位，再以 `dma_rmb()` 排序 WED 数据和 TXFREE 环上后续的 token 与状态读取。v2 只检查 `DMA_DONE`，v3 TXFREE 还须看到 `M_DONE`。停止后清环无须等硬件。原有 IDR 锁和包数据同步都在读取 token 之后。主机测试把新 token 和状态延迟到屏障才发布，原版拿到旧值，候选版拿到新值。ARM64 两种候选布局的 `mt76_dma_rx_poll` 都生成 `dmb oshld`。这些结果仅验证控制流和指令。设备须先写完整描述符再交还所有权，屏障无法修复不遵守该顺序的设备，实机也需测量增加屏障的代价。

IDR 节点按需创建。`CONFIG_BASE_SMALL=n` 时每层 64 路，连续 15,358 项需 `240+4+1=245` 个节点，5,118 项需 `80+2+1=83` 个。主机测试计数吻合。配对构建 `sizeof(struct xa_node)=576`，对应 141,120 和 47,808 B 的对象净大小。另有两个页池自己的 DMA 索引 XArray、延迟 RCU 回收、Slab 取整和每 CPU 统计。计数不能直接换算成整机可用内存。

### 负载与拆除反例

* `mt76_create_page_pool` 为每条数据环设 `pool_size=256`。这个容量限制回收队列，首填仍能达到数千页。另有 128 项本地缓存和正在拆分的页。夹具交替消费 BM 中倒序的 `4R` 个 ID，每次从完成所在队列补一项。原容量两池变为 5,617 和 2,304 页，缩容变为 2,033 和 768 页，都比冷启动多 241 页。清空所有令牌后两池仍保留 305 和 257 页。它们在销毁时归零。此序列不代表设备峰值，也不能用首填值当负载上界。
* 另一条序列保持所有 ID 的投放量不变，每批通过 `mt76_dma_rx_process` 在 BAND1 完成最多 64 个页内偏移为 2,048 的 BM 片段，令 WO_DROP 置位。下一轮对替补项重复这一操作。另一半仍由 IDR 持有，因而再无 skb 引用也不能把整页归还。原容量在首填、一轮、多轮后的页池映射为 `7,680 → 10,752 → 13,824` 页，即 `30 → 42 → 54 MiB`。缩容为 `2,560 → 3,584 → 4,608` 页，即 `10 → 14 → 18 MiB`。最后一轮包括 `page_pool` 批量分配后缓存的 2 页和 1 页。原版、生命周期修正和紧凑版在两种一致性设置下均可复现。手工安排的完成顺序用于排除“全部页一定装满”这一假设。真实 WED 能否产生该顺序、每个片段被持有多久、进入 skb 后的峰值仍需另测。
* [独立片段复用实验](../../../packaging/kernel/wed/tests/mt76/qemu/repost.patch)在 922 上只改 `free_frag` 路径，已转交 skb 的片段不参与。每次 `poll` 最多暂存 64 个仍独占的片段。在原补环处对设备做 DMA 同步，再用原函数分配 ID、写描述符。超出暂存量和复用失败都走页池回收。相同 WO_DROP 序列下，两档分别保持 7,680 和 2,560 页，每批重新核对投放量、ID 和 DMA 地址。它增加 512 B 栈数组和一次队列上锁。实际丢弃序列、skb 持有比例、栈余量及 CPU 代价未知。安装器和两种部署档均不包含这个实验。
* 将同一批上半页改为接收成功，保留全部 skb，随后清空 IDR、释放 skb、最后卸载。原版和复用版各测两种 DMA 一致性。原容量 6,144 个包对应 `7,680 → 10,752 → 6,658 → 514 → 0` 个数据页，缩容 2,048 个包对应 `2,560 → 3,584 → 2,561 → 514 → 0` 页。两组都增加了 `N/4` 个页。释放所有 skb 后，两个页池各有 256 页在回收环、1 页在分片游标、0 页在分配缓存。夹具逐池核对这 514 页，卸载后再核对 DMA API 计数。只复用丢弃片段对这一序列没有收益。这里的 64 字节包由夹具保留，未经过真实协议栈，映射计数也不含 skb 自身。
* BAND1 可以拿到 MAIN 投放的片段。夹具让 BAND1 首个完成指向 MAIN 的最后一个 BM 片段。按原顺序清理 MAIN 后，IDR 中片段仍在，其页池 DMA 索引已经消失。夹具在同步前检查并避开无效访问。[921](../../../packaging/kernel/wed/mt76/921-mt7915-wed-recovery.patch)等两端停机，再清整个 IDR 和所有接收队列，最后销毁任一页池。未确认停机时隔离资源。
* 再让 BAND1 组合来自两个池的 128 B 片段，克隆生成的 256 B skb 并释放原包。跨 reset 保留克隆，补环后逐个检查全部活跃 ID 没有重发这两个片段。候选还在 reset 前保留一条未组完的包，重填后检查 `rx_head` 为空。停止后两个池的 DMA 索引都已清空，两个池仍等克隆的最后引用，释放后两个 disconnect 都结束。四种实现各跑相干和非相干两种设置，每次覆盖两档容量，共 16 次克隆检查。这里验证 Linux 的 skb 与页池引用，完成描述符由夹具写入。
* 将 ID 空间限制为两环投放量加 65 项，BM 部分填充后得到 `-ENOMEM`。921 和 922 分别在原容量保留 3,135 个 ID、缩容档保留 1,087 个。模拟停机失败后映射数保持不变，确认停机后可清空、重填和卸载。真实 SER、晚到写回和隔离资源最终回收仍按[恢复评审](reset.md)单列验证。

### 用小包复制换回页内片段

[独立实验](../../../packaging/kernel/wed/tests/mt76/qemu/copybreak.patch)在丢弃片段复用的基础上测试单片段交付。预期保持 `N/2` 个上半页中的短包时，复用这些片段能避免 `N/4` 个替补页，代价是每包一次额外数据区分配和一次复制。192 B 是实验边界，长度包含 mt7915 至少 24 B 的 RX 描述符和可选组。它不能直接对应 iperf3 的载荷长度。

| 夹具保留的包 | 原路径补环后 | 复制后 | 复制的 skb 数据区合计 | 复制后复位、清队列、卸载 |
| --- | ---: | ---: | ---: | --- |
| 6,144 | 10,752 页 | 7,680 页 | 3,932,160 B | 514 → 514 → 0 页 |
| 2,048 | 3,584 页 | 2,560 页 | 1,310,720 B | 513 → 513 → 0 页 |

64 B 和 192 B 的数据区 `ksize` 都是 640 B。诊断内核中，单包 `skb->truesize` 从 2,304 降至 896 B，它和映射页、`ksize` 有重叠。缩容后 BAND1 总共只有 256 页，复位后 255 页在回收环，1 页在游标，MAIN 仍留 257 页。193 B 单包不尝试复制。强制每次分配失败时，两档都回到原持包路径，卸载后映射归零。两个 64 B 片段组成的包及复位前未组完的包都不尝试复制。

普通与 KASAN 内核各测两种 DMA 一致性。夹具核对 DMA 同步后和交付后数据摘要、长度、控制字、页池归属、补环与释放计数。数据来自客体页，未模拟实际无线帧解析。诊断内核的 slab 取整、持包时长和完成顺序未在 AX3000T 校准。若 skb 很快释放，复制可能只增加分配和 CPU 成本。两种部署档都不启用此实验。

## WED 与无线驱动的其它资源

下表按分配者列出双频、两条 WED 数据环都配置时的申请量。描述符是 coherent 分配请求，未计页对齐、碎片或 devres。`stop` 可以保留缓冲，成功 SER 与确认停机后的拆除分别按[DMA 生命周期](dma.md)处理。

| 资源与所有者 | 原容量 | 缩容试验 | 分配依据与边界 |
| --- | ---: | ---: | --- |
| WED RX BM 描述符 | 512 KiB | 512 KiB | 65,536 × 8 B。初始尾指针降低不能证明硬件最大写回地址降低 |
| WED 内部 RX 环 | 48 KiB | 16 KiB | `2 × R × 16 B`。与无线侧协商同一 `R` |
| WED 所有的 WDMA TX 环 | 64 KiB | 64 KiB | `2 × 1,024 × 32 B`。与 WED RX 配对 |
| mt76 数据 RX 描述符 | 48 KiB | 16 KiB | `2 × R × 16 B`。关闭时为 48 KiB |
| WED TX BM 页 | 8 MiB | 8 MiB | 2,048 个 order-0 页，整页双向映射，每页 2 个 2 KiB 片段，硬件 ID 4,096 至 8,191 |
| WED TX BM 描述符 | 64 KiB | 64 KiB | 4,096 × 16 B |
| WED TX 页索引 | C 32 KiB | Rust 0 B | 仅实现差异。Rust 借用独占 `struct page` 字段，归还前清字段 |
| WED TX 与配对的 WDMA RX | 128 KiB | 128 KiB | `2 × 2,048 × 16 B + 2 × 1,024 × 32 B` |
| WED 软件 RRO 队列 | 128 KiB | 128 KiB | `8,192 × 16 B`。MIOD 2 KiB 和反馈命令 4 KiB 在 DLM 设备窗口。v3 HW RRO 页和 A-MSDU 引擎不适用于 v2 |
| WO 控制环 | 16 KiB | 16 KiB | 两个 256 × 32 B 描述符区，片段另列 |
| mt76 数据 TX 环 | 224 KiB | 224 KiB | 每 PHY 一条，`2 × 2,048 × (16+40) B`。逻辑 AC 共用，关闭 WED 也存在 |
| mt76 控制 TX 与 FWDL | 35 KiB | 35 KiB | `(256+256+128) × (16+40) B`。skb 及流量产生的动态 TXWI 另计 |
| mt76 控制 RX 与 TXFREE | 112 KiB 加首填约 4 MiB | 相同 | DBDC 下 4 个 512 项环和 4 个页池，每环初填 511 个 2 KiB 片段。TXFREE 只镜像寄存器，不重复分配 |

[AArch64 布局导出](../../../packaging/kernel/wed/tests/mt76/layout.c)显示 `mtk_wed_device` 各 9,192 B，`mt76_queue` 各 128 B，`page_pool` 各 1,728 B。对照构建 `mt76_dev` 43,080 → 43,088 B，外层 `mt7915_dev` 54,656 → 54,672 B，已经含嵌入的设备结构，不能再把内层相加。固件、在途 skb、站点与重排状态、NAPI 工作线程和流量下的缓存水位需在实机另测。

### 链接和模块装载成本

[产品测试](../../../packaging/kernel/wed/tests/integration/product-boot.sh)在 ARM64 virt 上用实际 Filogic 内核和剥离后的模块读取 `/proc/modules`。C 的 `mt7915e` 为 143,360 B，两个 Rust 档均为 147,456 B，多一页。其余五个无线模块大小一致。六种有向配对分别验证错误组合的导入拒绝，正常组合连续三轮加载和卸载。这里没有模拟无线设备，未发生无线设备 probe。`vmlinux` 与 `core.o` 的 `size` 另列在脚本输出，Rust 对象已包含在内核，不能将两者相加。静态段字节数也不能直接折算成启动后可用页数。

同配置 OpenWrt 25.12.6 的 C、等容量 Rust、缩容 Rust 三个 `vmlinux` 的 `size` 合计依次为 14,004,493、14,024,639、14,024,637 B。两档 Rust 的 `core.o` 均为 44,640 B text 和 4 B BSS，独立重编与 Kbuild 的 SHA-256 均为 `1ae2fa95ab8d3b1343697172a88dbe05518f5adc21aaad6c709b7549740f1400`。`checkstack.pl` 识别到的最大单帧是 `wed_debug_memory` 的 320 B。容量差异经 C 边界传入，两个 Rust 对象相同。以上记录对应 `3793c1653` 的驱动源码。移除 TC 全局链表后，两档内核的静态段合计比 `e20cbb715` 各减少 64 B。

[解包复验](../../../packaging/kernel/wed/tests/integration/image.py)使用相同的 OpenWrt 配置和普通内核配置。2026-12-16 的构建记录如下。包大小包含填充与压缩，不能折算为运行时内存。三个重建组与 v0.4.1 的板级设备树和四份 MT7981 固件逐字节相同。打包时[仅对该板](../../../packaging/kernel/wed/board.patch)禁用额外的 MT7531 并追加 ` loglevel=4`，保留 `.upstream` 副本。解包后独立校验 DTB SHA-256 `5ebbe0671eabe9b16f08573a6bc26192d7552e7447aadbc4c8a090c5b2ee1f3f`。QEMU 从各自 FIT 中的内核启动，使用 virt 设备树。重新构建时请使用当次的镜像摘要。

| 组别 | sysupgrade 字节 | sysupgrade SHA-256 |
| --- | ---: | --- |
| v0.4.1 发布版 | 14,571,808 | `e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38` |
| 同源 C | 9,062,688 | `c1d84771a6f5ff382514161688be97f9550bd40aca1e2e1e2eb79707b45daf58` |
| Rust 等容量 | 9,072,928 | `c12266efc99210f63430adaae50c1be7fbddf9d7249eef04d93944e2118a3863` |
| Rust 缩容和直接片段 | 9,072,928 | `fa10b07cb761260e31f1ad689c82f023aa6e383d61b962bd0ada597ecf2d9ba4` |

发布版保留原有内核配置和用户空间。其 `mt76`、`mt76_connac_lib`、`mt7915e` 装载后分别为 80、48、136 KiB。同源 C 是 84、52、140 KiB，共多 12 KiB。`mac80211` 和 `cfg80211` 也分别相差 36、16 KiB。发布版用于比较整机结果。隔离驱动差异时，以同源 C 为基准。

### WO 与 HFO 单列

设备树 `mt7981b.dtsi` 的 `wo-emi` 256 KiB 和 `wo-data` 2,304 KiB 合计 2.5 MiB，开机已 `no-map` 保留。WMCPU 的 1 MiB 属于无线固件。`request_firmware` 临时持有 2,454,304 B 的 AX3000T WO 文件，启动后释放引用。二者不能作为同一个常驻分配重复相加。

[WO 评审](wo.md)的控制队列使用 4 KiB 基础页，正常 order-3 复合页为 32 KiB。原版每向 256 个片段，两份 24 B 软件项表共 12,288 B。Rust 首填 4 个 TX 和 256 个 RX，`State` 含队列表和应答等共 7,720 B，`wo_linux` 另计。ARM64 QEMU 中，正常分配按原版方式需 208 个基础页即 832 KiB，Rust 合并首填并按剩余槽数选择页阶，空闲 100 页即 400 KiB。遍历 1 到 255 条命令后紧接一次满载，Rust 峰值 196 页。强制 order-0 回退时，参考分配为 256 页，Rust 空闲 130 页、峰值 256 页。`wo_tx_mapped` 和 `wo_tx_peak` 记录映射数。同样的映射数在不同内存压力下占用不同页数，应同时测实际页数。

产品客体每轮另装卸 10 个模块。`nf_flow_table`、`nf_flow_table_inet`、`nft_flow_offload` 分别为 32、12、12 KiB，其余 368 KiB 来自 `libcrc32c`、`nfnetlink`、IPv4/IPv6 defrag、conntrack、NAT 与 `nf_tables`。三套构建合计均为 424 KiB。模块文件逐一核对 APK 哈希。前 56 KiB 同时供软件 flowtable 使用，剩余依赖也供防火墙等功能共用。打开 `flags offload` 不能再把这些模块计作新增分配。模块大小不含流表和连接跟踪动态对象。

`mtk_eth_soc.c` 的 `mt7981_data` 声明 2 个 PPE，`hash_offset=4` 并启用 accounting。`mtk_probe` 调用 `mtk_ppe_init`，在以太网初始化时已经申请以下资源。HFO 开关主要影响流量、动态流项和表的利用率。`struct mtk_flow_entry` 为 216 B，另有流表哈希对象和网络栈开销。

| PPE 资源 | 单实例 | 两实例 |
| --- | ---: | ---: |
| FOE 表，16,384 × 96 B | 1,572,864 B | 3 MiB |
| 硬件 MIB，16,384 × 16 B | 262,144 B | 512 KiB |
| 软件 accounting，16,384 × 16 B | 262,144 B | 512 KiB |
| 哈希链头，4,096 × 8 B | 32,768 B | 64 KiB |
| `struct mtk_ppe`，含 `foe_check_time` | 32,992 B | 65,984 B |
| 上述申请合计 | 2,162,912 B | 4,325,824 B，约 4.13 MiB |

## 复现

在 Oracle ARM64 的仓库根目录运行。`PAIR` 是 `tests/integration/prepare.sh`、`build.sh` 已完成的对照目录。`GUEST` 是源码树外的新目录，已有同配置测试内核可省去创建步骤。主机差分需要 `liburcu-dev`、ASan 与 UBSan，虚拟机需要 QEMU ARM64。两个夹具都校验原始输入文件 SHA-256。

```sh
wed=packaging/kernel/wed
"$wed/tests/mt76/layout.sh" "$PAIR"
"$wed/tests/mt76/run.sh" "$PAIR/linux" "$PAIR/mt76"
"$wed/tests/qemu/kernel.sh" "$PAIR/linux" "$GUEST"
"$wed/tests/mt76/qemu/run.sh" "$GUEST" "$PAIR/mt76"
```

[主机差分](../../../packaging/kernel/wed/tests/mt76/run.sh)用 Linux 自带的 IDR 测试构建，模拟页池和 DMA，比较三个实现的 BM 与两条无线数据环的描述符字节。`R ∈ {512,1024,1536}` 与 `N ∈ {4096,8192,12288}` 九组都通过，另测 128 种队列协商组合、混合回收、页和 IDR 分配失败及并发出队。[虚拟机测试](../../../packaging/kernel/wed/tests/mt76/qemu/run.sh)覆盖上表两档、单变量组合和关闭基线，启用 lockdep、DEBUG_VM、DEBUG_PAGEALLOC 与 DMA_API_DEBUG。两个测试都不模拟空口、PPE、实际 WFDMA 写入或 WO 到达时序。

新增的虚拟机单变量测试使用同一生产 mt76 函数，只改变 `R` 或 `N`。保持 `N=12,288` 时，`R=1,536/1,024/512` 分别映射 7,680/7,168/6,656 个数据页。保持 `R=1,536` 时，`N=12,288/8,192/4,096` 分别映射 7,680/5,632/3,584 页。每项同时测试 coherent 与 non-coherent DMA，页池 `hold−release` 与 DMA debug 页映射数量一致。固定页尺寸 4 KiB 的页数差分别对应 `R` 的 2/4 MiB 和 `N` 的 8/16 MiB。双项缩容组合映射 2,560 页，相比基线少 5,120 页，即 20 MiB。页映射测量不覆盖设备吞吐、尾延迟、空口丢包和整机内存压力。

从发布版源码和本地 overlay 复建三套产品并启动真实 OpenWrt 内核与打包模块的入口是 [integration/cross.sh](../../../packaging/kernel/wed/tests/integration/cross.sh)。它要求 ARM64 Oracle/CI、仓库要求的 Cargo、Rust 1.100.1、已由 `prepare.sh` 准备的 OpenWrt/Linux/mt76 对照树，以及有足够空间的独立输出目录。`--stage-only` 只验证生成的配置和补丁，无需执行编译。完整运行会分别构建 C 基线、等容量 Rust、512/4096 Rust 包，然后由 QEMU 检查实际内核启动、模块依赖与模块装卸。QEMU 没有 MT7981/WED 设备，这仍不是硬件替代验收。

## 下一轮要裁决什么

按[实机流程](qualification.md)单独取得授权并核实恢复路径后，先固定 HFO、EDCA、频段与负载，比较原版和等容量 Rust。接着只开 `--compact`，再分别改变 `--ring` 与 `--npkt`。`--ring 512 --npkt 4096` 是试验档。先看每档是否仍有 WED 与 PPE 双向增长、软件回退、尾时延或失包变化，再比较冷启动、负载、冷却与重复恢复。用诊断构建的分配追踪与 `wed0/memory` 交叉核对，避免把 BM 头尾差或 FIFO 水位当作在用令牌数。

[既有实验](../../platform/mt7981b/optimization-opportunities.md#L528)曾在 2,048 个 TX 缓冲时降至约 86 Mbps，在 512 时死锁，因此保留 TX。若低 `N` 在高 PPS、弱信号、突发和多站时触及硬件反压，应独立加回 `N` 后复测。页池缓存的约 1 MiB 变化与等容量元数据节省都低于既有整机波动，需要先降低噪声或联合测量。没有等价实机结果前，不能把任一档称作下限。

### 两条数据队列并发归还同一页的不同片段

[ARM64 回归](../../../packaging/kernel/wed/tests/mt76/qemu/mock.c)用两个固定在不同 vCPU 的内核线程分别处理偶数和奇数 BM 项，让同一物理页的片段可经不同队列归还。每次完成前按 ID 查出预期指针，完成后检查返回值并立即补充队列。另一个队列可以抢先复用刚刚释放的 ID，因此只在两个线程都退出后检查整张 IDR。

Oracle 双核 QEMU 的原版、修正版、直接片段版和丢弃片段复用实验版均通过。每版分别跑两种 DMA 一致性设置和 12,288、4,096 两档 BM，共 16 组、131,072 次并发完成。每条队列恢复到 `R−1` 项，ID 集合与首填相同，正常装卸后 DMA API 调试计数回到开始值。完成由夹具写入描述符，覆盖 Linux 页池与软件同步，无法证明硬件写回顺序。
