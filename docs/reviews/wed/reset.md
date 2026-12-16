# WED 停机、错误恢复与 DMA 回收

Oracle 上 1,087 条 C/Rust 轨迹通过。它们验证[停机和复位代码](../../../packaging/kernel/wed/reset.rs)在给定反馈下发出的操作、顺序、等待参数和缓冲区处理。AX3000T 的真实复位完成时间、硬件写回边界和故障恢复率仍待测量。

## 我现在的模型

`恢复总时间 ≈ WLAN 停队列 + 固件握手 + 各 DMA 引擎停机与复位 + 重建队列 + WLAN 恢复`。Linux 6.12.112 中每次 WED 忙位轮询的间隔上限是 15 ms，超时为 1.5 s。WDMA 忙位最多等 10 ms，自清零复位位最多等 1 ms，卸载时 WO 状态每 100 µs 轮询、超时为 2 s。这些是传给 Linux 轮询函数的参数，实际挂钟时间还受调度和最后一次读取影响。不能拿单项超时推断恢复总耗时。

* 以太网 `mtk_wed_fe_reset` 逐个等待 `wlan.reset`。mt7915 在 `mt7915_mmio_wed_reset` 发起 L1 恢复、暂时释放 RTNL 并等待 `wed_reset`，预算为 20 s。[补丁 921](../../../packaging/kernel/wed/mt76/921-mt7915-wed-recovery.patch) 让 `mt7915_dma_reset` 先调用 `mt7915_wed_quiesce`，成功后才请求 WED 的 `reset_dma` 并读回错误。`mt7915_wed_sync` 将停机结果随 `wed_reset` 交给 FE 线程，等待以太网侧 `wed_reset_complete`，预算为 3 s。WED 恢复路径不能再等以太网调用者持有的注册锁。
* `mt7915_mac_reset_work` 的局部恢复会先停 WED。完整重启经 `mt7915_mac_restart` 直接进入 `mt7915_dma_reset`。两个入口都禁用工作线程与 NAPI，但这两个动作本身不能证明总线主设备已停止。`stop` 只禁用 DMA 和中断，保留池与队列。`running` 清零用于表示未运行，不能单独授权回收。
* TX 方向依次处理 WED TX、外部 WDMA RX、TX token 和缓冲区管理器、WPDMA。RX 方向需要 WO 的 `SER_RESET` 应答，然后处理 WPDMA RX、RRO 与路由队列、外部 WDMA TX、WED RX 和 RX 缓冲区管理器。v1 没有 RX 加速，v2 有 RX，v3 由 `hw_rro` 决定。AX3000T 的 MT7981 走 v2。v3 的预取和写回引擎跨方向共享，两个方向都须关闭并轮询，清 FIFO 时只操作请求的方向。

### 与 C 的故意差异

| 调用点 | C 参考 | Rust 采用的回收条件 |
| --- | --- | --- |
| `reset_dma` 的 TX 描述符 | 在 DMA 关闭前写描述符 | 等 TX 路径停机及必要的块复位完成后再写。期间任一步缺少确认都不重写 TX 描述符 |
| `reset_dma` 的 RX 缓冲区 | 多处忙位超时只记日志。WO 状态命令失败时内层返回，外层 `void` 忽略结果 | 继续尝试关闭其余引擎。仅在所有必要确认和 WO `ENABLE` 应答成功后重置 RX 描述符和回收池。内部返回负 errno |
| v3 `hw_rro` 页 | `mtk_wed_free_rx_buffer` 内部释放页，`mtk_wed_rx_reset` 随后还调用一次页释放 | 仅由 `free_rx_buffer` 释放，按同一持有关系回收一次 |
| 卸载时 WO 禁用消息提交失败 | 跳过 CPU 复位 | 仍执行 CPU 停机。消息失败或没有 `DISABLE_DONE` 记告警。只有 CPU 复位读回成功，并且 WDMA 和 WED 都已确认，才向调用者报告成功 |

索引复位和块复位的选择沿用原寄存器顺序。若 `regmap_write` 拒绝自清零复位请求，Rust 不再轮询旧值，直接报告失败。`reject` 回归用例验证写入失败后不接受零回读。若忙位有明确的对应块复位且复位获确认，可继续。独立的外部 WDMA、v3 预取或写回、RRO 页和指示命令、WDMA 中断代理或被采样的 WPDMA 状态，均不能由另一个复位域的成功覆盖。一个可重放反例是 v3 的 WDMA RX 引擎空闲、首个预取轮询超时。若用一个布尔值同时决定寄存器分支和释放资格，就会让 WED 选择错误的块复位。`WdmaIdle` 保留引擎和流水线两项观察，前者决定分支，两者共同决定回收。

边界在 `mtk_wed_ops`。`reset_dma` 与 `start` 对 mt76 是 `void`。原版 mt7915 在 WED 回调前已经开始清队列。候选的 mt7915 在停机或 FE 握手失败时提前返回，跳过队列清理、重建和启用。卸载时 `mt76_wed_dma_cleanup` 还需 WLAN 停机和 WED 解绑均成功才回收映射。实机需检查外部页和 TX-free 队列有无迟到写回，若仍有写回就禁止部署。

## 重放

在 Oracle 或 CI 的仓库根目录执行。`LINUX` 指向应用 OpenWrt 25.12.6 补丁后的原始 `linux-6.12.112`，在替换 WED 前保留该输入。

```sh
python3 packaging/kernel/wed/tests/reset/run.py "$LINUX"
```

