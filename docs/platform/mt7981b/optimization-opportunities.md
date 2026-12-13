# MT7981B 软硬件协同优化方案、成本模型与可证伪实验设计

返回总览：[MT7981B 知识库索引](README.md) · 微架构与指令集：[cpu-microarchitecture-isa.md](cpu-microarchitecture-isa.md) · 硬件引擎与双向链路：[hardware-engines-and-datapath.md](hardware-engines-and-datapath.md)

本文严格遵循 [RESEARCH_GUIDANCE_FROM_FABLE.md](../../RESEARCH_GUIDANCE_FROM_FABLE.md) 的方法论：**先以真实负载速率建立完整成本模型，再按“真实负载代价 × 收益确定性 ÷ 工程与风险成本”设计具备明确机制、量化预测与证伪标准的软硬件协同方案（S1–S7）**，并显式列出被第二阶段实测**降级或否决**的方向。

> **设备安全门禁提醒**：路由器默认只读。以下所有涉及修改路由器运行时状态、配置、驱动或内核的实验，**均须先经用户单独确认**；凡涉及内核、设备树或闪存刷写的改动须严格遵守 `AGENTS.md` 与 [RUNBOOK_AX3000T_RECOVERY.md](../../RUNBOOK_AX3000T_RECOVERY.md) 的恢复门禁。

---

## 0. 一屏决策页：路由器操作状态（A 已上线 / B1–B3 已收口 / C 已审计 / D(v0.3.3+`mt76` 生产候选) 全验收通过，默认关闭待用户拍板）

| 选项 | 执行命令（按需选一项） | 耗时 / Wi-Fi 中断 | 事前成功判据 | 硬停止条件（触发即中止/回滚） | 回滚 / 恢复路径 |
|---|---|---:|---|---|---|
| **A. 固化组合调优 `[已完成 · 已上线]`**<br/>5 GHz AP `rx-gro-list=0` + `IRQ 84→CPU1`<br/>*(低风险 · `/overlay` + `keep.d`)* | 已于 2026-12-05 执行 `deploy-datapath-combo.sh --host openwrt --keep-on-sysupgrade --yes`（含动态 5G wiphy 识别与 `wifi down/up` 验证）；`rollback-datapath-combo.sh --yes` 已端到端验通后重部署 | 已完成<br/>Wi-Fi 中断 **0 s** | **全部通过 `[事实-已实测]`**：① 动态识别 5G AP `rx-gro-list=off` + `IRQ 84(mt7915e)→CPU1(2)` 跨 65 s + 35 s DHCP 续租零漂移、窗口内 `dmesg +0`；② 客户端 HTTPS/IPv6/UDP DNS 全绿、`sysupgrade -l` 已收录；③ Apple CDN ±0.2% 齐速 `A-S-A`（`n=2/1`, `dt≈11.0 s`）：UL `246M` `dp s/GiB` **`21.97→18.46`（−16.0%，显著高于同组 4.1% 波动，且与 12-04 8 窗 ABBA −12.0% 互相印证）**、`IPI1 −32.6%`，DL `375M` 噪声内无退化 + `IPI1 −19.2%` | — | `sh tools/mt7981b/rollback-datapath-combo.sh --host openwrt --yes`（已实测 `ROLLBACK_COMBO_OK`，<10 s 免重启还原） |
| **B1. S3c v2 运行时 ABBA `[已实测 · 机理证实 / 净 CPU 落入噪声]`**<br/>`mt7915e-s3c.ko`（`8d7b355e...`）<br/>*(已还原 `/rom` 原厂模块)* | 已于 2026-12-05 完成脱离 `setsid` ABBA（齐速 UL/DL 各 `n=2+2, dt≈11.2–11.6 s`；饱和 UL/DL 各 `n=1+1, dt≈11.5–11.9 s` 单次抽检）并清理 `/tmp` | 已完成<br/>`/tmp` 剩余 `114 MiB` | **高信噪比机理 100% 证实，中载净 CPU 落入噪声 `[事实-已实测]`**：① `TASKLET/IRQ84` 精准压回 **`1.00:1`**（UL **−59.2%**、DL **−51.5%**、804M 饱和 UL **−60.8%**，`C1 sirq −1.9pp/−1.0pp/−5.7pp`）；② **但** NAPI 新增 MMIO 读致 `q3+q5 +1.0pp`，在短窗 `n=2+2, dt≈11.3 s` 下同组 `A1↔A2` 波动达 **3.7%–9.3%**，中载净 `dp s/GiB` 差值（UL `+0.5%` / DL `−1.8%`）**完全落入 ±2% 噪声地板内、与 0 无统计区分**；③ 测量窗口内 `dmesg +0`、0 丢包/0 尾延迟回退（注：每次 `rmmod mt7915e` 卸载本身触发上游 `mt76` 已知 6 条 `WARNING`，见下方说明与 §2.3.1） | 未触发安全硬停止；中载净 CPU 无可分辨收益，**不写 overlay、暂不并入镜像** | 已切回 `/rom/lib/modules/6.12.112/mt7915e.ko` 并清理 `/tmp` |
| **B2. S3d 独立运行时 ABBA `[已实测 · 否定结果 / 噪声内零收益]`**<br/>`mt76-s3d.ko`（`50e8d7af...`）<br/>*(已还原 `/rom` 原厂 3 模块)* | 已于 2026-12-05 完成脱离 `setsid` 加载及免断网原地 `rx_sync_len=0/1/1/0` ABBA（UL/DL 各 `n=2+2, dt≈11.2–11.7 s`；Idle `n=2+2, dt≈15.8–15.9 s`）并清理 `/tmp` | 已完成<br/>`/tmp` 剩余 `114 MiB` | **功能安全、CPU 收益否定 `[事实-已实测]`**：① 测量窗口内 `dmesg +0`、`0.0%` 重传、`0.0%` LAN 丢包；② **目标线程 `napi/phy0-10 + phy0-12` 无可分辨下降**（UL `16.88%→17.05%`、DL `16.12%→16.13%`，Idle `phy0-7` `0.47%→0.51%`），整机 `dp s/GiB` 差值（UL `+2.9%` / DL `−2.5%`）均小于同组 `A1↔A2` **6.3%–6.9%** 波动，**完全落入噪声**，触及事前 `<1%` 证伪门槛 | **按事前标准记为否定结果，不并入后续镜像**（未触及安全硬停止） | 已按序还原 `/rom/lib/modules/6.12.112/{mt76,mt76-connac-lib,mt7915e}.ko` 并清理 `/tmp` |
| **B3. S3e 独立运行时 ABBA `[已实测 · 唤醒机理与零停滞证妥 / 整机 CPU 否定]`**<br/>`mt7915e-s3e.ko`（`eecfe6ce...`）<br/>*(已还原 `/rom` 原厂模块)* | 已于 2026-12-05 完成脱离 `setsid` 加载及免断网原地 `tx_free_lazy_wake=0/1/1/0` ABBA（UL/DL/饱和 DL 各 `n=2+2, dt≈11.2–12.3 s` + 2.4G 检查）并清理 `/tmp` | 已完成<br/>`/tmp` 剩余 `114 MiB` | **零停滞与唤醒机理证实、整机 CPU 收益否定 `[事实-已实测]`**：① 高信噪比机理成立：上传 `mt76-tx` `vc/s` **`2,790→1,782/s`（−36.1%）**、`ACK/vc` **`1.40→2.42`（+72.7%）**，675M 饱和 DL AQL 零停滞（LAN p95 `38.8→30.4 ms`），测量窗口内 `dmesg +0`；② **但** `napi/phy0-12` 显著上升（DL `10.52%→16.70%`, `+6.18pp`）抵消了 `mt76-tx` 降幅，在同组 `A1↔A2` 波动 **2.9%–4.3%** 的短窗下，全机 `dp s/GiB` 差值（UL `−0.2%` / DL `+1.5%`）**完全落入噪声、无可分辨收益** | **按事前标准记为「机理证实、CPU 收益否定」，不并入后续镜像**（未触及安全硬停止） | 已还原 `/rom/lib/modules/6.12.112/mt7915e.ko` 并清理 `/tmp` |
| **C. 单变量 PMUv3 刷机采集 `[已完成 · 6 路零复用硅片审计收口]`**<br/>`native-eleven v0.3.3` + PMUv3（`9cf2835e...`）<br/>*(高门禁 · 刷写 `ubi_kernel+ubi`)* | 已于 2026-12-05 11:22 刷入 `9cf2835e...`；补装 8 个同 ABI `wg0` 侧车 kmod（含 `kmod-crypto-kpp`）与 `ethtool`/`ip-full`/`wireguard-tools`，修复并重部署 Phase A，刷新配置备份（`c2eae905...`）并删旧备份；以 `a53-pmu-stat-v2`（250 ms 防回绕轮询）完成 Exp 1–4 零复用审计并清理 `/tmp` | 已完成<br/>Wi-Fi 中断 **~2 min**<br/>`/tmp` 剩余 `114 MiB` | **全部通过且产出关键硅片真相 `[事实-已实测]`**：① `armv8_cortex_a53` 7 计数器 0% 复用可用，0 WARN / 0 Oops，11 Rust 服务与客户端健康全绿；② 实测 A53 转发真实 `IPC=0.31–0.49`，各流水级停顿事件独立占比以 **`LD_DEP_STALL`（25%–48% cycles）** 与 **`IC_DEP_STALL`（14%–39% cycles）** 最高（跨级可重叠、不可相加），`uTLB <2%` 证伪非主瓶颈；③ 硬件实证 `wan rx-gro-list=OFF` 令 CPU1 `L2D_REFILL +96%`/`L2D_WB +221%`/`SB_FULL +260%`，`phy1 rx-gro-list=OFF` 减指令 `−11.4%` + CPU0 `EXT_SNOOP −48.8%`，`S2-M1` 令 `mt76-tx` `EXT_SNOOP 4.04×`（详见 [cpu-microarchitecture-isa.md §4.5](cpu-microarchitecture-isa.md)）；④ **用户态非等价与 `wg0` 核查**：`sysupgrade` 清空 `/overlay` 包与仓库外 `/usr/sbin/netmon.sh`；经设备上核查，`/etc/config/network` 无任何 `wg0` 开机配置，仅 `/etc/config/firewall` wan zone 残留 `list device 'wg0'`，旧 v0.3.3 的 `wg0` 属此前 WARP 实验（`/usr/sbin/v4-failover`）的运行时残留（靠 42 天不重启保留），**不属于需要恢复的功能**（firewall 引用留否由用户决定，未作改动） | 未触发硬停止 | 正常：`sysupgrade` 刷回 v0.3.3（`5b4e7511...`）+ 最新备份 `c2eae905...`；异常：**Level 2 `lan4` failsafe**；最坏：**Level 4 小米 TFTP 救援**（`77bf35b2...`） |
| **D. v0.3.3 生产候选（原厂内核 + 仅 12 行 `mt76` 修复 + `ethtool` + `owrt-s4` 开关）`[已刷入并全验收通过 · 开关留在关闭态待用户定日常默认]`**<br/>镜像 `b1a68087...`（无 PMU、无 `999`/`900`/`901`；11 个 Rust 组件 + 内核 FIT 与 v0.3.3 逐字节一致） | 已于 2026-12-05 完成上游新颖性核查（`openwrt/mt76` master `f79265b490` 与 Linux master 均未修）+ 补丁草稿入库 `packaging/kernel/mt76/patches/910-…` + 严格离线审计（912 文件未变、54/55 `.ko` 逐字节一致）+ `sysupgrade -T` 刷入；完成同机对称 ABBA（SFO `n=4` vs 方案 4 `n=3` vs 方案 5 `n=4`，补齐 `networkQuality` RPM）、2.4 GHz 测试与冷启动 30 分钟稳定窗验收，随后关闭开关冷重启 | 已完成<br/>`/tmp` 已清（`0%` 占用）<br/>`tainted=4096` 零 `WARN` | **全部验收项 100% 通过 `[事实-已实测]`**：① **方案 4（`owrt-s4 enable stock`）**大样本单向 DL `TCP_BE 11.3 / 15.4 ms`、`CPU −78%～−88%`（`1.67–4.88 s/GiB`），`networkQuality` `RPM`（`n=3, [677, 783, 843]`, 中位 `783.0`）中位数高于 SFO（`n=4, [403, 534, 611, 716]`, 中位 `572.5`），但区间重叠、`n` 太小，不能下优劣结论；② **方案 5（`owrt-s4 enable p1l`）**大样本饱和与 410M 下 `BE/BK` p95 稳定压至 **`7.0–7.9 / 7.9–9.1 ms`**（`>30ms: 0`）、`CPU −81%～−86%`，`nq RPM` 中位 `604.0`（`n=4, [276, 531, 677, 701]`，含一次 `276` 离群值，区间重叠、不下优劣结论）；③ **2.4G + 30 分钟冷启动稳定窗**：`dmesg 271→271`（`+0` 行）、`tainted=4096` 零 `WARN`/零 `sta_rec unknown tag`、2.4G/5G 客户端零重关联、6 次满载突发 `BE p95 7.6–10.0 ms`（`0` >30ms） | 未触发任何硬停止；**验收结束后已按指令将 `/etc/owrt-s4.conf` 留在 `ENABLED=0`（默认关闭）**，静待用户选定日常默认 | 一键切换：`/etc/init.d/owrt-s4 enable stock`（方案 4）、`enable p1l`（方案 5）、`disable`（方案 1）；原版 v0.3.3 固件 `5b4e7511...` 与备份 `b573622b...` 就绪 |

> **Phase B 实测勘误与统计边界声明 `[事实]`**：
> 1. **关于 `rmmod mt7915e` 卸载期 54 条内核 `WARNING` 与 `Tainted: W`**：2026-12-05 `10:45:35–11:03:31` 期间 9 次 `rmmod mt7915e`（涵盖 B1/B2/B3 切换与恢复）**每次均触发 6 条完全相同的内核 `WARNING`**（`logread` 共 **54 条**，`pc=0xffffffc080751ce0`, `lr=0xffffffc080753034`），且内核自 `10:45:35` 首次卸载**未改动过的原厂 `/rom` `mt7915e.ko`** 起由干净的 `Tainted: [O]=OOT_MODULE` 被永久标记为 `Tainted: [W]=WARN, [O]=OOT_MODULE`（`/proc/sys/kernel/tainted = 4608`）。经逐指令反汇编现网 `stock-ref/mt76.ko`（`+0x1e54: bl page_pool_destroy`）与 `linux-6.12.112/vmlinux`（`lr - pc = 0x1354` 字节级匹配，`x2=0x100` 即 `NAPI_STATE_SCHED=0`），已确认其精确位点为 **`net/core/dev.h:159` `napi_assert_will_not_race()` 中的 `WARN_ON(!test_bit(NAPI_STATE_SCHED, &napi->state))`**（由 `page_pool_destroy() → page_pool_disable_direct_recycling()` 触发），根因为上游 `mt76-2026.03.19~39c960c3/dma.c:1217-1224` `mt76_dma_cleanup()` 在遍历 6 条 RX 队列调 `netif_napi_del()` + `page_pool_destroy()` 前**遗漏了 `napi_disable(&dev->napi[i])`**（上游已知的 `mt76` 卸载缺陷，原厂模块与测试模块无差别触发）。因此，Phase B **不能笼统概括为「全程 `dmesg +0`」**——仅「加载完成后的测量窗口内 `dmesg +0`」。
> 2. **关于短窗口与 `±2%` 噪声地板**：全部 9 次模块切换与 B1/B2/B3 测量在 18 分钟内完成，每个活跃窗口仅 **`dt ≈ 11.2–12.3 s`、`n = 2` 组/侧**（B1 饱和压测仅 `n = 1` 组/侧；B2 Idle `dt ≈ 15.8–15.9 s`, `n = 2`），同组内 `A1↔A2` `dp s/GiB` 波动实测为 **`2.9%–9.3%`（`0.55–1.73 s/GiB`）**。因此，B1/B2/B3 中 **`±0.2%～±2.9%` 量级的整机 `dp s/GiB` 差值全部落入测量噪声，不能解读为方向性 CPU 增减**（但高信噪比的机理信号如 `TASKLET −59%`、`vc/s −36%` 与「无显著大额 CPU 收益」的否定裁决完全成立）。
> 3. **路线收口**：Phase A（S1+S2）已固化上线；B1/B2/B3 全部收口还原 `/rom`；Phase C（PMUv3 硅片审计）已完成；**Phase S4 → EDCA → Component 2 全链路已 100% 破解收口并安全退回默认态 `WED=N, HFO=0, wdma_hqos=0` + Phase A**：不仅证妥 `HFO+WED` 降 CPU **−76%～−87%**，更定位并修复了此前阻碍 `HFO+WED` 落地的上游 `mt76/mac80211.c` `WED+PPE` A-MSDU 孤儿滞留缺陷（12 行补丁，正式 ABBA `TCP_BE p95` 压至 `7.3–10.9 ms`、`0` >30ms 尖峰，优于 SFO）。完整证据链与一屏用户决策表见 §2 S4 与 [README.md §4 C13–C15](README.md)。

---

## 1. 真实负载速率版整机五大工作负载成本模型 `[事实]`

基于 42.21 天 99.05% 闭合 CPU 账本 + 实时只读测量（Idle 0.7 Mbps / 5G 下载 415.0 Mbps / 5G 上传 252.1 Mbps）：

| 工作负载体制 | 实测主导成本结构（按真实占比排序） | 现网实测基线 | 物理 / 系统地板 | 核心优化杠杆 |
|---|---|---|---|---|
| **W1a. 5 GHz Wi-Fi 下载（主转发负载，4:1 下行主导）** | `87% 纯数据面 CPU (@415–470M)` = CPU1 `NET_RX` 25–28%（**已证实 OpenWrt 默认 `rx-gro-list=1` 正在此省下 +43% `CPU1 sirq`！**）+ `mt76-tx` 12–14% + `napi/phy0-12` 10–12% + `napi/phy0-10` 7–9% + CPU0 `napi/mtk_eth-6` 12–13% + CPU0 `sirq/irq` 10% | **430–472 Mbps 耗 `20.0–21.3 dp s/GiB`**（CPU0 43% vs CPU1 72%）；LAN p95 `9–14 ms`、WAN p95 `15–17 ms` | 硬件 PPE+WED 地板 **4.0–5.5 s/GiB**（当前 p95 69 ms）；纯软件零补丁调优已基本触及单核地板（`S1/S2` 实测证伪大额 CPU 降幅） | 软件侧已无 20% 级“白捡 CPU”；下载大额降 CPU 须走 **S4（低尾延迟 PPE→QDMA→WDMA）**，低风险降尾延迟可走 **S2-irq1** |
| **W1b. 5 GHz Wi-Fi 上传** | `58% 纯数据面 CPU (@300M)` = `napi/phy0-10` 17% + CPU0/1 `sirq` 24%（含 **`5.4k–12.5k TASKLET/s`!**）+ `eth-5/6`/`mt76-tx`/`phy0-12` 15% | **~250–300 Mbps 耗 `21.8–28.3 dp s/GiB`**（随速率变动，同速内对比；默认 `phy1 rx-gro-list=1` 仅 1.9–2.0× GRO 走 `732-05` 软循环）；饱和满载 LAN p95 `19–23 ms` | **同吞吐组合 ABBA（`251–262 Mbps` ±2%）已实证 `phy1 rx-gro-list=0 + IRQ 84→CPU1` 将 `dp s/GiB` 从 `28.25` 压至 `24.87`（−12.0%）** | **已实证有效且可叠加**：**`phy1-ap0 rx-gro-list=0`**（走 `eth0` 硬件 TSO）+ **S2-irq1**（压低饱和满载 LAN p95 −29%～−44%）+ **S3c**（估算 ~66% 冗余 `TASKLET` `[推断]`，待 S3c ABBA 直测） |
| **W2. 空闲与全周期后台开销（占 42.2 天总 CPU 的 82%+！）** | 42 天总 busy `417,568 s` = **`netmon.sh`+孤儿 58.4%** + **60 s WAN DHCP 续租级联 14.3%** + **2.4G OBSS→`napi/phy0-7`→`hostapd`（4,730 万 `minflt`）9.3%** | 空闲总 CPU **11.6% 单核**（`13–41 forks/s`、~98 Hz `hostapd`/`phy0-7` 唤醒、10.5 `minflt/s`），持续污染 256 KiB 共享 L2 | 纯网络待机地板 **`<1.5%`** 单核、`0 forks/s` | **S5（修复 30 s DHCP 级联 + 可选单进程化 `netmon`）+ S3a/S3b（2.4G 硬件 RFCR 过滤 + 修复 `libnl-tiny` 16K `calloc` 缺页）** |
| **W3. 控制面守护进程、密码学与存储冷启动** | 全部 11 个 Rust 进程 42 天合计 **0.063% 双核容量**；`uhttpd` 全 CE；`wg0` 走 NEON（EIP-97B 不支持 ChaCha20）；`/rom` 用 256K XZ（内核已有 ZSTD 解压器） | 稳态控制面已贴地板；冷启动/冷缺页受限于 256K XZ 与 `SW_TTBR0_PAN` | — | **不卷稳态微秒**；只做 **S6（`conntrack` 上限 + 卸闲置 `safexcel`）** 与 **S7（研究内核 PMUv3 + SquashFS-Zstd）** |
| **W4. 观测与归因仪器** | 缺硬件 PMU（`perf_event_open` ENOSYS），但 `clock_getcpuclockid`（ns）与 `cntvct_el0`（76.9 ns）可用 | 历史多次因用乱序大核 `oracle` 外推顺序核 A53 误判 | **`arm_pmu_platform.c:110-115` 证实无需中断号即可开启 6 硬件计数器 `perf stat`！** | **S7** 彻底打通真机 L1/L2/uTLB/Branch 硬件观测底座 |

---

## 2. 高价值软硬件协同方案设计（S1–S7）

每项方案均写明**硬件/软件机理、精确实现路径、量化预测效果、可证伪实验协议及原型状态**。

### S1. 双向 GRO / `rx-gro-list` 实测（2026-12-04 实验批 1 `[实测完成 · 事实]`）

- **实验前重大实机发现**：通过静态工具 `/tmp/ethfeat` 只读核查基线发现，**OpenWrt 25.12.6 已默认在 `eth0`/`wan`/`phy1-ap0`/`phy0-ap0`/`br-lan` 全部开启 `rx-gro-list=1`**（因此原“开启 `rx-gro-list`”假设在下载端已提前兑现）。
- **功能与稳定性核验**：全部 20 个 10 s 稳态窗口均零内核报错（`dmesg` 恒为 1,390 行，`+0`）；`A1_stock`、`B1_nolist`、`C1_wanNoGRO`、`S1a_asym` 全部通过本机 HTTP（200, 27–38 ms）、IPv6 转发（`curl -6` 200 / 56,614 B, 49–58 ms）与 UDP DNS 转发（`1.1.1.1` & `8.8.8.8`）。
- **预测 vs 实测并列对照（3 组对称 ABBA，全为 10 s 稳态 6 流 TCP + 并发 200 ms LAN/WAN 探针）**：

| 实验对照 | 事前锁定预测 | 实测结果（ABBA 均值 / 对齐窗口） | 判定与机理归因 |
|---|---|---|---|
| **S1-诊断**：关闭 `rx-gro-list`（`B_nolist` vs 现网 `A_stock`）下载 | 若现网 `rx-gro-list=1` 生效，关闭后下载 `CPU1 sirq` 恶化 +5～+12 百分点、`s/GiB` 恶化 +8–15% | 400M 归一化 `CPU1 sirq` **`24.1% → 34.5%`（+10.4 百分点 / +43%！）**；`raw s/GiB` `22.45 → 25.19`（+12.2%）；`GRO_DL` `1.73× → 2.72×` | **预测精确命中**：100% 证实 `skb_copy_and_csum_bits()` 代价，且现网已自动享受该红利 |
| **S1-下载**：`wan rx-gro=0` vs 现网 `A_stock`（`S1_asym` ABBA） | 预计较现网 −5%～+8%（小幅波动） | 436–466 Mbps 齐速：`dp s/GiB` **`20.02 → 19.93`（−0.5%～−4.5%）**；`CPU1 sirq` **`27.0% → 24.0%`（−3.0 百分点）**；LAN p95 `9.8 → 8.7 ms`，WAN p95 `15.7 → 15.4 ms` | **微弱正收益（未过 ≥5% 门槛）**：不构成独立下载大收益 |
| **S1-上传**：`phy1-ap0 rx-gro-list=0`（走 `eth0` 硬件 TSO）vs 现网 `rx-gro-list=1` | 事前原预测中性（0–5%） | **【意外实证显著正收益】** 仅在同吞吐档位内对比：Run 1（~290M 对齐）：`dp s/GiB` **`21.75 → 19.77`（−9.1%）**、`GRO_UL` `2.02× → 3.41×`、`C0 sirq` `12.7% → 9.7%`；Run 2（~300M 对齐）：**`25.15 → 21.72`（−13.6%）**；LAN/WAN p95 持平（8.2→8.9 ms / 14.1→13.3 ms）（注：另有一组突发至 699.5 Mbps 的高吞吐窗口因速率差异过大，不跨吞吐对比 `s/GiB`） | **推翻原上传预测，发现真机制**：出口有硬件 TSO（`eth0`）时，常规 paged GRO（~3.4×）喂硬件 TSO 显著优于 `732-05` 的 `frag_list` 软件循环！ |

---

### S2. 双核中断与 RPS 协同实测（2026-12-04 实验批 1 `[实测完成 · 事实]`）

- **DHCP 30 s 续租守卫执行记录**：所有窗口对齐至路由器 `:02/:32` 后运行并在首尾核对全部 `smp_affinity`/`rps_cpus`/`taskset` 及 `logread` 续租时间戳。`S2-M1` 期间 `S2b_M1 DL` 第 1 次尝试被触发器改写（`VALID=False`），**当即作废并自动重测通过**；其余纳入统计的 **16 个 S2 窗口全部满足 `VALID=True, dhcp_ren=False, dmesg+=0`**。
- **预测 vs 实测并列对照（拆分 M1 与仅迁移 IRQ 84 两组独立 ABBA）**：

