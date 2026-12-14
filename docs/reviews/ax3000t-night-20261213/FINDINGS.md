# 现场与反例

## F01 先区分入口与进程

[文件](artifacts.csv)与[进程](process.csv)按哈希交叉。V 的 14 个发布文件及 13 个恢复件自检通过，11 个 ELF 符合配方。常驻 8 个服务匹配运行映像，fw4、uci、reload_config 只有文件。两个 dnsmasq 名称命中只有一个是冻结 ELF，另一个匹配 oracle 发布根的 ujail，hostapd 也有同一哈希。按 pidof 计实例会多算。auxv AT_CLKTCK 为 100。冻结输入 233 项逐文件回查 ec224265。两份回调均匹配合同，v4 是 BusyBox，v6 为发布 C 版。911 参数不存在，不能归给它当前负载。

## F02 仪器和旧假设

直接 SSH 身份不匹配，被拒后使用指向同一 Wi-Fi 网关的现有管理别名。内核粗筛 1 条是 ramoops 初始化，严格筛选 0。LuCI 首次按 HTTP 状态误判，复查为 403 登录页，此后核对 LuCI 和密码表单标记，仅证明登录入口。logread 格式化文本 3023 行、337248 字节（不含换行），[长度分布](lengths.csv)不能反推环内消息大小。现场读数见 [现场表](field.csv)。

## F03 主机对照

oracle 非交互 shell 初始无 cargo，加载现有环境后验证 huacnlee/cargo。全量 DNS 辅助 bin 并发构建有 fingerprint 文件不存在错误，改为单独构建服务。主线 [缓存差分](cache.csv) 在固定参考上无额外差异，6 步 C 自身有多解。不能据此接受新 PGO 或推断网络延迟。

单独构建成功。研究程序源为固定 M 的 git archive，oracle Linux aarch64，rustc 1.100.1，huacnlee/cargo 0.103.0-2，gcc 15.2.0，musl 静态 release，用 [构建脚本](../../../tools/ax3000t-field/night_build.sh)，无 SDK 发布背书。netifd 开关版相差 65536 B。首次未隔离的 DNS 测试在两处显式隔离断言处失败，使用仓库 run_isolated.sh 创建新网络后两例通过。见 [逐组件结果](host.csv) 及[复跑入口](../../../tools/ax3000t-field/night_tests.sh)，二者在 oracle 的独立 M 源码目录用 sh 执行。计数含子测试运行器，勿累加当作唯一用例。

## F04 回调和重发边界

oracle 发布根、同一启用 wan-events 的 netifd，合成协议让 lo 在私有 netns 上接收更新。M 为原脚本，E 只换两行 shebang。前两次夹具分别因可选 JSON 路径无匹配和镜像没有 stat 退出 1、127。修正后先各跑 8 次，再追加漂移与强制回退。[主机逐事件表](wan-host.csv) 中 1–4 为首次、同值、变更、同值，5 先改坏 resolver，6 加 stock 标志，7–10 连续 bound、更新、撤销。E 的 strace 记录 10 次回调 execve，第 6 次另有一次 /bin/sh 执行回调，9 次无二次 shell。两侧同值不换 inode，漂移恢复，重复 bound 即使内容相同也重新发布，符合 down 再 up。使用相同逻辑接口会让 v6 更新替代 v4，不能当成双栈并存。没有上游客户端、实际应用首包或逐次 ACK 跟踪。地址列为内核计数，PD 为总线报告，inode 和内容分别按首次出现编号。

oracle 上先用 ns_exec 和 night_limit 在发布根验证正常退出 0、sleep 60 在 2 s 到期退出 124。UCI 两侧合成提交再暂存再撤销均回到首次值。私有总线 16 KiB 日志环各写 128，最近 1 为 128，最近 100 和全读均为 37–128 连续 92 条，终止后对象消失。未隔离 logd 与 ubusd 各自贡献。

## F05 离线恢复条件

配置 gzip 完整解压，54 个条目含 network、wireless、firewall、dhcp。5 份分区备份 SHA 对照本地清单一致。V 镜像哈希符合恢复手册。研究模块哈希符合清单，vermagic 为 6.12.112 SMP mod_unload aarch64，依赖均为 mt76-connac-lib、mt76、mac80211、cfg80211。见 artifacts.csv。无法验证无线失效或机器不启动时的无人救援，手工救援需要现场人员且刷写未授权。保持当前模块。

## F06 客户端独立对照

