# AX3000T 上的 WED 对照实验

**待实机验收**。未在路由器上运行本工具。Oracle 上的回放和回环只验证测量工具。设备的固件、配置、模块和开关改变须单独授权并核实恢复路径，见[发布流程](../../RELEASE.md)和[救援手册](../../RUNBOOK_AX3000T_RECOVERY.md)。原厂 U-Boot 不保证自动回退。只在隔离台架和已验证的恢复条件下进行危险测试。

## 我现在的模型

`Δ(总内存 − 可用内存) ≈ ΔWED/mt76 常驻资源 + ΔHFO/流表 + Δ在途页、缓存及背景任务`。
[同机观察](../ax3000t-field/RESULTS.md)曾见关 WED 多出约 35 MB、负载后短暂少 4 MB 和约 ±3 MB 自然波动。HFO 独立成本待测。先假设相同容量下切换语言不会节省数十 MiB。按[静态账本](memory.md)，12,288 个 2,048 B RX 片段加 4,096 个 2,048 B TX 缓冲共 32 MiB，未计描述符和索引。每少 1,024 个常驻 RX 片段预计回收约 2 MiB。若实测偏差超过一倍先核对页共享、池中滞留和关联组件。

## 下一轮要裁决什么

1. 同一镜像和配置跑 A/A，约 14 分钟起。估计仪器和无线背景噪声。若要分辨 4 MiB，先争取重测波动不高于 1.33 MiB。做不到时增加隔离或拉大容量档距。
2. 固定 EDCA、A-MSDU 补丁和软件 flowtable，独立改变 WED/HFO，四格各约 4 分钟起。拆分常驻成本和硬件转发对队列的影响。保留开关读回与真实计数。`owrt-s4 on/off` 同时改变多个因素，无法独立归因。
3. C 默认容量、Rust 等容量、Rust 实验容量依次成对测，先做 1 流与多流的双向和单向负载。单个 ABBA 块约 14 分钟外加部署时间。容量收益须能在稳定的吞吐、时延和硬件路径下重现。

[产品客体测试](../../../packaging/kernel/wed/tests/integration/init.c)给出一个阴性对照。三组重建内核共六次 ARM64 启动，另一次为 v0.4.1 发布内核。每次三轮，每轮在仅有 `lo` 的客体中依次建立软件与请求硬件卸载的 `inet fw4 ft`，添加 TCP `flow add @ft` 转发规则，再读回流表并删除整张表。两种配置都成功，读回标志跟随请求。Linux 6.12.112 的 `nft_register_flowtable_net_hooks` 允许驱动绑定返回 `-EOPNOTSUPP`。即使没有 PPE，`flags offload` 也可以出现。实机必须独立确认数据流的绑定及硬件计数增量。

[TC 测试模块](../../../packaging/kernel/wed/tests/integration/tc.sh)把固定 C 源码和候选的绑定函数同时编入隔离客体的外部模块，注册三个临时端口。设备列表顺序可能随 `nft` 改变。按首次回调顺序分别接入 C、Rust，第三次返回 `-ENOSPC`，验证已有两次绑定均在重试前撤销。随后以同名建表，另建第二张表，共享两个端口。先删第一张表，再注销端口，最后删除第二张表。初始命名空间每轮每个实现必须各绑定和解绑三次。另建两个独立网络命名空间，分别在同名端口、同名表内调用 Rust 候选。绑定和解绑各用一个等待队列条件，要求两个命名空间同时进入 `ndo_setup_tc` 才放行，5 秒未到齐则失败。`WED-NETNS-PASS` 标记两个阶段均各到达两次。该用例覆盖 Linux 实际调用顺序和回调链表，未向端口发包，也没有模拟 PPE 命中。`tcf_block_bind` 自身回放失败时的链表摘除另由[生命周期测试](../../../packaging/kernel/wed/tests/lifecycle/mock.c)直接执行。

## 台架和身份

使用同一台 MT7981B + AN8855、同一 STA、同一 WAN 直连有线 Linux 对端。控制地址与流量端点分离。管理端有独立有线救援通道。先做有线对照，排除端点吞吐、对端 CPU 或端口速率瓶颈。不要把 iperf3 终结在路由器，流量必须经过路由、flowtable 和 PPE。IPv4 允许 SNAT，IPv6 用无 NAT 原生路由。对端使用隔离网接口，限制测试端口只向 STA 开放。

