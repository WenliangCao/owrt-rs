# 0124. 网络接口、网桥 VLAN 和配置审核的显示与键盘操作

沿用 [0094](0094-luci-interfaces.md) 的请求、会话权限、旧配置处理、五态端口和管理连接保护。
实验界面在 admin/network/network 保留同页接口、设备和全局配置，按以下规则展示。

- 标题显示配置所属区域。运行态和上游地址族随原有轮询更新。上游复用概览的主表默认路由判断，
  不根据名称或地址推测公网性质。接口状态、内核载波和计数器分别读取。只显示上报的运行时长，
  缺少速率、载波或计数器时保留未知，保留真实零和断开。端口速率、双工和载波取自 rpcd 的 link。
- 手机按接口和 VLAN 分组，保留端口名与删除按钮。端口菜单以表的可视范围定位，键盘与点击
  使用同一模式切换。加入成员后允许键盘选择主 VLAN。新增行聚焦 ID，删除后聚焦添加按钮。
  Escape 关闭当前菜单或走弹窗自身的取消路径。断开确认默认聚焦取消，取消后清除检查状态。
- 共用样式保持条件隐藏项不可见。所有带 UCI 变更的页面在窄屏显示变更数，保留完整无障碍名称。
  审核命令允许折行，关闭后焦点返回变更入口。不改变命令、提交次数、确认和回滚时序。

回归见 [接口记录](../reviews/homelab/interfaces.md)、poll_projects_only_consumed_fragments_and_keeps_authorization、
missing_readings_do_not_masquerade_as_zero_traffic_or_a_down_link 和 vlan_badges_distinguish_missing_down_and_unknown_speed。
回退时一起撤回 CGI、浏览器模块和样式。无需迁移配置。
