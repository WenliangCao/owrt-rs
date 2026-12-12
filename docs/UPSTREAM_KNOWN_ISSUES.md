# 公寓上游已知问题清单

汇总截至 2026-11-25 查到的楼宇/运营商侧问题。上游是学生公寓墙上网口，没有自己的光猫，
任何设置都改不了，只能在路由器侧绕开。以下问题都已排除路由器自身原因。

| # | 问题 | 现象与证据 | 路由器侧处理 | 来源 |
| --- | --- | --- | --- | --- |
| 1 | **晚间楼宇 IPv4 出口（CGNAT）大面积故障** | 10-19 约 22:37：110 条 IPv4 TCP 流只有 31% 收到 SYN-ACK，期间 ping 外网仍通。10-20 约 22:20–23:00：ping 楼宇网关 0% 丢包，ping 223.5.5.5 100% 丢包，IPv4 新建连接 5/20。两次 IPv6 都正常 | **当前没有自动处理。** 2026-10-20 上线过 WARP 自动切换（IPv4 故障时走经 IPv6 的 Cloudflare 隧道，恢复后切回），后来刷机没有保留；2026-11-27 在路由器上确认已不存在。需要时用 `tools/warp-failover/` 重新安装 | [方案与结果](plans/WARP_IPV4_FAILOVER_PLAN_20261020.md)、`tools/warp-failover/` |
| 2 | **平时公网 TCP 首次握手偶发丢失/迟延** | 约 5% 的新连接首个 SYN 发出后没有回应，约 1 秒后 SYN 重传，随后约 23 ms 收到 SYN-ACK。10-18 WAN 抓包 3/30。表现为打开网页偶尔卡一秒 | 无法修，已关项；无法区分是 SYN 丢了、SYN-ACK 丢了还是迟到 | [关项记录](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/reviews/WAN_SYN_20261018_CLOSEOUT.md) |
| 3 | **IPv4 上 TCP DNS 不通，UDP 正常** | 10-14：运营商 IPv4 DNS 上游 UDP 正常但 TCP 黑洞（SYN 无回应）。10-21：从路由器到 1.1.1.1、8.8.8.8、9.9.9.9 的 IPv4 TCP/53 均 0/5，IPv6 TCP/53 正常 | 不是 dnsmasq-rs 的缺陷，C 版同样会超时；首选上游是 IPv4 时，TCP 查询先等约 5 秒才转到 IPv6 | [TCP 上游对照](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/dnsmasq/TCP_UPSTREAM_PARITY_20261014.md)、10-21“网络卡顿排查”会话 |
| 4 | **DNS UDP 间歇丢包** | 11-09：客户端直连 8.8.8.8 的 UDP 查询有时只有约 60% 成功，同时 TCP 100% 成功；同期 ping 8.8.8.8 0% 丢包 | v0.4.1 起 dnsmasq 默认开启上游容错：100 ms 无回应就同时问另一台，连续失败的服务器暂停使用 | 11-09“网络连接排查”会话（不在仓库） |
| 5 | **晚间出口带宽被挤满** | 10-21：WAN 总下行只有 16–24 Mbit/s，看视频约 3 秒一卡；路由器 CPU 空闲约 90%，到楼宇网关 ping < 1 ms 且不丢包，ping 外网偶尔丢包。瓶颈在楼栋网关之后 | 无法处理（平时有线可达约 560–650 Mbit/s） | 10-21“网络卡顿排查”会话 |
| 6 | **DHCPv4 租期仅 60 秒，WAN6 频繁变化** | 10-17：上游 DHCPv4 租期 60 秒，udhcpc 约每 30 秒续约一次；WAN6 约每 18 秒触发一次防火墙 reload（当时原因未查清） | 视为固定输入，只能减少路由器侧多余的 reload | 项目记忆 `upstream-is-student-apartment-wall-port` |

## 规律

- 坏的多是 **IPv4**，尤其是 IPv4 TCP；IPv6 基本一直正常。
- 问题集中在 **晚上 22 点前后**。
- **ping 正常不代表能用**：第 1、3、4 项发生时 ping 都可能是通的，所以探测要用 TCP。

## 下次排查先看

1. 若重新装过 WARP：`logread | grep warp-failover`，看是否已切换。
2. 分别测 IPv4 和 IPv6 的 TCP 新建连接（例如 `curl -4` / `curl -6`），不要只看 ping。
3. 路由器 CPU 和到楼宇网关的延迟；两者都正常，基本可以判定是上游问题。