| 实验对照 | 事前锁定预测 | 实测结果（全部 `VALID=True, dhcp_ren=False`） | 判定与机理归因 |
|---|---|---|---|
| **S2-M1**（`IRQ 84→CPU1` + `eth0 rps=0` + `phy1 rps=1`）下载 | `IPI1` −85%～−95%；C0:C1 均衡 <1.4:1；`dp s/GiB` **−8%～−15%** | 批 1 突发/未限速对齐（~440M）：`IPI1` 降 −33%（`5,214 → 3,504/s`），C0:C1 拉平（`43%/72% → 64%/61%`），LAN p95 降（`11.6 → 8.7 ms`），但 **`dp s/GiB` 反升 +10.9%（`20.35 → 22.55`）**、**`mt76-tx` 暴涨 +53%（`13.3% → 20.4%`）** `[事实]`；**Phase C PMUv3 齐速 410M 复核**直接证实 `mt76-tx` 跨核 `EXT_SNOOP` **暴涨 `4.04×`（`0.49 → 1.98 / kInst`）**，同时发现在未饱和齐速 410M（`C0=40%/C1=46%`）下总周期近似中性（`18.35 vs 18.37`），未复现 `+53%` 暴涨 `[事实-PMUv3]` | **CPU 收益明确证伪**：PMUv3 实证跨核 `EXT_SNOOP 4.04×` 乒乓，且高突发/近饱和态下锁争抢非线性恶化，仍保持淘汰 M1 |
| **S2-M1** 上传 | `IPI1` −55%～−65%；`dp s/GiB` **−5%～−12%** | 吞吐显著跌落至 `333–353 Mbps`（同期对照 `508–661 Mbps`；因吞吐差异过大，**不跨吞吐直接比较 `s/GiB`**），`mt76-tx` 翻倍至 `10.3–10.9%`，CPU1 `TASKLET` 飙至 `14.2k–15.9k/s` `[事实]` | **严重负收益，明确淘汰 M1** |
| **S2-irq1**（**仅** `IRQ 84→CPU1`，保留 `eth0 rps=2 / phy1 rps=1`）下载 | `IPI1` −30%～−40%；`dp s/GiB` −2%～−6%；`mt76-tx` 正常 | 齐速（445M `A1` vs 448M `I2`）：`dp s/GiB` **`21.33 → 20.65`（−3.2%，中性）**；`IPI1` −13%（`5,132→4,446/s`）；`mt76-tx` 正常；**饱和满载 LAN p95 全组压低 −29%（`14.1/14.5 → 9.6/10.7 ms`）** `[事实]` | **CPU 收益未过 ≥5% 门槛（中性）**；但展现出清晰稳定的 **饱和态 LAN p95 尾延迟改善** |
| **S2-irq1** 上传（~300–334M 齐速 4 组） | `IPI1` −35%～−50%；`dp s/GiB` **−5%～−10%** | `dp s/GiB` **`26.02 → 25.58`（−1.7%，中性）**；`IPI1` **−20%**（`7,374→5,880/s`）；`IRQ 84` 升至 `3.9k–4.2k/s`、CPU1 `TASKLET` 升至 **`11.2k–12.1k/s`**；**饱和满载 LAN p95 暴降 −44%（`22.7/19.0 → 10.6/12.7 ms`）、WAN p95 暴降 −40%（`35.5/29.6 → 24.5/14.8 ms`）** `[事实]` | **CPU 收益证伪（中性）**；**饱和态尾延迟收益强烈且可复现**；同时 `12k/s` CPU1 `TASKLET` 直接凸显 **S3c 补丁**的协同价值！ |

---

### S1+S2 正收益组合同吞吐 ABBA 复测（2026-12-04 `[实测完成 · 事实]`）与待确认固化方案

为验证批 1 中两个已确认的正收益（**`phy1-ap0 rx-gro-list=0`** + **`IRQ 84 → CPU1`**）能否在**严格同吞吐条件下**无损叠加且不互相抵消，我们在发送端使用高精度令牌桶限速器执行了纯运行时 8 窗口对称 ABBA（`A1_stock → C1_combo → C2_combo → A2_stock` × DL & UL，保留 `eth0 rps=2 / phy1 rps=1 / wan rx-gro-list=1`；每窗口均经 DHCP 续租守卫核验，全部 8/8 满足 `VALID=True, dhcp=False, dmesg+=0`，测后全量恢复并删除 `/tmp/ethfeat`）。

- **事前锁定预测**：(1) 上传同速（~255 Mbps）下组合 `dp s/GiB` 降 **−8%～−14%**、`GRO_UL` 升至 ~3×、`C0 sirq` 显著下降、`IPI1` 下降，不因 `IRQ 84→CPU1` 抵消；(2) 下载同速（~370 Mbps）下 `dp s/GiB` 保持中性（±3%）、`IPI1` 降 ~15–20%、无尾延迟与功能回退。
- **功能核验**：`A1_stock` 与 `C1_combo` 均通过本机 HTTP（`200`, `19.2–32.5 ms`）、IPv6 转发（`200:56614 B`, `58.4–79.9 ms`）与 UDP DNS 转发。
- **逐窗口实测对照（全部 `VALID=True, dhcp=False, dmesg+=0`）**：

| 方向与窗口 | 实测吞吐 | `raw / dp s/GiB` | CPU0 (`sirq`) / CPU1 (`sirq`) | `IPI1/s` | `TASKLET (C0/C1)` | `IRQ 84 (C0/C1)` | `GRO (DL/UL)` | LAN p50/p95 | WAN p50/p95 |
|---|---:|---:|---|---:|---|---|---|---:|---:|
| **UL `A1_stock`** | 253.5M | 30.05 / **27.84** | 38.5%(12.2) / 50.9%(10.9) | 6,552 | 2,721 / 5,585 | 2,697 / 0 | 1.00 / 1.88× | 5.4 / 7.3 ms | 9.0 / 14.0 ms |
| **UL `A2_stock`** | 253.2M | 30.25 / **28.66** | 38.6%(12.7) / 51.0%(11.2) | 6,662 | 2,893 / 5,839 | 2,861 / 0 | 1.00 / 1.89× | 5.6 / 7.4 ms | 8.9 / 14.8 ms |
| **UL `C1_combo`** | 261.9M | 26.85 / **24.22** | 33.0%(8.4) / 49.8%(12.0) | 6,001 | 0 / 10,682 | 0 / 3,555 | 1.00 / **3.07×** | 5.0 / 6.9 ms | 8.9 / 12.5 ms |
| **UL `C2_combo`** | 251.0M | 26.81 / **25.51** | 31.3%(8.2) / 48.9%(12.3) | 6,178 | 0 / 10,550 | 0 / 3,588 | 1.00 / **3.03×** | 5.1 / 7.4 ms | 9.0 / 15.6 ms |
| *UL 均值对照* | *253.4 vs 256.5M (±2%)* | *`30.15→26.83` (−11.0%) / **`28.25→24.87` (−12.0%)*** | *C0 −6.4pp (`sirq` −33.3%) / C1 −1.6pp* | *−7.9%* | *8,519 → 10,616 (全在 C1)* | *2,779 → 3,572* | *1.89× → **3.05×*** | *5.5/7.35 → 5.05/7.15* | *8.95/14.4 → 8.95/14.05* |
| **DL `A1_stock`** | 385.6M | 22.97 / **22.00** | 40.5%(7.7) / 65.9%(22.2) | 5,350 | 2,198 / 2,710 | 2,175 / 0 | 2.28 / 1.01× | 5.7 / 10.7 ms | 11.2 / 18.5 ms |
| **DL `A2_stock`** | 389.4M | 21.93 / **21.44** | 38.3%(6.5) / 64.4%(22.8) | 5,651 | 2,054 / 2,573 | 2,045 / 0 | 1.99 / 1.01× | 5.9 / 7.4 ms | 9.8 / 13.8 ms |
| **DL `C1_combo`** | 350.2M | 23.19 / **22.04** | 35.4%(6.2) / 62.3%(23.0) | 4,713 | 0 / 4,223 | 0 / 1,973 | 1.75 / 1.00× | 5.7 / 10.6 ms | 11.0 / 18.7 ms |
| **DL `C2_combo`** | 372.2M | 23.13 / **21.59** | 37.3%(6.6) / 64.9%(23.4) | 4,315 | 0 / 4,380 | 0 / 2,041 | 1.95 / 1.01× | 5.5 / 9.7 ms | 10.9 / 16.0 ms |
| *DL 均值对照* | *387.5 vs 361.2M* | *`22.45→23.16` / **`21.72→21.82` (+0.4% 中性)*** | *C0 −3.1pp / C1 −1.6pp* | ***−17.9%*** | *4,768 → 4,302* | *2,110 → 2,007* | *2.14× → 1.85×* | *5.8/9.05 → 5.6/10.15* | *10.5/16.2 → 10.95/17.4* |

- **裁决 `[事实]`**：
  1. **完整叠加、零互相抵消**：上传同速下 `dp s/GiB` 实测下降 **−12.0%**（`C1 −14.3% / C2 −9.7%`）、CPU0/CPU1 双双下降、GRO 升至 `3.05×`；下载同速下 CPU 中性（`+0.4%`）且 `IPI1 −17.9%`；无任何功能或延迟回退。（注：本轮因令牌桶限速在 255M/370M 远低于空口饱和点，队列极浅，LAN p95 均在 7–10 ms；饱和满载下的 −29%～−44% 尾延迟收益已在批 1 `S2-irq1` 独立证得。）
  2. **S3c 潜在空间的间接观测线索 `[事实 + 推断]`**：上传 `C1/C2` 中 `IRQ 84 = 3,572/s`，而 CPU1 `TASKLET = 10,616/s`（**2.97 : 1**） `[事实]`；据此估算 **`~7,044/s`（66.4%）属于 `mt7915_irq_enable()` 冗余调度明确标为 `[推断]`**（因单次硬中断后多条 NAPI 队列独立重开掩码或其他软中断源也可能贡献，须待 S3c 真机 ABBA 直接前后对比实证）。

- **Phase A 正式固化与回退验收记录（2026-12-05 `[已完成 · 事实]`）**：
  - **部署前备份**：刷新现网配置备份至 `private/router-config-latest/config-backup-v0.3.3-20261205T093256Z.tar.gz`（`10,117 B`, `48` 成员, SHA256 `16b5062b...`，未入 Git）。
  - **脚本实机修正**：首次 pre-flight、B 轮复核与 Phase C 跨刷机实测共修正五处脚本缺陷并已提交：① `/proc/interrupts` 中 IRQ 84 名称为 `mt7915e`（非 DT 节点名 `18000000.wifi`）；② OpenWrt `dropbear` 无 `sftp-server`，将 `scp` 改为 POSIX `ssh ... 'cat > ...'`；③ 由硬编码 `phy1-ap0` 改为**按 5 GHz wiphy 频段能力动态识别 5 GHz AP（严格不动 2.4 GHz）**，并在 `wifi down/up` 下 1 s 内自动恢复；④ Phase C `sysupgrade` 清空 `/overlay` 内 `ethtool` 后暴露出 `start()` 中 `set_gro_list_dev || return 1` 短路跳过 `set_irq_affinity`、且旧版 `keep.d` 漏列 `/etc/rc.d/{S99,K10}mt7981b-datapath-tune` 与 `keep.d` 自身的问题，已改为 **先独立执行 `set_irq_affinity` 再执行 `set_gro_list_dev`**（并在无 `ethtool` 实机态下证妥 IRQ 84 独立生效），同时将全部 5 个持久化文件写入 `keep.d`；⑤ 发现 BusyBox `printf '%s\n'` 写 `/proc/irq/84/smp_affinity` 会返回退出码 `1`，统一改用单次 `write()` 的 `echo`。
  - **部署、回退与齐速复测（全部 `dmesg +0`, `/tmp` 余 114 MiB）**：
    1. `deploy-datapath-combo.sh --host openwrt --keep-on-sysupgrade --yes` 安装官方 `ethtool 6.15-r1` 并写入 `/etc/init.d/mt7981b-datapath-tune`、`/etc/hotplug.d/net/50-mt7981b-datapath-tune` 与 `/lib/upgrade/keep.d/mt7981b-datapath-tune`（`sysupgrade -l` 已确认收录），通过 65 s 跨 2 次 DHCP 续租复核及客户端 HTTPS（200, 39 ms）/ IPv6（200, 81 ms）/ UDP DNS 健康检查。
    2. `rollback-datapath-combo.sh --host openwrt --yes` 实测 `ROLLBACK_COMBO_OK`（`rx-gro-list=on`, `smp_affinity=3`, `dmesg_delta=0`），随后重部署生效并跨 35 s DHCP 复核通过。
    3. **同晨 ±0.2% 齐速复测（Apple CDN 共享令牌桶 6 流，`A-S-A` 3 组，`n=2` Deployed / `n=1` Stock，单窗 `dt=10.9–11.3 s`）**：
       - **UL `245–246 Mbps`**：Stock `S1` `dp = 21.97 s/GiB`（`C0 29.0% / C1 42.3%`, `IPI1 9,975/s`, `GRO_UL 3.69×`）→ Deployed `A1/A2` `dp = 18.08 / 18.83`（同组波动 `4.1%`，均值 **`18.46 s/GiB`，−16.0%**，显著高于波动且与 12-04 8 窗 ABBA `−12.0%` 互相印证；`C0 20.6%` −8.4pp / `C0 sirq −38%`，`IPI1 6,723/s` **−32.6%**，`GRO_UL 4.48×`，LAN p95 `7.12→6.70 ms`，WAN p95 `13.47→10.68 ms`）；
       - **DL `374.6–375.4 Mbps`**：Stock `S1` `dp = 17.81 s/GiB`（`IPI1 5,289/s`）→ Deployed `A1/A2` `dp = 18.96 / 17.98`（同组波动 `5.3%`，均值 `18.47 s/GiB`，差值 `+3.7%` 落入同组波动噪声内、与 0 无区分），**`IPI1 4,273/s`（−19.2%）**，LAN p95 `7.39→7.29 ms`。
  - **已入库可执行脚本（已通过 `sh -n` 语法检查与 `--dry-run` 演练，默认拒绝在无 `--yes` 时触碰路由器）**：
    - 部署脚本：[tools/mt7981b/deploy-datapath-combo.sh](../../../tools/mt7981b/deploy-datapath-combo.sh)（支持 `--dry-run`、`--mode ethtool|ethfeat`、动态按 `18000000.wifi` 定位 IRQ 号、部署前记录原值、自动验收本机 HTTP/DNS/IPv6 与 `dmesg +0`、等待 65 s 跨 2 次 30 s DHCP 续租复核，任一失败自动回滚）；
    - 回退脚本：[tools/mt7981b/rollback-datapath-combo.sh](../../../tools/mt7981b/rollback-datapath-combo.sh)（支持 `--dry-run`、`--remove-ethtool`，一键恢复 `rx-gro-list on` + `smp_affinity=3` 并清理全部持久化文件）；
    - 使用说明：[tools/mt7981b/README.md](../../../tools/mt7981b/README.md)。
  - **为何不受 30 s DHCP 续租影响**：已只读核验 `/usr/libexec/network/packet-steering.uc` 源码——它只改 `rps_cpus`/`rps_flow_cnt` 与 NAPI `taskset`，**完全不碰 `/proc/irq/*/smp_affinity` 与 `phy1-ap0 rx-gro-list`**。仅重启或 `wifi reload` 会重置这两项。
  - **最小固化改动范围（纯 `/overlay` 脚本，不改内核/闪存分区/UCI 无线配置，默认不写 `keep.d`）**：
    1. 安装官方 25.12.6 `ethtool`（`--mode ethtool`，默认），或选用零依赖静态 `ethfeat`（`--mode ethfeat`，避免装包）；
    2. 新增 `/etc/hotplug.d/net/50-mt7981b-datapath-tune`（监听 `ACTION=add|move|register` 且 `INTERFACE=phy1-ap0` 时幂等调用 init 脚本，覆盖 `wifi reload`）；
    3. 新增 `/etc/init.d/mt7981b-datapath-tune`（`START=99`，含 `EXTRA_COMMANDS="status"`，按 `18000000.wifi` 动态定位 IRQ 号写 `smp_affinity=2` 并设 `phy1-ap0 rx-gro-list off`；`stop()` 恢复原值）。
  - **建议部署窗口与验收**：低流量维护窗口（预计耗时 **<3 分钟、无需重启**，如需验证冷启动持久性可另约一次 2 分钟重启窗口）；验收核对 `smp_affinity=2`、`phy1-ap0 rx-gro-list=off`、等待 65 s 跨 2 次 30 s DHCP 续租复核未被冲掉、验收本机 HTTP / DNS / IPv6 及 `dmesg +0`。
  - **恢复路径与最坏情况**：纯 overlay 文件；随时运行 `rollback-datapath-combo.sh --host openwrt --yes`（<10 s，免重启）一键回退；最坏情况（脚本异常）仅跳过调优，不影响 `preinit`/网络/SSH，最极端情况仍受 Level 2 `lan4` failsafe 兜底。

---

### S3. `mt7915e` 与 `libnl-tiny` 靶向协同补丁（5 个独立可测小改） `[机理事实 / 离线候选已构建 / 真机收益待验证]`

| 子方案 | 精确源码位点与机理 | 量化预测 | 实现层与证伪标准 |
|---|---|---|---|
| **S3a. 2.4G 硬件 RFCR 占空比 OBSS 信标过滤 `[功能兼容重设计 · 离线补丁已 0 警告编译]`** | 实机直读 `MT_WF_RFCR(0/1)=0x000ce302` 证实 `DROP_OTHER_BEACON=0`；但源码核查证实**不可无条件永久屏蔽**（会破坏 `mac80211/rx.c:3444` 的 HE BSS Color 碰撞检测与 `hostapd` OLBC ERP/HT 保护，见 §2.3.2）。故改设计为 **`mt7915_mac_work` 占空比门控**（默认 `obss_bcn_duty_ms=0` 关闭，运行时可调 `15000` = 每 15 s 放行标称 1.0 s，其余 14 s 硬件 `DROP_OTHER_BEACON=1`；遇 `FIF_BCN_PRBRESP_PROMISC` 扫描/ACS/20-40 共存扫描、`MONITOR` 或非 AP VIF 自动立即常开） | 2.4G 静默时 `napi/phy0-7`（17,606 s）与 `hostapd`（21,100 s）唤醒降 **~70%–90%**（`~114 → ~10–30 Hz`，仅剩 1/15 周期信标与 Probe Request），空闲 `IRQ 84` 降 ~35%–55%，且 **0 破坏 HE BSS Color / OLBC / HT 20-40 / ACS / RRM** `[待验证]` | 补丁 `s3a-mt7915-obss-bcn-duty.patch`（SHA256 `9369517d...`，0 警告）；证伪标准：`obss_bcn_duty_ms=15000` vs `0` 下 60 s 空闲 `q_rx[0]` 帧率降 ≥65%、`iw scan` 与 BSS Color 正常 |
| **S3b. 消除 `hostapd` 4,750 万次 `minflt` `[离线 .so 已构建 · musl 1.2.5 实测 −85.4% minflt]`** | `libnl-tiny/nl.c:410-413` 每次 `nl_recv()` 都 `calloc(1, 16384)` + `free()` 触发 `musl mallocng` `MADV_FREE`/`munmap`；改为 `recvmsgs()` 内**可重入、线程安全单槽 TLS 借还缓冲池**（`pthread_key_create` 析构，`malloc` 替代 `calloc`，`struct nl_sock` 与导出符号 ABI **100% 不变**，见 §2.3.2） | `oracle` 上 musl 1.2.5 真实压测已证 `minflt` **`1,608 → 234`（−85.4%）**、耗时 −7.4% `[事实]`；真机纯接收型 `hostapd` 预期 `minflt/s` 从 `10–13/s` 降至 **`~0/s`（−95%+）** 并压低其 50% `sys` CPU `[待验证]` | 补丁 `s3b-libnl-tiny-reuse-rxbuf.patch`（`18678387...`）+ `libnl-tiny-s3b.so.1`（`dc1f3225...`，0 警告、导出符号 0 差异，**0 802.11 功能影响**）；证伪标准：`hostapd` `minflt/s` 降 >90% |
| **S3c. 消除电平中断冗余 `irq_tasklet` `[B1 实测完结 · 机理证妥 / 中载净 CPU 落入噪声]`** | `mt7915/mt7915.h:576-588` 每次 NAPI 结束无条件重复调度 `irq_tasklet`；v2 改直接 MMIO 掩码 + 读同总线 `rxq->regs->dma_idx` 判空（详见 §2.3.1） | **实测 vs 预测 `[事实-已实测]`**：① 高信噪比机理 100% 命中：`TASKLET:IRQ84` 精准归 **`1.00:1`**（UL **−59.2%**、DL **−51.5%**、`C1 sirq −1.9pp/−1.0pp`，804M 饱和 UL `−5.7pp`）；② **但** NAPI 新增 MMIO 读致 `q3+q5 +1.0pp`，在 `n=2+2, dt≈11.3 s`（同组波动 `3.7%–9.3%`）下中载净 `dp s/GiB` 差值（UL `+0.5%` / DL `−1.8%`）**落入噪声、与 0 无统计区分**；测量窗口内 `dmesg +0`（卸载期 `rmmod` 触发上游 `mt76` 已知 6 条 `WARNING`，见 §2.3.1） | 独立 `/tmp` 热替换实测完结（`8d7b355e...`），已还原 `/rom` 原厂模块；中载无可分辨 CPU 收益，列为可选低优补丁（不写 overlay） |
| **S3d. 修复 `mt76/dma.c:558` RX 过度 `dma_sync` `[B2 实测完结 · 否定结果 / 噪声内零收益]`** | `mt76/dma.c:558` 原无条件对 `1,728 B`（27 行）执行 `dma_sync_single_for_cpu`；改为按 `min_t(u32, dma_len, max_len)` 同步（四点正确性源码与真机全证安全） | **实测 vs 预测 `[事实-已实测 · 证伪]`**：原预测 `napi/phy0-10+12` 降 1.5%–3.5%；原地 `rx_sync_len=0/1/1/0` ABBA（`n=2+2, dt≈11.2–11.7 s`，同组 `dp` 波动 `6.3%–6.9%`）显示目标线程 `p10+p12` 无可分辨下降（UL `16.88→17.05%`、DL `16.12→16.13%`、Idle `15.8 s×4` `phy0-7` `0.47→0.51%`），整机 `dp` 差值均落入噪声，触及 `<1%` 证伪门槛（A53 上对未触及缓存行执行 `dc ivac` 远快于原估 15–35 ns `[推断]`） | 独立 `/tmp` 热替换实测完结并还原 `/rom`；**记为否定结果，不并入后续镜像**（详见 §2.3.3） |
| **S3e. `mt7915_mac_tx_free_done` 惰性唤醒 `tx_worker` `[B3 实测完结 · 零停滞/唤醒证妥 · CPU 收益否定]`** | 拦截 `wake_tx_queue` + `mt7915_tx_worker` 追踪全 VIF/STA/双频深度 + ARM64 Dekker 屏障与 `MT76_WORKER_RUNNING` 竞态闭合，仅在有滞留帧时唤醒（详见 §2.3.4） | **实测 vs 预测 `[事实-已实测 · CPU 证伪]`**：① 高信噪比唤醒与零停滞 100% 证实：UL `mt76-tx` `vc/s` **`2,790→1,782/s`（−36.1%）**、`ACK/vc` **`1.40→2.42`（+72.7%）**，675M 饱和 DL AQL 零停滞（`LAN p95 38.8→30.4 ms`）；② **但** `napi/phy0-12` 同步显著上升（DL `+6.18pp`）抵消降幅，在 `n=2+2, dt≈11.2–11.6 s`（同组波动 `2.9%–4.3%`）下整机 `dp s/GiB` 差值（UL `−0.2%` / DL `+1.5%`）**完全落入噪声、无净 CPU 收益** | 独立 `/tmp` 热替换实测完结并还原 `/rom`；**记为「机理证实、CPU 收益否定」，不并入后续镜像**（详见 §2.3.4） |

#### 2.3.1 S3c 补丁对抗自查报告（v1 → v2 修复）与真机 ABBA 验证协议 `[事实 + 待验证]`

在构建 v1 模块后，我们对 `s3c-mt7915-direct-mmio-irq.patch` 逐路径实施了对抗自查，**发现并修复了 2 个严重并发/复位缺陷与 1 个热路径持锁冗余**：

| 自查维度 | v1 缺陷 / 风险定位（精确源码证据） | v2 修复与工程权衡 |
|---|---|---|
| **漏洞 #1（高危）：SER / DMA 复位后 `dev->irq_masked` 残留 `true` 导致永久中断失明** | `mt7915/dma.c:328-329`（`mt7915_dma_start`）与 `mt7915/mac.c:1498-1499`（`mt7915_mac_reset_work`）依赖 `mt7915_irq_enable(dev, mask); mt7915_irq_disable(dev, 0);` 强制刷写硬件 `MT_INT_MASK_CSR`；`mt7915/mac.c:1356-1357`（`mt7915_mac_restart`）与 `init.c:835` 直接操作 `MT_INT_MASK_CSR`。若 WFSYS 复位前硬中断刚置位 `dev->irq_masked = true` 而 tasklet 未运行，v1 在复位后会跳过写 `MT_INT_MASK_CSR`，导致 MCU/DMA 中断永久失明！ | 新增 `mt7915_irq_reset_mask(dev, write_reg, clear_src)` 在 `mmio.irq_lock` 下原子清 `dev->irq_masked = false`（接入 `init.c:835` 与 `mac.c:1356`）；并在 `mt7915_irq_disable_fn(dev, mask)` 中识别 `mask == 0` 复位刷写惯用法，强制清 `irq_masked` 并无条件写 `MT_INT_MASK_CSR` |
| **漏洞 #2（高危）：非一致性 AXI 下 W1C 清中断与 DDR3 `DMA_DONE` 写可见性竞态** | v1 在 `mt7915_rx_poll_complete` 中先写 `MT_INT_SOURCE_CSR = bit`（W1C），再读回 `MT_INT_SOURCE_CSR` + `dma_rmb()` 仅检查 DDR3 描述符 `rxq->desc[rxq->tail].ctrl & MT_DMA_CTL_DMA_DONE`。MT7981B 为非一致性 AXI：WFDMA 寄存器回读仅保 CPU→WFDMA 有序，不保证 WFDMA→EMI→DDR3 的在途 `DMA_DONE` 写已落盘；若出现时序窗口，W1C 清中断后 CPU 读到旧 `DMA_DONE=0`，将引发单包卡死或 TX-Free token 延迟归还 | 核验 `mt76/dma.c:194-199,217-218,1014-1027` 证实非 WED RX 环空 `⇔ Q_READ(q, dma_idx) == q->tail`。v2 改为 W1C 后直接读同总线硬件寄存器 `dma_idx = readl(&rxq->regs->dma_idx)`（替代 `mt76_rr(MT_INT_SOURCE_CSR)` 兼顾 MMIO 写保序且**少 1 次 MMIO 读**），只要 `dma_idx != rxq->tail` **或** `DMA_DONE` 置位即重调 NAPI；即使 `DMA_DONE` 晚数周期落 DDR3，下一轮 NAPI 也会自愈，彻底消除跨总线丢中断 |
| **代价审计 #3（热路径锁开销诚实评估）** | 原厂单轮 NAPI 取 `irq_lock` **3 次**（持锁 1 MMIO 写）、总计 **8 MMIO**（6 写 2 读）、**2 次 tasklet**；v1 在 `irq_handler` 持锁期间调用 `tasklet_schedule` 并在 `irq_tasklet` 持锁跨 **4 MMIO**（含一次多余的 `MT_INT_MASK_CSR=0`） | v2 将 `tasklet_schedule` 移至 `irq_handler` 释锁之后；`irq_tasklet` 仅在 `!dev->irq_masked` 时才写 `MT_INT_MASK_CSR=0` 且 `intr==0` 跳过写 `SOURCE`。v2 单轮同样取锁 **3 次**、总计 **7 MMIO**（比原厂少 1 写）、**1 次 tasklet**；但须诚实记录：**`irq_tasklet` 关中断持锁窗口仍从原厂 1 MMIO 写延长至 3 MMIO（约 0.4–0.8 µs，在 `IRQ 84→CPU1` 下为单核无竞争本地锁）**，须由真机 ABBA 验证尾延迟无回退 |
| **核查 #4（通过）：WED 生命周期不变量** | 核查 `include/linux/soc/mediatek/mtk_wed.h:274`：`mtk_wed_device_active` 检查 `!!wed->ops` | attach 后直至模块卸载 detach 期间 `wed->ops` 恒非空，不会在 `mtk_wed_device_stop/dma_reset` 期间翻转 `mt7915_use_direct_irq()` |
| **核查 #5（通过 · 现网硅片实证）：MT7981B RX 环 `regs->dma_idx` 写指针语义与满环/刚 refill 不漏判证明** | 须证实：① 非 WED RX 环 `+0x0c` (`regs->dma_idx`) 确为硬件写指针（空环 `dma_idx == tail`，而非滞后 1 槽导致活锁）；② 满环或刚 `rx_fill()` 后 `dma_idx == tail` 永不漏判 | ① **源码核实**：`mt7915/mmio.c:95` + `regs.h:695` + `dma.c:838` 确认 `q->regs = 0x24500 + hw_idx*0x10`、`+0x0c = dma_idx`；`mt76/dma.c:785` `while (q->queued < q->ndesc - 1)` 严格保留 **1 槽哨兵**，使 `cpu_idx = head = (tail + queued) % ndesc` 在 `queued > 0` 时**恒不等于 `tail`**；满环（`ndesc - 1` 帧）时硬件停在 `dma_idx == cpu_idx == (tail - 1) mod ndesc != tail`，永不回绕撞上 `tail`；`rx_fill()` 仅推进 `head/cpu_idx` 不改 `tail`，且保留 `READ_ONCE(desc[tail].ctrl) & DMA_DONE` 双重兜底。② **现网 MT7981B 硅片实测**（只读 `0x24500..0x24550` 对比 `rx-queues`）：5 条空闲环均严格满足 `cpu_idx == head == (tail-1) mod ndesc` 且 **`dma_idx == tail`**（含 0 包未用环 `ring3`: `cpu_idx=511, dma_idx=0 == tail`）；且在 `ring4`（`q_rx[0]`）实机捕获到在途帧 `cpu_idx=1476, tail=1477, dma_idx=1478 != tail`，随后 NAPI 排空后 `tail` 追齐至 `1478 == dma_idx`！ |

