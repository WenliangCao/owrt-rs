# WED 启动、中断与接收重排序

Oracle 主机重放通过 288 组 C/Rust 差分，共比较 918,408 个事件。另有 7 组故障边界和 22 组缩容测试通过。结论限于给定输入下的驱动操作、时序参数和返回结果。硬件吞吐、可用内存、实际等待时间和中断延迟仍待[台架对照](qualification.md)。

## 我现在的模型

MT7981B 的设备树把 `wed@15010000` 同时标为 `mediatek,mt7981-wed` 和 `mediatek,mt7986-wed`，提供 4 KiB 的寄存器窗口。AX3000T 通过 AXI 接入 WED v2。`mt7915_mmio_wed_init` 提供 WPDMA 地址、TX 完成位 30/31、TX-free 位 2、RX 完成位 22/23。`mt76_wed_dma_setup` 把两个数据 RX 环映射到 WED。v1 只有 TX 加速，v3 用 `hw_rro` 决定是否接管 RX。v3 的两个重排序环、三个页环和 indication 命令环仍由 mt76 持有，配置回调借用其寄存器窗口。

`启动时间 ≈ DMA 分配与填充 + BM 初始化和队列复位 + WO 应答 + WFDMA 环就绪等待`。最后一项对每个已配置的环至多读三次 CPU 索引。每次不等于 `槽数 − 1` 时请求睡眠 100–200 ms，第三次也睡。两个环均未就绪时，单这一步就请求等待合计 600–1,200 ms。v2 每个成功的环都对同一个无线全局 RX DMA 使能位做一次读改写。未就绪的环会记录错误并跳过该次写入，`running` 仍可为真。由此不能用 `running` 证明两条 RX 路径均可用。

* [启动](../../../packaging/kernel/wed/hw/mod.rs)在暂停 BM 时绑定 DMA 地址及 token 范围。TX 以 128 个为一组，AX3000T 的 4,096 个硬件 token 为 32 组，保留组数由 2,048 槽 TX 环除以 256 得到。v2 的 512-WCID TXP 格式控制独立于 RX 环容量。
* [重排序](../../../packaging/kernel/wed/hw/rro.rs)配置 MIOD 16 × 128 B、反馈队列 1,024 × 4 B 和 RRO 队列基址。WO 收到 32 B 的小端配置消息，其中两个地址是 WO 视图下的 `0x8000` 和 `0x8800`。WED 接收的是 DLM 总线地址。v3 的页驱动须等 WM 固件下载完成，`start_hw_rro` 的复位分支仅恢复掩码和使能位。写 128 组地址表时共用重试计数，写 PN 表时每个会话单独计数。第 100 次重试时即使已就绪仍记录错误，与原版一致。
* [中断](../../../packaging/kernel/wed/hw/irq.rs)由 `mt7915_irq_handler` 和 tasklet 关闭，再由 tasklet 读取、调度 NAPI，完成回调恢复掩码。先写并读回外部掩码，再写常规掩码。外部状态全部写一清零，按版本与活跃流数筛选诊断。常规状态只确认请求掩码中的位。硬中断路径不申请内存、不获取注册互斥锁、不睡眠。
* [ABI](../../../packaging/kernel/wed/hw/abi.rs)让 `Window` 的有效期受本次 `Device` 借用约束。C 按真实数组长度选择嵌入环。Rust 只读 base、count、CPU index 三个固定偏移，写完 WED 的 base 和 count 后才发布环。`unsafe` 的前提是 mt76 在回调期间保证映射有效，串行化重配与释放。不能靠 Rust 生命周期证明外部硬件已停止写回。[复位审查](reset.md)另列回收条件。

### 槽位与流标识

[分配函数](../../../packaging/kernel/wed/assignment.rs)只接收三个版本号、不可用位图、总线域和当前代数。`binding` 和 `hw_lock` 保护快照与提交。AXI 取第一个空位。PCIe 需要本域存在槽位，v1 占用时失败，v2/v3 才能借用其他槽位。隔离的槽位按占用处理。被隔离的无线设备在选槽前单独拒绝，避免借槽绕过隔离。Linux 绑定在确认配置及设备链接后才提交代数。流标识低两位存槽号，高 29 位存代数，耗尽返回 `-EOVERFLOW`，避免迟到删除命中新绑定。

Oracle 上直接提取 `mtk_wed_assign` 作对照。每槽有缺席、三种版本各空闲或占用共七种状态，三槽乘以 AXI 和两个 PCIe 域共 1,029 组，选槽结果全部一致。对每种可分配状态另测最后一个合法代数和耗尽，域 −2 和 2 均被拒绝。原版没有代数，这部分按[决策 0048](../../decisions/0048-wed-rust-candidate-and-failure-boundary.md)检查。

## 如何重放

在 Oracle 或 CI 的仓库根目录执行。`LINUX` 指向打完 OpenWrt 25.12.6 补丁、尚未安装 Rust 覆盖层的 `linux-6.12.112`。

```sh
packaging/kernel/wed/tests/hw/run.sh "$LINUX"
```

