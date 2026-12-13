# MediaTek MT7981B（Filogic 820）平台架构与系统性能优化知识库

本目录沉淀对当前目标路由器硬件平台 **Xiaomi Mi Router AX3000T（AN8855 硬件版本、原厂 bootloader）** 所搭载的 **MediaTek MT7981B（Filogic 820）SoC** 的底层研究与系统级软硬件协同分析，作为长期积累、持续演进并指导后续性能优化与实验的技术基线。

> **证据与认识论约定**（全系列文档统一使用）：
> - **`[事实]`**：直接来自本机只读硬件寄存器 / sysfs / procfs / debugfs 采集、受控只读实载测量、已核验的精确上游源码（OpenWrt 25.12.6 `981c978eff` / Linux 6.12.112 / `mt76` `39c960c3` / `musl` 1.2.5 / `libnl-tiny` / `mtk_hnat`）、实时 ELF 反汇编，或本仓库已归档的受控实测数据。
> - **`[推断]`**：由已核实事实按硬件微架构或驱动机制逻辑推导得出的机理判断，尚未通过单独真机对照实验直接隔离验证。
> - **`[待验证]`**：尚未测得或存在不确定性的假设、量化预测及候选优化方向，必须经受控实验证伪或证实后才能转为事实或工程决策。

## 文档索引

| 文档 | 核心主题 | 适用场景 |
|---|---|---|
| [cpu-microarchitecture-isa.md](cpu-microarchitecture-isa.md) | Cortex-A53 `r0p4` 微架构、ISA 扩展、硅片勘误（`REVIDR_EL1`）、冷缓存体制、内核架构开销、PMUv3 无需 IRQ 计数机制、`musl mallocng` 行为及二进制机器码审计 | Rust / C 编译器标志、SIMD/Crypto 利用、冷缓存与 TLB/缺页优化、硬件计数器解锁 |
| [hardware-engines-and-datapath.md](hardware-engines-and-datapath.md) | 非一致性总线与 256 MiB 内存、NETSYS v2 帧引擎/FE SRAM/PPE/QDMA HQoS、**双向端到端数据链路实测拆解（415 Mbps 下行 / 252 Mbps 上行）**、GRO→`skb_copy_and_csum_bits` 错配、中断/Tasklet/IPI1 精确归因、2.4G OBSS→`hostapd` 缺页链、30 s DHCP 与 `netmon.sh` 后台账本、WED v2 与 EIP-97B | 网络转发软硬件协同、低尾延迟卸载、双核负载均衡、后台 CPU 治理、256 MiB 内存与存储优化 |
| [optimization-opportunities.md](optimization-opportunities.md) | 实载速率版五大工作负载成本模型、**可执行软硬件协同方案 S1–S7（机制、量化预测、可证伪实验协议）**、已降级/否决方向清单及待用户授权的路由器实验清单 | 决定下一轮立项实验、执行 ABBA 证伪测试、避免陷入低价值微优化 |
| [RESEARCH_LOG_20261204-05.md](RESEARCH_LOG_20261204-05.md) | 2026-12-04/05 Gemini × Claude 研究全程：时间线、主要发现、被推翻结论与纠正经过、否定结果、落地改动的理由、方法教训、原始对话存档位置 | 想知道某项改动“当年为什么这么做” |
| [RESEARCH_LOG_20261208.md](RESEARCH_LOG_20261208.md) | 2026-12-08 后续实验记录，包括邻区信标过滤（决策 0021）及未落地的实验 | 查某项实验的数据和结论 |

---

## 1. 目标平台基线身份 `[事实]`

> 下表是 2026-12-04 研究开始时（v0.3.3）的基线。当前发布版 v0.4.1 已默认开启 `HFO=1`、`WED=Y` 并替换
> `mt76.ko`，`wg0` 也已不存在；其余硬件事实不变。

本知识库 v1 建立于 2026-12-04，v2 于同日完成全量源码 premise 复核、42.2 天整机 CPU 账本闭合（99.05%）与只读双向实载剖析，v2.1 补入实验批 1，v2.2 补入同吞吐组合 ABBA 与首批驱动/内核产物，v2.3 完成 S3c v2 加固、单变量 PMUv3 `native-eleven` 候选、S4 v2 原型及组合持久化脚本，v2.4 补入一屏决策页与 S3a/S3b/S3d，v2.5–v2.6 补入 S3d/S3e 证明、独立模块与软件-vs-S4 预算账，v2.7 完成 Phase A 固化上线与 Phase B1/B2/B3、Phase C PMUv3、Phase S4/EDCA 实测收口，**v2.8（Component 2 根因闭合、上游新颖性核查与 v0.3.3 生产候选刷机验收版）于 2026-12-05 完成：① 核查确认 `openwrt/mt76` master（`f79265b490`）与 Linux master 均未修复 `WED+PPE` A-MSDU 孤儿子帧缺陷，补丁草稿已入库 `packaging/kernel/mt76/patches/`（未发出）；② 以 v0.3.3 原厂生产内核（无 PMU、无 `999`/`900`/`901`）+ 仅 12 行 `mt76` 补丁 + `ethtool` + 默认关闭的 `owrt-s4` 开关构建并刷入生产候选镜像（`b1a68087...`，11 个 Rust 组件与 54/55 模块与 v0.3.3 逐字节一致）；③ 完成同机同窗口 SFO vs 方案 4 vs 方案 5 对称 ABBA（含完整 `networkQuality` RPM）、2.4 GHz 专项测试及冷启动零 `WARN` 30 分钟稳定窗全绿验收，现已关闭 `owrt-s4` 开关并静待用户拍板日常默认值**。

| 维度 | 实机核验状态 | 证据来源 |
|---|---|---|
| 设备型号与硬件版本 | Xiaomi Mi Router AX3000T（Airoha AN8855 交换机，原厂 bootloader / NMBM 分区布局） | `dmesg`、`/sys/firmware/devicetree/base`、`manifests/ax3000t-stock-openwrt-25.12.6/intake.json` |
| SoC 与 CPU 核心 | MediaTek MT7981B（Filogic 820）；双核 ARM Cortex-A53 `r0p4` @ **1.300 GHz**（固定频，无 cpufreq/cpuidle） | `MIDR_EL1=0x410fd034`、`REVIDR_EL1=0x380`、`clk_summary` (`armpll=1300000000`) |
| CPU 缓存层级 | 每核 32 KiB L1I（VIPT）+ 32 KiB L1D（PIPT），共享 **256 KiB** 统一 L2，64 B 缓存行 | `dmesg`（VIPT I-cache / `SLUB HWalign=64`）、`/sys/devices/system/cpu/cpu0/cache` |
| 指令集特性 | `fp asimd evtstrm aes pmull sha1 sha2 crc32 cpuid`（ARMv8.0-A；**无** LSE、**无**硬件 PAN） | `/proc/cpuinfo`、`dmesg`（CRC32、emulated `SW_TTBR0_PAN`） |
| 系统内存 | **256 MiB DDR3**（16-bit 总线，物理地址 `0x40000000–0x4fffffff`；MT7981 ATF 存在 DDR3-2133 与 DDR3-1866 两档，本机使用原厂 BL2）；内核可见 `MemTotal = 239,024 KiB` | `memblock`、`arm-trusted-firmware-mediatek/Makefile`、`/proc/meminfo` |
| 闪存与根文件系统 | FORESEE 128 MiB SPI-NAND（`spi0` @ 52 MHz Quad-SPI，128 KiB PEB / 2 KiB page，NMBM + UBI）；`/rom` 为 9.5 MiB SquashFS（**256 KiB XZ 块**），`/overlay` 为 56.4 MiB UBIFS（剩余 46.6 MiB） | `dmesg`、`/dev/ubiblock0_0` 超级块、`df -h`、DT `spi@1100a000` |
| 操作系统与内核 | OpenWrt **25.12.6**（`r33311-981c978eff`）、Linux **6.12.112**（GCC 14.3.0 / binutils 2.44 / musl 1.2.5，`HZ=100`，`PREEMPT_NONE`，`VA_BITS=39`，4K 页）；含 `690`（TCP fraglist GRO 修复）、`702`（`dummy_dev` 线程化 NAPI）、`732-05`（`mtk_eth_soc` fraglist GSO TX）、`738-01`（RX 环缩至 512） | `uname -a`、`/etc/openwrt_release`、OpenWrt `981c978eff` `pending-6.12/*` |
| 无线驱动与固件 | `mt76` `39c960c3`（backports `v6.18.55`），`mt7915e` + 集成 Connsys WMAC（MT7976C 2.4G 2×2 + 5G 2T3R HE160），WM/WA 固件 `20240823`、`mt7981-wo-firmware 20260221-r1` | `dmesg`、`apk list`、`iw list` |
| 现网数据面与控制面 | 11 个 Rust 控制面组件（v0.3.3）；`SFO=1`、`HFO=0`、`WED=N`、`packet_steering=1`；`eth0` 2500M full / `wan` 1000M full；`phy1-ap0` 5G Ch44 HE80（DE，实测 1201 Mbps PHY）；`phy0-ap0` 2.4G Ch6 HE20；`wg0` 已启用；`crypto_safexcel` 已加载；用户诊断脚本 `/usr/sbin/netmon.sh` 持续运行 | live `uci`、`nft`、`iw`、`/sys/class/net/*`、`/proc/*` |

---

## 2. MT7981B 整机硬件与互连全景 `[事实]`