oracle M 按 [v4](../udhcpc/README.md) 的 BB、OW 哈希和 [v6](../odhcp6c/README.md) 的三个 SOURCES 包，分别执行 `python3 -B tools/udhcpc/verify.py "$BB" "$OW" "$NEW"` 与 `python3 -B tools/testsrc/odhcp6c/verify.py "$SOURCES"`，两次均退出 0。见 [v4](v4-summary.txt)、[v6](v6-summary.txt)。v4 共 101 例 325 帧 284 回调，68 例精确，事务号和秒数按夹具规则投影。v6 偏好变更在 60 秒抑制期内 C 不报告且保留 metric 512，M 报告 384。短寿命场景 C 剩 20，M 更新至 30。另有 RIO 零寿命及标志重复路由差异。支持 #31 的定向修正价值，不证明家庭网络有同样触发。客户端回放无实网接管。

## F07 低扰动首窗与丢弃计数

[V1](V1.json) 首尾同启动，1800.44 s，整机 28.37 CPU-ms/s，客户端 v4/v6 等待回收子任务 251/146 ticks，按 100 Hz 分别为 1.39/0.81 CPU-ms/s，不能全算为回调可节省成本。WAN rx_dropped 增加 10932，eth0 为零，计数层次不同。首次健康门前 149 条跟踪中 14 硬卸载、15 含 OFFLOAD，PPE 两处 bind 行数 4 和 0。没有将异步时点的表项与客户端字节绑定。5 s 临时目录断开控制会话后自动清理，前后启动、挂载和配置摘要相同。

## F08 内核写入

[netifd 34 组](net.csv) 包括桥重入、无线 handler、PD、重连和配置交错。见 [48 个 renewal 场景汇总](renew.json)，C 与 M 的 7 次同值更新都不发送增删地址和路由请求。43 次可比较内核状态均一致，故障恢复中 M 重试产生四种写而 C 没有。复跑使用 tools/netifd_renewal_keep.sh，参数为匹配 C 根、默认研究 netifd ELF、新输出目录。无法推出每次续约的整机节省。

## F09 第二窗和实板隔离

[V2](V2.json) 1800.41 秒。前后日志总行 3229→3385，获取 60 秒租约 892→952，发 renew 889→949，steering 4→4，Netlink overflow 0→0。v4 回收 250 ticks，若全归给 60 次回调约 41.67 CPU-ms/次。v6 119 ticks，未知实际 RA 次数。这两类合计 2.05 CPU-ms/s，不能给三项分别记账。WAN rx_dropped 又增 10887。日志计数依赖留存，非逐次内核跟踪。

[13 组差分](diff.csv)全部退出 0。[筛选的测试名](paths.csv)记录 hotplug 回收、触发合并、慢跟随、PD 和上限等路径，通过含义以各断言为限。板上空跑、2 秒超时分别 0、124，UCI 两次 transaction-ok，两组日志读回 1、92、92，注销成功。[板上事件](wan-board.csv)与 F04 主机表相同，内容编号为窗内等价类。未计入生产接管。私有目录仅部署核验过的工具和研究程序，单次命名空间限 25 秒，转运区 90 秒。每次预检和清理后查配置、挂载、启动、客户端探测及热状态。

## F10 满环全读

固定 V 总线、相同 logread 和 16 KiB 环，只换日志服务。48 次独立进程树的 [1920 次读](meter.csv) 均验证索引连续且到 128。尾读 1、全读 92。每窗先尾读 20 再全读 20。按全读均值做 [四窗块](blocks.csv)，V 减 M 中位 −18.425 µs，95% 自助区间 [−71.2875,26.925]，同版最大绝对偏差 231.35 µs，未过 500 µs。含 shell、客户端和总线，不能排除服务内部退化，不能外推更大环。启动开销和 SSH 传输在计时区外。[各窗](windows.csv) seconds 含预检及清理。相同构建 A/A 交替的是标签。

## F11 真实 UCI 和脚本分支

[板上表](board.csv) s4V、s4M 用相同发布版 UCI，字段依次为场景、是否换 inode、剩余编辑数、无关字段及合成文件 SHA。稳态和重试 V 均换、M 均不换。漂移均修复。pending 两侧都把独立编辑提交，见 edit 和零剩余。防止跳过尚未提交的更改不等于保护其他编辑。与 [主机故障注入](guard.md) 合看，需处理失败和所有权。wanT 第二行加 shell 标志，只在第 6 次出现，9/10 原生，1/10 人工回退。此比例仅表明夹具命中。真实短租间隔见 [间隔](intervals.csv)，58 个 30 秒、2 个 31 秒。首个间隔从窗前最后一次开始。[计数](leases.csv) 依次为行、获取、短租、续约、v6 bound、steering、溢出。

## F12 选择器边界和 DNS

