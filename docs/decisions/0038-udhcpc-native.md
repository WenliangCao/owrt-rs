# 0038：原生 udhcpc 的租约归属、时钟与退出边界

状态：仅适用于显式选择 `owrt-udhcpc-use` 的 OpenWrt 25.12.6
AArch64 配置。不是更换默认固件、替换 BusyBox 或实机验收的决定。

## 调用者与兼容面

`/lib/netifd/proto/dhcp.sh` 用 `proto_run_command` 传递名字 `udhcpc`、
独立参数和继承环境。netifd 监管前台进程、用 USR1 续租、TERM 停止。
保留 `-f -t 0`、`-R`、`-s /lib/netifd/dhcp.script`、独立调用的
`/usr/share/udhcpc/default.script` 及任意 `-s`，不监听 ubus，不自己发
`notify_proto`。回调按 `[path, action]` 同步执行；即使地址不变也必须发
`renew`。`interface` 是设备、`INTERFACE` 是继承的逻辑接口；选项值、
列表次序、缺失与空值、用户钩子参见[覆盖表](../reviews/udhcpc/coverage.md)。
脚本非零退出不重放已经可能发生的副作用。脚本本身及其回退由事件层负责。

Rust 用一个所有者推进 `Start / Discover / Request / Bound / Renew /
Rebind / Released`。只有 `Bound`、`Renew`、`Rebind` 持有已安装的租约；只有等待回复的状态有事务。先绑定接收端，再发送。时间、接口、
随机数、收发和脚本在边界注入；业务代码禁止 unsafe。启动适配器只在没有
前台要求的分离路径进入单线程守卫，系统 ABI 留在 platform。

## 有意差异与代价

| 边界 | 决定、影响、回归证据 |
|---|---|
| 时间 | 按 [RFC 2131 4.4.5](https://www.rfc-editor.org/rfc/rfc2131#section-4.4.5) 从该事务第一次 REQUEST 计时，不从收到 ACK 重新算满租期。减去等待与同步脚本时间；过期的回复不能复活地址。慢回复可比 C 早撤销，重传后取较保守的时刻；阻塞的自定义脚本仍可能推迟撤销到返回之后。拒绝 0 秒，不把 1–29 秒放大到 30 秒，亚两秒余量按毫秒折半。`-T0` 保留参数但重试至少隔 1 秒，避免 `-t0` 空转。见 `short_leases_*`、`expired_datagrams_*`、`attempts_background_*`。 |
| 事务与归属 | DISCOVER/SELECT 及同轮重发共享一个 XID；新一轮续租和 RELEASE 从系统重新取 32 位随机数，重置 `secs`，不把前轮回复当作本轮的成功。不是抗碰撞证明。非 rebind 不接受与已知归属冲突的 ACK；rebind 成功按新 server ID 更新下一次续租和释放的去向；缺失 server ID 保留已知归属。一直无 ID 时直接广播收发，不在 UDP 监听下发送原始广播。发送目的地不改变续租阶段：即使先广播，续租无应答仍按剩余时间回退，保留完整重绑定预算。NAK 仍要求原归属匹配。见 `owner_can_only_change_*`、`stale_and_unacceptable_*`、`addressless_*` 及差分逐包例外。 |
| 输入 | 对 BOOTP 类型、硬件类型和长度、地址、长度、END、重载字段、分片、租期与 server ID 的形状做边界检查。拒绝不可用的地址，忽略无法证明完整的报文；不依赖 C 缓冲区填零。压缩域名只追踪有界的向后指针。非标准服务器可能被拒绝，不能把这些拒绝算成提速。见 `strict_prefixes_*`、`independent_ipv4_*`、`bounded_tlv_*`。 |
| 本地配置 | 接口名须为非空 UTF-8、短于 IFNAMSIZ；脚本路径和环境值不要求 UTF-8。拒绝不能编码的参数、padding 负载、过长 FQDN 或无法完整容纳 SELECT 的组合，不悄悄截掉后部 client ID；不保证错误文案、日志逐字节或无文档的无效参数宽容性。保留该镜像的数字/命名 `-x`、列表、vendor 与 `-O` 语义。见 `invalid_local_settings_*`、`numeric_option_codes_*` 和实际入口 `tests/cli.rs`。 |
| 链路与错误 | 同 MAC 更换 ifindex 时重绑、丢弃旧监听端已排队的数据，不丢同次 USR1；换 MAC 退出旧租约，更新自动 client ID，清除旧地址提示，不用新链路 RELEASE 旧租约。消失或致命错误时撤销仍归本进程的配置；续租套接字失败走与发送失败一致的恢复路径。读错重开和 NAK 暂停仍可响应信号，不靠阻塞 sleep。见 `loss_of_interface_*`、`a_link_change_*`、`failure_injection_*`。 |
| 进程与信号 | 回调子进程独有环境，不修改父进程全局环境；每次都继承原父进程配置。按键比较环境，不能依赖环境块键的内存次序。`-s` 直接用程序路径或 PATH，而非 BusyBox 内部 applet 快捷路径。PID 文件拒绝符号链接、非常规文件及多硬链接；正常退出时检查设备、inode 和 PID 文本，不把同名后继文件当成自己的。不是多写者事务锁。普通信号仍可能被内核合并；TERM 有额外黏性标记，队列饱和或同时待处理时优先停止，USR1/2 不作无限排队保证。见 `pidfile_cleanup_*`、`custom_callback_*`、`ordered_renew_release_*`。 |

保留镜像原本的半租期续租、剩余时间大于 30 秒时的回退、重绑定阶段至多三次广播（不计续租阶段的广播）、
无租期 3600 秒、最大 i32::MAX 秒。58/59 仍作为选项交给回调，未将镜像
改变为另一种 T1/T2 调度器。`-qR` 从 REQUESTING 返回时仍只执行 deconfig，
不额外发 RELEASE。重复 USR2 不重复发送已释放的租约，但不合并用户能观察到的
deconfig。普通 TERM 不带 `-R` 时仍由上层接管。

## 发布与恢复

只加独立、默认未启用的两个 APK；BusyBox applet、脚本、固件清单及恢复工具
都不变。选择器通过 OpenWrt alternatives 接管下次按名称启动的客户端。
撤掉选择器后 `/sbin/udhcpc` 指向原有 `/bin/busybox`；不替换正在运行的进程，
不在网络中断时偷偷拉起第二个客户端。回退步骤与尚待单独授权的实机验证见
[包说明](../../packaging/openwrt/owrt-udhcpc/README.md)。
