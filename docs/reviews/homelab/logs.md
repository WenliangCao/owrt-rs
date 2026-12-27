# 系统日志和内核日志

[行为边界](../../decisions/0115-luci-log-timeline.md) · [页面账本](ledger.json)

## 数据和行为

基线 d56e61794 和 ui16 在相同 asu-config、wireless-offline 配置下均为 42 条路由，
37 条 HTTP 200，45 个菜单动作。工具逐项报告四个内核筛选标签的目标修正，未丢失输入框。

aarch64 QEMU 配合 Codex 内置浏览器验证。使用 [启动器](../../../tools/luci-homelab/guest.py)
的同一组参数，每次重启仅切换日志源。公开测试输入仅进入一次性 RAM 客机。

```sh
python3 -B tools/luci-homelab/guest.py restart --work build_dir/guest \
  --fixtures components/luci/examples/status-lab --overlay build_dir/candidate \
  --port 18088 --log-source ring
python3 -B tools/luci-homelab/test_routes.py
```

| 场景 | 操作与核对 |
|---|---|
| ring | 真实 logd 加载内核消息和两条 logger 测试消息。ui18 读到 165 行。包含 fixture: 时 2 行，反选为 163 行。展开和原文保留尖括号和 &。复查类型、级别及其反选、最大行数 2、暂停后手动筛选和恢复。总行数随启动消息变动。 |
| file | 不启动 logd，读固定文件。无时间戳的单行以 #1 标识，原始文本框保留原行。 |
| none | 无日志服务和文件时先加载再显示读取失败，不能显示 HTTP 0 或无相关事件。 |
| dmesg | 一轮 197 行。桌面 1–20，下一页 21–40，时间索引第三项 41–60。手机 1–19，下一页 20–38。首尾跳转和返回、倒序、展开、原文、筛选、空集、禁用和暂停均操作过。 |
| 内核筛选 | Linux version 命中 1 行，排除为 196 行。下限 9999999 后无命中，反选范围恢复 1 行。调试阈值为 9 行，反选 188 行，附加上限 0.001 时为 55 行。 |

## 截图对照

固定视口 1440×900 和 390×844，设备 DPR 2，JPEG 每 CSS 像素导出一像素。
参考时光机操作过事件分类、设备过滤、行详情和暂停。参考事件有设备归属、网络名、
活动概况等字段。LuCI 只提供授权文本和部分时间、级别。保留未设置密码告警、
路由切换、筛选和原始文本。桌面过滤栏宽 224px，索引 208px，手机使用横向选择和卡片。
不同数据、字体和导航均进入原始差分。以下是未遮罩差异像素，八项均未通过逐像素验收。

| 页面 | 桌面浅 | 桌面深 | 手机浅 | 手机深 |
|---|---:|---:|---:|---:|
| 系统日志 | 536512 | 880075 | 222965 | 238167 |
| 内核日志 | 491215 | 819693 | 215827 | 227742 |

私有证据在 private/homelab/diffs/ui18-{system,kernel}。候选为 ui18，参考为 live16
的 events，深色桌面改用有事件计数和日期标题的 live17 ready。加载帧不得作为就绪页。
在仓库根目录用同一批私有输入复算，差异非零时退出码应为 1。

```sh
p=private/homelab
for kind in system kernel; do
  python3 -B tools/luci-homelab/visual.py batch "$p/shots" "$p/shots" \
    --mapping "$p/diffs/ui18-$kind/mapping.json" --require-state --out "$p/diffs/recheck-$kind"
done
```

没有在 AX3000T 上进行读写。无 PHY 客机无法复现演示站的漫游归属、累计事件和设备历史。
全部过滤组合、长时间日志轮转与后台可见性切换仍无完整证据。

ui19 去掉了旧主题给加载图标的绝对定位。在四个环境中重新进入无日志服务的页面，
转圈使用常规布局，容器内边距为零，图标和文字一起居中。该调整只影响初始加载。
oracle 的 231 项 CGI 测试、84 项浏览器逻辑测试、3 项打包测试和 2 项路由对照测试
通过。另有 1 项写出 HTML 的测试在默认 CGI 测试中忽略。
