# 0106：WED Rust 候选及 DMA 故障边界（2026-12-16）

## 状态

适用于 PR #84 的 OpenWrt 25.12.6、AX3000T 候选。主机差分、ARM64 编译和 QEMU 证据见 [`docs/reviews/wed/`](../reviews/wed/)。MT7981 实机内存、吞吐、延迟、复位和长稳结果尚未取得，本决策不代表设备资格验收。

2026-12-17 在 AX3000T 上做了手机级同机对照（[DEVLOG 第 9 轮](../reviews/component-trials/DEVLOG.md)）：默认档与发布 C 版的 WED 包计数、PPE 绑定、CPU 和内存同量级，无新增内核告警，在线撤销和重新接管正常。卸载已接管 WED 的 mt7915e 时 C 版有 6 条 `page_pool_disable_direct_recycling` 警告、候选为 0 条，原因待查。这不是台架资格验收。原编号 0048 与 `0048-native-system.md` 冲突，合并时改为 0106。

## 决策

Linux 6.12.112 与 OpenWrt 25.12.6 C 驱动的外部行为作为合同。WED v1、v2、v3 的数据路径、启动、DMA、WO、RRO、中断、诊断和生命周期由单个 `no_std` Rust 对象实现。Linux MMIO、DMA API、IRQ、设备注册和 mt76 回调仍由 C 边界提供。

AX3000T 候选默认保持原版 1,536 个 RX 环槽和 12,288 个 BM 首填包。512 个槽和 4,096 个包只作为单独缩容实验。TX Token 与发送缓冲容量保持原值。

## 有意的行为差异

| 调用方和边界 | C 行为 | Rust 候选行为 | 回归证据 |
| --- | --- | --- | --- |
| OpenWrt 模块加载器及 mt76 消费者 | `MODULE_STRIPPED` 下同名导入不能区分容量和布局 | APK 依赖计入完整 overlay 哈希。内核 WED ops、mt76 TX 和设备分配符号加入 ABI 版本、环长、BM 首填和布局，手工混装也在探测前失败。直接加载同档旧构建仍须核对文件哈希 | [18 种配置](../../packaging/kernel/wed/tests/integration/overlay.sh)与[六个方向的跨档装卸](../../packaging/kernel/wed/tests/integration/product-boot.sh) |
| Ethernet FE reset worker、mt7915 WLAN reset 回调 | WLAN 停机握手失败后仍可能继续修改 PPE、GMAC 和中断状态，并继续硬复位 | 先等待无线侧确认 DMA 停止。失败时保持 FE、PPE 和 GMAC 状态，返回错误，并仍发送 completion 释放等待者 | [`reset.md`](../reviews/wed/reset.md) 中的握手失败、等待者释放和重试回放 |
| WED DMA reset、detach，以及 `mt76_wed_dma_cleanup` | 个别路径在 DMA/WO 未确认停止时仍可能清 Token 或释放页 | 继续尝试停止其余引擎。仅在所有相关总线主设备都确认停止后释放 DMA 所有权。无法确认时保留资源、屏蔽中断并隔离绑定 | [`reset.md`](../reviews/wed/reset.md) 的超时注入和 QEMU 卸载测试；[`memory.md`](../reviews/wed/memory.md) 的跨页池 skb 回收测试 |
| WO 消息解析，调用者为固件响应与诊断回调 | 原版先清页，再按消息头处理有效数据 | 不清描述符未报告的页尾，所有解析都限制在经过校验的有效长度内 | [`wo.md`](../reviews/wed/wo.md) 的毒化数据、截断、空消息和越界测试，含 ASan 固件回放 |
| mt76 WED RX Token，调用者为 `mt76_dma_rx_process`、BM 初始化和释放回调 | 为 RXWI 与直接片段分别保留软件对象 | 对可复用的 2 KiB WED 片段使用 IDR 低位标记，保持 IDR 锁和既有回调合同，省去每片段 RXWI 与软件槽对象 | [`memory.md`](../reviews/wed/memory.md) 的 Token 差分、乱序完成、重复 Token、DMA 故障及 RX 页池 QEMU 测试 |
| `mt76_register_device` 的所有 mt76 调用方 | 创建 TX worker 失败时触发 `WARN_ON`，仍把注册报告为成功并继续调度空 task | 返回创建错误，并撤销已公开的 mac80211 设备，按既有次序清理 LED、TX status 和 WCID。失败的 `mt76_register_phy` 也清理其 MT76 LED 类设备 | [`reset.md`](../reviews/wed/reset.md) 的 ARM64 双核 QEMU 注册失败和重复撤销用例 |
| mt7915 双频注销的副 PHY | 在停止接收 NAPI 前释放副 `ieee80211_hw` | 将释放推迟到 WED DMA 清理已 join 接收 NAPI 后 | [`reset.md`](../reviews/wed/reset.md) 的 ARM64 双核 QEMU NAPI 迟到回调与副 PHY 生命周期用例 |
| mt76 的 `setup_tc` 和 `ppe_check` | 重复绑定增加引用，最后解绑清空私有指针。绑定回放失败时缺少清理回调。接收提示假设线性以太网头和 15 位索引 | 保留引用和解绑回放语义，新增绑定失败清理和引用溢出拒绝。短包或超过 `u16` 的非法输入不转发。真实 15 位索引超过 FOE 表或 PPE 缺失时仍更新 skb 协议 | [原函数与候选的内核回放](../../packaging/kernel/wed/tests/lifecycle/mock.c)，两档普通与 KASAN 内核 |
| `TC_SETUP_BLOCK` 和 `TC_SETUP_FT` 的注册与撤销 | 用全局 `driver_block_list` 串联回调，查找只用当前 block | 去掉跨 block 的共享链表。每个回调保留独立初始化的 `driver_list`，供 Linux `tcf_block_bind` 回放失败时直接 `list_del`。不依赖不同命名空间之间的串行化 | [内核回放](../../packaging/kernel/wed/tests/lifecycle/mock.c) 和 [nft 多端口绑定、回滚、重试及注销](../../packaging/kernel/wed/tests/integration/tc.c) |
| PPE flow 生命周期，调用者为流建立与删除回调 | 每次 WED flow 只保留 WED slot 索引 | 用本启动期间不复用的 flow ID 区分迟到删除与重新绑定，并在回调中验证 ID | [`debug.md`](../reviews/wed/debug.md) 与 [`reset.md`](../reviews/wed/reset.md) 的 flow ID 和重复绑定测试 |

DMA 停止失败时，隔离会保留内存并使该绑定不可继续使用。这个代价用于避免 DMA 设备访问已归还的页。放宽回收条件前，必须新增覆盖相应调用方的反例测试，并重新审查设备写回协议。

## 验收条件

等容量候选用于分离实现与容量影响。页池初始填充量不能作为最大在途页数。静态申请量差异、QEMU 页映射量和 ARM64 目标编译都不能替代设备上的 `MemAvailable`、性能或长稳结果。

按 [`qualification.md`](../reviews/wed/qualification.md) 在具备独立恢复路径的设备台架上比较发布 C 版、同源 C 版、等容量 Rust 版和独立缩容档。若无法排除吞吐、尾延迟、丢包、硬件卸载、复位或长稳退化，保留结论未决。
