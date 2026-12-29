# 0114. 连接行详情与键盘排序

仅影响实验版的实时连接。沿用 [0063](0063-luci-connections.md) 和
[0132](0132-luci-graph-presentation.md) 的数据、过滤、刷新与解析合同。

1. 行可点击，Enter 或空格也可激活。原始端点、协议和层三标记在行重建后用于找回焦点。
   不以名称、累计字节、行号为标识。如果同组端点已消失，焦点返回筛选框。列头支持
   同样的键盘操作，排序方向通过 aria-sort 暴露。
2. 一个原生对话框展示打开时的快照。仅展示已授权的表格数据。表还在刷新，弹窗
   不追踪复用相同端口的后续连接。名称只写入文本，不拼接 HTML 或选择器。没有
   新的存储、RPC 或定时器。既有排序偏好仍只保存列号和方向。
3. 参考的命中规则、出口和实时速度缺少对应的 conntrack 字段。显示原始两端、
   累计传输量和数据包数。现有接口不支持断开操作。用来源 IP 搜索把来源地址填入
   原有双向过滤框，下一拍按原条件匹配，暂停时等恢复刷新。原来手动输入的 keyup
   和整行子串匹配语义不变。

回归见 numeric_identity_survives_updates_and_separates_protocols、
no_initial_values_or_invented_endpoints 和[隔离环境实测](../reviews/homelab/graphs.md)。
