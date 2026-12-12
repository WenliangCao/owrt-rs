# Cortex-A53 `r0p4` 微架构、指令集、硅片勘误与代码生成

返回总览：[MT7981B 知识库索引](README.md)

本文聚焦 MT7981B 主处理器子系统——双核 **ARM Cortex-A53 `r0p4` @ 1.300 GHz**——从硬件寄存器、微架构流水线、缓存/TLB、指令集扩展到内核与用户态（C / musl / mbedTLS / Dropbear / 11 个 Rust 组件）的实际机器码审计，揭示哪些指令级与微架构因素真正决定性能，哪些则是误判。

---

## 1. 处理器硬件身份与硅片勘误核验 `[事实]`

通过本机 `/sys/devices/system/cpu/cpu0/regs/identification/` 与 `/proc/cpuinfo` 直接读取：

| 寄存器 / 字段 | 实机值 | 精确解码与工程意义 |
|---|---|---|
| `MIDR_EL1` | `0x00000000410fd034` | Implementer `0x41` (ARM)、Variant `0x0`、Part `0xd03` (Cortex-A53)、Revision `4` → **Cortex-A53 `r0p4`** |
| `REVIDR_EL1` | `0x0000000000000380` | `0b11_1000_0000` = `BIT(7) \| BIT(8) \| BIT(9)` |
| CPU Features (`AT_HWCAP`) | `fp asimd evtstrm aes pmull sha1 sha2 crc32 cpuid` | **ARMv8.0-A + 完整 Crypto Extension + CRC32**；支持 32-bit EL0 (`dmesg`) |
| 系统内存与总线 | **256 MiB DDR3（16-bit）** | OpenWrt 25.12.6 `arm-trusted-firmware-mediatek/Makefile` 为 MT7981 提供默认 **2133 MT/s**（`mt7981-spim-nand-ddr3`）与 **1866 MT/s**（`DDR3_FREQ_1866=1`）两档配置（本机使用小米原厂 BL2，具体档位未通过寄存器直接读出 `[待验证]`）；理论带宽约 **3.73–4.27 GB/s**，CPU/FE/WMAC/DMA 共享 |
| 通用计时器 | `13.00 MHz` (`BogoMIPS: 26.00`) | 56-bit `cntvct_el0`，分辨率 **76.92 ns**，EL0 用户态零 syscall 直读 |
| 频率与电源状态 | `armpll = 1.300 GHz`；无 `cpufreq`、无 `cpuidle` | 固定满频运行；空闲仅执行 `WFI`，**无深度睡眠唤醒延迟** |

### 1.1 Cortex-A53 硅片勘误与 Erratum 843419 实机证伪 `[事实]`

Cortex-A53 `r0p4` 在早期文档中常被标记为受 **ARM Erratum 843419**（4 KiB 页末 `0xff8`/`0xffc` 的 `ADRP` 后跟特定访存指令可能算错基址）影响，OpenWrt 的 `target/linux/mediatek/filogic/config-6.12` 也静态打开了 `CONFIG_ARM64_ERRATUM_843419=y`。

但结合本机实测与精确 Linux 6.12.112 源码 `arch/arm64/kernel/cpu_errata.c:357-363`：
```c
/* Cortex-A53 r0p[01234] */
ERRATA_MIDR_REV_RANGE(MIDR_CORTEX_A53, 0, 0, 4),
MIDR_FIXED(0x4, BIT(8)),
```
- 本机 **`REVIDR_EL1 = 0x380`，其 `BIT(8)` 为 1**；且 `dmesg` 启动日志中**并未**触发 `CPU features: detected: ARM erratum 843419`！
- **结论 `[事实]`**：MediaTek 在 MT7981B 的 Cortex-A53 `r0p4` 硅片中已集成 ARM 对 Erratum 843419 的硬件 ECO 修复。因此：
  1. 现有 Rust 与 OpenWrt 用户态二进制未显式传 `--fix-cortex-a53-843419` **不构成硬件正确性隐患**（注：对 6 个线上二进制扫描也仅见零散页末 `ADRP`，无需为此插入 veneer 膨胀代码体积）。
  2. 面向专用 MT7981B 内核时，无需为 843419 支付内核/模块静态 veneer 体积开销。
- **其他勘误 `[事实]`**：
  - `819472 / 824069 / 826319 / 827319` 仅影响 `r0p0–r0p2`，本机 `r0p4` 不受影响。
  - `845719` 仅影响 32-bit compat EL0 读 `CONTEXTIDR`，本系统全 64-bit 用户态不触发。
  - **侧信道漏洞**（`/sys/devices/system/cpu/vulnerabilities/*`）：因为 Cortex-A53 为顺序发射核，**`meltdown`、`spectre_v2`、`spec_store_bypass`、`retbleed` 等全部为 `Not affected`**，且 `KPTI` 已由内核配置关闭；仅有 `spectre_v1: Mitigation: __user pointer sanitization`。

---

## 2. Cortex-A53 微架构深度剖析 `[事实 + 推断]`

ARM 未公开发布 Cortex-A53 的官方 Software Optimization Guide，下表综合 ARM Cortex-A53 TRM、Linux 内核架构探测与学界微基准测定结果（并标明与本机实测数据的对应关系）：

### 2.1 流水线与执行单元

