# 已归档的过程材料

这里列出的文件已移出当前目录，但仍完整保存在 Git 标签里。它们记录当时的过程，**不是现行规则或现状**；
现行规则见 [AGENTS.md](../AGENTS.md) 和[决策索引](decisions/README.md)，现状见[组件现状](COMPONENTS.md)。

## 怎样取回

```bash
git show archive/docs-20261212:docs/reviews/V033_RELEASE_20261023.md
```

浏览整个目录：[archive/docs-20261212](https://github.com/WenliangCao/owrt-rs/tree/archive/docs-20261212)。

`manifests/`、发布说明和代码注释里仍会出现下列旧路径。历史清单按内容哈希核对，不改写；按原路径到标签里查即可。

## 2026-12-31，标签 `archive/docs-20261231-homelab`

撤回 homelab 风格的 LuCI 时移出，原因见[决策 0137](decisions/0137-withdraw-homelab-luci.md)。
浏览：[archive/docs-20261231-homelab](https://github.com/WenliangCao/owrt-rs/tree/archive/docs-20261231-homelab)。

| 原位置 | 文件数 | 内容 |
|---|---:|---|
| `docs/reviews/homelab/` | 28 | 逐页移植的验收记录和界面账本 |
| `docs/decisions/` | 21 | 决策 0114–0134 |
| `tools/luci-homelab/` | 9 | 界面的虚拟机、路由和截图检查工具 |

## 2026-12-12，标签 `archive/docs-20261212`

| 原位置 | 文件数 | 内容 |
|---|---:|---|
| `docs/dnsmasq/` | 1047 | dnsmasq 各阶段记录、审计和原始证据 |
| `docs/reviews/` | 801 | 部署、发布和性能评审记录 |
| `reports/` | 547 | 25.12.5 时期的轮次报告（R01–R92） |
| `archive/` | 29 | 2026-09 的阶段计划和拆机恢复设计 |
| `docs/` | 11 | R90–R95 续作笔记、ubusd 研究、组件计划 |
| `docs/prompts/` | 10 | 交给其他会话的提示词 |
| `docs/decisions/` | 7 | 已失效的决策 0001、0003、0004、0006、0007、0011、0015 |
| `tools/` | 3 | 三份工具实验笔记 |
| `docs/releases/` | 2 | 两份未发布的候选版说明 |
| `docs/plans/` | 1 | 2026-10 的 WED 延迟实验计划 |
| 合计 | 2458 | |

结论的去处：组件状态和性能 → [COMPONENTS.md](COMPONENTS.md)；与 C 的行为差异 → [contracts/](contracts/README.md)；
发布流程 → [RELEASE.md](RELEASE.md)；设备恢复 → [恢复手册](RUNBOOK_AX3000T_RECOVERY.md)；仍有效的规则 → [0022](decisions/0022-current-engineering-rules.md)。

以下文件内容也是历史，但仍被代码、清单或冻结的构建输入引用，所以留在原处：

| 文件 | 引用方 |
|---|---|
| `docs/dnsmasq/DNS_SOURCE_MAP.md`、`LEASE_NAMES_PHASE.md` | dnsmasq 源码注释 |
| `docs/dnsmasq/TRIAL_RUNBOOK.md` | 冻结的 `packaging/openwrt/owrt-dnsmasq/README.md` |
| `reports/ax3000t-stock-openwrt-25.12.5/R45_NETIFD_SCOPE.md` | netifd 源码注释和合同 |
| `docs/reviews/OPENWRT_25126_UPSTREAM_20261022.md` | `manifests/ax3000t-stock-openwrt-25.12.6/intake.json` |
| `docs/reviews/PLATFORM_BOUNDARY_VALIDATION_20261023.json`、`V033_DNSMASQ_PGO_QUALIFICATION_20261023.json`、`v041-dnsmasq-pgo/` | dnsmasq PGO 冻结清单 |

## 更早删除的内容

- C 对照测试脚本：2026-11-25 在 `6ffcaefc` 删除；[现行入口](C_DIFFERENTIALS.md)已恢复。
- dnsmasq 各阶段的开发分支：见 `archive/dnsmasq*`、`archive/cleanup-v030-20261018/*` 标签。
- 2026-10-20 隐私清理前的提交号：见 [history/README.md](history/README.md)。
