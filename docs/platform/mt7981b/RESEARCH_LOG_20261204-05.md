# MT7981B 软硬件协同研究记录（2026-12-04 至 12-05）

这一轮由 Gemini（Antigravity）自主探索，Claude 值守评审、纠偏和代用户做设备决策，用户最后拍板。本文记录：这轮查了什么，发现了什么，哪些结论被推翻、怎么推翻的，最后改了什么、为什么改。细节和原始数字在同目录的知识库里，本文负责把线索串起来。

| 去哪看 | 内容 |
|---|---|
| [README.md](README.md) | 平台身份、整机 CPU 账本、候选总表、**勘误日志 C1–C15**（每条被推翻结论的原证据） |
| [hardware-engines-and-datapath.md](hardware-engines-and-datapath.md) | 非一致性总线、NETSYS/PPE/QDMA、双向逐跳链路、WED/WO、EIP-97B |
| [cpu-microarchitecture-isa.md](cpu-microarchitecture-isa.md) | A53 微架构、勘误、musl、PMUv3 实测 |
| [optimization-opportunities.md](optimization-opportunities.md) | S1–S7 方案、预测与实测并列、否决清单、开放问题 |
| `private/research/gemini-mt7981b-20261204/`（不进 Git） | 完整对话库 `conversation.db`、全文导出、Claude 发出的全部引导消息、每轮最终报告 |

## 1. 出发点

Rust 重写到 v0.3.3 之后，11 个 Rust 常驻进程合计只占双核容量的 0.063%。继续抠控制面已经没有意义。这一轮把问题换成：这台 MT7981B 的 CPU 和延迟到底花在哪，硬件里有哪些能力没用上，软件和硬件哪里错配。

## 2. 时间线

| 阶段 | 做了什么 | 结果 |
|---|---|---|
| 12-04 v1 | 建平台知识库：SoC、时钟树、内存、引擎、驱动 | 有一批结论后来被推翻（C1–C6） |
| 12-04 v2 复核 | 每条结论落回证据；累计计数换算成真实负载速率；42.2 天整机 CPU 账本闭合到 99.05%；只读双向实载剖析（415 Mbps 下行、252 Mbps 上行） | 推翻 `DLY_INT` 中断风暴、`MTK_RSS`、ring 大小等判断 |
| 12-04 实验批 1 | 只改运行时状态：S1（GRO）和 S2（IRQ/RPS）分开 ABBA，再做同吞吐组合 ABBA | S1、S2 各有正收益且能叠加；拆核方案 S2-M1 证伪 |
| 12-04 夜 | oracle 上用与现网一致的 SDK 构建研究产物：S3c、S3d、S3e 三个独立模块变体，PMUv3 研究内核，S4 原型 | 软件路径预算账：就算全部成功，也远不如硬件卸载 |
| 12-05 A | Phase A（S1+S2）固化上线 | 上传 CPU −12%～−16%，饱和 p95 −29%～−44% |
| 12-05 B | S3c、S3d、S3e 逐个 `/tmp` 模块热替换 ABBA | 机理都成立，整机 CPU 收益都落在噪声里，不并入 |
| 12-05 C | 刷 PMUv3 研究内核，硬件计数器审计 | uTLB 不是瓶颈；`LD_DEP_STALL`、`IC_DEP_STALL` 最高 |
| 12-05 S4 | HFO+WED 真机实验：微秒级三腿切分、EDCA、20 档 WO 固件超时扫描、TID 迁移、2×2 因子、硬件环追踪 | 找到并修好上游 mt76 的 A-MSDU 孤儿子帧缺陷 |
| 12-05 收尾 | v0.3.3 内核 + 12 行 mt76 补丁的生产候选刷机验收；用户选定方案 5 | 路由器日常运行 HFO+WED+P1l |

## 3. 主要发现（事实）

**整机 CPU 账本（42.2 天，闭合 99.05%）。** `netmon.sh` 和它的孤儿进程占全部 busy 的 58.4%。校园网 60 秒 DHCP 租约每 30 秒续租一次，级联开销占 14.3%。数据面线程、中断和 hostapd 合计 24.5%，Rust 控制面不到 1.1%。空闲时路由器 70% 以上的 CPU 花在后台脚本上，重载时才轮到数据面。

