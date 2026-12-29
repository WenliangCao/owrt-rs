# 路由状态的两种数据源

HomeLab OS 没有等价的六张表。沿用网关设置的分组、卡片和分段页签，按
[0057](../../decisions/0057-luci-routes.md) 和 [0123](../../decisions/0123-luci-routing-snapshot.md)
保留 LuCI 的数据和界面行为。历史对照见[上游与 v0.4.1](../luci-routes/README.md)。

## 隔离验证 ui44

oracle 上使用 v0.4.1 公开根、组合配置和两个独立 RAM 客机。分别取默认 BusyBox
与[离线签名索引](profiles.md)提供的 ip-tiny，地址由客机的网络配置生成。对各自的
d56e61794 基线执行 routes.py。两份均通过，42 条各有 36 条命中、1 条回退到区域、
5 条缺依赖或硬件，菜单可见操作 45 个。routes 和 routesj 只有与提供者对应的入口
可用。未放宽 ACL、添加菜单或替换命令输出。

在 Codex 内置浏览器用简体中文，1440×900 和 390×844，浅色和深色，DPR 2，按
CSS 像素导出。[清单](routing.json)覆盖 22 个状态，88 张图和对应状态的审计无发现。
三张表在两个宽度下分别为 1094 和 356 像素，手机页签点击区为 169×34。这里记录
客机的可观察结果，不把样本数量作为设备限制或参考站同页像素验收。

| 操作 | BusyBox 文本 | ip-tiny JSON |
| --- | --- | --- |
| IPv4 邻居、路由、规则 | 1、3、3 | 1、11、3 |
| 输入首尾有空白的 uPLinK2 | 0、2、0 | 0、5、0 |
| 筛选中按回车排序，清空后按空格反向 | 跃点数 0、11、11 反转 | 9 个缺省标记与 2 个 11 反转 |
| 无匹配词，保留查询切换 IPv6 | 邻居为空，另两表无匹配 | 同左 |
| 清空查询后的 IPv6 邻居、路由、规则 | 0、3、2 | 0、7、2 |
| 回 IPv4，再切 IPv6 刷新 | 同文档中保留 IPv4 降序，刷新仅保留地址族 | 同左 |

另在深色两种视口遍历所有有数据列，每列回车、空格各一次。每步核对方向、
焦点、行集合及表内宽度，每对核对不同键顺序反转，文本 84 次、JSON 160 次。
点击邻居后按 Escape，筛选优先级 32766 后按回车再点击关闭。两次均核对弹窗
文本等于对应可见行的提示、居中、无横向溢出、初始焦点和返回焦点。

两个 crate 在 oracle 逐项核对 cargo -V 含 huacnlee/cargo。fmt、全目标 Clippy
严格模式、锁定依赖发布构建通过。CGI 239 项，浏览器逻辑 92 项，stage 3 项，
单独运行图表导出 1 项。M-STATIC-VERIFICATION 和 M-SIMPLE-ABSTRACTIONS 重点
检查原解析、稳定排序和弹窗文本。未增加依赖或 unsafe。本轮没有复测 ip-full、
分权用户、真机触摸或 AX3000T，不从客机推断设备性能。原始记录仅保存在忽略目录。

~~~sh
p=private/homelab
"$p/venv/bin/python3" -B tools/luci-homelab/visual.py audit "$p/shots" --prefix ui44 --manifest docs/reviews/homelab/routing.json --out "$p/diffs/ui44/audit"
~~~
