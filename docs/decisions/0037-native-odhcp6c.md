# 0037：原生 odhcp6c 的兼容边界与 RA 刷新语义

状态：仅适用于独立选装的客户端，不改变发布镜像或现有 C 路径的默认行为。
不是设备验收或部署批准。基准是 AX3000T v0.4.1 中的
`odhcp6c=2026.06.27~10a52220-r3`，启用 ubus。

## RA：路由身份不含偏好，偏好变化不是刷新

[实机记录](../reviews/ax3000t-field/RESULTS.md)和
[已知问题](../UPSTREAM_KNOWN_ISSUES.md)中的 `ra_holdoff=60` 是用户针对
某条上游的配置，不是固件默认值。保留 `-m` 秒数和默认 3 秒。
对同一接口，路由键为规范化网络、长度和下一跳（直连与经由路由器区分）；
偏好和默认路由的 M/O 标志是可变属性。只有身份、属性相同、两个寿命都
没有缩短、均有限、相对**上次已接受**的延长量均小于门槛，才允许抑制。
额外保护：某一时钟仍在延长且旧剩余值不超过门槛时立即接受，避免短寿命
被连续压过到期；未变化的零 preferred（DNS）不触发此保护。
零寿命撤回、恢复首选、新前缀和实际属性变化不走限频。门槛不是等待上限，
也不是保证接纳任意延长的滑动窗口。绝对期限使用单调时钟。

- 在 1,800 秒的默认路由上，10 秒后由 Medium 变 High：原来仍为
  `1790,512`；现在立即变为 `1800,384`。相同 M/O 刷新继续限频，
  M/O 切换原位更新而不是留下两条默认路由。