```mermaid
flowchart TB
    subgraph CPUCluster["CPU 集群 (armpll = 1.300 GHz, ARMv8.0-A)"]
        C0["Cortex-A53 Core 0 (r0p4)<br/>32K VIPT L1I / 32K PIPT L1D<br/>AES/PMULL/SHA1/SHA2/CRC32/NEON"]
        C1["Cortex-A53 Core 1 (r0p4)<br/>32K VIPT L1I / 32K PIPT L1D<br/>AES/PMULL/SHA1/SHA2/CRC32/NEON"]
        L2["共享 L2 Cache (256 KiB, 64B line)"]
        GIC["GICv3 (0x0c000000)<br/>640 SPI / 16 PPI"]
        TIMER["Arch Timer 13 MHz<br/>(76.9 ns cntvct_el0)"]
        C0 <--> L2
        C1 <--> L2
        GIC --> C0
        GIC --> C1
    end

    BUS["非一致性片上互连 (sysaxi 156.25 MHz / sysapb 208 MHz)<br/>外设 DMA 均无 dma-coherent, 需显式 L1/L2 Cache 维护"]
    DRAM["256 MiB DDR3 (16-bit 总线)<br/>0x40000000 - 0x4fffffff<br/>理论峰值 ~3.73-4.27 GB/s (共享)"]

    L2 <--> BUS
    BUS <--> DRAM

    subgraph NETSYS["NETSYS v2 帧引擎 (0x15100000, FE = 800 MHz)"]
        FE["PDMA (4 RX环硬件, 主线用1环 512 desc) + QDMA (16/64 TX队列 + 硬件漏桶)"]
        SRAM["片上 FE SRAM (0x15140000)<br/>TX 64K + Scratch 64K + RX0 8K = 136 KiB"]
        PPE0["PPE0 (16K FOE, 绑定 GMAC0, 现网被动学习)"]
        PPE1["PPE1 (16K FOE 驱动分配 ~2.08 MiB, AX3000T 0条目)"]
        PSE["PSE 内部包交换矩阵<br/>支持 PPE -> QDMA(HQoS) -> WDMA0"]
        GMAC0["GMAC0 (2.5G HSGMII, pause rx/tx, HW TSO/CSUM)"]
        FE <--> SRAM
        FE <--> PSE
        PSE <--> PPE0
        PSE <--> PPE1
        PSE <--> GMAC0
    end

    subgraph WEDSUB["WED v2 / 无线卸载子系统 (当前 wed_enable=N)"]
        WDMA["WDMA0 (0x15104800)"]
        WED["WED0 (0x15010000, SPI 205)"]
        WO["WO MCU (720 MHz, ILM 32K / DLM 8K)<br/>DDR 保留 wo-emi 256K + wo-data 2304K"]
        PSE <--> WDMA
        WDMA <--> WED
        WED <--> WO
    end

    subgraph WIFISUB["集成 Connsys WMAC (0x18000000, SPI 245 Level)"]
        WFDMA["WFDMA0 (rxq 0..5; DLY_INT=0; 实载自然聚合)"]
        WMWA["WM + WA MCU (720 MHz)<br/>DDR 保留 wmcpu 1024K; HW AMSDU/AMPDU"]
        PHY["MT7976C 双频 DBDC<br/>2.4G 2x2 HE20 / 5G 2T3R HE160"]
        WFDMA <--> WMWA
        WMWA <--> PHY
    end

    subgraph CRYPTO["安全与外设引擎"]
        EIP["SafeXcel EIP-97B (0x10320000)<br/>500 MHz, 1 PE, 4 DMA环<br/>AES/SHA/GHASH/CRC32 (无 ChaCha20)"]
        TRNG["硬件 TRNG (TF-A SMC)"]
        SPI0["SPIM spi0 (0x1100a000)<br/>52 MHz Quad-SPI -> 128M NAND"]
    end

    AN8855["Airoha AN8855 外部交换机 (DSA)<br/>wan(p0, 1G), lan2(p1), lan3(p2), lan4(p3)<br/>4B MTK Special Tag (eth0 MTU 1504)"]

    BUS <--> FE
    BUS <--> WFDMA
    BUS <--> EIP
    BUS <--> SPI0
    WED -. "WED=Y 时直连" .-> WFDMA
    GMAC0 <== "2.5 Gbps 2500base-x" ==> AN8855
```

### 2.1 实机核验的关键时钟树 `[事实]`

摘自本机 `/sys/kernel/debug/clk/clk_summary`（2026-12-04）：

| 时钟域 / 节点 | 实测频率 | 当前硬件门控 | 驱动 / 消费者 | 说明 |
|---|---:|:---:|---|---|
| `armpll` | **1,300 MHz** | ON | Cortex-A53 × 2 | 固定频率，无 OPP / cpufreq 调频节点 |
| `net1pll` | **2,500 MHz** | ON | SerDes / NETSYS 基准 | 经分频驱动 EIP-97B、NETSYS1、SYSAXI |
| `net2pll` → `eth_fe_en` | **800 MHz** | ON | `15100000.ethernet` (`fe`) | Frame Engine 与 PPE 主频 |
| `mmpll` → `netsys_mcu_sel` | **720 MHz** | ON | `18000000.wifi` (`mcu`) | Wi-Fi WM / WA 嵌入式 MCU 主频 |
| `mmpll` → `eth_wocpu0_en` | **720 MHz** | **ON** | `15100000.ethernet` (`wocpu0`) | **即使 `wed_enable=N` 仍保持硬件门控开启** |
| `cb_net1_d5` → `eip97b` | **500 MHz** | **ON** | `10320000.crypto` | **42 天 0 次中断，仍保持 500 MHz 门控开启** |
| `cb_net1_d5` → `netsys_500m_sel` | **500 MHz** | ON | `15100000.ethernet` (`netsys1`) | NETSYS 次级域 |
| `cb_mm_d2` → `netsys_sel` | **360 MHz** | ON | `15100000.ethernet` (`netsys0`) | NETSYS 主域 |
| `sgmpll` → `eth_gp1_en` / `gp2_en` | **325 MHz** | ON | `15100000.ethernet` (`gp1`, `gp2`) | GMAC1 / GMAC2（注：AX3000T 仅用 GMAC0） |
| `mpll` → `cb_m_d2` → `spi_sel` | **208 MHz** | ON | `1100a000.spi`（总线实跑 **52 MHz**） | `flash@0` DT 设定 `spi-max-frequency=52 MHz`，Quad-SPI |
| `m_d3_d2` → `sysapb_sel` / `dramc_md32` | **208 MHz** | ON | APB 外设 / DRAMC MCU | 系统低速外设与 DRAM 校准核 |
| `net1_d8_d2` → `sysaxi_sel` | **156.25 MHz** | ON | 系统 AXI 互连 | 低速外设/基础设施 AXI |
| `arch_timer` (`CNTFRQ_EL0`) | **13 MHz** | ON | `arch_sys_counter` | 56-bit 计数器，分辨率 **76.92 ns**，用户态可读 |

---

## 3. 整机 CPU 与时间完整账本（42.2 天全闭合 + 实时负载速率对照） `[事实]`

### 3.1 42.21 天整机 CPU 完整账本（闭合度 99.05%）

采集于 uptime **`3,647,264 s`（42.21 天）**，双核总容量 **`7,294,528 CPU-s`**，累计总 busy **`417,568 CPU-s`**（占双核总容量的 **5.72%**；`user 175,819 s + sys 198,541 s + irq 13,861 s + softirq 29,348 s`），SoC 热区稳定在 **56.4–56.9 °C**。

从 `/proc/[0-9]*/stat` 的**最后一个 `)`** 安全解析含空格的线程名，并合并已回收子进程时间（`cutime + cstime`），活进程自身 + 子进程合计 **`370,789 s` / `374,359 s` (`user+sys`) = 99.05% 全账本闭合**：

| 归属类别 / 进程 | 自身 CPU-s | 子进程 CPU-s | 合计 CPU-s | 占全部 busy | 真实根因与机制 |
|---|---:|---:|---:|---:|---|
| **`netmon.sh`（PID 20845，运行 33.1 天）** | 3,536 | 152,277 | **155,813** | **37.3%** | 用户连通性探针脚本每 5 s fork ~35–40 进程（`ping`/`sed`/`awk`/`nslookup`/`grep`/`uclient-fetch`） |
| **`procd`（PID 1）回收孤儿进程 + 触发器** | 888 | 88,011 | **88,899** | **21.3%** | `netmon.sh` 中 `(sleep 3; kill $p)&` 产生的孤儿进程 + 30 s DHCP 触发的 `packet_steering reload` 均由 PID 1 回收 |
| **`netifd` + `udhcpc` + `odhcp6c` 及子进程** | 1,712 | 57,822 | **59,534** | **14.3%** | **校园网 WAN DHCP 租约仅 60 秒**，每 30 s 续租一次，持续派生 `/lib/netifd/dhcp.script` 与 `hotplug` 脚本 |
| **Hard IRQ + SoftIRQ（全系统）** | — | — | **43,209** | **10.3%** | `irq 13,861 s + softirq 29,348 s`（含 RPS `NET_RX`、双向 `TASKLET`、SFO、`skb_segment` 等） |
| **Wi-Fi 内核线程（全绑 CPU1）** | 32,230 | 0 | **32,230** | **7.7%** | `napi/phy0-7` **17,606 s**（2.4G OBSS!）+ `phy0-10` 5,293 s + `phy0-12` 4,882 s + **`mt76-tx phy0` 3,287 s** + `phy0-9` 1,162 s |
| **`hostapd`（PID 1930）** | 21,100 | 0 | **21,100** | **5.1%** | 4.35 亿次自愿切换（~97 Hz）+ **4,730 万次 `minflt`**（2.4G OBSS 管理帧 + `libnl-tiny calloc(16K)` + `musl munmap`） |
| **以太网 NAPI 线程（全绑 CPU0）** | 5,989 | 0 | **5,989** | **1.4%** | `napi/mtk_eth-6`（RX）4,821 s + `napi/mtk_eth-5`（TX-clean）1,168 s（Wi-Fi : Eth 线程比 **5.38 : 1**） |
| **其余守护进程与内核线程（含全部 Rust 核心）** | ~8,200 | ~2,100 | **~10,300** | **2.5%** | `dropbear`+子 1,989 s、`ksoftirqd/0+1` 1,357 s、`odhcpd` 1,048 s、`ubusd` 629 s、`rcu_sched` 585 s、`wpa_s` 527 s、`crond` 384 s、`dnsmasq` 333 s、`ubihealthd` 85 s、`v4-failover` 46 s、`logd` 31 s、`uhttpd` 12 s、`rpcd` 11 s（**11 个 Rust 常驻进程自身合计仅 ~0.063% 双核容量**） |
| **已归因合计 / 未闭合残差** | — | — | **417,074 / 417,568** | **99.9%** | 剩余 <0.5% 为启动早期已退出的一次性初始化进程与短生命周期子进程 |