| 结构 | 规格 / 行为 | 对代码与调度的决定性约束 |
|---|---|---|
| 发射宽度与顺序性 | **8 级、顺序发射、受限对称双发射（in-order partial dual-issue）** | **无法用乱序执行掩盖缓存缺失或长延迟依赖链**；一旦读缺失或真数据依赖未拉开，整个流水线直接停顿 |
| 双发射规则 | 多数简单整数 ALU/逻辑/分支指令可成对发射；加载/存储与独立 ALU 可双发；宽 128-bit NEON (`q` 寄存器) 或重型多寄存器 `ld1/st1` 易占满双发射槽或需多周期发射 | 顺序核极度依赖指令交错（interleaving）与循环展开来填满 2–4 周期延迟槽；两个独立 64-bit (`d`) 通道比单一长链更容易双发 |
| 负载使用延迟（Load-Use） | L1D 命中约 **3 周期**；L2 命中约 **15 周期**；DDR3 缺失约 **几十至上百周期** `[事实/文献]` | 指针追逐链（如 `Vec<Arc<HashMap<Arc<[u8]>, ...>>>`）的每跳延迟完全串行暴露，无法重叠 |
| 分支预测 | **256 项 BTB**（BTAC）、3,072 项模式历史表（PHT）、**8 项返回地址栈（RAS）** | 深调用栈（>8 层）与大型分派函数会快速溢出 RAS 与 BTB，冷态下大量 `Result`/`Option` 边界检查分支代价显著 |
| 原子操作 | **无 ARMv8.1 LSE**（无 `ldadd`/`cas`/`swp`），全部退化为 **LL/SC**（`ldaxr`/`stlxr` 循环） | 高竞争原子计数/自旋锁会引发 cacheline 乒乓与 `stlxr` 失败重试；应优先采用 per-CPU 或无锁/单线程所有权设计 |

### 2.2 缓存与 TLB 几何

| 层级 | 容量 / 组织 | 关键特性与本机实测关联 |
|---|---|---|
| L1 指令缓存（L1I） | **32 KiB / 核**，2-way（VIPT），64 B 行（仅 **512 行**） | 极小！一次请求若横跨十余个未聚类函数（如早期 `dnsmasq-rs` 路径总和 >80 KiB），单次冷启动即可填满或冲刷大半个 L1I |
| L1 数据缓存（L1D） | **32 KiB / 核**，4-way（PIPT），64 B 行（仅 **512 行**），支持写流式无分配模式（write-streaming） | 任何跨核 RPS 转发都会把 `skb` + 报文头从一核 L1D 经 L2 搬到另一核 L1D |
| L2 统一缓存 | **256 KiB（双核共享）**，16-way，64 B 行（仅 **4,096 行**） | 双核、内核网络栈、Wi-Fi/以太网 NAPI、`hostapd` 与后台脚本**共享这 256 KiB**；任何周期性背景噪声（如每 5 s fork 20 进程或 88 Hz `hostapd` 唤醒）都在持续驱逐热工作集 |
| L1 微 TLB（uTLB） | **10 项 I-uTLB + 10 项 D-uTLB**（4 KiB 页，全相联），缺失到 L2 TLB 约 2 周期 | 4 KiB 页下 **10 项 uTLB 仅覆盖 40 KiB 代码 / 40 KiB 数据**！热代码跨超过 10 个 4 KiB 页即触发 uTLB 抖动 |
| L2 主 TLB | **512 项（4-way）**（4 KiB 页覆盖 2 MiB） | 本机内核配置 `CONFIG_ARM64_VA_BITS=39`（3 级页表而非 4 级），**每次 L2 TLB 缺失少走 1 级 DDR 页表遍历** `[事实]` |

### 2.3 ARMv8 Crypto Extension 与 CRC32 指令特性 `[事实]`

本机硅片同时具备 **NEON (ASIMD)**、**AES/PMULL**、**SHA1/SHA256** 与 **CRC32**：

| 指令族 | 核心指令 | 典型延迟 / 吞吐（Cortex-A53） | 微架构利用要点 |
|---|---|---|---|
| AES | `aese`, `aesd`, `aesmc`, `aesimc` | 延迟 ~2–3 周期，吞吐 1/周期 | `aese` + `aesmc` 融合对在单块链上会因顺序依赖停顿；必须 2–4 块并行交错（如 CTR/GCM 多块展开）才能跑满吞吐 |
| 多项式乘（GHASH） | `pmull`, `pmull2` | 延迟 ~2–3 周期，吞吐 1/周期 | 硬件加速 AES-GCM 的 $GF(2^{128})$ 认证，较纯查表实现提速一个数量级且天然抗缓存时序侧信道 |
| SHA-1 / SHA-256 | `sha256h`, `sha256h2`, `sha256su0/1` | 延迟 ~2–4 周期，吞吐 1/周期 | 对单个 SHA-256 流仍可与消息调度（`su0/su1`）交错，吞吐远超标量 C 实现（典型 4–8×） |
| CRC32 / CRC32C | `crc32b/h/w/x`, `crc32cb/ch/cw/cx` | 单指令处理 8 字节（64-bit `x` 变体），延迟 ~2 周期 | 较 1-byte 或 4-table 查表实现无需任何 L1D 查找表（省去 1–4 KiB 缓存占用！），吞吐提升 4–10× |

---

## 3. 内核态 ARMv8.0 架构税与调度模型 `[事实]`

从 OpenWrt 25.12.6 `config-6.12` 与本机 `dmesg` 核实，Linux 6.12.112 在本机运行于以下架构配置：