- [RFC 4191 §2、§3.1](https://www.rfc-editor.org/rfc/rfc4191.html#section-3.1)
  的 Type C 主机按路由信息选项处理。有效的零长度 RIO 覆盖报头；
  先求出单一有效值再更新，避免同一报文先改回、再改出一次假变化。
  保留报头保留值按 Medium、RIO 保留值忽略的区别。
- [RFC 4861 §6.3.4](https://www.rfc-editor.org/rfc/rfc4861.html#section-6.3.4)
  要求更新与撤销路由器有效期。客户端仍保留 OpenWrt 的有限刷新合并，
  这不是声称每个 RA 都逐次更新本机记录。30 秒 TTL、每 10 秒一条、
  门槛 60 的回归必须续上；较长寿命的微小延长仍可能少记不到一个门槛。
- [回归](../../components/odhcp6c/src/ra.rs)包括有限状态穷举、
  默认路由和前缀短寿命、撤销、来源与截断检查。
  [独立上游对照](../../tools/testsrc/odhcp6c/verify.py)锁定四个差异的双方值。

## 协议、输出与恢复

1. 用 [RFC 9915 §18.2.11](https://www.rfc-editor.org/rfc/rfc9915.html#section-18.2.11)
   校验 Reconfigure：忽略其事务 ID，但不省略所选服务器、客户端、目的地址、
   认证及重放检查。只有完整认证后才提交 RKAP 计数器；密钥随服务器绑定，
   不接受未设置密钥时的隐式全零值。旧配置令牌模式按其明文令牌合同保留，
   不为它虚构密码学重放保护。按 [§18.2.6](https://www.rfc-editor.org/rfc/rfc9915.html#section-18.2.6)
   由 Reconfigure 引发的 Information-request 带 Server ID；普通无状态
   请求不带。信息交换不能推迟 T1。为了 OpenWrt 互通继续支持原有
   Server Unicast、UseMulticast、`-U` 和既有请求项，不能据此称为
   完全遵循新标准。回归：`server_bound_replay`、`rfc2202_hmac_md5`、
   `authenticated_commands_are_serialized_and_information_cannot_mask_t1`。
2. 按 [RFC 6603 §4.2](https://www.rfc-editor.org/rfc/rfc6603.html#section-4.2)
   对 PD Exclude 做按位拼接和填充校验，覆盖跨字边界，不保留主机位垃圾。
   按 [RFC 7598 §4.3](https://www.rfc-editor.org/rfc/rfc7598.html#section-4.3)
   将实际 DMR 前缀写入 ubus，而非 C 的全零临时地址；脚本原本已正确。
   订阅者看到的该字段会改变。回归：`pd_subnet_id_bits`、
   `s46_suboptions` 和三份逐字节修正检查。
3. 单所有者按固定预算轮转。租期到期优先于同时到达的 Reply；停止优先于
   重启、续租和旧描述符的就绪事件。退避使用绝对时刻，熵读取失败不消耗
   尝试次数；同一到期时刻不能自激重复发送。保留五个最佳候选而不是让
   满容器时的低分项永久挡住高分项。超长、重复、无效或无法安全表示的
   外部值可能比 C 更早拒绝；不复制溢出、半写状态或无界等待。ubus 配置
   先完整校验再提交；总线中断时协议继续，最迟每 30 秒重新尝试连接，
   不承诺补发断线期间的历史通知。回归见
   [调度模型](../../components/odhcp6c/src/simulation.rs)和
   [控制面](../../components/odhcp6c/src/bus.rs)。
4. 保留现有脚本路径、设备名和动作、继承环境及关键日志。延迟脚本改为
   有界快照，替换活动脚本一般先发 TERM，宽限一秒后才强制结束直接子进程
   （RA 或正常续租遇到已启动的 `bound` 时共享一个合并窗口，见下文）；
   其自建后代不由客户端接管。启动失败有限重试，非零退出不重放副作用。
   代价是重叠事件的精确时间、子进程数量、部分调试文本和错误计数
   可与上游不同。守护化使用重新执行与 setsid，避免 fork 后执行任意 Rust。
   回归见 [hooks](../../components/odhcp6c/src/hooks.rs)。
5. 续租/重绑显式撤回最后一组 IA 时，先保留一次性 `Withdrawn` 投影。
   这与自然到期不同：即使其它地址也归零，`updated` 仍应把零寿命的
   `PREFIXES`（含 class、excluded、T1、T2）交给脚本。原候选在此错误地
   改发 `unbound`，上游差分与调度器回归 `withdraw_final_delegation_before_rediscovery`
   确认并锁定了修复。按 [RFC 9915 §18.2.10.1](https://www.rfc-editor.org/rfc/rfc9915.html#section-18.2.10.1)
   在该投影后不再把零寿命前缀当可续租、可释放的资源：部分撤回时下次
   只续约仍有效的绑定，全部撤回则重新发现，不沿用 C 中可能残留的旧时钟。
   对应故意不同的是**下一次**发包，不是丢掉撤回事件。
6. 将 SLAAC 接口标识符与同一接口的 RA 表绑定，不与 DHCP 事务或
   载波周期绑定。上游 `ra.c` 只在尚无标识符时生成它。初版 Rust 在
   短暂掉线后重新抽取随机值，旧地址却仍在表中，导致同一前缀重复占位，
   撤回时也无法命中旧地址。首次取值失败仍需重试；接口真正删除时
   由监督程序启动的新实例重新获取标识符。对照包括 20 轮载波变化、
   其中 10 轮同批处理，以及延长、撤回和到期，见
   [载波恢复实验](../reviews/odhcp6c/README.md#carrier-recovery)。
7. 不用 APK `replaces` 抢占入口：离线卸载证明即便先恢复原字节，
   删除替换包仍会让入口消失。改为并存包、显式选择和恢复，之后再删包。
   检查 [安装/恢复回归](../../tools/testsrc/odhcp6c/package.py)。
   固件成本上升，不将此候选改成默认，也不把脚本层节省重复归到协议层。

对应调用方、实测、命令、不能离线证明的边界和回退条件见
[证据与覆盖](../reviews/odhcp6c/README.md)。若更换客户端版本、RA 策略、
ubus 字段或脚本合同，重新跑对应差分和设备准入，不沿用本次结论。

## #39：同一链路上的 RA 触发重取，不为已具备的输入再等十秒

[原报告](../reviews/odhcp6c-first-connect.md)记录的是隔离环境的 TCP 时序；
这里验证到**脚本发布边界**，不把这两个量相等看待。报告提交 `84e1ec34`
与 `676fdd97` 的客户端、上游对照器相同。

**保留先截断再限频。** 路由寿命 1800 秒，PIO 和 RDNSS 为 5400 秒，
相同 M/O 和前缀的两份通告相隔一秒。固定 C 版比较 5400 与剩余 1799，
判为改变后才截断；Rust 比较有效的 1800 与 1799，按 60 秒门槛抑制。
这是有意差异。不为了叫醒回调而把每个冗余公告变成一次更新。
[上游差分](../../tools/testsrc/odhcp6c/verify.py)锁定第二次 changed：

| 条件 | C | Rust |
|---|---:|---:|
| 默认截断，holdoff 60 | 1 | 0 |
| 同输入但 `-L` | 0 | 0 |
| 不带 RDNSS | 0 | 0 |
| holdoff 0 | 1 | 1 |

**修复的是等待逻辑。** 已有绑定收到带 M/O 的新 SLAAC 前缀后，会主动
释放并重新获取。此时 RA 已到，新的有状态绑定不应再靠碰巧出现的第二次
`ra-updated` 消除十秒等待。用 `Reacquiring` 表示这一轮；仍有有效的
M/O 路由与 SLAAC 地址时，新的 `bound` 即时入队。再次增加前缀不丢失这一
状态；失去默认路由/全部前缀、载波变化、显式重启或完成绑定会结束配对。
其它初次绑定、无状态 `informed` 和尚未启动的快照合并规则不变。

仍通知 ubus 的 RA 订阅者。若同一次轮询已确定释放旧绑定，不启动即将作废
的旧脚本，而由 `unbound` 接替。已绑定同时有 RA、或重新获取时同时有
DHCP 就绪的窗口，先处理新输入再服务到期快照。自定义脚本也能观察到这项
顺序差异。仍保留一个活动子进程、一份待处理快照；子进程未退出
或启动失败时不能保证马上执行。未改变重试、租期、DNS 寿命、默认 C 客户端
或消费者的 `bound` 先 down 后 setup 合同。

**反例与复查。** [调度回归](../../components/odhcp6c/src/simulation.rs)
用生产调度器、假传输和单调虚拟时钟，真实启动本地记录脚本。t=2 已绑定，
t=4 新 RA 触发释放，t=5 再收相同 RA 和 Advertise，t=6 重新取得 IA。
修复前脚本期限为 t=16；修复后在 t=6 已交付带新地址、SLAAC、默认路由
及相应 DNS 的 `bound`。双 RA、单 RA、无 RDNSS、`-L` 和零门槛五组
均仅观察到 `unbound → bound`，到 t=22 无第二次拆除；另测载波、显式重启、
撤路由、撤前缀与增加第二前缀。普通测试 45 项通过，外部资料驱动的一项
由下述 verify 单独执行；原 77 组、244 条转换、259 个 ubus 投影仍受检。

**复审：已经开始执行的绑定不能当成待发布快照。** 在 `dcffd097`，
将第二个 RA 移至 t=7，并只把默认路由偏好从 Medium 改成 High。若 t=6
的 `bound` 仍在执行，实测第二次启动的动作也是 `bound`。按
[WAN 合同](../contracts/wan-dhcp-events.md#v6-input-and-effects)，
这会再次请求 down，而不只是更新路由。现在排队的绑定仍能与 RA 合并；
已启动的绑定遇到单纯的 RA 更新则保留最新的 `ra-updated` 快照，不重放
`bound`。这也适用于非重取路径。正在运行的脚本最多先等一个现有 RA
合并窗口（1 秒），后续 RA 不延长它；到期再按原规则发 TERM、宽限一秒
后强制结束。撤回和停止不等这个额外窗口。以上为调度期限，不保证实时性
或任意用户脚本已成功完成。

`running_bound_does_not_replay_teardown_on_router_refresh` 通过 FIFO
在真实本地脚本已记录动作但未退出时推进虚拟时钟，不依赖固定的 sleep。
退出和未退出两组均检查偏好变化得到指标 384、`-m0` 重复通告得到 512，
动作均为一次 `bound` 后接一次 `ra-updated`。另四组覆盖 `-m60` 抑制
冗余更新、忽略 TERM 时连续变更仅发布最终指标 640、撤回和停止抢占。
验证对象是调度器、真实子进程和脚本输入，不是线上接口或 TCP。

按[离线依赖和 SDK 环境](../reviews/odhcp6c/README.md#reproduction)，在
x86-64 主机和 Filogic SDK/QEMU 环境各跑一次（最后一条仅后者）：

```sh
m=components/odhcp6c/Cargo.toml
sh tools/cargo.sh test --locked --manifest-path "$m"
sh tools/cargo.sh clippy --locked --manifest-path "$m" --all-targets -- -D warnings
# 主机：
python3 -B tools/testsrc/odhcp6c/verify.py "$SOURCES"
# SDK/QEMU：
python3 -B tools/testsrc/odhcp6c/verify.py "$SOURCES" --target --stock "$V"
```

这不是首次 TCP 缩短十秒的实测。仍需在报告的隔离拓扑，分别用原回调和原生
消费者，对齐首次成功、之后的失败、持续可用、实际路由和回调时间轴；对端
应答较慢、前缀或路由过期、DAD 和 netifd 执行均能改变端到端结果。
不据此接受设备、切换默认客户端或部署。

## 运行中的首次绑定遇到续租

`4e099f8d` 中，首次 `bound` 已记录地址但子进程还没退出时，收到同地址的
Renew Reply 会再次执行 `bound`。原 C 调度器也能产生这个顺序。原
`dhcpv6.script` 和选装的原生 [WAN 回调](../contracts/wan-dhcp-events.md)
收到 `bound` 都先撤销接口再设置，收到 `updated` 则直接更新。因此这里有意
改变重叠时的脚本动作，自定义 `-s` 脚本也会观察到差异。

- 尚未启动的首次绑定保留 `bound`，使用最新快照。已经启动后，续租和
  Reconfigure 产生的 `updated` 保留其动作，和 RA 刷新共享同一个最长一秒
  的等待窗口。脚本启动不保证已成功发布，仍给第一次设置留下完成机会。
- 若更新中出现零寿命地址或前缀，直接进入原有 TERM 宽限期，不额外等待。
  `unbound`、`stopped`、`rebound`、ubus 通知以及协议计时保持原有行为。
- 服务器撤回全部地址和前缀后，客户端立即忘掉旧租约。此时只带路由的 RA 若替换了
  还没执行或没执行完的回调，单靠新快照会得到空的 `ra-updated`。原脚本和原生 WAN
  回调都忽略它，旧配置会留到下次更新或到期。现在 RA 接替未完成的撤回时仍发
  `updated`，带上零寿命的 `PREFIXES` 和最新路由。`bound`、`rebound`、`unbound`、
  `stopped` 会整体替换配置，不需要补发。撤回前已执行完的回调不重放。

`renew_during_bound_does_not_replay_teardown` 通过真实子进程和 FIFO
控制第一次回调的退出时机，检查尚未启动、已退出、仍运行、忽略 TERM、
全部撤销和仅撤销前缀六种情况，并核对传出的地址与寿命。它验证调度顺序，
实际链路可用性仍需用真实回调和客户端测量。

`router_refresh_keeps_an_undelivered_withdrawal` 分别让首次 `bound` 和撤回自身的
`updated` 停在执行途中，再送入两次仅含路由的 RA，核对收到的动作、`PREFIXES`
和最后一条路由。后一种情况在 `4e099f8d` 上也会丢失撤回。

## 只给前缀的服务器：在同一轮 Solicit 里重发

服务器的 Advertise 没有地址（或没有前缀），而对应模式是 `try` 时，客户端要去掉这一项再发一次
Solicit。原版沿用同一事务：保留 XID 和起始时间，立即重发，重发后的第一份 Advertise 直接采用。
初版 Rust 新开一轮，重新抽取最多 1 秒的初始延迟，再等 1 秒以上的收集窗口。

在只下发前缀、地址靠 SLAAC 的上行链路上，每次连接都会走到这里。AX3000T 上从 `started`
到取得租约，原版为 1.6–2.1 秒，初版 Rust 为 2.9–3.7 秒。现在与原版一致；
所有 IA 都被去掉时仍转为 Information-request，从 Request 阶段的备选服务器退回时仍新开一轮。
原有调度测试把初始延迟设为 0，也只用了 preference 255，因此没有发现。

补发尚未发出时，不接受对上一份 Solicit 的应答。否则同一批读到的第二份 Advertise 会让客户端
跳过补发、直接 Request。C 先发送再读下一份，所以不会跳过。补发之后才读到的旧应答 XID 相同，两版都会采用。
回归：`access_network_workaround_keeps_the_transaction`、
`access_network_workaround_is_not_skipped_by_queued_offers`。