- **B1 真机免刷机 ABBA 实测结果（2026-12-05，Phase A 生效态下执行 `[实测完成 · 事实]`）**：
  - 全程脱离 `setsid` + 45 s 死手守卫；实机确认 `vermagic=6.12.112 SMP mod_unload aarch64`（无 `srcversion`）、`direct_irq=Y`、加载完成后的 **12 个测量窗口内 `dmesg +0`**、`0.0%` 丢包、`0.0%` TCP 重传、`/tmp` 剩余 `114 MiB`。测后已还原 `/rom/lib/modules/6.12.112/mt7915e.ko` 并删 `/tmp/mt7915e-s3c.ko`。
  - **【必记勘误】模块卸载 `rmmod mt7915e` 内核 `WARNING` 与 `Tainted: W` 精确归因 `[事实]`**：
    - `2026-12-05 10:45:35–11:03:31` 期间 B1/B2/B3 共执行 **9 次 `rmmod mt7915e`**，每次均打出 **6 条内核 `WARNING`**（`logread` 合计 **54 条**，均落在 `pc=0xffffffc080751ce0`, `lr=0xffffffc080753034`）。
    - **`10:45:35`（PID 5757）第 1 次 `rmmod` 卸载的是现网原厂 `/rom/lib/modules/6.12.112/mt7915e.ko`**（彼时尚未加载过任何研究模块）；该条日志打印前内核仅带 `Tainted: [O]=OOT_MODULE`（无 `W`），第 1 条 `WARNING` 后永久置位 `Tainted: [W]=WARN, [O]=OOT_MODULE`（`/proc/sys/kernel/tainted = 4608`）。
    - **逐指令反汇编精确归因**（对照现网 `stock-ref/mt76.ko` 与 `linux-6.12.112/vmlinux`）：调用栈 `0xffffffc078ee3e58 [mt76]` 精确为 `mt76.text + 0x1e58`，紧跟 `0x1e54: bl page_pool_destroy`（`mt76_dma_cleanup()`, `mt76-2026.03.19~39c960c3/dma.c:1223`）；`lr - pc = 0x1354` 与 `vmlinux` 中 `page_pool_destroy+0x54`（`0xffffffc080774274`）减 `page_pool_disable_direct_recycling+0x40`（`0xffffffc080772f20: brk #0x800`）完全一致，且故障寄存器 `x2 = 0x100`（仅 `NAPI_STATE_THREADED`，bit 0 `NAPI_STATE_SCHED = 0`）。精确触发位点为 **`net/core/dev.h:159` `napi_assert_will_not_race()` 的 `WARN_ON(!test_bit(NAPI_STATE_SCHED, &napi->state))`**。根因是上游 `mt76/dma.c:1199-1224` 在清理 TX NAPI 时调用了 `napi_disable(&dev->tx_napi)`，却在 `mt76_for_each_q_rx` 遍历 **6 条 RX 队列**（`MT_RXQ_MCU`/`MCU_WA`/`MAIN`/`MAIN_WA`/`BAND1`/`BAND1_WA`）调 `netif_napi_del()` 与 `page_pool_destroy()` 前**遗漏了 `napi_disable(&dev->napi[i])`**（属已知上游 Linux 6.12 + `mt76` 卸载缺陷，原厂模块同样每次触发 6 条，并非 S3c/S3d/S3e 引入，且运行与测量期间不触发）。
  - **窗口时长、样本数与噪声边界 `[事实]`**：齐速 UL/DL 为对称 ABBA **`n=2+2`、单窗 `dt=11.2–11.6 s`**；饱和 UL/DL 仅 **`n=1+1`、单窗 `dt=11.5–11.9 s`**（单次安全抽检，非 ABBA）。同组内 `A1↔A2` 样本离散度（UL `17.83 vs 19.56` = **9.3%**，DL `19.44 vs 18.73` = **3.7%**）显著大于 `B−A` 均差（UL `+0.5%` / DL `−1.8%`），因此**中载净 `dp s/GiB` 差值全部落入 ±2% 噪声地板内、不能视作方向性 CPU 增减**。

| 测试工况（Apple CDN 共享令牌桶；窗口内 `dmesg +0`） | 样本数与单窗时长 | 事前锁定预测 | Stock 基线（逐窗 / 均值） | **S3c `direct_irq=1`（逐窗 / 均值）** | 实测差值与诚实裁决 |
|---|---|---|---|---|---|
| **齐速上传 `245–246 Mbps`**（±0.2%） | `n=2+2`<br/>`dt=11.2 s` | `TASKLET` 降 ≥50%；`dp s/GiB` 改善 1%–5%；LAN p95 `≤ +1.5 ms` | `dp=[17.83, 19.56]`（均 **`18.70`**, 组内差 `9.3%`）, `IRQ84=4,966/s`, `TASKLET=13,302/s` (`2.68:1`), `C1 sirq=8.40%`, `q3+q5=16.82%`, LAN p95 `6.56 ms` | `dp=[18.67, 18.91]`（均 **`18.79`**, 组内差 `1.3%`）, `IRQ84=5,423/s`, **`TASKLET=5,424/s` (`1.00:1`)**, **`C1 sirq=6.50%`**, `q3+q5=17.81%`, LAN p95 `6.26 ms` | **高信噪比机理命中（`TASKLET −59.2%`, `C1 sirq −1.90pp`）**；但 `q3+q5 +0.99pp`，净 `dp` 差值 `+0.09 s/GiB (+0.5%)` **远小于 9.3% 组内波动 → 落入噪声（与 0 无区分）** |
| **齐速下载 `380–381 Mbps`**（±0.2%） | `n=2+2`<br/>`dt=11.4–11.6 s` | `TASKLET` 降 ≥40%；尾延迟无回退 | `dp=[19.44, 18.73]`（均 **`19.09`**, 组内差 `3.7%`）, `IRQ84=2,337/s`, `TASKLET=5,028/s` (`2.15:1`), `C1 sirq=20.90%`, `q3+q5=15.68%`, LAN p95 `7.23 ms` | `dp=[18.44, 19.03]`（均 **`18.73`**, 组内差 `3.1%`）, `IRQ84=2,440/s`, **`TASKLET=2,441/s` (`1.00:1`)**, **`C1 sirq=19.95%`**, `q3+q5=16.95%`, LAN p95 `7.25 ms` | **高信噪比机理命中（`TASKLET −51.5%`, `C1 sirq −0.95pp`）**；净 `dp` 差值 `−0.35 s/GiB (−1.8%)` **小于 3.7% 组内波动 → 落入噪声（不可判为方向性收益）**；尾延迟中性 |
| **饱和下载 `652–691 Mbps`** | `n=1+1`（单次）<br/>`dt=11.5–11.8 s` | 验证 3-MMIO 持锁不恶化饱和 p95 | `691.4M`, `TASKLET=1,455/s` (`2.62:1`), `dp=16.95`, LAN p95 `21.10 ms` | `651.8M`, **`TASKLET=872/s` (`1.00:1`)**, `dp=17.93`, **LAN p95 `20.76 ms`** | **安全抽检证妥无尾延迟回退**（单次且跨吞吐 691M vs 652M，不直比 `s/GiB`） |
| **饱和上传 `804–844 Mbps`** | `n=1+1`（单次）<br/>`dt=11.9 s` | 高 pps 放大冗余 `TASKLET` 收益 | `844.0M`, `IRQ84=11,476/s`, **`TASKLET=36,129/s` (`3.15:1`)**, `C1 sirq=17.2%`, `C1=76.5%`, LAN p95 `27.38 ms` | `804.4M`, `IRQ84=14,176/s`, **`TASKLET=14,178/s` (`1.00:1`)**, **`C1 sirq=11.5%` (−5.7pp!)**, `C1=70.4%`, LAN p95 `26.39 ms` | **极限高 pps 下 `TASKLET −60.8%`、`C1 sirq −5.7pp`**（单次抽检且跨吞吐不直比 `s/GiB`）；中载净 CPU 落入噪声，故 S3c 定性为**机理证妥但中载无可分辨 CPU 收益，暂不并入** |
  1. **前置基线**：在已验证的组合态（`phy1-ap0 rx-gro-list=0` + `IRQ 84 → CPU1`）下进行，确保 S3c 与组合收益的叠加性得到直接测量；记录原厂模块 `/rom/lib/modules/6.12.112/mt7915e.ko` 的 `dmesg` 行数与 `sta` 协商速率。
  2. **模块加载与 25 s 死手守卫**：通过 `setsid` 脱离 SSH 的守护脚本执行 `wifi down → sleep 2 → rmmod mt7915e → insmod /tmp/mt7915e-s3c.ko direct_irq=1 → wifi up`；若 25 s 内未收到客户端回连写入 `/tmp/s3c_ack` 或 `dmesg` 出现任意内核报错，自动切回 `/rom` 原厂模块。
  3. **对称 8 窗口同吞吐 ABBA + 饱和尾延迟 + 10 分钟稳定浸泡**：
     - **A/B 切换**：`A` = `/tmp/mt7915e-s3c.ko direct_irq=0`（与 `/rom` 原厂模块抽检交叉校验一致）vs `B` = `/tmp/mt7915e-s3c.ko direct_irq=1`；
     - **齐速上传（~255 Mbps，令牌桶限速）** `A1 → B1 → B2 → A2`（各 10 s 稳态 6 流 TCP + 200 ms LAN/WAN 探针）+ **齐速下载（~370 Mbps）** `A1 → B1 → B2 → A2`；
     - **双向饱和满载**（无上限 6 流 DL & UL 各 15 s），核查 LAN/WAN p95 与 p99（验证 `irq_tasklet` 0.4–0.8 µs 持锁窗口是否影响尾延迟）；
     - **10 分钟持续混合浸泡**（交替双向突发 + 空闲间歇 + 1 次 `wifi down && wifi up` 复位测试），随后还原 `/rom` 原厂模块并删除 `/tmp/mt7915e-s3c.ko`。
  4. **事前锁定预测 `[待验证]`**：上传齐速 CPU1 `TASKLET/s` 降 **≥50%**（`10,616 → ~3,600–5,000/s`），下载降 **≥40%**；上传 `dp s/GiB` 预期改善 **1%–5%**（≥2% 判显著，±1.5% 判中性但保留简洁收益评估）；LAN/WAN p95 变化 `≤ +1.5 ms`。
  5. **硬停止条件（触发任意一条立即中止并自动回退 `/rom` 原厂模块）**：
     - 25 s 死手定时器超时未回连；
     - `dmesg` 新增任意 `BUG` / `Oops` / `WARNING` / `mt7915` reset / `SER` / `tx timeout`；
     - 任一窗口吞吐较同组跌落 >10%、TCP 重传率 >0.5%、或 LAN/WAN ping 丢包 >0%；
     - LAN/WAN p95 恶化 >3 ms；
     - `IRQ 84/s` 异常飙升 >2×（疑似电平中断未清风暴）。

*(注：若 S1 `rx-gro-list` 已消除转发下载的 `skb_copy_and_csum_bits`，则无需优先在 `mt7915` 启用 `MT_TXD7_UDP_TCP_SUM` + `nr_frags` SG，仅在未来存在高带宽路由器本地发 Wi-Fi 负载时再考虑。)*

#### 2.3.2 S3a / S3b 802.11 功能影响核查矩阵、离线候选与测试协议 `[事实 + 待验证]`

在为 S3a 编写补丁前，逐项核查了 `mt7915/init.c`、`backports-6.18.55/net/mac80211/{main.c,rx.c}` 与 `hostapd-2025.08.26/src/{drivers/driver_nl80211.c,ap/{ap_list.c,neighbor_db.c}}` 及现网 `/var/run/hostapd-phy{0,1}.conf`：

| 802.11 功能 | 是否依赖接收邻区 Beacon？（源码与现网证据） | 现网状态 | S3a 占空比方案（1 s 开 / 15 s 周期）处理策略 |
|---|---|---|---|
| **HE BSS Color 碰撞检测** | **是（强依赖）**：`mt7915/init.c:388` 声明 `NL80211_EXT_FEATURE_BSS_COLOR` 但**无** `IEEE80211_HW_DETECTS_COLOR_COLLISION`，完全依赖 `mac80211/rx.c:3444` 软件检查邻区 Beacon！ | **已启用**（`he_bss_color=128`，实测 `bss_color=8`） | **否决无条件永久丢弃**；1 s/15 s 周期下仍能收到部分邻区信标，帧数取决于邻居的信标间隔和丢帧；碰撞检测的实际延迟没有测过，见[决策 0021](../../decisions/0021-mt7915-obss-beacon-duty-cycle-filter.md) |
| **2.4G OLBC（802.11b/g ERP 与 HT 保护）** | **是**：`hostapd` 经 `NL80211_CMD_REGISTER_BEACONS`（`driver_nl80211.c:895`）接收 `cfg80211_report_obss_beacon_khz`（`rx.c:3450`）并在 `ap_list.c:169-244` 更新 `last_beacon`（过期 `60 s`） | **已启用**（默认 `ap_table_expiration_time=60`） | 15 s 周期 = `60 s` 过期时间的 **4× 刷新余量**，零误过期、100% 保留 OLBC 保护 |
| **HT 20/40 共存** | 初始与周期 OBSS 扫描经 `FIF_BCN_PRBRESP_PROMISC` 触发；运行期 STA 上报的 20/40 Coex Action 为发往本 BSS 的单播/管理帧 | `phy0-ap0` 固定 `HE20`（不走 40M 回退）；`phy1` 5G `HE80` | `mt7915_configure_filter` 新增 `FIF_BCN_PRBRESP_PROMISC` 门控，扫描期间强制立即全开；Action 帧不受 `DROP_OTHER_BEACON` 影响 |
| **ACS（自动选道）与 `iw scan`** | 依赖主动/被动扫描，期间 `mac80211/main.c:46-48` 置位 `FIF_BCN_PRBRESP_PROMISC` | 现网固定信道 Ch6 / Ch44 | `FIF_BCN_PRBRESP_PROMISC` 置位时立即强制 `DROP_OTHER_BEACON=0`，ACS 与 `iw scan` 零影响 |
| **802.11k 邻居报告（RRM）** | **否**：`neighbor_db.c` 仅由 `hostapd_neighbor_set_own_report()` 与外部 ubus `SET_NEIGHBOR` 填充，不消费被动邻区 Beacon | 未启用（`neighbor_report_tx=0`） | 零影响 |
| **客户端扫描接入（Probe Request）** | 客户端主动发现 SSID 发 Probe Request | 必需 | **绝不置位 `MT_WF_RFCR_DROP_PROBEREQ`**，仅占空比门控 `DROP_OTHER_BEACON` |

- **S3b 离线候选实测与零风险测试协议**：
  - `libnl-tiny-s3b.so.1`（SHA256 `dc1f3225...`）在 `oracle` 上用精确 OpenWrt musl 1.2.5 工具链实测 2,000 轮 `RTM_GETLINK` 并发收包（3 次复现完全一致）：`ru_minflt` 从 **`1,608 → 234`（−85.4%）**、总耗时 `155.0 → 143.5 ms`（−7.4%）；因 `hostapd` 主循环为纯接收（不调用 `nl_send_simple` 的 4 KiB 分配），真机预计消减 **>95%** `minflt`。
  - **测试协议（免刷机、纯 `/tmp`，须用户单独批准）**：将 `libnl-tiny-s3b.so.1` 置入 `/tmp/`，通过 `LD_PRELOAD=/tmp/libnl-tiny-s3b.so.1` 起独立只读探针验证无崩溃，或在批准维护窗内对 `hostapd` 临时生效采集 60 s `minflt/s` 与 `stime` 对比后恢复原进程；若出现任何段错误/netlink 解析异常立即恢复原 `hostapd`。
- **S3a 离线候选与免重载测试协议**：
  - `s3a-mt7915-obss-bcn-duty.patch`（SHA256 `9369517d...`，0 警告）默认 `obss_bcn_duty_ms=0`（与原厂完全一致），支持运行期 `echo 15000 > /sys/module/mt7915e/parameters/obss_bcn_duty_ms` 免重载瞬时 ABBA 切换。
  - **测试协议（须用户单独批准，可待 S3c B 轮之后按 stock ABI 编成独立测试模块）**：分别在 `0` / `15000` / `15000` / `0` 各采 60 s 空闲 `q_rx[0]` 帧率、`IRQ 84/s`、`napi/phy0-7` CPU、`hostapd` 唤醒/CPU，并并发执行 `iw dev phy0-ap0 scan` 与 2.4G STA 漫游重连验证功能零回退。

#### 2.3.3 S3d（`mt76/dma.c:558` RX 按实收长度同步 DMA）四点正确性证明、独立模块产物、量化预测与证伪条件 `[事实 + 推断 + 待验证]`

- **精确补丁机制（仅改 `mt76/dma.c`，`s3d-mt76-rx-dma-sync-len.patch`，SHA256 `9e50278e...`）**：
  - 在 `mt76_dma_get_buf()`（`mt76/dma.c:524-572`）解析描述符实收字节数 `dma_len = FIELD_GET(MT_DMA_CTL_SD_LEN0, ctrl)`；在非 WED 分支且 `!flush` 时，将原无条件同步 `SKB_WITH_OVERHEAD(q->buf_size)`（`1,728 B` = 27 缓存行）改为 `sync_len = READ_ONCE(rx_sync_len) ? min_t(u32, dma_len, SKB_WITH_OVERHEAD(q->buf_size) - q->buf_offset) : SKB_WITH_OVERHEAD(q->buf_size)`（对齐 `mtk_eth_soc.c:2477` 仅同步 `pktlen` 的做法），并暴露 `0644` 运行期可写参数 `/sys/module/mt76/parameters/rx_sync_len`（默认 `true`），以便加载后**零断网原地做 `0/1/1/0` ABBA**。

- **四点正确性源码证明（逐项核查 `mt76-2026.03.19~39c960c3` + Linux 6.12.112 `[事实]`）**：

| 边界场景 | 潜在风险质疑 | 精确源码证明与安全结论 `[事实]` |
|---|---|---|
| **(a) A-MSDU 解聚与多描述符分片** | 硬件 A-MSDU 解聚或超长帧是否会写入超出 `SD_LEN0` 的区域，或同步长度越界污染相邻 `skb_shared_info` / 兄弟 2 KiB 分片？ | 硬件 A-MSDU 解聚将每个子帧写入独立 WFDMA RX 描述符并各自填写 `SD_LEN0`（`dma_len`）；`mt76_dma_rx_process()`（`mt76/dma.c:1082`）仅执行 `__skb_put(skb, len)`（`len == dma_len`），`mt7915_mac_fill_rx` 与 `mac80211` 严格只读 `[e->dma_addr[0], e->dma_addr[0] + dma_len)`。描述符入环时编程的最大 DMA 长度为 `qbuf.len = SKB_WITH_OVERHEAD(q->buf_size) - q->buf_offset`（`dma.c:779,801`），S3d 用 `min_t(u32, dma_len, max_len)` 钳位后，**既 100% 覆盖有效载荷与 RXD 头，又永不越界触及 `offset 1728` 的 `skb_shared_info`（64 B 对齐）或 `offset 2048` 的兄弟分片** |
| **(b) `page_pool` 回收至设备（`for_device`）同步语义** | 缩短 `for_cpu` 失效区间后，未失效尾部区域的残留脏/旧缓存行是否会在下次 `page_pool` 复用时污染新 DMA 写入？ | 核查 Linux 6.12.112 `arch/arm64/mm/dma-mapping.c:15-30` 与 `net/core/page_pool.c:451-473,573`：① 页进入/回收到 `page_pool` 时，`page_pool_dma_sync_for_device()` 固定调用 `arch_sync_dma_for_device()` → `dcache_clean_poc()`（`dc cvac`），且 `mt76/mac80211.c:648` 将 `pp_params.max_len` 设为整页 `PAGE_SIZE (4,096 B)`，因此**页交还 WFDMA 前整页 4 KiB 已确保无任何脏 CPU 缓存行**；② DMA 完成后 `arch_sync_dma_for_cpu(..., DMA_FROM_DEVICE)` 调用 `dcache_inval_poc()`（边界非对齐 64 B 行用 `dc civac`、内部行用 `dc ivac`），仅用于丢弃 CPU 推测预取进来的旧行——WFDMA 不会写超出 `dma_len`，CPU 也不会读取 DMA 数据中超出 `dma_len` 的字节（且对 `skb_shared_info` 区域的 CPU 写由 `page_pool` 归还时的 `4096 B` `dcache_clean_poc` 统一刷净）；③ `flush == true`（`mt76_dma_rx_cleanup` 丢弃未消费缓冲）直接跳过 `for_cpu` 同步，零副作用 |
| **(c) WA TX-Free 事件包（`q_rx[5]`）、TXS 与 FW-Monitor** | `mt7915_rx_check()` 消费的 WA TX-Free（`q_rx[5]`，`napi/phy0-12`）或 TXS 报告是否会越过 `dma_len` 读数据？ | `mt76_dma_rx_process()`（`dma.c:1070`）直接传入 `dev->drv->rx_check(dev, data, len)`（`len == dma_len`，`mt7915` 上 `q->buf_offset == 0`）；核查 `mt7915/mac.c:1022-1047`：`mt7915_mac_tx_free()`（`mac.c:876,891`：`void *end = data + len; if (WARN_ON_ONCE((void *)cur_info >= end)) return;`）、`mt7915_mac_tx_free_v0()`（`mac.c:961,969`：`&info[count] > end`）、`mt7915_mac_add_txs()`（按 `end = &rxd[len/4]` 判界）与 `mt7915_debugfs_rx_fw_monitor(dev, data, len)` **全部严格以 `data + dma_len` 为上界**，绝不越界读未同步字节 |
| **(d) `q->rx_head` 多描述符分片拼接（`mt76_add_fragment`）** | 当 `more == true` 产生 `q->rx_head != NULL` 的续接分片时，后续描述符的同步范围是否与 `skb_add_rx_frag()` 一致？ | 每个续接描述符都独立经由 `mt76_dma_dequeue()` → `mt76_dma_get_buf()` 取出，读取该描述符自身的 `SD_LEN0`（`dma_len_i`）并对 `[e_i->dma_addr[0], e_i->dma_addr[0] + dma_len_i)` 执行 `for_cpu` 同步；随后 `mt76_add_fragment()`（`mt76/dma.c:974-985`）调用 `skb_add_rx_frag(skb, nr_frags, page, offset + q->buf_offset, len_i, q->buf_size)`，**向协议栈暴露的字节区间与实际同步区间 1:1 精确重合** |

- **独立 stock-ABI 产物核验（与 S3c `mt7915e-s3c.ko` 完全解耦 `[事实]`）**：
  - 未打补丁基线 `mt76.ko` vs 现网 `/rom/lib/modules/6.12.112/mt76.ko`（SHA256 `bff0a321...`）：`.text`（55,256 B）、`.init.text`、`.exit.text`、`.rodata`（8,220 B）、`.data`（144 B）、`.modinfo`（98 B）**6 节 100% 比特级一致**且 `nm -u` 零差异；
  - 独立模块 `artifacts/mt76-s3d.ko`（SHA256 `50e8d7af...`，132 KiB stripped，`-Werror` 0 警告）：`__ksymtab_strings` **252 个导出符号与原厂 100% 比特级一致**，`nm -u` 仅新增内核内置 `param_ops_bool`（已验证现网原厂 `mt7915e.ko` 本身已导入 `param_ops_bool`），`modinfo` 仅新增 `parm: rx_sync_len:bool`；`objdump -d` 实证 `mt76_dma_dequeue` 按 `ubfx x3, x0, #16, #14` → `cmp w2, w3; csel w2, w2, w3, ls` → `bl __dma_sync_single_for_cpu` 执行。

- **量化预测与诚实收益定位 `[事实 + 推断 + 待验证]`**：
  - Cortex-A53（1.3 GHz，64 B 缓存行，非一致性 AXI）单条 `dc ivac` 估算约 **15–35 ns**（27 行全同步约 `0.40–0.95 µs` `[推断]`），各典型帧型缓存行削减 `[事实]` 与收益预测 `[待验证]` 如下：
    - **WA TX-Free（`napi/phy0-12`, `q_rx[5]`, ~40–64 B）**：`27 → 1–2` 行（**−93% `dc ivac`** `[事实]`）→ 预计省 `~0.35–0.85 µs/WA事件`（约 `0.05–0.11 µs/ACK`，或 `napi/phy0-12` CPU **−1%～−3%** `[待验证]`）；
    - **2.4G 空闲 OBSS（`napi/phy0-7`, `q_rx[0]`, ~150–300 B）**：`27 → 3–5` 行（**−81%～−89%** `[事实]`）；
    - **5G 下载反向 ACK（`napi/phy0-10`, ~98 B RXD+ACK）**：`27 → 2` 行（**−93%** `[事实]`）；
    - **5G 上传 1,350–1,435 B 数据帧（`napi/phy0-10`, `q_rx[3]`）**：`27 → 22–23` 行（**−15%～−19%** `[事实]`）→ 仅省 4–5 行，约 `~0.08–0.18 µs/数据帧`（折合 **`~0.07–0.15 s/GiB`**，即整机上传 `dp s/GiB` 的 **~0.4%–1.0%** 或 `napi/phy0-10` 单线程的 **~1.5%–3.5%** `[待验证]`）。
  - **诚实工程预期**：S3d 是**低幅、高洁净度**的微优化（全路径合计预计上传省 **`~0.10–0.25 s/GiB`**、ACK 密集下载省 **`~0.15–0.35 s/GiB`** `[待验证]`），远小于 S1（−12%）或 S4（−40%+）；其核心价值在于以 10 行零副作用改动修正显性 DMA 语义错配，并可在 PMUv3 阶段配合硬件 `L1D/L2D` 计数精确标定非一致性 `dc ivac` 真实开销。

