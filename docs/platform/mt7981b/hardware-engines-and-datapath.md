# MT7981B 专用硬件引擎、双向数据链路剖析与软硬件协同机制

返回总览：[MT7981B 知识库索引](README.md) · 微架构与指令集：[cpu-microarchitecture-isa.md](cpu-microarchitecture-isa.md) · 协同方案与实验：[optimization-opportunities.md](optimization-opportunities.md)

本文自底向上拆解 MediaTek MT7981B 上除 CPU 核之外的全部关键硬件子系统，并在第二阶段中补齐**沿整机真实双向数据处理链路（有线网口 ↔ AN8855 ↔ NETSYS v2 ↔ 内核网络栈 ↔ Connsys Wi-Fi 6 ↔ 空口，以及控制面用户态）的实载逐跳剖析**，定位出比“纯底层猜测”更具真实代价的软硬件错配。

---

## 1. 非一致性总线、16-bit DDR3 与 256 MiB 内存架构 `[事实]`

### 1.1 非一致性 DMA 税

核查 OpenWrt 25.12.6 的 `117-complete-mt7981b-dtsi.patch`、`401-crypto-fix-eip97-cache-incoherent.patch` 及本机 Device Tree：
- `ethernet@15100000`、`wifi@18000000`、`crypto@10320000`、`spi@1100a000` **均无 `dma-coherent` 属性**（MT7981B 不像 MT7988 具备硬件 CCI 缓存一致性互连）。
- **硬件后果**：所有经过 CPU 处理的数据包（软转发 SFO、Wi-Fi 收发、EIP-97B 加密）在每次 RX/TX 时都必须由 Cortex-A53 执行显式缓存维护指令（RX 前 `dc ivac`/`civac` 失效，TX 前 `dc cvac` 刷回 + `dsb sy`），并在 256 KiB 共享 L2 与 **16-bit DDR3**（理论峰值 3.73–4.27 GB/s，CPU + FE + WMAC + DMA 共享）之间搬运整包负载。
- **叠加放大器**：一旦软件路径在非一致性平台上发生多余的整包 `memcpy` + 软件校验和（如 §3.2 发现的 `skb_copy_and_csum_bits()`），不仅消耗顺序核执行周期，还把整包载荷在 16-bit DDR3 上多来回读写一遍并驱逐 256 KiB L2。

### 1.2 256 MiB 物理内存账本（实机 `memblock` + `/proc/meminfo` + 补丁复核）

| 区域 / 账目 | 容量 | 状态与归属 | 备注 / 勘误与潜在可回收性 |
|---|---:|---|---|
| 物理 DDR3 总容量 | **256.00 MiB** | `0x40000000–0x4fffffff` | 65,536 个 4 KiB 页 |
| 内核静态映像（code/ro/rw/bss） | ~12.38 MiB | `vmlinux`（`-O2` 构建） | code 9,536 KiB + rodata 1,836 KiB + rw 992 KiB + bss 313 KiB |
| `struct page` 数组 | 4.00 MiB | 内核页帧管理 | 65,536 × 64 B |
| `wo-emi` + `wo-data` (`no-map`) | **2.56 MiB** | `0x47d80000–0x47ffffff` | **DTS 硬保留，即使 `wed_enable=N` 也永久不可用** |
| `wmcpu-reserved` (`no-map`) | 1.00 MiB | `0x47c80000–0x47d7ffff` | Wi-Fi WM MCU 必需 |
| `swiotlb=512` | **1.00 MiB** | `0x4f900000–0x4fa00000` | 全部 RAM < 1.25 GiB（32-bit DMA 范围内）；**42 天 `hiwater=1`（仅借用过 1 个 2 KiB 槽）** |
| DMA 原子池 (`dma/dma32/kernel`) | 0.38 MiB | 3 × 128 KiB | 启动预分配 |
| `secmon` (TF-A BL31) + `ramoops` | 0.25 MiB | 192 KiB + 64 KiB | 安全固件 + 崩溃日志保留 |
| 内核可见 `MemTotal` | **233.42 MiB** | `239,024 KiB` | 扣除上述 `~23.08 MiB` 启动保留后 |
| 内核不可回收 Slab (`SUnreclaim`) | **23.95 MiB** | `24,520 KiB` | 含双 PPE 分配（~4.16 MiB）、`mt76` 5,120 RX 缓冲、**`eth0` 512 页 `page_pool`（~2 MiB，v2 勘误 C1：原误作 2,048 页 / ~8 MiB）**、EIP-97B 4 环、conntrack 等 |
| 页缓存 + 匿名页 + 可回收 Slab | ~48 MiB | `Cached 30.4M` + `Anon 7.7M` + `SReclaim 10.8M` | 全部 11 个 Rust 常驻进程总 `RssAnon` 仅约 **4.1 MiB** |
| 当前空闲可用 `MemAvailable` | **~108–116 MiB** | MGLRU (`lru_gen=0x0001`) 已开启 | 开启 WED 会额外吃掉 ~30 MiB（仍余 ~85–90 MiB） |

### 1.3 真实生产告警：`nf_conntrack` 表满丢包 `[事实]`

本机 `dmesg`（uptime `603,286 s` 起连续记录十余条）：
```text
nf_conntrack: nf_conntrack: table full, dropping packet
```
当前 `/proc/sys/net/netfilter/nf_conntrack_max = 15360`。在当前拥有 >108 MiB `MemAvailable` 的设备上，将其提升至 `32768`（空闲增量 0，满载上限增量 ~5 MiB）可直接消除此类真实丢包。

---

## 2. NETSYS v2 帧引擎、片上 SRAM、PPE 与 QDMA HQoS `[事实]`

精确源码依据：Linux 6.12.112 `drivers/net/ethernet/mediatek/mtk_eth_soc.{c,h}`、`mtk_ppe.{c,h}`、`mtk_ppe_offload.c` + OpenWrt 25.12.6 `pending-6.12/{690,702,732-*,733-01,736-03..05,738-01,738-02}` + MediaTek `mtk_hnat`（`hnat.c`/`hnat_nf_hook.c`）。

### 2.1 已启用的硬件特性（含 v2 勘误 C1 修正）
- **800 MHz NETSYS v2 Frame Engine** + **片上 FE SRAM（`0x15140000`）**：
  - 驱动启用 `MTK_SRAM`，将 QDMA `scratch_ring`（2,048 × 32 B = 64 KiB）、`tx_ring`（2,048 × 32 B = 64 KiB）和 PDMA `rx_ring[0]` 放入片上 SRAM。
  - **【v2 勘误 C1】**：OpenWrt 25.12.6 补丁 `pending-6.12/738-01-net-ethernet-mtk_eth_soc-reduce-rx-ring-size-for-older.patch` 将 `mt7981_data.rx.dma_size` 从原生 Linux 的 `2K` 下调为 **`MTK_DMA_SIZE(512)`**！因此 `rx_ring[0]` 实际为 **512 个描述符（占 8 KiB FE SRAM，总计 136 KiB 而非 v1 估算的 160 KiB）**，`page_pool` 对应 512 页（~2 MiB）。
- **硬件卸载基础集（`MTK_HW_FEATURES` + OpenWrt 补丁 `732-05`）**：
  - `eth0` 启用 IPv4/IPv6 TX/RX 校验和卸载、SG、TSO/TSO6、VLAN CTAG TX、`page_pool`、`napi_build_skb`。
  - **实机 `SIOCETHTOOL` 核验（2026-12-04 实验批 1）**：OpenWrt 25.12.6 不仅打入补丁 `732-05`（`NETIF_F_FRAGLIST | NETIF_F_GSO_FRAGLIST`），而且**已默认将 `eth0`、`wan`、`phy1-ap0`、`phy0-ap0`、`br-lan` 的 `rx-gro-list`（`NETIF_F_GRO_FRAGLIST`）全部置为 `active=1`**（v2.1 勘误 C7）。
