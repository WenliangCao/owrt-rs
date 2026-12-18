# 0107：procd 与 ujail 暂存通知信号，直到目标能接收（2026-12-18）

## 状态

适用于 PR #137 起的 procd-rs 与 ujail-rs。

## 背景

`/etc/init.d/dnsmasq reload` 先调用 `start_service`，再立即 `procd_send_signal`（SIGHUP）。配置有变时 procd 已经重启了实例，SIGHUP 落在刚启动、尚未装好处理器的新进程上：

- 无 jail 的服务：默认动作终止进程。
- ujail：setup 期间任何信号都取消启动并以 1 退出。
- 进入 pid 命名空间的 jail 载荷：init 进程未处理的信号被内核丢弃，重载请求丢失。

随后 procd 按 `respawn timeout` 等 5 秒才重启。上游 C procd 与 C ujail 有同一窗口：虚拟机中 dnsmasq reload 断 5 秒，探针 5 次中有 2 次被杀、5 次都没收到 HUP。

## 决策

通知信号（1–64，除 9、15、17–23、28）暂存，满足下列任一条件再投递：

- 目标已 exec，并且捕获或忽略了该信号；
- 目标用 signalfd 读取该信号（只在 SigBlk 中阻塞不算，busybox sh 在 fork 前后会阻塞全部信号）；
- 目标已运行 3000 ms（`NOTICE_GRACE_MS`）。

目标已退出则丢弃。同一信号只保留一份。

- procd：每个实例记录 `(pid, sig)`，维护节拍和断开 ubus 时都推进；实例退出时清空；配置迁移时保留。
- ujail：只有 SIGTERM 取消 setup，其他通知在 setup 和 hook 期间暂存，载荷运行后按顺序放行。

## 有意的行为差异

| 调用方和边界 | 上游行为 | 本实现 | 回归证据 |
| --- | --- | --- | --- |
| `service signal`（各 init 脚本的 `procd_send_signal`、`reload_signal`） | 立即 `kill`，新进程可能被默认动作终止 | 暂存到目标能接收，最长 3 秒 | `platform` 的 `notice_tests`；procd `cargo test` |
| ujail setup、hook、netifd 等待期间收到的信号 | 任何信号都取消启动，退出码 1 | 只有 SIGTERM 取消，通知暂存后转给载荷，SIGCHLD 忽略 | ujail `only_sigterm_cancels_setup`、`setup_holds_each_notice_once_and_drops_child_exits` |
| 重启后立即重载 | 断服务 5 秒（等 respawn） | 断服务 0–1 秒 | [`tools/ujail/restart-signal-probe.sh`](../../tools/ujail/restart-signal-probe.sh)；虚拟机：plain 与 jail 各 5/5 存活且收到 HUP |

3 秒上限保证不能接收信号的程序仍会收到它（与上游相同的最终结果），暂存表随实例退出清空，内存有界。