- **独立免刷机 ABBA 验证协议与证伪条件（与 S3c 完全分离，须用户单独批准后执行 `[待验证]`）**：
  1. **加载（仅 `/tmp`，搭配 `/rom` 原厂 `mt76-connac-lib.ko` 与 `mt7915e.ko`）**：`setsid` 脱离 SSH 守护脚本 + 25 s 死手守卫执行 `wifi down → sleep 2 → rmmod mt7915e && rmmod mt76_connac_lib && rmmod mt76 → insmod /tmp/mt76-s3d.ko → insmod /rom/lib/modules/6.12.112/mt76-connac-lib.ko → insmod /rom/lib/modules/6.12.112/mt7915e.ko → wifi up`（现网已只读核实 `mt7915e(0) → mt76_connac_lib(1) → mt76(2)` 依赖链可逐级清零卸载）。
  2. **零断网原地 ABBA**：不重载驱动，直接切换 `echo 0/1 > /sys/module/mt76/parameters/rx_sync_len`，按 `0 → 1 → 1 → 0` 跑：
     - 60 s 空闲窗口（测 `napi/phy0-7` CPU）；
     - 齐速上传（~255 Mbps 令牌桶 6 流 TCP × 10 s，测 `napi/phy0-10` + `napi/phy0-12` + `dp s/GiB`）；
     - 齐速下载（~370 Mbps 6 流 TCP × 10 s，测 `napi/phy0-10` ACK + `napi/phy0-12` WA TX-free + `dp s/GiB`）。
  3. **B2 真机原地 ABBA 实测结果（2026-12-05，Phase A 生效态下执行 `[实测完成 · 否定结果 / 噪声内零收益]`）**：
     - 全程脱离 `setsid` 加载 `mt76-s3d.ko` + 免断网原地切 `rx_sync_len=0/1/1/0`（12 个测量窗口内 `dmesg +0`、`0.0%` TCP 重传、`0.0%` LAN 丢包、`/tmp` 剩余 `114 MiB`；注：加载前与测后还原的 2 次 `rmmod mt7915e` 同样触发上游 `mt76_dma_cleanup` 已知 6 条 `WARNING`，见 §2.3.1），测后已还原 `/rom` 原厂 3 模块并删 `/tmp/mt76-s3d.ko`。
     - **样本与噪声说明**：UL/DL 为 `n=2+2`、单窗 `dt=11.2–11.7 s`（同组 `A1↔A2` `dp` 波动 **6.3%–6.9%**），Idle 为 `n=2+2`、单窗 `dt=15.8–15.9 s`。整机 `dp` 与目标线程差值均远小于组内波动，完全落入噪声、无可分辨收益。
     - **预测 vs 实测并列**：

| 工况（`rx_sync_len=0/1/1/0` 原地 ABBA） | 样本数与单窗时长 | 事前锁定预测 | `rx_sync_len=0`（逐窗 / 均值） | **`rx_sync_len=1`（逐窗 / 均值）** | 差值与裁决 |
|---|---|---|---|---|---|
| **齐速上传 `246.0 vs 246.3 Mbps`** | `n=2+2`<br/>`dt=11.2–11.4 s` | `p10+p12` 降 1.5%–3.5%（`~0.10–0.25 s/GiB`） | `dp=[19.63, 20.90]`（均 `20.27`, 组内差 `6.3%`）, `p10=13.95%`, `p12=2.92%`, `p10+p12=16.88%`, LAN p95 `6.29 ms` | `dp=[20.81, 20.89]`（均 `20.85`, 组内差 `0.4%`）, `p10=13.78%`, `p12=3.27%`, **`p10+p12=17.05%`**, LAN p95 `6.64 ms` | `dp` 差值 `+2.9%` 小于 `6.3%` 组内波动、`p10+p12` 落入噪声 → **判否定（无收益）** |
| **齐速下载 `381.5 vs 381.2 Mbps`** | `n=2+2`<br/>`dt=11.4–11.7 s` | `p10+p12` 降 1.5%–3.5%（`~0.15–0.35 s/GiB`） | `dp=[18.30, 19.60]`（均 `18.95`, 组内差 `6.9%`）, `p10=5.44%`, `p12=10.68%`, `p10+p12=16.12%`, LAN p95 `8.04 ms` | `dp=[17.83, 19.11]`（均 `18.47`, 组内差 `6.9%`）, `p10=5.43%`, `p12=10.70%`, **`p10+p12=16.13%`**, LAN p95 `8.98 ms` | `p10+p12` 零变化、`dp` 差值 `−2.5%` 远小于 `6.9%` 组内波动（噪声内） → **判否定（无收益）** |
| **空闲态** | `n=2+2`<br/>`dt=15.8–15.9 s` | `phy0-7` 降 ≥2% | `phy0-7 = 0.47%` | `phy0-7 = 0.51%` | **无可见收益 → 判否定** |

     - **机理复盘 `[推断]`**：真机证明四点边界完全安全（`0` 损坏/`0` 重传/`0` 告警），但性能收益落入 `<1%` 噪声——说明 Cortex-A53 上对未曾被 CPU 读入 L1/L2 的干净行执行 `dc ivac` 实际流水开销远低于原估的 `15–35 ns/行`（实为未命中快路径）。**严格执行事前证伪标准：S3d 记为否定结果，不并入后续镜像**（待 Phase C PMUv3 仅顺带核查 L1D/L2D 硬件行为）。

#### 2.3.4 S3e（`mt7915_mac_tx_free_done` 惰性唤醒 `tx_worker`）上游现状、模块归属权衡、零停滞证明与证伪协议 `[事实 + 推断 + 待验证]`

- **上游 `openwrt/mt76` 现状核查（2026-12-05 直查 GitHub `openwrt/mt76` `master` `10be1829783c` / 2026-11-27 `[事实]`）**：
  - 上游**尚未修复且无对应优化提交**：`mt7915/mac.c:864`、`mt7996/mac.c:1502`、`mt7615/mac.c:1590` 与 `mt7921/mac.c:558` 均仍无条件执行 `mt76_worker_schedule(&dev->mt76.tx_worker)`。
  - **为何上游不敢简单改成 `if (wake)` `[事实]`**：逐行审计 `mt76/tx.c` 与 `backports-6.18.55/net/mac80211/{tx.c,status.c,sta_info.c}` 发现，除全局 token 耗尽（`wake == true`）外，还有 **3 类依赖 `tx_free` 解除阻塞、但既不置 `wake` 也不调用 `drv_wake_tx_queue()` 的路径**：
    1. **AQL 空口时间限流**：`ieee80211_sta_update_pending_airtime(..., true)`（`sta_info.c:2440-2493`）只减原子计数，**从不调用 `drv_wake_tx_queue()`**；且 STA A 释放 airtime 降低 `local->aql_total_pending_airtime` / `aql_ac_pending_airtime[ac]` 时，可能解除**另一个 STA B** 的限流；
    2. **单 STA `non_aql_packets >= 16`（`MT_MAX_NON_AQL_PKT`）**：`mt76_tx_check_non_aql()`（`mt76/tx.c:241-250`）仅调用 `ieee80211_schedule_txq()`（重新挂链），**不调用 `drv_wake_tx_queue()`**；
    3. **TX DMA 环满（`q->queued + MT_TXQ_FREE_THR >= q->ndesc`）**：`mt7915_mac_tx_free_prepare()` 清理环后 `mt76_dma_tx_cleanup()` **不唤醒 `tx_worker`**。
    因此，简单将 `mac.c:858` 改成 `if (wake)` 会导致真实 AQL / 重载 TX 停滞！

- **模块归属权衡：为何选择「只改 `mt7915e.ko`（独立 `mt7915e-s3e.ko`）」而非改 `mt76.ko` `[事实]`**：
  1. **可见性等价证明**：当全部活跃 TXQ 均被 AQL 限流时，`ieee80211_next_txq()`（`mac80211/tx.c:4114-4142`）在首次迭代即返回 `NULL`——**即便改 `mt76.ko` 也无法访问 `mac80211` 私有的 `local->active_txqs[ac]`**，同样必须通过拦截 `wake_tx_queue(hw, txq)` 并调用公开导出接口 `ieee80211_txq_get_depth(txq, &frames, NULL)` 来判空；
  2. **工程与测试解耦**：`mt7915e` 独享 `mt7915_ops.wake_tx_queue`（覆写为 `mt7915_wake_tx_queue`）与 `dev->mt76.tx_worker.fn`（仿 `mt7921/init.c:274` 覆写为 `mt7915_tx_worker`），且 `struct mt7915_{dev,sta,vif}` 均属 `mt7915e.ko` 私有布局——**0 改动 `mt76.ko` ABI、单模块热替换、与 S3c (`mt7915e-s3c.ko`) 及 S3d (`mt76-s3d.ko`) 完全正交解耦**（未来甚至可与 `mt76-s3d.ko` 零冲突叠加）。

- **零 TX 停滞六重形式化证明（全队列、AQL、全 VIF、双频段与 ARM64 并发 `[事实]`）**：

| 停滞 / 竞态维度 | 覆盖范围与源码机理 | S3e（`s3e-mt7915-lazy-tx-free-wake.patch`）的完备防停滞证明 |
|---|---|---|
| **1. 队列停 / 唤醒** | ① 全局 token 耗尽（`q->blocked`, `wake==true`）；② DMA 环满（`q->queued + MT_TXQ_FREE_THR >= q->ndesc`）或 `q->stopped`；③ `mac80211` 硬件队列停（`queue_stop_reasons`）或 `IEEE80211_TXQ_STOP` | ① `wake==true` 时调 `mt76_set_tx_blocked(false)` + 显式 `mt76_worker_schedule()`；② `mt7915_tx_worker` 在 `mt76_tx_worker_run()` 后检查双频全部 `0..MT_TXQ_PSD` 环的 `stopped / blocked / queued+32 >= ndesc`，任一命中置 `tx_deferred=true`；③ `mac80211` 解除 `queue_stop_reasons`/`TXQ_STOP`/PS 时在 `util.c:362,378`、`agg-tx.c:222`、`sta_info.c:1808` 均直接调用 `drv_wake_tx_queue()` → `mt7915_wake_tx_queue()` 唤醒 |
| **2. AQL 与 `non_aql_packets`（含跨 STA 解锁）** | 单 STA `aql_tx_pending >= 5/12 ms`、全机 `aql_total_pending_airtime >= 24 ms`（STA A 完成解锁 STA B）、每 AC 总额度、广播 `aql_bc_pending_airtime >= 50 ms`、`non_aql_packets >= 16` | 任意 TXQ 只要因上述任一限流未能被 `mt76_tx_worker_run()` 排空，其 `ieee80211_txq_get_depth(txq, &frames, NULL)` 必满足 `frames > 0` → `mt7915_tx_worker` 保留其位掩码并置 **`dev->tx_deferred = true`**；只要 `tx_deferred == true`，后续**任意 STA/任意帧的 `tx_free_done`** 都会唤醒 `tx_worker`（自然覆盖 STA A 释放 airtime 解锁 STA B 与 `non_aql_packets` 降回 15！） |
| **3. 全 VIF 与双频段（2.4G + 5G）** | Band0（`dev->mphy`, 2.4G）+ Band1（`dev->mt76.phys[MT_BAND1]`, 5G）；单播 `sta->txq[0..16]`（含 `tid=16` 非 QoS/MMPDU TXQ）；多播/广播 `vif->txq`；直发 `mt7915_tx` 的 `phy->tx_list` | `mt7915_ops` 同时服务 Band0 与 Band1 的所有 VIF 与 STA：`mt7915_mac_sta_add()`/`mt7915_add_interface()` 注册进 `dev->txq_sta_list` / `dev->txq_vif_list`（不区分频段全覆盖），`mt7915_wake_tx_queue()` 覆盖 `txq->sta`（TID `0..16`）与 `!txq->sta`（`vif->txq`），`mt7915_phy_has_pending_tx()` 同时检查 `dev->mphy` 与 `dev->mt76.phys[MT_BAND1]` 的 `tx_list` 与全 TX 环 |
| **4. ARM64 Dekker 乱序竞态（`wake_tx_queue` vs `tx_worker`）** | 防止 `wake_tx_queue` 无锁读到旧 `txq_mask=1` 跳过 `set_bit`，同时 `tx_worker` 清 `txq_mask=0` 后读到旧 `frames=0` | `wake_tx_queue` 在入队后先执行 **`smp_mb()`（反汇编已验 `dmb ish`）** 再测/置位（热路径零自旋锁、零重复原子写）；`tx_worker` 先 `clear_bit(tid)` 再执行 **`smp_mb__after_atomic()`（`dmb ish`）** 再调用 `ieee80211_txq_get_depth()`；构成严格 Store-Load Dekker 排序，不可能遗漏任何新入队帧 |
| **5. 尾包并发竞态（`tx_worker` 运行中 vs `tx_free_done`）** | `tx_worker` 刚遇 AQL 尚未写 `tx_deferred=true` 时，`napi/phy0-12` 释放最后一个在途帧，若只读旧 `tx_deferred=false` 将永久睡眠 | `tx_worker` 在返回前写 `WRITE_ONCE(dev->tx_deferred, deferred)` + **`smp_mb()`（`dmb ish`）**，随后 `__mt76_worker_fn` 清 `MT76_WORKER_RUNNING`；`tx_free_done` 先读 `running = test_bit(MT76_WORKER_RUNNING)`，再 `smp_rmb()`，再读 `dev->tx_deferred`：若 `running==true` 则仅置位 `MT76_WORKER_SCHEDULED`（零 `wake_up_process` 切换，驱使 `tx_worker` 立即多扫一轮），若 `running==false` 则必见最新 `tx_deferred`！且 `test_and_clear_bit(SCHEDULED)` 到 `set_bit(RUNNING)` 之间 `tx_worker` 尚未进入 `mt76_tx_worker_run()`，必直接见到已释放的 airtime |
| **6. STA/VIF 销毁安全与运行期 `0→1` 切换** | 防止遍历释放中的 `sta`/`vif` 指针，及 ABBA 运行期把 `tx_free_lazy_wake` 从 `0` 切 `1` 时遗漏已积压 TXQ | `txq_check_lock` 为纯叶锁（内部仅调无锁 `ieee80211_txq_get_depth`，零死锁可能），`mt7915_mac_sta_remove()` 与 `mt7915_remove_interface()` 在归还 `mac80211` 前持锁摘链；`tx_free_lazy_wake=0` 时置 `tx_deferred=true, tx_lazy_primed=false`（且 `wake_tx_queue` 零额外开销），切至 `1` 的首轮自动全量扫描全部现有 STA/VIF |

- **独立 stock-ABI 产物核验 `[事实]`**：
  - `artifacts/mt7915e-s3e.ko`（218 KiB stripped，SHA256 `eecfe6ce...`）、`artifacts/s3e-mt7915-lazy-tx-free-wake.patch`（8.1 KiB，SHA256 `d154941a...`）；
  - 精确 stock ABI（`THREAD_CPU_CONTEXT=2288`）下 `-Werror` **0 警告**；`modinfo` 仅新增 `parm: tx_free_lazy_wake:bool`（`0644` 运行期可写）；`nm -u` 仅新增 `ieee80211_txq_get_depth` 与 `mt76_tx_worker_run`（已验证现网 `/rom/lib/modules/6.12.112/{mac80211,mt76}.ko` 均精确导出）；`objdump -d` 实证全部 `dmb ish` 屏障与分支逻辑。
- **量化预测与证伪条件 `[推断 + 待验证]`**：
  - **预测（基于实测 `UL 244.5 Mbps / 7,474 ACK/s` 基线：`napi/mtk_eth-6 = 2,149 vc/s`、`napi/phy0-12 = 967 vc/s`、`mt76-tx = 2,716 vc/s` = `2.75 ACK/vc`、`4.02 µs/ACK`）**：
    - 扣除 ~15%–25% 并发合并后，预计消除 **~570–900/s 空唤醒**（每次空唤醒在 Cortex-A53 上免去上下文切换 + 2 频段 × 4 AC × 2 次 = **16 次 `active_txq_lock` LL/SC 空扫**，估算 ~3.5–7.0 µs/次 `[推断]`）；
    - **`mt76-tx` `vc/s`**：`2,716 → ~1,800–2,150/s`（**−21%～−34%**）；**`ACK/唤醒`**：**`2.75 → ~3.5–4.1 ACK/vc`**（趋近 `eth-6` 的 `3.48 ACK/批` 上限）；
    - **`mt76-tx` 耗时**：**`4.02 → ~3.15–3.75 µs/ACK`**（省 `~0.30–0.85 µs/ACK`，−7%～−21%），叠 `phy0-12` 省 `wake_up_process`，折合上传整机 **`~0.10–0.30 s/GiB`**（~0.5%–1.5% `[待验证]`）；
    - **下载**：饱和下载高频触及 AQL（`tx_deferred=true`），预计 CPU 省 `~0.0–0.25 s/GiB` 且 **0 吞吐/尾延迟回退**。
  - **B3 真机原地 ABBA 实测结果（2026-12-05，Phase A 生效态下执行 `[实测完成 · 机理与零停滞证妥 / 整机 CPU 证伪]`）**：
    - 全程脱离 `setsid` 加载 `mt7915e-s3e.ko` + 免断网原地切 `tx_free_lazy_wake=0/1/1/0`（12 个测量窗口内 `dmesg +0`、`0.0%` TCP 重传、`0.0%` LAN 丢包、2.4G `phy16-ap0` 正常、`/tmp` 剩余 `114 MiB`；注：加载前与测后还原的 2 次 `rmmod mt7915e` 同样触发上游 `mt76_dma_cleanup` 已知 6 条 `WARNING`，见 §2.3.1），测后已还原 `/rom/lib/modules/6.12.112/mt7915e.ko` 并删 `/tmp/mt7915e-s3e.ko`。
    - **样本与噪声说明**：UL/DL/饱和 DL 均为 `n=2+2`、单窗 `dt=11.2–12.3 s`；同组 `A1↔A2` `dp` 波动为 **2.9%–4.3%**。整机 `dp s/GiB` 差值（UL `−0.2%` / DL `+1.5%`）完全落入噪声、不能作方向性解读；但 `mt76-tx vc/s`（`−36.1%` / `−33.8%`）与 DL `mt76-tx`/`phy0-12` 线程间转移（`−42.5%` / `+58.7%`）为高信噪比强信号。
    - **预测 vs 实测并列**：

| 工况（`tx_free_lazy_wake=0/1/1/0` 原地 ABBA） | 样本数与单窗时长 | 事前锁定预测 | `lazy_wake=0`（逐窗 / 均值） | **`lazy_wake=1`（逐窗 / 均值）** | 差值与诚实裁决 |
|---|---|---|---|---|---|
| **齐速上传 `245.2 vs 245.3 Mbps`**（±0.04%） | `n=2+2`<br/>`dt=11.2–11.4 s` | `mt76-tx vc/s` 降 21%–34%；`ACK/vc` 升；`mt76-tx` 降 `0.3–0.85 µs/ACK`；整机省 `~0.10–0.30 s/GiB` | `dp=[19.14, 19.98]`（均 `19.56`, 组内差 `4.3%`）, `vc/s=2,790`, `ACK/vc=1.40`, `tx=2.58% (6.60 µs/ACK)`, `p12=3.33%`, `tx+p12=5.92%`, LAN p95 `6.36 ms` | `dp=[19.39, 19.65]`（均 `19.52`, 组内差 `1.3%`）, **`vc/s=1,782` (−36.1%)**, **`ACK/vc=2.42` (+72.7%)**, **`tx=1.77% (4.10 µs/ACK)`**, `p12=4.05%`, `tx+p12=5.82%`, LAN p95 `6.59 ms` | **高信噪比唤醒机理证实（`vc/s −36.1%`, `ACK/vc +72.7%`）**；但 `p12` 升抵消降幅，整机 `dp` 差值 `−0.2%` 远小于 `4.3%` 组内波动（噪声内） → **CPU 净收益判否定** |
| **齐速下载 `381.3 vs 380.6 Mbps`**（±0.18%） | `n=2+2`<br/>`dt=11.4–11.6 s` | 省 `~0.0–0.25 s/GiB`，0 回退 | `dp=[18.56, 19.11]`（均 `18.84`, 组内差 `2.9%`）, `vc/s=3,509`, `tx=10.65%`, `p12=10.52%`, `tx+p12=21.17%`, LAN p95 `8.11 ms` | `dp=[18.92, 19.31]`（均 `19.12`, 组内差 `2.0%`）, **`vc/s=2,324` (−33.8%)**, **`tx=6.12%` (−42.5%)**, **`p12=16.70%` (+6.18pp!)**, `tx+p12=22.82%` (`+7.77%`), LAN p95 `7.45 ms` | **`mt76-tx` 与 `phy0-12` 出现高信噪比抢占/记账转移（`p12 +6.18pp`）**，整机 `dp` 差值 `+1.5%` 落入 `2.9%` 组内噪声内、无可分辨 CPU 收益 → **判否定** |
| **饱和下载 `674.9 vs 650.6 Mbps`（AQL 压测）** | `n=2+2`<br/>`dt=11.7–12.3 s` | 零 TX 停滞、p95 变化 `≤ +2 ms` | `dp=[17.50, 16.97]`（均 `17.23`, 组内差 `3.1%`）, `tx+p12=44.61%`, LAN p95 `45.4/32.2 ms`（均 `38.82`） | `dp=[17.75, 17.29]`（均 `17.52`, 组内差 `2.6%`）, `tx+p12=42.06%`, **LAN p95 `31.8/29.0 ms`（均 `30.39`）**（0 停滞、0 丢包） | **六重零停滞证明（含重度 AQL）在真机 100% 验通**（`dp` 差值 `+1.7%` 落入噪声且吞吐微异） |

    - **收口判定**：S3e 的零停滞并发设计与空唤醒消除机制在真机完全成立，但整机净 `dp s/GiB` 无可分辨 CPU 收益（均落入短窗噪声内且下载端 `tx+p12` 净升），**严格按事前证伪标准记为否定结果，不并入后续镜像**。

---

### S4. 破解 HFO+WED 尾延迟悖论：MT7981B `PPE → QDMA(SCH2) → PSE → WDMA0` + PR #7 WED RED / 限深协同 `[2026-12-05 全量真机实测收口 · 硅片直通证妥 / 下行尾延迟模型证伪 · 已退回默认态]`

- **深度硬件可行性与厂商源码核查（2026-12-05 基于精确 Linux 6.12.112 + MediaTek 厂商 `mtk_hnat` / `mtk_eth_soc` / `mtk_wed` 源码及 PR #7 `07c4afea` 完成 `[事实]`）**：
  1. **`ib2` 位域零冲突与厂商 `MTK_HNAT_V4` 实证**：Linux 6.12.112 `mtk_ppe.h:67,73-79` 证实 NETSYS v2 `ib2` 各字段完全互斥：`QID_V2` (`[6:0]`)、`PORT_MG_V2` (`[7]`)、`PSE_QOS_V2` (`[8]`)、`DEST_PORT_V2=PSE_WDMA0_PORT(8)` (`[12:9]`)、`RX_IDX` (`[18:17]`)、`WDMA_WINFO_V2` (`[19]`)。核查 MediaTek 厂商 `mtk_hnat`（`hnat.h:245-263,626` + `hnat_nf_hook.c:1718-1745,1890-1907`）：厂商注释显式区分 `/* MT7622 wifi hw_nat not support QoS */` 与 **NETSYS v2 (`MTK_HNAT_V4` = MT7986/MT7981)**，在 `MTK_HNAT_V4` 下对 `NR_WDMA0_PORT` **直接同时置位 `iblk2.fqos = 1` + `iblk2.qid` + `iblk2.dp = NR_WDMA0_PORT` + `iblk2.winfoi = 1` + `iblk2.rxid` + `winfo.{bssid,wcid}`**，且仅在无 WHNAT 时才打 `HQOS_MAGIC_TAG` VLAN 绕回标签（`&& (!whnat)`）；而 Wi-Fi 上行（`FROM_EXT(skb)`）或已从 QDMA 入的包（`sport == NR_QDMA_PORT`）则显式置 `fqos = 0` 防环路。
  2. **主线 Linux 6.12.112 前置寄存器与厂商逐队列硬件 MIB 计数器**：核验 `mtk_eth_soc.c:123-168,2936-2959,3516-3523,4564-4582,5944-5972`（`mt7986_reg_map` / `mt7981_data`）证实以下寄存器已在主线就位：`QDMA_BASE=0x4400`、`QDMA_PAGE=0x45f0`、`QDMA_FC_THRES=0x4610`（`FC_THRES_DROP_MODE | FC_THRES_DROP_EN | FC_THRES_MIN`）、`QDMA_HRED2=0x4644`（`0x0`）、`QDMA_FQ_CNT=0x4728`（2,048 槽 FE SRAM `scratch_ring`）、4 组调度器 `QDMA_TX_4SCH_BASE=0x4798/0x479c`（厂商 `hnat_debugfs.c:1774-1860` 证实每 16 位布局为 `BIT(15)=WRR/SP, BIT(11)=MAX_RATE_EN, MAN[10:4], EXP[3:0]`）、`PSE_DROP_CFG=0x300`、`PSE_PPE_DROP(0)=0x300`。另从 `hnat_debugfs.c:1924-1939` 查明 NETSYS v2 QDMA 内置**逐队列硬件发包与早丢计数器 `QTX_MIB_IF` (`0x46bc`)**（置位 `MIB_ON_QTX_CFG=BIT(31) | VQTX_MIB_EN=BIT(28)` 后读 `QTX_CFG(id)` 得硬件 `packet count`、读 `QTX_SCH(id)` 得硬件 `packet drop`，读毕清除）——可直接在硅片层一锤定音验证流量是否真正走过 QDMA 队列与是否发生早丢！
  3. **WED v2 `TX_BM` 硬件约束与 `mt76` Token 分区核查**：核查 `mtk_wed.c:645-657,1485-1513` 与 `mt76/{wed.c:81-90,mt7915/mmio.c:692-696}` 证实：(a) `mt76_wed_offload_enable()` 将软件 `dev->token_size` 设为 `wed->wlan.token_start = MT7915_TOKEN_SIZE - wed->wlan.nbuf`，故缩小 `wed->wlan.nbuf` 后 SW token `[0..token_start-1]` 与 WED HW token `[token_start..8191]` 仍严格互斥；(b) **关键硬件陷阱**：`mtk_wed.c:1486-1491` 原厂硬编码 `MTK_WED_TX_BM_CTRL_RSV_GRP_NUM = MTK_WED_TX_RING_SIZE / 256 = 8`（即 1,024 tokens），若将 `wed_tx_tokens` 缩至 `< 1024`（如 `512`）而未钳位 `rsv_grp`，将导致 `RSV_GRP_NUM > VLD_GRP_NUM`，故内核补丁 `999` 中显式加入了 `rsv_grp = min_t(u32, MTK_WED_TX_RING_SIZE / 256, vld_grp)` 钳位；(c) `mt7915/mcu.c:2366` 原厂硬编码 `RED_GLOBAL_TOKEN_WATERMARK` 为 `high=3840 / low=2304`（约 55–92 ms 队列，且在 `nbuf < 1792` 时会发生 `u16` 下溢），必须按当前有效 `nbuf` 校验与缩放。
  4. **关键硅片风险与边界发现（主线 + 厂商对照新识别 `[事实 + 推断]`）**：
     - **风险 A — `QDMA_FQ` 2,048 槽共享缓冲耗尽与有线队头阻塞**：`mtk_eth_soc.c:4568` 的 `PSE_PPE_DROP(0)=0x300` **仅保护直连 `PPE → WDMA0`**；开启 S4（`PPE → QDMA → WDMA0`）后，若慢速 Wi-Fi 客户端停顿反压 `QDMA`，且 `QDMA_FC_THRES` / `QDMA_HRED2=0` 的自动早丢阈值不足以限制 `qid=12` 占用，单条卡顿 Wi-Fi 队列可能耗尽全机共享的 2,048 槽 `QDMA_FQ`，触发 `MTK_INT_STATUS2 (0x08)` 中的 `MTK_FE_INT_FQ_EMPTY (BIT 8)` 并饿死有线 `SCH0`（GMAC1/AN8855）！
     - **风险 B — `nft` flowtable 不传 `skb->mark` / `DSCP`**：核查 `net/netfilter/nf_flow_table_offload.c:99-105` 与 `mtk_ppe_offload.c:338-372` 证实，Linux 6.12 `nft` flowtable 不向驱动传递 `skb->mark`/`priority`/`DSCP`，故交互/短流隔离必须前置到 `nftables` 准入层（`ct bytes > 262144`）。