**双向数据链路。** 下载时 WAN 进来的包被 GRO 聚合 1.94 倍，到 `phy1-ap0` 又被全部软切回去。上传时 Wi-Fi 侧 GRO 2.15 倍，再由 `eth0` 硬件 TSO 切分。按同吞吐逐跳单包核算，`eth0` 发包 4.70 µs/包，比 Wi-Fi 发包的 10.93 µs/包便宜 2.3 倍。上传每 GiB 更贵，真实原因是 5G RX（`mt76/dma.c` 每包无条件同步 1,728 B 非一致性 DMA）、3.4 倍的 TASKLET、2.5 倍的 IPI1，加上服务器回来的大量反向 ACK。

**中断、IPI1、TASKLET。** 高负载下 `mt7915e` 中断每次已经自然聚合约 25 个包，CPU 占比不到 0.8%。CPU1 上大量 TASKLET 来自 `mt7915_irq_enable()` 每次 NAPI 结束都无条件重新调度。CPU1 的 IPI1 闭合到 98.8%：`eth0` RPS 加 Wi-Fi NAPI 线程的跨核唤醒。

**2.4 GHz 邻区噪声。** 2.4G 没有数据包时，`napi/phy0-7` 和 hostapd 仍然每秒唤醒约 98 次。源头是硬件 `MT_WF_RFCR` 没有过滤邻区信标，hostapd 每次处理管理帧又会经 `libnl-tiny calloc(16K)` 和 musl `munmap` 产生缺页，42 天累计 4,730 万次 minflt。

**A53 硬件计数器（PMUv3）。** 这块 SoC 的 PMU 没有接中断，32 位计数器会静默回绕，必须 250 ms 以内轮询读取。转发路径真实 IPC 是 0.31–0.49。`LD_DEP_STALL` 占 25%–48% 周期，`IC_DEP_STALL` 占 14%–39%，两者跨流水级重叠，不能相加。uTLB 不足 2%，不是瓶颈。

**硬件能力。** 不用 `mtk_hnat`，原生 Linux 6.12 就能走 `PPE → QDMA(SCH2) → WDMA0`。WED=Y 时可以安全在线 `rmmod` 解绑。EIP-97B 没有 ChaCha20/Poly1305，帮不了 WireGuard。

**HFO+WED 尾延迟的两个分量。** 硬件卸载让路由器 CPU 降 72%–86%，但满载时 TCP 建连 p95 会涨到 69–104 ms。逐步拆解后，这其实是两个独立的问题：

1. **空口 EDCA 争抢。** AP 自己的 AC_BE 发包参数太激进（原厂 `tx_queue_data2_burst=2.0`），客户端的上行抢不到空口。AP 侧改用 P1l（aifs=4、cw=31/255、burst=0）后，饱和下 `TCP_BK` p95 从 34.9 降到 11.4 ms，CPU 又降了 21%–26%。另一条路是改信标下发给客户端的 `wmm_ac_be_*`，但在 `country DE` 的 ETSI 规则下，hostapd 会把它钳在 3/4/10，只有 `txop_limit` 能真正写进信标，而且试过没用。
2. **mt76 A-MSDU 孤儿子帧（上游驱动缺陷）。** 客户端会把发往主机的包和应当由 PPE 卸载的 TCP ACK 打进同一个 A-MSDU。WED 的 RTQM 把带 `last_amsdu` 的 ACK 交给 PPE，只把前半个子帧交给主机。`mt76_rx_release_burst()` 把这半个子帧挂在 `phy->rx_amsdu[q]` 等后半，而 NAPI 结束时从不刷出。在 WED=Y 下，唯一负责刷出的重排路径又被跳过了。结果是这个包一直等到下一个发往主机的包到来：平台值 81–99 ms，流量稀疏时可达 1 秒。修复在 `mt76_rx_poll_complete()` 里：WED 或 NPU 活跃时，把滞留的子帧刷出去，共 12 行，保留 CVE-2020-24588 的校验。稀疏流 max 从 1,012 ms 降到 10.3 ms。截至 openwrt/mt76 `f79265b490` 和 Linux master，上游都还没修。

