# WED DMA 缓冲区与环的所有权

**AX3000T 等容量下，TX 页索引的申请量减少 32 KiB。** 这是从 Linux 6.12.112 源码提取原版函数后，用同一分配器回放得到的差值。双频拆除额外回收 112 KiB 申请量，只影响拆除后残留。两项均未测量 AX3000T 上的 `MemAvailable`、吞吐或延迟。

## 我现在的模型

[DMA 模块](../../../packaging/kernel/wed/dma/mod.rs)管理 WED 缓冲区和内部环。[平台边界](../../../packaging/kernel/wed/dma/platform.rs)调用 [Linux DMA API](../../../packaging/kernel/wed/dma/bridge.c)，保留 mt76 现有回调。AX3000T 的 WED v2 使用 32 位 DMA 地址、4 KiB 页。流量路径中有三类不同的所有者。

* `mt76_dma_alloc_queue` 先为 WLAN 侧申请描述符、软件队列和页池。`mt76_wed_dma_setup` 借出 WPDMA 寄存器窗口，取回 WED 的 `reg_base`，随后 `mt76_dma_sync_idx` 写入 WLAN 侧的环基址和容量。WED 分别给 TX 和 RX 配对分配 `tx_ring + rx_wdma` 和 `rx_ring + tx_wdma`。两边同时保留，各有独立的生产者和消费者。TX-free 的基址、长度和 CPU 索引仅镜像到两个寄存器组，底层描述符始终由 mt76 管理。
* WED TX BM 独占 2,048 个 order-0 页，每页两个 2,048 字节片段。`mt7915_wed_init_buf` 写入 76 字节 TXD/TXP，Token 递增覆盖 4,096 到 8,191。硬件请求的最大载荷为 1,920 字节。头部与载荷总和不能超过 2,048 字节。TX 首组检查还覆盖 128 个 Token 一组、组数字段、v1/v2 固定保留组和 16 位区间。v3 的 65,536 个 TX 描述符仅初始填充 32,768 个，格式与 v2 不同。
* WED RX BM 持有 65,536 个 8 字节描述符，初始仅投放 `rx_npkt` 个。`mt76_wed_init_rx_buf` 负责从主队列页池取片段并向共享 RX Token IDR 登记。原版初始化失败时该回调自行归还整个 IDR。配套 mt7915 已经把两个数据队列的 ID 交给 WFDMA，部分填充失败时只撤销尚未编程的 BM 描述符，阻止启动，等两端停机后由 mt76 清理共享 IDR。成功后 `release_rx_buf` 只调用一次。共享 IDR 还含数据队列的 Token，释放需要整个 RX 路径停机。v3 硬件 RRO 额外独占 256 个 4 KiB 页，每个片段 128 字节。A-MSDU 的 32 个 order-4 段还需按索引写基址寄存器，保留独立的表。

`Pending` 先拥有未发布的分配和已成功映射的前缀。失败时按逆序回收。只有两侧申请成功，才发布一对环并写寄存器。RX BM 要先发布描述符供 mt76 填充，失败后撤回。DMA 地址零合法，存在性依据 CPU 指针。每次映射都检查最后一个字节能否用 32 位寻址。复位重用同一分配前检查容量和步长。`stop` 保留资源，成功的 [SER](reset.md) 回收接收池，完整拆除回收已确认停机的所有环。若无法确认 DMA 停机，则不能靠清空软件状态证明可以释放。

## 省掉页索引的依据

