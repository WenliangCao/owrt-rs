# 进程和网络诊断

使用 [组合配置](profiles.md) 和 v0.4.1 公开用户空间，在 oracle 启动无盘 QEMU。
HomeLab OS 没有等价的进程信号表和 LuCI 诊断三件套。采用它的设置页和手机控制台
布局，保留 LuCI 的权限、标签、告警和全部实际操作。此处不报告同页像素匹配率。

## 浏览器

Codex 内置浏览器，简体中文，1440×900 与 390×844，浅色、深色，设备像素比 2，
按 CSS 像素截取视口。ui39 每组 18 个状态，72 张图按[断言](operations.json)审计，
没有尺寸、布局、状态或控制台错误。原图、状态及日志留在本地 private/homelab。

| 操作 | 观察 |
| --- | --- |
| 打开进程，用回车、空格排序 | 5 列可操作，PID 升降序与列头方向一致，焦点保留。手机表由原来的 913px 收到 324px，桌面 1326px。 |
| 搜索含首尾空白的 InIt、rOoT、无匹配词，清空 | 浅色快照 63 行，分别显示 2、62、0、63 行。深色快照 62 行，分别显示 2、61、0、62 行。每次核对三字段匹配、计数、PID 和原行的 1、15、9 三个动作。 |
| 输入 1 再排序、清空并往返网络诊断 | 30 或 29 行匹配。返回后显示全部新快照，保留升序，不记查询。 |
| 选择协议族 | 手机三块工具总宽由 505px 收到 358px。先按回车与空格，再下键打开、下键及回车选 IPv6，重新打开上移后 Escape，仍选 IPv6。点击箭头并选回 IPv4，期间输出始终为空。 |
| 点击 IPv4 Ping，目标为客机 127.0.0.1 | 3 个入口均禁用。完成后全部恢复，5 发 5 收，输出仍为 11 行。手机输出框在 ui38 有 104px 横向溢出，ui39 为 0。 |
| 清空目标再次点击，随后关闭错误提示 | 显示 InvalidArgumentError，三个入口解锁。核对只读框全部文本不变，关闭后提示节点移除。 |

无线与信道页复测了同一导航样式。两个手机标签各宽 173px，当前项对应页面。
只读菜单的单页和双页组合另有 Rust 回归。未对客机进程发信号，没有执行外网诊断，
未复测各分权账号或物理路由器。历史差分记录见[进程](../luci-processes/README.md)
和[诊断](../luci-diagnostics/README.md)。

## 构建与复测

在 oracle 逐项检查 cargo -V 包含 huacnlee/cargo。两个 crate 的 fmt、锁定依赖和
全目标 Clippy 严格检查通过。CGI 237 项、浏览器逻辑 91 项、stage 3 项通过。
默认忽略的 graph::tests::export_browser_cases 另设 LUCI_GRAPH_LAB 后通过，
输出四个页面。aarch64-unknown-linux-musl 与 wasm32-unknown-unknown 发布构建通过。
M-SIMPLE-ABSTRACTIONS、M-STATIC-VERIFICATION 和 M-PANIC-ON-BUG 重点检查了
快照复用、操作单发和可恢复错误。未引入依赖或 unsafe。与 d56e61794 比较，
42 条登记路径的 HTTP 状态和 45 个可见菜单动作一致。37 条返回 200，包含父别名
回退。新进程页有一个筛选框和五个排序按钮，诊断有四个标签，原控件没有丢失。

~~~sh
p=private/homelab
"$p/venv/bin/python3" -B tools/luci-homelab/visual.py audit "$p/shots" --prefix ui39 --manifest docs/reviews/homelab/operations.json --out "$p/diffs/ui39/audit"
~~~