## 4. 被推翻或修正的结论

逐条证据见 [README.md §4](README.md) 的 C1–C15。下表按“原来怎么认为 → 怎么发现不对 → 现在的结论”整理。

| # | 原来的判断 | 怎么发现不对 | 现在的结论 |
|---|---|---|---|
| C1 | `eth0` RX 环 2,048 描述符 | 漏看了 OpenWrt 补丁 `738-01` | 512 描述符，page_pool 约 2 MiB |
| C2 | `mt76-tx` 线程 0 CPU | `/proc/<pid>/stat` 按空格切分，线程名里的空格导致错位 | 实耗约 3,290 CPU-s；Wi-Fi 与以太网线程比 5.38:1 |
| C3 | `DLY_INT` 关闭造成中断风暴，列为一级优化 | 把累计次数换算成负载下速率 | 95% 的中断来自空闲期 2.4G 邻区噪声；高载时已自然聚合。改去治理 OBSS（S3a）和冗余 tasklet（S3c） |
| C4 | IPI1 大部分来源不明 | 读调度器源码，`wake_up_process` 跨核唤醒会发 IPI1 | 闭合到 98.8%：RPS 加 NAPI 线程跨核唤醒 |
| C5 | 上游已有 `MTK_RSS`，值得移植 | 查 Linux master 和 OpenWrt main | 都没合入；1G WAN 下 `eth0` NAPI 也不是瓶颈 |
| C6 | 启用 PMU 必须先找到未公开的中断号 | 读 `arm_pmu_platform.c` | 不填中断也能计数；现网关闭是因为顶层 Kconfig 覆盖，DTS 也缺节点 |
| C7 | 推断现网 `rx-gro-list` 默认关闭，打开能省下载 CPU | 实机读 feature 位 | 默认就是开的。下载端开着有利；上传端 `phy1-ap0` 关掉反而省 9%–14% |
| C8 | S2-M1 拆核能砍掉 85%–95% IPI1，省 8%–15% CPU | 实验批 1 ABBA | 下载 CPU 反升 10.9%，`mt76-tx` 涨 53%。只把 IRQ 移到 CPU1 时 CPU 中性，但饱和 p95 降 29%–44%。锁争抢机理标为推断 |
| C9 | S3c 初版和 PMU 镜像初版 | 碰设备前的对抗自查 | S3c 初版复位后会永久屏蔽中断；PMU 镜像初版关了 `ALL_KMODS`，会静默删掉约 150 个内置选项。都在上设备前修掉 |
| C10 | S3a 无条件丢弃邻区信标；上传贵是因为 `eth0` 发包慢 | 读 mac80211、hostapd 源码；同吞吐逐跳核算 | 无条件丢弃会破坏 BSS Color 和 OLBC 保护，改成占空比过滤；上传贵的真因在 5G RX 和 IPI |
| C11 | B 阶段“全程 dmesg +0”，±2% 写成方向性结论 | Claude 查 logread：9 次 `rmmod` 共 54 条 WARN；窗口只有约 11 秒、n=2+2 | WARN 是上游 `mt76_dma_cleanup()` 漏了 `napi_disable`，原厂模块同样触发；小于组内波动的差值一律按噪声处理 |
| C12 | uTLB 是主瓶颈之一；S2-M1 在任何负载下都让 `mt76-tx` 暴涨 | PMU 实测 | uTLB 不足 2%；+53% 只出现在近饱和突发下 |
| C13 | HFO+WED 尾延迟来自下行 RED 水线和 token 池排队（10-18 报告、知识库 v2、PR #7 都这么认为）；单次 820 RPM 优于 SFO | nft 微秒时间戳切出三段延迟；四路隔离；networkQuality ABBA 复测 | 延迟全部在上行 SYN 那一段，不在下行。RED、ct256k、QDMA 整形都无效。820 RPM 是单次波动 |
| C14 | 上行尖峰只有一个原因：空口 EDCA 饥饿 | P1l 治好 BK，BE 仍留一个 81–88 ms 平台 | 是两个独立分量；第二个先被推断为 WO 的 BA 老化超时 |
| C15 | 剩余平台来自 WO 固件 100 ms 老化或 Mac 网卡排队 | 20 档 WO 固件超时扫描纹丝不动；WED=N/SFO 对照；TID 迁移；`Q2H` 间隔定律；硬件环追踪 | 真因是 mt76 A-MSDU 孤儿子帧，12 行修复 |