clientV/H/A 分别为原 v4、新 v4、新 v6。板上无对端 lo 启动两秒、使用原回调、TERM 均退出 0，匿名页 48/36/36 KiB，直接 ticks 均零，低于分辨率。oracle client M（这里是原 C v6）记录 RS 不可达后 139，夹具本身返回 0，未向设备迁移。没有归因或外推到生产。dnsV/M 是冻结 PGO 与研究无 PGO，合成 hosts 各 24 个正确回答，索引、TCP 标志、响应长度、微秒。HUP 后索引重新开始。未测缓存上游或租约，不能归因体积和性能。

## F13 追加预演

oracle 首次 ubusd 重启两版 odhcpd FD 13→14。增加同时间空等再重启两次，均 13、13、14、14，不能外推长期泄漏。reload_config 合成草稿在缺接收者时返回 2，摘要前移，重复返回 0。原本期待重试能恢复通知，现要求单查下游。#28 之前的 netifd 已经读回文件比较，预演两侧同样跳过同值发布，#28 缩小比较缓冲。首次从远端 Git 取父提交缺对象，改用本地固定归档。冻结无 PGO 构建显示 release 完成，Cargo 后台清理无关 debug 增量目录报权限错误，未手工清理，独立检查 ELF 和实际运行。所有预演使用相同干净发布根。

## F14 板上交叉验证

[单变量 R2](pair.csv) 两侧原回调、同一研究总线，#28 前后 10 步在地址和发布上完全一致，首次计入共 6 次 inode、4 种内容。父版 main.rs 4608 已整文件读回比较，新版分块 1024 B。不能归功于 #28 首次避免同值写入。[D3](board.csv) 中 chainV/H/M 为冻结发版、冻结无 PGO、M 无 PGO，均用同一 M events 和原回调。每侧 5 组各 12，交替 UDP/TCP，0 错答。两台私有上游累计请求 (1,0)、(1,0)、(2,0)、(2,1)、(3,1)。TTL 2 秒后等足 3 秒验证，未声称切换即刻刷新。

U2 两侧四轮对象比较成功，network、dhcp、uci 请求和日志交付均通过，FD 顺序 netifd、odhcpd、rpcd、logd、ubusd，13→14 后持平的现象在板上复现。检查点为重启后 6 秒。C2 两版草稿 rc 2、retry 0、commit 0，后三者摘要相同，缺接收者持续存在，engine.rs 在派发失败后仍更新 baseline。保留兼容性，使用方应单验状态。L2 私有 HTTP 两版返回 9 字节、502、9 字节、65536 字节，验证正文和 cmp。均在 tmpfs，不能代表 overlay 或真实浏览器。

## F15 首租和续租

oracle 发布根的 ip 未按要求命名 veth，改在外层隔离网络创建。单网络两端均无 ACK，改为两个独立 netns 后三组预演成功。追加查询与还原组见 [K2](peers.csv)，V、H、E、V 共四次，同一 M events、冻结 DNS，分别 BusyBox 原回调、研究 v4 原回调、BusyBox 配对回调、恢复 BusyBox 原回调。每组首次和 USR1 后累计 ACK 1、2，地址数 1、1。各验证 resolver 发布和直接访问该 DNS 的 UDP A 记录，未测系统 resolver 选路。H 与 E 单独替换，未叠加。无自动选择器、自然 T1 和重绑。板上发布根未见 veth 模块，不为夹具加载驱动。

## F16 板上重叠与反查

[dualM/E](board.csv) 以两逻辑接口纠正 F04 的同接口局限。8 个事件均同序，四列为 lo 上 v4、v6 地址数（含本地基线各 1）、resolver nameserver 数、v6 接口 PD 数。先撤 v6 时仍有 v4 和 1 个 DNS，恢复后撤 v4 仍有 v6 和 PD，最后退到 1/1/0/0。namesV/H/M 各 24 答，合成 hosts 第一行决定 PTR，调换重载后反查同步变化，CNAME 指向与 EDNS 计数正确。只检查固定包的字段与字节片段，未复现三 PTR 缓存轮转或所有 wire 差异。

## F17 隔离 v6 首次收敛有时失败

[follow.csv](follow.csv) 的 lease62 为预演。更早两次将合成 dhcp 放到应为空的配置目录，被检查拒绝 125，改用私有 /tmp。k6 四次 2 秒时各有 metric 512 和 1024，到 6/10 秒均只余 512。control 前两次复现，关闭私有接口内核 accept_ra 后，H 虽存活却 3 次无地址无默认路由，V 成功。追加八组 rep，首个 V 在 2 秒为 down，6/10 秒有两个地址和两条 metric 512，其他七组从 2 秒各有一个。不能从数量判为同一地址重复，也不能据一次失败给 H 判回归。H 成功组也出现 RS 地址不可用提示。状态受客户端启动时机、内核处理和合成 proto 影响，建议先固定 DAD 完成、RA 相位及 IA_NA/SLAAC 来源再验。未拿此场景接管家庭 WAN。

