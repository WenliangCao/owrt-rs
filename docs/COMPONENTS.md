# 组件现状

2026-12-12 整理，对应 v0.4.1。规则见 [AGENTS.md](../AGENTS.md)，行为以[合同](contracts/)为准。
本页只记现状、历史缺陷和未决项；原始报告已归档，见 [ARCHIVE.md](ARCHIVE.md)。

选下一项改造前，先看 [AX3000T 的剩余瓶颈、九项排名和验证路线](reviews/rewrite-discovery/README.md)。

## 一览

| 组件 | 镜像内路径 | 合同 | 决策 |
|---|---|---|---|
| procd | `/sbin/procd`（PID 1） | [procd](contracts/procd.md) | [0024](decisions/0024-procd-service-list-respawn-fields.md) |
| ubusd | `/sbin/ubusd` | [ubusd](contracts/ubusd.md) | — |
| netifd | `/sbin/netifd` | [netifd](contracts/netifd.md)、[proto-shell](contracts/netifd-proto-shell.md) | — |
| rpcd | `/sbin/rpcd` | [核心](contracts/rpcd-core.md)、[file/luci](contracts/rpcd-plugins.md)、[其余插件](contracts/rpcd-plugins-stage8.md) | [0013](decisions/0013-rpcd-core-objects-in-rust.md)、[0014](decisions/0014-rpcd-plugin-objects-and-netlink-read-side.md) |
| logd | `/sbin/logd` | [logd](contracts/logd.md) | [0008](decisions/0008-replace-logd-with-rust-and-own-ubus-library.md) |
| httpd | `/usr/sbin/uhttpd` | [httpd](contracts/httpd.md) | [0009](decisions/0009-replace-uhttpd-with-rust-httpd.md) |
| fw4 | `/sbin/fw4` | [fw4](contracts/fw4.md) | [0010](decisions/0010-port-firewall4-to-rust.md) |
| uci | `/sbin/uci` | [uci](contracts/uci.md) | [0012](decisions/0012-uci-library-and-cli-in-rust.md) |
| reload-config | `/sbin/reload_config` | [config-change-dispatch](contracts/config-change-dispatch.md) | [0002](decisions/0002-correct-dotted-name-contract-boundary.md)、[0005](decisions/0005-commit-the-runtime-baseline-atomically.md) |
| dnsmasq | `/usr/sbin/dnsmasq` | [dnsmasq](contracts/dnsmasq.md) | [0020](decisions/0020-frozen-dnsmasq-stock-cargo.md) |
| odhcpd | `/usr/sbin/odhcpd` | [控制面](contracts/odhcpd-control.md)、[RA](contracts/odhcpd-ra.md)、[DHCPv6](contracts/odhcpd-dhcpv6.md) | [0023](decisions/0023-odhcpd-observable-differences.md) |

共享库：`components/platform`（系统接口层）、`components/ubus`
（[客户端合同](contracts/ubus-client.md)）、`components/uci`。
内核与驱动侧的工作在 [MT7981B 知识库](platform/mt7981b/README.md)。

v0.3.3 时 11 个程序合计占双核 CPU 容量的 0.063%。控制面已不是瓶颈，选题先看整机测量。

## 性能参考

2026-09 的路由器隔离测试，单次耗时中位数。当时的二进制不是现在的发布版，只用来说明量级和已用过的手段，
不能当作 v0.4.1 的成绩。

| 负载 | C | Rust | 有效手段 |
|---|---|---|---|
| reload-config，配置未变 | 40.1 ms | 4.45 ms | 50 次 `execve` 改为进程内渲染与 MD5 |
| fw4 print | 98.8 ms | 4.1 ms | 用一次 netlink 查询取代 `nft` 子进程；减少复制 |
| uci export network | 2.03 ms | 1.01 ms | 系统调用 36→21，分配 129→86 |
| logd 读 100 条（CPU） | 809.5 µs | 121 µs | 字节 arena 环、模板帧、合并写出 |
| httpd 512 B 静态文件（CPU） | 168.5 µs | 57.5 µs | 每次响应的系统调用 10→4 |
| netifd device status（CPU） | — | 比改前低 38.5% | 一次 `RTM_GETLINK` 取代 70 次 sysfs 读取 |

