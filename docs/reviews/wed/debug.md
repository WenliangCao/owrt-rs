# WED 调试文件与容量快照

**OpenWrt 25.12.6 所用的 Linux 6.12.112 调试输出已通过主机差分和 ARM64 QEMU 回放。** 两组测试使用合成寄存器。真实 MMIO 时序、读寄存器的副作用、运行中重置和性能开销仍需上机核对。

## 我现在的模型

[台架采样器](../../../tools/wed-bench/read.sh)从 `wed0/txinfo`、`wed0/rxinfo` 取方向计数、环索引和错误状态。[已有实机记录](../../platform/mt7981b/RESEARCH_LOG_20261208.md)也使用 `WED_RTQM_Q2B_MIB` 观察上传路径。运维还会读取 `regidx`、`regval`，v3 增加 `amsdu`、`rtqm` 和 `rro`。这些接口都在 `CONFIG_DEBUG_FS` 下构建。

* [Rust 视图](../../../packaging/kernel/wed/debug/views.rs)按原版的顺序逐次访问寄存器，保留重复读、寄存器全值、标题与换行。环用方向、队列和列限定地址。短读和定位交给内核 `seq_file`。单次输出超过页长时 Linux 会扩容，再次调用 `show`，两次读到的寄存器可能不同。
* [内核边界](../../../packaging/kernel/wed/debug/bridge.c)保留 `regidx` 和 `regval` 的 `0600` 权限及原有格式，保留低 32 位截断和 `regval` 写失败仍确认的行为。两个属性使用 `DEFINE_DEBUGFS_ATTRIBUTE` 保护单次访问。索引读写各自用 `READ_ONCE` 和 `WRITE_ONCE`，跨文件操作仍非原子。采样器不使用这两个文件。
* C 的 `wed_r32` 忽略读取错误，可能让 `show` 输出未初始化值。[Rust 回调](../../../packaging/kernel/wed/debug/platform.rs)遇 `regmap_read` 失败时停止并返回原错误。普通 `readl` 没有同类错误返回通道。不能以一次调试读取成功判定硬件正常。
* 每次 `show` 先由 [debugfs 代理](https://github.com/gregkh/linux/blob/v6.12.112/fs/debugfs/file.c)固定硬件对象，再取得 `hw_lock`，在[注册表](../../../packaging/kernel/wed/bridge.c)确认仍是同一设备后才读。未绑定、槽位失效或 Ethernet 切换 DMA 设备期间返回空。解绑与读取互斥。移除先在锁内撤掉槽位，再在锁外调用 `debugfs_remove`，等正在执行的操作退出后才能释放硬件对象。仅解绑 WLAN 时，已打开的 `seq_file` 仍可能缓冲上次的输出，采样器每次重新打开文件。

### 读 `wed0/memory` 能得到什么

新增只读 `0400` 文件。每行一个字段和十进制值。驱动只在采样时复制 31 个 32 位字段，不遍历活动 DMA 内存，WO 控制队列在映射数量变化时记录当前值与峰值。不同寄存器及各软件字段的读取时间不同，在线重置时尤其需要核对上下文。

| 读数 | 解释 |
|---|---|
| `running`、`tx_token_start`、`tx_tokens`、`rx_init_tail`、`rx_packet_bytes` | 运行标志和 WLAN 配置。初始投放量与正在使用的 Token 数分开看 |
| `wo_tx_mapped`、`wo_tx_peak` | WO 控制队列最近持有的 TX 映射数和本次挂载的高水位，包括闲置的保护槽。两次读取之间可能有提交或回收。没有 WO 时为 0。页数还取决于片段共享 |
| `*_slots`、`*_desc_bytes` | [DMA 资源记录](dma.md)中的分配槽数和槽数乘步长。覆盖 TX/RX BM、硬件 RRO 页池描述符、RRO 队列、两对 TX/RX 环和配对 WDMA 环。停放环的编程 COUNT 可更小。实际页、mt76 侧队列、WO、HFO 和分配器对齐开销另计 |
| `tx_token_fifo_depth` | 运行时读复位流程也会检查的 FIFO 深度，v1 使用 8 位，v2/v3 使用 10 位。无法从这个数反推整个 Token 池的忙闲比例 |
| `rx_bm_head`、`rx_bm_tail` | 仅运行中且有 RX BM 的 v2/v3 提供。由同一次 `RX_BM_PTR` 读取拆出高低 16 位。回绕、预取和回填均会影响解释 |

## 复现

在 Oracle ARM64 仓库根目录执行。`LINUX` 指向已应用目标 OpenWrt 补丁、尚未替换 WED 的 Linux 6.12.112。`GUEST` 指向其外部的新私有目录。已有同配置测试内核可跳过构建步骤。需要 `huacnlee/cargo`、Rust `aarch64-unknown-none-softfloat`、本机 GCC 及静态 libc、`qemu-system-aarch64`。每次 Rust 编译前脚本会核对 `cargo -V`。

```sh
RUSTUP_TOOLCHAIN=1.100.1 packaging/kernel/wed/tests/debug/run.sh "$LINUX"
RUSTUP_TOOLCHAIN=nightly packaging/kernel/wed/tests/debug/run.sh "$LINUX" --rust-asan
packaging/kernel/wed/tests/qemu/kernel.sh "$LINUX" "$GUEST"
RUSTUP_TOOLCHAIN=1.100.1 packaging/kernel/wed/tests/debug/qemu/run.sh "$GUEST"
```

[主机回放](../../../packaging/kernel/wed/tests/debug/fixture.c)核验四份源码的 SHA-256，直接编译原版读取逻辑和生产 Rust 模块及其 C 边界。对每个版本，遍历四个 WLAN 寄存器窗口存在与否的 16 种组合及未绑定状态。每次访问改变返回值，核对寄存器序列及输出。Rust 1.100.1 和启用 ASan 的 nightly `064405c5f` 都通过，C 侧两次均开 ASan 和 UBSan。每次通过 136 组对照、9,104 次读取、420,176 字节输出，逐项注入 8,064 次原有视图读失败和 5 次容量快照读失败。11 次交错在最后一次寄存器访问处阻塞读取并尝试解绑。另测缺失 RX 池、停机不读寄存器、槽位过渡和槽位被替换。

[QEMU 回放](../../../packaging/kernel/wed/tests/debug/qemu/run.sh)在 Linux 6.12.112 诊断内核启用 lockdep。每次加载一个模块，同时挂出 C 和 Rust 目录。PID 1 用不同分块长度读两边，核对逐字节相等、定位、跨页扩容、属性读写和读错误。分别制造读取与解绑、读取与删除重叠。即使旧句柄仍有缓冲数据，移除后的读取、视图定位和属性写入都必须返回 `EIO`。三次加载和卸载均通过。

| 模拟版本 | 共同视图 | 输出字节 |
|---|---|---:|
| v1 | `txinfo` | 3,301 |
| v2 | 加 `rxinfo` | 6,658 |
| v3 | 再加 `amsdu`、`rtqm`、`rro` | 16,302 |

同一命令用 `size` 检查模块链接前的独立对象。Oracle GCC 15.2、Rust 1.100.1 与 QEMU 10.2.1 本轮得到原版 18,203 字节，Rust 12,709 字节加 C 边界 3,639 字节。对象包括只读数据，使用诊断内核配置，无法据此推断发布镜像或设备可用内存变化。

## 下一轮要裁决什么

按[实机验收](qualification.md)先获取授权并验证恢复路径。固定容量用同一采样频率复测 C 和 Rust，再各补一组关闭采样器的流量基线。核对 `memory` 的分配容量、`rxinfo` 的实际编程数量以及持续增长的方向计数。若采样引起明显吞吐、尾延迟或错误率变化，应先隔离读取开销和寄存器副作用，再解释容量试验。模拟寄存器无法回答这些问题。
