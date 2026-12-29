# HomeLab OS × AX3000T 迁移账本

[ledger.json](ledger.json) 保存页面与功能映射、HomeLab 适配决定、公共合同和验证证据。[fields.json](fields.json) 是 42 个页面配置字段、动态行操作和接口的唯一清单。此文件只作索引。

- 基线为 owrt-rs 提交 d56e6179497f0ae00c3c4419b431a8e6e905bdb5。
- 视觉与交互参考为 HomeLab OS 提交 2f95cbc05ad5b0dcaf631635651ae8439b77689c。许可证为 MITNC-1.0，设计独立实现，不复制源码或资产。
- 硬件事实以 [MT7981B 平台记录](../../platform/mt7981b/README.md) 和 [硬件与数据通路](../../platform/mt7981b/hardware-engines-and-datapath.md) 为准。
- 认证、菜单与 ACL、rpcd 权限、UCI 暂存审核应用回滚及只读边界保持原语义。

## 验证状态

每个页面分别记录新实现位置、调用接口、功能测试和视觉测试。可以填写 pending、in_progress、partial、passed、failed、blocked 或 not_applicable 等适用状态。partial、passed、failed 必须带证据。implemented 必须带实现位置和接口。原有 LuCI 的既有测试仍有效，账本中的 pending 只表示新界面尚无登记证据。

fields.json 逐页记录有效菜单 ACL、配置字段、表单字段、行操作、接口和写权限条件。每个页面明确区分 uncovered 与 not_authorized。权限不足导致控件禁用或 403 时记为授权边界，不算功能缺失。协议处理器等未安装插件提供的动态选项保留为动态范围，不伪造成固定字段。决策 0049 的 41 个未处理 view action 是历史切片。后续决策已增加实现，不能把 41 当作当前缺口。

## 校验

运行 python3 docs/reviews/homelab/inventory.py --check。它只读核对账本、字段清单、当前源码路由和来源路径、证据路径、字段覆盖及本机参考克隆存在时的 HomeLab 路由集合。它不构建 Rust、不访问路由器，也不替代真实浏览器、功能或性能验证。

## 操作证据

每页 checks 依次列出等级、操作组、接口和实测结果或缺口。A 表示实际执行并核对运行结果，纯浏览器操作以可见状态为准。B 只完成暂存、审核与撤销。C 没有完整生效证据，可能已测失败路径。组数与 fields.json 的字段数及行操作数不同，同组的代表输入不证明全部取值。实验分支的确认边界见 [0130](../../decisions/0130-luci-confirmation.md)。

最终同条件路由对照两侧均为 42 条，36 条直达、5 条缺依赖或硬件、1 条回退。运行配置为 asu-config、wireless-offline 和同一签名索引的 ip-tiny。附加设备验证与这次路由覆盖分开记录。物理 DSA 插口顺序和隔离、无线射频、LED、实际闪存升级和恢复、设备负载及触屏仍待独立验证。