已否定的方向（重开前先说明有什么新证据）：fw4 自定义分配器；httpd 空闲 worker 缓存（占住 4 个线程，
超出内存门）；uci 的 `target-cpu=cortex-a53`（慢约 3%）。

## 现有的验证手段

CI 运行组件测试，并在 `make check-tools` 核对 C 对照入口与镜像组件的对应关系。
[与 C 原版的对照测试](C_DIFFERENTIALS.md)单独运行；入口存在不代表对照通过。

主机构建机上的基线对比（loopback `ubusd-rs` + `rpcd-rs` + `httpd-rs` 端到端请求与常驻内存 RSS、`dnsmasq-rs` 本地 UDP 查询与 RSS，以及各组件微剖析器，交替运行至少 5 轮并输出中位数与 `min..max` 波动范围）可用单条命令复现：

```bash
python3 tools/perf/head_to_head.py --base <base-rev> --head <head-rev> --out <dir> --runs 5
```

该脚本只产出实验室主机对比证据，不能替代 AX3000T 真机测量；使用 `--suite e2e` 可只跑 loopback 守护进程组与 RSS。

## 历史缺陷：改动时不要重现

编号对应归档报告中的审计轮次。

- **procd**：PID 1 写非阻塞 stderr 可能 abort（R81 F01）；`service set` 关掉运行实例的日志管道（F21）；
  维护节拍被饿死（R88 F1）；启动期丢失子进程回收（F2）；ident 截断 panic（F4）；`kill(-1)` 守卫与
  watchdog 重开（R92）；批量注册须分批并保留 rcS 前的顺序（R93）。
- **ubusd**：无 path 系统对象须拒绝非 root（R81 F02）；EMFILE 下监听空转（R88 U-1）；accept 暂态错误
  须有界重试；前缀 lookup 在背压下漏 DATA（R93）。测试时 ACL 目录必须属于 root。
- **netifd**：SIGTERM 后留下孤儿 udhcpc/odhcp6c（R81 F03）；删除接口不跑 teardown（F04、R88 F1）；
  任何选项变化都重启接口（F05）；墙钟当 uptime（F07）；teardown 无超时（F09）；重连后须注册全部对象
  才算在线（R93）；空闲时每秒查询链路、hostapd 重建后不重新入桥（v0.4.0 修复）。
- **rpcd**：`file exec` 阻塞主循环（R81 F23）；线程创建失败终止进程（R88 F1）；断连须保留会话与回滚
  （R93）；`file.write` 须先校验后截断（v0.4.0 修复）。
- **logd**：重连时旧连接未关导致 `log` 对象注册不上（R81 F15）；环回绕残留旧条目（F16）；非 UTF-8
  写入被静默丢弃（R88 F1）；误断健康的读者（R93）。
- **httpd**：CGI 错误应为 502/500（R81 F18）；macOS Chrome/Edge 被误判为 Safari（F19）；Basic auth 缺
  REMOTE_USER（R88 H-01）；迟到回复滞留连接池（H-06）；控制字节头须返回 400（R92）。
- **fw4**：非法 `defaults` 渲染出 `policy null;`（R81 F17）；延迟 null 访问须以 254 退出（R88 F1/F2）；
  `-q check` 仍有输出（F4）。
- **uci**：非 UTF-8 输入；短读丢失文件尾（R95）；非法 UTF-8 rename 须整体拒绝。
- **reload-config**：运行锁须可取消（R88 F1）；基线必须原子提交（决策 0005）；最多扫描 4096 项。
- **odhcpd**：回复被丢弃时须整体回滚租约和路由；混合前缀须返回 3 个 PD（v0.4.0 修复）；
  DHCPv6 热路径不要每次克隆租约表。

## 未决项

来自 2026-09 的记录，这次没有逐条复核，动手前先重现：

- fw4：R88 F3、F5–F11，退出码和用法文本的边界差异。
- uci：同一批次里非 UTF-8 改名出现 U+FFFD。
- ubusd：少数注册、事件类负载的尾延迟高于 C。
- dnsmasq：几处未确认意图或未重新对照的差异，见[合同](contracts/dnsmasq.md#已知但未确认意图的差异)。
- 整机：更换 ubusd 后客户端能否不重启恢复，未用 Rust 客户端重测。