> **关键发现**：在 42.2 天真实运行中，**`netmon.sh` 及其孤儿进程（58.4%）+ 校园网 60 s DHCP 续租级联（14.3%）合计吃掉了全机 72.7% 的累计 CPU**；而数据面线程 + 中断 + `hostapd` 占 24.5%，全部 11 个 Rust 控制面守护进程常驻 CPU 占比不足 1.1%（占双核总容量 0.063%）。

### 3.2 真实负载速率对照：Idle vs 415 Mbps 下行 vs 252 Mbps 上行 `[事实]`

在**完全只读**前提下（不改动路由器任何状态），从 5 GHz Wi-Fi 客户端（`1200.9 Mbps` HE80 2×2，`-47 dBm`）经 AX3000T `wan` 发起稳态 6 流 TCP 传输（2.5 s 预热入 SFO 后采样 8.5–8.8 s 稳态窗口），并与 8.52 s 空闲基线及 42.2 天均值逐项对照：

| 指标（均折算为每秒速率或单核 %） | 42.2 天日均值 | 实时 Idle（0.7 Mbps） | **实时 5G 下载（415.0 Mbps）** | **实时 5G 上传（252.1 Mbps）** | 关键洞察 |
|---|---:|---:|---:|---:|---|
| 总 CPU 占用（双核满分 200%） | 11.4% | 11.6% | **97.1%**（纯数据面 ~87%） | **70.6%**（纯数据面 ~58%） | Idle 时 70%+ 为后台脚本；重载时数据面主导 |
| **CPU0 / CPU1 占用（各自满分 100%）** | — | 3.6% / 8.1% | **32.4% / 65.1%**（数据面 **23% / 63%**） | **29.4% / 41.4%** | **下载时 CPU1 负载是 CPU0 的 2.7 倍！** |
| CPU1 `softirq` / `sys` / `irq` | — | 0.6% / 2.7% / 0.1% | **23.6% / 39.3% / 1.2%** | 10.0% / 28.5% / 1.1% | 下载最大单项：`CPU1 sirq = 23.6%`（含 `skb_copy_and_csum_bits`！） |
| CPU0 `softirq` / `sys` / `irq` | — | 0.4% / 1.8% / 0.2% | 8.3% / 15.6% / **2.6%** | 10.8% / 11.4% / **2.7%** | 全部硬中断加在一起仅占 **2.6–2.7%**！ |
| 整机效率（总 / 纯数据面 `CPU-s/GiB`） | — | — | **19.36** / **~17.3** | **23.71** / **~19.5** | **上传每 GiB 比下载更耗 CPU**（尽管上传有硬件 TSO） |
| `wan` RX / `br-lan` TX / `phy1` TX（p/s, B/p） | — | 146 / 103 / 104 | **37,632** (1379) → **19,371** (2597) → **37,623** (1380) | 11,477 → 11,438 → 11,440 | **证明下载 GRO 聚合 1.94× 后又被 `phy1-ap0` 全部软切回！** |
| `phy1` RX / `br-lan` RX / `wan` TX / `eth0` TX | — | 84 / 80 / 79 / 82 | 13,025 → 13,021 → 13,021 → 13,016 | **28,118** (1167) → **13,092** (2393) → **13,094** (2407) → **28,118** (1175) | **证明上传 `phy1` GRO 2.15× 经 `eth0` 硬件 TSO 直接切分！** |
| `IRQ 77` (`eth0` RX, CPU0, `net_dim`) | 101.7/s | 110.1/s | **4,423.4/s**（8.5 p/IRQ，226 µs） | 2,299.8/s（5.0 p/IRQ） | 已达 `net_dim` 260 µs 上限，属正常聚合 |
| `IRQ 76` (`eth0` TX, CPU0, `net_dim`) | — | 47.7/s | 529.7/s（24.6 p/IRQ） | **2,272.7/s**（12.4 p/IRQ） | — |
| **`IRQ 84` (`mt7915e`, CPU0, `DLY_INT=0`)** | **240.5/s** | **248.7/s** | **2,033.1/s**（**24.9 p/IRQ!**） | **3,113.2/s**（**12.7 p/IRQ!**） | **推翻 v1 误判：高载下已靠 A-MPDU/WA 自然聚合，`<0.8%` CPU！** |
| **`IPI1`（CPU0 / CPU1 / 合计）** | 130 / 319 / 449 | 165 / 322 / 487 | 596 / **5,009** / **5,605/s** | **2,486** / **4,681** / **7,166/s** | **上传 252 Mbps 的跨核 `IPI1` 反超 415 Mbps 下载！** |
| **`TASKLET`（CPU0 / CPU1）** | 261 / 232 | 268 / 238 | 2,047 / **2,656/s** | 3,137 / **5,950/s** | **CPU1 巨量 `TASKLET` 来自 `mt7915_irq_enable()` 重复调度！** |
| `wan` RX `drop` 速率 | 6.4/s | **6.1/s** | **6.2/s** | **6.3/s** | 与流量无关的校园网恒定背景噪声（含 91 万条恶意 RA） |
| 2.4G `napi/phy0-7` + `hostapd` 唤醒 / `minflt` | ~113/s / 13.0/s | 97.5 / 96.0 / 9.7/s | 97.3 / 97.7 / 10.6/s | 98.0 / 97.9 / 10.5/s | `phy0-ap0` 0 数据包时仍恒定 ~98 Hz 唤醒 + ~10.5 `minflt/s` |
| 上下文切换 / 进程 fork 速率 | — / 20.3/s | 1,442/s / 12.8/s | 18,984/s / 20.2/s | 18,558/s / 12.8/s | 空闲期 13–41 forks/s 持续冲刷 256 KiB 共享 L2 |

### 3.3 优化候选收敛总览表（全部候选：预期收益 × 风险门禁 × 验证状态）

下表汇总本阶段全部软硬件协同候选（**严格区分 `[事实-已实测]`、`[推断]` 与 `[待验证]`**；可执行一屏拍板命令见 [optimization-opportunities.md §0](optimization-opportunities.md)）：