- **`net_dim` 动态中断调节验证**：
  - `mtk_eth_soc.c:4829` 使用 `DIM_CQ_PERIOD_MODE_START_FROM_EQE`；`lib/dim/net_dim.c:15-21` 最高档 `NET_DIM_RX_EQE_PROFILES[4]` 为 `usec=256, pkts=256`（`mtk_dim_rx` 按 20 µs 粒度向上取整为 **260 µs / 127 包**）。
  - 415 Mbps 下载实测 `IRQ 77 = 4,423.4/s`（周期 **226 µs**，平均 8.5 包/IRQ），证明 `eth0` `net_dim` **已处于最高聚合档位，工作完全正常**。
- **QDMA DSA 端口速率整形实证**：
  - 实机 `/sys/class/net/eth0/queues/tx-3/byte_queue_limits/limit = 66,952`（上传满载时升至 `150,194`）、`tx-4/limit = 56,517`，证实 `mtk_select_queue()`（`dp->index + 3`）与 `mtk_set_queue_speed()` 对 AN8855 端口已生效。

### 2.2 硬件能力与主线软件现状核查（v2 修正版）

| 硬件能力 | MT7981B 硅片 / 源码核验规格 | OpenWrt 25.12.6 现状 | v2 工程意义再评估 |
|---|---|---|---|
| **QDMA HQoS → WDMA0 硬件通路** | **【源码实证】** `mtk_ppe.h:67,73-79` 证实 NETSYS v2 `ib2` 位域**完全不重叠**：`QID_V2` (`6:0`) + `PSE_QOS_V2` (`BIT 8`) + `DEST_PORT_V2=PSE_WDMA0_PORT` (`12:9`) + `RX_IDX` (`18:17`) + `WDMA_WINFO_V2` (`BIT 19`)；MediaTek 厂商 `mtk_hnat`（`hnat_nf_hook.c:1890-1907` 显式对比 MT7622 不支持而 `MTK_HNAT_V4` NETSYS v2 同时置位 `fqos=1 + qid + dp=NR_WDMA0_PORT + winfoi=1 + rxid`；`hnat_debugfs.c:1924-1939` 暴露 `QTX_MIB_IF (0x46bc)` `MIB_ON_QTX_CFG\|VQTX_MIB_EN` 逐队列硬件发包/丢包计数器，`1843-1860` 证实 `QDMA_TX_4SCH_BASE (0x4798/0x479c)` 编码 `BIT(15)=WRR/SP, BIT(11)=MAX_RATE_EN, MAN[10:4], EXP[3:0]`）；主线 Linux 6.12 `mtk_eth_soc.c` + `mtk_ppe.c` 已初始化 `MTK_PPE_DEFAULT_CPU_PORT1=0xcb777`、`MTK_PPE_SBW_CTRL=0x7f`、4 组 QDMA 调度器、2,048 槽 FE SRAM `scratch_ring` FQ（`0x4728`）、`QDMA_FC_THRES (0x4610)` 与 `PSE_DROP_CFG/PSE_PPE_DROP(0)=0x300` | 主线 `mtk_ppe_offload.c:215` 在设置 `PSE_WDMA0_PORT` 后直接 `goto out;` 跳过 `mtk_foe_entry_set_queue()`；`nf_flow_table_offload.c:99-105` 不向驱动传递 `skb->mark`/`DSCP`/`priority`；**且需警惕 `PSE_PPE_DROP(0)=0x300` 仅保护直连 `PPE→WDMA0`，不保护 `QDMA→WDMA0` 反压导致的 2,048 槽共享 `QDMA_FQ` 耗尽（`MTK_FE_INT_FQ_EMPTY` `BIT(8)`）与有线 `SCH0` 队头阻塞风险** | **核心突破口**：MT7981B 硅片支持将 Wi-Fi 卸载流导向独立 QDMA 调度器 `SCH2`（如 `qid 12`）限速与早丢，交互/小流经 `nft` `ct bytes` 阈值留在软件 AQL 路径；**全部 5 项硬件未知前提均已转为单次可证伪真机实验（S4-E1～E5，见 [optimization-opportunities.md §2 S4](optimization-opportunities.md)）** |
| **PDMA 4 环硬件 RSS** | `mt7981b.dtsi` 声明 4 路 GIC SPI（196–199），仅用 1 RX 环（SPI 198）与 1 TX 环（SPI 197） | **【v2 勘误 C5】** `torvalds/linux/master` 与 `openwrt/openwrt/main`（6.18）**均未合入 `MTK_RSS`**；AN8855 4 B DSA tag 兼容性未证实 | **已降级**：实载证明双核 1G WAN 下 `napi/mtk_eth-6` 仅占 10.4%（1G 约 25%，并非瓶颈），主瓶颈在 CPU1 上 Wi-Fi 路径，移植高风险 RSS 性价比极低 |
| **双 PPE（`ppe0` / `ppe1`）** | `mt7981_data.ppe_num = 2`；本机 debugfs 同时存在 `ppe0`（23 条未绑定项）与 `ppe1`（**0 条目**）；MediaTek `mtk_hnat`（`hnat.c:737`）在单 GMAC 模式下强制 `ppe_num=1` | `ppe1` 分配约 **2.08 MiB** 不可回收表项却永久 0 使用（注：无 GMAC1 时 MT7981B 硅片第二 PPE 是否物理可路由未独立验证 `[推断]`） | 属低优内存回收项（当前 `MemAvailable > 108 MiB`） |
| **隐藏 `dummy_dev` 陷阱** | 补丁 `702` 将 `mtk_eth_soc` 线程化 NAPI 挂在 `eth->dummy_dev`（`/sys/class/net/eth0/threaded` 显示 `0`，但 `napi/mtk_eth-5/6` 活跃） | 修改 `/sys/class/net/eth0/gro_flush_timeout` 或 `napi_defer_hard_irqs` **完全无效** | 避免调参踩空 |

---

## 3. 整机双向端到端数据链路逐跳实载剖析（Phase 2 核心发现） `[事实]`

本节首次将 AX3000T 在 **415.0 Mbps 下载**与 **252.1 Mbps 上传** 下的每一个网卡包数、平均包长、软硬中断、IPI、Tasklet 与逐线程 CPU 全部钉死在真实数据上，暴露出此前静态计数器完全掩盖的**五大软硬件错配**。

### 3.1 双向逐跳包数、包长与 CPU 归因对照表

