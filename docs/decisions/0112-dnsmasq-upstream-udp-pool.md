# 0112：25.12.7 的 dnsmasq 上游 UDP 保留本地源复用

状态：本次迁移保留既有 Rust 传输合同。不是接受「与 .7 的上游连接防护等价」的结论。

## 行为和调用方

OpenWrt 的 dnsmasq 2.93-r6 补丁 019 将私有随机 UDP fd 绑定到对端；024 保证先选定并绑定本地地址/接口，再连接；025 只对可共享的固定来源 socket 保留 sendto，并未撤回私有 fd 的连接。原版 C 安装包携带完整三项。

Rust 的 `components/dnsmasq/src/dns/upstream.rs` 通过 `SourceSpec`、配置的源端口范围、每次转发的 port-limit、池槽数量和当前拥有者复用本地 socket。普通转发（含多个配置的 upstream）、转发重试和上游健康探针都在该共享边界内；固定源地址/端口另有跨请求长生命周期。若直接在当前实现的 socket 调用 connect，会改变同一个本地 fd 上两个正常上游的请求/响应关系；按对端重做池则会改变窄本地端口范围下的份额、fd 数量、错误和重试时机。本次不在基础迁移里默默改变这些合同。

保留现有应用层收件者及事务检查，不把它当作 .7 私有 socket 在内核内按对端约束的替代或等价证明。以后如改私有 socket 的所有权，应专门评估普通多对端/重试、固定源地址端口和窄池条件下的成功率、资源和重配置；不能只交换 send 与 sendto。此决策对项目的 Rust 程序有效，不限制保留的 .7 原版程序。

## 可运行的普通回归

在项目 CI 运行 `sh tools/cargo.sh test --locked --manifest-path components/dnsmasq/Cargo.toml --lib`。现有正常 loopback 测试：`compatible_destinations_use_port_limit_and_fixed_source_survives_queries`（多目的地、固定来源和关闭行为）、`shared_source_socket_demuxes_reverse_order_and_retains_remaining_owner`（两路正常回复顺序改变）、`shrinking_source_pool_preserves_in_flight_replies_and_uses_overflow_sockets`（池收缩时在途回复保持）。这些验证现有产品合同，不用于攻击复现或声称 .7 的防御行为相同。