此外还有几处过程中的口径纠正，没有单独编号：

- **跨吞吐不能直接比 s/GiB。** 两组上传吞吐差别大时，每 GiB CPU 不可比，必须在同吞吐下做 ABBA。
- **没直接测到的机理要标成推断。** 例如 `fq.lock` 争抢、Mac 网卡发送环 TXOP 饥饿。后者标为“推断-排除法”。依据是：没有大象流的 BK 反而比 BE 更差，这支持空口竞争的解释。
- **RPM 样本太少。** 方案 4 n=3、SFO n=4，区间重叠，不能写“冠军”或“+35.6%”，只能写“中位数高于 SFO，区间重叠，不下结论”。
- **`*_DEP_STALL` 不能相加。** 早期写成“60%–79% 周期在停顿”，改为逐项列出占比，并注明可重叠。
- **S4 一度重复造轮子。** 研究分支从 PR #7 之前分出，看不到 main 上已有的 RED 补丁，又写了一份。之后改为以 #7 为底叠加新东西。

## 5. 否定结果（同样有价值）

| 方向 | 结果 |
|---|---|
| S3c 去掉冗余 `irq_tasklet` | TASKLET 精准减半，但 NAPI 多了一次 MMIO 读，整机 CPU 在噪声内 |
| S3d RX 按实收长度做 DMA 同步 | 目标线程零变化 |
| S3e `tx_free_done` 惰性唤醒 | `mt76-tx` 唤醒 −36%，但 `napi/phy0-12` 涨 6 个百分点，相互抵消 |
| S2-M1（`eth0 rps=0` 拆核） | 下载 CPU +10.9% |
| PR #7 RED 水线、ct256k、QDMA SCH2 | 卸载满载下都压不低 BE p95 |
| `wed_tx_tokens` 缩容 | 512 触发 `vld=rsv=4` 死锁；2048 因 WA 固件写死 `token_start=4096`，吞吐塌到 77–86 Mbps |
| 信标 `wmm_ac_be_*`（路径 2） | ETSI 钳位，只剩 txop 能改，没改善 |
| WO 固件 BA 老化超时 | 10 ms 到 200 ms 四档，max 不变 |
| `DLY_INT`、`MTK_RSS`、EIP-97B 加速 WireGuard、关 `SW_TTBR0_PAN`、外层 netdev 的 GRO 旋钮、`--fix-cortex-a53-843419`、在 oracle 大核上筛选 A53 热点 | 均有源码或实测依据否决，见 [optimization-opportunities.md §3](optimization-opportunities.md) |

结论：软件微补丁在这块 SoC 上没有超过 2% 的可分辨 CPU 收益。软件路径的红利几乎全部来自 Phase A。要让 CPU 降一个数量级，只能靠硬件卸载，前提是先把卸载带来的尾延迟修掉。

## 6. 落地的改动与理由

| 改动 | 为什么 | 证据 |
|---|---|---|
| **Phase A**：5G AP `rx-gro-list=off`；Wi-Fi IRQ 绑 CPU1 | 上传少一次 fraglist GRO/GSO 切分，改走 `eth0` 硬件 TSO；IRQ 和 Wi-Fi NAPI 同核，减少跨核唤醒 | 同吞吐 ABBA：上传 CPU −12%～−16%，饱和 LAN p95 DL −29%、UL −44% |
| 5G AP 按 5 GHz wiphy 识别，不写死 `phy1-ap0` | 模块重载后接口名变成 `phy19-ap0`，hotplug 匹配不上 | 现网 `wifi down/up` 后自动恢复 |
| IRQ 亲和性不依赖 ethtool | 刷机后 overlay 里的 ethtool 丢了，连带 IRQ 设置也没生效 | 两个设置拆成独立函数 |
| WED 开启后 IRQ 号会变（84→74） | 脚本按 `mt7915e` 名字查 IRQ 号，不写死 | 方案 5 开机日志：`applied IRQ 74 (mt7915e) smp_affinity=2` |
| **mt76 补丁 `910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch`** | 修掉上游 A-MSDU 孤儿子帧滞留 | 稀疏流 max 1,012→10.3 ms；生产候选 30 分钟 0 WARN |
| **`owrt-s4` 开关**：`/etc/init.d/owrt-s4 enable p1l\|stock` / `disable` | 把 WED 模块参数、fw4 HFO、5G AP P1l EDCA 三处配置收成一个开关 | 方案 4、5 与 SFO 同机 ABBA |
| P1l 参数（aifs=4、cw=31/255、burst=0） | 让 AP 的 BE 发包更保守，把空口让给客户端上行 | 硅片寄存器读回确认在 WED=Y 下生效；BK 饥饿清零 |
| 镜像带 ethtool | Phase A 需要它，sysupgrade 会清掉 overlay 里装的包 | — |
| 日常默认用方案 5（用户 12-05 选定） | 饱和 BE p95 7.9 ms（SFO 15.0），CPU 3.1 s/GiB（SFO 21.5，−86%） | 代价：多占约 30 MiB 内存 |