| 链路跳点（双向实测，6 流 TCP，SFO=1 命中率 >99.9%） | 415.0 Mbps 下载（WAN → 5G Wi-Fi） | 252.1 Mbps 上传（5G Wi-Fi → WAN） | 硬件/软件机制验证 |
|---|---|---|---|
| **1. `eth0`（GMAC0, 2.5G HSGMII, 4B DSA tag）** | RX `37,641 p/s` (`1,383 B/p`), `IRQ 77 = 4,423/s` (CPU0), `napi/mtk_eth-6 = 10.4%` CPU0 | TX `28,118 p/s` (`1,175 B/p`), `IRQ 76 = 2,273/s` (CPU0), `napi/mtk_eth-5 = 3.5%` CPU0 | 上传 `eth0` 硬件 `gdm1_cnt` 计数 `28,118` 证实 **GMAC0 硬件 TSO 在 4B MTK DSA tag 下正常工作！** |
| **2. `wan@eth0`（DSA 用户口, `gro_cells`）** | RX `37,632 p/s` (`1,379 B/p`), 恒定 `drop = 6.2/s`；**`eth0 rps_cpus=2` 触发 `3,808/s` `IPI1` 弹向 CPU1！** | TX **`13,094 p/s` (`2,407 B/p`)** — 整块 GSO 超包直接进 `mtk_tag_xmit` → `eth0` 硬件 TSO！ | `wan@eth0` 经 `vlan_features` 继承 `TSO/SG/CSUM/GSO_FRAGLIST`（`user.c:2648`） |
| **3. SFO (`nf_flow_table_ip.c`) + `br-lan`** | `br-lan` TX **`19,371 p/s` (`2,597 B/p`)** — `wan` `gro_cells` 在 CPU1 将包聚合 **1.94×**，SFO 仅查表 `19.4k/s`（`Ip ForwDatagrams` 仅 `1.1/s`！） | `br-lan` RX **`13,092 p/s` (`2,393 B/p`)** — `phy1` GRO 聚合 **2.15×**，在 CPU0 经 SFO 转发（`ForwDatagrams = 0.2/s`） | SFO 旁路 >99.9% 常规 IP 转发路径 |
| **4. `phy1-ap0`（`mt7915e` / `mac80211`, 5G HE80）** | TX **`37,623 p/s` (`1,380 B/p`)** — **刚聚合的 `19,371` 超包在 CPU1 被 `skb_segment` 全部软切回 + 整包软件拷贝与校验和！** 导致 **`CPU1 sirq = 23.6%`**！ | RX **`28,118 p/s` (`1,167 B/p`)** → `napi/phy0-10 = 14.1%` CPU1 → **`phy1-ap0 rps_cpus=1` 触发 `2,378/s` `IPI1` 弹回 CPU0！** | **核心不对称错配**：下载软切+拷贝+软校验；上传硬件 TSO 但双跳跨核乒乓 |
| **5. `mt76-tx` / WFDMA / TX-Free（全绑 CPU1）** | `mt76-tx phy0 = 9.9%` (`3,743 vc/s`) + `napi/phy0-12 = 9.2%` (`1,432 vc/s`) + `napi/phy0-10` (ACKs) `= 8.2%` | `mt76-tx` (ACKs) `= 3.7%` + `napi/phy0-12 = 3.2%` + **`TASKLET CPU1 = 5,950/s`** | `IRQ 84` 仍孤立在 CPU0（`2,033/s` DL, `3,113/s` UL），与 CPU1 的 `mt7915_irq_enable()` 互相竞争 `irq_tasklet` |
| **双核总账（实测总 / 扣背景纯数据面）** | **CPU0 `32.4%` vs CPU1 `65.1%`**（纯数据面 **`23% vs 63%`**，**2.7 : 1 严重失衡**；`19.36` / `~17.3 s/GiB`） | **CPU0 `29.4%` vs CPU1 `41.4%`**（纯数据面 **`24% vs 34%`**；**`23.71` / `~19.5 s/GiB`，比下载更贵！**） | 下载受限于 CPU1 过载（理论单核上限 ~640 Mbps）；上传成因详见下方 §3.1.1 同吞吐逐跳实测拆解 |

#### 3.1.1 同吞吐对齐（~240 Mbps）上传 vs 下载逐跳单包归因（2026-12-05 纯只读实测） `[事实]`

为回答“同吞吐下上传每 GiB 究竟贵在哪一跳”，在**路由器零改动（`rps=2/1`, `IRQ 84=3`, `dmesg +0`）**前提下，以客户端 2 ms 平滑令牌桶控速 + 无节流对照采集了多组 **~220–253 Mbps 对齐窗口**及一组 **348.3 Mbps 高速上传窗口**，按**每千数据包（`µs / data-pkt`）**彻底剥离包长与速率混杂因素：

| 链路跳点（以 `DL 236.1 Mbps` vs `UL 242.2 Mbps` 对齐为主，附 `UL 348.3 Mbps` 交叉核验） | **下载 DL (`236.1M`)**<br/>`19,570 p/s` (`1,508 B/p`)<br/>反向 ACK `684 p/s` | **上传 UL (`242.2M`)**<br/>`23,603 p/s` (`1,346 B/p`)<br/>反向 ACK `6,518 p/s` | **单包差值（UL vs DL）与源码根因** |
|---|---:|---:|---|
| **总纯数据面代价（`dp s/GiB` / `ms/1kpkt`）** | **`17.84 s/GiB`**<br/>`25.05 ms/1kpkt` | **`19.85 s/GiB`（+11.3%）**<br/>`23.72 ms/1kpkt` *(UL 348M 少 ACK 时降为 **`14.48 s/GiB` / `17.95 ms/1kpkt`**)* | **【关键纠正】** 按每 GiB 看上传更贵，源于 **外部协议因子（+17.6% 包数/GiB + 9.5× 反向 ACK）** 与 **硬件/驱动逐跳不对称** 的叠加，而非 `eth0` TX 本身慢！ |
| **跳 1：入向 RX NAPI**（`napi/mtk_eth-6` vs `napi/phy0-10`） | `5.6%` = **`2.86 µs/pkt`**<br/>(`2.04 s/GiB`) | **`13.0%` = `5.51 µs/pkt`**<br/>(`4.61 s/GiB`) *(348M: `5.35 µs/pkt`)* | **【UL 头号贵跳：1.93×，`+2.65 µs/pkt`】** ① 新发现 `mt76/dma.c:558` 对每包无条件 `dma_sync_single_for_cpu(1,728 B)`（27 缓存行，而 `mtk_eth_soc.c:2477` 仅同步 `pktlen`）+ `mt76_create_page_pool` `max_len=4096 B`（`mac80211.c:648`）；② `mt7915_mac_fill_rx` + `mt76_rx_aggr_reorder`（A-MPDU 重排）+ `ieee80211_rx_napi` + `napi_gro_receive` 全在单核 CPU1 |
| **跳 2：转发 + 出向发送 SoftIRQ**（DL `C1 sirq` vs UL `C0 sirq`） | `11.1%` = **`5.67 µs/pkt`**<br/>(`4.04 s/GiB`) | `8.1%` = **`3.43 µs/pkt`**<br/>(`2.87 s/GiB`) *(348M: `3.12 µs/pkt`)* | **DL 贵 1.65×**：`phy1-ap0` 缺 GSO/TSO 走软件切包与校验；UL 端 `eth0` 走 `732-05` fraglist GSO（关 `phy1 rx-gro-list` 改走硬件 TSO 后还可再降 −12%！） |
| **跳 3：出向驱动发包 + 回收线程**（DL `mt76-tx + phy0-12` vs UL `mtk_eth-5`） | `5.3%+5.0%` = **`5.26 µs/pkt`**<br/>(`3.75 s/GiB`) | `3.0%` = **`1.27 µs/pkt`**<br/>(`1.06 s/GiB`) *(348M: `1.71 µs/pkt`)* | **DL 贵 4.14×**：`eth0 TX`（跳 2+3 合计 **`4.70 µs/pkt`**）实为 Wi-Fi TX（`10.93 µs/pkt`）的 **1/2.3**！上传绝非贵在 `eth0 TX` 慢 |
| **跳 4：硬中断 + 双向 `IPI1` + 冗余 `TASKLET`** | `irq 2.3%` + `C0 sirq 2.0%`<br/>`IRQ 84=1,473/s`, `IPI1=3,603/s`<br/>`TASKLET=3,192/s` | **`irq 4.1%` + `C1 sirq 8.2%`**<br/>`IRQ 84=3,759/s` (**2.55×**), `IPI1=8,999/s` (**2.50×**)<br/>**`TASKLET=10,929/s`（3.42×）** | **【UL 第二贵跳：`+3.01 µs/pkt` / `+2.38 s/GiB`】** `phy0-10` 与 `phy0-12` 双向高频调 `mt7915_irq_enable()` 放大 `TASKLET` 3.4×，叠加 `phy1 rps=1` + `eth0 rps=2` + `IRQ 84(CPU0→CPU1)` 双向跨核 `IPI1` 乒乓（直指 **S3c + S2-irq1**） |
| **跳 5：反向 ACK 占用对向线程**（UL `mtk_eth-6+mt76-tx+phy0-12` vs DL `mtk_eth-5+phy0-10`） | `1.8%` (`0.66 s/GiB`) | **`8.7%` (`3.09 s/GiB`)**<br/>*(348M 仅 3.5k ACK 时回落至 `1.43 s/GiB`)* | **外部放大因子**：服务器每 3.6 包发 1 次 ACK（客户端仅每 28.6 包 1 次），且 UL 反向 ACK 穿行昂贵的 Wi-Fi TX 路径（每 1k ACK/s 吃 ~1.3% CPU） |

