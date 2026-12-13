# 0023：odhcpd-rs 与 C odhcpd 的已接受差异（2026-12-12）

## 背景

`tools/odhcpd_baseline.py` 只记录单个守护进程的回复。过去的对照靠人读报告，差异散落在已归档的审计里，没有决策记录，也没有测试把它们固定住。恢复 C 对照时新增了 `tools/odhcpd_compare.py`：每个场景各用 C（镜像内 `/usr/sbin/odhcpd`，上游 `5d7be43f`）和 Rust 跑一遍，逐个回复比较。v0.4.1 的 79 个回复中，除下表以外全部相同。

## 决策

接受下列差异。受影响的一方都是 LAN 侧的 DHCPv6/RA 客户端，或经 ubus 读取 `dhcp` 对象的程序。

| 场景 | C | Rust | 为什么不照搬 |
|---|---|---|---|
| Release 之后再申请 PD | 旧前缀要等每秒一次的清理（`dhcpv6-ia.c:553`）才可再分配，期间新请求拿到下一个前缀 | 立即可再分配 | Release 已经结束绑定；回复格式不变，只是前缀编号不同 |
| 所有前缀到期后、没有新报文时 | 旧 PD 路由仍在内核里 | 路由随到期删除 | 残留路由会把流量送往已失效的前缀 |
| 接口被删除重建，或 link-local 地址改变，且 netifd 尚未通知 | 不回应 RS | 按新接口回应 | C 在通知到达后行为相同；差别只是恢复更早 |
| ubusd 重启 | `dhcp` 对象不再出现，网络更新不再生效 | 重新注册、重新 dump | C 必须重启 odhcpd 才能恢复 |
| IA_NA 长度不足，或末尾选项被截断 | 用能解析的部分作答 | 丢弃整包 | 畸形包不应改变或占用状态；守护进程和已有绑定不受影响 |
| `maindhcp=1`、RA/DHCPv6 的 `relay`/`hybrid`、NDP `relay`、`master=1` | 支持 | 启动时报错退出 | 本机不用这些模式，Rust 没有实现；拒绝启动好过静默忽略。见 `docs/contracts/odhcpd-control.md` |
| 重载后两个 `dhcp` 段指向同一设备 | 两段同时生效，空的那段回答 Renew，客户端收到 NoBinding | 拒绝这次重载，保留原服务 | 配置错误不应让已有租约失效 |

## 由什么固定

`tools/odhcpd_compare.py` 的 `ACCEPTED` 对每项都写明 C 与 Rust 的具体取值。出现未列出的差异会失败；列出的差异消失或取值改变也会失败。增删条目时要同时改本文件。

比较范围是 DHCPv6/RA 回复和各场景的协议检查。`/tmp/odhcpd.leases`、hosts 文件和内核路由由 `odhcpd_baseline.py` 的检查覆盖，不逐字节比较。