- **四层软硬件协同架构与 PR #7（`07c4afea`）三补丁栈整合（零重复、默认完全兼容原厂行为）**：
  1. **Layer 1 — 准入分层与 WMM 隔离（零内核改动，`nftables` / PR #7 `fw4` `/etc/owrt-fw4-offload.conf`）**：通过 `ct bytes > N`（64K/256K/1M）及 DNS 53 等短流豁免仅让长下载大象流进入 `flow add @ft` 硬件卸载；短交互流留在软件 `mac80211` AQL/fq_codel 路径（执行任何 `ct bytes` 规则前**必须先核实 `net.netfilter.nf_conntrack_acct=1`**）。
  2. **Layer 2 — 独立调度器硬件整形（内核补丁 `999-s4-wdma-hqos-and-wed-rsv-clamp.patch`，`fddf91d1...`）**：在 `mtk_ppe_offload.c` 为 `PSE_WDMA0_PORT` 条件调用 `mtk_foe_entry_set_queue(eth, foe, qid)`，将卸载的 Wi-Fi 大象流导向**独立硬件调度器 `SCH2` 的专用队列 `qid=12`**（`MTK_QTX_SCH_TX_SEL_V2=2`，与有线/DSA 队列 `0..9` 所在 `SCH0` 隔离），并通过 `/sys/kernel/debug/ppe0/wdma_hqos`（默认 `en=0` 旁路）支持实时调速并直读 `qtx_pkt`/`qtx_drop`（`QTX_MIB_IF`）、`fq_count`、`fe_int`（`MTK_INT_STATUS2`）、`pse_iq`/`pse_oq`；同时在 `mtk_wed.c` 加入 `rsv_grp` 钳位。
  3. **动态空口速率反馈环**：轻量守护脚本每 0.5–1 s 读取 `iw station dump` / `rc_stats` 预期吞吐，将 `wdma_hqos` 限速动态写入 `0.85 × min(active_sta_expected_throughput)`，把拥塞点死锁在具备早丢能力的 QDMA 内部，而非不可控的 WMAC PLE 队列。
  4. **Layer 3 — 基于 PR #7 的 WED RED 实时调水线 + 增量硬件 Token 上限（不重复造轮子）**：
     - **底座（PR #7 `07c4afea` 原版）**：直接合入 `900-wifi-mt76-mt7915-tunable-wed-red-watermark.patch`（`d7c26b4f...`），提供 `wed_red_high_mark`/`wed_red_low_mark` 模块参数及 `/sys/kernel/debug/ieee80211/phy*/mt76/wed_red_watermark` 实时读写（带 `dev->mt76.mutex` 互斥、RED 关→改→开热重载与失败自动回滚、`"default"`/`"stock"` 一键复位及 SER 复位保留）。
     - **增量叠加**：在 `900` 之上零 fuzz 叠加 `901-s4-mt7915-wed-tx-tokens.patch`（`cee0c405...`），新增只读启动参数 `wed_tx_tokens`（默认 `4096`，钳位 `[512..4096]` 且 128 对齐），驱动 `wed->wlan.nbuf` 并按实际 `nbuf` 保护/缩放 `wed_red_watermark` 上限与默认值（`wed_tx_tokens=4096` 时与 PR #7 100% 逐位一致；仅当实时 RED 水线扫描无法有效降延迟时才在 S4-E4b 评估缩减 `wed_tx_tokens`）。
- **PR #7 预上线 4 项前置缺口核对（执行真机实验前必守） `[事实]`**：
  1. 手动 `insmod` 忽略 `/etc/modules.d/mt7915e`，必须显式传 `wed_enable=Y` 并在测试前读 `wed_red_watermark` 确认 `wed_active=1`；
  2. 模块卸载/重载会使 `phy` 索引递增（`phy0 → phy1/...`），所有脚本须动态定位 `/sys/kernel/debug/ieee80211/phy*/mt76/wed_red_watermark` 而非写死 `phy0`；
  3. PR #7 的 `mt7915_kmod_trial_guard.sh` 在 `confirm` 后无自动回滚且尚未在 WED 活跃态实机验证 `rmmod` 解绑，因此 S4 候选以完整单变量 `sysupgrade` 镜像交付，运行期改动优先走免重启 `debugfs`（`wdma_hqos` 与 `wed_red_watermark`）；
  4. 启用任何 `nft` `ct bytes` 大象流准入规则前，必须核实并开启 `sysctl -w net.netfilter.nf_conntrack_acct=1`。
- **将全部 `[待验证]` 项转化为 5 个单次可证伪真机实验（S4-E5 → S4-E1 → S4-E2 → S4-E4a/b → S4-E3）**：

| 实验编号与目标 `[待验证]` | 单次触发开关与负载 | 硬件寄存器 / 遥测观测项 | 通过（PASS）vs 证伪（FALSIFY）硬门槛 | 立即中止与恢复 |
|---|---|---|---|---|
| **S4-E5（先测基线与准入）：25.12.6 原厂 HFO+WED 复现 + `nft` `ct bytes > 262144` 准入贡献** | 默认 `wdma_hqos en=0` + `wed_tx_tokens=4096` + `wed_red_watermark=stock`；先核 `nf_conntrack_acct=1` 与 `txinfo` 在途 token 占用，再加 `ct bytes > 262144` 过滤短流 | 双向 `ppe0/bind` 包/字节增长、`wed/txinfo` `TX_BM` 占用、饱和下载 LAN TCP 建连 p95 / 无标记 BE 交互 p95、下载 `CPU-s/GiB` | 复现原厂 HFO+WED CPU 大降与延迟跳变（确认是否 `≥+20 ms`），并直接剥离「短流误卸载」与「大象流灌满 WA token / WMAC PLE」各自贡献占比 | 还原 `nft` 规则 |
| **S4-E1：无 `mtk_hnat` 下硅片 `PPE→QDMA(qid=12)→WDMA0` `WDMA_WINFO_V2` 透传验证** | `echo "1 12 2 0" > /sys/kernel/debug/ppe0/wdma_hqos`（开启重定向、不限速）+ `HFO=1, WED=Y`；10 s 单流 TCP 下载（WAN → 5G STA） | `/sys/kernel/debug/ppe0/wdma_hqos` 的 `qtx_pkt`（`QTX_MIB_IF`）、`ppe0/bind` 的 `ib2` 字段、STA 吞吐、`dmesg` FE/WED 复位计数 | **PASS**：`qtx_pkt(qid=12) > 50,000` 且 STA 吞吐 `≥300 Mbps` 且零 RST/零复位；**FALSIFY**：`qtx_pkt==0`（PPE 忽略 `PSE_QOS_V2`）或 `qtx_pkt>0` 但 STA 无收包（QDMA 丢失 `WDMA_WINFO_V2`）或触发任何 FE/WED 挂起 | `echo 0 > .../wdma_hqos`；关 HFO |
| **S4-E2：`SCH2` 硬件限速精度 + `QDMA_FC_THRES` 早丢防共享 2,048 槽 `QDMA_FQ` 耗尽与有线队头阻塞** | `echo "1 12 2 200000" > .../wdma_hqos`（限速 200M）+ 1 Gbps WAN→5G 6 流饱和压测 + 并发有线/本机探针 | STA 实测吞吐、`qtx_drop(qid=12)`、`fq_count`（`0x4728` 低 16 位空闲槽数）、`fe_int`（`BIT(8) FQ_EMPTY`）、并发探针 p95 | **PASS**：STA 吞吐落在 `200 Mbps ±10%`、`qtx_drop > 0`、全程最小 `fq_count ≥ 256`、`FQ_EMPTY == 0`、有线/本机探针 p95 `< 2 ms`；**FALSIFY**：`fq_count < 64` 或 `FQ_EMPTY` 置位或探针 p95 `> 5 ms` | `echo 0 > .../wdma_hqos`（立即恢复旁路释放队列） |
| **S4-E4a / E4b：PR #7 `wed_red_watermark` 免重启水线扫描 + 可选 `wed_tx_tokens` 硬件池上限隔离** | 保持 `wdma_hqos en=0`（旁路）；**E4a** 免重启实时写 `wed_red_watermark` 扫描 `2048 1024 → 1024 512 → 512 256 → 256 128`；仅当 E4a 无法拉低队列时再在 **E4b** 测 `wed_tx_tokens=512 / 1024` | 峰值 5G 吞吐、饱和 LAN/无标记 BE 交互 p95、`wed/txinfo`、`hw-queues`、WED 复位计数、`MemAvailable` | **PASS**：峰值吞吐保留 `≥95%` 且满载 LAN p95 较原厂 HFO+WED 下降 `≥15 ms` 且 0 复位；**FALSIFY**：吞吐跌落 `>10%` 或无法改善尾延迟 | `echo stock > .../wed_red_watermark`；恢复 `wed_tx_tokens=4096` |
| **S4-E3：全栈最优胜出层组合在近距（`-47 dBm`）与降速场景的 CPU + 尾延迟端到端裁决** | 仅组合在 E5/E1/E2/E4 中独立通过门禁的胜出层，对比现网 `Phase A (HFO=0)` 与原厂 `HFO=1+WED` 齐速 ABBA（含 PMUv3 硬件计数确认 A53 卸荷幅度） | 下载 `CPU-s/GiB`、PMUv3 cycles/GiB、满载 LAN TCP 建连与无标记 BE 交互 p95、WAN p95、`fq_count`、`dmesg` | **PASS**（须三项同时满足）：(a) 下载 `CPU-s/GiB` 较现网降 **≥40%**（`≤12`，目标 `5–8 s/GiB`），(b) 满载 LAN p95 **压回 `<33 ms`** 且吞吐降幅 `≤5%`，(c) 零 `FQ_EMPTY`/零复位；任一不满足即 **FALSIFY** 并保留低延迟软件转发路线 | `echo 0 > .../wdma_hqos` + `echo stock > .../wed_red_watermark` + 关 HFO/WED |

- **2026-12-05 Phase S4 真机实测完整结果（`1ae50ad7...`，零闪存配置改动、死手全程守卫、测毕已还原 `WED=N / HFO=0 / wdma_hqos=0` + Phase A） `[事实-已实测]`**：
  - **死手护栏与在线 `WED=Y` 解绑实证**：RAM-only `/tmp/s4-wed-guard.sh` 先后在安全 `WED=N`（5 s 超时自动复位 `wdma_hqos=1→0`）与**活跃 `WED=Y, wed_active=1`（`512` tokens，300 s 超时于 `uptime 2836→2845` 仅用 9 s 自动完成 `wdma_hqos=0 → fw4 reload → wifi down → rmmod mt7915e → insmod wed_enable=N → wifi up (phy7-ap0) → Phase A`）**两次实跑到期自动回滚通过；同步证妥 MT7981B 在 `HFO=off + wifi down` 后**支持安全在线 `rmmod mt7915e` 解绑 `WED=Y`**（3/3 次成功，仅触发上游已知 `mt76_dma_cleanup` 卸载 `WARNING`，0 挂死 / 0 Oops；动态发现全程自动跟踪 `phy0/1 → phy2/3 → phy4/5 → phy6/7 → phy8/9 → phy10/11`）。
  - **同吞吐 CPU 与尾延迟并列实测表（明确标注每组窗口时长 `dt`、样本数 `n`、吞吐、`raw s/GiB`、`LAN_TCP_BE/VO p95`、`LAN_ICMP p95` 与 `networkQuality` RPM）**：

| 实验 / 工况 | 窗口 (`n, dt`) | 实测吞吐 (`cli`) | 路由器 `C0 / C1` (`raw s/GiB`) | `LAN_TCP_BE` p50/p95/max (`>30ms`) | `LAN_TCP_VO` p95 | `LAN_ICMP` p95 | `networkQuality -v` (DL/UL/RPM) | 核心硬件遥测与裁决 |
|---|---|---:|---:|---:|---:|---:|---|---|
| **基线：SFO + Phase A（`WED=N, HFO=0`）饱和 DL** | `n=2, 13.1–13.2s` | `540.0 / 656.5M` | `40/88%` – `46/97%` (**`20.39 / 18.72`**) | `9.5/23.7/32.6` – `15.3/33.6/43.1 ms` | — | `14.7 / 31.0 ms` | `382.2M / 436.2M / 578 RPM` (`HTTP_ld 475 RPM / 126ms`) | CPU1 触顶 97% 地板 |
| **基线：SFO + Phase A 齐速 410M DL / 250M UL** | 各 `n=2, 12.9–13.2s` | `410.0M DL` / `250.0M UL` | DL **`19.81–20.18`** / UL **`21.01–21.23`** | DL `5.8/10.1–11.2 ms` / UL `5.0/7.5–8.4 ms` | — | DL `6.9–8.2` / UL `6.6–7.1 ms` | — | 同速对比锚点（spread <2%） |
| **对照 `C1`：`WED=Y (4096) + HFO=0`（零窗中 SSH）** | `n=2, 15.4s` | `476.3 / 510.3M` | `56/72%` – `61/69%` (**`21.80 / 22.73`**) | **`7.1–7.5 / 11.5–13.9 / 20.6 ms` (`0/245`)** | `8.5–9.9 ms` | `8.7–9.4 ms` | `274.6M / 460.8M / 736 RPM` (`HTTP_ld 325 RPM / 184ms`) | **关键控制组**：单开 `WED=Y`（无 PPE 卸载）零 `TCP_BE` 尖峰；另证 `WAN_TCP(1.1.1.1:443)` `1,015 ms` 超时在 `HFO=0` 同样出现（远端限速混淆因素） |
| **S4-E5a：原厂 `HFO+WED`（`4096/3840/2304`）410M / 饱和 DL / 250M UL** | 齐速 `n=2, 12.7s`；零 SSH 饱和 `n=3, 15.2s` | `410M` / `624–634M` / `250M UL` | 410M **`5.42–5.71` (−72.2%)**；630M **`2.73–2.79` (−86%)**；250M UL **`6.74–7.17` (−67%)** | 410M `33.7–100.3 ms`；630M **`71.3–90.0 ms` (`33–37/146`)**；250M UL **`71.8–84.0 ms`** | `8.5 ms` *(A2)* | **`6.8–8.2 ms`** *(r1 偶发 46.4)* | `122.1M / 526.6M / 561 RPM` (`HTTP_ld 178 RPM / 337ms`) | **复现 −72%～−86% CPU 狂降与 `TCP_BE` 71–104 ms 暴涨**，但 `LAN_ICMP` 仅 7–8 ms！ |
| **S4-E5b / `C2`：`HFO ct256k + 路由器 WMM_VO (0:106)`（零窗中 SSH）** | `n=2, 15.3–15.4s` | `473.8 / 606.4M` | `11/14%` – `11/13%` (**`4.58 / 3.32`**, −80%) | **`11.0–11.8 / 50.9–84.2 / 117.7 ms` (`20–32/123`)** | **`8.09–8.32 ms`** | **`7.40–7.68 ms`** | **`399.2M / 439.1M / 820 RPM`** *(单次初测，后被下方 ABBA 证伪)* | `ct256k` 与路由器下行 `WMM_VO` 无法消除 `TCP_BE` 尖峰，单次 `820 RPM` 后被下方对称 ABBA 证伪为噪声；**`TCP_VO` 与 `TCP_BE` 的 10× 剪刀差锁定上行腿** |
| **S4-E1：`PPE→QDMA(qid=12, SCH2)→WDMA0` 透传** | `n=2, 12.8s` | `268.4M` *(r2 满卸载)* | `11.2 / 11.2%` (**`7.15`**) | `5.3 / 88.2 / 149.2 ms` | — | `6.90 ms` | — | **PASS（硅片透传证妥）**：`ppe0/bind` 实证 `ib2=0x00fa910c`（`PSE_QOS_V2=1, qid=12, WDMA0, WINFO_V2=1`），`wdma+342,561` 帧、硬件 `qtx_pkt` 计数活跃、0 复位 |
| **S4-E2：`SCH2` 200M / 400M / 500M 硬件整形** | 各 `n=2, 12.7–12.8s` | `122–152M` / `111–191M` / `220–283M` *(S4-E3 组合 `441–451M`)* | `8.35–19.59` *(组合 `4.32–4.38`)* | `13.5–74.8 ms` *(即使 122M 轻载仍 74.8 ms!)* | `8.28–8.46 ms` | `6.1–7.9 ms` | `364.3M / 374.9M / 711 RPM` *(C4)* | **PASS（整形与 `FQ` 安全证妥）**：`minFQ=996–1,990 / 2,048`、`FQ_EMPTY==0`；**但无法压低 `TCP_BE p95`**（`60.4–65.4 ms`） |
| **S4-E4a：PR #7 `wed_red_watermark` 免重启扫描 + 零 SSH ABBA** | `2048/1024 → 1536/768 → 1024/512 → 512/256 → 256/128`（各 `n=1–2, 12.7–15.4s`） | `1024/512`: `563–668M`；`512/256`: **塌陷至 `131–243M`** | 100% 卸载下 **`3.12–4.03`** | 100% 卸载 ABBA：`3840` **`86.0`** / `1536` **`65.0`** / `1024` **`49.2–84.8 ms`**；`512/256` 仍 **`44.2–67.0 ms`** | **`7.42–8.52 ms`** | **`7.23–8.37 ms`** | `1024/512`: `286.8M / 486.7M / 785 RPM` | **FALSIFY（水线无效）**：干净 ABBA 证明只要 6 条流 100% 进硬件卸载（`C0=3.2–4.2%`），压低 RED 水线不能压低 `TCP_BE p95`；初测 `C3` 出现 `14.5–18.5 ms` 已查明系 ~15% 流量留在 CPU（`C0=23%`）的混淆 |
| **S4-E4b：`wed_tx_tokens = 512` 与 `2048`（硬件池缩减）** | `512`: `n=5, 15.3s`；`2048`: `n=4, 15.3s` + PMUv3 `10s` | `512`: **`0.2M`（死锁）**；`2048`: **`77.2–86.2M`（塌陷 −86%）** | `2048`: `16.47–18.77`（PMUv3 `C0 816M / C1 1.39B` cyc） | `2048`: 仅 `86M` 下仍 **`25.5–52.6 ms`** | `5.88–6.65 ms` | `5.57–6.03 ms` | `512`: DL None；`2048`: **`DL 8.8M / 31 RPM`** | **HARD FALSIFY**：`512` 致 `TX_BM_CTRL=0x00040004`（`vld=rsv=4` 零动态组死锁）；`2048`（`0x00080010`, `vld=16>rsv=8`）虽过包但 WA 固件硬依赖 `token_start=4096`，吞吐崩塌 |

  - **微秒级内核时间戳劈腿诊断与上行延迟精确定位（Mac 端 vs 路由器 `WO` RRO 四路隔离 `[事实-已实测]`）**：
    1. **三腿切分（`594.0 Mbps` 满卸载 `HFO+WED`）**：以路由器 `nft log` 记录微秒级 `S4_IN_SYN` / `S4_OUT_SA` / `S4_IN_ACK`：全部慢样本（`MAC_CONN = 62.7 / 81.8 / 86.2 / 146.1 / 188.4 / 227.7 / 293.0 / 359.7 / 499.7 / 688.2 ms`）中，路由器处理耗时恒为 **`0.09–0.13 ms`**、**下行 `SYN-ACK → ACK` 腿恒为 `4.8–13.3 ms`**，整段 **`57–681 ms` 100% 发生在 `SYN` 抵达路由器之前的上行腿**（另捕获 1 例上行 `ACK` 也延滞 `106.8 ms`）；同时 `hw-queues` 实测 PLE 仅占 17 帧（`0x013 / 0xddf`），`WED Route QM` 硬件计数证妥 `ICMP`、`TCP_VO` 与 `TCP_BE` 在路由器内走完全相同的 `R2Q → PPE0 → Q2H` 硬件路径。
    2. **四路隔离实验（`WED=Y + HFO=0 @579.2M` vs `WED=Y + HFO=1 @460.2M / 527.1M`，并发 `TCP_{BK,BE,VI,VO}` + `ping -k {DEF,BK,BE,VO}` + 50 ms Mac `netstat -qq -I en0` + 路由器 `WED_RROQM`）**：
       - **彻底排除路由器 `WO` RRO 重排**：`HFO=1` 下 `WED_RROQM_FDBK_ENQ_MIB` 占比仅 **`0.08%–0.09%`**（96–97 / ~11–12 万帧），反比零尖峰的 `HFO=0`（`0.87%`, 2,244 / 25.8 万帧）低 **10×**，`STA rx_drop = 0`。
       - **彻底排除 macOS `en0` `FQ_CODEL` 软队列排队**：50 ms 轮询实证 `en0 BK peak_q = 0`、`en0 BE peak_q = 1`（1/170 次采样），全部 AC `flow control = +0`、`stalls = +0`、`earlyDrop = +0`。
       - **排除法锁定 Mac Wi-Fi NIC 802.11 EDCA 硬件发送环在半双工信道上的 TXOP 饥饿 `[推断-排除法]`**：路由器侧 4 组 TCP 收到的 IP `TOS` 均为 `0x00`（非路由器 IP 分类差异），但延迟严格按 macOS `SO_TRAFFIC_CLASS` 映射的空口 WMM EDCA 优先级单调分层 `[事实-已实测]`——`HFO=1` 下，**与 `TID 0` 完全隔离、无任何大象流、队列为空但 EDCA 优先级最低的 `AC_BK (TID 1, AIFSN=7)`** 无论 TCP 还是 ICMP 均出现明显上行停顿，**表现反而比有大象流的 `AC_BE` 更差**（`TCP_BK p95=21.5–28.0 ms, max=55.0–64.2 ms, SYN_leg max=40.0–43.8 ms`；`PING_BK p95=34.3–36.4 ms, max=53.6–55.9 ms, 4/40 >30 ms`），`AC_BE (AIFSN=3)` 次之（`460M` 时 `max=110.6 ms / SYN_leg 97.2 ms`、`594M+` 时高达 `681 ms`），而 **`AC_VI (AIFSN=2, CWmin=7)`（`max 10.5–12.6 ms`）与 `AC_VO (AIFSN=2, CWmin=3)`（`max 9.5–10.1 ms`）全零尖峰**；同时查明 macOS 不带 `-k` 的默认 `ping` 走高优队列（`p50 5.55–5.60 ms`，与 `ping -k VO 5.38–5.45 ms` 相同），显式 `ping -k BE` 为 `9.30–10.39 ms`、`ping -k BK` 跳至 `p95 34.3–36.4 ms`。对比 `HFO=0` 更高吞吐（`579.2 Mbps`）下 `TCP_BK/BE` 与 `PING_BK` 均 **`0` 尖峰** `[事实-已实测]`。由于无法直接读取 Mac Wi-Fi 网卡硬件 TX 发送环，据此通过排除法推断 **`[推断-排除法]`**：**`HFO+WED` 绕过 `mac80211` AQL 节流后，AP 连续发射背靠背 `AC_BE` 下行 A-MPDU 抢占半双工 5 GHz 信道，导致 STA 侧 Wi-Fi 网卡硬件 `AC_BE/AC_BK` 发送环长时间抢不到上行 TXOP**（其中「空队列 `AC_BK` 劣化于 `AC_BE`」是空口 EDCA 争抢的强支撑证据；由此彻底推翻旧「下行 WA 队列积压」模型，详见 [README.md §4 C13](README.md)）。
  - **`networkQuality -v` 对称 ABBA 复测（`n=4 vs 4 vs 3`，同步路由器 `/proc/stat` CPU，验证此前单次 `C2 820 RPM` 是否为噪声 `[事实-已实测]`）**：

