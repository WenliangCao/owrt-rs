# 成本账与反证

[摘要和九项排名](README.md) · [身份和架构](architecture.md) · [改造方案](candidates.md) · [复现](reproduce.md) · [真机验证设计](field.md)

证据分层：**D** 是[既有 v0.4.1 真机记录及其临时变体](https://github.com/WenliangCao/owrt-rs/blob/282b7048b9cad732e0ee973d0d840699ac850768/docs/platform/mt7981b/RESEARCH_LOG_20261208.md)，**H** 是更早或不同条件的真机历史，**I** 是本次核验的发布字节/源码，**Q** 是本次隔离回放（QEMU、Node、桌面压缩程序），**E** 是写明假设的推导，**?** 为没有充分证据的假设。D/H 是转录/重算，不是本次测的；I/Q 证明路径、次数、字节和特定样例的结果，不能据 QEMU 时间报 A53 性能。下文正节省指 A−B，绝对差优先。数据文件保留算术精度，不提升原始测量精度。

## 设备约束与闭合范围

[硬件账 §1](../../platform/mt7981b/README.md)和[处理器资料](../../platform/mt7981b/cpu-microarchitecture-isa.md)：双 Cortex-A53 @ 1.3 GHz，32 KiB I/D L1、共享 256 KiB L2，历史实机没有启用 cpufreq/cpuidle。256 MiB DDR3；128 MiB SPI NAND 并非全给系统用，128 KiB 擦除块、2 KiB 页，NMBM + UBI，ROM XZ，overlay UBIFS。历史 overlay 56.4 MiB、余约 46.6 MiB **不是 V 当前余量**；固件增量也不一比一扣 overlay。不能把几个静态 ELF 的大小相加当内存，也不能把全系统 CPU 低均值当单核突发仍有余量。

**D，44 h 34 min = 160,440 s，合计 4,755.6 CPU-s。** [cpu.csv](data/cpu.csv)按原表十行和余项计算。`CPU-ms/s = CPU-s × 1000 / 160440`；除以 2,000 才是双核容量份额，除以 29.641 才是这次 busy 的份额。原日志没提供原始起止快照和每行启动时刻；按同一观察窗列账，不推断常驻率或精确闭合到 IRQ。

|归属|累计 CPU-s|CPU-ms/s|能否由重写直接回收|
|---|---:|---:|---|
|hostapd|800.0|4.986|整进程 16.82% busy，仅 0.249 个双核百分点；仍要管关联、认证和共存。|
|napi/phy0-7|677.2|4.221|关联的接收路径，不是 hostapd 子进程。不能全归邻居信标。|
|napi/phy0-12 + phy0-10 + mt76-tx phy0|291.6|1.818|含传输/完成/控制工作，按流量和包型再分。|
|napi/mtk_eth-6|79.3|0.494|不含所有网络 IRQ 或硬件转发。|
|netifd + dnsmasq + odhcpd|106.1|0.661|三者**自身**的上限；不含异步服务和已退出 helper。全部加快一倍也只省约 0.331 ms/s。|
|wpa_supplicant|23.0|0.143|AP 专用且无消费者时才有推迟空间。|
|未分解|2,778.4|17.317|58.42% busy。含未列进程、子任务和内核等，**不是**可节省预算。|
|全机|4,755.6|29.641|双核使用约 1.482%；不是每秒 29.6% CPU。|

**为什么不能快两倍？** 想把同一窗口的计算工作量减半要省 14.82 ms/s。即使将 hostapd 和最大的一条 NAPI 线程整个抹掉，也只有 9.21 ms/s（31.06% busy），还没有可用 AP。若服务时间中独占比例为 f，局部加速 k 倍、其余不变，串行上限 `1/(1−f+f/k)`；这里的 busy 不是串行时延，不能把这个公式机械用于吞吐。射频竞争、上游往返、协议定时、锁等待和硬件队列仍在。

**反证 H**：[旧 42.21 天账](../../platform/mt7981b/README.md)是 v0.3.3、软件转发，417,568 CPU-s。37.3% 自定义 netmon 加 PID 1 整行 21.3% 混入其他孤儿/触发器；netifd 族 14.3% 包含不同协议及后代；11 项 0.063% 是双核容量。V ROM 没有该自定义脚本。D 提到残留计划，不证明脚本本体仍在跑。新余项与旧探针数字接近是巧合。**不把已回收子时钟、存活子进程和 IRQ 相加再分给两个服务**。

**D，另一个维度**：MemTotal 239,024 KiB，MemAvailable 91,100 KiB（约 89 MiB），Slab 29,012 KiB，conntrack 151/15,360，温度 57.7 °C。hostapd RSS 3,868 KiB、dnsmasq 2,788、netifd 1,240、odhcpd 848。Slab 和可用内存有可回收重叠；不可把差额当私有页。没有对应的 PSS、HWM、内核队列高水位、长时斜率、环境温度或瓦表。H [成本复核](https://github.com/WenliangCao/owrt-rs/blob/8c5e4295171afb1c4d331a1c338ee1da89ddf8d2/docs/reviews/V040_COSTS_AND_GAPS_20261129.md)中 tmpfs ELF 曾多出 64 KiB RssShmem，ROM 同程序算 RssFile；这是比较位置的误差。另见 [Linux 6.12 proc 口径](https://docs.kernel.org/6.12/filesystems/proc.html)。

## 无线、网络、功耗：同一问题的不同价码

- **D** 5 GHz HE80 接公网：371.6/565.6 Mbit/s 下/上行，空闲 2,765 RPM（21.7 ms），满载 798 RPM（75.2 ms）。差 53.5 ms 是两种响应性指标的换算差，**不是 jitter、p99 或本机可收回的排队时间**。WED RX 和 IPv6 PPE 计数表明有流卸载；另一次 UDP 流也有 BND 记录。不能据此推断所有 QUIC、PPPoE、隧道或例外包均卸载，也不能以 WAN 测速判断芯片极限。
- **H** [v0.4.0 卸载 ABBA](../../releases/v0.4.0.md)：5 GHz 满载下载 CPU 21.5→3.1 s/GiB，TCP 建连 BE p95 15.0→7.9 ms、BK 21.5→9.1 ms。另一组 SFO 调优才是 ICMP 下载/上传 p95 14.3/20.9→10.2/11.7；不可叠加。[WED 的内存账](../../platform/mt7981b/hardware-engines-and-datapath.md)约 −29.7 MiB MemAvailable；TX/RX token 估算约 8+24 MiB 是同笔内存的解释，不再相加。V 已有 HFO/WED、驱动 910 与 EDCA，不能再次认领。曾试的 S3c/d/e [微观计数改善](../../platform/mt7981b/optimization-opportunities.md)不足以推断当前模式的净 CPU。
- **D/I，W**：邻区管理帧在驱动/协议栈处理后经 nl80211 唤醒 hostapd。E1 每窗 30 s；A1/B1/B2/A2 的 hostapd CPU-ms/s = 5.33/1.67/1.00/5.67，轻缺页/s = 13.3/2.3/1.5/12.0。对称均值省 **4.165 ms/s，10.75 次轻缺页/s**；相邻配对差 3.66 和 4.67 ms/s，仅两对，不是置信区间。ctxt/s 均差 265.25、IPI1/s 均差 111.9，A 的 IPI1 已从 342.4 波动到 174.5，**不是**精确省下的唤醒数，更不是瓦数。没有同窗总 busy、NAPI 对照和热稳态；不能把 4.165 乘 NAPI 比例。[911 代码](https://github.com/WenliangCao/owrt-rs/blob/282b7048b9cad732e0ee973d0d840699ac850768/packaging/kernel/mt76/patches/911-wifi-mt76-mt7915-obss-bcn-duty-cycle-filter.patch#L40-L137)是全局参数、按 PHY 判断纯 AP 和过滤标志，并非只限定 2.4 GHz；10 个 nominal tick 开窗，period/100 计数，工作调度不是实时钟。扫描和少量 ping 不能证明 802.11k/v、HE 颜色冲突、OLBC、弱信号、切信道或多虚拟接口均安全。
- **D/I，N**：libnl-tiny 每次接收常见分配 4 页、探测长度、必要时扩容、再复制消息。E2 是 **1,000 次 RTM_GETLINK dump 基准**，CPU ms = 160.18/144.21/157.32/157.23，均差 7.94 ms，即 7.94 µs/dump，第二对反慢 0.09 ms/千次。轻缺页 1,187→243；不是 AP 的事件速率，也不是与 W 可加的 CPU。V `components/netifd/src/netlink.rs:281–414,443` 中 request 新 32 KiB、dump/recv_events 新 128 KiB，dump_one **已**复用 reply，split 另分配；odhcpd 的 `kernel.rs:4` 共用。E4 的 odhcpd 35 s 轻缺页 139/1/0/154，均差 146 次（4.17/s）。D 里 8a45c1e9 的实验不是 V 本身，不是 CPU/PSS 结果，也没有足够时间证明“无泄漏”。
- **D，A/K**：wpa_supplicant 另一次 3,372 KiB RSS 内 2,748 KiB 是文件页，与 hostapd 共用 wpad；私有匿名 + jail 约 850 KiB 是线索，不是已测 PSS。E5 的无用户 safexcel 释放实验，MemAvailable 95,420→95,800 KiB，Slab −68 KiB、VmallocUsed −172 KiB 不能再加，IRQ 历史本来无增量。没有 IPsec 等真实消费者时才考虑按需加载。

## 为什么大部分 WAN 工作不在守护进程内

<a id="events"></a>

### 事件不是一一对应的

1. **I** `/lib/netifd/proto/{dhcp,dhcpv6}.sh` → 客户端事件 → `/lib/netifd/{dhcp,dhcpv6}.script` → `netifd-proto.sh` 和 `jshn.sh` 导出大量变量 → `jshn -w` 序列化 → `ubus call network.interface notify_proto` 再转 blob。BusyBox udhcpc 组织环境后等待脚本；odhcp6c 有延迟、合并、终止/重启脚本等逻辑。后者也有 ubus 状态和仅在有订阅者时构建的通知，不等于已有一条免费、等时、含全部副作用的替代通路。源码位置见[上游索引](upstream.md)。
2. **I** [V netifd:2684–2788](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2684-L2788) 比较地址、路由、前缀、data 等，已 up 且 updated 非零才出 Update。DNS 等 resolver 另处理，`4383–4427` 对状态排序并检查内容。`4560–4710` 的上下线广播、共享/独立对象通知与异步按接口合并的 hotplug 不是三次同类更新。hotplug 会调回 netifd，不能同步等待。
3. **I** `/etc/init.d/network:21` watch 共享对象；`components/procd/src/main.rs:1191–1222` 与 `trigger.rs:154–216` 按命令处理定时/延长/再执行。`packet_steering:10–24` 同时订阅 network、firewall 和延时 1,000 ms 的 `interface.*`。`/etc/hotplug.d/iface/20-firewall` 只接受 ifup 或带 ADDRESSES/DATA 的 ifupdate，还要求 enabled、has_zone；prefix-only 不能直接算一次 fw4。has_zone 自身先做 fw4 network 查询，必要时又问 ubus、jsonfilter、fw4 zone，才可能 reload。
4. **I** `/etc/init.d/dnsmasq:1310–1383` 看 dhcp、system、逐接口触发，ignore 会受 network_get_device 成败影响；reload 先重建服务定义再发信号。8 份 `/usr/share/ucitrack/*.json` 中有 wireless→network→dhcp→odhcpd、system→dhcp 等影响边，是否执行还要看订阅/服务条件。不能给每次租约都记一次 restart。
5. **H/D 交叉检验**：[旧 300 s 开机观察](https://github.com/WenliangCao/owrt-rs/blob/8c5e4295171afb1c4d331a1c338ee1da89ddf8d2/docs/reviews/DHCP_EVENT_REBOOT_20261017.md) 的监控覆盖段，7 次未变 WAN 通知无更新；WAN6 25 次通知对应 19 次地址、1 次纯前缀、5 次无更新。全段 23 次 WAN6 触发的 firewall 记录与部分区段 18 次重建会话分母不同。D E6 的 65 s 全机 forks 为 160/69/130/323，A−B 均差 142；A1 里 netifd cminflt 也为 0。**没有**因果证据支持“每次不变续租都会跑 steering”或“每次省 71 个 fork”；减少脚本本身的工作仍成立。

### Q：原入口回放，而不是手写一个空循环

[hooks.csv](data/hooks.csv) 36 个样例，固定合成输入。运行 V 的 AArch64 BusyBox、ipcalc.sh、库脚本、jshn；去掉任意用户 hook、将 sysctl 改到临时目录、在 ubus **调用处截获**，检查 JSON 结构、数值、顺序及负例。`stdout_bytes` 含换行，不是线上 blob 字节；env 为 jshn 变量 `key=value\0` 总和，不是全部进程内存。基组 DYNAMIC=0；动态分支另测。

|事件|实际 helper 请求（不含截获的 ubus）|结果和含义|
|---|---|---|
|v4 单网关 bound/renew|ipcalc 2、basename 2、jshn 1|各 1 消息、353 B、52 个字段/1,006 B，重复同值仍做。改 lease、DNS 都改变有效载荷；异网段网关先加 /32。|
|v4 classless 128 和 129|同上|样例都有默认路由 + 128 条，12,275 B、1,460 字段/33,534 B。上限是每次 `set_classless_routes` 的 128，不是所有来源合计。|
|v6 updated，1 地址+1 前缀+1 网关|cat、md5sum、cut、jshn 各 1|两条 source route、1 消息、520 B、73 字段/1,435 B。bound **先撤再设**；空 ra-updated 为 0，改有效期需传播。|
|v6 32 网关×4 源|同上|128 条、17,077 B、1,967 字段/45,130 B；同规模混合直连仅 32 条、3,189 B。不能用条目数或 helper 数单独代表耗时。|

**Q，追踪到进程边界**：[guest.csv](data/guest.csv) 对 7 例原路径各做 A/A，并在 4 个 v6 输入上各做两次延后 IAID 原型。guest 记录的系统调用入口（含可能失败或重试的请求），不含宿主 wrapper、真实 ubus、生产者及订阅者；各轮输出必须等于同一个基准摘要。举例：

|样例|clone / execve / pipe2 / wait4|mmap / munmap|其中事件 shell / jshn 的 mmap|
|---|---:|---:|---:|
|v4 renew|6 / 5 / 5 / 12|192 / 105|83 / 10（ipcalc 两个进程另 93）|
|v4 128 条 classless|6 / 5 / 5 / 12|1,296 / 1,194|1,139 / 42|
|v6 updated|7 / 4 / 5 / 12|243 / 168|222 / 11|
|同上，仅有 class 才算 IAID|3 / 2 / 2 / 6|241 / 173|227 / 11|
|v6 32×4|7 / 4 / 5 / 12|1,444 / 1,356|1,388 / 46|
|空 ra-updated|0 / 0 / 0 / 0|107 / 53|107 / 0|

**反直觉处**：v6 的 `network_generate_iface_iaid` 通过 printf、md5sum 和 cut 求设备名哈希，四个 clone 差不等于省了四个外部程序。只对 `PREFIXES` 含 `,class=` 的输入执行该步，另测[匹配、不匹配、无前缀](data/iaid.csv)均保持 JSON。普通例 clone 大减，mmap 几乎持平、munmap 反增；大例的 1,444 次 mmap 中只有 46 次归 jshn，**只翻译 jshn 不是主解**。另一反例：没有输出也有解析/加载成本。这里的映射请求不等于内存分配字节、全成功或实际页错误；读切分会变动，真实 ash、环境长度和文件系统也有影响。不声称 user hook、隐含环境或错误路径全等。**跨目录复验确有波动**：一次干净目录重跑，v6 updated 的 mmap 原/变为 212/206，munmap 137/138，clone 和 execve 签名不变；因此用映射数定位调用者，不把单次差值当稳定收益。

**索引原型**：V `dhcpv6.script:22–76,118–146` 合并 DNS/地址后，对每条路由重新扫描所有前缀找直连重复，之后可能按源展开。32 行做 1,024 次内层迭代，64 行做 4,096 次，NOSOURCEFILTER 也未跳过该循环。隔离原型一次建直连前缀集合，按原次序输出，18/18 个有/无重复和禁过滤的路线样例相同，期望 `O(R + 输出)`；128 条必要输出仍在。接收端另有双向 `all(any)`，128 个唯一键、两集合相同要 16,512 次比较；`flush_stale_ip/keep_proto_route`（V main.rs 的 flush_stale_ip 和 5417–5463 的判等函数）又有不同判等。不能单改一个排序，或把保留、判等、内核应用误作同一个集合。

**易漏的锁**：[dynamic.csv](data/dynamic.csv) 另 7 例，V `proto/dhcpv6.sh:200–218` 默认 DYNAMIC=1。`dhcpv6.script:153–221` 在 notify **之后**，只要没预设 ZONE 就可能 `fw3 -q network`；即使 ROM 无 map/dslite/464xlat 外部脚本，updated、bound、ra-updated、带 AFTR 的 rebound 仍各发 1 次查询；预置区域和 unbound 没发。成功和失败时首个 setup 消息相同，末端用户 hook 可见的 ZONE 不同。`fw3 → fw4`，V [fw4 lib.rs](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/lib.rs#L602-L609) 非 mock 查询取独占锁，`37–47,205–217,295–326` 读并解析保存状态；可能与并发 reload 互等。**这里测的是调用需求，不是锁耗时**：直接试 release fw4 mock 查询时本机 QEMU 的 `unshare(CLONE_VM)` 返回 EINVAL，在读状态前失败；回放使用严格实参的模拟回答，未改动或绕过产品守卫。未把这笔可选查询加入基础预算。

**P**：[steering.csv](data/steering.csv) 用原 ucode 和 `packet-steering.uc -n`，重定向到合成双核/eth0/wifi0、4 个内核任务语义，禁掉实际写入和 taskset。模式 0/1/2 各 32/128/512 个 PID；9/9 观测到与 PID 数相同的读链接和 7 次 status 打开；每模式三种规模计划相同。每轮仍有 3 个 taskset 意图、4 个 RPS 写意图，模式 0 也要复位。启动脚本另取两次 UCI。不是断言所有真实接口都有相同队列、每个意图都成功或每次都冗余。

## 启动、恢复和持久化

**H** [同一次早期重启](https://github.com/WenliangCao/owrt-rs/blob/8c5e4295171afb1c4d331a1c338ee1da89ddf8d2/docs/reviews/DHCP_EVENT_REBOOT_20261017.md)：16.435→16.752 s 的首租约至 WAN up 共 317 ms，含脚本/调度/内核，不是可省时间。双栈区间之和 4.357 s 而并集 3.297 s；客户端 HTTPS 首次成功 32.99–33.18 s；dnsmasq 重启有 556 ms 间隔。另一个 35.29 s 窗口跨一次续租，回收子任务 4 ticks≈40 ms，约每 30.079 s 一次时是 1.33 CPU-ms/s 的历史量级，不是 V 的测量或硬上限。不能和下文 helper 情景相加。

**H** [v0.2.3 交错比较](https://github.com/WenliangCao/owrt-rs/blob/8c5e4295171afb1c4d331a1c338ee1da89ddf8d2/docs/reviews/V023_DEVICE_AB_20261017.md)：未变 fw4 reload 的 CPU 23.897→21.138 ms、墙钟 78.775→22.046 ms；变更的 CPU 23.682→38.333 ms、墙钟 70.569→91.124 ms。netifd 相同续租本体 571.692→415.154 µs，**不含子任务**。不能把规则有变化时的完整重建或已省去的 nft 归到新方案。[后续复核](https://github.com/WenliangCao/owrt-rs/blob/8c5e4295171afb1c4d331a1c338ee1da89ddf8d2/docs/reviews/V023_FW4_FOLLOWUP_20261017.md)限定了可跳过的条件。

**Q，S 的可复现缺口**：[s4.csv](data/s4.csv) 抽取 `/etc/init.d/owrt-s4:42–108` 的文件同步，真实 guest UCI + 虚构双频配置。首次配置 14 次 UCI、两包各一次 fsync/rename；之后两次均 **15 次 UCI、wireless 一次 fsync + 一次 rename，303 B 目标文件 SHA 前后相同**。原因是先删再加 tx_queue_data2 列表，firewall 空提交没有同样写入。窄原型仅在已知两个规范包、模块文件完全相同、无并发且一次 batch 未见变更时跳过文件同步：命中 1 次 UCI、零发布；漂移 16 次、修复一致；无 5 GHz 时 5 次、零发布。不是通用配置等价判断，没执行任何实时射频操作。

**I** `/etc/uci-defaults/07-owrt-s4` 首次 configure 在加载模块之后；ROM 模块文件初值未列 wed_enable=1。S98 再同步和核对 live；`owrt-s4:125–200` 中 WED 不同路径显式 sleep 2+1+1+3=7 s，**否则** EDCA 需要重载或找不到活动配置时 3 s。二者互斥，也不意味着每次启动会走、一定可以删、都在用户关键路径。后面还核验了 flowtable。S98 调用 datapath-tune，S99 再调用，另有 `/etc/hotplug.d/net/50-mt7981b-datapath-tune`。活动状态在两次之间可能变化，不能仅按配置文件哈希跳过实际修复。

**Q，C**：[transactions.csv](data/transactions.csv) 新目录里用 V 的 Rust 和所带原 C 各跑 12 例，追踪 guest 成功 write/writev、锁、备份、截断、rename、fsync，逐字验证最终文件及 staging。32/256 项的一个包改 8 项：16 次进程、8 次提交改为 **1 个 batch 仍 8 次提交**，配置写总量仍为 6,832/53,424 B、8 fsync；改为 **1 次提交** 则为 854/6,678 B、1 fsync，两版结果一致。256 项时 Rust 成功打开 86→37、flock 148→71、linkat 8→1；C 的备份策略不相同。一次提交但 9 个进程也有同样写入节省；两种写入方案的 staging 均 320 B。相同值赋值、空 commit 对照均零配置写。逻辑写入相对最终配置为 8×→1×，不是 8 倍 NAND 磨损。租约默认 `/tmp/dhcp.leases`、日志默认内存，不按 NAND 计；copy-up、journal、压缩、GC、磨损均衡另测，见 [UBIFS](https://docs.kernel.org/6.12/filesystems/ubifs.html)。

## 管理负载和内存压力

- **Q/I，U**：[luci.csv](data/luci.csv) 运行 V 状态页 index 和 10_system、11_upgrades、20_memory、25_storage 四模块的真实 load，在 Node 中替换 RPC、UCI 与页面依赖。首次/全可见轮 8 次直接 RPC，其中 system.info 3 次、board 2 次；同轮共用只读 Promise 后 5 次，模拟返回和 UCI 序列相同，下一代结果必须更新；仅 system 可见 4→4。`/usr/share/ucode/luci/template/header.ut:20` 缺省 5 s；`luci.js:26–43,73–87` 合并传输不等于请求去重。持续可见、能跑满 12 轮/分钟才少 36 个逻辑请求/分钟。受保护的 [HTTP bridge](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/bridge.rs#L220-L330) 常规路径要 lookup 目标、lookup 会话、access、invoke，至多少 144 次该层 API 动作/分钟；不是 144 次 HTTP。`procd/src/sysobj.rs:251` 附近取系统信息、内存、文件系统状态。没测浏览器布局、认证、丢包和整页加载。H 的 CGI 722.4、JSON-RPC 317.3 µs/次是不同请求，不能相减或直接当本例的成本。
- **I/Q，L**：`06-owrt-log-settings` 只迁移缺失/128 KiB 旧值且有完成标记；`/etc/init.d/log:35–39` 还受 log_buffer_size 覆盖。若逻辑环 2,048 KiB，[ring.rs](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/ring.rs#L1-L14) 32 B 头 + 4 对齐 128 B 消息和 NUL，每条 164 B，12,787 条，另同需 51,148 B 逻辑偏移。冻结完整 4 KiB 页、保留最后一页、zlib 1、每页 8 B 描述符的[合成模型](data/log-model.csv)逆序还原全部记录。重复/混合/随机十六进制/不透明样本分别少 1,950,239 / 1,462,552 / 969,330 / 292,784 B。只算表示，不是 PSS；没算工作区、碎片、跨页、回绕、写入抖动。全不可压时可能倒增。H 的 logd 约 6,159 ns/条不是压缩后时间。
- **I，限额**：`logd/src/main.rs:98,120–134,235,414` 最多 64 跟随者，单流 max(1 MiB,3×环)，合计 max(4 MiB,单流限)，2 MiB 环时合计 6 MiB 而非 64×6；管道和内核页另计。ubusd 每对端 pending 64 命令/2 MiB、发送队列约 1 MiB（`ubusd/src/client.rs:12–17`、`ubus/src/msg.rs`）；不可当实际预留。V uhttpd 配置 3 请求/100 连接、ubus POST 65,536 B 限；DNS 样例缓存 1,000，DHCPv4 LAN 从 .100 起 150 地址、12 h，EDNS 1,232。不是 CPU 加速就能越过这些容量门槛。
- **D/E，T**：[conntrack 限额](https://docs.kernel.org/6.12/networking/nf_conntrack-sysctl.html) 15,360→32,768 的历史尝试是空闲 Slab 不变，并非高占用零成本。多 17,408 个活动项若边际 256/512/1,024 B，要再付 4.25/8.5/17 MiB，未含其他队列、扩展和散列表变化。151 活动项不说明达到瓶颈。上限不是防止丢包的承诺。

## 镜像大小、读放大和冷启动

**I** 两个 sysupgrade 相差 +5,160,960 B。V/O 普通文件合计 31,224,934/19,047,324 B；原始 SquashFS 超级块 bytes_used 10,206,660/5,053,466 B。二者都是 256 KiB XZ。原始字节、可刷镜像、文件系统有效字节和 overlay 是四本账。

**Q** [固定重打包](data/compression.csv) 消除时间、owner 等差别，省略设备文件和 xattr，A/A 哈希一致。V/O 10,311,400/5,081,394 B，差 5,230,006 B。33 组各独立排除，校验排除路径，差额仅是边际敏感性，**既不能求和，也不是等功能节省**：

|组|排除后少的压缩 B|决策|
|---|---:|---|
|11 个 Rust 入口|4,807,508|相当于归一化差额的 91.92%，不是 91.92% 可删。11 个合计原始 11,047,761 B。|
|其一：dnsmasq / uhttpd / rpcd / netifd|1,048,072 / 777,548 / 542,832 / 473,636|单独量产物再决定优化目标。跨进程对齐非零重复块：4096 B 粒度 0，1024 B 仅 5,120 B，256 B 137,728 B，64 B 709,824 B。不能据此说没有语义复用，也不能假设合 ELF 会省整页。|
|模块目录 / wpad / 无线固件|811,676 / 751,052 / 642,028|大但有用。模块还含内建索引；不因只用 AP 就能删 wpad。|
|13 个恢复件 / www / libnftables|341,944 / 257,832 / 250,388|恢复不换空间；后两者也在用。|
|PPP 三项 / ucode 源码 / 无线脚本|121,384 / 88,560 / 27,288|冷且小；有重叠，不支持整套翻译换空间。|
|两条事件脚本 / steering 两文件|2,680 / 1,952|若另加静态 ELF，多半是增大。回退脚本保留时可删收益按 0。|

**Q** 同一块大小的 zstd 11,728,476 B（+1,417,076）。[10 对交替单 worker 解压](data/decode.csv)在 x86_64 上 XZ 子进程 CPU 中位 340.301 ms（328.155–398.848），zstd 63.731 ms（55.226–76.199）；两者先逐文件/链接验证。测的是全树用户态解压+落地，不是内核按需页、SPI 等待或 AX3000T 开机，**不换算秒数**。即便有内建 zstd 解码器，也须另证 SquashFS 具体格式、内存和恢复链支持。

**I/Q** [ELF 程序头](data/elf.csv)：10 个 EXEC 和 1 个 DYN（dnsmasq），均无 PT_INTERP。含执行权限的 PT_LOAD 文件字节共 10,773,268 B，含写权限的 248,373 B，内存相对文件多出的零初始化范围共 52,539 B。可执行段中也有常量、元数据，不能叫纯指令；GNU_EH_FRAME 头 108,948 B 与这些段重叠，不是可安全直接裁掉的净值。128 KiB 块的补充控制：XZ 10,566,892 B、zstd 11,978,662 B，相对 256 KiB XZ 分别多 255,492 B 和 1,667,262 B。四种布局均解回逐文件相同的树，只有 256 KiB 两种做了成对 CPU 测试。
