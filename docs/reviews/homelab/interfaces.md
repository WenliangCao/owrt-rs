# 网络接口和会话审核

[决策 0124](../../decisions/0124-luci-interface-editor.md) 保留原有的[接口合同](../luci-interfaces/README.md)。
HomeLab 的 WAN 页面以单线路为主。这里继续列出实际接口、地址、区域、错误、读数和允许的操作。
没有数据源的运营商、历史探测事件和公网判定不展示。

## ui50 复核

在 oracle 上使用 v0.4.1 公开根、status-lab 和[组合配置](profiles.md)。与 d56e61794
相比，42 条路径和 45 个菜单动作无新增差异。36 条命中，旧自定义规则入口回退到区域，
5 条缺依赖或硬件。并行启动时路径客机登录自检超时，单独重新启动该客机后完成对照。

Codex 内置浏览器，简体中文，浅色和深色，1440×900 与 390×844，设备像素比 2，按 CSS 像素导出。
[清单](interfaces.json)覆盖 38 个状态、152 份截图和对应的 DOM 读数，布局审计无发现。

| 复测步骤 | 可观察结果 |
| --- | --- |
| 查看接口，编辑 lan，依次打开高级、防火墙和地址池各页签 | uplink2 有 IPv4 主表默认路由。接口有 11、13、1 个可见字段，地址池有 7、5、5 个。窄屏不显示隐藏依赖项。 |
| 新建同名接口，关闭。停止 uplink2 后按 Escape 或取消 | 重名报错。确认时焦点在取消，返回后停止按钮可用且聚焦，没有排队的命令。 |
| 新建设备，关闭，编辑 br-lan 并切换页签 | 新建 8 个字段，现有桥 10 和 19 个。VLAN 表两端口载波未报告，显示未知。 |
| 新增两行，桌面用键盘、手机视口用点击将 lan2 分别设为 u* 和 t* | 第二次选择后第一行回到 u。重复 ID 标错，改回 2 后消除。逐行删除，关闭弹窗，焦点返回设备编辑。未提交 VLAN。 |
| 默认配置查看空全局页，再重启带下列配置的客机 | 关闭数据包引导时可见字段从 7 减为 6，再启用恢复。输入 fd42::/129 后离开字段报错。 |
| RPS 从 128 用方向键和回车选择 256，再输入 512。ULA 改为 fd42:1234:abcd::/48，点击保存 | 审核计数 2，两条命令完整，关闭后焦点回到计数入口。重新打开并恢复，原值均读回，计数入口消失。 |

第二个配置只在客机的 status-lab 副本 network 末尾添加以下公开测试段。

~~~uci
config globals 'globals'
 option ula_prefix 'fd42:1234:5678::/48'
 option packet_steering '1'
 option steering_flows '128'
~~~

独立客机用 [transaction.py](../../../tools/luci-homelab/transaction.py) 验证系统主机名的暂存、审核、恢复、
带回滚应用、确认、6 项拒绝和独立会话读回。未确认时在 92.1 秒观察到原配置恢复，原会话保留草稿。
接口页仅暂存和恢复，未执行物理链路操作。未复测真机触控、实际交换机、分权会话和第三方协议。

两个 crate 在 oracle 逐次确认 huacnlee/cargo。fmt、严格 Clippy、锁定依赖的发布构建通过。
CGI 241 项、浏览器逻辑 92 项、stage 3 项及另跑的图表导出 1 项通过。独立接口样式为 14,349 B，
仅在本页加载。此为产物字节数，不能推断硬件性能。

## 视觉差异

[网关设置](settings.md)同批 live27 的 WAN 页与 ui50 同名首屏未遮罩比较。桌面浅色和深色分别有
226,934、288,663 个像素不同，手机为 259,318、263,930。安全提示、接口数量、菜单、按钮、图标和
动态内容均影响整屏结果，四组都未达到像素一致。原图、布局读数、测试日志和差分留在忽略目录。
复查时第二条命令有差异返回 1。

~~~sh
p=private/homelab
v=tools/luci-homelab/visual.py
"$p/venv/bin/python3" -B "$v" audit "$p/shots" --prefix ui50 --manifest docs/reviews/homelab/interfaces.json --out "$p/diffs/ui50/audit"
"$p/venv/bin/python3" -B "$v" batch "$p/shots" "$p/shots" --mapping "$p/diffs/ui50/mapping.json" --require-state --out "$p/diffs/ui50"
~~~