| 候选与改动层 | 预期 / 已实测收益（明确区分实测、推断与待验证） | 风险等级与恢复门禁 | 当前离线状态与是否需设备验证 |
|---|---|---|---|
| **S1. 双向 GRO / `phy1-ap0 rx-gro-list=0`**<br/>*(运行时 / `/overlay` + `keep.d`，决策页选项 A)* | **`[事实-已实测 · 已固化上线]`**：同吞吐对齐下上传 `dp s/GiB` 稳降 **−12.0%～−16.0%**（昨晚 255M 组合 ABBA −12.0%，今晨 246M 固化复测 `21.97→18.46` **−16.0%**、`C0 sirq −38%`），下载与本机 HTTP/IPv6/UDP 零回退 | **低风险**（0 内核/UCI 改动、0 s 断网）；65 s 跨 2 次 DHCP 续租复核通过，`rollback-datapath-combo.sh` 已实测 <10 s 还原，`keep.d` 已纳入 `sysupgrade -l` | **Phase A 已完成并固化上线**（2026-12-05） |
| **S2. `IRQ 84 → CPU1`（`S2-irq1`）**<br/>*(运行时 / `/overlay` + `keep.d`，决策页选项 A；M1 已证伪淘汰)* | **`[事实-已实测 · 已固化上线]`**：CPU 中性，跨核 `IPI1` 降 **−19.2%（DL）与 −32.6%（UL）**，饱和满载 LAN p95 降 **−29%（DL）/ −44%（UL）**、WAN p95 降 **−40%（UL）**，与 S1 无损叠加 | **低风险**（与 S1 合并固化，已验证 `packet-steering.uc` 不覆盖 `smp_affinity` 且支持 `rollback-datapath-combo.sh` 一键还原） | **Phase A 已完成并固化上线**（2026-12-05） |
| **S3a. 2.4G `MT_WF_RFCR` 占空比 OBSS 过滤**<br/>*(`mt7915e` 内核模块补丁，1 s 开 / 15 s 周期 + 扫描门控)* | **`[事实]`** 实机直读 `RFCR=0x000ce302` 且 `q_rx[0]=114/s` 1:1 驱动 `hostapd` `117.7 vc/s`；**`[待验证]`** 预测 2.4G 静默时 `napi/phy0-7`（17,606 s）与 `hostapd` 唤醒降 **70%–90%**、空闲 `IRQ 84` 降 35%–55%，且 0 破坏 HE BSS Color / OLBC / `iw scan` | **中低风险**（免刷机 `/tmp` 热替换，默认 `obss_bcn_duty_ms=0` 与原厂一致，25 s 死手 + 30 s 硬件看门狗直回 `/rom`） | 补丁已 0 警告编译（`9369517d...`）；**需真机验证**（建议排在 B1/B2 之后） |
| **S3b. `libnl-tiny` TLS 借还 RX 缓冲池**<br/>*(用户态 `.so` 1 文件，ABI 100% 不变)* | **`[事实-已实测]`** `oracle` musl 1.2.5 2,000 轮压测 `minflt` **`1,608→234`（−85.4%）**、耗时 −7.4%；**`[待验证]`** 真机纯接收型 `hostapd` 预测 `minflt/s`（10–13/s，42 天 4,750 万次）降 **>95%**、压低其 50% `sys` CPU，0 802.11 功能影响 | **低风险**（纯用户态 `/tmp` `LD_PRELOAD` 验证，不碰内核/驱动，随时重启原 `hostapd` 恢复） | 补丁与 `.so` 已构建核验（`dc1f3225...`）；**需真机验证**（可在任意低载窗口独立验证） |
| **S3c. `mt7915e` 直接 MMIO 掩码消冗余 `irq_tasklet`**<br/>*(独立 stock-ABI 模块 `mt7915e-s3c.ko`，决策页选项 B1)* | **`[事实-已实测 · 机理证妥 / 中载净 CPU 落入噪声]`**：B1 实测（齐速 `n=2+2, dt≈11.3 s`；饱和 `n=1+1`）证实高信噪比机理 `TASKLET:IRQ84` 精准归 **`1.00:1`**（245M UL **−59.2%**、`C1 sirq −1.9pp`；380M DL **−51.5%**；804M 饱和 UL `C1 sirq −5.7pp`），窗口内 `dmesg +0`/0 尾延迟回退；**但** NAPI 新增 MMIO 读致 `q3+q5 +1.0pp`，中载净 `dp s/GiB` 差值（UL `+0.5%` / DL `−1.8%`）均小于同组 `A1↔A2` `3.7%–9.3%` 波动，**落入噪声、与 0 无区分** | **中低风险**（纯 `/tmp` 0 闪存写入，已还原 `/rom`；注：每次 `rmmod mt7915e` 触发上游 `mt76_dma_cleanup` 已知 6 条 `WARNING`，见 §4 C11） | **Phase B1 已实测完结**（`8d7b355e...`）；中载无可分辨 CPU 收益，暂不并入 |
| **S3d. `mt76/dma.c:558` RX 按实收长度同步 DMA**<br/>*(独立 stock-ABI 模块 `mt76-s3d.ko`，决策页选项 B2)* | **`[事实-已实测 · 否定结果 / 噪声内零收益]`**：B2 原地 `rx_sync_len=0/1/1/0` ABBA（UL/DL `n=2+2, dt≈11.4 s`；Idle `n=2+2, dt≈15.9 s`）证实功能安全（窗口内 `dmesg +0`/0 重传），但目标线程 `p10+p12` 无可分辨下降（UL `16.88→17.05%`、DL `16.12→16.13%`、Idle `phy0-7` `0.47→0.51%`），整机 `dp` 差值小于 `6.3%–6.9%` 组内波动，按事前标准证伪 | **中低风险**（纯 `/tmp` 0 闪存写入，已实测并还原 `/rom` 原厂 3 模块） | **Phase B2 已实测完结（否定结果，不并入后续镜像）** |
| **S3e. `mt7915_mac_tx_free_done` 惰性唤醒 `tx_worker`**<br/>*(独立 stock-ABI 模块 `mt7915e-s3e.ko`，决策页选项 B3)* | **`[事实-已实测 · 唤醒与零停滞证妥 / 整机 CPU 否定]`**：B3 原地 `tx_free_lazy_wake=0/1/1/0` ABBA（UL/DL/饱和 DL 各 `n=2+2, dt≈11.2–12.3 s`）证实高信噪比唤醒机理：UL `mt76-tx` `vc/s` **`2,790→1,782/s`（−36.1%）**、`ACK/vc` **`1.40→2.42`（+72.7%）**、675M 饱和 DL AQL 零停滞（`LAN p95 38.8→30.4 ms`）；**但** `napi/phy0-12` 显著上升（DL `+6.18pp`）抵消收益，整机 `dp s/GiB` 差值（UL `−0.2%` / DL `+1.5%`）小于 `2.9%–4.3%` 组内波动，**落入噪声、无可分辨 CPU 收益** | **中低风险**（纯 `/tmp` 0 闪存写入，已实测并还原 `/rom` 原厂模块） | **Phase B3 已实测完结（机理证妥、CPU 收益否定，不并入后续镜像）** |
| **S4. `HFO + WED` 硬件卸载协同（`mt76` 12 行 A-MSDU 修复 + `owrt-s4` 一键开关）**<br/>*(已刷入 v0.3.3 生产候选 `b1a68087...`，默认关闭 `ENABLED=0`；补丁见 `packaging/kernel/mt76/patches/910-…`)* | **`[事实-已实测 · 生产候选刷机 + RPM ABBA + 2.4G + 30m 零 WARN 稳定窗全通过]`**：① **上游新颖性**：确认 `openwrt/mt76` master（`f79265b490`）与 Linux master 均未修复；② **同机验收 ABBA（`b1a68087...`）**：**方案 4（仅 `mt76-fix + 原厂 EDCA`）**大样本单向 DL `TCP_BE 11.3 / 15.4 ms`、`CPU −78%～−88%`（`1.67–4.88 s/GiB`），`networkQuality` `RPM`（`n=3`, `[677, 783, 843]`, 中位 `783.0`）中位数高于 SFO（`n=4`, `[403, 534, 611, 716]`, 中位 `572.5`），但区间重叠、`n` 太小，不能对 `RPM` 下优劣结论；**方案 5（`mt76-fix + P1l`）**在大样本饱和与 410M 下 `BE/BK` p95 均砍半至 **`7.0–7.9 / 7.9–9.1 ms`**（`>30ms: 0`）、`CPU −81%～−86%`，`nq RPM` 中位 `604.0`（`n=4`, `[276, 531, 677, 701]`，含一次 `276` 离群值，区间重叠、不可下优劣结论）；③ **2.4G + 30 分钟冷启动稳定窗**：`dmesg 271→271`（`+0` 行）、`tainted=4096` 零 `WARN`/零 `sta_rec unknown tag`、2.4G/5G 客户端零断联、6 次满载突发 `TCP_BE p95 7.6–10.0 ms`（`0` >30ms） | **已刷入干净原厂 ABI v0.3.3 候选并完成全验收**：当前已冷重启回默认关闭态（`ENABLED=0, WED=N, SFO + Phase A, tainted=4096`）；随时可用 `/etc/init.d/owrt-s4 enable stock\|p1l` 或 `disable` 一键切换 | **生产候选验收全部通过，开关留在关闭态待用户选定默认模式（方案 1 / 方案 4 / 方案 5）** |
| **S7. 单变量 `native-eleven` 零中断 PMUv3 研究内核**<br/>*(已刷入 `9cf2835e...` + `a53-pmu-stat-v2`，决策页选项 C)* | **`[事实-已实测 · 已完成审计]`**：真机解锁 7 计数器 0% 复用（修复 `NO_INTERRUPT` 下 32 位计数器回绕），实证 A53 转发真实 `IPC=0.31–0.49`、独立停顿事件以 **`LD_DEP_STALL`（25%–48% cycles）** 与 **`IC_DEP_STALL`（14%–39% cycles）** 最高（跨流水级可重叠、不可相加）、证伪 `uTLB` 非主瓶颈（`<2%`）、硬件证妥 `rx-gro-list` 双向机理（DL 关闭致 `L2D_REFILL +96%`/`SB_FULL +260%`；UL 关闭减指令 `−11.4%` + `EXT_SNOOP −48.8%`）与 `S2-M1` 跨核 `EXT_SNOOP 4.04×`（见 [cpu-microarchitecture-isa.md §4.5](cpu-microarchitecture-isa.md)） | **高门禁（已安全通过）**；0 WARN / 0 Oops，已补装 8 个同 ABI `wg0` 侧车包与 `ethtool`/`ip-full`/`wireguard-tools`，刷新配置备份（`c2eae905...`）并删旧备份（注：`wg0` 实为旧实验运行时残留，无需恢复，详见 §4 C12） | **Phase C 已刷机并完成 PMUv3 硬件审计**（2026-12-05） |
| **S5 / S6（本阶段按用户要求暂缓）**<br/>*(S5a 30 s DHCP 级联 / S5b `netmon.sh` / S6 `conntrack`+`safexcel`)* | **`[事实]`** 42.2 天全账本实测 `netmon.sh`+孤儿占 **58.4%**、30 s DHCP 级联占 **14.3%** 全机累计 CPU，`crypto_safexcel` 42 天 0 中断且优先级压过 `sha256-ce`/`crc32x`，`dmesg` 曾出现 `nf_conntrack: table full` | 低风险（纯配置/用户态），但**本阶段不纳入实施** | **S5a 已解决**（2026-12-13，`ra_holdoff=60`，见 C16）；S5b 的脚本已不存在；S6 暂不做：本轮没有表满，卸载 `safexcel` 的内存收益小于噪声（见[实机结果](../../reviews/ax3000t-field/RESULTS.md)的 X、K） |