## F18 自然 T1 需要实读租期

[follow.csv](follow.csv) 的 nat 使用 60s 参数，但冻结 DNS 实发 120 秒，35 秒时 4/4 仍只有一次 ACK。延至 68 秒 long 四组均两次 ACK、一个地址，首次与再次查询均通过。E 用替换脚本入口，单独的 T 才计分派。区别于实机楼宇 60 秒短租，不能用 35 秒窗指控漏续租。见 [复跑](lab.md)。

## F19 现网风险与复查

[链路](links.csv) link1 至 link7，WAN 丢弃 177742→202150。五窗每秒增 6.05–6.08 左右，eth0 丢弃、两核 softnet 丢弃和接收错误无增长。相同现象出现在隔离前和冷却后，无法仅凭这些累计量定位包型或换算应用失败。无线 associated 为站数、重试和失败累计、最弱信号、最短连接秒数，聚合不能辨认漫游个体。两次 [IPv6 HTTPS](health.csv) 超过 1 秒，slot 24/630 同轮 LAN 2.411/2.669 ms，IPv4 72.182/64.659 ms。两次均在低扰动窗，未测独立连接阶段，外部路径和本机调度尚不能排除。

[内存](memory.csv) gateOK 至 finalpost，SUnreclaim +468 KiB，Shmem 同为 112 KiB，Slab +536 KiB。最后一批前后 78552→88820 KiB 可用。长期持有量与页缓存回收不能靠这一轮分离。无 PSS 时保留 null。未跟踪精确唤醒次数，ctxt 不能替代。两段 30 分钟、三段 20 分钟为 V 描述性窗口，未扣端点开销，无候选整机 AB 结论。

## F20 两个地址的来源

[wait0V](follow.csv) 防止 tentative 时启动，八轮均立即就绪。首个 V 仍从 0 变到 2，started、unbound、bound 中最后一次带一个 ADDRESSES 和一个 RA_ADDRESSES，另有两项 RA_ROUTES。其余七轮记录 ra-updated、一个 RA 地址且没有 DHCPv6 地址。双地址有两个不同配置来源，不足以判定重复发布。经标准输出观察到的回调仅为下限，等待和包装都会扰动时序。保持 #31 选装。

## F21 组合与还原

[combo0V 至 combo4V](follow.csv) 五个 oracle 私有网络 V H B E V。原版、仅 v4、v4 加两份回调、仅回调、还原。每次 ACK 1→2、单地址、两次 DNS 成功。离线校验脚本核对 netifd、两份回调和两次客户端映像。这是 v4 交互兼容性证据，v6 回调未在此激活，不是选择器或现网收益验收。

## F22 大列表与末项变化

Oracle 的 [14 步](large.csv)用 #28 前后两个 ELF（此处 V/M 是 before28/after28），非真实家庭基数。两边 128 项 2854 B 原序、同值、改末项、逆序、外部覆盖后修复、撤销、恢复逐次与期望比对，退出 0。同值 inode 11 保持，其余变化时更换。撤销文件长度为零。维持 F21 之外独立的 resolver 判断，免写不能归功于 #28。未测 128 个上游的实际服务或通知次数。用 [lab.md](lab.md) 的 lab 加入 night_pair.sh 生成的两个 ELF，Oracle 执行 `sh "$T/night_large.sh" "$PWD/lab" "$IMAGE"`。

## F23 首段 X4 改用逐进程口径

[mem00–17](series.csv) 17 段 8.5 小时。原 [分组表](anon.json) 的 other 混入内核线程，遇一项缺值整组返回 null，跳过该组只得 +312 KiB。改为先逐进程取有效值，每端 24 个，4772→5088 KiB（+316），未消除共享匿名页重复。logd 同代 704→1004，17/17 增长，84 次次缺页与 75 页增量量级接近。仅约占可用下降 7%。伙伴系统按 4 KiB×Σ(块数×2^阶) 得 −4256 KiB，与 MemAvailable −4280 同向，非独立支出。同期 SUnreclaim +176，Slab +144，Cached 和 Shmem 持平。按可用下降减可见匿名及不可回收 Slab 仍差 3788 KiB，仅粗差，非守恒式。mem13→15 可用恢复 3852 KiB 而 logd 增 36 KiB。不能把端点净差当作泄漏率。未同步捕获全部内核页、网络队列和可回收水位。

[复算](../../../tools/ax3000t-field/night_x4.py) 前 11 段 WAN 丢弃 5.857–6.082/s，后 6 段 4.562–4.601/s，对应 WAN 接收包速率范围重叠，eth0 接收丢弃无增。业务负载单独不能给出固定丢弃比例。未获取包型。