| ABBA 分组 | 样本数 `n` | DL 容量 (均值/中位/范围) | UL 容量 (均值/中位/范围) | **综合 RPM (均值/中位/范围)** | `HTTP_loaded` RPM (均值/范围) | Idle RPM 范围 *(外部基线)* | 路由器 `raw s/GiB` (均值/范围) |
|---|---:|---|---|---|---|---|---|
| **A. `SFO + Phase A` (`WED=N, HFO=0`, `A1+A2`)** | **4** | `390.7 / 402.3M` `[336–422]` | `463.8 / 470.7M` `[373–541]` | **`762.8 / 793.0`** `[330, 609, 977, 1135]` *(A1 同 Idle 均 `1,056`)* | `399.2` `[209–528]` | `[2971–5895]` *(A1: 5236–5895; A2 骤降至 2971–2991)* | **`14.02`** `[13.07–15.08]` |
| **B. `C2` (`WED=Y + HFO ct256k + WMM_VO`, `B1+B2`)** | **4** | `326.3 / 308.9M` `[267–420]` | `481.0 / 453.8M` `[411–605]` | **`812.5 / 721.5`** `[624, 675, 768, 1183]` | `489.0` `[382–602]` | `[5543–6480]` | **`5.68`** `[2.97–9.33]` *(−59.5%)* |
| **C. `HFO stock` (`WED=Y + 原厂 HFO`, 无 `ct256k`/WMM)** | **3** | `337.5 / 366.2M` `[278–369]` | `493.0 / 506.7M` `[459–513]` | **`984.3 / 1,025.0`** `[749, 1025, 1179]` | **`655.0`** `[614–722]` | `[5258–5891]` | **`2.04`** `[1.82–2.37]` *(**−85.4%**)* |

  - **ABBA 复测与 S4 最终工程裁决**：
    1. **此前单次「`C2 (820 RPM)` 优于 `SFO (578 RPM)`」系外部边缘与组内波动噪声，复测不成立**：ABBA 下 `C2` 中位 RPM（`721.5`）低于 `SFO`（`793.0`），且在同 `Idle RPM (~5,200–6,480)` 对齐区间内 `A1 SFO`（`977/1,135`，均 `1,056`）与原厂 `HFO stock`（`n=3`, `[749, 1025, 1179]`，均 `984`，`HTTP_loaded 655 RPM`、`raw 2.04 s/GiB` −85.4% CPU）均优于 `C2`（均 `813`，且因 `ct256k` 额外耗 CPU 至 `5.68 s/GiB`）。原厂 `HFO stock` 与 `SFO`（`[330–1135]`）样本区间完全重叠，严格表述为：**RPM 不比 SFO 差，CPU 降 85%**；但原厂 `HFO+WED` 仍存在双向 DL 容量 −9%～−14% 以及满载单向下行触发 STA 侧 `AC_BE/AC_BK` 上行 TXOP 饥饿 `[推断-排除法]`（36–688 ms）的硬伤。
    2. **2026-12-05 追测：802.11 WMM EDCA 硅片/信标读回验证与正式对称 ABBA（`HFO stock + WED=Y (4096)`, `country DE`, `n=3–4`, `dt=15s`, 零窗中 SSH） `[事实-已实测]`**：
       - **两套 `hostapd` EDCA 参数的硬件/信标读回实证**：
         1. **路径 1（AP 本地发包 `tx_queue_data2_*` → `NL80211_CMD_SET_WIPHY` → `mt7915_conf_tx()` → `MCU_EXT_CMD(EDCA_UPDATE)`）**：首次在 MT7981B Band 1（5 GHz, `wmm_idx=2`）实测定位硅片硬件 EDCA 寄存器——`WF_ARB` `0x820f30d0..0x820f30dc`（`AC_BK/BE/VI/VO` 的 `AIFSN/ECWmin/ECWmax`，原厂 `AC_BE` `0x820f30d4 = 0x04060403` 即 `AIFSN=3, CWmin=15, CWmax=63`；影子 `0x820f3040`）与 `WF_TMAC` `0x820f425c`（`WMM Set 2 BE|BK TXOP`，原厂 **`0x003f0000`** = `63 × 32 µs = 2,016 µs`，与 `/var/run/hostapd-phy*.conf` 默认 **`tx_queue_data2_burst=2.0`** 按位吻合；2.4 GHz `0x820e425c = 0x00000000`）。实时下发 `NL80211_CMD_SET_WIPHY(TXQ_PARAMS)` 后，硬件寄存器按位跳变（如 `P1l`: `0x820f30d4 = 0x05080504`、`0x820f425c = 0x00000000`，且全部活动窗口前后 `HW0 == HW1` 零漂移），`DUMP_BEACON` 信标 WMM IE 保持不变；同时 `TCP_BK` 延迟单调响应直接证实 **`WED=Y` 硬件卸载帧（`~90–103 万` `WED_WDMA_RX_MIB(1)` 帧/15 s）严格受上述 WMAC 寄存器控制**。
         2. **路径 2（信标通告给 STA 的 `wmm_ac_be_*` → `hostapd DUMP_BEACON` 实读 `dd180050f2020101...`）**：`DUMP_BEACON` 实读捕获关键法规约束——`country DE`（`wireless-regdb` `wmmrule=ETSI`, EN 301 893）下 `hostapd` `wmm_set_regulatory_limit()`（`src/ap/wmm.c:43`）**静默钳位** `wmm_ac_be_aifs >= 3`、`ecwmin >= 4 (15)`、`ecwmax >= 10 (1023)`（即使 `SET` 返回 `OK`），在合规 ETSI 域下唯一能向 STA 更激进调优的字段是 `wmm_ac_be_txop_limit`（最高 `cot=6 ms` = `187 × 32 µs`，实读信标 `0000 → 2f00 / bb00` 且 `param_set_count` 自增，AP 硅片寄存器保持原值 `0x04060403 / 0x003f0000`）。另查 `tx_stats` 证实当前链路 `MU MPDU = 5` vs `SU MPDU = 715,648`，HE MU-EDCA 未触发，全程为常规 SU EDCA。
       - **正式对称 ABBA 全量实测表（`HFO stock + WED=Y (4096)`, `dt=15.0s`, 全程 `dmesg +0`, 每窗实读 `HW0==HW1`）**：

| ABBA 套件与工况 | 组别 (`n, dt`) | DL 吞吐 (均值/中位) | `raw s/GiB` (均值) | **`TCP_BE p95` 均值/中位 `[各窗]` (`max` / `>30ms` 合计)** | **`TCP_BK p95` 均值/中位 `[各窗]` (`max` / `>30ms` 合计)** | `VO p95` | `PING BE/BK` p95 中位 | 硬件寄存器 / 信标读回 |
|---|---|---:|---:|---|---|---:|---|---|
| **Suite 1 饱和 DL**<br/>`S0_STOCK` vs `P1l` | `S0_STOCK` (`n=4`) | `612.9 / 612.8M` | `3.42` | `38.9 / 38.2 ms` `[32.7–46.2]` (`max 44–99`, `73`) | `34.9 / 33.0 ms` `[29.3–44.3]` (`max 53–104`, `50`) | `8.3 ms` | `34.6 / 36.4 ms` | `0x04060403 / 0x003f0000` |
| *(路径 1: AP `AIFS=4, CW=31/255, TXOP=0`)* | **`P1l`** (`n=4`) | **`621.3 / 617.5M`** | **`2.69`** *(−21.3%, −86% vs SFO)* | **`55.2 / 56.1 ms`** `[27.6, 54.9, 57.3, 81.1]` (`max 39–104`, **`103`**) | **`11.4 / 11.2 ms`** `[11.0–12.1]` (`max 15–23`, **`0`!!**) | `8.1 ms` | **`18.2 / 10.9 ms`** | `0x05080504 / 0x00000000` |
| **Suite 2 齐速 410M DL**<br/>`S0_STOCK` vs `P1l` | `S0_STOCK` (`n=4`) | `409.3 / 410.0M` | `5.21` | `24.5 / 25.6 ms` `[17.5–29.2]` (`max 31–86`, `19`) | `19.4 / 20.2 ms` `[16.5–20.6]` (`max 30–56`, `6`) | `6.8 ms` | `15.2 / 19.9 ms` | `0x04060403 / 0x003f0000` |
| *(同速锚定 SFO `20.0 s/GiB`, `BE 10–11 ms`)* | **`P1l`** (`n=4`) | `409.9 / 410.0M` | **`3.84`** *(−26.3%, −81% vs SFO)* | **`30.3 / 23.3 ms`** `[20.5, 54.1, 22.8, 23.8]` (`max 75–398`, `29`) | **`8.5 / 8.5 ms`** `[7.7–9.4]` (`max 10–12`, **`0`!!**) | `6.7 ms` | **`10.6 / 8.2 ms`** | `0x05080504 / 0x00000000` |
| **Suite 3 饱和 DL**<br/>`S0_STOCK` vs `P1j` | `S0_STOCK` (`n=3`) | `608.9 / 636.3M` | `3.42` | `39.2 / 30.6 ms` `[27.5, 30.6, 59.5]` (`max 80–100`, `44`) | `36.6 / 37.5 ms` `[33.6–38.7]` (`max 62–1015`, `39`) | `8.3 ms` | `22.4 / 36.8 ms` | `0x04060403 / 0x003f0000` |
| *(路径 1 极简: `AIFS=4, CW=15/1023, TXOP=0`)* | **`P1j`** (`n=3`) | `596.5 / 585.9M` | **`2.92`** *(−14.6%)* | **`51.9 / 54.6 ms`** `[34.4, 54.6, 66.5]` (`max 45–96`, **`77`**) | **`18.6 / 19.4 ms`** `[16.1–20.4]` (`max 29–58`, `4`) | `7.8 ms` | `31.3 / 21.7 ms` | `0x040a0404 / 0x00000000` |
| **Suite 4 饱和 DL**<br/>`S0_STOCK` vs `P2b` | `S0_STOCK` (`n=3`) | `580.6 / 566.7M` | `3.65` | `50.6 / 55.8 ms` `[33.2, 55.8, 62.8]` (`max 70–97`, `62`) | `33.0 / 33.6 ms` `[31.5–34.0]` (`max 46–112`, `31`) | `8.0 ms` | `24.5 / 29.4 ms` | `BCN_txop=0` |
| *(路径 2 ETSI: `wmm_ac_be_txop=187`)* | **`P2b`** (`n=3`) | `584.1 / 575.4M` | `3.68` | `39.2 / 38.1 ms` `[23.7, 38.1, 55.7]` (`max 42–93`, `38`) | `32.9 / 33.8 ms` `[29.1–35.7]` (`max 68–153`, `33`) | `7.7 ms` | `25.8 / 39.7 ms` | `BCN_txop=187` *(重关联 `P2c` 亦 `42.3 / 31.3 ms`)* |
| **Suite 5 `networkQuality -v` ABBA**<br/>`S0_STOCK` vs `P1l` (`n=3 vs 3`) | `S0_STOCK` / **`P1l`** | `443.4M` / `402.0M` | `1.57` / **`1.40`** | **UL**: `424.3M` → **`504.3M` (+18.9%)** | **综合 RPM**: `S0` `703.3 / 762.3` `[563, 762, 784]` vs **`P1l` `690.6 / 739.3`** `[581, 739, 752]` *(中性重叠)* | — | — | `HW0==HW1` 全程锁定 |

       - **微秒级 `nft log` 三腿切分与双分量根因拆解（`P1l @569.5M` vs `S0_STOCK @546.2M`）**：
         - `S0_STOCK`：`TCP_BE` `UL_SYN p50/95/max = 8.50 / 77.97 / 89.87 ms`、`DL_SA = 3.68 / 5.49 / 14.87 ms`；`TCP_BK` `UL_SYN = 7.82 / 26.95 / 53.79 ms`。
         - **`P1l`**：**`TCP_BK (TID 1)` `UL_SYN` 被彻底清零至 `3.75 / 7.31 / 10.24 ms`**、`TCP_BE` `UL_SYN p50` 同步减半至 **`3.81 ms`**、`DL_SA` 恒为 **`3.46 / 5.81 / 7.36 ms`**（`PLE AC21=16`）；**但同窗口内的 `TCP_BE (TID 0)` 依然周期性进入持续 ~1.8 s 的平台期，连续 6+ 个 `UL_SYN` 探针稳定钉在 `81.4–87.8 ms`（`(ACK-SA) max = 85.7–92.7 ms`）**，且满载 570M 下 `WED_RROQM_FDBK_ENQ_MIB` 升至 **`8,631–11,016`（占 `175k–199k` `RRO_IND` 的 `4.4%–6.3%`**, 比此前 460M 轻载 `0.08%` 高 ~60×） `[事实-已实测]`。
         - **机理修正（见 [README.md §4 C14](README.md)）**：推翻「全部上行尖峰均仅源于单因素空口 EDCA 竞争」的早期简化模型，拆解为两个独立物理分量——(a) **半双工空口 EDCA 争抢**（被 `P1l` 100% 解决：`TCP_BK` 尖峰清零、中位 `UL_SYN −55%`、路由器 CPU 再降 21%–26%、双向 UL +18.9%）；(b) **`TID 0` 专属的 `~80–90 ms` 上行平台延迟**（不随空口 EDCA 消失，仅发生在承载 ~13,000 pkt/s 大象流上行 TCP ACK 的 `TID 0` 上；归因于 `WO` RRO `TID 0` BA 窗口老化重排或 Mac 网卡固件 `TID 0` 硬件发送环排队为 **`[推断]`**）。
       - **阶段性 EDCA 裁决（已被下方第 3 节 Component 2 突破超越）**：在未修 `mt76` 前，仅靠 `P1l`、`P1j`、`P1a`（`TXOP=0` 单窗 `71.6 ms`）及路径 2 `P2b/P2c` 无法独自压低 `TCP_BE` 残余分量。
    3. **2026-12-05 最终突破：Component 2 七项判别实验、上游 `mt76/mac80211.c` A-MSDU 孤儿滞留根因锁定、12 行修复正式对称 ABBA（F1/F2/F3）与一屏用户决策表 `[事实-已实测 + 源码/固件核验]`**：
       - **A. 七项判别实验完整因果链（同步保留被证伪假说及证伪依据）**：
         1. **Exp A — TID 迁移判别（100% 原厂 `mt7915e.ko` + `HFO+WED + P1l`）`[事实-已实测]`**：通过客户端 `SO_NET_SERVICE_TYPE` 将大象下载流的上行 TCP ACK（~13k pps）在 `SO_TC_BE (TID 0) → SO_TC_BK (TID 2) → SO_TC_VI (TID 4)` 间迁移，四路并发探测证实 `~91–97 ms` 平台尖峰 **1:1 严格跟随承载高速上行 ACK 的单一 TID 移动**（`A1` ACK 在 `BE`, `621.2M`：`BE p95/max = 41.6 / 96.6 ms` (`>30: 7`), `BK/VI` `0` 尖峰；`A2` ACK 在 `BK`, `296.1M`：`BK = 28.2 / 90.9 ms` (`>30: 4`), `BE = 6.6 / 7.5 ms` (`0` 尖峰)；`A3` ACK 在 `VI`, `627.6M`：**`VI = 26.3 / 96.6 ms` (`>30: 5`)，同时 `BE` 彻底清零至 `p95=9.6 / max=12.9 ms` (`0` 尖峰)**）。证实 Component 2 是「与高速上行流共享同一 TID 的同队列事件」，与 WMM 优先级高低无关。
         2. **Exp B — `WED_RROQM` 计数器与 3-leg `nft log` 对齐 `[事实-已实测]`**：确认全窗严格满足 `WED_RROQM_MID_MIB == FDBK_IND + FDBK_ENQ` 且 `FDBK_ENQ == FDBK_ANC`（无丢失反馈）。
         3. **Exp C — `WO` `ba_timeout_monitor` 20× 固件因果扫描（`[事实-已证伪]`）**：逆向 `mt7981_wo.bin`（NDS32 FreeRTOS v10.0.0，借 `CpuHeartBeatTimer=1000` 核实 `1000 Hz` tick 率，无签名/CRC 校验）精确定位 `ba_timeout_monitor` 老化阈值与轮询周期硬编码于 ILM 偏移 `0x01bdb` / `0x01dcb`（原厂均为 `0x64 = 100 ms`）。经纯内存 `/tmp/fw/mediatek/mt7981_wo.bin`（`firmware_class.path` 覆盖，测后 `printf "\n"` 清空）与不可伪造的 `dmesg` `trailer->fw_ver` 读回，在 100% 原厂 `mt7915e.ko` 下对 `10ms/5ms` (`DEV_T10_05`) → `20ms/20ms` (`DEV_T020`) → `100ms` (原厂) → `200ms/200ms` (`DEV_T200`) 实施 **20× 扫描**：稳态窗口（`w2`, `629–677M`, `ENQ=1,477–1,940`）中 `TCP_BE max` 纹丝不动——依次为 **`95.6 ms` (`>60: 7`) / `99.6 ms` (`>60: 5`) / `96.4 ms` (`>60: 7`) / `91.5 ms` (`>60: 4`)**！**100% 证伪「`WO` 100 ms BA 超时重排」假说**（早期 C14 推断废止）。
         4. **Exp D — `WED=N + SFO` 对照（`[事实-已证伪 Mac 网卡]`）**：原厂 `WED=N + SFO + P1l`（`655.3M`）下 `TCP_BE p50/p95/max = 8.4 / 14.1 / 30.3 ms`（`>60ms = 0`），`Mac en0 FQ_CODEL` 全队列 `fc=0, stalls=0, drop=0`，**100% 排除 Mac Wi-Fi 网卡/驱动**。
         5. **Exp E — 2×2 因子拆解（`WED=Y + SFO` vs `WED=Y + 部分 PPE` vs `WED=Y + 100% PPE`）`[事实-已实测]`**：
            - `WED=Y + SFO + P1l`（`0/6 PPE`, `630.5–650.1M`, `WED_RROQM_FDBK_ENQ = 5,436–7,634`）：**`TCP_BE p95 = 9.95–11.39 ms, max = 17.20–17.91 ms, >30ms = 0`**！**同步排除纯 `WED` 与 `WO RRO` 自身**。
            - `WED=Y + HFO + P1l` 部分卸载（`3–5/6 PPE`, `633.5–700.6M`, `Q2H ≈ 45k`）：`TCP_BE p95 = 9.64–10.73 ms, max = 12.84–20.08 ms, >30ms = 0`。
            - `WED=Y + HFO + P1l` **100% 卸载**（`4/4` 或 `6/6 PPE`, `Q2H` 骤降至 `~1,500`）：`4/4` 次立即复现 `TCP_BE max = 86–98 ms`！
         6. **Exp F — `Q2H` 稀疏度与跨 TID 注入间隔定律 `[事实-已实测]`**：
            - 当仅保留 `250 ms` 单路 `TCP_BE` 探针（`BE_ONLY_250ms`, `0 pps` 额外 `Q2H`, `DL=638.2M`）使主机 `Q2H(1)` 降至 ~30 pps 时，滞留不再封顶在 90 ms，而是**暴涨至 `p95 = 608–873.6 ms, max = 1,006.4–1,012 ms`**（触发 macOS 1.000 s SYN RTO；`nft log` 抓获 `sport=63938` 的 `SYN #1` 与重传 `SYN #2` 仅相隔 **`0.2 ms`** 于 `14713.7284` / `14713.7286` 才同步到达路由器协议栈，铁证 `SYN #1` 被锁死在路由器内部整整 1 秒！）。
            - 从客户端用**完全不同的 `BK (TID 2)`** 向路由器本机 `192.168.1.1`（走 `Q2H(1)`）注入轻量 UDP 探针，实测 `TCP_BE (TID 0)` 最大滞留严格线性锁死在 `1/rate`：`0 pps` → `92–1,008 ms`；`20 pps (50 ms)` → `max 53.4 ms`（`>60: 0`）；`50 pps (20 ms)` → **`p95 23.1–25.1 / max 30.6–32.1 ms`（`>60: 0`）**；`150 pps (6.7 ms)` → **`p95 14.6 / max 22.7 ms`（`>30: 0`）**。
            - **关键阴性对照**：将同样 `50 pps` 的 `BK` 流量改为经路由器转发进 **`PPE (Q2N)`**（`Q2H(1)` 不变），`TCP_BE` **依然卡死在 `p95 = 608.6 ms / max = 1,008.1 ms`**！由此证妥解卡触发器与 TID 无关，唯一条件是「任意下一帧抵达主机 `Q2H(1)` 队列」。
         7. **Exp G — `/dev/kmsg` 时钟对齐的硬件环微秒取证 `[事实-已实测]`**：以 10 ms 周期同时采样 `WED_RING_RX_DATA(1)`（`rc/rd`）、`WED_RTQM_Q2H_MIB(1)`、`ENQ-ANC` 及 `nft input` 标记。在 `603.9M` 下抓获 `sport=64197`（`RTT = 685.1 ms`, 估算发送 `15007.121`）：`t=15007.130` 时 `dQ2H=+1`, `rc=511→rd=513` (`rx_pend=1`)；**仅 10 ms 后（`t=15007.140`）`mt76_dma_rx_process()` 已将槽位 `0x512` 彻底读空并回填（`rc=512, rd=513, rx_pend=0`, `ENQ-ANC=0`）**——硬件环与 `WO/WED` 全程零积压！然而 `nft input` 直到 **`667 ms` 后的 `t=15007.8066`**（恰好伴随 `t=15007.800` 下一批 `dQ2H=+2, rc: 512→514` 到达）才收到该 `SYN` 包！**100% 锁定卡点在 `mt76_dma_rx_process()` 出环之后、`netif_receive_skb / nft` 之前——即 `mt76.ko` 内部软件缓冲！**

       - **B. 上游 `mt76/mac80211.c` 精确缺陷机理与 12 行修复补丁 `[事实-源码核验]`**：
         - **根因位点（OpenWrt 25.12.6 `mt76-2026.03.19~39c960c3/mac80211.c:928-949` `mt76_rx_release_burst()` 与 `1562-1580` `mt76_rx_poll_complete()`）**：
           1. 高速下行期间，Wi-Fi 客户端（Mac `en0`）将同一 TID 上的「非 PPE 帧（如发往路由器/新建流 `SYN`，标记 `first_amsdu=1, last_amsdu=0`）」与「已被 PPE 绑定的大象流上行 TCP ACK（标记 `last_amsdu=1`）」聚合成同一个 802.11 A-MSDU 发出。
           2. MT7981B WMAC 硬件拆解 A-MSDU 子帧并保留 `first_amsdu`/`last_amsdu` 位；`WED RTQM` 查表将 `last_amsdu=1` 的 TCP ACK 截走直达 `PPE (Q2N)`，而将 `first_amsdu=1, last_amsdu=0` 的非卸载子帧送入主机 `Q2H(1)`。
           3. `mt76_rx_release_burst()`（`mac80211.c:938-948`）将无 `last_amsdu` 的子帧挂在 `phy->rx_amsdu[q].head` 上等待 `last_amsdu` 拼装 `frag_list`（该拼装原本仅服务于 `mt76_rx_aggr_reorder()`，但在 `WED=Y` 下 `mac80211.c:1572` **已跳过 `mt76_rx_aggr_reorder()`**！），且 `mt76_rx_poll_complete()` 在 NAPI 结束时**从未刷新 `phy->rx_amsdu[q].head`**。
           4. 于是该孤儿子帧被无限期滞留在 `phy->rx_amsdu[q].head` 中，直到**任意 TID 上任意下一帧到达 `Q2H(1)`** 并撞开 `mac80211.c:933-936`（`!status->amsdu || status->first_amsdu || status->seqno != phy->rx_amsdu[q].seqno`）时才被意外吐出！这精确解释了为何 90 ms 探针呈现 `~85–100 ms` 平台、250 ms 探针呈现 `~608–1,012 ms` 停滞，以及跨 TID `BK` 往 `Q2H` 发包能瞬间解卡。
         - **12 行零开销修复补丁（已存档 `oracle:artifacts/mt76-wed-amsdu-orphan-flush.patch`，SHA256 `75a9adab...`，编译产物 `mt76-wed-amsdu-fix.ko` SHA256 `c0b86954...`，0 编译警告）**：
           ```diff
           --- a/mac80211.c
           +++ b/mac80211.c
           @@ -1566,6 +1566,18 @@ void mt76_rx_poll_complete(struct mt76_dev *dev, enum mt76_rxq_id q,
            	struct sk_buff *skb;
            
            	__skb_queue_head_init(&frames);
           +
           +	if (mtk_wed_device_active(&dev->mmio.wed) ||
           +	    mt76_npu_device_active(dev)) {
           +		int i;
           +
           +		for (i = 0; i < ARRAY_SIZE(dev->phys); i++) {
           +			struct mt76_phy *phy = dev->phys[i];
           +
           +			if (phy && phy->rx_amsdu[q].head)
           +				mt76_rx_release_amsdu(phy, q);
           +		}
           +	}
            
            	while ((skb = __skb_dequeue(&dev->rx_skb[q])) != NULL) {
           ```
         - **安全性与上游加固注记**：(1) 同一次 NAPI poll 内完整抵达的 A-MSDU 仍走 `mt76_rx_release_amsdu()`（`mac80211.c:901-917`）执行 CVE-2020-24588（FragAttacks）的 `rfc1042_header` 校验；(2) 若拟向上游提交，建议顺带将 `mac80211.c:901` 的校验条件由 `if (skb_shinfo(skb)->frag_list)` 加固为同时覆盖 `status->amsdu && status->first_amsdu`（防 NAPI budget=64 恰在子帧 0/1 间截断伪造 A-MSDU），并在 `MT76_HWRRO_V3`（MT7996）核对 `q` 与 `MT_RXQ_RRO_IND` 映射（本机 MT7981B WED v2 为 `MT76_HWRRO_DISABLE`，无此耦合）。

       - **C. `mt76-wed-amsdu-fix.ko` 纯内存验证与正式对称 ABBA 全量实测（2026-12-05，原厂 `mt7915e.ko wed_enable=Y` + 原子 `HFO stock`，零窗中 SSH，全程 `dmesg +0`）`[事实-已实测]`**：
         - **极限稀疏压测（`BE_ONLY_250ms`, `N=4`, `P1l`, `645.6M`, `Q2H=634`, `Q2N=174,242`）**：`CPU_raw = 1.83 s/GiB`（**−91% vs SFO**），`TCP_BE p50/p95/max` 由未修前的 **`8.0 / 608–873.6 / 1,006–1,012 ms`** 暴降至 **`5.9 / 8.9 / 10.3 ms`（`>30ms: 0`, 尾延迟降 100×！）**。
         - *(诚实异常记录：早期快速抽检 Test 2 同时启动 4 线程合计 ~40 SYN/s 并发压测路由器 `:53` 时，`BE/BK/VI/VO` 四个 TID 曾同步出现 2–6 次 `1,004–1,026 ms` 重传，`TCPSynRetrans=8, ListenOverflows=0`，疑似瞬时空口干扰或 `dnsmasq` 20 连接 TCP 并发上限 `[推断]`，非 Component 2；随后 Test 1/3/4 及下方 F1+F2 全部 14 个正式 ABBA 窗口合计 ~2,100 次 TCP 探针 **0 次** 1,000 ms 重传。)*

