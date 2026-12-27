# HomeLab OS × AX3000T 迁移账本

[ledger.json](ledger.json) 是唯一事实源，保存页面与功能映射、HomeLab 独有功能的适配决定、公共接口合同、字段覆盖范围和验证证据。此文件只作索引。

- 基线：owrt-rs 提交 d56e6179497f0ae00c3c4419b431a8e6e905bdb5。
- 视觉与交互参考：HomeLab OS 提交 2f95cbc05ad5b0dcaf631635651ae8439b77689c；许可证为 MITNC-1.0，设计独立实现，不复制源码或资产。
- 硬件事实以 [MT7981B 平台记录](../../platform/mt7981b/README.md) 和 [硬件与数据通路](../../platform/mt7981b/hardware-engines-and-datapath.md) 为准。
- 认证、菜单与 ACL、rpcd 权限、UCI 暂存审核应用回滚及只读边界保持原语义。

## 验证状态

每个页面分别记录新实现位置、调用接口、功能测试和视觉测试。可以填写 pending、in_progress、partial、passed、failed、blocked 或 not_applicable 等适用状态。partial、passed、failed 必须带证据；implemented 必须带实现位置和接口。原有 LuCI 的既有测试仍有效，账本中的 pending 只表示新界面尚无登记证据。

字段清单目前是部分覆盖。仅三个系统表单的字段已逐项列出，其余页面、动态列和动作参数在 JSON 的 field_inventory.uncovered 中明确标为未覆盖。决策 0049 的 41 个未处理 view action 是历史切片；后续决策已增加实现，不能把 41 当作当前缺口。

## 校验

运行 python3 docs/reviews/homelab/inventory.py --check。它只读核对 JSON 结构、当前源码路由和来源路径、证据路径、字段覆盖及本机参考克隆存在时的 HomeLab 路由集合。它不构建 Rust、不访问路由器，也不替代真实浏览器、功能或性能验证。