> **逐跳结论**：上传“比下载贵”的真实账单不是 `eth0 TX` 慢，而是 **(1) `mt76` 5G RX（`napi/phy0-10` = `5.51 µs/pkt`，含 `mt76/dma.c:558` 无条件 1,728 B 非一致性缓存失效，见 S3d）比 `eth0` RX 贵 1.93×；(2) `IRQ 84` + `TASKLET`（3.4×）+ 双向 `IPI1`（2.5×）多吃 `+2.38 s/GiB`（由 S3c + S2-irq1 + S1 组合精准收敛）；(3) 真实公网上传包长更短、服务器反向 ACK 更密时进一步放大每 GiB 账单**。

#### 3.1.2 上传反向 ACK / Wi-Fi TX（~10.9–11.5 µs/pkt）源码与实测深度拆解 `[事实 + 推断]`

§3.1.1 揭示了一项直觉之外的事实：**Wi-Fi TX 路径对 66 B 上传反向 TCP ACK 的单包 CPU 代价（~11.0–11.5 µs/ACK）竟与 1,508 B 下载数据帧（`10.93 µs/pkt`）相当，且驱动侧（`mt76-tx + napi/phy0-12`）反比 1,508 B 数据帧贵 1.72×！** 我们在现网只读基线下对稳态上传（`244.5 Mbps`、`phy1 RX = 23,858 p/s`、`phy1 TX 反向 ACK = 7,474 p/s`、`IRQ 84 = 3,663/s`）精确采集了每个线程的 CPU 与自愿上下文切换速率（`voluntary_ctxt_switches/s`）：

| 反向 ACK 穿行线程（`UL 244.5 Mbps`，`7,474 ACK/s`） | 实测单核 CPU | 折算单 ACK 耗时 | `vc/s`（`nvc/s`） | 每次唤醒平均批处理量 | 对比 DL `1,508 B` 数据帧（`19,570 p/s`） |
|---|---:|---:|---:|---:|---|
| **`mt76-tx phy0`**（CPU1，软件发包） | **3.00%** | **`4.02 µs/ACK`** | **`2,715.6/s`** (`0.0`) | **仅 `2.75 ACK/vc`！** | DL 仅 `2.71 µs/pkt`（37.6k p/s 时 `10.05 pkt/vc`） |
| **`napi/phy0-12`**（CPU1，WA TX-Free 回收） | **3.75%** | **`5.02 µs/ACK`** | **`967.1/s`** (`1.8`) | `7.73 ACK/vc` | DL 仅 `2.55 µs/pkt`（**回收竟比发包本身还贵！**） |
| *驱动发包+回收小计（`mt76-tx + phy0-12`）* | *6.75%* | ***`9.04 µs/ACK`*** | *`3,682.7/s`* | — | **DL 仅 `5.26 µs/pkt`（66 B ACK 反贵 1.72×！）** |
| **`CPU1 NET_RX` 入队软中断**（SFO + `mac80211` `fq_codel`） | *~1.5–1.9%* | *`~2.0–2.5 µs/ACK` `[推断]`* | — | — | DL 因 `fraglist` 切分占 `5.67 µs/pkt`（含 GSO 切分） |
| *Wi-Fi TX 全链路小计（`mac80211` 入队 → WFDMA → WA 回收）* | *~8.3–8.7%* | ***`~11.0–11.5 µs/ACK`*** | — | — | 与 DL `10.93 µs/pkt` 持平，但构成彻底反转 |
| *（附）上游收 ACK：`napi/mtk_eth-6`*（CPU0） | 2.70% | `3.62 µs/ACK` | `2,149.4/s` (`1.4`) | `3.48 ACK/vc` | 含入向以太网 RX，整条反向 ACK 端到端约 `~14.7–15.2 µs/ACK` |

逐项核对 `mt76-2026.03.19~39c960c3`、`backports-6.18.55/net/mac80211/tx.c` 与 Linux 6.12.112 `arch/arm64/mm/dma-mapping.c`，上述 **`9.04 µs/ACK` 驱动成本 + `~2.0–2.5 µs/ACK` 入队成本** 精确来自以下四项**与载荷字节数几乎无关**的固定每包机制 `[事实]`：

1. **`mt76-tx` kthread 双重唤醒与极差批处理（`mt76/tx.c:768-773`、`mt76/util.c:116`、`mt7915/mac.c:858`）**：
   - `eth0` 收到的 7,474 ACK/s 以 `2,149.4/s` 批次经 `eth0 rps_cpus=2` 落到 CPU1 软中断，`mt76_wake_tx_queue()`（`tx.c:773`）将每批（仅 ~3.5 个 ACK）无条件跨上下文弹给 `mt76-tx phy0` 内核线程；
   - **关键新发现（`mt7915/mac.c:848-858`）**：`mt7915_mac_tx_free_done()` 在**每一次** WA TX-Free 回执结束时，即使 `wake == false`（队列未阻塞）且无新帧入队，仍**无条件调用 `mt76_worker_schedule(&dev->mt76.tx_worker)`**（`967.1/s`）！两条路径叠加（`2,149 + 967 = 3,116/s`，扣除极少量已在运行态的合并）恰好吻合实测 **`2,715.6 vc/s`（每 `2.75` 个 66 B ACK 就付出 1 次完整内核线程调度与 `SW_TTBR0_PAN` 上下文切换）**。
2. **`txwi` 池 + `idr_alloc`/`idr_remove` Token 表 + 4 环清理锁级联（`mt76/dma.c:83,423-450,692-745`、`mt76/tx.c:818-828,857-915`、`mt7915/mac.c:710,833-864`）**：
   - **提交路径（`mt76-tx`）**：每个 66 B ACK 均完整执行 `mt76_get_txwi()`（`dev->lock`，`dma.c:692`）→ `mt76_token_consume()`（`token_lock` + **`idr_alloc()`** XArray/基数树插入，`tx.c:857-863`）→ `mt7915_mac_write_txwi()`（填充 `txwi_size = MT_TXD_SIZE(32) + sizeof(struct mt76_connac_fw_txp)(44) = 76 B`，`mmio.c:922`、`mt76_connac.h:34,138-148`）→ `mt76_dma_add_buf()`（`q->lock` + 写内存屏障 + MMIO 写 `cpu_idx`）；
   - **回收路径（`napi/phy0-12` = `5.02 µs/ACK`，全链最贵单线程）**：每个 WA TX-Free 包先调 `mt7915_mac_tx_free_prepare()`（`mac.c:833-845`）**轮询清扫双频共 4 条 TX 环（Band0/1 `PSD`+`BE`）**——每环拿 `q->cleanup_lock` + MMIO 读 `dma_idx`，且 `mt76_queue_tx_complete()`（`tx.c:818-828`）**对每单个已发描述符都再拿放一次 `spin_lock_bh(&q->lock)`**；随后逐个 token 执行 `mt76_token_release()`（`token_lock` + **`idr_remove()`**，`tx.c:909-915`）→ `mt76_put_txwi()`（`dev->lock`）→ `mt7915_mac_sta_poll()` → `napi_consume_skb(skb, 1)`（将来自 CPU0 `eth0` `page_pool` 的页跨核归还）。
