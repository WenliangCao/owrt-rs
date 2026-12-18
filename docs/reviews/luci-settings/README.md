# SSH 和 HTTP(S) 访问：表单修改、会话暂存与服务生效分开验

[决策](../../decisions/0069-luci-settings.md) · [路由](routes.csv) ·
[原版调用](oracle.json) · [实际会话](live.csv) · [暂存](journal.txt) ·
[提交边界](submit.csv) · [浏览器差分](matrix.csv) ·
[非零 RGB 差](rgb-delta.txt) · [原版重拍](repeat.csv)

基于 #67 `4a80f177a2bab8ea964a8cd112f39be701e83c5f`，
受测 components/luci 树 `f91a12f15e7dfc0bf7bd7ba3c338b76249c2e9ef`。
H 为 OpenWrt 25.12.6 AX3000T，V 为 owrt-rs v0.4.1。
两根 view/system/uhttpd.js 和 dropbear.js 的 SHA-256 分别为
`7dfd80c12735752ea5e80535eca84436fe2a839052980c67eb980da71e9cc2d6`、
`3e2e9f14dc63c7601aa861ca1ddd8ef6a7b6f8af74787992452ae29a9a2d7a34`。
[输入、暂存和构建](../native-luci/README.md)。私有 Linux CI，
huacnlee/cargo 0.103.0-1、Rust 1.100.1、Filogic SDK；fmt、
Clippy -D warnings、host / AArch64 用户态 QEMU 各 49/49、
浏览器状态 29/29、暂存 2/2。不改默认镜像或引入新依赖。

## 隔离复核

* 只用无持久盘、无网卡的 ARM64 RAM 客体，PID 1、内核参数、
  RAM 标记、仅 lo、无无线设备共同保护。客体 HTTP 仅回环，经串口
  中转；静态文件来自对应根。SSH 禁用，dropbear、uhttpd 的 init
  换为仅记录动作的夹具，未改真实管理入口或运行系统服务操作。
* 两根各 16 对：登录、菜单、两页，有权、只读及只有 luci-base
  的拒绝对照。只读给予 luci-base、unauthenticated、
  luci-base-network-status、luci-mod-system-config、
  luci-mod-system-ssh 和 luci-mod-system-uhttpd 读权限；不授写。
  H 的中文请求 200 不表示安装了中文。
* Chromium 登录：两根 × 原版、Rust 页、Rust 页加 #57 × 两种
  权限。实际 rpcd、ubusd、uhttpd，分别核对 UCI changes、磁盘、
  应用与确认；H 原版后端仍含 ucode，联测 #57 时精简依赖，
  不推断整机无需解释器。每个有权会话修改端口 3377、添加匿名
  段、删新段，改为 4433 并切换直接绑定 lan，保存、读回。六次
  同为七条暂存，随后撤销，未应用 SSH。再切换 HTTPS 重定向，
  暂存、撤销、重新修改并应用，apply_rollback、confirm 均 200，
  `uci get uhttpd.main.redirect_https` 为 1。六个只读会话均禁用
  编辑，无变更。journal.txt 分两包展示，SSH 摘要按七行 LF 连接，
  不含包名注释和尾换行。
* 每根另用 25 次直提：18 次拒绝且无暂存，7 次正对照，全部
  未改盘。启动后追加仅 UCI 有、接口 dump 没有的 guest2 和
  guest10；列表依次为 guest2、guest10、lan，未带出无关选项
  标志值，选择 guest2 仅改 Interface。未覆盖并发外部 UCI
  写入、复杂网络命名、部分 rpcd 操作失败或物理管理可达性。

## UI 与行为对照

1. 用 H 原版英语 JS 和固定 RPC 响应采集 16 组操作。
   SSH 初始 enable=0、Port=2277、PasswordAuth 和 RootPasswordAuth
   为 off、Interface=uplink2，另有无关选项；Web main 重定向为
   1，另一段为 0。原版会重写不变的必需值，候选省略。同样保存
   失联旧绑定时，原版可能删除该限制，候选保留供明确选择，
   拒绝新填任意名字。这是有意差异，不宣称无条件等价。
2. Chromium 156.0.8078.79 载入两侧各自服务器返回的页面和
   原始 JS 或生成的 Wasm，以采集的固定 RPC 结果驱动。H 英文、
   V 英中 × 有权/只读 × 明暗 × 1366×768 或 390×844 触控 × 两页。
   48 个初始状态、24 次编辑、12 次原地重置、36 个直接绑定切换、
   打开与选择状态。对照标题、滚动、片段、控件、文案和几何
   均为 120/120。按关联 label 而非随机 checkbox ID 对齐；
   raw 有 78 组差非显示的 item-template 脚本文本（禁止创建
   网络），仅内容比较忽略该模板。附候选实际
   [桌面选择器](screens/stock-root-dropbear-en-0-0-open.png)、
   [移动编辑](screens/v041-root-uhttpd-zh-1-0-edit.png)。
3. 全页不遮罩，RGB 109/120 逐像素相同；其余均在 Web 页，
   每帧 2–18 像素有差，单通道峰值 17。原版同源重拍 22 对，
   19 对相同，另 3 对最多 11 像素、峰值 1，不能将全部差异
   归为重拍噪声。早期移动版 Reset 整页跳转曾差 23,805 像素，
   后改为原地还原。复核 #66 系统属性 35 帧，内容、几何、导航
   均同，34 帧 RGB 同，另 1 帧差 4 像素。

## 资源与设备边界

| 暂存产物 | 字节 | SHA-256 |
| --- | ---: | --- |
| ARM64 CGI | 921792 | 3f3b02f651adf827a19d1b9edff0f8f6584961d3e012c663d1414f5162db6559 |
| Wasm | 832962 | f16e28f89c6dd35b1198282cb86a8b755d33e1d0f61599f5e0370a5f24c25f78 |
| 生成绑定 | 43187 | ffd22725a406d71ff9fe623417b87756fb8f695b4d912cb0e1eb8afa49d89d46 |

沿用 #67 固定时间、XZ 256 KiB、单线程、其余文件不变，
前后各两次摘要一致。H 5,081,398 → 5,643,310 B（+561,912），
V 10,311,416 → 10,873,344 B（+561,928）；相对 #67 各 +10,260 B，
共享 Wasm +4,870 B。不是 CPU、内存或整机加速证据。

未接触真机。以后仅在另行授权的隔离同板、串口独立回退和配置
备份均确认可用时，预留约 30 分钟，对照原版和候选，以专用测试
实例核验实际监听地址、接口上下线、撤销与超时回退、HTTPS 重定向、
登录、冷热传输、CPU 与 RSS。若监听范围扩大、回退失败或管理
失联立即停止，从独立入口恢复原配置、原入口与服务，复核监听及
登录。不得在日用管理连接上试验。
