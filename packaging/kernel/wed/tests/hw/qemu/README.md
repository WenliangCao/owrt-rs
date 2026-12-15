# 在 ARM64 Linux 验证 WED IRQ 和寄存器访问

在 Oracle 或 CI 上运行。`LINUX` 指向已打 OpenWrt 25.12.6 补丁、未安装 Rust 驱动的 Linux 6.12.112。第一次运行时，选一个新的 `GUEST` 目录来构建[诊断内核](../../qemu/kernel.sh)。已有这一内核可直接执行第二行。

```sh
packaging/kernel/wed/tests/qemu/kernel.sh "$LINUX" "$GUEST"
RUSTUP_TOOLCHAIN=1.100.1 packaging/kernel/wed/tests/hw/qemu/run.sh "$GUEST"
```

测试在临时源码副本安装默认配置，通过生产 `wed.mk` 编译全部 WED 对象。三个以太网入口在测试中禁止调用。参考侧从校验过的 `mtk_wed.c` 提取 `mtk_wed_set_ext_int`、`mtk_wed_irq_get` 和 `mtk_wed_irq_set_mask`。候选侧调用 `lib.rs` 的 IRQ 入口、`hw/irq.rs` 和 `access.c`。模块只由来宾 PID 1 加载和卸载。`WED-IRQ-PASS` 及无内核告警的启动日志表示通过。

Oracle 双核 Cortex-A53 QEMU 验证通过。Linux 使用 `irq_work` IPI 触发 `generic_handle_irq`，由 `dummy_irq_chip` 分发给 `request_irq` 注册的硬中断处理函数。它先屏蔽中断并调度 tasklet，tasklet 再次屏蔽、读取并确认状态，在持有调用方自旋锁时恢复掩码。内核启用 lockdep 与 `DEBUG_ATOMIC_SLEEP`。

* `fast_io` 的寄存器回调记录每轮 13 个访问的顺序、地址和值。状态寄存器模拟写一清零。在读和写之间加入另一个中断位，确认这个位和未选中的常规中断保留。
* `regmap_init_mmio` 使用 Linux MMIO 后端把 ACK 写入 RAM，逐轮比较返回值和整个寄存器窗口的最终值。RAM 会保留最后写入值。另验证读改写、访问错误和轮询超时，以及 WDMA、AXI 和 PCIe 窗口的对齐、端点和 32 位地址边界。
* 两个后端各覆盖 3 个 WED 版本、活跃流有无、32 个单独的请求位和全零及全一掩码，共 408 组差分。另有 24 组在已记录 `-EIO` 或 `-EHWPOISON` 后请求重开中断，确认掩码保持为零。这里显式给参考侧下发零掩码，单独检验 Rust 的错误策略。
* `fast_io` 的 18 组故障交错在 tasklet 首次检查成功后，分别于外部掩码写入、读回或常规掩码写入时发布 `-EIO`。回调返回前必须撤销重开，两个掩码均为零。参考侧显式追加关中断操作。这个注入只检验指定的顺序，无法验证真实的跨核可见性。
* v2 的两组 NAPI 测试分别在无流、有流时触发 RX 22 位。第一次 poll 用尽预算并模拟另一个 RX 事件。完成后 tasklet 必须发现这个事件并再次调度 NAPI。最终每组三次 poll、三次 tasklet、33 次寄存器访问，主 RX 掩码恢复。

另外在独立副本分别改为确认全部中断位、删除外部掩码写入后的读回、恢复 `cc8b0559d` 中只检查一次错误状态的 IRQ 入口。三次负对照都被夹具检出。测试没有加载 mt76，未运行硬件 DMA、无线收发或 WO 固件。真实中断时序、物理总线顺序、NAPI 负载、延迟和吞吐仍需在对应路由器验证。
