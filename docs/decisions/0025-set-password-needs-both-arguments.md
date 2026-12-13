# 0025：`luci.setPassword` 缺少用户名或密码时拒绝执行（2026-12-12）

## 背景

ucode 方法的 `args` 表只声明类型。`ucode.so` 用它检查类型，不会把表里的示例值填给缺少的参数，所以缺参在脚本里是 `null`，拼进命令后是字面量 `null`。

v0.4.1 及更早的 rpcd-rs 把示例值当成了默认值：`setPassword {}` 会真的执行 `passwd root`，把 root 密码改成 `password`。

照搬 C 也不合适：`setPassword {"username":"root"}` 会把 root 密码改成单词 `null`。

## 决策

`username` 和 `password` 都在请求里时才执行；缺任意一个就返回 `{"result": false}`，不启动 `passwd`。空字符串算已提供，行为与 C 相同。

密码只经管道交给 `busybox passwd`。C 经 shell 的 `echo` 传递，密码会出现在 `/proc/<pid>/cmdline`；密码恰好是 `-n`、`-e` 这类 `echo` 选项时，C 传给 `passwd` 的是空内容。这里原样传递。

其余方法缺参时按 C 处理，当作 `null`。例如 `getRealtimeStats {}` 返回 `Invalid mode`。

## 调用方与可见变化

- 唯一调用方是 LuCI「管理权」页面，它总是同时给出两个参数。除了上面那类密码从改不成变为改得成，行为不变。
- 手工 `ubus call luci setPassword` 缺 `password` 时，C 返回 `{"result": true}` 并改掉密码；这里返回 `false`，密码不变。

## 测试

`components/rpcd/src/luci.rs`：

- `omitted_arguments_are_not_filled_from_the_type_table`
- `passwd_receives_the_password_twice_on_stdin_and_only_there`
