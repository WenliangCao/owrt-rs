# 行为合同

合同记录调用方能观察到的行为：接口、输出、退出码、文件格式、顺序和时机。“冻结”“必须复刻”指的是
这些行为，不限制内部结构、算法或进程模型。规则见 [AGENTS.md](../../AGENTS.md) 的 “Upstream compatibility”。

- 11 个组件都已实现并随镜像发布，见[组件现状](../COMPONENTS.md)。
- 多数合同最初以 OpenWrt 25.12.5 为准写成。当前发布基于 25.12.6，25.12.6 带来的变化在 httpd、rpcd 合同里另行注明。
- 合同里的设备配置和租约是当时的观察，不是固定输入。
- 引用的 `private/stage*/`、`private/upstream-ref/` 和构建机 `owrt-evidence/` 源码副本已不存在。
  请按文中的提交号从上游仓库取回。
- 合同引用的 `tools/*.py` 对照脚本已在 `6ffcaefc`（2026-11-25）删除，用 `git show 6ffcaefc^:<路径>` 取回。
  哪些组件目前缺少 C 对照测试，见[组件现状](../COMPONENTS.md#现有的验证手段)。