## 7. 方法和流程上的教训

- **死手先行。** 管理通道就是 Wi-Fi，改坏了人和 AI 一起断网。死手要以客户端连通为准：路由器 ping Mac，连续 45 秒不通就回滚，总时限 300 秒。最初用 900 秒固定时限，16:23 那次出事等了 13 分钟才回滚。
- **设备名要从设备上读。** `reload_wed.sh` 写的是 `lan1`、`eth1`，这台机器上不存在，那一轮 HFO 根本没开，数据作废。
- **报告要覆盖全过程，不只是测量窗口。** “dmesg +0”只覆盖了测量窗口，卸载期间的 54 条 WARN 被漏掉了。
- **短窗口 ABBA 要写时长和样本数。** 11 秒、n=2+2 的窗口里，±3% 以内的差值都是噪声。
- **sysupgrade 会丢掉 overlay 里装的包。** 刷机前后用户态并不等价；ethtool、ip-full 要么进镜像，要么刷机后补装。
- **残留不等于功能。** v0.3.3 上的 `wg0` 是早先 WARP 实验手动建的，42 天没重启才留着，没有配置会在开机时创建它，所以不需要恢复。firewall 里 `list device 'wg0'` 这一条留不留由用户决定。
- **短连接探针会撑满 conntrack。** 一次探针脚本把表撑到 15,022/15,360，后来改用 keep-alive。
- **研究分支要从最新 main 分出，或者先读 main。** 否则会重复造 main 上已有的东西（RED 补丁）。
- **单次好结果要复测。** 820 RPM 在 ABBA 下没站住。

## 8. 没做完的和开放问题

- S3a（2.4G 邻区信标占空比过滤）、S3b（libnl-tiny 复用 RX 缓冲）：补丁已构建，还没上设备。
- S5（`netmon.sh`、30 秒 DHCP 级联）、S6（conntrack 表满、safexcel 优先级）：归因已闭合，用户要求本阶段暂缓。`netmon.sh` 留不留由用户决定。
- mt76 补丁草稿还没发到上游。
- PR #7 的 RED 水线补丁假设已被 C13 推翻，但补丁默认值与原厂一致，留在 main 上不影响行为。
- 开放问题：hostapd 唤醒里信标和 Probe Request 的精确比例；`swiotlb` 高水位的调用点；原厂 BL2 的 DDR3 实际频率；PMU 采样所需的中断号。

## 9. 原始材料

`private/research/gemini-mt7981b-20261204/`（不进 Git）：

| 文件 | 内容 |
|---|---|
| `conversation.db` | Antigravity 对话库原件（2,845 步） |
| `thread-full.txt` | 全部用户消息、Gemini 回复、后台任务输出、错误的文本导出 |
| `steering-messages.txt` | 用户原始任务和 Claude 发出的全部引导、纠正、授权消息 |
| `round-reports.txt` | 每次引导前 Gemini 的最后一份报告 |
| `dump_all.py` | 导出脚本（`python3 -I dump_all.py conversation.db`） |

研究分支提交：`research/mt7981b-datapath`，从 `d097f4a1` 到 `0b0691be`。