* A 组同时保留发布版 v0.4.1 和与候选同源、同配置、同工具链重建的 C 对照，分开比较。保存镜像、内核、DTB、mt76、mt7915e、WO 固件和配置的 SHA-256，记录启动身份及实际加载的模块。`--image` 是操作者核对后的镜像 SHA-256。`--identity` 指向独立构建清单。发流前和回放时核对镜像摘要、内核版本、`/sys/kernel/notes`、已安装的 mt76、Connac、mt7915e 和四份 MT7981 固件的文件摘要，并检查实时设备树中的机型、`chosen/bootargs-append` 和 MDIO `switch@1f/status`，缺失或不一致时停止。清单随窗口保存，回放同时检查采样结束时的值。清单中的 `ops` 由镜像内 `mt7915e.ko` 的实际导入符号核对。WED 开启后，六个 RX 环计数和 Rust 的 `wed0/memory` 必须与该档一致。诊断快照还检查 RXWI、直接片段和槽表布局。缺少 `ops` 或 `diagnostic` 的旧清单需重新生成。文件身份无法单独证明正在使用哪份模块，也无法识别采样之间短暂替换再恢复的文件。
* `--bed` 用不含私人信息的实验编号，绑定台架清单。锁定机型、内核配置、无线驱动补丁、P1l/EDCA、WMM、频段、信道/宽度、距离、RSSI 范围、关联站数、MTU、方向、pps、两端软件版本和环境温度范围。记录异常重连、MCS 漂移与干扰，不直接合并不同环境。清单和原始窗口保留在 `private/`。发布时仅提交脱敏统计。
* 检查目标机已提供 `nft -s list flowtable inet fw4 ft`、`/sys/kernel/debug/{ppe0/bind,wed0/txinfo,wed0/rxinfo}`、`/proc/{stat,meminfo,buddyinfo}` 和带时间戳的 `dmesg`。使用 Python 3.11+、OpenSSH 和 iperf3 3.20，两端同版。采样器在一个 SSH 会话中读取状态，不落盘、不写开关、不加载驱动。不要在采样期间切换模块或重置设备。读取 PPE MIB 会触发内核读取硬件并累计计数，整个观察过程有 CPU 和内存开销。各组保持相同采样频率，并补跑无采样器的吞吐对照。

## 执行

在有线对端的两个终端启动服务。`PEER` 是有线接口的数字地址。第二个服务只接受 TCP 连接并立即关闭。

```sh
iperf3 -s -B "$PEER" -p 5201
python3 tools/wed-bench/bench.py sink "$PEER" --port 5202
```

在 Linux 无线 STA 上，用 `ROUTER` 指向已配置的 SSH 别名，`IMAGE` 为已核对的 64 个字符的小写十六进制摘要，`IDENTITY` 指向对应的 JSON 清单，`RUN` 为本次唯一的窗口名。每个窗口一条命令，默认采空闲 30 秒、施压 120 秒、冷却 60 秒。运行前按实验计划独立核对开关和镜像。工具先独占创建私有输出文件，遇到中断保留痕迹并拒绝复用文件名。

```sh
mkdir -p private/wed
python3 tools/wed-bench/bench.py record "$ROUTER" "$PEER" "private/wed/$RUN.json" \
    --image "$IMAGE" --identity "$IDENTITY" --bed ax-lab-5g80 --mode both --protocol tcp --streams 4
```

对同一负载依次保存 A1、B1、B2、A2。用多组 ABBA 交错控制次序效应，追加每组的 4 个文件即可。先看单窗，再做成对对比。

```sh
python3 tools/wed-bench/bench.py show private/wed/A1.json
python3 tools/wed-bench/bench.py compare private/wed/{A1,B1,B2,A2}.json
```

* `--mode up|down|both` 分别测上行、下行和同时双向。TCP 每向做 1、4、32 流，分别看无速率上限和同吞吐 CPU。`--mbps` 指每流的目标 Mbit/s。UDP 用 `--protocol udp --datagram 1200 --streams 4 --mbps 50` 起步，再用 64、256、1,200 和路径允许的最大无分片载荷，阶梯增加到 C 版失包拐点及其上下两档。包率和限速以实测接收端核对。分别做 2.4/5 GHz、IPv4/IPv6、近场/弱信号、单 STA/多 STA。多 STA 用独立端口对和各自的 `--port`、`--probe-port`，同步启动，整机 CPU 与内存只算一份，并另存各 STA 的吞吐合计。多 STA 的 MIB 为全局数。
* `compare` 默认要求两组都开启 HFO+WED。只有有意测开关对照时使用 `compare --controls`。同一次启动内的镜像、内核与内核 notes 身份必须一致。同镜像重复可用于 A/A。以 `M(W,H)` 表示各格空闲内存，依次报告 `M(1,0)−M(0,0)`、`M(0,1)−M(0,0)` 和交互项 `M(1,1)−M(1,0)−M(0,1)+M(0,0)`。冷启动已保留的 WO 区域和 PPE 表需另记，不能由开关差分推出。可先固定 RX ring，只动 RX token 容量，再反过来做。保留 C 默认 TX 容量，[过往缩 TX 池](../../platform/mt7981b/README.md)曾引发死锁和吞吐骤降。