[测试脚本](../../../packaging/kernel/wed/tests/reset/run.py)校验参考文件 SHA-256，直接提取 C 函数，用 GCC 15.2.0 和 UBSan 编译。Rust 侧直接使用生产 `reset.rs`，在 Oracle 上用 rustc 1.100.1、`-Dwarnings`、`panic=abort` 运行。夹具记录 WED、WDMA 和 mirror 操作，对 C 轮询谓词逐位扰动得到掩码，比较期望值、延时、超时、WO 指令和资源转移。测试显式处理上表的差异，其他轨迹必须逐项相同。

覆盖 v1、v2、v3 有无硬件 RRO，普通停机、去初始化、单独 WDMA RX 复位、系统错误恢复、WO 卸载。对正常路径每个轮询注入超时，在实际走到的后继路径上再枚举一个超时，另有全超时、两条 WDMA RX 环存在性组合、token FIFO 读至第 100 次、WO 消息失败与 CPU 停机失败。MMIO 读写和 WO 应答由主机提供。测试没有模拟总线时序、IRQ 竞争、页池和固件执行。

mt76 调用方也有单独的 ARM64 双核 QEMU 回归。运行 `packaging/kernel/wed/tests/reset/qemu/run.sh "$GUEST" "$MT76"`，其中 `GUEST` 是启用 lockdep 和 DMA API 检查的 6.12.112 ARM64 虚拟机内核，`MT76` 是应用 OpenWrt 包补丁、尚未应用 WED overlay 的 mt76 源码。脚本校验输入散列，对基线与候选用 `W=1` 编译，并在不连接外设的 `virt` 机型运行。

这组调用方用例实际提取并执行 `mt76_register_phy`、`mt76_register_device`、两种注销函数和 mt7915 停机路径。它检查主 PHY 的 hw 注册失败、TX worker 创建返回 `-ENOMEM`、副 PHY 正常发布后撤销、双频拆除的 LED/TX status/hw 注销顺序，以及副 PHY 的 `ieee80211_hw` 释放晚于 NAPI 回调 join。基线在注入 worker 分配失败时由 `WARN_ON` 接受空 task 并返回成功；候选返回 `-ENOMEM`，撤销 mac80211 注册并清理 LED、TX status 与 WCID，注销后的重复清理保持静默。候选和基线均通过其预期轨迹。虚拟机测试验证 Linux API 和调用顺序，不覆盖真实 LED 设备、无线流量、DMA 写回或 MT7981 硬件稳定性。

## 下一轮要裁决什么

按照[台架验收流程](qualification.md)另行取得设备操作授权并核实救援路径后，依次测 C、Rust 等容量和 Rust 实验容量。每轮同时记录恢复时间、WO 错误、DMA 告警、RX 池与 token 归还、PPE 和 WED 计数恢复。保留同一固件的 A/A 以估计波动。

1. 在持续双向流量下分别触发 L1、完整 WLAN 重启和 FE 恢复，记录两个 completion 的时间戳，以及首个成功包、首个硬件转发包的时间。检查 RTNL 与注册锁等待、超过 20 s 或 3 s 的事件，以及跨次残留的 completion。
2. 在带 DMA API 检查和内存诊断的试验内核中，逐个延迟 WDMA 写回、WO 应答和自清零位。确认失败后没有新环地址发布、旧页释放或继续启动，检查 mt76 的 `rx_token`、TX-free 与 `page_pool` 是否仍含在途页。记录被隔离字节数和再附着结果，隔离成本计入峰值。
3. 反复执行停启、恢复、卸载与重新附着，监测重复释放、页引用、描述符泄漏、迟到任务和硬件回退。若内存未回到 A/A 噪声范围，先按分配来源核对持有者，再继续降低容量。v3 独有的页管理还需对应平台验证。

## 模块和 RX 容量错配

OpenWrt 的 APK 内核依赖包含本次 overlay 的散列。C 和 Rust 的 `mtk_wed_device` 布局不同，内核和 mt76 之间、mt76 和无线模块之间另用不同的导入符号。两个 Rust 档的导入符号由[安装脚本](../../../packaging/kernel/wed/install.py)加入环长、BM 首填量和直接片段标志。产品客体的[六向混装测试](../../../packaging/kernel/wed/tests/integration/product-boot.sh)覆盖 C 与 Rust 以及两档 Rust 之间的加载拒绝。同档构建还要核对镜像清单。独立于符号检查，AXI 探测在设置 WED 环长、令牌数量、DMA 设备和 IRQ 前调用 `mtk_wed_ax3000t_profile`，不一致时允许软件路径。验收工具仍须检查硬件计数。

[独立无线模块测试](../../../packaging/kernel/wed/tests/lifecycle/radio.c)在消费者传参时替换环长、BM 首填量或两者，保留生产端比较函数。Oracle ARM64 普通诊断和 Rust KASAN 客体分别在两档运行，12 次错配均返回 0 且未绑定、未改变 IRQ 或 DMA 设备，映射数量回到基线。前一次停机失败时，重试收到 `-EHWPOISON`，即使关闭 WED 或换用另一档也不再映射寄存器。此处的设备由夹具提供，未执行实机软件转发。

### 模拟 PCI 设备的延迟释放

双核 QEMU 重载中曾在 `device_link_release_fn → put_device → device_release` 遇到取指异常。`wed_radio` 退出后，`device_link_wq` 才释放最后一个消费者引用。即使 PID 1 打印 `WED-RELOAD-PASS`，控制台的 Oops 也会使整轮失败。测试模块同时拥有模拟 `pci_dev` 的静态存储和 `release` 函数，卸载前必须等待 `device_link_wait_removal()` 并确认释放回调已执行。两个容量各交替装卸 PCI0、PCI1 八轮，每轮核对 DMA 映射归零差。真实 mt7915 的 PCI 设备由 PCI 核心提供，未向产品卸载路径添加全局工作队列等待。
