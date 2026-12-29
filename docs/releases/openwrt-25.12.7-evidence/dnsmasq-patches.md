# OpenWrt 25.12.7：完整 dnsmasq 补丁处置

对照官方 `25.12.6` 的 `64900e756` 与 `25.12.7` 的 `9b2171e9`：原版同为 2.93，.7 安装包为 2.93-r6。[发行配方中的补丁](https://github.com/openwrt/openwrt/tree/9b2171e9c4934faed2e074f9075c26686b55b505/package/network/services/dnsmasq/patches) 中 001–036 全部新增，100（旧内核兼容）和 200（ubus DNS）都继承，仅 hunk 行号变化，两者的补丁内容未变。原版兼容程序使用发行的全套补丁。下表专门说明 **Rust 程序**；路径相对 `components/dnsmasq/src/`。不适用指该子功能不在 Rust 程序的范围，不表示原版也没有它。

| 编号 | 主题 | Rust 处置及依据 |
|---|---|---|
| 001 | blockdata 扩容的释放 | 不复制 C 手动链；`dns/cache.rs` 的 Record/CacheTransaction 管理拥有的数据，`dns/wire.rs::canonical_rdata` 返回拥有的 Vec。 |
| 002 | 转发失败的客户端 ID | 常规路径由 `dns/forward_service.rs::restore_recipients`、`dns/forward.rs::Recipient::restore_question` 分离上游与客户端报文并还原每个收件者；不宣称所有异常路径逐一等价。 |
| 003 | 回复 ID 及问题名大小写 | 同 002，保留原始收件者 ID 和问题大小写语义；常规双收件者及 loopback 测试。 |
| 004 | 租约通知的合法名字 | 已跟进。DHCP 传校验后的名字；`helper/packet.rs::extra_data`，DHCPv4 的 option 81 优先及固定名/短名逻辑。 |
| 005 | SIGHUP 重新加载 | 保留 `dns/daemon.rs::begin_hosts_reload/reload_hosts` 的代际管理，`dns/cache.rs` 使用规范化索引，无 C 名记录 freelist。 |
| 006 | store_name 的后续调整 | 与 005 同理；不存在同一 freelist，不能据此推断重载快多少。 |
| 007 | DNSSEC zone 状态 | 本地 DNSSEC 验证未实现，不适用。 |
| 008 | SOA owner 的域归属 | 本次审核修复：`dns/cache_engine.rs::authority_soa` 按完整 DNS 标签做不区分 ASCII 大小写的相同域/父域比较，根域按标准包含。 |
| 009 | DNSSEC 专用 TCP 资源预留 | C 补丁为验证专用槽；Rust 无该槽。普通 TCP 仍受 `main.rs` 的 tcp_limit 管理。 |
| 010 | TFTP 活动文件缓存 | `tftp_runtime.rs::data_packet` 已从本传输的文件和偏移读取，不用全局「上次传输」指针。 |
| 011 | DHCPv6 FQDN | 不适用；不实现 DHCPv6 服务。 |
| 012 | DNSSEC 名称工作缓冲 | 改在 C 的 DNSSEC 验证路径，不适用。 |
| 013 | blockdata 读写 | C 手工 blockdata 不适用；`dns/cache.rs` 和 `dns/wire.rs` 用自有 Vec 和范围明确的记录切片。 |
| 014 | TFTP 文件名目录组件 | 保留 `tftp_service.rs::resolve_path` 在配置前缀时的目录组件检查；不把它声明为符号链接隔离证明。 |
| 015 | 零长度 blockdata | 空数据可由 Vec 表示，不移植 C 特殊分配。 |
| 016 | TCP 子进程到父进程的管道 | `main.rs::import_tcp_cache_transfer` 与 `dns/cache.rs::CacheTransaction` 交接进程内拥有的记录，无 C 子进程管道。 |
| 017 | DHCPv6 relay 生命周期 | 不适用。 |
| 018 | IPv6 RA alias 生命周期 | 此 Rust 程序不提供此 RA 功能；独立守护进程不属该补丁。 |
| 019 | 私有上游 UDP socket 绑定对端 | Rust **未采用**内核按对端限制；这是明确差异，不称作防御等价。受影响入口、端口/连接资源与已有的正常测试见[决策 0112](../../decisions/0112-dnsmasq-upstream-udp-pool.md)。 |
| 020 | DNSSEC 否定证明 | 本地验证不适用。 |
| 021 | SOA 的负缓存 TTL | 本次审核修复：在两个范围已经确认的 RDATA 名称之后读取固定第五个 u32，而非记录尾部；`dns/cache_engine.rs::authority_soa`。 |
| 022 | DHCPv6 标签处理 | 不适用。 |
| 023 | EDNS ECS 来源掩码 | `dns/edns_policy.rs::check_reply_source` 已检查回复字段长度；本次将 `client_subnet_cacheable` 请求侧的读取也明确限制在当前选项长度内。 |
| 024 | 私有 UDP socket 先 bind 后 connect | 当前 `dns/source_sockets.rs` 本就显式 bind 地址和接口；对端连接行为未采纳，与 019 同一决定。 |
| 025 | 共享上游 socket 用 sendto | 与现有固定源地址/端口路径一致；官方只为共享 socket 保留 sendto，没有撤回 019 的私有 socket 行为。 |
| 026 | SOA 数值字段的 RDLENGTH | 本次同时限制固定 20 个字节全部位于该 RDATA 内；规范缓存副本只保存两个名字和五个数值。 |
| 027 | DHCPv6 relay 封装 | 不适用。 |
| 028 | DHCP 主机名规则边界 | IPv4 已按完整标签匹配（`dhcp/daemon.rs` 的 `config.name_matches`）；DHCPv6 路径不适用。 |
| 029 | DHCPv6 名称字段 | 不适用。 |
| 030 | DHCPv4 split relay 容量 | 已有 `dhcp/relay.rs::Relay::upstream` 从目标容量决定可写范围，`split_end` 只在容量检查后发布。 |
| 031 | DNSSEC 否定证明 | 本地验证不适用。 |
| 032 | DNSSEC 的 DNAME 派生 CNAME | 本地验证不适用；不等于通用 DNS 不识别 DNAME。 |
| 033 | DNSSEC NSEC3 | 本地验证不适用。 |
| 034 | DNSSEC 最近上级名称 | 本地验证不适用。 |
| 035 | query 类型文本生成 | `logging/query.rs::type_text` 用增长的 Vec，无 C 固定工作缓冲。 |
| 036 | 上游 UDP 的异常就绪 | `dns/upstream.rs::receive_ready_with_io` 已读取 SO_ERROR、区分瞬时空就绪、继续接受后续正常回复。 |

支持 `proxy-dnssec` 不是本地 DNSSEC 验证。功能边界见 `startup/cli.rs::COMPILE_TIME_OPTIONS` 的 `no-DNSSEC/no-DHCPv6` 及配置选项表。审核修复只验证一般的正常协议语义，不做攻击或利用复现。