3. **非一致性 ARM64 `dma_map`/`dma_sync` 缓存维护（`arch/arm64/mm/dma-mapping.c:15-30`、`mt76/dma.c:558,705,733,736`）**：
   - **发包侧**：`dma_map_single(skb->data, ~66 B, DMA_TO_DEVICE)`（`dcache_clean_poc` 2 缓存行）+ `dma_sync_single_for_device(txwi, 76 B, DMA_TO_DEVICE)`（`dcache_clean_poc` 2 缓存行）；注：`dma.c:733` 的 `dma_sync_single_for_cpu(..., DMA_TO_DEVICE)` 与 `dma_unmap_single(..., DMA_TO_DEVICE)` 在 ARM64 上均为零指令空操作（`arch/arm64/mm/dma-mapping.c:28-29` `if (dir == DMA_TO_DEVICE) return;`）；
   - **WA TX-Free 回收侧（`napi/phy0-12`, `q_rx[5]`）**：每个 ~40–64 B（仅 1 缓存行！）的 WA TX-Free 回执包均命中 `mt76/dma.c:558` 的无条件 `dma_sync_single_for_cpu(1,728 B, DMA_FROM_DEVICE)`，执行 **27 次 `dc ivac`（27× 过度失效！）**——该项恰好由 **S3d（`mt76-s3d.ko`）** 直接消除。
4. **AQL 与 `mac80211 fq_codel` 固定每包记账（`backports-6.18.55/net/mac80211/tx.c:1461,1553,3872-4046`）**：
   - 每个 66 B ACK 须完整走过 `fq_tin_enqueue()`（`fq->lock`）+ `active_txq_lock` + `ieee80211_txq_airtime_check()`（`tx.c:3872`）+ `queue_stop_reason_lock`（`tx.c:3876`）+ `fq_tin_dequeue()`（`fq->lock`，`tx.c:3900`）+ `ieee80211_calc_expected_tx_airtime()`（`tx.c:4039`）+ `ieee80211_sta_update_pending_airtime()`（`tx.c:4046`，提交 `atomic_add`、WA 回收 `atomic_sub`）。在 Cortex-A53（ARMv8.0 无 LSE，原子操作与自旋锁全靠 LL/SC）上，这一套每包固定开销对 66 B ACK 与 1,508 B 数据帧完全相同。

> **工程启示**：① 单纯为 ACK 调大包缓冲或改 GSO 无法消减上述每包固定成本；② **S3d（`mt76-s3d.ko`）** 精准消除 `napi/phy0-12` 的 27× WA 缓存过度失效；③ **`mt7915/mac.c:858` 无条件唤醒 `tx_worker`** 已进一步完成上游核查、零停滞六重证明（覆盖 AQL / `non_aql_packets` / DMA 环满 / 全 VIF / 双频段 / ARM64 Dekker 屏障），并构建为独立免刷机候选 **S3e（`mt7915e-s3e.ko`，详见 [optimization-opportunities.md §2.3.4](optimization-opportunities.md)）**。

---

### 3.2 双向 GRO/TSO 不对称规律实测验证（2026-12-04 实验批 1） `[事实]`

第一阶段与第二阶段初期曾猜测现网默认关闭 `rx-gro-list`；2026-12-04 经 `SIOCETHTOOL` 直读并完成 20 窗口对称 ABBA 后，完整双向实相彻底水落石出：

1. **下载方向（`wan` → SFO → `phy1-ap0`，出口无硬件 TSO/SG/CSUM）**：
   - **OpenWrt 25.12.6 默认 `rx-gro-list=1` 已生效且价值巨大**：实测关闭 `rx-gro-list`（强制回退至常规 paged GRO + `skb_copy_and_csum_bits()`，见 `skbuff.c:4889`）后，下载 `GRO_DL` 虽升至 `2.58–2.86×`，但 400 Mbps 归一化 **`CPU1 sirq` 从 `24.1%` 暴涨至 `34.5%`（+10.4 百分点 / +43%！）**、整机 `raw s/GiB` 上升 ~12.5%，精确验证了 `skb_copy_and_csum_bits()` 的 52 MB/s 整包软件拷贝+软件校验和代价！
   - **完全关闭 `wan rx-gro=0` vs 现网 `rx-gro-list=1`**：仅在 `CPU1 sirq` 带来约 −3～−4 百分点、LAN p95 降 ~1 ms 的轻微改善，总下载数据面 `CPU-s/GiB` 基本持平（`19.93` vs `20.02 s/GiB`，−0.5%～−4.5%）。说明现网 `wan rx-gro-list=1` 已基本贴近无硬件卸载软件转发的 GRO 地板。
2. **上传方向（`phy1-ap0` → SFO → `wan` → `eth0`，出口 `eth0` 具备完整硬件 TSO！）——意外新发现 `[事实]`**：
   - 现网默认把 **`phy1-ap0` 的 `rx-gro-list` 也设为了 `1`**，导致上传仅聚合 `2.0–2.2×` 且在 `eth0` 落入 `732-05` 的 `mtk_tx_map()` 软件循环（逐个 `frag_list` 子 skb 执行 `skb_cow_head` + 18 B 头拷贝 + NAT/校验和更新）。
   - 实测将 **`phy1-ap0 rx-gro-list=0`**（改走常规 paged GRO → **`eth0` 硬件 TSO**）后，在**同吞吐对齐窗口**下稳定节省上传数据面 `CPU-s/GiB`：实验批 1 ~290M 对齐（`21.75 → 19.77`，−9.1%，`GRO_UL 2.02× → 3.41×`）与 ~300M 对齐（`25.15 → 21.72`，−13.6%），以及后续**令牌桶精确限速同吞吐组合 ABBA（`251–262 Mbps` ±2%）**中 `dp s/GiB` **`28.25 → 24.87`（−12.0%）**、`GRO_UL 1.89× → 3.05×`、`CPU0 sirq 12.45% → 8.30%（−33.3%）**，且本机 HTTP / IPv6 / UDP 及 LAN/WAN p95 均无回退！（注：不同吞吐档位下的 `s/GiB` 受固定开销分摊与聚合度变化影响，不作跨吞吐横向比较。）
   - **设计法则**：当出口具备硬件 TSO（`eth0`）时，入口应使用常规 paged GRO（`rx-gro-list=0`）喂给硬件 TSO；当出口缺乏硬件 TSO/SG/CSUM（`phy1-ap0`）时，入口必须使用 `rx-gro-list=1`（或关 GRO）以规避 `skb_copy_and_csum_bits()`。

---

### 3.3 重大新发现二：精确闭合 `IPI1`、`TASKLET` 与双核不均衡（推翻 v1 `DLY_INT` 误判） `[事实]`

结合 42.2 天累计值、实时 Idle/DL/UL 速率与源码，跨核中断与软中断的全部账目实现 **>98.8% 精确闭合**：

```mermaid
sequenceDiagram
    participant ETH as ETH0 PDMA (IRQ 77/76)
    participant WIFI as Wi-Fi WFDMA (IRQ 84 Level)
    participant C0 as Cortex-A53 Core 0
    participant C1 as Cortex-A53 Core 1

    Note over ETH,C1: 当前下载 (415 Mbps): CPU0 23% vs CPU1 63% (2.7:1 过载!)
    ETH->>C0: IRQ 77 (4,423/s) -> napi/mtk_eth-6 (10.4%)
    C0-->>C1: eth0 rps_cpus=2 发射 IPI1 (3,808/s) -> CPU1 NET_RX (23.6%!)
    C1->>C1: SFO -> skb_copy_and_csum_bits -> mt76-tx (9.9%) -> WFDMA
    WIFI->>C0: IRQ 84 (2,033/s, 24.9 pkt/IRQ!) -> irq_tasklet (CPU0)
    C0-->>C1: __ttwu_queue_wakelist 发射 IPI1 -> napi/phy0-12 (9.2%)
    C1->>C1: napi 完成 -> mt7915_irq_enable() 在 CPU1 再次调度 irq_tasklet (2,656/s!)

    Note over ETH,C1: 当前上传 (252 Mbps): 双 IPI 乒乓 (7,166 IPI1/s!) + 双核 9,087 TASKLET/s!
    WIFI->>C0: IRQ 84 (3,113/s) -> irq_tasklet (CPU0)
    C0-->>C1: IPI1 #1 -> napi/phy0-10 (14.1% CPU1)
    C1->>C1: mt7915_irq_enable() 在 CPU1 再次调度 irq_tasklet (5,950/s!)
    C1-->>C0: phy1-ap0 rps_cpus=1 发射 IPI1 #2 (2,378/s) -> CPU0 NET_RX/SFO/eth0 HW TSO!
