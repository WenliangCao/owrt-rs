# 0024：procd-rs 的 `service list` 多两个重启状态字段（2026-12-12）

## 背景

`fe1a7cc7`（2026-11-27）给 `ubus call service list` 的实例加了两个 C procd 没有的字段，当时没有记录决策。
恢复 r65 对照后才发现；它是 v0.4.1 的 procd 在 r65 中唯一的不同。

## 决策

保留这两个字段：

| 字段 | 何时出现 | C |
|---|---|---|
| `respawn_count`（u32） | 连续快速退出的次数大于 0 | 不输出，计数只在进程内 |
| `crash_looped`（布尔，只会是 `true`） | 超过重试次数、已放弃重启 | 不输出，只写一行日志 |

它们能直接看出服务是否在反复崩溃、是否已被放弃。其余字段的名字、类型、取值和顺序与 C 相同。

读取方：`/sbin/service`、`/lib/functions/procd.sh`、LuCI 的 network 页面，以及直接调用 ubus 的脚本。原版镜像里的读取方都按字段名取值，多出字段不影响它们，也没有一处用到这两个名字。
逐字比较整段 JSON 的脚本会看到差别。

## 由什么固定

- `tools/r65_procd_diff.sh` 只去掉实例层的这两行再与 C 比较；C 输出它们、字段出现在别处或取其他值、或整轮都没出现，都会失败。
- `components/procd/src/instance.rs` 的 `dump_exposes_respawn_count_and_crash_looped_when_active` 固定类型和出现条件。