Linux [mm_types.h](https://github.com/gregkh/linux/blob/v6.12.112/include/linux/mm_types.h#L35-L138) 允许分配者使用独占页的 `lru` 和 `private` 字段。TX 和 v3 RRO 的 order-0 页从不传入 skb 或 page_pool，分配后直到归还仅由 WED 持有。保留 `lru.next`、映射标志和引用计数，借用 `lru.prev` 串起已成功映射的页，`private` 记录实际 DMA 地址。卸载按链逆序取回映射，清掉这两个字段再归还页。即使设备覆盖整个描述符数组，回收也不依赖其中的地址。若将来转交页所有权或改变内核页结构，需要重新证明这一前提。

原版 `kcalloc(n_pages, sizeof(struct mtk_wed_buf))` 的每个条目各含一个指针和一个 DMA 地址。ARM64 上每个条目 16 字节，额外的页索引从下表所列的申请量降至零。页本身及硬件容量保持不变。`alloc_page(GFP_KERNEL | GFP_DMA32)` 不再主动请求 `__dev_alloc_page` 的 `__GFP_MEMALLOC` 应急权限，极端低内存下可能更早返回 `-ENOMEM`，需实测附着成功率。

| 分配 | 原版申请字节 | Rust 申请字节 | 核算 |
| --- | ---: | ---: | --- |
| AX3000T v2 TX 页索引 | 32,768 | 0 | 2,048 × 16 |
| v3 TX 页索引 | 524,288 | 0 | 原版按 65,536 个描述符预留 32,768 项，实际映射 16,384 页 |
| v3 RRO 页索引 | 4,096 | 0 | 256 × 16 |
| AX3000T 双频拆除后残留的两对内部环 | 114,688 | 0 | 原版 `mtk_wed_free_rx_rings` 只释放 RX 池及 RRO 环，遗留 `2 × (1,536 × 16 + 1,024 × 32)` |

不依赖负载的预留资源仍有两个明显候选。其一，16 位 RX BM 生产者索引和初始尾指针并不能证明更小的分配安全，当前保留 512 KiB。其二，未配对的 WDMA RX 环即使先写入 `COUNT=16`，仍保留完整容量供后续启用。两项都要先确认设备最大写回地址和索引回绕。另据[既有台架记录](../../platform/mt7981b/optimization-opportunities.md#L528)，TX Token 缩到 2,048 时下行曾降到约 86 Mbps，512 时死锁。本版本沿用 4,096。

## 复现

在 Oracle ARM64 的仓库根目录执行。`LINUX` 指向应用 OpenWrt 25.12.6 补丁、尚未替换 WED 的 Linux 6.12.112 源码。`GUEST` 指向新的私有目录。如已有同一配置的测试内核可直接运行最后一条。每个 Rust 编译入口都会核对 `cargo -V`，需要 `huacnlee/cargo` 和 `aarch64-unknown-none-softfloat` 目标。

```sh
RUSTUP_TOOLCHAIN=1.100.1 packaging/kernel/wed/tests/dma/run.sh "$LINUX"
RUSTUP_TOOLCHAIN=nightly packaging/kernel/wed/tests/dma/run.sh "$LINUX" --rust-asan
packaging/kernel/wed/tests/qemu/kernel.sh "$LINUX" "$GUEST"
RUSTUP_TOOLCHAIN=1.100.1 packaging/kernel/wed/tests/dma/qemu/run.sh "$GUEST"
```

[主机差分](../../../packaging/kernel/wed/tests/dma/run.sh)核对四份原版源码的 SHA-256，直接提取 C 函数。生产 Rust 模块与桥接代码和 C 参考使用同一套模拟分配、DMA API、mt76 回调及 MMIO 记录。两次运行均通过 68 个状态转换、403 个 MMIO 事件、185,171,968 字节对照、4,686 个故障注入和 256 次 RX 重置。C 侧启用 ASan 和 UBSan，第二次另用 nightly 1.102.0 `064405c5f` 在 Rust 侧启用 ASan。另覆盖不连续 DMA 地址、地址为零、跨 4 GiB、尾部空间不足、非法队列、重复启停和容量不匹配。接收两对环加 BM 描述符的申请量在 `1536/12288` 与 `512/4096` 下分别为 638,976 和 606,208 字节，此处不计 mt76 页池。

[QEMU 诊断内核](../../../packaging/kernel/wed/tests/dma/qemu/run.sh)使用 Linux 页分配器和 DMA API。打开 lockdep、DEBUG_VM、DEBUG_PAGEALLOC 和 DMA_API_DEBUG。独立的 PID 1 从 `debugfs/dma-api` 计算总条目与空闲条目之差，每一步核对错误数为零。四次加载均通过，以下数值为相对加载前新增的映射数。

| 版本 | 模拟设备 | 申请后 | 释放 RX 池后 | 拆除后 |
| --- | --- | ---: | ---: | ---: |
| v2 | 相干、非相干各一次 | 2,058 | 2,057 | 0 |
| v3 | 相干、非相干各一次 | 16,683 | 16,425 | 0 |

每次加载还分别在首、中、末页注入分配和映射错误，v2 测 TX，v3 测 RRO，共 24 次。成功分配后主动覆盖 TX 和 RRO 描述符，反复释放及卸载后仍须回到初始映射数。虚拟设备没有执行读写事务。该测试未覆盖 WO 固件、DLM、真实 mt76 的 Token IDR、硬件时序、迟到写回或缓存一致性。

## 下一轮要裁决什么

按[实机验收流程](qualification.md)独立取得授权并核实恢复路径后，先用同容量 C/Rust 对照检查低内存附着、重置和反复拆除，配合 DMA API 调试、内核页分配追踪和各环计数核对每类资源。32 KiB 远小于现有整机噪声，不能从一次 `MemAvailable` 差值确认。再用独立 RX 容量档测真实负载、尾延迟、丢包及软件回退。任何迟到写回、异常恢复变慢或吞吐下降都应阻止该档进入发布。