```

1. **精确 `IPI1` 数学闭合（98.8%）**：Linux 6.12 `kernel/sched/core.c:3842-3850` 证实跨核 `wake_up_process()` 经 `__ttwu_queue_wakelist()` → `__smp_call_single_queue()` 发射 `IPI1`。42.2 天 CPU1 `IPI1` 实测 `1,163.3M`，而 `eth0` RPS（`343.6M`）+ `napi/phy0-{7,9,10,12}` 从 CPU0 唤醒（`411.7M + 89.9M + 165.7M + 138.6M = 805.9M`）= **`1,149.5M`（98.8% 精确对账）**！
2. **精确 `napi/phy0-{7..12}` 队列映射（`mt76/mt76.h:144-150` + `mt7915/dma.c:484-572` + 实机 `rx-queues`）**：

   | NAPI 线程 | `mt76_rxq_id`（队列号） | 环长 | 职责 | 42.2 天 CPU-s | 实时 Idle / DL / UL 唤醒 (`vc/s`) |
   |---|---|---:|---|---:|---|
   | `napi/phy0-7` | `MT_RXQ_MAIN` (`q0`) | 1,536 | **2.4 GHz 数据 + 管理帧 RX** | **17,606** | **97.5** / 97.3 / 98.0（**0 数据包时恒定 ~98 Hz！**） |
   | `napi/phy0-8` | `MT_RXQ_MCU` (`q1`) | 512 | WM MCU 事件 RX | 0 | <0.1 |
   | `napi/phy0-9` | `MT_RXQ_MCU_WA` (`q2`) | 512 | WA MCU 事件 RX | 1,162 | 23.6 / 20.5 / 24.7 |
   | `napi/phy0-10` | `MT_RXQ_BAND1` (`q3`) | 1,536 | **5 GHz 数据 + 管理帧 RX** | 5,293 | 52.0 / 467.5 / **2,337.0**（UL 占 14.1% CPU1） |
   | `napi/phy0-11` | `MT_RXQ_BAND1_WA` (`q4`) | 512 | 未使用（实机 `head=511, tail=0`） | 0 | 0 |
   | `napi/phy0-12` | `MT_RXQ_MAIN_WA` (`q5`) | 512 | **双频 WA TX-Free 释放回执** | 4,882 | 53.8 / **1,432.0** (9.2%) / 643.7 (3.2%) |
   | `mt76-tx phy0` | `tx_worker`（PID 1187） | — | 双频软件发包入 WFDMA | **3,287** | 100.5 / **3,743.1** (9.9%) / 2,110.5 (3.7%) |

3. **推翻 v1 对 `mt7915e` `DLY_INT=0` 的误判（勘误 C3）**：
   - 尽管 `mt7915/dma.c:352-358` 确实将 `MT_WFDMA0_PRI_DLY_INT_CFG0/1/2` 写 `0`，但**实载证明高负载时不存在 `mt7915e` 中断风暴**：415 Mbps 下载（`50.6 kpps` 双向空口帧）时 `IRQ 84` 仅 **2,033/s（24.9 pkt/IRQ）**，全机 CPU0 全部硬中断加起来才 2.6%，`IRQ 84` 自身 `<0.8%` CPU！42 天累计 8.77 亿次中 ~95% 只是空闲期 2.4G OBSS 贡献的 ~240/s 基线。
   - 同时查明 CPU1 上高达 **5,950/s（UL）/ 2,656/s（DL）/ 238/s（Idle）** 的 `TASKLET` 来自 **`mt7915/mt7915.h:558-566`** 的 `mt7915_irq_enable()`：每次 `napi/phy0-*` 结束轮询重开中断掩码时，都**无条件再调用一次 `tasklet_schedule(&dev->mt76.irq_tasklet)`**，在 CPU1 上重复执行 `irq_tasklet` 并与 CPU0 的 `IRQ 84` 争抢 `irq_tasklet` 缓存行与 `mmio.irq_lock`！而 MT7981B Connsys 的 `GICv3 SPI 245` 是**电平触发（Level）**，重开中断掩码后若有未清挂起位硬件会自动重触发，无需靠无条件二次 `tasklet_schedule` 兜底（原设计主要面向 PCIe 边沿 MSI 网卡）。
4. **`packet-steering.uc` 实测重评与拆核负收益（2026-12-04 实验批 1 + 同吞吐组合 ABBA） `[事实 + 推断]`**：
   - **反证 `eth0 rps_cpus=2` 的隐蔽合理性**：实验批 1 中尝试将 `eth0 rps_cpus` 改为 `0`（配置 M1，让下载 `mac80211` 入队留在 CPU0、`mt76-tx` 出队留在 CPU1），虽把双核拉平至 `64%/61%` 并压低下载 LAN p95（`11.6→8.7 ms`），却实测导致 `IPI1` 仍留 `3,504/s`、**`mt76-tx` 自身 CPU 暴涨 +53%（`13.3% → 20.4%`）**、同速下载 `dp s/GiB` 反升 **+10.9%（`20.35 → 22.55`）**、上传吞吐同步跌落 `[事实]`。因当前现网尚无硬件 PMU / `lockstat` 直接采样，将 `mt76-tx` +53% 归因于 ARMv8.0 无 LSE（仅 LL/SC）下 `mac80211 local->fq.lock` 跨核自旋锁争抢与缓存行乒乓明确标为 **`[推断]`**（待 PMUv3 研究内核进一步直测验证）。工程结论明确：在 Cortex-A53 上不应拆开 `eth0` RPS 落点与 `mt76-tx` 所在核。
   - **仅迁移 `IRQ 84 → CPU1`（`S2-irq1`，保留 `eth0 rps=2 / phy1 rps=1`）及同吞吐组合验证**：`mt76-tx` 恢复正常，跨核 `IPI1` 下降 13%–20%，总 `CPU-s/GiB` 单独看基本中性，但**在饱和满载下显著收敛尾延迟**（下载 LAN p95 `14.3 → 10.2 ms` −29%；上传 LAN p95 `20.9 → 11.7 ms` −44%，WAN p95 `32.6 → 19.7 ms` −40%） `[事实]`；而在同吞吐组合 ABBA（叠加 `phy1-ap0 rx-gro-list=0`）中，上传 `IRQ 84 = 3,572/s` 却伴随 CPU1 **`TASKLET = 10,616/s`**（2.97:1） `[事实]`——据此估算约 **`~7,044/s`（66.4%）来自 `mt7915_irq_enable()` 的冗余调度为 `[推断]`**（因单次硬中断后多条 NAPI 队列各自重开掩码或其他 tasklet 源亦可能贡献，须待 S3c 真机 ABBA 直接前后对比实证）。

---

### 3.4 重大新发现三：2.4 GHz OBSS 硬件过滤缺失 → `napi/phy0-7` → `hostapd` 4,730 万次 `minflt` 全因果链 `[事实]`

在 `phy0-ap0`（2.4 GHz）**0 数据包/秒**的完全静默状态下，系统仍持续消耗 **`napi/phy0-7` 17,606 CPU-s + `hostapd` 21,100 CPU-s = 38,706 CPU-s（占全机 9.3%）**，且 `hostapd` 伴随 **4,730 万次 `minflt`（恒定 ~10.5/s）**。全链路源码实证如下：

1. **硬件过滤被驱动无条件关闭（`mt7915/main.c:555-583`）与现网寄存器/帧率实证 `[事实]`**：
   ```c
   phy->rxfilter &= ~(MT_WF_RFCR_DROP_OTHER_BSS |
                      MT_WF_RFCR_DROP_OTHER_BEACON |
                      MT_WF_RFCR_DROP_FRAME_REPORT |
                      MT_WF_RFCR_DROP_PROBEREQ | ...);
   ```
   - 2026-12-05 只读直读现网寄存器证实 `MT_WF_RFCR(band0) = MT_WF_RFCR(band1) = 0x000ce302`（`DROP_OTHER_BEACON=0`、`DROP_OTHER_BSS=0`、`DROP_PROBEREQ=0`）；凌晨空闲 3 s 采样实测 **`q_rx[0]`（2.4G）= `114.0 帧/s`**，与 **`hostapd` 自愿上下文切换 `117.7 次/s` 呈 1:1 对应**（`minflt = 13.0/s`）。
   - **完整内核→用户态路径源码闭合**：`mt7915` → `mac80211/rx.c:3438-3455` 对每一帧邻区 AP Beacon 先做软件 HE BSS Color 碰撞检测（`ieee80211_rx_check_bss_color_collision`，因 `mt7915` 未置 `IEEE80211_HW_DETECTS_COLOR_COLLISION`），再经 `cfg80211_report_obss_beacon_khz()` 推送给已注册 `NL80211_CMD_REGISTER_BEACONS`（`driver_nl80211.c:895`）的 `hostapd`，最终只为刷新 `ap_list_process_beacon()`（`ap_list.c:169-244`，60 s 过期）的 OLBC ERP/HT 保护时间戳！
   - **功能安全约束**：正因 `he_bss_color=128` 与 OLBC 依赖邻区 Beacon，**S3a 不可无条件永久屏蔽 `DROP_OTHER_BEACON`**，而应采用 **1 s 开 / 15 s 周期硬件占空比过滤 + `FIF_BCN_PRBRESP_PROMISC` 扫描门控**（详见 [optimization-opportunities.md §2.3.2](optimization-opportunities.md)）。
2. **`hostapd` 4,750 万次 `minflt` 精确根因（`libnl-tiny/nl.c:410-413` + `musl mallocng/free.c:121-150`）**：
   - 每次 `nl_recv()` 都执行 `calloc(1, getpagesize() * 4)`（**16 KiB**）并在 `nlmsg_convert()` 拷贝后立即 `free(*buf)`；
   - `musl 1.2.5` `mallocng` 释放 ≥16 KiB 槽组时执行 `madvise(MADV_FREE)` / `munmap()`，导致 `hostapd` 在 `VmSize=4,132 KiB / VmRSS=3,480 KiB` 恒定不变的情况下，持续付出 `mmap`/`munmap`/TLB 失效与次缺页税（详述见 [cpu-microarchitecture-isa.md §4.1.1](cpu-microarchitecture-isa.md)）；**S3b 离线 `libnl-tiny` TLS 借还缓冲池候选已在 `oracle` musl 1.2.5 实测削减 −85.4% `minflt` 且零 802.11 功能影响**。

---

### 3.5 重大新发现四：占全机 72.7% CPU 的两大后台控制面风暴 + 恒定 `wan` RX 丢包 `[事实]`

1. **`netmon.sh` 诊断脚本 + PID 1 回收孤儿（58.4% 全机 42 天 CPU / 71% 空闲 CPU）**：
   - `/usr/sbin/netmon.sh` 每 5 秒派生 8 路并行探针子壳（`ping`/`sed`/`awk`/`nslookup`/`grep`/`uclient-fetch`/`cat`），其中 `dns_probe` 的 `(sleep 3; kill $p)&` 在 `nslookup` 正常返回后产生大量由 PID 1 `procd` 回收的孤儿进程，驱动 **13–41 forks/s**，持续冲刷共享 256 KiB L2 与 TLB。
> **2026-12-13 更正**：v0.4.1 逐事件追踪表明，IPv4 续租不触发 `packet_steering`，触发者是 IPv6 RA。下面第 2 条的机制和“每 30 秒覆盖”按 [README 的 C16](README.md) 理解。

2. **校园网 60 s WAN DHCP 续租级联（14.3% 全机 42 天 CPU = 59,534 CPU-s）**：
   - 上游校园网 DHCP 租约仅 **60 秒**，`udhcpc` 每 **30 秒**续租一次（42 天约 12.16 万次），每次派生 `/lib/netifd/dhcp.script`（`udhcpc` 子进程 3,301 s），触发 `netifd`（子进程 **50,968 s**）与 `procd` 注册的 **`/etc/init.d/packet_steering` 原始触发器（`procd_add_raw_trigger "interface.*" 1000 /etc/init.d/packet_steering reload`）**！
   - **隐藏副作用**：每 30 秒的 `packet_steering reload` 不仅持续消耗 CPU，还会**每 30 秒静默覆盖任何运行时手动修改的 `rps_cpus` 与 NAPI `taskset` 配置**！
3. **`wan` RX 2,333 万次 `rx_dropped` 实测归因**：
   - 在 Idle、415 Mbps DL、252 Mbps UL 三种完全不同负载下，`wan` RX `drop` 均为恒定的 **`6.1–6.3 drops/s`**（× 3.647M s ≈ 2,260 万，完全吻合 42 天 2,333 万！），属校园网二层/三层外部噪声（其中 `nft` `filter_rogue_wan_ra` 单独拦截了 912,943 个邻区异常 IPv6 RA），**非本机转发拥塞丢包**。

---

## 4. WED v2、WDMA 与 720 MHz WO MCU：CPU 收益与 Wi-Fi 尾延迟悖论 `[事实 + 推断]`

### 4.1 硬件组成与内存账单（精确对账 2026-10-18 实测）

MT7981B 集成 **WED v2**（不含 MT7988 WED v3 的硬件 RRO），由三部分协同：
1. **WDMA0 (`0x15104800`)** + **WED0 (`0x15010000`, SPI 205)**：在 NETSYS PSE 与 Connsys WFDMA 之间建立硬件零拷贝直通桥。
2. **WO（Wireless Offload）嵌入式 MCU（720 MHz）**：配备片上 **32 KiB ILM (`0x151e0000`)** + **8 KiB DLM (`0x151e8000`)**、CCIF 邮箱（`ap2woccif@151a5000`, SPI 211/212），以及 DDR3 保留区 `wo-emi`（256 KiB）+ `wo-data`（2,304 KiB）。
3. **开启 `wed_enable=1` 时的动态内存分配**（`mt7915/mmio.c:685-715` 与 `mtk_wed.c:27-49`）：
   - TX Buffer Manager：`MT7915_HW_TOKEN_SIZE = 4,096` × `2 KiB` = **8.0 MiB**；
   - RX Token 缓冲：`MT7915_WED_RX_TOKEN_SIZE = 12,288` × `~2 KiB` = **~24.0 MiB**；
   - 合计约 **32 MiB** — 与 2026-10-18 真机实测 `MemAvailable` 下降 **29.7 MiB**（[NETWORK_OFFLOAD_20261018_RESULT.md](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/reviews/NETWORK_OFFLOAD_20261018_RESULT.md)）精确吻合。

### 4.2 源码级定位：为何 HFO+WED 砍掉 72% CPU，却让 Wi-Fi 尾延迟翻倍？

2026-10-18 受控真机数据（同一 4 流满载 + curl LAN TCP 建连探针）：

| 配置组合 | 下载中位 Mbps | 路由器 CPU 秒/GiB | LAN TCP 建连 p95（下载 / 上传） | 额外 RAM |
|---|---:|---:|---:|---:|
| `SFO=1, HFO=0, WED=N`（现网） | 395–482 | 19.75–21.86 | **27.9 ms** / — | 基线 |
| `SFO=1, HFO=0, WED=Y`（仅 WED，无硬件流表） | 533.0 | 18.52 | **33.2 ms** / **50.8 ms** | +~30 MiB |
| `SFO=1, HFO=1, WED=Y`（完整 PPE+WED） | 467–569 | **3.97–5.53（−72%～−79%）** | **69.3 ms** / **99.2 ms（翻倍！）** | +~30 MiB |

Linux 6.12.112 `drivers/net/ethernet/mediatek/mtk_ppe_offload.c:198-248`：
```c
if (mtk_flow_get_wdma_info(dev, dest_mac, &info) == 0) {
    mtk_foe_entry_set_wdma(eth, foe, info.wdma_idx, info.queue,
                           info.bss, info.wcid, info.amsdu);
    pse_port = PSE_WDMA0_PORT;
    *wed_index = info.wdma_idx;
    goto out; // <--- 直接跳过 mtk_foe_entry_set_queue()！
}
```
- **硬件缓冲膨胀机理 `[事实 + 推断]`**：开启 `HFO=1 + WED=Y` 后，PPE 将命中的长流直接经 `PSE_WDMA0_PORT` 灌入 WDMA0 → WED0（4,096 token 深缓冲）→ WMAC PLE 队列，同时绕过 Linux qdisc、`mac80211 fq_codel`、`AQL`（5/12 ms 上限）与 `QDMA QTX_SCH` 整形。1 Gbps WAN 突发迅速塞满 WMAC 硬件队列，把同 AC（BE）上的交互小包拖延至 70–100 ms。
- **v2 核实的硬件解药与边界 `[事实 + 推断]`**：§2.2 已源码证实 MT7981B NETSYS v2 支持 `PPE → QDMA HQoS（fqos=1, qid）→ WDMA0`；但须清醒认识到 **QDMA HQoS 是速率漏桶+WFQ/SP 调度器而非动态空口时间 AQM**。仅靠静态限速在 Wi-Fi 速率突变（穿墙/降 MCS）时会失效，因此真正可靠的硬件协同需将 **QDMA 严格优先级队列隔离 + 动态读取 `mt7915` 站点预期吞吐反馈调速 + 缩减 WED TX token 深度（如 4096 → 512/1024）** 结合起来（详见 [optimization-opportunities.md §2 S4](optimization-opportunities.md)）。

---

## 5. 集成 Connsys Wi-Fi 6 子系统（MT7976C）硬件特征 `[事实]`

- **双频硬件规格**：
  - **2.4 GHz (`phy0-ap0`)**：2×2 MIMO，当前 Ch6 HE20（20 dBm）；信道忙时 **18.35%**（其中 17.49% 为邻区 OBSS，本 BSS 仅 0.09%，42 天累计 `1.89 亿` FCS 错误），驱动 `napi/phy0-7` + `hostapd` 成为全机后台第三大 CPU 消耗源。
  - **5 GHz (`phy1-ap0`)**：硬件支持 **2T3R（3 天线接收分集/波束成形）与 160 MHz（HE160，2402 Mbps PHY）**；当前 Ch44 HE80（23 dBm，DE，实测客户端 `-47 dBm`、TX `1200.9 Mbps` / RX `1080.6 Mbps`、预期吞吐 `978.7 Mbps`），信道忙时仅 **3.62%**。
- **空口队列与聚合现状**：双频均开启 `aql_enable=1`（`aql_threshold=24000`，各 AC `5000/12000 µs`）与 `airtime_flags=TX|RX`；5 GHz 显式波束成形活跃（`eBF = 130.8M PPDUs`），硬件 A-MSDU 4-MSDU 打包占比 20%，但 AMPDU 长度直方图显示 82.3% 的 TX PPDU 长度为 1（管理帧、小包与 TCP ACK）。

---

## 6. Inside-Secure SafeXcel EIP-97B 密码引擎与 ARMv8-CE 对比 `[事实]`

本机 `dmesg` 精确识别：`EIP97:230(0,1,4,4)-HIA:270(0,5,5),PE:150/433(alg:7fcdfc00)/0/0/0`。按 `safexcel.h:753-774` 解码 `alg = 0x7fcdfc00`：

| 算法族 | EIP-97B (`0x7fcdfc00`) | Cortex-A53 ARMv8-CE / NEON | 实际意义 |
|---|:---:|:---:|---|
| AES (ECB/CBC/CTR/GCM/CCM/CMAC) | 支持 (`BIT 12,13,27,29,30`) | **支持** (`aese/aesmc/pmull`，零 DMA 开销) | 同为 priority **300**，后加载的 `safexcel` 在链表头部压过 `aes-ce`（`crypto/api.c:65-84` 严格 `>`） |
| SHA-1 / SHA-256 / SHA-512 / HMAC | 支持 (`BIT 23,25,26`) | **支持** (`sha1-ce`, `sha256-ce`, `sha512-arm64`) | `safexcel` priority **300** 压过 `sha256-ce` (**200**) 与 `sha1-ce` (**200**) |
| CRC32 | 支持 | **支持**（单指令 `crc32x`） | `safexcel-crc32` priority **300** 压过 `crc32-generic` (**100**，实跑硬件 `crc32x`!) |
| **ChaCha20 / Poly1305（WireGuard）** | **硬件不支持 (`BIT 8=0, BIT 9=0`)** | **支持** (`chacha_neon` + `poly1305_neon`) | **EIP-97B 完全无法加速 WireGuard** |

**实机闲置代价**：42.2 天 **IRQ 80/81/82/83 全部为 `0`**，却持续占用 500 MHz 时钟门控 ON、4 个中断线程 + 4 个工作队列、4×400 描述符 DMA 环及优先级倒挂隐患。

---

## 7. Airoha AN8855 交换机、SPI-NAND 存储与硬件 TRNG `[事实]`

- **Airoha AN8855（DSA）**：`wan (p0, 1G)`、`lan2..4` 经单一 `2500base-x`（`eth0`，`MTU 1504` 含 4 B MTK special tag，`pause rx/tx` 开）连至 `GMAC0`。上传实测证实 `eth0` 硬件 TSO 在 4 B DSA tag 下有效；`br-lan` 上 `multicast_snooping=0`、`stp_state=0`、`nf_call_iptables=0`。
- **SPI-NAND 与 SquashFS 压缩错配**：FORESEE 128 MiB SPI-NAND 挂在通用 `spi0@1100a000`（52 MHz Quad-SPI，理论 26 MB/s），`/rom` 为 9.5 MiB **256 KiB XZ 块** SquashFS（而 `/overlay` 余 46.6 MiB），且内核已内置 `CONFIG_ZSTD_DECOMPRESS=y`（供 UBIFS），仅缺 `CONFIG_SQUASHFS_ZSTD=y`。
- **硬件 TRNG**：TF-A SMC `trng` 已在 `hwrng` 活跃工作，用户态 `/sbin/urngd` 仅作为冗余熵源常驻。
