# PPE 实验：已执行和不能推断的部分

[最初模型](plan.md) · [决策](../../decisions/0106-ppe-flow-ownership.md) ·
[复现](../../../packaging/kernel/ppe/README.md) · [同板门槛](qualification.md)

## 基准与方法

以 owrt-rs `4e099f8d93581a6b982babdff54588fa8ff59e05` 为基线。
[OpenWrt](https://github.com/openwrt/openwrt/tree/981c978eff636fc7d81f0ed17b00e2a6317c949a)
+ [Linux](https://github.com/gregkh/linux/tree/v6.12.112/drivers/net/ethernet/mediatek)
以本分支的 [参考脚本](../../../packaging/kernel/ppe/tests/reference.sh)
锁定归档，按 backport → pending → hack → mediatek 顺序、零 fuzz 应用相应补丁，
再核对最终文件。尤其不能用主线替代 736-03/04/05 后的计数和清零行为。

* [官方 SDK](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/)
  SHA256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`，
  .config `8ff48edf1af6d91767d3e12e92589bfa977b2df172be5480b3af737b6cb43484`，
  Module.symvers `b92ea953d63a9823dc863083bc78ebda5bbcf4e1237656627713acfe990f5fb0`。
* ARM64 QEMU virt 双核、256 MiB、无 NIC 和磁盘。分别提取官方 AX3000T
  25.12.6 和仓库 v0.4.1 的 kernel，两者解压出的 Image **相同**
  `a283797697b02dde89c70260c1d0ac350edd1e6360e1c04e2b743a4228f5f0ba`，
  所以是重复性检查，不是两款独立内核，也没有启动其原 rootfs。
  [boot.sh](../../../packaging/kernel/ppe/tests/linux/boot.sh) 校验外层 SHA，
  使用私有 initramfs、来宾 finit_module/delete_module 和 ramoops。
* 差分模块同时编入 C 原函数和完整候选，真实 Linux DMA 分配、devres、锁、
  XArray/rhashtable、flow_rule、skb 和 seq_file。仅设备寄存器、时钟、
  MIB 数据、转发路径与 WED 租约为夹具。原 C 每引擎都有独立的 L2 表，
  整个 eth 的 cookie 表只需初始化一次；测试不故意重复初始化使其泄漏。
  非测试的完整以太网对象另由 Kbuild 独立编译和复链。
* 两种内核输入均通过。下面每项只算一轮，不能把重复启动乘二当覆盖率。
  计数不含额外的 16K 满表对照。原 C 与 Rust 采用同一组确定性输入，
  不从 Rust 输出生成预期值。

## 第一轮内核证据

| 断言 | 结果 |
|---|---|
| v1/v2/v3，IPv4、IPv6、桥、TCP/UDP、NAT、VLAN、PPPoE、DSA、WDMA | 4,320/4,320 个 80/96/128 B FOE 输出与撤销后字节相同 |
| 接口启动、MTU、重置、停机、再启动 | 1,931 次写入的顺序、偏移和值相同；两个实际 DMA 地址字段仅归一化数值 |
| FLOW_CLS_STATS、重复查询与时间戳回绕 | 8,642 次新增量相同；lastused 允许两个调用之间的实际 jiffies |
| debugfs entries / bind | 278 次，275 次逐字节相同；3 个复用 UNB 槽原 C 暴露旧流计数，候选只将计数清零，其余前缀逐字节比对 |
| 缺关键字段、动作/协议不支持、WED 拒绝 | 33/33 错误码一致，未残留 cookie；另测三个 WED 索引在申请成功后分配失败时全部归还 |
| 候选额外断言 | 2,048 个桥子流，头中尾过期、桥替换、旧 cookie 删除、WED MAC 偏移、失败重试；16 位 tick 回绕、静态位/非法槽、串行读超时后 64 次调用不覆盖、busy → 失败 → 恢复 |
| 生命周期 | 双绑定、两次解绑、额外解绑，模块成功加载、卸载、关机；无 Oops/BUG/内核 WARNING |

**能推翻原始算法的两个夹具**（不等于已在真机触发）：

1. 从 C 实际哈希找到每组四个不同键，77,180 次候选填满 16,384 个 way。
   硅片不自行老化时，原 C 在线性遍历时会丢掉同组此前条目的归属：
   全部 cookie 销毁后，原 C 仍有 12,288 个 BIND 位，候选为 0。
   这不代表真机有同样数量的残包或持续转发。
2. 一次 1,234 B 计数已经上报；令该 way 失效，再读两次。第二个失效窗口
   原 C 重复上报 1,234 B，候选为 0。用两个读者交错检查 debugfs 不窃取 TC 增量。

## 成本账本

每个 MT7981 的 FOE+MIB 始终为 1,835,008 B，每芯片两个引擎。
第一轮固定软件请求量（不含共享对象、rhashtable 本体外部存储及页取整）：
C 控制块 32,992 + 32,768 B hlist 头 + 262,144 B accounting；
Rust 控制块 128 + 131,080 B 状态。固定差为 **196,696 B/引擎**。
状态末尾 8 字节触及额外一页，故不能直接称实际少了该数字。

| 活跃 IPv4 规则 | 原 C 规则 ksize 和 | Rust 第一版规则 ksize 和 | Rust 另计 XArray 节点结构字节 |
|---:|---:|---:|---:|
| 2,048 | 524,288 | 393,216 | 19,584 |
| 4,096 | 1,048,576 | 786,432 | 39,168 |
| 8,192 | 2,097,152 | 1,572,864 | 76,608 |
| 16,384 | 4,194,304 | 3,145,728 | 151,488 |

该表是来宾内核实测的部分分配，不是 RSS 或 MemAvailable。未扣 C 的动态
rhashtable、未加两侧 slab 元数据、临时 resize/RCU、devres、页表和碎片。
第一版一个桥规则和 2,048 个子流 ksize 和为 131,264 B；XArray 另 20,160 B。

[对象命令](../../../packaging/kernel/ppe/tests/objects.sh)以 SDK 外部复合对象模式
建同一配置下的完整 mtk_eth + mtk_wed_ops。首轮 GNU size text：原 WED 下 C
120,971 B，Rust 126,431 B；#84 (`856e95de`) 下 C 134,090 B，Rust 139,275 B。
这里**体积增加**，路径长度等也可影响只读字符串；不是压缩镜像占用。四组无 PPE/WED
未解析符号，Rust 无 SIMD/FP 寄存器、外部 panic 或用户态依赖。#84 组合只验证到
这一层，不证明实际代际切换或无线互通。

### 反思与下一轮

满表 ksize 说明第一版还卡在 192 B 档。预测把只用作动作的模板收至
72 B，可使规则进入 128 B 档，16K 条再省 1 MiB 规则空间。若打包/解包令
FOE 或延迟回退就撤回。其次要检查每次查空表时获取所有 BH 锁的成本和挂起
MIB 读对尾延迟的影响。不能用 TCG 时间外推 Cortex-A53。

## 第二轮：动作模板和内建内核

第一版仅为最后写入 FOE 保留了 128 B 完整镜像。改为保留至多 10 个键字、
一个 IB2 和 7 个输出字：IPv4 重用闲置前缀存 NAT 后的元组，NETSYS v2 的
winfo 与 v3 的 w3info 互斥。绑定时按 SoC 展开，桥子流仍从学习项继承
未定义为动作的字节。不是减小硬件表或截断可卸载的字段。

同一客体和输入，重新核对每个字节、撤销、MIB 和调试输出。2/4/8/16 K
项 ksize 和依次 262,144 / 524,288 / 1,048,576 / **2,097,152 B**，
XArray 空间与第一轮相同；单桥加 2,048 子流为 131,200 B。
此处的优化量仅限规则分配档位；展开成本的板上延迟仍未知。

[full.sh](../../../packaging/kernel/ppe/tests/linux/full.sh) 另把 C/Rust
分别真正内建到 Linux Image，而不是将测试模块当作集成构建。两个无测试
钩子的 Image 均启动并通过首轮差分；两个带独立 late initcall 的 Image 再
直接检验 TC 在 PPE1 安装、RX 第四个 way、IPv4 SNAT、三次串行读（先清、
4,096 B/4 包、空增量）、从 PPE0 查询/删除、失效和停止回收。两侧均为
PPE-DIRECT rc=0 reads=3。这里使用真实 DMA 申请、编译出的 readl/writel、
Linux 路径和锁，但寄存器是 RAM，另一 vCPU 代为完成串行请求。
未模拟 FE 算法、DMA 一致性、射频、硬件中断或整机业务。

第二轮干净复建（C / Rust，固定编译时间、主机名、用户名和版本号，KCFLAGS=-g0）
得到的 vmlinux GNU size text 为 10,358,761 / 10,366,737 B，data
2,700,576 / 2,700,552 B，bss 均 317,072 B。未压缩 Image 恰好都为
13,336,584 B，SHA256 分别为
`ae280509c694dc96dcb9b071b27bf37437d40f2f416f640965cda262f4c67644`、
`4ac5cc9ebaf3fea22cfda5ea232700be659f3e62f33a19d8b4d28b73304f3e45`。
对齐掩盖了可执行段开销，不能由相同长度断定 Flash 不变。
