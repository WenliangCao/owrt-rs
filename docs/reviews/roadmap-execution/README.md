# 执行 #23：离线工程、反证与剩余验收条件

[生产改动与正确性](#生产改动与正确性) · [主机成本](#主机成本) · [其余候选](#其余候选) · [17 项账本](#17-项账本) · [复现](#复现)

**结论**：先改已有消费者和配置生产者，不另装常驻程序。交付的是
netifd 的续租与 resolver 路径，以及 S4 对已满足列表的窄判定。
其它原型不接管业务。没有连接实机、运行网络服务、构建可刷写的固件，
也没改变发布配置、冻结产物或恢复件。这里的路由是**配置项**，不是转发的数据包。

## 分界与输入

- [调查 #23，修正版](https://github.com/WenliangCao/owrt-rs/tree/3efe074e8b61caad5f8af0f27e48c454a9d83618/docs/reviews/rewrite-discovery)
  的 M 是 `f6c19c19`，不是此处的主线；V 是已发布 v0.4.1 `0779ba25`，
  O 是同型号 OpenWrt 25.12.6。复核中发现早期 `against_release` 列把 496 个
  Rust 文件全部判成新增。按路径、Git blob 独立核对后，由原作者在 #23
  更正为 361 同、109 改、26 新，另有 3 个旧文件不再出现。**没有用这个列
  推导调用频率或优先级**。对修正版重新执行了整组离线实验，见下方复现。
- 这里的原版是 `98ac07f5d60b0ca0d619a31575445569624ba326`（下称 B0），
  已有 #19 失败恢复、#22 前缀边界、#24 CI 和 #25 netlink 缓冲复用及可选
  mt76 补丁。没有把这些工作、#17 或 V 的历史收益算给本次改动。
- 先开了[实机包 A #26](https://github.com/WenliangCao/owrt-rs/pull/26)，
  再开始此独立 B 分支。复核到 A 的 `12b0edb2`，有观测工具改进，尚无可纳入的
  本次设备 A/B 数据。B 不依赖 A、本地未合并路径或 #23 合并，运行时不读本目录。

## 生产改动与正确性

### R6 / R4 共用的接收端

原来的 `apply_proto_link` 先复制完整旧 IP 设置，keep 时再复制一份；每个
gateway 及 routes/6 元素都线扫本轮尝试和旧列表，成功后再 retain、push，末尾排序。
删除和 updated 还各自从头查找。源路由扩张必须保留，但这些重复工作不必保留。

1. 只在 keep 时从当前租约复制一份输出。地址处理借旧值；处理前缀时旧值仍留在
   接口中，不能用 `mem::take` 留个空洞。前缀委派可更新 assignments，不重写
   proto_ip；随后重借快照，把错误列表、系统调用与协议数据拆开借用。旧状态仍可
   供错误恢复及 stale 比较。目标主机路由直接在成功时登记，不克隆整个接口 IP 集合。
2. [Renewal](../../../components/netifd/src/proto_routes.rs) 只看同 ifindex、同名
   L3 的已排序旧表。顺序命中消费整个同键段，返回第一项；乱序命中用下界，
   首次才分配剩余旧项数目的 bool（每项一字节）。旧表无此键则无须记录。
   第一次**尝试**就占用，失败也一样；后续同键出现不能再拿旧租约作免写凭据。
3. 内核请求仍按输入顺序。成功或被策略禁用的项才登记，失败不抹去先前成功。
   按序直接 append，乱序二分插入或替换整个相等段。已排序前提来自空表、
   静态配置发布和 `reload_ip` 的 sort，过期 retain 不改变次序；协议和
   `target_route` 都经同一个登记函数，debug 构建检查旧表。
4. 保留三套不同判据：vlist 键加非键属性决定可否免写；实际表号、IPv6 默认
   metric 等决定内核是否已替换；原 Rust 的双向成员关系决定 IUF_ROUTE。
   同位置相等只作**存在**证据，不等退回原查找。不要把 nexthop 或 flags 的
   变化直接当成需要删除新路由。按序同键续租的这些扫描变成线性；乱序插入仍可
   二次搬移，错位的撤销及成员检查仍可二次扫描，不是最坏情形线性算法。

**证据层次**：

- [有限差分](../../../components/netifd/src/proto_routes.rs)：4 份旧表 ×
  2 种 keep × 2 种设备关系 × 8³ 个三次输入 × 8 个失败掩码 = 65,536 条轨迹。
  对照旧的顺序查找、成功替换、原顺序撤销和成员变化。覆盖旧表同键、失败后重复、
  默认表、源、flags、IPv6 默认 metric、host-local、v4/v6；不是所有长度或真实 ACK 的证明。
- [实际处理函数差分](data/entry.csv)：[提取器](../../../tools/roadmap/entry.py)
  将 B0 和本分支实际 `apply_proto_link`、`target_route`、`set_delegated_prefixes`、
  resolver 发布及其辅助函数原样编入临时 crate。用[同一驱动](../../../tools/roadmap/entry.rs)
  编码 blob，固定时间，以记录器替代 netlink、claim、事件及下游 PD 应用。
  4 个初始状态 × keep × 默认路由策略 × 7 个失败位置（含不注入）×
  5 步 = 560 步/架构；并非每步都有足够多写入触发故障。包括 gateway 与 routes
  重键、坏 gateway、同名设备换代、host route、撤销、resolver 文件人为漂移。
  比较完整有序请求、状态、错误、前缀、事件、返回值、临时文件内容和 stderr。
  两端各自旧新相等，主机和 AArch64 的 1,132,710 B 状态轨迹也相同。
  只在临时副本分别删设备门、漏记一个成功下一跳、错判链路本地地址，
  三个主机变体均须编译运行且改变轨迹才算检出。没有启动真实守护进程。
- [固定上游 C](data/keys.csv)：从 netifd `cbb83a18` 的 interface-ip.c/h
  提取原 route_cmp、keep 表达式及 DNS 打印器；仅替代容器迭代，SDK 静态编译，
  再与两种 Rust 目标比较。16×16 个 IPv6 单字段变化对的**键相等性和保留决定**
  各 256/256 相同，限已启用、未过期、普通数值。特意保留两项反例：
  MTU 和 METRIC 在 Rust 内部以不同位次编码，两种相反排列的比较符号与 C 不同。
  这在 B0 的 `interface::route_order` 已存在；本次既不改排序器也不拿该差异
  断言整个状态输出与 C 相同。上游可先删再装，Rust 沿用替换及失败重试约定。
  此处没比较整个 C 事件循环、真实内核、地址族混合排序或跨时刻的过期边界。

### F / DNS 消费端

[resolver](../../../components/netifd/src/resolver.rs) 借用设备名，直接写入结果
字符串，不再为每条记录构造临时字符串。每次仍打开实际文件，以固定 1 KiB 栈缓冲
比对到 EOF，避免按外部文件长度再分配一份。短读不是 EOF，遇中断重试，打开或
读取失败仍尝试旧的临时写入与 rename。若内容匹配，不主动改变文件时间。
输出字符串和 UP 接口排序仍占内存；超过一页时可能多做 read。没有把输入相同
当成上次发布成功，不跳过 DNS 通知或实际重载；不提供并发写者的原子快照。

C 打印器对 v4、fe7f、fe80、febf、fec0 和搜索域逐字节比较；Rust 另验
dns_metric、设备回退、config 优先、no_dns、短读、中断、读错、截断、超长和
边界尺寸。C 用 CRC，Rust 延续 B0 的精确比较，非声称两种检查在碰撞时等价。

### S：文件已满足也要保持 live 修复

见[决策 0035](../../decisions/0035-s4-idempotent-p1l.md)。
V 与 B0 的 `owrt-s4` 脚本哈希相同。不是匹配整份配置模板，也不是一律跳过提交。
[34×3 例](data/s4.csv) 用 V 的 BusyBox ash 分别跑镜像的 Rust UCI（V）、
C 回退（C）、本分支 SDK 构建（M），均是实际 CLI。只替换临时目录、配置和模块路径，
`configure` / `reload` 调用文件对账；live 函数替成标记，不读写无线状态。
比较退出码、三份文件、delta、重试结果、是否走 live，并核对 guest renameat 与 fsync。

- 稳态和 reload 都是 **15→11 次 UCI**、wireless 的同内容 303 B 发布和一次 fsync
  **1→0**，两个 commit 都保留。不是 #23 的理想化 15→1：先用 show 代替 get，
  省三次删除和三次追加，多一次 changes 检查和一次 burst 后的 show。
  BURST 单独漂移仍写回。
- 初次 14→15，后缀不符通常 +1，后缀吻合但已有无关 pending 或 changes 失败 +2，末读失败
  15→18，stock/off/无 5 GHz 不变。若只分命中与 +1 错失，调用数临界命中率
  1/5；若错失全是 +2 则 1/3，全是 +3 则 3/7。不是墙钟或闪存磨损的临界值。
- 覆盖匿名 radio、自定义值、额外/重复/乱序项、标量、带空格及通配前缀、
  提交失败与重试。另在首读之后和 burst 设置返回之前，各让另一写者替换同一列表
  或写入无关字段，分开验证暂存与提交。表中 calls 只数 S4 调用，发布与 fsync
  也包括夹具写者。不能从少一次逻辑发布推算擦写周期、启动或联网时间。
- **反例**：初稿 `803f9c96` 只看初读和 pending。待提交列表为空不代表没有
  写者已提交。首读后提交同字段，或 burst 返回前暂存/提交同字段，三套 CLI
  都会保留外部值 `extra=1` 却漏掉三项受管值，仍返回成功。现只在 burst 后
  再次核对实际有序列表成功才省去追加；不符或读取失败即修复，三种交错均与
  B0 一样保留独立值和三项后缀。回放脚本另在临时副本保留末读但压制修复，
  要求 3×3 个负控都正常退出且确实漏掉三项，不能只靠命令数量判错。
  **这不是事务**，最后一次读取之后的其它写者仍须串行化。

## 主机成本

[原始计时](data/routes.csv) · [单次分配计数](data/allocation.csv) ·
[resolver 原始计时与计数](data/resolver.csv) · [全部 21 行汇总](data/summary.csv) ·
[另一轮同源汇总](data/repeat/summary.csv)

x86-64 Linux，AMD EPYC 9V45 虚拟 CPU，绑一个可用 CPU；不是独占机器。
原路径 A / 候选 B，8 个 block，偶数 ABBA，奇数 BAAB，每个 block 先用相同顺序跑
A/A。每侧取两次均值，表列各侧中位数，另列 A−B 配对差中位数。只有 8 个配对差
**全部**严格越过同一工作负载最大绝对 A/A 差才给方向，否则 unresolved。
比较使用导出数值的精确分数，显示才四舍五入；不是置信区间或分布尾部估计。
两次采集都保留：这里只对两次均过门的计时作归因，不能拿较快的一轮覆盖较慢的一轮。

|输入|A → B（µs/次）|配对节省 µs|最大 A/A µs|分配含重分配 次|累计申请 B|
|---|---:|---:|---:|---:|---:|
|32，按目的展开|8.11 → 2.93|5.35|1.20|10 → 5|17,600 → 5,311|
|128，按目的展开|93.97 → 15.51|77.24|17.53|14 → 7|66,880 → 22,303|
|512，按目的展开|1,364.54 → 95.82|1,269.07|177.14|18 → 9|269,632 → 90,271|
|128，保留并按键续租|122.95 → 11.76|111.32|34.03|9 → 1|55,968 → 11,264|
|128，只来最后一条|0.72 → 0.27|0.46|0.05|3 → 2|11,968 → 480|
|32 接口 resolver|8.40 → 5.03|3.34|1.95|237 → 13|15,879 → 6,612|

- [路由投影](../../../components/netifd/examples/renew_routes.rs) 模拟已解析、安装成功的
  路由及必要的旧表复制，断言最终表和写入、删除数、updated 相等；不含 blob 解析、
  实际内核、完整服务事件循环、日志和后续消费者。每 4 个来源共享一个目的，
  **不是预排序**；逆序、首次、撤销、漂移、重复和 0/1/2/4/8/16 条也都在表内。
  从零开始的 128 条不可能省掉旧表复制；仍可省掉 seen。空、1、2、8、重复等
  计时至少一轮未过门。两轮 128 条初始绝对值差得很大（另一轮 153.30 → 20.09 µs），
  说明不要把约 6 倍写成整机、整次续租或 A53 的加速倍数。
- [resolver 投影](../../../components/netifd/examples/profile.rs) 包含临时文件打开、
  生成、读回、相等验证；不含改写和下游查询。32 接口这一轮最小配对节省
  1.76 µs 小于噪声 1.95 µs，**时间未决**；保留理由是分配数、申请量和外部
  文件读取上界，而非这个点估计。申请量是分配器请求字节的和，重分配按新大小
  计；不是峰值、RSS、PSS、软缺页或能耗。
- 验证器本身也有门：不完整、重复、错位或分配样本漂移须失败。
  早期实现对已有键直接二分；小输入和重复键不划算，
  所以现在有顺序首项消费、尾项快速路径和延迟分配。早期探索不用作最终收益。

## 其余候选

**R4 / R6 生产者**：[离线回放](../../../tools/roadmap/wan.py) 仅在临时副本改动
V 的脚本。记录器取代 ubus，动态协议关闭、ND 路径重定向、用户 hook 替成有限
字段观察器。R4 在原来的命令替换中 source 固定 ipcalc，去掉外部 basename，
不是省掉网关判断。R6 仅在 class 出现时求 IAID，预收集直连前缀，再按字面匹配。
这仍然有字符串扫描，非声称 shell 线性。47 个输入的 JSON 字节、消息次序、
所选观察字段和合成文件状态都与原脚本一致。[明细](data/wan.csv)：

|事件|helper|hook 内 guest clone|hook 内 guest execve|JSON / blob B|
|---|---:|---:|---:|---:|
|v4 renew|5→1|4→4|3→1|353 / 428|
|v6 updated|4→2|7→3|4→2|520 / 612|
|v6 bound，撤销后安装|5→3|9→5|5→3|590 / 696|
|v6 class，bound|5→5|9→9|5→5|590 / 696|
|v6 32×4|4→2|7→3|4→2|17,077 / 19,984|

helper 是包装器观察到的总数，guest 计数只看外层 ash 的 QEMU 跟踪，不含独立
客体的全部子孙，不能相加。少 helper 并不保证少 clone。两个生产者由上游包提供，
不是本仓库的常驻 Rust 服务。原脚本中还可能有用户 hook、6rd、ZONE、锁等待、
动态子接口或取消争议。这里既不覆盖也不改写这些安装路径。

[旁路计划器](../../../components/netifd/examples/wan_plan.rs) 只读显式参数。
借用输入，有序源展开直接写 blob；限定 32 个字段、16 KiB 参数、320 条路由，
每个输出 payload 超过 64 KiB 拒绝，这个最后检查不是分配器峰值上限。
遇到不在合同内的上下文应在任何发布前回退。样本中，SDK
[调用 V 原始 libblobmsg_json](../../../tools/roadmap/blob_oracle.c) 的带根属性结果
与主机和 AArch64 各 44/47 个计划逐字节相同；另 3 个涉及 RFC7278、ND、fake route，
两种目标均明确拒绝且不输出第一次撤销。还有 8 个独立缺失上下文、格式或上界负控。
包括两个 129 项 v4 列表分别截到 128 后加默认路由得 257 项，32×4 的 v6 仍输出
128 项。不能由这些样例推出任意输入与上游等价，故没有安装、接管或双发。

**P**：[18 个干跑组合](data/steering.csv)（32/128/512 个合成 PID、模式 0/1/2、
flows 0/128）用 V ucode 脚本，只读假 proc/sys，去除执行器。读回方案在稳定时
7 个意图降至 0 或 2，漂移后为 2 或 4；PID 代次和 ifindex 改变须中止重扫。
每轮可执行链接探测**一个没少**，非目录文件打开 11→29。非零
[rps_flow_cnt 的写入](https://github.com/gregkh/linux/blob/v6.12.112/net/core/net-sysfs.c#L901-L955)
还会重建表，不是数值相等就可跳过。无净收益证明，不缓存 PID，不在 netifd
事件循环增加扫描。

**U**：[LuCI 四个原面板的 load](data/status.json) 在 Node 受限模式下只调用读取，
不渲染、不访问网络。初次/后续 × 16 个隐藏组合，常值结果、UCI 次序相同。
同轮同身份共享 board 后 8→7，连 info 一起共享可到 5；测试隔离副本、切身份、
失败、取消、重叠刷新。**第一个成功会掩盖第二个失败**，易变值也从多个时点
变成一个。拒绝透明合并；以上是逻辑读取，不是 HTTP 往返数或页面完成时间。

**L**：[冷页模型](data/log.csv) 以 2 MiB arena、32 B 头、按 4 B 对齐的 NUL 文本为准，
每页 zlib-1，压不动则保留原页，末页热写，8 B/页索引，逆序逐条验证跨页还原。
扣掉两页解码空间，4 KiB 页、128 B 重复文本可少 1,942,047 B，但 1,023 B
高熵文本反多 4,622 B。16 KiB 页这后一例也只少 3,123 B，还没计 zlib 工作区。
无缓存逐条访问重复文本需重建 54,317,056 或 209,895,424 B，顺序解码仅约 2 MiB。
这不是实际 RSS，也没模拟多次回绕、慢读者及同时在线访问；现有借用视图
无法免费跨压缩页返回。保留 [Ring](../../../components/logd/src/ring.rs)。

**B / Z 体积**：[SDK 构建和成组替换](data/size.csv)。
同一份 V 的归一化 XZ SquashFS 作为容器（去除 dev/console、固定元数据、无 padding），
两次对照都是 10,311,400 B。它与镜像中 10,206,660 B 的文件系统**不是同一件东西**。
每轮检查文件系统长度和改动文件回读；不是可刷写的镜像。

- 给这个容器只换 B0 的 netifd 得 10,324,460 B，换本次 netifd 为
  10,324,744 B，再换 S4 为 10,325,264 B。即这次组合在该代理上**多 804 B**；
  对照初稿 `803f9c96` 复用表中同 SHA 的 10 个 ELF，S4 晚检查使这项组合
  多 120 B。
  两个 AArch64 netifd 都是 1,183,936 B，.text 962,368→962,576 B，
  都无解释器或动态 NEEDED。路径、链接和压缩布局可让数百字节漂移；
  这一级别只记开销，不声称确定的固件余量。额外装旁路计划器还需
  462,936 B ELF、约 170,584 B 组合 XZ，不能靠删 2 个原始脚本抵消。
- 另外给 V 同时换入本分支 netifd、httpd、rpcd、dnsmasq **非发布**构建；
  仅比较 opt=3 与 s，4 个静态 ELF 合计 6,374,328→5,456,848 B，
  组合代理 10,219,644→9,839,736 B，少 379,908 B。
  这是一个值得带去实机的体积杠杆，不是等价的 PGO 产品，更不能直接删掉
  [0017](../../decisions/0017-release-profile-opt3-static.md) 的启动性能约束。
- 复现 #23 的 Z：XZ 128 KiB 和 zstd 256 KiB 比 XZ 256 KiB 分别大 255,492 B、
  1,417,076 B。本次主机 10 次全树用户态解包的子进程 CPU 中位数 XZ 344.24 ms、
  zstd 65.15 ms。不能拿桌面解包代替按需缺页、内核支持、升级或启动时间。
  换编译选项、换压缩算法、删文件的边际可能重叠，**不加总**。

## 17 项账本

行序是执行和依赖顺序，不是复合分数。**B** 为本 PR 的落点；**A** 为
[#26 同 ID 的后续实机门](https://github.com/WenliangCao/owrt-rs/blob/12b0edb2aaf7ec4394d05383286077ca681b8d2e/docs/reviews/ax3000t-field/README.md)，
不是已获授权。历史数字和模型可回查
[原始候选](https://github.com/WenliangCao/owrt-rs/blob/3efe074e8b61caad5f8af0f27e48c454a9d83618/docs/reviews/rewrite-discovery/candidates.md)、
[实验账](https://github.com/WenliangCao/owrt-rs/blob/3efe074e8b61caad5f8af0f27e48c454a9d83618/docs/reviews/rewrite-discovery/evidence.md)
和[已复跑的数据](https://github.com/WenliangCao/owrt-rs/tree/3efe074e8b61caad5f8af0f27e48c454a9d83618/docs/reviews/rewrite-discovery/data)。

|ID|B：实施、反证或保留理由|A：还缺什么|
|---|---|---|
|R6|实施共享消费端；47 例含 128 条多源。旁路原型拒绝三种未覆盖上下文，暂不接管。|真实事件频率、class/ZONE/hook、动态接口、ACK、PD 及恢复尾部|
|R4|同一消费端，不重计；单网关少 4 个 helper 仍有 4 次 clone。保持双列表截断和发布。|实际租期、6rd、脚本回退、首次可用|
|S|实施晚检查；102 组 UCI、9 个负控，稳态少 4 次调用、一次发布。不能据此删除条件等待。|真实命中率、暂存并发、WED/EDCA、生效和重连|
|F|实施 resolver 生成/比较；V 的 20-firewall 已过滤没有地址和数据位的 ifupdate。不能只凭输入重复消除规则、HUP 或恢复。|触发位、实际成功代次、外部漂移和恢复重试|
|C|24 个事务：256 项、8 次提交合成一个进程仍写 53,424 B；只提交一次才降到 6,678 B。packaging/image 的同一路径未见可并的同包提交；RPCD 会话、确认与回滚不合并。|独立于 S 的同事务冗余和介质实际写放大|
|P|18 组干跑，少意图但多 18 次打开，不上线。|进程生命周期、手工漂移、IRQ/丢包/尾延迟|
|U|32 种布局与两类反例；不默认合并读。|是否允许同一快照、实际合批、ACL 与渲染|
|B|4 个 ELF 的 s 候选有净体积差，保留 opt=3 和已接受构建。|同功能 PGO、启动、诊断、TLS、回滚件|
|Z|三种替代压缩代理都更大；保留现有格式。|冷页是否主导，内核及安全升级路径|
|L|8 个表示模型；长高熵反例。保持借用和回绕。|满度、PSS、慢读者及压力下尾部|
|N|#25 已复用热接收缓冲；libnl-tiny 是另一条路径，不能将轻缺页直接折成 CPU。未复写。|W 后残余热点、活跃 socket 数、PSS 和截断|
|W|#25 收录 911 可选驱动补丁，未启用。不由 B 假设管理帧可忽略。|邻居、扫描、各 PHY 模式、漫游、拥塞和自动恢复|
|A|V 的 wpad 脚本按可执行文件启动 supplicant 和 jail；并非已知永远纯 AP。推迟不减镜像。|实际 STA/WPS/mesh 需求、首连与权限域|
|K|V 的 90-crypto-hw-safexcel 加载 crypto_safexcel；只延迟不省闪存。移除四文件 27,592 B 是破坏功能的对照。|硬件消费者、算法可用性、自检和冷启|
|T|历史约 53.5 ms 无归因；不改队列、不引入用户态逐包路径。|隔离上游、PPE 命中、双向吞吐、p99、抖动、J/GiB|
|X|历史仅见 151 项。无表满证据；多放 17,408 项可能多占 4.25–17 MiB 或更多，不扩容。|真实插入失败、每项 slab、峰值和回收尾部|
|Y|[V 已兑现](../../releases/v0.4.1.md) 的无损失组 900 次未命中剩 4 次 >1 s，不能复领；不凭旧尾部改变 TTL、顺序或重试。|区分本地与上游、热冷、UDP/TCP 和租约副作用|

因此先选已有 **netifd 消费端 + S4**：前者同时降低大输入 CPU 和临时申请，
后者直接消除可观察的逻辑发布，两者无新增常驻内存或权限域。大输入并非
已知的日常流量，不能把这个选择称为覆盖整机收益的某个百分比。追求容量时
B 的 opt-s 对照更有价值；若设备首先受无线、中断、热或上游限制，优先把实机预算
给 W/T，而不是继续扩大脚本重写。能耗、热、PSS、网络吞吐/尾部和 NAND 寿命
全部待测，不能用微秒、ELF 或 fsync 替代。

## 复现

使用可执行临时目录、无凭据、无真实网络配置/挂载的隔离 Linux x86-64 CI，
非 root；不从路由器、Mac 或带真实 /tmp/.uci 的环境运行。QEMU user-mode
和 Node VM 不是安全沙箱。路径无空格，预留数 GiB。仅用本地缓存，不运行
固件、真实热插拔、无线命令、服务或远程测试。输入为公开固定文件：

- `$INPUTS/v041.bin` 是 [V 的 sysupgrade 资产](https://github.com/WenliangCao/owrt-rs/releases/tag/v0.4.1)
  （`openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin`）。
  脚本核 SHA 后仅解包临时只读输入树，排除 dev/console。
- `$INPUTS/upstream/` 下两个归档
  `libubox-2026.06.19~7dd12784.tar.zst` 和 `netifd-2026.02.26~cbb83a18.tar.zst`
  取自[上游镜像及哈希表](https://github.com/WenliangCao/owrt-rs/blob/3efe074e8b61caad5f8af0f27e48c454a9d83618/docs/reviews/rewrite-discovery/data/upstream.csv)，
  脚本再次核 SHA。这是源码投影，不冒充含发行补丁的完整产品。
- `$SDK` 为已解包的 OpenWrt 25.12.6 mediatek/filogic GCC 14.3.0 musl
  Linux x86-64 SDK 根目录（含 staging_dir，归档 SHA-256
  `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`）。
  需要本仓库的 B0 Git 对象、锁定的离线 Cargo 缓存、Rust 1.100.1 及
  aarch64-unknown-linux-musl 标准库，huacnlee/cargo 0.103.0-1、Clippy、rustfmt，
  CPython 3.12.16、zlib 1.3.2、Node 24.24.0、QEMU 10.0.13、squashfs-tools 4.6.1、
  GNU tar/readelf、zstd、taskset。正常发布参数环境，不注入其它 profile、target
  目录或 RUSTFLAGS。只对体积代理做路径重映射。

在 B 的根目录，以不存在的输出目录运行这一条：

```sh
bash tools/roadmap/replay.sh "$INPUTS" "$SDK" "$NEW_OUTPUT"
```

[入口脚本](../../../tools/roadmap/replay.sh) 默认绑首个可用 CPU；本次
`BENCH_CPU=4`、TMPDIR 在 tmpfs。汇总的重算只需
`python3 -IB tools/roadmap/summarize.py docs/reviews/roadmap-execution/data`。
两轮时间样本分别在 data 和 data/repeat；时间及构建相关哈希会随环境变化。
不要因另一台主机的计时未过门而降低门槛。

- 主机、SDK/QEMU 各 20 个过滤后的 netifd 二进制测试通过，非全套。
  两端另运行 `cargo clippy --locked --manifest-path components/netifd/Cargo.toml --all-targets -- -D warnings`
  （目标端在 `--` 前加 `--target aarch64-unknown-linux-musl`）。
  `make check-tools` 含轻量 guard、阈值及账本破坏负控；完整离线回放不是默认云 CI。
- 另在 #23 修正版完整历史工作树，以四份本地缓存运行
  [reproduce.md 的首个命令块](https://github.com/WenliangCao/owrt-rs/blob/3efe074e8b61caad5f8af0f27e48c454a9d83618/docs/reviews/rewrite-discovery/reproduce.md)：
  确定性输出和 guest 启动签名相符；33 组排除对照及修正后的 Git 分类通过。
  报告中的 C、Z 历史代理可由该命令复算。
- 工程约束：M-UNSAFE、M-STRONG-TYPES、M-PANIC-IS-STOP、M-STATIC-VERIFICATION。
  业务部分仍为 safe Rust，无新依赖；诊断示例复用既有计数分配器。没有运行
  Miri、目标内核、完整上游网络命名空间或设备端验证。这是 17 项路线执行账，
  不是每个源码文件都已逐行审阅的声明。回退可单独撤回 netifd 或 S4 改动。
