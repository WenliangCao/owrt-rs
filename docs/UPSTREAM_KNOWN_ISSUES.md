# 公寓上游已知问题清单

汇总截至 2026-12-13 查到的楼宇/运营商侧问题。上游是学生公寓墙上网口，没有自己的光猫，
任何设置都改不了，只能在路由器侧绕开。以下问题都已排除路由器自身原因。

| # | 问题 | 现象与证据 | 路由器侧处理 | 来源 |
| --- | --- | --- | --- | --- |
| 1 | **晚间楼宇 IPv4 出口（CGNAT）大面积故障** | 10-19 约 22:37：110 条 IPv4 TCP 流只有 31% 收到 SYN-ACK，期间 ping 外网仍通。10-20 约 22:20–23:00：ping 楼宇网关 0% 丢包，ping 223.5.5.5 100% 丢包，IPv4 新建连接 5/20。两次 IPv6 都正常 | **当前没有自动处理。** 2026-10-20 上线过 WARP 自动切换（IPv4 故障时走经 IPv6 的 Cloudflare 隧道，恢复后切回），后来刷机没有保留；2026-11-27 在路由器上确认已不存在。需要时用 `tools/warp-failover/` 重新安装 | [方案与结果](plans/WARP_IPV4_FAILOVER_PLAN_20261020.md)、`tools/warp-failover/` |
| 2 | **平时公网 TCP 首次握手偶发丢失/迟延** | 约 5% 的新连接首个 SYN 发出后没有回应，约 1 秒后 SYN 重传，随后约 23 ms 收到 SYN-ACK。10-18 WAN 抓包 3/30。表现为打开网页偶尔卡一秒 | 无法修，已关项；无法区分是 SYN 丢了、SYN-ACK 丢了还是迟到 | [关项记录](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/reviews/WAN_SYN_20261018_CLOSEOUT.md) |
| 3 | **IPv4 上 TCP DNS 不通，UDP 正常** | 10-14：运营商 IPv4 DNS 上游 UDP 正常但 TCP 黑洞（SYN 无回应）。10-21：从路由器到 1.1.1.1、8.8.8.8、9.9.9.9 的 IPv4 TCP/53 均 0/5，IPv6 TCP/53 正常 | 不是 dnsmasq-rs 的缺陷，C 版同样会超时；首选上游是 IPv4 时，TCP 查询先等约 5 秒才转到 IPv6 | [TCP 上游对照](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/dnsmasq/TCP_UPSTREAM_PARITY_20261014.md)、10-21“网络卡顿排查”会话 |
| 4 | **DNS UDP 间歇丢包** | 11-09：客户端直连 8.8.8.8 的 UDP 查询有时只有约 60% 成功，同时 TCP 100% 成功；同期 ping 8.8.8.8 0% 丢包 | v0.4.1 起 dnsmasq 默认开启上游容错：100 ms 无回应就同时问另一台，连续失败的服务器暂停使用 | 11-09“网络连接排查”会话（不在仓库） |
| 5 | **晚间出口带宽被挤满** | 10-21：WAN 总下行只有 16–24 Mbit/s，看视频约 3 秒一卡；路由器 CPU 空闲约 90%，到楼宇网关 ping < 1 ms 且不丢包，ping 外网偶尔丢包。瓶颈在楼栋网关之后 | 无法处理（平时有线可达约 560–650 Mbit/s） | 10-21“网络卡顿排查”会话 |
| 6 | **IPv6 路由通告（RA）过密，DHCPv4 租期仅 60 秒** | 12-13：约每 9.5 秒就有一次 RA 让 `odhcp6c` 执行 `dhcpv6.script`，内容只有有效期变化；`odhcp6c` 与 PID 1 回收的子进程合计中位 9.5 CPU-ms/s（含少量无关进程），全机日常约 41。有时还带出 `packet_steering`。DHCPv4 每 30 秒续约只跑自己的脚本，约 1.4 ms/s，不引出后续任务。10-17 记录过 WAN6 约每 18 秒触发一次防火墙 reload，v0.4.1 稳态下已观察不到 | **2026-12-13 起 `network.wan6.ra_holdoff=60`**，同一口径降到约 0.9 ms/s，见下节 | [实机结果](reviews/ax3000t-field/RESULTS.md) |

## `ra_holdoff=60`：设置、含义与撤回

`odhcp6c` 自带的选项，默认 3 秒。新 RA 只是把有效期延长不到 60 秒时，不再重复执行脚本；有效期缩短、撤销和新增条目仍立即处理
（`odhcp6c.c` 的 `odhcp6c_update_entry`，只核对过源码，没有遇到上游真的撤销前缀）。本上游最短的有效期是默认路由的约 30 分钟，
跳过更新只让本机记录的到期时间少算不到 60 秒，没有影响。

代价：是否跳过只比较有效期，不比较路由偏好。同一台上游路由器若只改了偏好，要等某次 RA 让有效期延长满 60 秒（或缩短）才会更新。
60 是有效期差的门槛，**不是等待时间的上限**，实际等多久取决于后续 RA。M/O 标志不受影响：它变了就当新条目立即处理。
只有一台上游路由器时没有影响；将来接入多台 IPv6 上游并靠偏好切换时，应先撤回。

这是**本机针对这个上游的配置**，没有写进镜像默认值：保留配置的升级会带上它，恢复出厂后需要重设或导入配置备份。

```sh
uci set network.wan6.ra_holdoff=60 && uci commit network && ubus call network reload      # 启用
uci delete network.wan6.ra_holdoff && uci commit network && ubus call network reload      # 撤回
tr '\0' ' ' < /proc/$(pidof odhcp6c)/cmdline                                              # 生效时含 -m60
```

启用和撤回都会让 IPv6 断开几秒，IPv4 不受影响。换到别的上游时可以保留；若 RA 的有效期本身只有几分钟，先撤回。

## 规律

- 坏的多是 **IPv4**，尤其是 IPv4 TCP；IPv6 基本一直正常。
- 问题集中在 **晚上 22 点前后**。
- **ping 正常不代表能用**：第 1、3、4 项发生时 ping 都可能是通的，所以探测要用 TCP。

## 下次排查先看

1. 若重新装过 WARP：`logread | grep warp-failover`，看是否已切换。
2. 分别测 IPv4 和 IPv6 的 TCP 新建连接（例如 `curl -4` / `curl -6`），不要只看 ping。
3. 路由器 CPU 和到楼宇网关的延迟；两者都正常，基本可以判定是上游问题。