1. **`CONFIG_ARM64_SW_TTBR0_PAN=y`（软件模拟 PAN）**：
   - `dmesg` 实证：`CPU features: emulated: Privileged Access Never (PAN) using TTBR0_EL1 switching`。
   - **机理**：Cortex-A53 为 ARMv8.0-A，缺乏 ARMv8.1 硬件 `PSTATE.PAN`。内核启用软件 PAN 后，每次 EL0→EL1 入口（系统调用、中断）将 `TTBR0_EL1` 切换为保留空页表（ASID 0）并执行 `ISB` 刷新流水线；每次 `copy_from_user` / `copy_to_user` / `get_user` / `put_user` 前后都要再做一次 `msr ttbr0_el1` + `isb` 切回再切出。
   - **代价 `[推断]`**：在 8 级顺序核上，每次 `ISB` 清空整条流水线（约 10–20 周期），叠加 `recvmsg`/`sendmsg`/`ppoll`/`read`/`write` 高频小系统调用（如 `dnsmasq`、`ubusd`、`logd`、`hostapd`），构成不可忽视的“系统调用固定地板”。（安全边界：这是防止内核误解引用用户态指针的缓解措施，**不可盲目在生产关闭**，仅在诊断时需知悉其存在。）
2. **`CONFIG_HZ=100` + `CONFIG_PREEMPT_NONE=y` + `CONFIG_NO_HZ_IDLE=y`**：
   - 10 ms 粗糙 tick（正是历史上 `/proc/PID/stat` 只能分辨 2 µs/op 导致多轮误判的根源，见 [RESEARCH_GUIDANCE_FROM_FABLE.md](../../RESEARCH_GUIDANCE_FROM_FABLE.md)）。
   - 非抢占式内核（`PREEMPT_NONE`）：偏向吞吐、减少上下文切换开销，但长耗时内核临界路径（例如 256 KiB SquashFS XZ 解压、大规则集 `nft` 提交）在未显式 `cond_resched()` 前可能阻塞交互任务调度。