| 正式 ABBA 套件（`mt76-wed-amsdu-fix.ko` + `HFO stock + WED=Y`） | 组别 (`n, dt`) | DL 吞吐 (均值) | `CPU_raw s/GiB` (均值 / 中位) | **`TCP_BE p50/p95/max` (`[各窗 p95]` / `>30ms` 合计)** | **`TCP_BK p95/max` (`[各窗 p95]` / `>30ms` 合计)** | `VO p95` | `PING BE/BK` p95 | 硬件寄存器读回 |
|---|---|---:|---:|---|---|---:|---|---|
| **Suite F1 饱和 DL**<br/>`S0_STOCK` vs `P1l` | `S0_STOCK` (`n=4, 15s`) | `609.4M` | `3.51 / 3.12` *(−81% vs SFO)* | **`8.1 / 16.3 / 47.0 ms`** `[20.3, 14.5, 14.5, 15.9]` (`3 / ~600`) | `34.0 / 157.0 ms` `[40.9, 32.2, 26.8, 36.0]` (`47`) | `9.4 ms` | `15.2 / 35.6 ms` | `0x04060403 / 0x003f0000` |
| *(全部 12/12 PPE BND)* | **`P1l`** (`n=4, 15s`) | **`613.3M`** | **`2.70 / 2.70`** *(**−86.5%** vs SFO)* | **`6.6 / 10.9 / 26.9 ms`** `[10.3, 10.0, 13.1, 10.3]` (**`0 / ~600`!!**) | **`12.0 / 37.9 ms`** `[10.9, 12.2, 12.9, 12.1]` (`1 / ~600`) | `8.4 ms` | **`10.5 / 12.5 ms`** | `0x05080504 / 0x00000000` |
| **Suite F2 齐速 410M DL**<br/>`S0_STOCK` vs `P1l` | `S0_STOCK` (`n=3, 15s`) | `410.0M` | `4.79 / 4.68` *(−73.8% vs SFO)* | **`5.6 / 9.9 / 21.5 ms`** `[11.0, 9.5, 9.3]` (**`0 / ~450`**) | `16.0 / 39.6 ms` `[16.0, 15.6, 16.5]` (`2`) | `7.3 ms` | `10.3 / 17.3 ms` | `0x04060403 / 0x003f0000` |
| *(精确齐速对齐 SFO)* | **`P1l`** (`n=3, 15s`) | **`410.0M`** | **`4.32 / 4.27`** *(**−76.4%** vs SFO)* | **`5.3 / 7.3 / 21.6 ms`** `[7.4, 7.6, 6.9]` (**`0 / ~450`!!**) | **`8.3 / 20.0 ms`** `[8.5, 8.1, 8.4]` (**`0 / ~450`!!**) | `6.7 ms` | **`6.9 / 7.8 ms`** | `0x05080504 / 0x00000000` *(注：窗 02 前读 `0x06080504` 系 `b3` 动态 CW 状态位，AIFSN/ECW 一致)* |
| **Suite F3 `networkQuality -v`**<br/>`S0_STOCK` vs `P1l` (`n=3 vs 3`) | `S0_STOCK` / **`P1l`** | `423.3M` / `380.0M` *(−10%)* | `CPU: 15.2%` / **`14.6%`** (`/200`, −88% vs SFO `128%`) | **UL 容量**: `415.5M` → **`494.2M` (+18.9%)** | *(注：F3 解析脚本误匹配分向 `Downlink/Uplink Responsiveness`，漏采并行综合 `RPM`，为免二次断网未重跑，不外推 RPM)* | — | — | `HW0==HW1` |

       - **D. 2026-12-05 上游新颖性核查、v0.3.3 生产候选构建刷机验收（含 RPM 补齐 + 2.4G + 30 分钟稳定窗）`[事实-已实测]`**：
         1. **上游新颖性核查**：直接核对 `openwrt/mt76` 最新 master（HEAD `f79265b490`, 2026-11-26，虽新增了 `phy->rx_amsdu[q].lock` 与 teardown 路径 `mt76_rx_amsdu_flush_phy()`，但 `mt76_rx_poll_complete()` 仍未在 NAPI 末尾刷新孤儿帧）、`torvalds/linux` master、全部 `openwrt/mt76` GitHub Issues/PRs 及 `lore.kernel.org/linux-wireless`，确认**尚未被上游修复**。按 Linux 上游提交格式（含 `Fixes: 4f831d18d12d`、`Signed-off-by` 占位及 rebase 到 master `rx_amsdu[q].lock` 的注记）整理补丁草稿于 [910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch](../../../packaging/kernel/mt76/patches/910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch)（避开 `main` 上 PR #7 已占用的 `900-` 编号；仅留存仓库，未发出）。
         2. **干净原厂 ABI v0.3.3 生产候选构建与逐文件离线审计**：由 [build-v033-amsdu-candidate.sh](https://github.com/WenliangCao/owrt-rs/blob/9d43019319c7b1009c1c9903d261f3a4ab9fb147/tools/mt7981b/build-v033-amsdu-candidate.sh)（v0.4.0 后已删除） 在 `oracle` 装配 `openwrt-25.12.6-native-eleven-v0.3.3-mt76-amsdu-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin`（`14,223,648 B`, SHA256 `b1a680877cbab8a3bd6ba1706cf1ce74431cfa2ea128f642a8443fcb0c1358a0`）：
            - **内核 FIT 与 v0.3.3 (`5b4e7511...`) 100% 比特级一致**（`abc43bdc...`，无 PMU、无 `999`/`900`/`901`，原厂 `.vermagic = f0a7348f9cb959e1bf4d0447669b031e`）；
            - **11 个 Rust 组件、13 份 `/usr/libexec/owrt-stock/*`、`owrt-recover-c`、`wpad`、54/55 个 `.ko` 模块（含原厂 `mt7915e.ko` `092981b1...`）及 912 个常规文件与 v0.3.3 100% 逐字节一致**（`unexpected_changes = 0`）；
            - 仅替换 `mt76.ko`（`2a8f4774...`，`mac80211.c` 0 警告、0 新增导入符号、`__ksymtab_strings`/`.modinfo` 与原厂完全一致）、预装官方 `ethtool 6.15-r1`，并预置开机默认关闭（`ENABLED=0`）的 [owrt-s4.conf](../../../packaging/image/mt7981b/owrt-s4.conf) + [owrt-s4.init](../../../packaging/image/mt7981b/owrt-s4.init)（`S98owrt-s4` + `keep.d`）。
            - 刷前刷新配置备份（`b573622b...`, 53 成员）、端到端 SHA256 与 `sysupgrade -T` 校验通过后后台脱离刷入，首启 `26.7 s` 恢复，`tainted=4096` 零 `WARN`，`MemTotal=239,024 KiB`（`MemAvailable=134.4 MiB`），Phase A 免手工介入自动生效。
         3. **同机同窗口正式验收对称 ABBA（`b1a68087...`, `A1_SFO → B1_OPT5 → C_OPT4 → B2_OPT5 → A2_SFO`, 均经 `/etc/init.d/owrt-s4` 切换 + 硬件寄存器读回核验，同 `idle ~2,900–3,200 RPM` 窗口，全程每窗 `dmesg +0`）**：
            - **`SFO + Phase A` (`ENABLED=0`, `n=4`)**：
              - `networkQuality -v`：`DL 299.4M / UL 528.9M`，**`RPM 566.0`（中位 `572.5`, `[716, 534, 403, 611]`）**，`HTTP_loaded 374 [292,329,480,396]`，`CPU 115.0%/200`（`14.12 s/GiB`）；
              - 饱和 DL（`504.5M`）：`raw 21.52 s/GiB`，`TCP_BE p50/95 = 8.3/15.0 ms`（`max 18.8–27.3`, `>30: 0`），`TCP_BK p95 = 21.5 ms`（`>30: 6`）；
              - 齐速 `410M`（`408.7M`）：`raw 21.91 s/GiB`，`TCP_BE p50/95 = 6.4/10.7 ms`（`max 14.6–16.5`, `>30: 0`），`TCP_BK p95 = 17.3 ms`（`>30: 4`）。
            - **方案 4：`HFO + WED + mt76 修复 + 原厂 EDCA`（`owrt-s4 enable stock`, `n=3 NQ / 2 SAT / 2 410M`）**：
              - `networkQuality -v`：`DL 406.5M / UL 435.3M`，**`RPM` 中位 `783.0`（均 `767.7`, `[677, 783, 843]`；中位数高于 SFO，但区间与 SFO `[403–716]` 重叠、`n=3` 太小，不能下优劣结论）**，`HTTP_loaded 430 [426,487,378]`，**`CPU 14.9%/200`（`1.67 s/GiB`, −88.2% vs SFO）**；
              - 饱和 DL（`612.4M`）：`raw 3.33 s/GiB`（−84.5%），`TCP_BE p50/95 = 8.1/15.4 ms`（`max 25.6–40.4`, `>30: 1`），`TCP_BK p95 = 29.5 ms`（`>30: 16`）；
              - 齐速 `410M`（`406.2M`）：`raw 4.88 s/GiB`（−77.7%），`TCP_BE p50/95 = 6.1/11.3 ms`（`max 17.7–21.2`, `>30: 0`），`TCP_BK p95 = 21.1 ms`（`>30: 6`）。
            - **方案 5：`HFO + WED + mt76 修复 + P1l EDCA`（`owrt-s4 enable p1l`, `n=4`）**：
              - `networkQuality -v`：`DL 326.5M / UL 546.1M`，**`RPM` 中位 `604.0`（均 `546.2`, `[276, 531, 677, 701]`，含一次 `276` 离群值；中位数高于 SFO，但区间重叠、`n=4` 太小，不能下优劣结论）**，`HTTP_loaded 284 [172,253,289,422]`，**`CPU 13.9%/200`（`1.74 s/GiB`, −87.7% vs SFO）**；
              - 饱和 DL（`535.4M`）：**`raw 3.09 s/GiB`（−85.6%）**，**`TCP_BE p50/95 = 5.8/7.9 ms`**（`max 10.4–16.4`, **`>30: 0`**），**`TCP_BK p95 = 9.1 ms`**（`max 11.2–22.4`, **`>30: 0`**）——大样本下较 SFO 与方案 4 **再砍半**；
              - 齐速 `410M`（`410.0M`）：**`raw 4.11 s/GiB`（−81.2%）**，**`TCP_BE p50/95 = 5.2/7.0 ms`**（**`max 7.7–9.1 ms`**, **`>30: 0`**），**`TCP_BK p95 = 7.9 ms`**（`max 9.2–20.6`, **`>30: 0`**）。
            - **实测对比边界说明（方案 4 vs 方案 5）**：在大样本可控单向下载（饱和 + 410M，每组 ~600–1,200 次探针）与 CPU 效率上结论明确——方案 4 与方案 5 均将 CPU 压低 **−78%～−88%** 且双双通过 `<33 ms` 门禁，其中**方案 5 在饱和与 410M 下的 `TCP_BE/BK p95` 稳定优于方案 4 与 SFO（砍半且 `0` 尖峰）**；在 `networkQuality -v` 双向测试中，方案 4（`n=3, [677–843]`）与方案 5（`n=4, [276–701]`）的 `RPM` 中位数虽均高于 SFO（`n=4, [403–716]`），但三者区间重叠且样本量 `n` 较小（方案 5 含一次 `276` 离群值），**不能仅凭 `RPM` 下优劣结论**（另需注意 `P1l` 在双向并发下呈下行容量略低于方案 4、上行容量高于方案 4 的趋势）。
         4. **2.4 GHz 专项测试 + 冷启动 30 分钟零 `WARN` 连续稳定窗（方案 5 `ENABLED=1`）**：
            - **2.4 GHz 隔离与连通性**：确认 `phy0-ap0` Band 0 EDCA 寄存器保持原厂 `0x820e30d4=0x040a0403 / 0x820e425c=0x00000000`（`hostapd-phy0.conf` 零串扰）；现网 2.4G 客户端 `c8:f7:42:8f:5f:63`（`192.168.1.216`）从路由器直连及从 5G Mac 跨频段 `ping` 均 **10/10 0% 丢包**（`tx retries=0, tx failed=0`，`WED_TX_MIB(0)`/`Q2H(0)` 正常递增，0 条 `sta_rec unknown tag`）。
            - **30 分钟冷启动连续稳定窗（`UP=89→1,889 s`，每分钟 IPv4/IPv6/内存/关联/日志巡检 + 每 5 分钟一次 10 s 满载 6 流压测）**：**`dmesg` 全程 `271→271`（`+0` 行）**、**`tainted=4096`（`O` only，0 `WARN`/0 `BUG`/0 `Oops`/0 `sta_rec unknown tag`）**、2.4G 与 5G 客户端 **`+0` 次断联/重关联**（在线时长严格单调递增 `118→1,858 s` 与 `122→1,862 s`）、`MemAvailable` 稳守 `99–100 MiB`（零泄漏）、30/30 IPv4/IPv6 `200`、6/6 次满载突发（`382–618M`, 累计卸载 `463 万` `WDMA_RX` 帧）全部达 `CPU 2.51–3.64 s/GiB`、**`TCP_BE p95 7.6–10.0 ms`（`>30ms: 0`）**、**`TCP_BK p95 7.6–11.3 ms`（`>30ms: 0`）**（注：第 9 分钟起固件动态 CCA 使 `0x820f30d4` `ecwmin` 由 `5→6` 显示 `0x06080604`，`aifsn=4/cwmax=8/txop=0` 不变，第 10 分钟突发仍达 `618M / 2.51 s/GiB / BE 9.3 ms`）。
            - **收口状态**：验收完成后执行 `/etc/init.d/owrt-s4 disable --no-apply && reboot`，核实设备冷启回默认关闭态（`ENABLED=0, wed_enable=N, nft_hfo=off, tainted=4096` 零 `WARN`, Phase A 自动生效, `/tmp` 0% 占用, `MemAvailable=134.4 MiB`, 客户端全绿），日常默认开关静待用户拍板。

       - **E. 最终一屏用户决策对比表（全部五种配置全景中立对照 · 已补齐方案 4/5 `networkQuality` RPM · 最终默认开关由用户拍板）**：

| 候选配置（同机 `b1a68087...` 验收 + 历史基线对照） | **齐速 410M DL**<br/>`CPU_raw` · `TCP_BE p95` · `TCP_BK p95` | **饱和 505–620M DL**<br/>`CPU_raw` · `TCP_BE p95 (max)` · `TCP_BK p95 (max)` | **`networkQuality -v` 双向（同机同窗口补齐 RPM）**<br/>`DL / UL Mbps` · **`RPM 均值/中位 [各次]`** · `HTTP_ld` · `CPU` | **相对 `<33 ms` 门禁余量** | **切换命令、代价与权衡** |
|---|---|---|---|---|---|
| **1. `SFO + Phase A`（当前默认 OFF）** | **`21.91 s/GiB`** · `10.7 ms` (`0` >30) · `17.3 ms` (`4`) | **`21.52 s/GiB`** · `15.0 ms` (`19–27`, `0` >30) · `21.5 ms` (`25–37`) | `299.4 / 528.9M` · **`566.0 / 572.5`** `[716, 534, 403, 611]` · `374` · `115.0%/200` (`14.12 s/G`) | **通过**（齐速 `−22.3 ms`、饱和 `−18.0 ms`） | 默认态（`/etc/init.d/owrt-s4 disable`）；内存最宽裕（`134.4 MiB`），高载 CPU 吃满 |
| **2. `HFO stock + WED=Y`（未修 `mt76`, 原厂 EDCA）** | `5.21 s/GiB` · `24.5 ms` (`max 86`) · `19.4 ms` (`56`) | `3.42 s/GiB` · **`38.9 ms`** (`44–99`) · **`34.9 ms`** (`53–104`) | *(旧镜像 `n=3`)* `338–443 / 424–493M` · `703–984` · `1.57–2.04 s/G` | **未通过**（饱和超 `+5.9 ms`；稀疏流 `608–1,012 ms`） | 历史对照；存在未修 `mt76` 孤儿滞留缺陷，**已由方案 4/5 彻底取代** |
| **3. `HFO + WED=Y + P1l`（未修 `mt76`, AP EDCA）** | `3.84 s/GiB` · `30.3 ms` (`max 398`) · `8.5 ms` (`12`) | `2.69 s/GiB` · **`55.2 ms`** (`39–104`) · `11.4 ms` (`15–23`) | *(旧镜像 `n=3`)* `402 / 504M` · `691` · `1.40 s/G` | **未通过**（饱和超 `+22.2 ms`） | 历史对照；**已由方案 5 彻底取代** |
| **4. `HFO + WED + mt76 修复 + 原厂 EDCA`**<br/>*(保留原厂 EDCA)* | **`4.88 s/GiB` *(−77.7%)*** · **`11.3 ms`** (`18–21`, `0` >30) · `21.1 ms` (`35–41`) | **`3.33 s/GiB` *(−84.5%)*** · **`15.4 ms`** (`26–40`, `1/300`) · `29.5 ms` (`46–97`) | `406.5 / 435.3M` · **`767.7 / 783.0`** `[677, 783, 843]` *(中位数高于 SFO，区间重叠、`n=3` 不可下优劣结论)* · `430` · **`14.9%/200` (`1.67 s/G`, −88.2%)** | **`TCP_BE` 轻松通过**（齐速 `−21.7 ms`、饱和 `−17.6 ms`）；`BK` 饱和存原厂空口争抢 (`29.5 ms`) | 一键启用：`/etc/init.d/owrt-s4 enable stock`（+ 耗 ~34 MiB RAM）；保留 100% 原厂 EDCA，大样本 `CPU −78%～−88%` 且 `BE` 持平 SFO |
| **5. `HFO + WED + mt76 修复 + P1l EDCA`**<br/>*(含 5G AP `P1l` EDCA)* | **`4.11 s/GiB` *(−81.2%)*** · **`7.0 ms`** (`8–9`, `0` >30) · **`7.9 ms`** (`9–21`, `0` >30) | **`3.09 s/GiB` *(−85.6%)*** · **`7.9 ms`** (`10–16`, `0/600`) · **`9.1 ms`** (`11–22`, `0/600`) | `326.5 / 546.1M` · **`546.2 / 604.0`** `[276, 531, 677, 701]` *(含 `276` 离群值，区间重叠、`n=4` 不可下优劣结论)* · `284` · **`13.9%/200` (`1.74 s/G`, −87.7%)** | **全队列大样本显著通过**（齐速 `−26.0 ms`、饱和 **`−25.1 ms`**，30m 稳定窗 6 次突发 `0` 尖峰） | 一键启用：`/etc/init.d/owrt-s4 enable p1l`（+ 耗 ~34 MiB RAM）；大样本单向饱和与 410M 下 `BE/BK` p95 均砍半且 `0` 尖峰，`CPU −81%～−88%` |

---

### S5. 后台控制面风暴（本阶段按用户要求暂缓） `[事实]`

> **阶段状态**：按用户指令，S5a（30 s DHCP 续租级联）与 S6 本阶段均不纳入实施，以下保留完整事实归因备查。

> **2026-12-13 更正**：S5a 的主因是 IPv6 RA，不是 IPv4 续租，已用 `network.wan6.ra_holdoff=60` 解决，不再需要改 `dhcp.script` 或收窄触发器，见 [README 的 C16](README.md)。`netmon.sh`（S5b）已不存在。

- **S5a. 治理 60 s 校园网 WAN DHCP 续租级联（`59,534 CPU-s` = 14.3% 全机 CPU）**：
  - **机制**：`/lib/netifd/dhcp.script` 在每 30 s `renew` 时无条件执行 `ipcalc` 与 `proto_send_update`，导致 `netifd` 发出 `interface.update` 并触发 `/etc/init.d/packet_steering` 的 `procd_add_raw_trigger "interface.*" 1000 ... reload` 与热插拔脚本。
  - **方案**：(1) 在 `dhcp.script` 的 `renew` 分支对比 `(ip, subnet, router, dns, staticroutes, leasetime外参数)`，未变化时跳过冗余 `proto_send_update`（仅刷新租约状态或静默返回）；(2) 将 `/etc/init.d/packet_steering` 触发器收窄为仅响应设备新增/`ifup`，避免每 30 s 重刷并冲掉自定义 SMP/RPS 亲和性。
  - **预测与证伪**：`netifd + udhcpc` 子进程 CPU 降 **>85%**（42 天省 >50,000 CPU-s），且运行时 `rps_cpus` 保持稳定不被 30 s 覆盖。
- **S5b. `netmon.sh` 探针轻量化（`243,824 CPU-s` 含 PID 1 孤儿 = 58.4% 全机 CPU，71% 空闲 CPU）**：
  - **机制**：当前 shell 脚手架每 5 s fork ~35–40 进程并遗留 `(sleep 3; kill)&` 孤儿。
  - **方案（供用户按需选择）**：若需继续 24/7 保持 5 s 级连通性监控，可用单个静态 Rust/C 常驻进程替代（单 `epoll` 并发原始 ICMP/ICMPv6 + 非阻塞 UDP DNS + TCP HTTP 探测，**0 forks/s**，常驻 RSS <1 MiB）；或拉长 shell 探测间隔（如 5 s → 30 s）。
  - **预测与证伪**：单进程版可将 `netmon` + PID 1 孤儿 CPU 从 **~6–11% 单核降至 `<0.1%`（−98%+）**，空闲 `forks/s` 从 `13–41/s` 降至 **`<0.5/s`**。

---

### S6. 生产缺陷与闲置引擎清理（本阶段按用户要求暂缓） `[事实]`

1. **提升 `nf_conntrack_max`（`15360 → 32768`）**：单行 `/etc/sysctl.conf`，彻底消除 `dmesg` 中已发生的 `nf_conntrack: table full, dropping packet`（空闲内存增量 0）。
2. **卸载/禁用零使用的 `crypto_safexcel`**：42 天 `0` 中断却占用 500 MHz 时钟门控、4 个中断线程 + 4 个工作队列 + 4 DMA 环，且以 priority 300 遮蔽内核 `sha256-ce`（200）与硬件 `crc32x`（100）。不跑 IPsec 时移除 `kmod-crypto-hw-safexcel` 零代价净收益。
3. **可选评估停用 `urngd`**：硬件 TF-A SMC `trng` 已在 `hwrng` 活跃工作。

---

### S7. 研究用内核观测底座（单变量 `native-eleven` 零中断 PMUv3）+ SquashFS-Zstd `[单变量 PMUv3 候选已构建与审计]`

- **PMUv3 计数模式单变量 `native-eleven` 研究候选镜像（已完成全量离线单变量审计，见 §2.8）**：基于官方 `config.buildinfo`（保留 `CONFIG_ALL_KMODS=y`，保证 Linux `.config` **0 个原有 `=y` 选项被关闭**）仅开启 `CONFIG_KERNEL_PERF_EVENTS=y`（自动选中 `ARM_PMU`、`ARM_PMUV3`、`HW_PERF_EVENTS`、`HAVE_HW_BREAKPOINT`）与 `CONFIG_KERNEL_KALLSYMS=y`，在 `mt7981b-xiaomi-mi-router-ax3000t.dts` 追加 3 行 `pmu { compatible = "arm,cortex-a53-pmu"; };`，并沿用本仓库 `v0.3.3` `native-eleven` 生产镜像管线（保留全部 11 个 Rust 组件、11+2 份 `/usr/libexec/owrt-stock/*` 恢复副本、`owrt-recover-c`、`wpad-mbedtls`、4 个 LuCI 中文语言包与 AN8855 FIT DTB 补丁，仅离线原子替换 `kernel` + 精确 53 个镜像内 `kmod-*`，另配套 7 个 `wg0` WireGuard 离线侧车 `kmod-*` APK 仓库 + 66 KiB 静态 musl 工具 `a53-pmu-stat`）。可复现配方与清单见本地研究分支 `research/pmuv3-kernel-candidate`（未推送，未刷机）。
- **SquashFS 256 KiB XZ → Zstd（128 KiB 块）**：内核已内置 `CONFIG_ZSTD_DECOMPRESS=y`，仅需打开 `CONFIG_SQUASHFS_ZSTD=y`（`/overlay` 余 46.6 MiB），后续如需独立评估冷启动时再启用（本次 PMUv3 镜像刻意保持单变量未混入）。
- **可选定向用户态 ISA（仅按需）**：若未来存在重度 WPA3-SAE / `apk` / `ustream-ssl` 验签或 SSH 吞吐需求，再启用 `libmbedtls` 的 `MBEDTLS_SHA256_USE_ARMV8_A_CRYPTO_IF_PRESENT` 或针对性替换热路径中的 `musl` 标量 `memcmp`。

---

### 2.8 驱动与内核层研究产物、ABI 验证证据与恢复路径矩阵（2026-12-05 构建完成） `[事实]`

在 `oracle` 上基于与现网完全一致的 OpenWrt 25.12.6（`r33311-981c978eff` / Linux `6.12.112` / OpenWrt GCC `14.3.0` / binutils `2.44` / musl `1.2.5` / `mac80211 v6.18.55` / `mt76 39c960c3`）及官方 `config.buildinfo` / `feeds.buildinfo` 原生构建，**所有研究产物仅存档于 `oracle:/home/ubuntu/owrt-25.12.6-research/artifacts/`，尚未向路由器写入任何字节**。

#### 2.8.1 基线可复现性与比特级 ABI 核验 `[事实]`
- **128 位内核 `.vermagic` MD5**：现网路由器 `kernel-6.12.112~f0a7348f9cb959e1bf4d0447669b031e-r1` vs `oracle` 基线构建 `.vermagic` = **`f0a7348f9cb959e1bf4d0447669b031e`**（**100% 一致**）。
- **未打补丁基线 `mt7915e.ko` vs 现网 `/lib/modules/6.12.112/mt7915e.ko`（SHA256 `092981b1...`）**：
  - `.text` (`579e49e9b3faeac4`)、`.init.text` (`b45fcac1afe36383`)、`.exit.text` (`3e71c5b4be18c91a`)、`.rodata` (`9b03167fb976d17a`)、`.data` (`c77d5e39f875874c`)、`.modinfo` (`c61b963a10df1178`) 六个节 **全部 100% 比特级一致**！
  - `modinfo` 与 `nm -u` 全部导入符号 **100% 一致**。
- **未打补丁基线 `mt76.ko` vs 现网 `/rom/lib/modules/6.12.112/mt76.ko`（SHA256 `bff0a321...`）**：
  - `.text` (`940f84094369f99d`, 55,256 B)、`.init.text` (0 B)、`.exit.text` (0 B)、`.rodata` (`b98bd1d2b5601f46`, 8,220 B)、`.data` (`e951bcb839ad9edd`, 144 B)、`.modinfo` (`5898a046c57e8c1f`, 98 B) 六个节 **全部 100% 比特级一致**，且 `nm -u` 全部导入符号 **100% 一致**。

#### 2.8.2 研究产物清单与静态核验结果 `[事实]`

| 产物 | `oracle` 归档路径与大小 | SHA256（前 16 位 / 完整见构建目录） | 静态 / 编译验证证据 |
|---|---|---|---|
| **产物 1a：S3c v2 补丁模块（对抗自查加固、免刷机热替换版）** | `artifacts/mt7915e-s3c.ko`（213 KiB stripped） | `8d7b355e31e651f64c04826e9d05e7c70425f94ad80b2116486f5f68b4142ecd` | 精确 stock ABI（`.vermagic = f0a7348f9cb959e1bf4d0447669b031e`）下 **0 编译警告**；`vermagic: 6.12.112 SMP mod_unload aarch64` 完全一致；**`nm -u` 与现网 `/lib/modules/6.12.112/mt7915e.ko` 0 差异（含 `dev_coredumpv` 全部对齐）**；仅新增 `parm: direct_irq:bool` (`0444`)；`objdump -d` 实证 `mt7915_rx_poll_complete` 读同总线 `rxq->regs->dma_idx`（`ldr w0, [x0]` + `dmb oshld`）判空且零 `tasklet_schedule`，`mt7915_irq_reset_mask` 在 `irq_lock` 下原子清 `irq_masked` |
| **产物 1b：S3c v2 源码补丁** | `artifacts/s3c-mt7915-direct-mmio-irq.patch`（8.2 KiB） | `bc1fd4f429741523c106487d4ea7003a799e0f6a8114a25de015598161b4180f` | 覆盖 `mt7915/{mt7915.h,mmio.c,init.c,mac.c}`（修复 v1 复位失明与非一致性 AXI 竞态两项高危缺陷） |
| **产物 2a：单变量 PMUv3 `native-eleven` v0.3.3 候选镜像（取代旧 stock-C 试制品）** | `artifacts/pmuv3-native-candidate/openwrt-25.12.6-native-eleven-v0.3.3-pmuv3-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin`（14.54 MB） | `9cf2835eebdd97d7740d9dca3328f2d4b9e7e3b46a230d36611457f4d3a902bd` | **单变量逐文件离线审计全通过**：相对生产 v0.3.3（`5b4e7511...`）**0 项意外用户态改动**、**858 个常规文件 100% SHA256 一致**（11 个 Rust 组件、11+2 份 `/usr/libexec/owrt-stock/*` 恢复副本、`owrt-recover-c`、`wpad-mbedtls`、4 个 LuCI 中文包全数核对通过）；Linux 6.12.112 `.config` 相对官方 `config.buildinfo` **0 项 `=y` 删除**（`DEV_COREDUMP=y` 等全部保留）；仅替换 `kernel` + 53 个镜像内 `kmod-*`（55/55 `.ko` 与新鲜 PMUv3 APK 逐字节一致，`/etc/apk/world` 仅第 20 行 `kernel=` 更新为 `.vermagic c0eaaea5d55a1ae97019b75fd5cc2ed2`，旧 vermagic 残留 `0`）。*(注：早期 stock-C 试制品 `69b34919...` 因缺少 11 个 Rust 组件、缺 AN8855 DTB 补丁且关闭 `ALL_KMODS` 意外删掉 ~150 个内置 `=y` 选项，已作废并由本产物取代)* |
| **产物 2b：PMUv3 AN8855 FIT 内核 & DTB & `wg0` 离线侧车仓库** | `artifacts/pmuv3-native-candidate/xiaomi_mi-router-ax3000t-pmuv3-an8855-kernel.bin`（4.70 MB）<br/>`artifacts/pmuv3-native-candidate/mt7981b-xiaomi-mi-router-ax3000t-pmuv3-an8855.dtb`（28 KiB）<br/>`artifacts/pmuv3-native-candidate/pmuv3-overlay-kmods/`（7 个 `wg0` APK + `packages.adb`，96 KiB） | `f7b30d9eb6d644abc56a0339358d8965dadac80399f90e7b8e17cd8e15491183`<br/>`2e1c71276828204b4b5d6f0001a6010185ca93395afc8f432895ddb4363c3d41`<br/>*(清单见分支 `research/pmuv3-kernel-candidate`)* | `nm vmlinux` 核实 `__arm64_sys_perf_event_open`、`arm_pmu_device_probe`、`armv8_cortex_a53_pmu_init` 全编入；保留本仓库 AN8855 FIT 规则（`switch@1f disabled` + `bootargs-append=" loglevel=4"` + 原始 `SOURCE_DATE_EPOCH=1792273538`），`dtc` + `difflib` 证明与生产 v0.3.3 AN8855 DTB 的**唯一差异仅为 3 行 `/pmu` 节点**；`mkimage -l` 核实 `Load/Entry = 0x48000000`；侧车仓库提供同 ABI（`c0eaaea5...`）的 `kmod-wireguard` 等 7 个 `wg0` 模块 |
| **产物 2c：零依赖 PMUv3 计数器工具（v2 250 ms 防回绕版）** | `artifacts/a53-pmu-stat-v2`（static musl ELF64） | `6ead01ad65cf873fb12d8d6bacc1bedaa54feced48a7af6807bc5cc69e4d7e2f` | 0 警告编译；纯 `SYS_perf_event_open`，适配 `PERF_PMU_CAP_NO_INTERRUPT`，增加 **250 ms 轮询 `read()`** 彻底消除 32 位计数器回绕，支持 `-s cache / stall / mem`（含 `0xE1/0xE0/0xE7/0xE8/0xE5/0xE4` 与 `0xC8/0xC0/0xC1/0xC7/0x18`），已在 Phase C 完成 Exp 1–4 实测并自路由器 `/tmp` 清理 |
| **产物 3（已由产物 5 取代）：S4 v2 原型补丁** | `artifacts/s4-wdma-hqos-prototype.patch`（6.5 KiB） | `b2ff9cddfbebee8455dc3a17ce66f8ee6b30ab509563637a2e0deee191ea8917` | 早期单内核原型，已升级合并进产物 5 的 3 补丁栈与完整候选镜像 |
| **产物 5：S4 + PMUv3 `native-eleven` v0.3.3 候选镜像与 3 补丁栈（基于 PR #7 `07c4afea`，已完成真机实测并退回默认态 `WED=N`）** | `artifacts/s4-native-candidate/out/openwrt-25.12.6-native-eleven-v0.3.3-pmuv3-s4-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin`（14,541,088 B）<br/>`artifacts/s4-native-candidate/999-s4-wdma-hqos-and-wed-rsv-clamp.patch`（7.4 KiB）<br/>`artifacts/s4-native-candidate/900-wifi-mt76-mt7915-tunable-wed-red-watermark.patch`（9.1 KiB，PR #7 `07c4afea` 原版）<br/>`artifacts/s4-native-candidate/901-s4-mt7915-wed-tx-tokens.patch`（4.8 KiB，增量叠加）<br/>`artifacts/s4-native-candidate/out/s4-overlay-kmods/`（完整 **8 个** 同 ABI `wg0` APK，含 `kmod-crypto-kpp`） | 镜像：`1ae50ad7e568c2c3360410d12fcdfa9a5118d049e946d3c1ad373557ba8c8ea6`<br/>`999`：`fddf91d1fcd2a813b519cb9b9d215fd70d96d9f215b8b1070627693b00b84362`<br/>`900`：`d7c26b4f41b4b9af26463515834ea499c2a0ab526fe24fff80e86c6fad0aadee`<br/>`901`：`cee0c4051cc475c98b73f92bd51897f6f5406f0ea3b62a5636162a10813a2b01` | **全链路 0 编译警告 + 单变量离线审计 + 真机全套 E5/E1/E2/E4a/E4b/E3 实测完结**：① `.vermagic = c0eaaea5d55a1ae97019b75fd5cc2ed2`，0 意外用户态改动，0 WARN / 0 Oops；② 真机证妥 `PPE→QDMA(SCH2)→WDMA0` 原生透传与整形，同步证伪 `wed_red_watermark` 下行假说与 `wed_tx_tokens<4096`（`512` 死锁 / `2048` 塌陷至 86M）；③ 实测完成后已通过死手退回默认旁路态（`WED=N, HFO=0, wdma_hqos=0` + Phase A）并清空 `/tmp`，**不合入生产基线** |
| **产物 4a：S3a 占空比硬件 OBSS 信标过滤补丁** | `artifacts/s3a-mt7915-obss-bcn-duty.patch`（3.7 KiB） | `9369517d1f067b2d4f3129ba3fafe60480f65d6bff8744c4bef15ce6167d066e` | 对精确 Linux 6.12.112 + backports 6.18.55 编译 `mt7915/{main,mac}.o` **0 警告**，`patch --dry-run` 干净通过；默认 `obss_bcn_duty_ms=0`（运行期可调），遇扫描/ACS/`MONITOR`/非 AP 自动常开 |
| **产物 4b：S3b `libnl-tiny` TLS 借还缓冲池补丁与 `.so`** | `artifacts/s3b-libnl-tiny-reuse-rxbuf.patch`（5.3 KiB）<br/>`artifacts/libnl-tiny-s3b.so.1`（stripped ELF64） | `186783870e55fc24b9ab3ee791221605474c2dd53697904236bc824293911a12`<br/>`dc1f3225a2d12de00f14877d61323da0b7c645aebdd75b55c1fb02f467d31fcf` | `-Wall -Werror -Wextra` 0 警告；导出符号与现网 `libnl-tiny.so.1` **100% 一致**；`oracle` 上 musl 1.2.5 实测 2,000 轮 netlink 收发 `minflt` **`1,608 → 234`（−85.4%）**、墙钟 −7.4% |
| **产物 4c：S3d 独立 stock-ABI 模块（按实收长度同步 RX DMA，与 S3c/S3e 完全解耦）** | `artifacts/mt76-s3d.ko`（132 KiB stripped）<br/>`artifacts/mt76-s3d-unstripped.ko`（1.2 MiB）<br/>`artifacts/s3d-mt76-rx-dma-sync-len.patch`（1.5 KiB） | `50e8d7af421ba1969dba41afec697c2e8468c99adb70c106e000dca05f413626`<br/>`b006771982503db1df0b86acb6c53136067fdd36bb24c69a52c3850c2ed6ba4d`<br/>`9e50278e4bc9ea87caff5617c29da08478a7197b6ba4d99f1563f388c20b6226` | 精确 stock ABI（`.vermagic = f0a7348f...`，`sizeof(task_struct)=3648`）下 `-Werror` **0 警告**；`__ksymtab_strings` **252 导出符号 100% 比特级一致**；`nm -u` 仅新增内核内置 `param_ops_bool`（现网 `mt7915e.ko` 已导入）；`modinfo` 仅新增 `parm: rx_sync_len:bool` (`0644` 运行期免断网 ABBA)；`objdump -d` 实证 `mt76_dma_dequeue` 按 `min_t(u32, dma_len, max_len)` 传参给 `__dma_sync_single_for_cpu` |
| **产物 4d：S3e 独立 stock-ABI 模块（`tx_free_done` 惰性唤醒 `tx_worker`，与 S3c/S3d 完全解耦）** | `artifacts/mt7915e-s3e.ko`（218 KiB stripped）<br/>`artifacts/mt7915e-s3e-unstripped.ko`（1.6 MiB）<br/>`artifacts/s3e-mt7915-lazy-tx-free-wake.patch`（8.1 KiB） | `eecfe6ced8c5ddeed9645914cec614205d4bb6c5b2f9df992f055a4f4d0a46ad`<br/>`878e11f50e3c55be670f3e6874a034cbb9fd3bfb048ba6e0ab696c6442d41c6f`<br/>`d154941a5693e8f5c3e1138fbfd9eddbe876d5931f8cadb27c698b736792bcb0` | 精确 stock ABI（`THREAD_CPU_CONTEXT=2288`）下 `-Werror` **0 警告**，`patch --dry-run` 干净通过；`modinfo` 仅新增 `parm: tx_free_lazy_wake:bool`（`0644` 运行期免断网 ABBA）；`nm -u` 仅新增 `ieee80211_txq_get_depth` 与 `mt76_tx_worker_run`（均已实证存在于现网 `/rom/lib/modules/6.12.112/{mac80211,mt76}.ko`）；`objdump -d` 实证全部 ARM64 `dmb ish` Dekker 屏障与零自旋锁 `wake_tx_queue` 快路径 |
| **产物 6：`mt76` WED+PPE A-MSDU 孤儿滞留 12 行修复补丁与 v0.3.3 生产候选镜像（已刷入并全验收通过，开关默认关闭）** | 镜像：`artifacts/v033-mt76-amsdu-candidate/openwrt-25.12.6-native-eleven-v0.3.3-mt76-amsdu-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin`（14,223,648 B）<br/>补丁：[packaging/kernel/mt76/patches/910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch](../../../packaging/kernel/mt76/patches/910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch)<br/>开关脚本：[packaging/image/mt7981b/](../../../packaging/image/mt7981b/owrt-s4.init) | 镜像：`b1a680877cbab8a3bd6ba1706cf1ce74431cfa2ea128f642a8443fcb0c1358a0`<br/>`mt76.ko`：`2a8f4774c139ba2a27981b06fd75bc6666c998f357ceae9ffa28df8e96873c59`<br/>内核 FIT：`abc43bdc4368f888277164ef39e6214cea9080998473bd8c6ed9bd507c39dafb` *(与 v0.3.3 比特一致)* | 原厂 ABI（`.vermagic = f0a7348f...`，无 PMU、无 `999`/`900`/`901`），`mac80211.c` 0 警告，`mt7915e.ko` 节级 100% 比特一致，11/11 Rust + 54/55 `.ko` + 912 文件与 v0.3.3 逐字节一致，预装 `ethtool` + 默认关闭 `owrt-s4`；已刷入完成 SFO vs 方案 4 vs 方案 5 同机 RPM ABBA、2.4G 与 30m 零 `WARN` 稳定窗验收并冷启回默认关闭态 |

#### 2.8.3 S3c 免刷机运行时模块热替换可行性评估 `[事实]`
- **结论：完全可行，无需刷写闪存即可安全实测！**
  1. 现网 `mt7915e` 模块 `refcnt = 0`（`/sys/module/mt7915e/holders/` 为空），内核未开启 `MODVERSIONS`，仅检查 `.modinfo` 的 `vermagic`；且已证明同源基线 `.text/.rodata/.data/.modinfo` 100% 比特级一致、`mt7915e-s3c.ko` 0 新增导入符号。
  2. `/lib/modules/6.12.112/mt7915e.ko`（位于只读 `/rom`）全程**不修改、不覆盖**，测试模块仅置于内存 `/tmp/mt7915e-s3c.ko`。
  3. **安全热替换协议（须用户单独批准后执行）**：
     - 在路由器后台起独立守护脚本（`setsid` 脱离 SSH 会话，防 Wi-Fi 短暂断开导致脚本被 `SIGHUP` 中断）：
       1. `wifi down` → 等待 2 s → `rmmod mt7915e` → `insmod /tmp/mt7915e-s3c.ko direct_irq=1` → `wifi up`；
       2. 启动 **25 s 死手回退定时器（dead-man's switch）**：若 25 s 内客户端未能重新连回 Wi-Fi 并触碰 `/tmp/s3c_ack` 确认文件（或 `dmesg` 出现 `BUG`/`Oops`/`WARNING`/`mt7915` reset），脚本自动 `wifi down && rmmod mt7915e && insmod /rom/lib/modules/6.12.112/mt7915e.ko && wifi up` 回滚至原厂模块；
       3. 确认接通后做对称同吞吐 ABBA（`direct_irq=1` vs `direct_irq=0` 或原厂模块），测后恢复原厂模块并删除 `/tmp/mt7915e-s3c.ko`。

#### 2.8.4 逐产物恢复路径与最坏情况矩阵（严格遵循 [RUNBOOK_AX3000T_RECOVERY.md](../../RUNBOOK_AX3000T_RECOVERY.md)） `[事实]`

| 研究产物 | 部署层级与闪存影响 | 正常回退路径 | 最坏情况与硬件恢复路径 |
|---|---|---|---|
| **组合固化（`phy1 rx-gro-list=0` + `IRQ 84→CPU1`）** | 仅写 `/overlay` 2 个脚本（+ 可选 `ethtool`）；**不碰内核/闪存启动分区**；已就绪脚本 [deploy-datapath-combo.sh](../../../tools/mt7981b/deploy-datapath-combo.sh) 与 [rollback-datapath-combo.sh](../../../tools/mt7981b/rollback-datapath-combo.sh)（默认 `--dry-run`，需显式 `--yes`） | 运行 `rollback-datapath-combo.sh --yes` 在线恢复 `rx-gro-list on` + `smp_affinity=3` 并删 2 个脚本（<10 s，免重启） | 脚本异常仅跳过调优，不影响 `preinit`/SSH；且部署脚本内置健康检查 + 65 s DHCP 续租复核失败自动回滚；最坏走 **Level 2 `lan4` mesh 键 failsafe** 删文件 |
| **产物 1 / 4c / 4d：S3c `mt7915e-s3c.ko`、S3d `mt76-s3d.ko` 与 S3e `mt7915e-s3e.ko`（各自独立运行时热替换）** | **纯内存 `/tmp`**，**0 字节闪存写入**，`/rom` 原模块完全不动（**均仅用于现网 stock 内核 `.vermagic f0a7348f...`，严禁 `insmod` 到 PMUv3 内核，且 B1/B2/B3 分开单独 ABBA 不混测**） | (a) 在线 `wifi down` → 卸载测试模块 → 回载 `/rom/lib/modules/6.12.112/{mt76,mt76-connac-lib,mt7915e}.ko` → `wifi up`；(b) 25 s 死手定时器自动回退 | 模块在 `insmod`/运行期触发内核 panic、硬锁死或 Wi-Fi 失联：**现网 `procd` 已激活硬件看门狗 `/dev/watchdog0`（30 s 超时，无 magicclose）自动硬重启**，或人工拔插电源，重启后 100% 回到未改动的 `/rom` 原厂模块（**不可能变砖、无需 TFTP**） |
| **产物 2：单变量 PMUv3 `native-eleven` 候选（`sysupgrade.bin`）** | **写入 `mtd8 (ubi_kernel)` + `mtd9 (ubi)` 根文件系统**；完整保留 v0.3.3 全部 11 个 Rust 组件、11+2 恢复副本、`owrt-recover-c` 与 AN8855 DTB，仅升级内核与 53 个镜像内 `kmod-*`（`.vermagic c0eaaea5...`）；**注意**：因 `CONFIG_PERF_EVENTS=y` 令 `struct task_struct` 膨胀 +320 B（`thread` 偏移 `2288→2352`），上游 25.12.6 feed 的 `kmod-*` 会被 APKv3 拒绝，`/overlay` 的 `wg0` 需通过配套离线仓库 `pmuv3-overlay-kmods/`（7 个 APK）重装 | 研究采集完成后，用离线核验过的生产 v0.3.3 `native-eleven` `sysupgrade.bin`（`5b4e7511...`）+ `sysupgrade -b` 配置备份刷回（`owrt-recover-c` 亦保持可用） | **【高门禁】小米原厂 U-Boot 无自动 A/B 双槽回退！**(1) 若新内核能引导至 `preinit` 但网络/Wi-Fi 异常 → **Level 2 `lan4` mesh 键 failsafe** 刷回生产镜像；(2) 若内核在早期引导即崩溃/挂起（进不去 failsafe）→ 必须走 **Level 4 小米 TFTP 原厂救援**（本机已核验离线备有 `private/images/stock-rd03/miwifi_rd03_firmware_ef0ee_1.0.47.bin`，SHA256 `77bf35b2...`，按住 reset 上电刷回小米 1.0.47 → XMiR-Patcher 重装 OpenWrt → 刷回生产固件与配置，耗时约 1–2 小时，无需拆机） |
| **产物 3：S4 `PPE→QDMA(SCH2)→WDMA0` 原型（未来合入研究内核时）** | 需编入内核（默认 `en=0` 旁路，仅手动写 debugfs 激活） | (a) 运行时 `echo 0 > /sys/kernel/debug/ppe0/wdma_hqos` + `uci set firewall.@defaults[0].flow_offloading_hw=0 && fw4 reload` 立即退出硬件卸载；(b) 若触发 FE/WDMA 挂起，`mtk_eth_soc` 自带 `mtk_hw_reset_monitor_work` 热复位 + 硬件看门狗兜底 | **启动前风险同产物 2**（刷写内核均无 U-Boot 自动双槽回退，须满足 Level 4 TFTP 恢复门禁）；运行时若发生不可恢复的 FE/WED 锁死，由 30 s 硬件看门狗/重启自动回到 `en=0` 旁路态（因 `wdma_hqos` 不持久化，重启默认关闭） |

---

## 3. 明确降级 / 否决清单（不值得投入） `[事实 + 判断]`

| 方向 | 类别 | 明确否决 / 降级理由（附实测与源码证据） |
|---|---|---|
| **`eth0 rps_cpus=0`（S2-M1 拆核方案）** | **实验批 1 证伪** | 实测破坏 `mac80211` 入队与 `mt76-tx` 出队的同核局部性，令 `mt76-tx` 暴涨 +53%、同速下载 `dp s/GiB` 反升 +10.9%、上传吞吐跌落 `[事实]`（跨核 `fq.lock` LL/SC 自旋锁争抢为 `[推断]`） |
| **`mt7915e` WFDMA `DLY_INT` 聚合（v1 原 O4）** | **v2 已降级** | 实载证伪：415 Mbps 下载时 `IRQ 84` 仅 2,033/s（**24.9 pkt/IRQ**，A-MPDU/WA 已自然聚合），CPU 占比 `<0.8%`；42 天 8.77 亿次中 95% 为空闲 2.4G OBSS。开启 `DLY_INT` 收益极微（<1–2% CPU）却引入空口延迟风险，远不如 **S2-irq1 + S3a + S3c** |
| **向 6.12 移植 `MTK_RSS`（v1 原 O7）** | **v2 已降级** | 源码核查证实 `linux/master` 与 `openwrt/main`（6.18）**均未合入**，且 AN8855 4 B DSA tag 兼容性未证；实载证明 1G WAN 下 `napi/mtk_eth-6` 在 CPU0 仅占 ~10–25%，真正瓶颈在 CPU1 上 Wi-Fi 路径而非 `eth0` 单核 RX |
| **继续微调 11 个 Rust 控制面守护进程稳态 CPU** | 否决 | 42 天合计仅占双核总容量的 **0.063%**；`dnsmasq-rs` 命中 73 µs 已平/胜 C |
| **用 EIP-97B 加速 WireGuard 或小包 TLS** | 否决 | 寄存器 `alg=0x7fcdfc00` 证实硬件**无 ChaCha20/Poly1305**；非一致性 DMA 在小包下劣于核内 ARMv8-CE |
| **在生产内核关闭 `CONFIG_ARM64_SW_TTBR0_PAN`** | 否决 | 破坏内核防用户指针误解引用安全边界，仅可作研究内核地板归因对照 |
| **调优 `eth0` `gro_flush_timeout` / `napi_defer_hard_irqs`** | 否决 | 补丁 `702` 把 NAPI 挂在不可见 `eth->dummy_dev`（`mt76` 同理），外层 netdev sysfs 为无效旋钮 |
| **为 Rust 二进制追加 `--fix-cortex-a53-843419`** | 否决 | `REVIDR_EL1=0x380`（`BIT 8=1`）+ `cpu_errata.c:362` 证实本片已硬件 ECO 修复 |
| **用 `oracle`（Neoverse-N1）热循环代替 A53 真机筛选** | 否决 | 4-wide 乱序大核与 2-wide 顺序小核缓存/停顿体制相反 |

---

## 4. 建议推进路线与待用户单独确认的路由器实验清单

```mermaid
flowchart LR
    P1["阶段 A (零改内核/免重启)<br/>S1 phy1 rx-gro-list=0 + S2 IRQ84->CPU1<br/>(S5a/S6 本阶段暂缓)"] --> P2["阶段 B (免刷机模块热替换)<br/>B1 S3c / B2 S3d / B3 S3e 独立 ABBA"]
    P2 --> P3["阶段 C (需恢复门禁与研究内核)<br/>S7 PMUv3 零复用计数研究内核"]
    P3 --> P4["阶段 D (高级硬件协同)<br/>S4 PPE -> QDMA(SCH2) -> WDMA0<br/>+ 动态空口调速 + WED 限深"]
```

### 待用户确认后方可执行的路由器侧实验（当前均未执行，路由器保持 100% 只读）

| 实验 / 部署项 | 改动范围与可逆性 | 预期收益 | 恢复门禁与前置条件 |
|---|---|---|---|
| **实验批 1 + 同吞吐组合复测（2026-12-04 已完成并全量恢复）** | 纯运行时 S1 / S2 及 `phy1 rx-gro-list=0 + IRQ 84→CPU1` 同吞吐组合 ABBA，测后删 `/tmp/ethfeat` | **实证收口**：组合在 251–262M 齐速上传稳降 **`−12.0% dp s/GiB`**、350–389M 下载中性 + `IPI1 −17.9%`；批 1 证伪 M1（`mt76-tx` +53%，跨核 `fq.lock` 争抢标 `[推断]`），证实 `IRQ 84→CPU1` 饱和态降 LAN p95 −29%～−44% | 已全量恢复基线、删除 `/tmp/ethfeat`、`dmesg +0` |
| **待确认 A：固化组合调优（`phy1 rx-gro-list=0` + `IRQ 84→CPU1`）** | `/overlay` 2 个脚本（+ 可选 `ethtool`），**免重启、不改闪存内核/UCI**；脚本见 [tools/mt7981b/](../../../tools/mt7981b/README.md)（未执行） | 持久获得 −12% 上传 CPU 与 −29%～−44% 饱和满载尾延迟，且已核实不被 30 s DHCP `packet-steering.uc` 覆盖 | 低风险；3 分钟维护窗口，内置 65 s DHCP 续租复核 + 失败自动回滚，随时 `rollback-datapath-combo.sh --yes` 在线回退 |
| **待确认 B1 / B2 / B3：S3c v2（`mt7915e-s3c.ko`）、S3d（`mt76-s3d.ko`）与 S3e（`mt7915e-s3e.ko`）独立免刷机运行时 ABBA** | **纯 `/tmp` 内存热替换**（各自搭配 `/rom` 原厂其余模块单独测试，**0 闪存写入**；S3d/S3e 加载后均支持免断网原地 `0/1` ABBA） | **B1 (S3c)**：上传 `TASKLET/s` 降 ≥50%、净省 1%–5% `[待验证]`；**B2 (S3d)**：低幅 `~0.1–0.3 s/GiB` `[待验证]`；**B3 (S3e)**：上传 `mt76-tx` `vc/s` 降 21%–34%（`ACK/vc 2.75→~3.5–4.1`）、省 `~0.1–0.3 s/GiB` 且 AQL 零停滞 `[待验证]` | 中低风险；25 s 死手自动回退 + 30 s 硬件看门狗硬重启直回 `/rom` 原厂模块 |
| **待确认 C：单变量 PMUv3 `native-eleven` 候选镜像刷机采集** | **刷写 `ubi_kernel` + `ubi`**（`9cf2835e...`，完整保留 v0.3.3 11 Rust 组件 + AN8855 DTB，配方见本地分支 `research/pmuv3-kernel-candidate`）+ 离线侧车 `pmuv3-overlay-kmods/`（`wg0`） | 解锁 6 个 Cortex-A53 硬件计数器（0% 复用 `a53-pmu-stat`），在**与现网完全同构的 11 Rust 控制面环境下**直接实测 L1I/L1D/L2/uTLB/Branch 与 S2-M1/S3c/S4 微架构真相 | **高门禁**：小米原厂 U-Boot **无自动双槽回退**；刷机前必须先确认最新 `sysupgrade -b` 配置备份、生产 v0.3.3 回滚固件（`5b4e7511...`）、`pmuv3-overlay-kmods/` 侧车包及离线 Level 4 TFTP 原厂镜像均就绪 |
| **待确认 D（后续）：S4 `PPE→QDMA(SCH2)→WDMA0` 实机验证** | 在研究内核合入已编译原型 `s4-wdma-hqos-prototype.patch`（默认 `en=0` 旁路） | 验证硬件卸载同时把下载 CPU 降 ≥40% 且将满载 LAN p95 压回 `<33 ms` | **高门禁**（同 C）；运行时异常看门狗重启自动回到 `en=0` 旁路态 |

*(注：S5a 与 S6 按用户指令本阶段暂缓，未列入上述实验序列。)*

---

## 5. 开放问题追踪表（v2 更新）

| ID | 待证问题 | v2 当前状态与影响 |
|---|---|---|
| **Q1** | MT7981B Cortex-A53 PMUv3 的 GIC 中断号（`SPI 8/9` 还是 `PPI 7`）？ | **已实机验通计数模式并完成全量硅片审计 `[事实-已实测]`**：2026-12-05 刷入单变量 PMUv3 镜像（`9cf2835e...`）成功启用 7 计数器 0% 复用（`a53-pmu-stat-v2` 250 ms 轮询防 32 位回绕），实测完成 IDLE/DL/UL/逐线程/`S2-M1`/`rx-gro-list` 审计（见 [cpu-microarchitecture-isa.md §4.5](cpu-microarchitecture-isa.md)）；仅 `perf record` 采样仍需查明中断号 |
| **Q2** | S1（GRO/`rx-gro-list`）与 S2（`IRQ 84` / RPS）在 400–700 Mbps 下载与上传下的实测 CPU/GiB 与 LAN/WAN p95？ | **已实测收口 `[事实]`**（2026-12-04 实验批 1 + 同吞吐组合 ABBA，见 §2） |
| **Q3** | `hostapd` 97.7 Hz 唤醒中 2.4G 邻区 Beacon vs Probe Request 的精确比例？ | **已定位硬件源头（`MT_WF_RFCR`）与 `minflt` 源码根因（`libnl-tiny calloc(16K)` + `musl munmap`）**；精确帧类型比例 `[待验证]` |
| **Q4** | MT7981B NETSYS v2 PSE 是否硬件支持 `PPE → QDMA(HQoS) → WDMA0`？以及 `HFO+WED` 尾延迟退化真因是什么？ | **已真机实测 100% 闭合 `[事实-已实测]`**：① 无 `mtk_hnat` 下硅片原生支持 `PPE→QDMA(SCH2, qid=12)→WDMA0` 透传与整形（C13）；② 证伪下行队列/RED/token 池/`WO ba_timeout_monitor` 假说，彻底解决双分量尾延迟（分量 1 = 空口 EDCA，分量 2 = 上游 `mt76/mac80211.c` `WED+PPE` A-MSDU 孤儿滞留缺陷，12 行修复使 `HFO+WED` 以 **−76%～−87% CPU** 达成 **`7.3–10.9 ms` `TCP_BE p95`**，见 C14/C15） |
| **Q5** | AN8855 4 B MTK Special Tag 是否兼容 NETSYS v2 PDMA 硬件 RSS？ | **已降级**：1G WAN 下 `napi/mtk_eth-6` 仅占 ~10–25% 非瓶颈，不再作为优先阻塞项 |
| **Q6** | 42 天中触发 `swiotlb` `hiwater=1`（仅 1 个 2 KiB 槽）的具体调用点？ | 低优，随内核研究顺带排查 |
| **Q7** | AX3000T 原厂 BL2 实际配置的 DDR3 频率是 2133 MT/s 还是 1866 MT/s？ | 低优；已知 OpenWrt ATF 两档配置，待在有串口/读 DRAMC 寄存器条件时确认 |