[提取器](../../../packaging/kernel/wed/tests/hw/extract.py)校验 4 份输入的 SHA-256，直接编译参考函数、设备声明和 SoC 表。Rust 侧直接使用生产 `hw/`、`platform.rs` 和 DMA 容量常量。使用 AArch64 rustc 1.100.1、`-Dwarnings`、`panic=abort` 和 GCC 15.2.0，C 翻译单元开启 ASan 和 UBSan。Clippy 以 `-D warnings -D clippy::undocumented_unsafe_blocks` 编译同一 Rust 入口通过。另将 C 侧去掉消毒器后用 Valgrind 3.26.0 Memcheck 运行，报告 0 个错误。Miri 无法执行 Linux MMIO 和 C 夹具。

[记录器](../../../packaging/kernel/wed/tests/hw/fixture.c)逐项对比寄存器次序、地址、值、更新掩码、睡眠区间、WO 消息字节、传给日志接口的正文及索引、状态和 IRQ 返回。事件数包含消息和诊断字节。未比对内核日志前缀、级别和限速。三种版本各有 8 种配置与 12 种场景，含正常、延迟填充、未填满、RX 分配失败、WO 超时、PCIe syscon 缺失、两处 A-MSDU 超时、地址表与 PN 轮询三个边界、再次启动。每组遍历 32 个单独的外部中断位、全置位和全零。这里模拟 DMA 分配、复位应答、固件、寄存器反馈和时钟，未运行 mt76 或实际路由器中断。

* 对 WED 整体复位或 TX BM 复位无应答、备用 WDMA RX 环分配失败和路由队列复位卡住，Rust 中止初始化且不置 `init_done`。原版在队列复位时可能无限等待。Rust 保留先睡 100–200 µs 再读的次序，并沿用其他 WED 忙位轮询的 1.5 s 预算。这个值仍需通过设备启动和 SER 分布验证。第五组拒绝空窗口和越界索引。另两组向路由队列复位写入和读回分别注入 `-EIO`，验证错误原样返回并停在 DMA 使能之前。
* 对 512、1,024、1,536 槽与 4,096、8,192、12,288 个 RX 缓冲的组合，除默认组合外分别检查立即和延迟就绪。另对六个小环组合注入旧索引 1,535，均未误使能无线 RX DMA。`RX_BM_SW_TAIL` 随初始包数设置，独立于环槽数。16 位 BM 描述符地址空间保持不变。

[ARM64 QEMU 的 IRQ 回放](../../../packaging/kernel/wed/tests/hw/qemu/README.md)使用 Linux 的硬中断、tasklet 和 NAPI，覆盖 408 组 C/Rust 差分、24 组已知错误时禁止重开、18 组写掩码期间出现错误时撤销重开，以及 2 组耗尽 NAPI 预算后补收中断。寄存器用内存和 `regmap` 模拟，未测量 AX3000T 的硬件时序。

## 下一轮要裁决什么

1. 在已授权且恢复条件核实的台架上，比较 C、Rust 同容量、单独缩环、单独缩池、两项同时缩小。每次冷启动和 SER 后核对两条 RX 队列的有效容量、CPU 和 DMA 索引、WO 应答、首次收发、首个 PPE 绑定和双向计数增长。特别保留仅一条环未填满的证据。
2. 用小包双向高 PPS 和多 STA 突发负载检查中断计数、NAPI 预算耗尽、PPE 命中、BM 告警、丢包、CPU 与长尾延迟。记录软件回退及重新启用时刻。若发现只在缩容组出现的停滞，先恢复一项容量再复测，区分在途排队和 token 短缺。
3. 分别延迟 WO 应答和路由复位，核查超时后中断和 DMA 是否关闭、所有权是否保留，以及确认复位后的重启与资源回收。v1 PCIe 和 v3 专属路径需要对应硬件单独复测。

### TC 和 PPE 的调用边界

`mt76_wed_net_setup_tc` 传递 `TC_SETUP_FT` 或 `TC_SETUP_BLOCK`。`offload.rs` 处理命令类型、首次绑定、重复引用和最后解绑。Linux 负责按 netdev 查找、链表和对象分配。`nf_flow_table_offload_cmd` 的 `flow_block_lock` 写侧排除同时分发。`tcf_block_unbind` 在驱动移除回调后仍能回放删除命令，私有指针已清空时应返回 `-EOPNOTSUPP`。若 `tcf_block_bind` 在发布前失败，内核直接调用 `flow_block_cb_free`，此时由 release 回调回收私有对象。

`mt7915_wed_check_ppe` 和 mt7996 对应调用点从描述符提取 15 位索引。原版在 `mtk_ppe_check_skb` 检查 16,384 项表的边界之前已设置 MAC 头和协议。候选在两个边界用例中也更新协议，包括索引 16,384 和空 PPE。`pskb_may_pull` 保护短包。

[ARM64 测试](../../../packaging/kernel/wed/tests/lifecycle/run.sh)核对原版 `mtk_wed.c` 摘要并提取四个回调，在同一内核依次执行原版和 Rust。两个容量各验证 v1、egress 和不支持的类型被拒绝，重复绑定只发布一次，首次解绑后仍可分发，最后一次解绑后拒绝回放。另测候选的短包、超宽索引、溢出和绑定回滚。测试使用真实的 skb 和 Linux block API，替代最终的 PPE 操作。台架仍须观察真实 flowtable 建立、撤销、计数增长和软件回退。
