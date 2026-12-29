# 0123. 路由状态的快照交互

沿用 [0057](0057-luci-routes.md) 的可见性、授权、固定参数、解析和失败边界。
只影响 admin/status/routes 与 admin/status/routesj，编辑静态路由的表格仍走原路径。

* 同一个输入框筛选两个地址族的六张表。按单元格文字匹配子串，忽略首尾空白和
  大小写。隐藏原行，保留节点、缺失值排序键和整表排序。空表与筛选无结果分别提示。
  表头按钮支持键盘操作，方向标在列头。会话只记地址族，不保存查询、排序或行内容。
* 手机保留列头，将记录排成带字段名的两列。JSON 邻居和规则的首列以 JSON 替代
  原有的井号，保留属性片段的文本边界和转义。桌面仍可悬停，点击或键盘激活时
  在原生弹窗显示对应提示的原文。窄屏和无悬停设备关闭浮层，避免挡住相邻行。
  弹窗使用纯文本，关闭时焦点回到原按钮。切页、排序、查看和筛选均不重复调用 RPC。

回归见[路由快照记录](../reviews/homelab/routing.md)、
only_twelve_read_argv_and_two_distinct_filter_contracts 和
empty_routes_have_no_sort_or_filter_result_and_details_remain_text。
撤回实验时同步撤回 CGI、Wasm、绑定和样式，无持久化迁移。