3. **内核硬件加密与 CRC32 的实际接线状态 `[事实]`**：
   - **已启用且内置**：`aes-ce`（CBC/CTR/XTS/CCM/GCM/CMAC）、`ghash-ce`（集成于 `gcm-aes-ce`）、`sha256-ce`、`sha1-ce`、`chacha_neon`、`poly1305_neon`（后两者服务于 WireGuard）。
   - **隐蔽事实——内核 `crc32c` 其实已走硬件指令**：虽然 `/proc/crypto` 显示 `crc32c-generic`（priority 100），但核查 Linux 6.12.112 `arch/arm64/lib/Makefile` 与 `crypto/crc32c_generic.c` 证实：`__crc32c_le()` 通过启动期 `alternatives` 补丁（`dmesg: detected: CRC32 instructions`）直接执行 `arch/arm64/lib/crc32.S` 中的硬件 `crc32cx` 指令！
   - **隐蔽缺陷——`safexcel-crc32` 优先级倒挂**：`crypto_safexcel` 注册的 `safexcel-crc32` 优先级为 **300**，高于内核内置 `crc32-generic`（100）和 `sha256-ce`（200）；详见 [hardware-engines-and-datapath.md §6](hardware-engines-and-datapath.md#6-inside-secure-safexcel-eip-97b-密码引擎与-armv8-ce-对比-事实)。
   - **冗余内置代码**：`CONFIG_CRYPTO_SM4_ARM64_CE_{BLK,CCM,GCM}=y` 被静态编入 `vmlinux`（9.5 MiB 内核代码的一部分），本设备无 SM4 消费者。

---

## 4. 实时用户态二进制 ISA 与库函数审计 `[事实]`

直接从运行中的 AX3000T 提取可执行段（`PT_LOAD R E`）并在 `oracle` 上用 `objdump -D -b binary -m aarch64` 反汇编统计（注意：OpenWrt 经 `sstrip` 剥离了节头，统计含合并在 RX 段尾部的只读常量，因此对关键指令如 AES/PMULL/SHA256 均已逐条核对上下文真伪）：

| 二进制 / 共享库 | 大小 / RX 段 | 编译器与目标标志 | NEON | AES-CE | PMULL | SHA-CE | CRC32 | 审计结论 |
|---|---:|---|:---:|:---:|:---:|:---:|:---:|---|
| `/usr/sbin/uhttpd` (Rust) | 1.62 MB / 1.58 MB | Rust `aarch64-musl` (`ring` 汇编) | **实装** (8800) | **实装** (728) | **实装** (129) | **实装** (203) | 0 | `rustls+ring` 通过运行时 `getauxval` 充分启用全部 ARMv8-CE |
| `/usr/lib/libmbedcrypto.so.3.6.7` | 463 KB / 444 KB | OpenWrt GCC 14.3 `-mcpu=cortex-a53` | 实装 (867) | **实装** (57) | **实装** (7) | **缺失** (0 真实) | **0** | `MBEDTLS_AESCE_C` 生效（已核实 `aesd/aesimc/pmull2` 代码），但 **`SHA256_USE_ARMV8_A_CRYPTO_IF_PRESENT` 未开启** |
| `/usr/sbin/wpad` (`hostapd`/`wpa_s`) | 1.09 MB / 1.06 MB | OpenWrt GCC 14.3，链 `libmbedcrypto` | 实装 (2475) | 经 mbedtls | 经 mbedtls | **缺失** | **0** | WPA3-SAE / EAP / 802.11r 的 SHA-256 走软件路径 |
| `/usr/sbin/dropbear` (SSH) | 214 KB / 205 KB | OpenWrt GCC 14.3（LibTomCrypt） | 少量 (426) | **0** | **0** | **0** | **0** | AES / SHA / ChaCha20 全为纯 C 标量实现 |
| `/lib/libc.so` (musl 1.2.5) | 591 KB / 549 KB | OpenWrt GCC 14.3 | 实装 (1311) | 0 | 0 | 0 | **0** | **仅 `memcpy.S` / `memset.S` 为手写汇编**；`memcmp` 为单字节循环（见下） |
| 其余 10 个 Rust 二进制（`dnsmasq`/`ubusd`/`netifd`/`fw4` 等） | 463 KB – 2.32 MB | Rust 通用 `aarch64-musl`（无 `target-cpu`） | 实装 | **0** | **0** | **0** | **0** | 仅启用基线 `neon`；静态链接 musl 1.2.5 |

### 4.1 关键发现一：musl 1.2.5 AArch64 字符串与内存比较短板 `[事实]`

核验上游 musl `v1.2.5` `src/string/aarch64/`，全目录**仅有 `memcpy.S` 和 `memset.S` 两个汇编文件**；`memcmp` 的真实源码（`src/string/memcmp.c`）为：
```c
int memcmp(const void *vl, const void *vr, size_t n)
{
    const unsigned char *l=vl, *r=vr;
    for (; n && *l == *r; n--, l++, r++);
    return n ? *l-*r : 0;
}
```
- **影响面 `[事实 + 推断]`**：
  - `memcmp` 逐字节比较（无 8 字节 SWAR、无 16 字节 NEON `cmeq`），在顺序核 Cortex-A53 上每字节约 3–4 周期（若不展开）。`strlen` 使用了 8 字节 SWAR，但 `memchr`/`strcmp`/`memmove` 同样无 AArch64 NEON 汇编。
  - 不仅动态链接 `/lib/libc.so` 的 C 程序受影响，**静态链接 `aarch64-unknown-linux-musl` 的 11 个 Rust 二进制**在 `[u8]::cmp` / 非内联 `[u8]::eq` 调用 `memcmp`/`bcmp` 时也会落入该标量循环（除非使用内置 SIMD 的 crate 如 `memchr` 或短长度被 LLVM 内联展开）。

### 4.1.1 补充发现：`musl` `mallocng` 释放回退（`MADV_FREE`/`munmap`）放大 `libnl-tiny` 缺页 `[事实]`

第二阶段审计查明 `hostapd`（PID 1930）在 `VmSize=4,132 KiB / VmRSS=3,480 KiB` 长期恒定的情况下，却累计产生了 **4,730 万次次缺页（`minflt`，恒定 ~10.5 次/秒）**，而同一 `wpad` 二进制的 `wpa_supplicant` 仅 443 次。精确核对两份上游源码定位完整机理：
1. **`libnl-tiny/nl.c:410-413`**：每次 `nl_recv()` 接收 netlink 事件时均执行 `page_size = getpagesize() * 4`（**16 KiB**）并调用 `calloc(1, 16384)`，处理完一条 ~100–300 B 的管理帧后立即 `free(*buf)`。
2. **`musl v1.2.5` `src/malloc/mallocng/free.c:121-150`**：当 ≥16 KiB 级别槽组被释放清空时，`nontrivial_free` 触发 `madvise(base, len, MADV_FREE)` 或 `munmap(mi.base, mi.len)`。
3. **软硬件交互后果**：在 4K 页、10 项 D-uTLB 且开启 `SW_TTBR0_PAN` 的 Cortex-A53 上，高频短暂 `calloc(16 KiB) + free` 持续引发 `mmap`/`munmap` 系统调用、TLB 失效与重新零填充次缺页（`minflt`），直接推高 `hostapd` 内核态时间（50% CPU 耗在 `sys`）。复用单缓冲或改用 `MSG_PEEK | MSG_TRUNC` 小缓冲即可根治。

### 4.2 关键发现二：为什么 `-C target-cpu=cortex-a53` 在历史上反而变慢？`[事实 + 推断]`

仓库历史记录了两个看似矛盾的实测现象：
- [决策 0017](../../decisions/0017-release-profile-opt3-static.md)：`uci-rs` 加上 `-C target-cpu=cortex-a53` 后，全量 export 从 `5.3 ms` 变慢到 `5.6 ms`（+5.7%，整体略慢 ~3%）。
- [dnsmasq 旁观专家诊断](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/dnsmasq/PERF_EXPERT_REVIEW_20261016.md)：`dnsmasq-rs` 加上 `-C target-cpu=cortex-a53` 后，`.text` 体积膨胀 **+8.7%**。

通过 `rustc --print cfg` 与 Cortex-A53 微架构综合分析，**机理清晰浮现 `[事实 + 推断]`**：
1. **默认目标 vs `cortex-a53`**：默认 `aarch64-unknown-linux-musl` 仅开启 `neon`；`-C target-cpu=cortex-a53` 同时做两件事：
   - (a) 启用硬件指令特性：`aes`、`crc`、`sha2`、`pmuv3`；
   - (b) 切换至 LLVM `AArch64SchedA53` 调度与对齐策略（包括更激进的指令重排、循环/函数对齐填充以迎合 A53 取指边界）。
2. **冷缓存体制 vs 热循环体制的根本冲突**：
   - 在 `dnsmasq`（200 qps = 每 5 ms 一次冷唤醒，oracle 实测 IPC `0.44` 对饱和态 `1.57`）或短命 CLI `uci`（总耗时 5 ms）中，**主导成本是 32 KiB L1I 缺失、10 项 I-uTLB 缺失与 SquashFS 缺页**，而不是热循环内的双发射效率！
   - `-C target-cpu=cortex-a53` 带来的 **+8.7% `.text` 膨胀** 直接增加了冷代码触碰的缓存行与页数，在冷缓存体制下净收益为负；这与后来 `dnsmasq` 依靠 **PGO 热冷分离 + 专用紧凑快路径** 将 UDP 命中 CPU 砍半（149.7 → 73.0 µs）的实证完全一致！
   - **推论 `[待验证]`**：应当将「指令集特化（`-C target-feature=+crc,+aes,+sha2` 或针对性 NEON/CRC32 内联）」与「A53 全局对齐/调度膨胀（`-C target-cpu=cortex-a53`）」**解耦**评估：前者对需要哈希/校验/加密的热路径零膨胀获益，后者仅适用于热缓存密集计算（且配合 PGO 限制冷区展开）。

### 4.3 关键发现三：构建机（Oracle）与真机（AX3000T）的微架构鸿沟 `[事实]`

| 维度 | 构建/预筛机 `oracle` | 真实路由器 `AX3000T` | 代理指标失真原因 |
|---|---|---|---|
| CPU 核心 | 4× ARM Neoverse-N1 `r3p1`（4-wide **乱序超标量**） | 2× ARM Cortex-A53 `r0p4`（2-wide **顺序核**） | 乱序大核可并行掩盖 L1/L2 缺失与指针追逐，顺序核完全暴露停顿 |
| 指令集 | ARMv8.2-A（含 `atomics`/LSE、`asimddp`、`lrcpc`、`dcpop`） | ARMv8.0-A（无 LSE、无 dotprod） | 原子操作与内存序代价结构不同 |
| 缓存与内存 | 大 L1/L2/L3 + 高带宽服务器 DDR4 | 32K L1 / 256K 共享 L2 + 16-bit DDR3 | `oracle` 在 200 qps 下仅“半冷”，A53 几乎每次全冷 |
| 硬件计时与 PMU | 完整 `perf` PMU + 50 MHz timer | **无 `perf_event_open`**，13 MHz `cntvct_el0` + `clock_getcpuclockid` | 详见下方 §4.4 与 [optimization-opportunities.md](optimization-opportunities.md) |

### 4.4 解锁真机 Cortex-A53 硬件 PMUv3 的源码级捷径 `[事实]`

第一阶段曾担心 `mt7981b.dtsi` 缺失 `pmu` 节点且 MediaTek 未公开 MT7981B 的 PMU GIC 中断号（对比：`mt7622.dtsi` 双核 A53 使用 `GIC_SPI 8/9`，而 `mt7988a.dtsi` 四核 A73 使用 `GIC_PPI 7`）。

第二阶段直接核验 Linux 6.12 `drivers/perf/arm_pmu_platform.c:110-115` 证实：
```c
if (num_irqs == 0) {
    dev_warn(dev, "no irqs for PMU, sampling events not supported\n");
    pmu->pmu.capabilities |= PERF_PMU_CAP_NO_INTERRUPT;
    cpumask_setall(&pmu->supported_cpus);
    return 0;
}
```
- **关键工程结论 `[事实]`**：
  1. 核查 OpenWrt 25.12.6 构建系统发现：`target/linux/mediatek/filogic/config-6.12` 原本已写有 `CONFIG_PERF_EVENTS=y`、`CONFIG_ARM_PMU=y`、`CONFIG_ARM_PMUV3=y`，但因为 OpenWrt 顶层 `config/Config-kernel.in:84-88` 默认未勾选 `CONFIG_KERNEL_PERF_EVENTS`，构建时将其强制覆写为 `# CONFIG_PERF_EVENTS is not set`，叠加 `mt7981b.dtsi` 缺失 `pmu` 节点，导致现网 `perf_event_open` 不可用（`/sys/bus/event_source/devices/` 不存在）。
  2. 因此，在研究用内核中只需基于官方 `config.buildinfo`（保持 `CONFIG_ALL_KMODS=y`，保证其余 `CONFIG_*=y` 零删除）仅追加 `CONFIG_KERNEL_PERF_EVENTS=y`（自动选中 `ARM_PMU`、`ARM_PMUV3`、`HW_PERF_EVENTS`、`HAVE_HW_BREAKPOINT`）与 `CONFIG_KERNEL_KALLSYMS=y`，并在 `mt7981b-xiaomi-mi-router-ax3000t.dts` 追加 3 行**不带 `interrupts` 属性**的节点 `pmu { compatible = "arm,cortex-a53-pmu"; };`，即可解锁**全部 6 个可编程硬件 PMUv3 计数器 + 专用周期计数器（`PMCCNTR_EL0`）的零复用计数模式**——单次同时捕获 `cycles`、`instructions`、`L1I_CACHE_REFILL (0x01)`、`L1D_CACHE_REFILL (0x03)`、`L2D_CACHE_REFILL (0x17)`、`L1I_TLB_REFILL (0x02)`、`L1D_TLB_REFILL (0x05)` 等硬件事件（仅溢出采样模式 `perf record` 需中断号）。
  3. **内核 ABI、`struct task_struct` 偏移与 `kmod` / `vermagic` 关键影响（交叉编译器实测验证） `[事实]`**：
     - 对同一份 Linux 6.12.112 头文件仅切换 `PERF_EVENTS` / `HAVE_HW_BREAKPOINT` 实测 `struct task_struct` 与 `struct thread_struct` 布局变化：
       - **现网基线（`PERF_EVENTS=n`，`.vermagic = f0a7348f9cb959e1bf4d0447669b031e`）**：`sizeof(struct task_struct) = 3648 B`，`sizeof(struct thread_struct) = 1312 B`，`offsetof(task_struct, stack_canary) = 1160`，`offsetof(seccomp) = 1816`，**`offsetof(thread) = 2288`**。
       - **PMUv3 研究内核（`PERF_EVENTS=y`、`HAVE_HW_BREAKPOINT=y`，`.vermagic = c0eaaea5d55a1ae97019b75fd5cc2ed2`）**：`include/linux/sched.h:1302` 插入 `perf_recursion`（`2068`）、`perf_event_ctxp`（`2072`）、`perf_event_mutex`（`2080`）、`perf_event_list`（`2112`），令 **`offsetof(thread)` 整体后移 `+64 B`（`2288 → 2352`）**；同时 `HAVE_HW_BREAKPOINT=y` 向 `struct thread_struct` 注入 `struct debug_info` 使其增大 **`+272 B`（`1312 → 1584 B`）**，总计 `sizeof(struct task_struct)` 增大 **`+320 B`（`3648 → 3968 B`）**。
     - **工程边界与 `kmod` 安全红线**：
       1. OpenWrt 25.12.6 官方 feed 里的所有 `kmod-*` 均钉死依赖 `kernel=6.12.112~f0a7348f9cb959e1bf4d0447669b031e-r1`；刷入 PMUv3 镜像后，直接从上游 feed `apk add kmod-*` 会被 APKv3 正常拒绝——这恰好防止了混装不同 ABI 的模块。
       2. **严禁跨 ABI 手动 `insmod`**：OpenWrt 默认关闭 `CONFIG_MODVERSIONS` 且模块 `.modinfo` 仅含 `vermagic=6.12.112 SMP mod_unload aarch64`（不含 MD5），内核加载器**不会**拦截跨 ABI 的裸 `insmod`！把现网 ABI（`f0a7348f...`）编出的 `.ko`（如 S3c `mt7915e-s3c.ko`）直接 `insmod` 到 PMUv3 内核（或反向操作）会导致静默越界损坏内存；若要在 PMUv3 内核上叠加测 S3c，必须用 PMUv3 内核树重新编译对应模块。
       3. **镜像内全部 55 个 `.ko`（53 个 `kmod-*`）与 `/overlay` 上的 `wg0`（8 个 WireGuard 相关 `kmod-*`，含依赖 `kmod-crypto-kpp`）均必须与 PMUv3 内核同源重编**（实测 55/55 个 `.ko` 字节全部变化）；详见 [optimization-opportunities.md §2.8](optimization-opportunities.md#28-驱动与内核层研究产物abi-验证证据与恢复路径矩阵2026-12-05-构建完成-事实) 与本地分支 `research/pmuv3-kernel-candidate`。

### 4.5 真机 Cortex-A53 PMUv3 零复用硅片审计实测（2026-12-05 `[事实-已实测]`）

2026-12-05 已将单变量 PMUv3 `native-eleven` v0.3.3 研究镜像（`9cf2835e...`）刷入 AX3000T，开机即在 `dmesg` 实证 `armv8-pmu pmu: hw perfevents: no irqs for PMU, sampling events not supported` 与 **`hw perfevents: enabled with armv8_cortex_a53 PMU driver, 7 (0,8000003f) counters available`**（`/sys/bus/event_source/devices/armv8_cortex_a53` 就绪，0 WARN / 0 Oops，`tainted=4096` 仅 `O`）。

- **工程陷阱发现与修复（`NO_INTERRUPT` 模式 32 位计数器回绕） `[事实]`**：
  - ARMv8.0 Cortex-A53 的可编程计数器与无中断模式默认计周期路径在单次长 `sleep(10)` 中超过 `2^32 = 4.294B` cycles 时（如 CPU1 在 410 Mbps 下载下 10 s 消耗 `~8.0B` cycles），因无溢出中断触发 `armpmu_event_update()` 会发生静默 32 位回绕（首轮测得 `3.68B` cycles 与虚假 `IPC=0.953`，被逐线程之和 `6.64B` 与停顿总和 `5.17B > 3.81B` 当场抓出）；
  - 在 `a53-pmu-stat-v2`（SHA256 `6ead01ad...`，扩展支持 `-s cache|branch|stall|mem` 4 组权威 Linux 6.12 `cortex-a53/*.json` 事件，全部 **100.0% running / 0% 复用**）中加入 **每 250 ms 轮询 `read()`** 驱动内核累加至 64 位 `local64_t`，彻底消除回绕（以下全部数据均经零回绕采集核实，测后已删除 `/tmp/a53-pmu-stat`）。

#### 4.5.1 全系统与逐线程 Cortex-A53 硅片微架构画像（Phase A 生效态，Apple CDN 齐速）

> **停顿事件口径说明 `[事实]`**：ARM Cortex-A53 的 `IC_DEP_STALL (0xE1)`、`OTHER_IQ_DEP_STALL (0xE0)`、`LD_DEP_STALL (0xE7)`、`ST_DEP_STALL (0xE8)`、`AGU_DEP_STALL (0xE5)` 与 `OTHER_INTERLOCK_STALL (0xE4)` 分布于前端取指队列（IQ）、地址生成（AGU）与写回（Wr）不同流水级，**同一时钟周期内可相互重叠，因此下表分别列出各事件占总 `cycles` 的独立比例，严禁将各项直接相加作为「总停顿占比」**。

| 测量对象与工况（`100.0% running`） | 核忙度 | **真实 IPC** | **`LD_DEP_STALL`** *(Wr 级加载缺失)* | **`IC_DEP_STALL`** *(IQ 级 L1I 缺失)* | `ST_DEP` / `AGU_DEP` / `INTLK` / `IQ_OTH` *(各自占 cycles，不可相加)* | `L1I` / `L1D` / `L2D` MPKI | `iTLB` / `dTLB` / `BR_MIS` MPKI | `EXT_SNOOP` / `EXT_MEM_NC` / `SB_FULL` (`/kInst`) |
|---|---:|---:|---:|---:|---|---|---|---|
| **SYS IDLE** CPU0 / CPU1 *(无 `netmon`)* | 1.1% / 1.7% | `0.346` / `0.297` | `27.5%` / `31.6%` | **`33.7%` / `33.3%`** | C0 `1.9/2.4/3.9/3.8%` · C1 `2.5/2.2/3.4/3.3%` | `42.6/10.2/9.0` · `58.7/14.0/11.4` | `0.15/0.36/24.4` · `0.25/0.51/27.3` | `1.52/1.27/15.0` · `1.10/1.27/10.0` |
| **SYS DL `408M`** CPU0 / CPU1 | 23.1% / 63.8% | **`0.347` / `0.438`** | **`36.0%` / `31.7%`** | `18.2%` / `17.4%` | C0 `5.7/3.1/3.9/2.3%` · C1 `3.5/3.7/5.2/2.1%` | `34.9/10.6/7.3` · `29.3/11.7/5.6` | `0.10/0.64/10.8` · `0.18/0.49/14.3` | `0.68/3.76/35.5` · `0.78/0.48/6.6` |
| **SYS UL `250M`** CPU0 / CPU1 | 16.5% / 35.1% | **`0.364` / `0.359`** | `27.4%` / `33.6%` | `25.0%` / `21.9%` | C0 `4.4/3.0/4.2/3.2%` · C1 `3.7/3.0/4.1/2.5%` | **`58.2`/10.5/4.3** · **`50.6`/10.4/4.5** | `0.13/0.45/16.9` · `0.15/0.33/15.6` | `1.16/3.51/9.5` · `0.45/1.41/9.0` |
| **THR `napi/mtk_eth-6`** (DL `413M`) | 13.2% | **`0.313`** | **`45.0%`** | `14.4%` | `7.7 / 2.7 / 3.4 / 1.4%` | `26.6 / 13.8 / 9.4` | `0.06 / 0.93 / —` | `0.48` / **`5.23` (MMIO!)** / **`67.1`!!** |
| **THR `napi/phy0-12`** (DL `413M`) | 24.1% | **`0.369`** | **`42.7%`** | `14.0%` | `3.0 / 3.1 / 4.6 / 1.7%` | `21.6 / 12.3 / 7.5` | `0.20 / 0.57 / —` | `0.62` / `0.60` / `5.85` |
| **THR `mt76-tx phy0`** (DL `413M`) | 21.5% | **`0.492`** | `25.0%` | `17.6%` | `4.2 / 4.6 / 5.8 / 2.1%` | `25.1 / 10.3 / 4.4` | `0.13 / 0.34 / —` | `0.49` / `0.34` / `4.77` |
| **THR `napi/phy0-10`** (DL `412M` ACK) | 4.8% | **`0.371`** | `34.5%` | `23.8%` | `3.0 / 2.4 / 3.9 / 2.0%` | `28.6 / 12.0 / 10.0` | `0.21 / 0.57 / —` | `0.65` / `1.20` / `10.8` |
| **THR `napi/phy0-10`** (UL `251M` RX) | 17.7% | **`0.405`** | **`36.7%`** | `18.1%` | `3.5 / 2.6 / 4.2 / 2.1%` | `34.9 / 9.0 / 4.2` | `0.07 / 0.28 / —` | `0.30` / `1.85` / `9.78` |
| **THR `napi/phy0-12`** (UL `251M` WA) | 4.9% | **`0.248` (最低!)** | **`47.7%`** | `21.7%` | `2.1 / 2.2 / 3.4 / 2.4%` | `54.7 / 15.2 / 7.9` | `0.31 / 0.33 / —` | `0.44` / `2.01` / `2.52` |
| **THR `mt76-tx phy0`** (UL `251M` ACK) | 4.2% | **`0.348`** | `22.1%` | **`33.5%`** | `3.5 / 4.3 / 4.3 / 2.5%` | `56.8 / 15.8 / 7.7` | `0.25 / 0.30 / —` | `0.33` / `0.28` / `4.17` |
| **THR `napi/phy0-7` / `hostapd`** (IDLE) | 0.5% / 0.6% | `0.251` / `0.301` | `30.1%` / `20.2%` | **`39.2%` / `39.5%`** | p7 `1.9/1.6/2.9/2.8%` · h `1.6/1.7/3.7/5.4%` | `85.5/22.3/15.5` · `57.2/17.8/13.1` | `0.25/0.46` · `0.33/0.62` | `0.93/0.93/14.4` · `0.97/0.05/21.4` |

#### 4.5.2 四大核心硅片级结论（直接推翻旧假设并锁定 S4 路线） `[事实-已实测]`

1. **真实微架构瓶颈图谱：Wr 级 Load Miss（单项高达 25%–48% cycles）与前端 L1I Miss（单项高达 14%–39% cycles）双双主导低 IPC；uTLB 被直接证伪非主瓶颈**
   - Cortex-A53 顺序双发射核在 Linux 6.12 路由/Wi-Fi 转发下真实 IPC 仅 **`0.31–0.49`**（仅为 2.0 理论峰值的 16%–25%），408M 下载单包转发消耗 **`~28,500 cycles/pkt`**，其中仅 `LD_DEP_STALL` 单项就占 `31.7%–36.0%` cycles、`IC_DEP_STALL` 单项占 `17.4%–18.2%` cycles（两类事件跨级可重叠，不可相加，但各自独立已表明内存/缓存缺失是核心瓶颈）；
   - **`napi/mtk_eth-6`** 暴露出独特的非一致性 DMA/FE-SRAM 特征：`EXT_MEM_REQ_NC`（非缓存 MMIO 访问）高达 **`5.23 / kInst`**（其余线程的 4×–15×），**`STALL_SB_FULL`（写缓冲满停顿）高达 `67.1 / kInst`**（每 15 条指令卡一次写缓冲，为其余线程的 **10×**！），且 `LD_DEP_STALL` 单项达 **`45.0%`** cycles；
   - **证伪 uTLB 主瓶颈猜想**：实测全部数据面线程的 `L1I_TLB_REFILL = 0.06–0.31 / kInst`、`L1D_TLB_REFILL = 0.28–0.93 / kInst`（周期占比 `<2%`），10 项微 TLB 在热数据面下**不是**主要瓶颈；分支误预测（`10.8–16.9 / kInst`）居次位。
2. **`wan rx-gro-list=OFF` vs `ON`（DL `409M`）硬件实证 `skb_copy_and_csum_bits()` 的 DRAM/写缓冲灾难**：
   - 关闭 `wan rx-gro-list` 后，CPU1 **`L2D_REFILL`（DRAM 读）暴涨 `+96%`**（`16.19M → 31.73M`）、**`L2D_WB`（DRAM 写回）暴涨 `+221%`（3.2×）**（`3.90M → 12.50M`）、**`STALL_SB_FULL` 暴涨 `+260%`（3.6×）**（`18.65M → 67.10M`），全机 `cpu-s/GiB` 恶化 `+15.6%`（`18.35 → 21.21`）。
3. **`phy1-ap0 rx-gro-list=OFF`（Phase A）vs `ON`（Stock）（UL `251M`）硬件揭示 Phase A 的精确省 CPU 机理**：
   - 关闭 5G AP `rx-gro-list` 改走常规 paged GRO + `eth0` 硬件 TSO 后，全机指令数减少 **`−11.4%`**（`2,186M → 1,938M`，免去 `732-05` `frag_list` 软循环），且免除了 CPU1 分配的链式 `sk_buff` 头在 CPU0 逐个被读取的跨核污染——令 **CPU0 `L1D_REFILL` 降 `−32.4%`**（`9.68M → 6.54M`）、**CPU0 `L2D_REFILL` 降 `−23.9%`**（`3.55M → 2.70M`）、**CPU0 跨核 `EXT_SNOOP` 暴降 `−48.8%`（`2.53 → 1.16 / kInst`）**。
4. **`S2-M1`（`eth0 rps=0`）vs `Phase A`（`eth0 rps=2`）（齐速 DL `408–413M`）硬件实证 `4.04×` 跨核 `EXT_SNOOP` 并厘清非饱和态边界**：
   - 切至 `S2-M1` 后，**`mt76-tx` 跨核 SCU Snoop（`0xC8 EXT_SNOOP`）精准暴涨 `4.04×`**（`0.49 → 1.98 / kInst`），全系统 `EXT_SNOOP` 升 `+76%`（`2.75M → 4.84M`），首次在硅片层直接证实 CPU0→CPU1 跨核 `skb`/`fq` 缓存行乒乓的存在；
   - **同时诚实记录新发现的负载边界**：在未饱和齐速 `410M`（`C0=40% / C1=46%`）下，`mt76-tx` 的 `IPC` 并未崩塌（`0.492 → 0.505`），其 CPU 反而因不再与 CPU1 上 `NET_RX` 争抢 L1I/L2D（`L1I 25.1→21.7/kI`、`L2D 4.39→2.81/kI`）而略有下降，全机总周期近似中性（`18.35 vs 18.37 cpu-s/GiB`）——表明实验批 1 中 `S2-M1` 引发的 `mt76-tx +53%` 与 `+10.9% dp` 恶化属于**突发/近饱和高争抢体制下的非线性锁竞争**，而非轻中载稳态必然触发。
5. **对 Phase B 与 S4 的战略裁决**：单包 `~28,500` 周期在顺序核 A53 上仅打出 `0.35–0.44` IPC（仅 `LD_DEP_STALL` 单项占 32%–48% cycles、`IC_DEP_STALL` 单项占 14%–34% cycles），根因是跨 `eth → RPS → nft/flowtable → bridge → mac80211 → mt76` 的庞大代码与数据工作集远超 32K L1I / 256K L2——任何单驱动微补丁（S3c/S3d/S3e）只能触碰几百周期（`<1%–2%`），**只有 S4（`PPE → QDMA(SCH2) → WDMA0` + PR #7 WED RED/准入基座）让大象流彻底绕过 Cortex-A53 核与缓存层级，才具备削减 60%–75% 数据面 CPU 的物理基础**。

> **铁律**：任何针对代码布局、缓存足迹或指令调度的优化，绝不可用 `oracle` 热循环吞吐否决冷缓存收益，也不可用 `oracle` 收益代替真机验证。