### 3.4 战略预算账：软件路径全成功上限（S1+S2+S3c+S3d+S3e）vs 硬件卸载（S4）

按现网逐跳实测基线（严守同吞吐内纵向累加、去重不重复计账）核算**软件路径 5 项全部成功叠加的理论上限**，并与**硬件卸载路径（原厂 HFO+WED 历史实测 / S4 目标）**直接并列，用于决定后续投入重心：

| 方案层 / 路径 | **5 GHz 下载（4:1 主流方向）**<br/>*(锚定 ~370–415 Mbps 基线 `20.0–21.7 dp s/GiB`)* | **5 GHz 上传**<br/>*(锚定 ~255 Mbps 齐速 ABBA 基线 `28.25 dp s/GiB`)* | 饱和满载尾延迟（LAN p95） | 风险 / 内存与工程代价 |
|---|---|---|---|---|
| **现网基线（`SFO=1, HFO=0, WED=N`）** `[事实-已实测]` | **`20.0–21.7 dp s/GiB`**（单核峰值 ~640 Mbps） | **`28.25 dp s/GiB`** *(高载 ~674M: `15.6 s/GiB`)* | ICMP: DL `14.3` / UL `20.9 ms`<br/>TCP 建连: DL `27.9` / UL `32.1 ms` | 零改动基线 |
| **+ `S1 + S2`（选项 A，已固化上线）** `[事实-已实测]` | **`0.0 s/GiB`**（中性；`IPI1 −19.2%`） | **`−3.38～−3.51 s/GiB`（−12.0%～−16.0%）** *(昨晚 255M `28.25→24.87`；今晨 246M `21.97→18.46`)* | **ICMP: DL `10.2` (−29%) / UL `11.7 ms` (−44%)**（WAN UL −40%） | **已上线（低风险）** · `/overlay` + `keep.d`、0 s 断网、`rollback` 已验通 |
| **+ `S3c`（消冗余 `TASKLET`，B1 已实测）** `[事实-已实测 · 噪声内]` | **噪声内（`n=2+2, dt≈11.5 s`，样本差 `−1.8%` < 组内 `3.7%` 波动，与 0 无区分）** | **噪声内（`n=2+2, dt≈11.2 s`，样本差 `+0.5%` < 组内 `9.3%` 波动）** *(800M 极限 UL `C1 sirq −5.7pp`)* | **已实证无回退**（饱和 DL `21.1→20.8 ms`） | 已测完还原 `/rom` · 机理证妥但中载无可分辨 CPU 收益（暂不并入） |
| **+ `S3d`（按实收长度 `dma_sync`，B2 已实测）** `[事实-已实测 · 否定]` | **噪声内 / 否定（`p10+p12` 零变化，`dp` 差值 < 组内 `6.9%` 波动）** | **噪声内 / 否定（`p10+p12` 无降，`dp` 差值 < 组内 `6.3%` 波动）** | 中性 | 已测完还原 `/rom` · **否定结果，不并入镜像** |
| **+ `S3e`（`tx_free_done` 惰性唤醒，B3 已实测）** `[事实-已实测 · CPU 否定]` | **噪声内 / 否定（`dp` 差值 < 组内 `2.9%` 波动，`p12` 反升 `+6.18pp`）** | **噪声内 / 否定（`dp` 差值 < 组内 `4.3%` 波动；仅 `vc/s −36.1%`, `ACK/vc +72.7%`）** | **已实证零 AQL 停滞**（675M DL p95 `38.8→30.4 ms`） | 已测完还原 `/rom` · **CPU 收益否定，不并入镜像** |
| **＝ 软件路径真机实测收口（`Phase A + B1/B2/B3` 全部测毕）** `[事实-已实测]` | **下载无可分辨净 CPU 降幅（0%，实测地板 `~18–19 s/GiB`）** | **有效上传 CPU 降幅 `−3.38～−3.51 s/GiB`（−12%～−16%）**<br/>**几乎 100% 来自已上线的 Phase A（S1+S2）！** | **低尾延迟胜出**（保留完整 `mac80211` AQL/`fq_codel`） | **B1/B2/B3 全部实测证实：软件微补丁均无 >2% 级可分辨 CPU 收益，数量级降 CPU 唯一路线是 Phase C → S4 硬件卸载** |
| **对照：原厂 `HFO+WED`（2026-10-18 历史实测）** `[事实-已实测]` | **`3.97–5.53 s/GiB`（−72%～−79%）** | 总 CPU busy 暴降 **~88%（`68.6%→8.1%`）**（`WO/WED RX→PPE→GDM1`） | **严重恶化**：TCP 建连 DL `69.3–86.7 ms` / UL `78.5–99.2 ms` | 零内核补丁，但尾延迟不可接受且耗 ~30 MiB RAM |
| **对照：`HFO+WED` + v0.3.3 生产候选 12 行 `mt76` 修复（已刷入，默认关闭 `owrt-s4`）** `[事实-已实测 · 全验收通过]` | **410M `4.88`（方案 4）/ `4.11 s/GiB`（方案 5，−81.2%）**；**饱和 `3.33` / `3.09 s/GiB`（−85.6%）** | **250M UL `6.74–7.17 s/GiB`（−67%）**；`nq` UL：`435M`（方案 4）/ `546M`（方案 5） | **大样本单向 DL 均过门禁（`nq RPM` 样本少且区间重叠，不下优劣结论）**：<br/>· **方案 4（原厂 EDCA）**：单向 `BE 11.3 / 15.4 ms`；`nq` `RPM` 中位 `783`（`n=3, [677–843]`，中位数高于 SFO，区间重叠）<br/>· **方案 5（`P1l` EDCA）**：单向 **`BE 7.0–7.9 / BK 7.9–9.1 ms`**（`0` >30ms）；`nq` `RPM` 中位 `604`（`n=4, [276–701]`，含 `276` 离群值） | **已刷入并完成 30m 零 WARN 验收（当前开关 OFF）**：与 v0.3.3 共享原厂内核 FIT（无 PMU、无 `999`/`900`/`901`），仅改 12 行 `mt76.ko` + 耗 ~30 MiB RAM，一键切换 |

> **路线决策一句话收口**：
> - **软件路径已实测封顶**：**选项 A（S1+S2 固化）** 已上线并兑现了软件路径几乎全部红利（上传 −12%～−16% CPU + 饱和尾延迟 −29%～−44%）；**B1（S3c）/ B2（S3d）/ B3（S3e）已全部完成独立真机 ABBA 并还原 `/rom`**，三者在中载下整机 `dp s/GiB` 均落入短窗噪声（无 >2% 级可分辨收益）。
> - **硬件卸载 `HFO+WED` 尾延迟谜题 100% 破解并落地生产候选（C13 → C14 → C15）**：确认 `openwrt/mt76` master 与 Linux master 均未修复后，基于 v0.3.3 原厂生产内核（无 PMU、无 `999`/`900`/`901`）仅叠加 12 行 `mt76` 补丁、预装 `ethtool` 与默认关闭的 `/etc/init.d/owrt-s4` 开关构建并刷入候选镜像（`b1a68087...`）。全验收（SFO vs 方案 4 vs 方案 5 同机 RPM ABBA + 2.4 GHz + 30 分钟冷启动零 `WARN` 稳定窗）全部通过；路由器已冷重启回默认关闭态（`ENABLED=0, WED=N, SFO + Phase A`），静待用户据完整一屏决策表选择日常默认模式（见 [optimization-opportunities.md §2 S4](optimization-opportunities.md)）。

---

## 4. 知识库自查勘误与被推翻结论日志（Audit & Overturned Claims Log）

为保持知识库的可追溯性与纠错纪律，本节永久保留第二阶段复核中**被推翻或大幅修正的第一阶段结论**及确切证据：