### 拆分 HFO 与 WED

四个窗口使用同一镜像、同一无线包与同一工作负载。文件名中第一位表示 WED，第二位表示 HFO。工具按采样到的开关分组，每四个连续窗口必须覆盖四格。重复时可按相反顺序追加完整块。

```sh
python3 tools/wed-bench/bench.py factors private/wed/{00,10,11,01}.json
```

输出按块计算 `wed_only`、`hfo_only`、`interaction`、`combined` 四个差值，单位 KiB。正数表示占用增加。分别看空闲中位数、负载中位数、负载采样峰值和冷却末值。`interaction` 保留两种开关共同作用的剩余差值，可能包含测量噪声。每块要核对 `issues`，并与 A/A 噪声比较。仅开 HFO 时这条无线测试路径不要求硬件命中，若发现匹配的 PPE 绑定，工具会标记供复核。此实验测到的是开关组合对整机的影响，预留区和其他流的硬件加速需要分开核算。

## 停流时核对页池和 Token

按[构建与配对步骤](../../../packaging/kernel/wed/README.md#带-rx-快照的产品镜像)为 C 和候选各生成一对清单。`bench.py record` 只接受 `diagnostic=false`。下列快照使用对应档的诊断镜像摘要 `IMAGE` 和 `diagnostic=true` 的清单 `IDENTITY`。每次取样都要重新核对已安装镜像，详见[页池账本](memory.md)。分别在首填稳定后、停流冷却后取快照，使用不同的 `RUN`。采样时保持双频启用，不并发复位、卸载或切换配置。IDR 遍历持有自旋锁，严禁在计时窗口内轮询。

```sh
python3 tools/wed-bench/snapshot.py "$ROUTER" "private/wed/$RUN-rx.json" --image "$IMAGE" --identity "$IDENTITY"
```

AX3000T 两个 PHY 共用一个 mt76 设备，仅读一次 `rx-memory` 即包含两个池。`mapped_data_kib` 按每个 DMA 映射页 4 KiB 计，含尚未回收的半页和缓存页。`live_tokens` 统计仍由 IDR 持有的 2 KiB 片段，不能再加到页数上。`single_token_pages` 和 `paired_token_pages` 分别统计含一个和两个活跃 Token 的页，二者之和为 `token_pages`。`cached_pages` 合并回收环和分配缓存。余下的 `unattributed_pages` 可能来自分片游标、在途 skb 或软件接收队列，无法据此判断泄漏。`rxwi_allocated_bytes` 为活跃和缓存 RXWI 的 `ksize` 之和，`entry_requested_bytes` 为软件槽表请求量。页计数与映射不同时，保留失败记录，待静止后重取。只有随负载增长的硬件计数和匹配的流表项才能证明实际转发路径。

## 如何解释输出

* 用 `*_available_kib` 和 `*_min_available_kib` 分别核对整机可用内存中位数和最低值。保留 `total_kib` 以识别内核代码和保留区差异。`*_used_kib` 是各段 `MemTotal − MemAvailable` 的中位数，`*_peak_kib` 是 1 Hz 采样的最大值，只给瞬间峰值的下界。`recovered_used_kib` 是冷却末值。同步保存 MemFree、Slab、SUnreclaim、Cached、AnonPages、Shmem、VmallocUsed、页表、内核栈和窗口两端 buddy 各阶数。例如 `load_Slab_kib` 和 `load_Slab_peak_kib` 分别给出负载期中位数与采样最大值。`SUnreclaim` 已包含于 `Slab`，不能将这些分项与整机用量求和。全局差额需与驱动分配账本交叉核实。保留两个 WPDMA RX 环、WED WPDMA RX 数据环和 WED RX 数据环的 CNT/CIDX/DIDX，若有 `wed0/memory` 则另存十进制快照。`rx_bm_head/tail` 的瞬时差和 `tx_token_fifo_depth` 均不能直接解释为占用中的 token 数。启动时填充量与负载中使用量分开。
* `/proc/stat` 前八列去掉 idle、iowait，按[实测 USER_HZ=100](../ax3000t-field/RESULTS.md)算整机 CPU 秒与每核 busy。`cpu_s_per_gib` 分母为 iperf3 接收端载荷字节之和，包含反向流，分子含观测和后台成本。iperf3 在数据连接准备完毕后发出 `start`，负载采样和探针以此为起点。`setup_s` 单列上个空闲样本到首个负载样本的路由器时间差。进程调度和 SSH 往返仍会影响采样边界。只比较实际接收吞吐重合的窗口。`*_mbps` 为每向接收吞吐。TCP 报重传数，UDP 报接收端丢包率和 jitter。无标记 TCP 每秒 10 个新连接，跳过首尾各一秒，按 nearest-rank 报成功连接的 p50/p95/p99/最大毫秒数。失败和 2 秒超时另记，不得从尾延迟结论中抹去。`max_probe_lag_ms` 揭示负载端调度停顿。
* [PPE 输出](https://github.com/gregkh/linux/blob/v6.12.112/drivers/net/ethernet/mediatek/mtk_ppe_debugfs.c)在[目标补丁](https://github.com/openwrt/openwrt/blob/64900e756efa667774214f9c6b17c113222e01f7/target/linux/generic/pending-6.12/736-04-net-ethernet-mediatek-fix-ppe-flow-accounting-for-L2.patch)下仍提供五元组和累计包/字节数。按 iperf3 数据套接字筛选，采样后用同窗编号替换端点。`ib1[30]` 区分 TCP/UDP。每条 TCP 流要求上传出口 GDM1、下载 WDMA0 且 WINFO 置位、转换前后元组互逆。UDP 仅要求实际发送方向。负载的 1/4、1/2、3/4 三个采样点要求槽位、元组和 ib2 稳定且包数和字节数每段都增加。`ppe_growing_streams` 计完整流数，`ppe_*_mbps` 只累计每条连接在 iperf3 数据发送方向的中间半窗 PPE 字节。反向 ACK 必须增长，双向负载分开核算两组连接，避免 ACK 抬高另一组速率。旧 TCP 记录若只保留 `mode=both`，必须重测。`*_ppe_to_payload_rate_ratio` 用该速率除以整窗端点载荷速率。
* 同时看 [WED 寄存器输出](https://github.com/gregkh/linux/blob/v6.12.112/drivers/net/ethernet/mediatek/mtk_wed_debugfs.c)，下载看 `WED_WDMA_RX_MIB(0/1)` 之和，上传看 `WED_RTQM_Q2B_MIB`。方向性 MIB 佐证整体活跃，无法把每一帧归给某条流。计数倒退含回绕或复位，保守标为待查。三点间歇性回退、同槽同元组快速重建仍可能漏掉。把 PPE 速率与同向接收吞吐、CPU 成本、驱动错误及开关负对照联看，包头、重传和窗口不同会产生偏差。完整流数低、增长比例骤降或 CPU 逼近软件组均应调查，不能据此给出精确回退百分比。
* `issues` 有内容则非零退出，包含硬件证据不足、采样间断、连接失败、taint 变化、内核日志告警数或首条时间变化等。日志过滤可能漏报，须复核完整私有日志。零退出只表示已实现的证据检查通过。`b_minus_a` 保存所有 B−A 差值，`max_repeat_gap` 取每块 A/A、B/B 的最大绝对差。差值异号或有任一未超过该噪声时标 `unresolved`。这是保守的筛选，不给统计置信度。正式验收前预注册最小可分辨差、重复数和等效边界，至少覆盖两种次序、跨启动重复、整块重采样的单侧区间。若不能排除退化，结论保留未决。吞吐、P99、丢包、CPU 和复位逐项判断，不能用内存收益抵消。

## 故障和长期运行单列

|场景|执行与保留的证据|拒绝放行的迹象|
|---|---|---|
|正常生命周期|冷启动、关联、并发双频、漫游、STA 省电/唤醒、信道切换与再关联。核对 DHCP、DNS、IPv4/IPv6、首包、短连接、A-MSDU、MTU 和各方向卸载|丢首包、控制面不可达、已关联却无流量、卸载不恢复|
|压力与回收|两种容量各做同样的流量阶梯。高 PPS、小包、突发、慢 STA 与其他 STA 并存。每阶保存上面窗口和 `wed0/memory`，停止流量后比较最后 60 秒、5 分钟的资源和 buddy 分布|环停滞、BM 错误、反压拖死其他端口、无负载后常驻页持续增加|
|故障注入|先在隔离测试内核对第 N 次页分配、DMA 映射、WO 固件请求、消息应答超时逐个注入失败。每次记录 errno、资源取得/归还、IRQ/工作队列和 DMA 停止顺序。解除后重试 attach、起流、停流、detach。打开 DMA API 调试、lockdep 和内存错误检测的诊断构建单独跑，不与正式性能组混用|重复释放、释放前仍有 DMA、未撤销回调、回退异常、超时失去上界、重试失败|
|复位与卸载|只在单独获准且具备外部恢复的隔离台上做，先退出采样器。分别在空闲、双向负载和关联切换期间走已有 SER 恢复及驱动卸载/装载路径。每轮重新开一个窗口，核对 boot、日志、双频、转发、PPE 和冷却内存。硬件锁死立即停止，按救援手册处理|非预期重启、卡住、比 C 多的告警、吞吐或转发无法恢复|
|长稳|A/B 各自同负载连续 24 h，再扩到 72 h。每 10 分钟保存一次单独命名的窗口，交替 UDP 小包、TCP 双向、冷却。另做连续饱和流，期间保留外部连通探针和日志。按启动分组报告总时长、传输量、最大停顿、复位、掉线、告警和相同冷却末值的 KiB/h 斜率|错误累积、吞吐阶跃下降或内存单调流失。可用内存低于历史 70 MB 观察点时先保全现场，勿用重启抹掉证据|

### 长稳记录回放

按采集顺序传入同一组的所有 `record` 窗口。以下使用零填充序号，保留失败窗口。不同镜像各生成一份报告。

```sh
python3 tools/wed-bench/bench.py soak private/wed/A/run-[0-9][0-9][0-9][0-9].json
```

`span_s` 是同次启动首尾样本之间的跨度，`sampled_s` 累计各窗口首尾间隔，`load_s` 只累计负载段。`max_gap_s` 记录窗口间最长空档，不能将空档算作连续压力时间。`received_bytes` 合并两个方向的接收载荷。`probe_errors` 和 `max_connect_ms` 分别保留探针失败总数和最慢成功连接。窗口间若启动、日志首条时间、告警数或 taint 变化，报告会标出窗口序号并非零退出。同次启动混用镜像、模块、容量和开关，或窗口重叠、倒序时拒绝计算。

每个启动内再按完整负载计划与 iperf3 版本拆分。`points` 依次记录窗口序号、冷却末尾的 uptime 秒数和已用 KiB。`recovered_kib_per_hour` 是这些点的普通最小二乘斜率，单点为 `null`。斜率保留异常窗口的影响，须先处理 `issues` 并核对散点、空档和独立探针。正值只说明观测到冷却后用量呈上升趋势，仍须排查背景负载、缓存和各内存池。工具不推断两次采样间的连通性。

## 离线核验

在 Oracle 上使用 `python3 -m unittest discover -s tools/wed-bench -v`。需要 BusyBox 和 iperf3 3.20 才能运行全部测试。另跑 `shellcheck tools/wed-bench/read.sh` 和 `python3 -m pyflakes tools/wed-bench/*.py`。合成测试包括四格差分、镜像及容量错配、NAT、IPv6、同向冒充双向、丢失反向、槽复用、计数停滞/倒退、WINFO 缺失、混入别的协议、开关错误、采样边界、缺失采样和 ABBA 重放。回环测试替换 SSH、nft、dmesg 和设备文件，使用真实 BusyBox、`/proc`、本地 iperf3 与 TCP 服务，覆盖 IPv4/IPv6 两流 TCP/UDP 各自上行、下行和双向。无路由器访问。

用固定版本 Linux 对照树验证采样器和驱动之间的格式合同。在 Oracle 上将 `LINUX` 指向 `prepare.sh` 生成的 `pair/linux`，从仓库根目录执行。

```sh
RUSTUP_TOOLCHAIN=1.100.1 packaging/kernel/wed/tests/debug/run.sh "$LINUX" --observer "$PWD/tools/wed-bench"
```

该命令把 C 与 Rust 的 v2 `seq_file` 输出送给 BusyBox `ash` 和 `awk`，两侧各核对 23 个十六进制字段，Rust 侧另核对 34 个十进制内存字段。临时改错 `RTQM_Q2B_MIB` 名称时测试失败。输入寄存器值由夹具提供，PPE 表为空，这一步只验证采集格式。
