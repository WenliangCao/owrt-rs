# 0113. 实验版实时图的空白区、设备名和可见性

适用于实验分支的实时负载、带宽、无线和连接页面。继承 [0061](0061-luci-realtime.md)、
[0062](0062-luci-interface-graphs.md)、[0063](0063-luci-connections.md) 的数据、
ACL、排序、窗口长度、平均数、单位和 DNS 查询次序。以下调整只影响这些页面。

* 尚无相邻计数时显示空状态。图中只绘制实际测量段，保留已测得的零，读取失败标注
  错误。连接表请求失败独立提示。普通空表和筛选无命中不报告为通信故障。
* 无 SSID 时只展示真实接口名。代替 0062 中给 mesh 追加 null、给其他缺失值追加
  undefined 的显示约定。设备发现、同名去重、请求的 device 参数和已保存选择不变。
  未选中的面板不接受焦点，所有接口仍在同一拍读取。恢复选择时只横向滚动标签栏。
* 延用 [0112](0112-luci-overview-pause.md) 的暂停提示和文档可见性条件。文档可见时
  仍以 3 秒为周期。带宽图上下方向分别为发送和接收，键盘选择跟随同一观测记录，
  超过窗口才移动到最早保留的记录。读取历史不发 RPC。无接口时不安装定时器。
* 桌面页签仅当链接和顺序与顶部导航相同时合并。移动端保留完整的已授权页签。

回归见 [图表验证记录](../reviews/homelab/graphs.md)、
`graph::tests::no_initial_values_or_invented_endpoints`、
`radio_visibility_and_ordinal_are_not_link_state`、`overlap_replay_and_rollover`、
`exact_marks_and_zero` 和 `stable_cursor_across_rollover`。