| 编号 | v1 原结论（已推翻 / 修正） | v2 核实后的事实与结论 | 推翻理由与精确证据 |
|---|---|---|---|
| **C1** | `eth0` `rx_ring[0]` 为 2,048 描述符（占 32 KiB FE SRAM，总计 160 KiB），`page_pool` 占 2,048 页（~8 MiB） | **`rx_ring[0]` 实为 512 描述符（8 KiB FE SRAM，总计 136 KiB）**，`page_pool` 为 **512 页（~2 MiB）** | v1 只查了原生 Linux 6.12 `mtk_eth_soc.c`，漏看了 OpenWrt 25.12.6 `target/linux/generic/pending-6.12/738-01-net-ethernet-mtk_eth_soc-reduce-rx-ring-size-for-older.patch` 将 `mt7981_data.rx.dma_size` 从 `2K` 改为 `MTK_DMA_SIZE(512)` |
| **C2** | `mt76-tx phy0` 累计 `0` ticks；Wi-Fi : 以太网 NAPI 核间 CPU 比为 `4.83 : 1` | **`mt76-tx phy0`（PID 1187）实耗 `3,287–3,293 CPU-s`**；Wi-Fi 内核线程总计 `32,230 s` vs 以太网 `5,989 s`（真实比例 **`5.38 : 1`**） | v1 按空格切分 `/proc/1187/stat`，被线程名 `(mt76-tx phy0)` 内部空格错位解析；改从最后一个 `)` 解析后立即显现，并在 415 Mbps 实测中占 9.9% CPU1 |
| **C3** | `mt7915e` 关闭 `DLY_INT` 制造了严重的活动负载中断风暴（8.77 亿次 IRQ + 17.98 亿次 `TASKLET`），归类为 Tier 1（预测降 5–15% CPU/GiB） | **【重大推翻】** 415 Mbps 下载时 `IRQ 84` 仅 **2,033/s（24.9 pkt/IRQ）**，是 `eth0` `IRQ 77`（4,423/s）的一半，CPU 占比 **`<0.8%`**；`845M` CPU1 `TASKLET` 并非来自 `IRQ 84`，而是 **`mt7915_irq_enable()` (`mt7915.h:565`) 在每次 NAPI 结束时无条件重复调度 `irq_tasklet`** | 42 天累计 8.77 亿次 `IRQ 84`（日均 240.5/s）约 **95% 来自空闲期 2.4G OBSS 的 248.7/s 基线**，并非高负载风暴！高载下 A-MPDU 与 WA TX-free 已自然聚合。故 `DLY_INT` 降级出 Tier 1，转为治理 **2.4G OBSS 硬件过滤（S3a）** 与 **`mt7915_irq_enable` 冗余 tasklet（S3c）** |
| **C4** | 将 16.37 亿次 `IPI1` 笼统归因于软件 RPS（4.57 亿次）加“其余未知跨核唤醒” | **精确闭合至 98.8%**：CPU1 `IPI1`（1,163.3M）= `eth0` RPS（343.6M）+ `napi/phy0-{7,9,10,12}` 跨核唤醒（805.9M）= **1,149.5M** | 核验 Linux 6.12 `kernel/sched/core.c:3842-3850`：`wake_up_process()` 跨核唤醒经 `__ttwu_queue_wakelist()` → `__smp_call_single_queue()` 直接发射 `IPI1` |
| **C5** | 称「上游 Linux `net-next` 已推进 `MTK_RSS` 支持 `[事实]`」，并将移植 `MTK_RSS` 列为 Tier 2 高潜力方向 | **【修正并降级】** 核查 `torvalds/linux/master` 与 `openwrt/openwrt/main`（6.18）均**未合入 `MTK_RSS`**；且在双核 MT7981B 1G WAN 下，`napi/mtk_eth-6` 在 415 Mbps 仅占 10.4%（1 Gbps 约 25%，并非 CPU0 瓶颈），而主瓶颈在 CPU1 上 `mac80211`/`mt76-tx` 与软件发包路径，强行拆核（S2-M1）已被实验批 1 证伪 | v1 过度依赖高核数 10G 平台（MT7988）对 RSS 的直觉，未核对双核 1G WAN 实际占比与上游合入状态 |
| **C6** | 认为 PMUv3 解锁必须先查明 MT7981B 未公开的 GIC 中断号（Q1 阻塞）；且未说明 `mt7981` `ppe1` 硅片不确定性 | 核查 `drivers/perf/arm_pmu_platform.c:110-115`：**不填 `interrupts` 属性（`num_irqs==0`）即可直接启用全部 6 个硬件 PMUv3 计数模式（`perf stat`）**；另核查 `target/linux/mediatek/filogic/config-6.12` 与 `config/Config-kernel.in`：前者虽有 `CONFIG_ARM_PMUV3=y`，但因顶层未置 `CONFIG_KERNEL_PERF_EVENTS=y` 被构建系统覆盖关闭，且 `mt7981b` DTS 缺少 `pmu` 节点；另确认 MediaTek `mtk_hnat` 在单 GMAC 模式直接设 `ppe_num=1`，`ppe1` 在 AX3000T 永久 0 条目 | 直接源码核验消除了 Q1 对研究内核 `perf stat` 的阻塞，并定位了现网内核缺少 `perf_event_open` 的双层原因（顶层 Kconfig 覆盖 + DTS 缺节点） |
| **C7** | v2 推断现网默认关闭 `rx-gro-list`（`NETIF_F_GRO_FRAGLIST`），预测开启后下载 `CPU-s/GiB` 降 10–15% | **【实验批 1 实机修正】** 实机 `SIOCETHTOOL` 查明 OpenWrt 25.12.6 **已默认将全部网卡 `rx-gro-list` 置为 `active=1`**！ABBA 关闭它（`B_nolist`）反向证实现网已借此在下载省下 **+43% `CPU1 sirq`**（同速下 `raw s/GiB` +12.2%）；同时实测新发现**上传端** `phy1-ap0 rx-gro-list=0`（常规 paged GRO → `eth0` 硬件 TSO）在同速 ~290–300 Mbps 对照及后续同速 251–262 Mbps 组合 ABBA 中稳定节省 **−9%～−14% 上传数据面 `CPU-s/GiB`**（注：严禁跨不同吞吐档位直接比较 `s/GiB`），而下载端 `wan rx-gro=0` 仅微弱收益（`−0.5%～−4.5%`） | v2 仅看了主线 `netdev_features.h` 未直接查路由器运行态 feature 位；实测 ABBA 既验证了下载 `skb_copy_and_csum_bits` 机理，又揭示了上传硬件 TSO 优于 `732-05` 软循环的双向不对称规律 |
| **C8** | v2 预测 S2-M1（`IRQ 84→CPU1` + `eth0 rps=0`）可把下载 `IPI1` 砍掉 85–95% 且降 CPU/GiB 8–15%；S2-irq1 可降上传 CPU/GiB 5–10% | **【实验批 1 证伪 CPU 收益，发现拆核负收益与尾延迟规律】** 严格 DHCP 守卫 ABBA 实测：(1) **S2-M1 下载 `dp s/GiB` 反升 +10.9%（`20.35→22.55`，同速齐测）、`mt76-tx` 暴涨 +53%（`13.3%→20.4%`）、`IPI1` 仍留 `3,504/s`，上传吞吐同步跌落** `[事实]`；将 `mt76-tx` 暴涨归因于 ARMv8.0 LL/SC 下 `mac80211 local->fq.lock` 跨核自旋锁争抢与唤醒乒乓为 **`[推断]`**（尚无真机 PMU/lockstat 直接测量）；(2) **S2-irq1（仅 `IRQ 84→CPU1`）对 CPU/GiB 基本中性**，但 `IPI1` 降 13%–20%，且在饱和满载下将 LAN p95 压低 29%（DL: `14.3→10.2 ms`）与 44%（UL: `20.9→11.7 ms`，WAN p95 `32.6→19.7 ms`） `[事实]`；(3) 后续**同吞吐受控组合 ABBA**（`phy1 rx-gro-list=0` + `IRQ 84→CPU1`）证实两项正收益可无损叠加（UL `251–262 Mbps` 齐速下 `dp s/GiB` **−12.0%**、DL `350–389 Mbps` 齐速中性 + `IPI1 −18%`） `[事实]` | 直接推翻拆核收益预测并反证 `packet-steering.uc` 同核放置的合理性；同时严守“跨吞吐不直比 `s/GiB`、未直测微架构锁机理标 `[推断]`”的认识论纪律 |
| **C9** | v2.2 初版 S3c 补丁未在全部复位路径清零 `irq_masked` 且仅靠 DDR3 `DMA_DONE` 判空；初版 PMUv3 镜像采用 stock C 用户态且关闭 `CONFIG_ALL_KMODS` | **【v2.3 对抗自查修正】** (1) **S3c v2** 修复了 `dma_start`/`mac_reset_work`/`mac_restart`/`init_hardware` 复位后 `irq_masked=true` 永久中断失明与非一致性 AXI W1C vs DDR3 写缓冲竞态（改为同总线读 `rxq->regs->dma_idx`，现网 6 环已实证语义与满环哨兵不漏判），并在精确 stock ABI 下实现 `nm -u` 零新增符号；(2) **PMUv3 候选**改为基于官方 `config.buildinfo`（保留 `CONFIG_ALL_KMODS=y`，查明关闭它会静默删掉 `DEV_COREDUMP` 等 ~150 个内置 `=y` 选项）并装配在生产 v0.3.3 `native-eleven` 管线上，实现 **0 意外用户态差异、0 `=y` 删除、仅 3 行 AN8855 DTB `/pmu` 差异**，并实证 `PERF_EVENTS=y` 导致 `struct task_struct` 增大 +320 B（`thread` 偏移 `2288→2352`） | 代码与构建级对抗审计在触碰真机前提前拦截了两类高危内核隐患（复位失明/竞态与多变量混杂），确保后续所有真机实验均为干净的单变量对照 |
| **C10** | v2 拟用 S3a 无条件置位 `MT_WF_RFCR_DROP_OTHER_BEACON` 过滤 2.4G 邻区信标；且早期直观认为上传每 GiB 更贵主要因 `eth0 TX` 或软转发慢 | **【v2.4 源码与同吞吐实测修正】** (1) 核查 `mt7915/init.c:388` + `mac80211/rx.c:3444` + `hostapd/src/ap/ap_list.c:169` 证实无条件丢弃邻区信标会**破坏 HE BSS Color 碰撞检测与 2.4G OLBC ERP/HT 保护**，故将 S3a 重设计为 **1 s 开 / 15 s 周期硬件占空比过滤 + `FIF_BCN_PRBRESP_PROMISC` 扫描门控**（功能零回退）；(2) 同吞吐对齐（`DL 236M` vs `UL 242M`）逐跳单包归因证实 **`eth0 TX`（`4.70 µs/pkt`）反比 Wi-Fi TX（`10.93 µs/pkt`）便宜 2.3×**，上传每 GiB 更贵的真实成因是 **`napi/phy0-10` 5G RX（`5.51` vs `2.86 µs/pkt`，含 `mt76/dma.c:558` 无条件 1,728 B 非一致性 `dma_sync`）** + **3.4× `TASKLET` / 2.5× `IPI1`** + **外部包长短与服务器 9.5× 密集反向 ACK** | 防止 S3a 误伤 802.11ax/n 现网共存特性，并用同吞吐逐跳单包账本精准定位了下一代 `mt76` RX 缓存同步优化点（S3d） |
| **C11** | Phase B 初版报告将 B1/B2/B3 概括为「全程 `dmesg +0`」，并将 `±0.2%～±1.9%` 的短窗均值差写成方向性 CPU 增减（如「UL +0.4% / DL −1.9% 微弱正收益」） | **【2026-12-05 值守复核修正】** (1) **卸载期 `WARNING` 与 `Tainted: W` 精确归因**：`10:45:35–11:03:31` 9 次 `rmmod mt7915e` 每次触发 6 条 `WARNING`（`logread` 共 **54 条**，`pc=0xffffffc080751ce0`, `lr=0xffffffc080753034`），自首次卸载原厂 `/rom` `mt7915e.ko` 起即置位 `Tainted: [W]=WARN`（`tainted=4608`）；经反汇编 `stock-ref/mt76.ko`（`+0x1e54: bl page_pool_destroy`）与 `vmlinux`（`lr-pc=0x1354`, `x2=0x100`），精确定位为 **`net/core/dev.h:159` `WARN_ON(!test_bit(NAPI_STATE_SCHED, &napi->state))`**，根因为上游 `mt76/dma.c:1217-1224` `mt76_dma_cleanup()` 遍历 6 条 RX 队列调 `page_pool_destroy()` 前遗漏 `napi_disable(&dev->napi[i])`（原厂模块同样触发，仅测量窗口内 `dmesg +0`）；(2) **短窗噪声诚实边界**：B1/B2/B3 活跃窗口均为 `n=2+2`（B1 饱和 `n=1+1`）、单窗 `dt=11.2–12.3 s`，组内 `A1↔A2` 波动达 **2.9%–9.3%**，`±0.2%～±2.9%` 的 `dp s/GiB` 差值全部落入噪声，不再作方向性解读（否定裁决与高信噪比机理信号如 `TASKLET −59%`、`vc/s −36%` 保持不变） | 严格区分卸载期上游已知告警与运行期测量窗口稳定性，拒绝把小于组内波动的短窗均值差包装成方向性性能结论 |
| **C12** | 早期假定 10 项 L1 uTLB 可能是热数据面主要瓶颈之一、假定 `S2-M1` 在任意负载下均令 `mt76-tx` 暴涨 +53%、且未显式区分 `sysupgrade` 后的 `/overlay` 非等价性与 `wg0` 来源 | **【2026-12-05 Phase C PMUv3 硅片实测与跨刷机核查修正】** (1) **无中断 PMUv3 32 位回绕陷阱**：发现单次 `sleep(10)` 在 `PERF_PMU_CAP_NO_INTERRUPT` 下会使超 `2^32` cycles 的系统级计数静默回绕，已为 `a53-pmu-stat-v2` 加入 250 ms 轮询 `read()` 彻底修复；(2) **uTLB 证伪**：真机实测 `iTLB 0.06–0.31 / kInst`、`dTLB 0.28–0.93 / kInst`（`<2%` 周期），真正主瓶颈是 `LD_DEP_STALL`（`25%–48%`）与 `IC_DEP_STALL`（`14%–39%`，跨流水级可重叠、不可相加）；(3) **`S2-M1` 硬件机理与负载边界**：PMUv3 实证 `mt76-tx` `EXT_SNOOP` 暴涨 **`4.04×`**（`0.49→1.98/kInst`），但在未饱和齐速 410M 下总周期中性（`18.35 vs 18.37`），说明批 1 `+53%` 属高突发/近饱和锁争抢体制；(4) **`sysupgrade` 用户态非等价与 `wg0` 结论**：`sysupgrade` 清空 `/overlay` 包（已补装 `ethtool`/`ip-full`/`wireguard-tools` 与 8 个同 ABI `wg0` kmod）及仓库外 `/usr/sbin/netmon.sh`；经设备上实查 `/etc/config/*`，`/etc/config/network` 无任何开机创建 `wg0` 的配置，仅 `/etc/config/firewall` wan zone 残留 `list device 'wg0'`，旧 v0.3.3 上的 `wg0` 属此前 WARP 实验（`/usr/sbin/v4-failover`）的运行时残留，仅因 42 天未重启才留存，**不属于需要恢复的功能**（firewall 中 `list device 'wg0'` 留否由用户决定，未作改动） | 真机硅片硬件计数器直接校准微架构认知边界，并如实记录跨刷机用户态基线变化与旧 `wg0` 运行时残留性质 |
| **C13** | 2026-10-18 报告、v2 知识库及 PR #7 均将 HFO+WED 满载下 `LAN_TCP p95` 暴涨至 `69–104 ms` 归因于「下行 WED WA RED 水线（`3840/2304`）与 4,096 token 池导致 55–92 ms 下行队列积压」；另 S4 初测单次 `C2 (ct256k+WMM_VO)` 曾跑出 `820 RPM` 高于 `SFO 578 RPM` | **【2026-12-05 Phase S4 硅片全套实测 + 四路隔离 + ABBA 复测推翻】** (1) **因果方向完全相反且通过排除法锁定空口 EDCA 争抢**：`594 Mbps` 满卸载下 `nft log` 微秒时间戳实证下行 `SYN-ACK→ACK` 恒为 `4.8–13.3 ms`、`57–681 ms` 100% 发生在上行 `SYN` 腿 `[事实-已实测]`；随后的四路隔离（`HFO=0 @579M` vs `HFO=1 @460–527M`）同时排除路由器 `WO` RRO 重排（`HFO=1` 下 `RRO_ENQ` 仅 **`0.08%–0.09%`**，比零尖峰 `HFO=0` 的 `0.87%` 低 10×）与 macOS `en0` `FQ_CODEL` 软队列（`BK peak_q=0`, `BE peak_q=1`, `fc=0, stalls=0`），并实证路由器收到全 `TOS=0x00` 时延迟仍严格按 STA 侧 802.11 WMM EDCA 优先级分层（**无大象流、空队列的 `TID 1 AC_BK` 表现反而比 `AC_BE` 更差**：`TCP_BK max=55–64 ms`、`PING_BK p95=34–36 ms`，而 `AC_VI/VO` 恒 `7–10 ms`；默认 `ping` 在 macOS 走高优队列 `5.5 ms`） `[事实-已实测]`；据此归因为 **`[推断-排除法]` Mac Wi-Fi 网卡硬件 `AC_BE/AC_BK` 发送环在半双工信道上遭遇 TXOP 饥饿**（无法直接读取 Mac 网卡硬件 TX ring，空队列 `AC_BK` 劣化于 `AC_BE` 是空口 EDCA 争抢的强支撑证据；后续 EDCA ABBA 进一步将其拆解为两个独立物理分量，见 **C14**）；(2) **下行水线与 token 缩容证伪**：100% 卸载下 `PR #7 RED`、`ct256k`、`QDMA SCH2` 均未压低 `TCP_BE p95`（`49–94 ms`）；`wed_tx_tokens=512` 触发 `vld=rsv=4` 死锁（`0.2M`），`2048` 因 WA 固件硬依赖 `token_start=4096` 塌陷至 `77–86M`；(3) **`networkQuality` ABBA 复测（`n=4 vs 4 vs 3`）证伪 `C2` 胜出**：`C2` 中位 `721.5 RPM`（`624–1183`, `raw 5.68 s/GiB`）系单次边缘波动噪声；原厂 `HFO stock`（`n=3`, `[749, 1025, 1179]`, 均 `984`, `HTTP_loaded 655 RPM`, `raw 2.04 s/GiB`）与 `SFO`（`[330–1135]`, 同 Idle `A1` 均 `1,056`, `raw 14.02 s/GiB`）区间重叠，严格表述为 **RPM 不比 SFO 差，CPU 降 85%**；(4) **同步证妥的正向硬件事实**：MT7981B 原生 Linux 6.12 确支持 `PPE→QDMA(SCH2, qid=12)→WDMA0`（`ib2=0x00fa910c`, `FQ_EMPTY==0`）且 `WED=Y` 支持安全在线 `rmmod` 解绑（死手 9 s 自动回退实跑通过） | 用微秒级三腿时间戳 + 四路队列/RRO 隔离推翻下行队列与 `WO` RRO（460M 轻载下）假说，以排除法提出半双工空口 EDCA 争抢假说，并以对称 ABBA 剔除了 `networkQuality` 单次边缘波动噪声 |
| **C14** | C13 阶段假定 `HFO+WED` 满载下 `TCP_BE` 与 `TCP_BK` 上行尖峰共享单一根因（纯半双工空口 EDCA TXOP 饥饿），且未核对 `country DE` ETSI 法规域对信标 `wmm_ac_be_*` 的硬钳位 | **【2026-12-05 802.11 WMM EDCA 硅片/信标读回 + 5 组正式对称 ABBA（`n=3–4`）+ 满载微秒级三腿切分修正】** (1) **硬件与信标读回实证**：MT7981B 5 GHz 硅片 `WF_ARB 0x820f30d4=0x04060403` 与 `WF_TMAC 0x820f425c=0x003f0000`（OpenWrt 默认 `tx_queue_data2_burst=2.0`）确可被 `NL80211_CMD_SET_WIPHY` 按位实时改写且 `WED=Y` 卸载帧严格遵循；而路径 2 `wmm_ac_be_{aifs,cwmin,cwmax}` 在 `country DE`（`wmmrule=ETSI`）下被 `hostapd` `wmm_set_regulatory_limit()` 静默钳位于 `3/4/10`，仅 `txop_limit`（最大 `187` = 6 ms）真实写入信标（`DUMP_BEACON` 实读证实） `[事实-已实测]`；(2) **单因素空口 EDCA 假说被双分量拆解修正**：路径 1 `P1l`（`AIFS=4, CW=31/255, TXOP=0`, `n=4 vs 4`）彻底清零空口 `TCP_BK (TID 1)` 饥饿（饱和 `34.9→11.4 ms`, `0` 尖峰；410M `19.4→8.5 ms`, `0` 尖峰；`UL_SYN max 53.8→10.2 ms`；路由器 CPU 再降 −21%～−26%；`networkQuality` UL `+18.9%`），证明空口 EDCA 分量真实存在且可治愈；**但同窗内 `TCP_BE (TID 0)` 依然出现持续 ~1.8 s、稳定钉在 `81.4–87.8 ms` 的上行 `UL_SYN` 平台**（饱和 `p95 55.2 ms`、`410M max 398 ms`），同时 570M 满载下 `WED_RROQM_FDBK_ENQ_MIB` 跃升至 `8,631–11,016`（`4.4%–6.3%`，远高于 C13 460M 时的 `0.08%`） `[事实-已实测]`；路径 2 `P2b`（`txop=187`, `n=3 vs 3`）对 `TCP_BK`/`TCP_BE` 均无有效改善。残余 `TID 0` `~80–90 ms` 平台归因于 `WO` RRO `TID 0` BA 窗口老化重排或 Mac 网卡固件 `TID 0` 硬件发送环排队为 **`[推断]`**（**随后在 C15 被实验彻底证伪并定位真因！**） | 仅靠空口 EDCA 参数（路径 1 与路径 2）无法在 `HFO+WED` 下将 `TCP_BE p95` 压回 SFO 水平（`<33 ms`），证实高载 `HFO+WED` 下存在独立于空口 EDCA 的 `TID 0` 专属延迟分量；该分量的真因与修复见 **C15** |
| **C15** | C14 将残余 `TID 0` `~81–99 ms` 上行平台归因于 `WO` RRO `ba_timeout_monitor`（`mt7981_wo.bin` 硬编码 `100 ms` 老化重排）或 Mac 网卡固件 `TID 0` 发送环排队 `[推断]` | **【2026-12-05 七项判别实验证伪两项旧推断并 100% 锁定上游 `mt76` A-MSDU 孤儿滞留缺陷 + 12 行修复完胜】** (1) **两项旧推断双双证伪 `[事实-已证伪]`**：① **20× `WO` 固件超时因果扫描**（纯内存 `/tmp/fw` 仅修改 `mt7981_wo.bin` ILM `0x01bdb`/`0x01dcb` 的 2 字节超时并经 `dmesg` 不可伪造 `trailer->fw_ver` 读回核验：`10ms/5ms` `DEV_T10_05` → `20ms` `DEV_T020` → `100ms` 原厂 → `200ms` `DEV_T200`）下稳态 `TCP_BE max` 纹丝不动（`95.6 / 99.6 / 96.4 / 91.5 ms`），**100% 证伪 `WO ba_timeout_monitor`**；② `WED=N + SFO + P1l` 对照（`655.3M`：`BE p95=14.1, max=30.3 ms, >60ms=0`）与 `WED=Y + SFO + P1l` 对照（`0/6 PPE`, `650.1M`：`BE p95=9.9–11.4, max=17.2–17.9 ms, >30ms=0`）同步**100% 证伪 Mac 网卡固件与纯 `WED RRO`**；(2) **精确因果链与真因锁定 `[事实-已实测 + 源码核验]`**：① **TID 迁移实验**：将下载流上行 TCP ACK 在 `BE(TID 0)→BK(TID 2)→VI(TID 4)` 间迁移，尖峰 1:1 跟随转移（`96.6 / 90.9 / 96.6 ms`）；② **2×2 因子与 `Q2H` 速率定律**：仅当 `WED=Y` 且 **100% 大象流进 `PPE (Q2N)`** 致 `Q2H(1)` 极稀疏时复现，且滞留上限严格等于 `Q2H(1)` 下一帧到达间隔（`BE_ONLY_250ms` 恶化至 **`p95 608–874 ms / max 1,012 ms`**；加跨 TID `BK` 发往 `192.168.1.1` 的 `Q2H` 包按 `20/50/150 pps` 精确将 `max` 锁死在 `53.4 / 30.6–32.1 / 22.7 ms`，而同等 `50 pps` 经 `PPE (Q2N)` 无效仍卡 `1,008 ms`！）；③ **`/dev/kmsg` 时钟对齐硬件环追踪**：抓获 `sport=64197`（`RTT=685.1 ms`）于 `15007.130` 进 `WED_RING_RX_DATA(1)` 并在 `15007.140` 立即被 `mt76_dma_rx_process()` 取空（`rc=511→512, rx_pend=0`），却延迟 **`667 ms`** 至 `15007.8066` 下一帧 `Q2H` 到达时才进入 `nft input`！④ **精确源码根因（`mt76/mac80211.c:928-949` `mt76_rx_release_burst`）**：当客户端把「非 PPE 探针（`first_amsdu=1, last_amsdu=0`）」与「PPE 卸载的 TCP ACK（`last_amsdu=1`）」聚合成同一 802.11 A-MSDU，WMAC 拆分子帧后 `WED RTQM` 将 `last_amsdu` 截走送 `PPE (Q2N)`、仅将 `first_amsdu` 送主机 `Q2H`；`mt76_rx_release_burst()` 把无 `last_amsdu` 的孤儿子帧挂在 `phy->rx_amsdu[q].head` 死等，且 NAPI 结束时从不刷新（而其唯一服务对象 `mt76_rx_aggr_reorder()` 在 `WED=Y` 下于 `mac80211.c:1572` 已被跳过！）；(3) **12 行修复验证 `[事实-已实测]`**：在 `mt76_rx_poll_complete()` 中当 `WED/NPU` 激活时刷新非空 `phy->rx_amsdu[q].head`（保留同批 A-MSDU 的 CVE-2020-24588 `rfc1042_header` 校验），`BE_ONLY_250ms` `max` 从 `1,012 ms` 暴降至 **`10.3 ms`（100×）**，正式对称 ABBA F1（饱和 `n=4 vs 4`）与 F2（齐速 `410M n=3 vs 3`）实测 `mt76-fix + P1l` `TCP_BE p95` **`7.3 / 10.9 ms`（`0` >30ms）**、`TCP_BK p95` **`8.3 / 12.0 ms`**、`CPU` **`4.32 / 2.70 s/GiB`（−76.4% / −86.5% vs SFO）**（甚至仅 `mt76-fix + 原厂 EDCA` 亦达 `BE 9.9 / 16.3 ms`） | 用 20× 固件扫描、2×2 因子、`Q2H` 间隔定律与毫秒级硬件环取证闭环根除上游 `mt76` 真实驱动缺陷，彻底打破 MT7981B 上「硬件卸载必然牺牲尾延迟」的历史魔咒 |
| **C16** | §3.1、S5a 及 `RESEARCH_LOG_20261208.md` §6/§8 把 `netifd` 子进程与 `packet_steering reload` 归因于 IPv4 每 30 s 续租 | **【2026-12-13 v0.4.1 逐事件追踪推翻】** 400 s 内 IPv4 续租 13 次，引出 `packet_steering` **0** 次；IPv6 RA 触发 `dhcpv6.script` 42 次，其中 4 次因前缀到期时间取整差 1 s 产生接口更新，正好对应 4 次 `packet_steering`（每次约 150 ms） `[事实-已实测]`。`network.wan6.ra_holdoff=60` 把 `odhcp6c` 与 PID 1 已回收子进程之和从跨批次中位 9.475 降到 0.915 CPU-ms/s（代理量，含少量无关进程），已长期启用。v0.3.3 时期没有逐事件追踪，42.2 天账本的总数仍有效，各类占比里的触发原因不能确认 | 见[实机结果](../../reviews/ax3000t-field/RESULTS.md)。S5a 结案 |

---

## 5. 知识库维护与更新规约

1. **实验闭环回写**：每当 [optimization-opportunities.md](optimization-opportunities.md) 中的 `[待验证]` 方案在 AX3000T 上完成受控实验，应将结果（附原始数据或 commit 哈希）回写为 `[事实]`，无论正结果还是空结果/负结果均完整保留。
2. **勘误可追溯**：未来发现任何结论错误时，直接在正文更正，并在本文第 4 节追加条目，记录原结论、新事实及推翻依据。
3. **版本升级复核**：升级 OpenWrt 基线、Linux 内核、`mt76`、Rust 工具链或切换部署配置时，须复核本文第 1 节与对应子文档中的源码行号及实机快照。
4. **严格遵守研究与安全红线**：所有性能实验须遵循 [RESEARCH_GUIDANCE_FROM_FABLE.md](../../RESEARCH_GUIDANCE_FROM_FABLE.md) 的成本模型；路由器默认只读，任何改动设备状态的实验均需提前说明并获用户单独确认；任何涉及内核、设备树或闪存刷写的改动须严格通过 [RUNBOOK_AX3000T_RECOVERY.md](../../RUNBOOK_AX3000T_RECOVERY.md) 恢复门禁。
