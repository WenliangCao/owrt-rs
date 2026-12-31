# 0131. 实验分支概览的暂停与可见性

> 部分有效：概览的刷新周期由 [0134](0134-luci-console-views.md) 改为实时 3 秒、完整快照 30 秒。旧页退役和单 WAN 后台采样见 [0136](0136-luci-wan-history.md)。

仅在隔离环境验证，由 [0133](0133-homelab-luci-default.md) 纳入镜像。沿用 [0052](0052-luci-status.md) 的请求、
会话、配置编辑和在途响应边界。本决定只变更实验界面的刷新呈现，以及概览
在文档隐藏时是否继续发出读请求。

* 当前名称改为下一步操作。顶栏的文字、提示和无障碍名称一起切换。
  概览、同路由的终端和拓扑视图在用户暂停时标明历史快照。恢复按钮与顶栏共用
  同一 Rust 时钟，键盘操作后焦点回到顶栏。移动端保留 LuCI 可暂停的能力。
* 概览每 5 秒读取一次。文档初始隐藏时不启动周期计时器，隐藏后清除它。
  用户主动暂停的意图保持到显式恢复。返回可见时只在此前请求刷新时立即试读，
  之后从新相位计时。已有请求排空之前不并发。被暂停作废的响应不能覆盖当前视图。
  长间隔不插值，不拼接不同计数源。
* 配置应用、确认、回滚、重启及刷写后的重连都不使用这项可见性策略。信道分析
  仍可按首个结果自动停表，其他图表与日志的周期也不变。

回归见未遮罩的[实验记录](../reviews/homelab/overview.md)，以及
`page::tests::polling_control_names_pause_and_resume_actions`、
`status::tests::visibility_pauses_automatically_without_overriding_manual_pause`、
`status::tests::pause_and_immediate_resume_must_not_publish_the_old_response`。
