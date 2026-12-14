# 系统熵：只把可验证的事交给用户态

**选择：保留可回退画像，不默认启用。** 相比同参数重压 v0.4.1，原生路径加回退增加 **190,728 B**；去掉旧入口和恢复材料只省 11,628 B。相比之下，同参数重编的 UCI 两 ELF 对照改成共享 ELF 少 **165,848 B**。后者需要跨包升级和恢复验证，不应通过悄悄替换现有 UCI 来兑现。更重要的是，没有证据支持用户态直接给内核增加 256 bit 初始化计数。**原生服务零授信**，在没有独立冷启动证据前不作为发行默认项。

参考：[设计与有意差异](../../decisions/0047-native-entropy.md) · [打包/激活/恢复](../../../packaging/entropy/README.md) · [逐入口覆盖](coverage.md) · [测前计划](plan.md) · [固件静态证据](evidence/firmware.json) · [包、入口和压缩清单](evidence/layout.json) · [观测与判定](evidence/metrics.json)。

## 复核修订：保留控制项，也要认清卷

[首轮评审](https://github.com/WenliangCao/owrt-rs/pull/41#issuecomment-7706393692) 指出了显式误配置时保存失败却妨碍下一次保存的情形，**不意味着设备发生或必然发生复位**。现在加载与保存共用的父目录校验在查找目标之前拒绝存储控制项；文件尚不存在也保留该位置。按目录身份同时保护 bind 别名，保留名检查本身对普通名称直接返回，持久性仍须另行核验。失败路径不删除标记。保护范围及测试见 [ADR](../../decisions/0047-native-entropy.md#存储管理保留名) 和 [覆盖表](coverage.md)。

[二审](https://github.com/WenliangCao/owrt-rs/pull/41#issuecomment-7706873738) 则发现普通种子经别名写入时，单看挂载点会把同一个后端错当成另一块独立磁盘。修正后，**目标挂载本身可写**和**实际后端允许写入**是两道分开的门。先按挂载 ID 查入口，再在支持的直挂文件系统中按设备号关联当前后端；同卷子树也要服从真实卷的状态。每次复核都做相同判定。在新加的双盘对照中，`/overlay/review.seed` 与 `/mnt/review.seed` 指向同一文件。两个入口和子树绑定 `/mirror` 中的已有、新文件，在缺失状态、PENDING、后端只读或已有复位标志时均返回 1，旧 inode 不变，无残留暂存；每组后另一块 ext4 盘都能正常保存。真实 UBIFS 的别名另测未就绪、复位标志和恢复。未发出真实复位请求。

以下数据均针对本轮重新构建、安装、重装及启动的版本，除明确注明的历史比较。相对[初版](https://github.com/WenliangCao/owrt-rs/tree/dc20389317e3bf1a3e1c9842ee2be0d9aaf8b74a/docs/reviews/native-entropy)，启用后的双路径/无回退根分别增加 672/652 B；相对[仅修保留名的版本](https://github.com/WenliangCao/owrt-rs/tree/68d69e79662bc651459797f0511e18706818504b/docs/reviews/native-entropy)，这两项各增加 68 B，原生 ELF 文件长度不变，`.text` 增加 624 B。依赖、生命周期脚本和 UCI 对照 ELF 未变；两套 APK 各仅替换了 core 包。

## 我现在的模型

* 旧 `urngd` 不是高频后台负载。发布程序由 procd 直接启动，正常收集时保留 Jitter 上下文；初始调用后注册的 OUT 事件在现代 Linux CRNG 就绪后不再持续触发。不要为了宣传节能删掉初始收集。能省的是长期保存的采样器/工作缓冲、事件循环和重复中间层；**不承诺 CPU、功耗或实际空闲工作集改善**。
* 真正的结构变化在 81 和 S99：直接使用已有 Rust UCI、已验证的内核接口和受信目录，将“查配置、touch、chown、chmod、生成、移动”和“cat 到设备”收敛到同一份可执行代码的两个独立入口。保留 procd 的进程边界、服务纪律、CLI 和受控恢复。增加路径、挂载、权限、实际写入、两次同步和故障后重试的证据要求。
* 共用 [#23](https://github.com/WenliangCao/owrt-rs/pull/23) 的系统级机会口径；#24–28 的设备/代理分层和失败恢复，不移植 WAN 或汇编数字；#29–31 的可逆接管；#32–34 的同根比较、调用方清点和不合并权限；#35–37 的 UCI 可选布局、计量隔离和来宾验证。实现基点 `aa7cd38a452de9c5e2530d6ffd92957add0d7fe1`。之后 #38 合入的 APK 生命周期扩展与本分支一致，没有将其它并行组件的变化记为本项收益。

## 固件、内核和熵源分别能说明什么

| 证据层 | 结论 | 不能推出 |
|---|---|---|
| v0.4.1 实物文件 | [firmware.py](../../../tools/entropy/firmware.py) 校验公开镜像、FIT、内核、DTB 和 SquashFS 摘要；DTB 有 `/trng`、compatible `mediatek,mt7981-rng`，内核中有匹配字符串、hwrng、smccc_trng、rng_current、jitterentropy 与 CRNG 初始化消息。未找到嵌入配置标记。 | 字符串是静态线索，不能证明 probe 成功、SMC 返回质量、实际启动时刻或运行配置。 |
| 上游与平台 | [25.12.6 Filogic 配置](https://github.com/openwrt/openwrt/blob/v25.12.6/target/linux/mediatek/filogic/config-6.12) 含 HW_RANDOM、MTK、MTK_V2；[OpenWrt SMC 补丁](https://github.com/openwrt/openwrt/blob/v25.12.6/target/linux/mediatek/patches-6.12/320-hwrng-add-driver-for-MediaTek-TRNG-SMC.patch) 对应上述兼容串，名义 quality 为 900。[内核 hwrng core](https://github.com/gregkh/linux/blob/v6.12.112/drivers/char/hw_random/core.c) 按实际 quality、读取量和 1024 分母换算，经 `add_hwgenerator_randomness` 混入。 | 实际选择受设备、限额、启动时序及错误影响。900/1024 不是本板下界，更不能作为 Jitter 再次计分的理由。[仓库历史观察](../../platform/mt7981b/hardware-engines-and-datapath.md#7-airoha-an8855-交换机spi-nand-存储与硬件-trng-事实) 不是本次的板上测量。 |
| Linux 6.12.112 源码 | `drivers/char/random.c`：714 初始化记账；948 硬件来源；1378 阻塞 getrandom；1407 poll；1413/1441 普通写；1505 特权加熵 ioctl。就绪前 OUT、之后 IN；没有周期性“池耗尽”假设。 | 是版本匹配的源码审查，非逐条反汇编证明厂商镜像完全等价。 |
| 功能与内核接口 | ARM64 虚拟机在真实 Linux 来宾中使用随机接口、原 procd、挂载与恢复，完整报告见下。 | 不是板上时钟、晶体、物理噪声、闪存寿命、温度、断电或安全认证。 |
| 健康与统计 | 固定 Jitter RNG 3.0.0；原 SHA3 KAT、重计数和自适应比例检查、失效传播与有限状态验证。24 MHz 计时器通过服务启动，62.5 MHz 返回 `EHEALTH=9` 两次、退出 255，没有继续运行。 | 不导出样本，不做基于样本的离线统计套件，没有最小熵估计。62.5 MHz 对应 16 ns，时间差低四位单一化与 APT 失败相容，**未采集原始差值，不能据此锁定原因**。改变虚拟时钟是独立的固定实验条件，不是失败后的候选策略。 |

## 依赖消除账本

| 路径 | 已启用原生 | 保留与真实移除 |
|---|---|---|
| 服务 | **Bypassed**：C 服务、uloop 注册/唤醒管道/epoll、ulog、pool_info 拷贝、用户态正记账 ioctl。 | **Retained**：C Jitter 3.0.0 核心、内置 SHA3、少量已审计 ABI、静态 musl。镜像原 procd、ubus、Shell rc.common、原 S00/S99 均保留。没有新常驻服务。 |
| getrandom、81、S99 | **Bypassed**：C CLI、旧 seed 脚本的多级外部命令、uci 文本输出再解析。入口本身、preinit 注册、procd 的服务 IPC 和兼容自定义路径保留。 | **Removed + Verified（来宾范围）**：实验无回退根不含两个原 ELF、两份原脚本或隐藏同摘要副本，原公开路径可工作；恢复画像 **Retained** 四个旧文件和显式选择器。无 ucode 路径，未声称消除。 |
| ELF 与 crate | 生产 `entropy-rs` 无动态解释器，静态复用 owrt-platform、owrt-uci、rustix 1.1.6；没有新增第三方 crate 名，复用其锁定依赖，新增私有 C 核与独立 ELF。 | 仓库 UCI、平台和 Rust 运行码在独立 ELF 内仍有重复。ELF 共享与合并进程是两件事；未启用共享时，冷态采样器只存在于服务的一轮调用，不在 CLI 或 81/99 初始化。 |
| 运行时 DSO | 173 个 ELF，原 urngd 需 libc、libgcc_s、libubox，原命令需前两项；绕过后仍分别有 **104、102、49** 个直接使用者，未计 dlopen。13 个 ELF 命中 `getrandom` 字符串，8 个直接导入该符号，不是 8 个 CLI 调用。 | **无全局 DSO 可判 Removable**。原程序和 libc 不可互换。不能证明全部第三方调用或动态拼接路径不存在；继续提供 CLI。 |
| APK | 上游三个包都在 world；直接反向元数据只有 urandom-seed → getrandom。新画像保留三个包名，并增加一个固定版本 `owrt-entropy-core`，**165 → 166**。 | 无回退组移除旧依赖边，未删除任何通用软件包。兼容组仍声明旧依赖并补足 urngd 的 libgcc1。6 个生命周期脚本保持原摘要。没有实机升级资格。 |
| 资源与新增开销 | 锁、statx、目录核验、内核挂载信息、fsync、约束更严的健康检查和冷态重试。 | 不把 APK 大小、共享体积、运行期 RSS 或减少的任务数相加。动态内存、初始 CPU、峰值和启动开销分开报告。 |

## 实际构建比较

完整发布根经 SDK 统一重压：`-nopad -root-owned -comp xz -Xpreset 9 -Xe -Xlc 0 -Xlp 2 -Xpb 2 -b 256k -no-xattrs -processors 1 -repro-time 0`。原 sysupgrade **14,571,808 B**，内含 FIT 4,351,864 B、带填充的原根 10,207,232 B。下表从同样去填充、排除设备节点的根比较，**不是重新签名的 sysupgrade、实际 UBI 占用或发布刷写大小**。未改内核，未执行完整 ImageBuilder/签名。

| 同一批压缩根 | B | 对同批基线 |
|---|---:|---:|
| 发布件 | 10,206,456 | 0 |
| 双路径，安装默认 stock | 10,397,164 | +190,708 |
| 双路径，已选 native | 10,397,184 | +190,728 |
| 实验 native-only | 10,385,556 | +179,100 |
| 布局对照：UCI 重编 + 独立原生 | 10,389,920 | +183,464 |
| 布局对照：与重编 UCI 共享 ELF | 10,224,072 | +17,616 |

回退成本按两种已启用根直接相减，包含选择器、入口、包元数据、原件和压缩上下文。4 个 APK 总计 251,704 与 239,851 B，差 11,853 B；不再叠加到 XZ。原两个 ELF 分别 20,443 与 4,059 B，脚本 397 与 691 B；原生应用 450,712 B。配对 UCI 单独 499,872 B，共享 549,072 B，边际 ELF 49,200 B。共享对照在独立无回退试装后换两种同参数 UCI 布局，**未重新签发 UCI 所有权、包哈希和恢复凭据**，只裁决代码及有限启动可行性，不是第四组可发布 APK。不可与其它 PR 的共享收益相加。

## 消失的工作在哪里

[测前计划（固定 commit）](https://github.com/WenliangCao/owrt-rs/blob/47ef95fe9586ff3a8cbe55450bddbf74b3ba1c46/docs/reviews/native-entropy/plan.md) · [本轮 72 行](evidence/bench.log) · [直接分配](evidence/counts.log) · [初始试验 72 行](evidence/pilot-bench.log) · [初始试验直接分配](evidence/pilot-counts.log)。

下面只比较同一台 OpenWrt ARM64 TCG 来宾内的**已就绪**调用。A 恢复原版文件与目录布局，B 为保留回退且已选 native；切换、创建配置和删除默认文件都在区间之外。每个条件 ABBA × 3，每组 6 次，单位 µs，中位数（组内 MAD）。CPU 为 `wait4` 子进程及已回收后代的用户态+内核态；墙钟从 fork 前到 wait 返回；峰值为单进程最大 RSS 的中位数，不是进程树总和。任务为 `/proc/stat processes` 差，包括来宾其它任务，不是精确 exec 计数；上下文切换、各块中位数和门槛见 [metrics.json](evidence/metrics.json)。只有三块方向一致且绝对相对变化**严格大于** max(5%, 3×两组中较大的相对 MAD) 才标百分比。小样本门槛不是统计显著性检验。

| 负载 A → B | CPU µs | 墙钟 µs | 峰值 KiB | 任务 |
|---|---|---|---:|---:|
| `get1` | 10,921.5 (1,917.5) → 10,228.5 (583)；未判 | 13,310.5 (2,674) → 12,664.5 (690)；未判 | 612 → 256 | 1 → 1 |
| `get512` | 7,881 (866.5) → 4,760.5 (408.5)；−39.60% | 9,036 (636) → 6,129 (679)；未判 | 548 → 256 | 1 → 1 |
| `get65536` | 47,214 (1,326) → 40,785.5 (2,401.5)；未判 | 48,694 (1,611.5) → 42,660 (2,765)；未判 | 548 → 256 | 1 → 1 |
| `rotate_create` | 211,934.5 (16,681) → 64,839 (1,441)；−69.41% | 222,513.5 (20,932.5) → 89,661 (4,064)；−59.71% | 1,076 → 268 | 13 → 1 |
| `keep_default` | 32,689 (3,282) → 9,049 (676.5)；−72.32% | 34,463.5 (3,027.5) → 10,793.5 (946.5)；−68.68% | 1,070 → 268 | 3 → 1 |
| `preinit` | 138,501 (74,586) → 47,415.5 (5,364.5)；未判 | 158,014 (87,390) → 50,918 (5,968)；未判 | 1,072 → 1,078 | 4 → 2 |

* **最有把握的是保存，不是采样。** `rotate_create` 缺默认文件并设自定义路径（第一次创建，随后轮换）；`keep_default` 没有自定义路径且默认已存在。这两组直接移除命令链，虽然新增挂载检查和落盘同步，三轮方向仍一致。目标在临时 ext4 上，不能外推闪存写入成本。preinit 由 `/bin/sh /preload` source 实际钩子、载入两份文件；CPU 四个位置分别取三块中位数为 67,013、48,509、43,525、219,274 µs，**原版首尾差距极大**。最大单进程 RSS 中位数反而增加 6 KiB，不是系统峰值。任务减少不代表能证明缩短开机时间。
* `getrandom` 整个命令输出至 /dev/null，包含加载。1 B 的 CPU 中位数低 6.35%，远低于 52.67% 门槛；上轮则高 5.07%，同样无法判定。512 B 的 CPU 通过判据，墙钟虽低 32.17%，却未过 33.24% 门槛。65,536 B 的 CPU 中位数低 13.62%，未过 17.66% 门槛。两版都有 256 B 分块，正常完成同样的读取与写入次数。静态 vs 动态链接和命令次序都可能影响结果，不能归因于随机算法变快。**不宣称跨运行稳定或板上提速**。
* **直接分配请求（次数 / 累计 B）**：单独的 `--wrap` 插桩链接，重编 `-Os` C 命令与 Rust 的 512 B 均为 0 / 0；Rust 只建默认文件 50 / 7,119，保留 33 / 1,223，加载 34 / 1,279。不是存活堆大小，不包含 DSO、子进程和内核分配；没有给整条旧 Shell 链编造等价分配计数。原服务常驻期间保留一次成功分配的 collector 与访问区，原生每次通过检查后释放；如长期冷态，重复初始化可能**增加** CPU 和分配，在安全门槛之前不能省掉启动检查。
* **迭代取舍。** 初始试验默认创建为 50 / 35,791：同一事务四次核验挂载，每次新建 8 KiB 缓冲。改为 1 KiB、保留独立单行和总量限制，恰少 4 × 7,168 B，次数不变，保留与加载也不变。代价可能是更多小读；相对初始试验，双路径/无回退的压缩根在首轮交付时增 56/80 B，叠加两轮存储检查后增 728/732 B。初始试验的两组保存 CPU 为 −68.89% / −69.24%，墙钟 −62.08% / −66.69%；首轮交付时 CPU 为 −65.36% / −71.39%，墙钟 −56.14% / −68.68%；仅修保留名时 CPU 为 −67.53% / −71.99%，墙钟 −55.92% / −68.96%。不能把不同来宾间的差值当作某项更改的时间收益。复查原缓冲：基于首轮交付的 `dc203893` 建立**全新独立工作树**，仅用 `git show 920edfbc15dd1dc2af55ce2cd79fa6162106c8ac:components/entropy/src/mounts.rs` 的文件替换同路径，再用全新 OUT 运行下述验证器。
* **没有测到空闲工作可省。** [双路径](evidence/dual.log)同启动 24 MHz，原版和原生各一段 2 s 的自愿切换、schedstat 和进程 CPU 增量都为 0；RSS / VmHWM 分别 788 / 788 和 352 / 352 KiB。另两次[单独原版](evidence/baseline.log) 804 / 804、[无回退](evidence/only.log) 356 / 356 KiB。PSS 不可用（−1），动态共享页使 RSS 差值不能视作系统节省。双路径窗口前累计进程 CPU 分别约 983 与 595 ms，另两次为 828 与 615 ms；每段仅一例且采样条件不同，不是就绪时间，不能称为加速。没有长期唤醒或功耗测量。[另一个计时器](evidence/health.log)上原生两次主动拒绝，不能混入通过组。

## 验证矩阵与未完成项

代码/工具快照 [4320cfda](https://github.com/WenliangCao/owrt-rs/commit/4320cfda74acef01381933aaf59f59d646154f74)，后续仅更新说明。总计 115 个 C 和 10 个 Shell 定义的来源索引，**不是声称执行了所有指令与所有时间交错**。

1. **x86-64 Linux**：默认及 all-features 的 10 个 Rust 测试均通过，fmt、Clippy `-Dwarnings`；计时核心编译闸、SHA3、缺时钟、健康门。AArch64 musl 的 check-only 在没有交叉 C 驱动时警告并跳过链接，下面 SDK 是独立的完整编译。首轮补做平台回归时，基线和候选同样 19/20：未改的 `components/platform/src/ubusd.rs:35` 在该环境无法创建未绑定 Unix datagram，返回 EPERM；未禁用或改写测试。两边的三项 fd 生命周期、进程所有权与 compile-fail 通过。主机没有启动熵服务、注入熵或读写系统种子。
2. **SDK + QEMU user**：Cortex-A53、静态 musl、release；10/10 Rust 测试，健康门 C 用例及拒绝误用 `-O2` 的负控。测试编译产物与计时、计数链接产物分开。确定性数据仅验证控制流、按字节传输、错误传播和状态，不代表随机性。
3. **OpenWrt ARM64 全系统**：25.12.6 armsr 内核，256 MiB、单 vCPU TCG、无 NIC、32 MiB 内存盘上 ext4。三组原生功能验证另加独立 16 MiB ext4 匿名盘，基线、计数和 ABBA 仍是原来的单盘。用 v0.4.1 对应用户态文件装入临时 initramfs，测原版、保留回退、无回退、另一时钟、直接分配和 ABBA 六次启动。每个常规阶段 24 项 CLI/选项和 13 项种子行为，包括原生及还原。另测 40 项原生拒绝与 27 项控制名及 16 项卷状态拒绝、3 个主动写入故障、真实 `/etc/rc.d/S00urngd boot` 和 `S99urandom_seed boot`、ubus 服务列表、stop、TERM/INT、选择后延、故障回退。服务验证前强制确认内核就绪。**不把已就绪的运行当作冷启动实验**。
4. **独立 ARM64 UBI**：Debian 6.12.117 内核 + 实际 block2mtd、UBI、UBIFS、SquashFS、OverlayFS、v0.4.1 的 `mount_root`。四份测量根各一台首启和一台温启：原版、双路径初装（首启选 native、温启改回 stock）、无回退、共享 ELF 布局对照。对每一份压缩根重新检查摘要，传输末尾补齐 4 KiB，先读回对比不可变 ROM，不给种子或 overlay 作内容摘要。对同一台 64 MiB 来宾匿名盘验证 80→81、done、真实 upper 持久化、下一次加载。原生根另测 PENDING、缺失状态和 reset 标志，包含 UBIFS 卷的直接 bind 别名及恢复；共享对照额外调用 UCI 与 getrandom。**这是完整文件树上的定向启动**：PID 1 是隔离测试驱动，不运行整个设备启动序列；不等于裸机上电、配置恢复或物理断电。没有使用另一个并行 PR 的生产挂载逻辑。
5. **已知限制**：没有单独触发真实冷态定时器耗尽或板上报警；没有对真实 NAND、SMC、初次联网、失败后自动拉起、用户自定义密钥路径、恶意 root、整个升级组合和电源中断作出承诺。固定 256 KiB UCI 文件和挂载表、16 KiB 挂载行、2 s 解析等待、10 s 收集保护是防失控上限，未通过设备工作负载定标。直挂持久性依赖可信的存储布局与挂载管理，不能仅靠文件系统类型证明底层介质不会消失；不会将临时上层判作合格。

## 下一轮要裁决什么

* **先裁决安全与恢复，再谈开关。** 需独立授权与救援前提，使用不含预置种子的独立候选；对照真实冷/温启动、无网络、无种子、首启、恢复、故障重启、短时断电后的内核就绪、S00 健康结果和首个阻塞调用等待时间。核实板上激活的 HWRNG、可信固件和时钟来源；只记录脱敏状态、延迟分布、错误码、计数和元数据，绝不导出随机字节、种子、原始采样、完整磁盘或含内容的跟踪。任何健康失败、非预期阻塞、回退失败或可用性回归均阻止启用。不能用“用户态已启动”代替内核就绪。
* **再裁决布局。** 同一组可签发的包所有权下评估共享 UCI ELF、各自功能组合和恢复退路；至少验证升级/降级、一组恢复不依赖另一组健康、早期挂载和 UCI 兼容。独立复核固件分区余量、真实写入与同步成本、冷/热 CPU、PSS、长驻唤醒与功耗。不能从 TCG 时间外推 Cortex-A53，不能从字节数外推闪存磨损。
* **授信保持独立否决项。** 即使所有可用性检查通过也不自动计分。没有专门的源安全审查、机型/构建约束、保守下界和内核去重论证，继续零信用。硬件验证不在本次执行范围。

## 离线复现

适用于 Linux CI / Oracle 的普通账户。**不要在路由器、桌面或生产根上运行**。不需要 root、主机设备、网络接口、路由器或内核模块安装。所有磁盘和种子均由来宾在匿名内存盘内创建。下面变量使用无空格的绝对路径；先把公开输入放在独立目录并校验，主命令本身离线。

1. 复用 [#32 的 SDK 和 AX3000T v0.4.1 原始文件准备](../native-validation/README.md#离线复现)，`IMAGE` 是 GitHub 发布的 sysupgrade，`INPUT/v041.sq` 是**直接**提取的 root，不能是另一个官方同名文件或已启动的树。固定 SHA-256 分别为 `e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38` 与 `c45689d41e3de807aeefd69b91e5b479a5f6e0938053b91901e905670d8d7ec6`。Filogic SDK 25.12.6 GCC 14.3.0：`SDK` 指向 staging_dir，`SDKHOST` 默认 `$SDK/host`，含 apk-tools 3.0.5 与 mksquashfs4 4.7.4。
2. `SOURCES` 放入 [OpenWrt 源归档](https://sources.openwrt.org/) `urngd-2025.10.03~f17e33d9.tar.zst`、`ubox-2025.10.30~6f78fa49.tar.zst`、`libubox-2026.06.19~7dd12784.tar.zst` 及 [linux-6.12.112.tar.xz](https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.112.tar.xz)。[构建器](../../../tools/entropy/compile_applets.py)固定摘要并逐文件对比保留核心。Rust 1.100.1（含 aarch64-unknown-linux-musl、Clippy、rustfmt）、仓库要求的 huacnlee/cargo、已缓存锁定的 crates、Python ≥3.11、GNU tar/zstd/cc/make/readelf、dpkg-deb。不要重定向目标目录或清共享缓存。
3. `QEMU_USER` 为 qemu-aarch64，`QEMU_SYSTEM` 为 qemu-system-aarch64，本轮均为 Debian 10.0.13。若使用独立动态库，可另加 `--qemu-libs "$QLIB"`，只传给系统模拟器。`ARMSR` 下放 [OpenWrt 25.12.6 armsr/armv8](https://downloads.openwrt.org/releases/25.12.6/targets/armsr/armv8/) 的 generic-kernel 与 rootfs.tar.gz。[固定摘要](../../../tools/entropy/guest.py)；后者只提供 mke2fs 和缺失的库。不要将 Filogic 模块换进 armsr。
4. 单独为 UBI 来宾准备 Debian ARM64 6.12.117。复用并**固定** [fstools 离线准备脚本](https://github.com/WenliangCao/owrt-rs/blob/f37940e7c8b67c06c6d63b7ffca422bb571b9206/tools/fstools/prepare_guest.py) 为 `PREPARE`，不需要合入该分支或运行其生产代码。按脚本的 `FILES` 在 `DEB_INPUT` 放 4 个 [Debian linux 6.12.117-1 包](https://snapshot.debian.org/package/linux/6.12.117-1/) 和对应的 [block2mtd.c](https://raw.githubusercontent.com/gregkh/linux/v6.12.117/drivers/mtd/devices/block2mtd.c)。须从签名索引核对，脚本再验 5 项 SHA-256。模块仅用于这台临时 ARM 来宾。不同临时构建目录会改变 DWARF 和 build ID，两个独立输出去掉两项后相同，18,472 B；加载**这个**已固定的规范化文件，绝不在主机上加载。

```sh
export LC_ALL=C CI=true CARGO_NET_OFFLINE=true
export STAGING_DIR="$SDK"
CC_ARM=$(echo "$SDK"/toolchain-aarch64*/bin/aarch64-openwrt-linux-musl-gcc)
printf '%s  %s\n' a3446d0cb5c7fa761f7f08f77b0505af932b083c96ffe259792a4c1806a5df64 "$PREPARE" | sha256sum -c -
python3 -B "$PREPARE" "$DEB_INPUT" "$DEB" "$CC_ARM"
"${CC_ARM%gcc}objcopy" --strip-debug --remove-section=.note.gnu.build-id \
  "$DEB/block2mtd.ko" "$DEB/fixture.ko"
printf '%s  %s\n' fa5b22e3ca1a2ad3f2a8d03e7f32a49d6448abbf1be90b3768b6bbd9e2528223 "$DEB/fixture.ko" | sha256sum -c -
```

`DEB`、`OUT` 必须是外部新目录；`WORK` 为非 tmpfs 的空闲可写父目录，供 SDK apk 使用。不要并行使用固定编译目录 `/tmp/owrt-entropy-profiles`；已存在时拒绝接管。若同机跑其它重任务，可传 `--lab-lock "$LOCK"` 共用 flock。**主验证只有一条命令**，从仓库根执行：

```sh
python3 -B tools/entropy/verify.py \
  --staging "$SDK" --host "$SDKHOST" --image "$INPUT/v041.sq" \
  --release "$IMAGE" --sources "$SOURCES" --work "$WORK" --out "$OUT" \
  --kernel "$ARMSR/openwrt-25.12.6-armsr-armv8-generic-kernel.bin" \
  --arm-root "$ARMSR/openwrt-25.12.6-armsr-armv8-rootfs.tar.gz" \
  --qemu "$QEMU_SYSTEM" --qemu-user "$QEMU_USER" \
  --debian-root "$DEB" --block2mtd "$DEB/fixture.ko"
```

输出 `firmware.json`、`layout.json`、`metrics.json` 和分类日志。只提交允许的状态、计数、时间、公开固件与程序摘要。实验 APK 不签名；压缩根、磁盘、原始串口、实际输入字节和私有配置都不作为证据上传。验证检测打包/重应用旁路修改、覆盖表漂移、缺失健康检查、温启次序、负例、时间表及缺失数据。正式发布仍只允许 [ADR 0018](../../decisions/0018-canonical-build-host-ci.md) 所规定的流程。
