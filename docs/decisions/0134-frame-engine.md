# 0134：MT7981B Frame Engine 的归属和交付边界

**状态：仅约束显式选择的 [FE 候选](../../packaging/kernel/fe/README.md)，不启用或批准发布。** 行为基准是 OpenWrt 25.12.6 按 Filogic 补丁处理后的 Linux 6.12.112，不是未打补丁的上游。外部基准为官方镜像 H 和项目 v0.4.1 V。只对 AX3000T 原分区布局、AN8855、MT7981B 做资格审查。

## 选择

[已有设备研究](../platform/mt7981b/hardware-engines-and-datapath.md)表明 NETSYS v2 的 CPU 路径和卸载路径不能共用一个吞吐分母。保留片上描述符位置、TX 和空闲队列各 2,048 槽、RX 配置 512 槽、双 PPE、BQL、动态中断调节、页池及原有卸载特性。不把增加 RSS 队列、绑定 CPU、缩环或换无线缓冲策略当作 FE 重写的一部分。

Linux 保留设备模型、phylink、NAPI、skb、同步原语和回调 ABI；只读 SoC 表仍从锁定源码导入。Rust 选择器移除 `mtk_eth_soc.o`，由一个 FE 实例管理端口、共享 DMA、链路、硬件和统计。C 适配层不是第二份 FE。普通配对保留原 PPE、WED 算法，Rust FE 对它们有配套的生命周期改动。独立 Rust PPE 或 WED 被选中时由对应提供者处理自己的状态；装配次序 WED、PPE、FE。不得叠加两套流表、WED 注册表或硬件所有者。

## 有意不照搬的行为

| 调用边界 | 对调用者的承诺 | 回归证据入口 |
|---|---|---|
| 两个 MAC、ndo_open/stop 与 XDP | 只给成功打开的端口记账，最后一个关闭才停共享环。按 netdev 保存程序引用，不让一端的挂接或解除改变另一端的程序；共享 DMA 方向须覆盖全部使用者。 | [端口状态](../../packaging/kernel/fe/tests/control-fault.rs)、[独立接收入口](../../packaging/kernel/fe/tests/linux/direct-xdp.h) |
| 内核批量发送、BQL、NAPI | 已发布但延迟通知的 TX 批次不能依赖下一次调用才前进。回收 XDP 帧也消耗轮询预算，不能用纯 skb 的 BQL 统计替代实际回收工作量。 | [QDMA](../../packaging/kernel/fe/tests/linux/direct-qdma.c)、[TX 所有权](../../packaging/kernel/fe/tests/tx-ownership.rs) |
| 停队、复位、WED 绑定、PPE 退役 | 关中断并等轮询结束后仍要分别确认 DMA 和 PPE 已停。未确认时宁可保留资源、阻止重用或重开，也不把旧映射交给另一个设备。复位失败不能直接进入 DMA 启动。 | [控制路径](../../packaging/kernel/fe/src/control.rs)、[表归属](../../packaging/kernel/fe/tests/table-host.c)、[WED 边界](../../packaging/kernel/fe/tests/wed-lifetime.py) |
| 配套提供者与模块接口 | 对照两侧显式选同一组提供者。WED 采用原容量，要求同步打包匹配的 mt76 栈；不得把 C 无线模块和新 WED 混用。对照的 C 指 FE 算法，启用配套提供者时还包括它们的必要接口改动。 | [组合输入](../../packaging/kernel/fe/openwrt/companions.sha256)、[构建顺序](../../packaging/kernel/fe/openwrt/companions.mk) |
| 源码构建、模块和项目控制包 | 新内核与 kmod 同源成套；配置相同也不混装。V 的旧控制包不能继续覆盖源码构建中已应用 910 的模块。仅在临时组包中移交文件归属，正式迁移须另行审查。 | [源码配对](../../packaging/kernel/fe/tests/openwrt-pair.py)、[离线整包](../../packaging/kernel/fe/tests/openwrt-image.py) |

上述选择不承诺更快。静态体积、分配请求、分配器实际开销和整机可用内存要分开报告。模拟软件开销仅用于筛选；[构建证据](../reviews/fe/README.md)与[同板验收](../reviews/fe/board.md)不能相互代替。默认分支仍按原 C 流程构建，回退是完整匹配的已知良好内核、模块和用户态，不热换单个模块。
