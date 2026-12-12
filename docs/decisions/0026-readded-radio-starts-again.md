# 0026：拆除期间重新加回的 radio 会自动启动（2026-12-12）

## 背景

从 `/etc/config/wireless` 删掉一个 radio 并 reload 后，它要等拆除脚本结束才真正消失。这段时间里配置又把它加回来并再次 reload，例如用户在 LuCI 里撤销误删：

- C（`wireless-device.uc`）：配置没变时 `update()` 直接返回，`delete` 标志还在，拆除结束后 radio 照样被删，要等下一次 reload 才启动；配置变了则清掉 `delete`，但 `autostart` 仍是 false，要等 `wifi up`。
- v0.4.1 及更早的 netifd-rs：同名 radio 有两条记录，之后的操作都落在不允许启动的旧记录上，再 reload 也起不来，只能 `wifi up` 或重启 netifd。

## 决策

重新加回的 radio 沿用原记录并恢复 `autostart`，拆除一结束就用新配置启动。

## 调用方与可见变化

- 调用方：`wifi reload`、LuCI 保存无线设置、`ubus call network reload`。
- C 上 radio 会停在关闭状态直到下一次 reload 或 `wifi up`；这里会自动恢复。拆除过程中的 status 与 C 一样是 `up: false, pending: true`，只有 `autostart` 为 `true`（C 为 `false`）。

## 测试

`tools/netifd_config_diff.sh` 的无线部分：拆除期间加回，要求 radio 自动回到 `up: true`。
