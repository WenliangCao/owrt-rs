# 值守式系统升级 / 配置：行为差分

[决策](../../decisions/0077-luci-attended-config.md) · [入口](routes.csv) ·
[直接提交](direct.csv) · [浏览器与会话](http.csv) · [页面](visual.csv) ·
[原版重复](repeat.csv) · [受影响的旧页](regressions.csv) · [体积](size.csv)

[桌面多服务器](screens/servers.png) · [移动简中客户端](screens/client.png)

仅测试合成配置和官方公开文件。接 #75 67ebad29143f41e3d92ce61b0c07c35c076675af，
受测 components/luci 树 e7780a00d521213a05e5703847c0ed4fc2266bd2。
H 是 OpenWrt 25.12.6 AX3000T，V 是 owrt-rs v0.4.1。
[来源](../native-luci/README.md)与[隔离方式](../luci-mounts/README.md)沿用。
没有 NIC、外接磁盘、设备、用户凭据或 ASU 服务器流量。

## 构建与来源

隔离 Linux CI，huacnlee/cargo 0.103.0-1、Rust 1.100.1、锁定依赖。
fmt、Clippy -D warnings；CGI 主机及 Filogic SDK + 用户态 QEMU
各 80/80，浏览器模块 34/34，stage 2/2。wasm-bindgen --target web。
第一轮 Clippy 拒绝路由名称遮蔽导致的 Startup 视图死代码；分开调度后重跑。
不是直接在开发机运行 cargo。

| 内容 | SHA-256 |
| --- | --- |
| H/V view/attendedsysupgrade/configuration.js | 2172f01b42b75df2e19213295f176a610dd689bf4fcf057aba5d16b99bcc951f |
| CGI 1,118,400 B | 49861702135663cfc21192df069148aaf147924b9daca318a89b70a0fe07c0a6 |
| 生成绑定 63,510 B | 1f7b448fccc3139f3790d8eb05340b67e181f029b9d29212afa253b824a944f9 |
| Wasm 1,095,037 B | d1b494d6da831f0fc716b91b393b3927b5647694232cfa21d286a55641acd8a1 |

## 原版的真实边界

1. 在带试验标记的 AArch64 RAM 客机中，检查 PID 1、试验根、仅 lo。
   准备包缺失的原始状态。另取新客机，用原版 50-attendedsysupgrade、
   51-attendedsysupgrade-owut、95-luci-app-attendedsysupgrade-housekeeping
   分别在子 Shell 中 source，最后提交 defaults。观察 server.url、
   client.upgrade_packages=1、auto_search=0、advanced_mode=0、owut 段。
   不把读取配置当成发往该 URL 的请求。未模拟整个启动流程。
2. 多段组：改首个 url 为 https://alpha.example.invalid/，两个 rebuilder
   为 https://mirror.invalid/one 与同源 /two；extra=unrelated，
   login_check_for_upgrades=1、advanced_mode=1、owut.keep=true。另加匿名
   server，含带 & 的地址与标量 https://single.invalid；尾部 guest
   client 只含 advanced_mode=0。原版显示为两组，每组两行。
3. 对 viewer、settings、root 分别登录、取菜单、取英文页，后两者再取中文请求。
   共 66 组，56 组状态相同。包存在时 44/44，viewer 403。无包时登录和菜单
   12/12 一致，10 个页面请求原版 500，候选 404。不是全部匹配。
4. 另在候选上做 74 次直接 CGI 提交。每次独立会话，比较状态、uci.changes 和
   配置文件。每个根 3 次正常提交、1 次保留先前的可见冲突、其余非法或无权
   操作没有新增改动。覆盖重复键、查询串、令牌、越权、重排、缺失段、末行错误、
   多余字段、跨包等。value0–9 依次为地址数组、换行、NUL、标量列表、列表混入
   布尔、空字符串、null、换行、对象、NUL。隐藏字段并发写入须保留。

## 浏览器、回环与图像

- Chromium → 截获的同源 HTTP，经串口送入客机回环 uHTTPd → 真正的 CGI、ubus、
  rpcd。静态资源取自对应根，候选拒绝旧 JS。原版、候选、候选 + 单独 #57
  瘦执行环境（[沿用构建](../luci-mounts/README.md)）× H/V × 默认、多段、只读：
  18 次登录流程、252 次动态 HTTP、84 次按会话回读。每次核对文件未变化以及
  完整包内容；CSV 为按键排序的紧凑 JSON 的 SHA-256，保留列表次序及 .index。
  原版 6 个流程的未登录阶段各有一次 uci/get 无权限；不算已登录调用成功。
- 写组依次进入、修改后 Reset、原值 Save、改地址和开关并加入重建服务器
  （含尚未按 Enter 的值）、清空第一地址并用 Delete 移除列表、从变更对话框
  Revert。原版 Save 会把单项标量写成列表，也会为缺失的开关写出显式默认值；
  不得因为用户没有点开关就丢失这个副作用。只读组检查禁用状态和无改动。
  各组对应状态一致。没有按 Save & Apply，也没有请求构建、下载或安装。
- 对共享代码另跑 H/V 两条候选登录链，16 次读回：HTTP(S) 切换、重置、保存与
  回退；SSH 修改端口、增加、删除、回退；NTP 新增候选并重置。均为会话或
  浏览器操作，不改实际服务，也不是 SSH 或 NTP 硬件效果验证。
- 页面差分另用真实 CGI 结果和原始 RPC 快照回放，非上述实时 HTTP 计数。
  Chromium 156.0.8078.79；H 英文、V 英文/简中（断言 body 语言），1366×768
  或触屏 390×844，亮暗、只读/可写、单段/多段。首屏、底部、添加（含变更标志）、
  第二列表删除、重置共 156 对。所测文字、控件状态、矩形、导航 156/156
  相同；71 对 RGB 完全相同，137 对峰值不超过 1。每帧最多 75 像素不同。
  峰值大于 1 的 19 对补跑原版本身；8 对原版重跑也超过 1，最大片段差
  49 像素、最大通道差 33。只有 6 对的本次峰值不超过对应原版重复峰值。
  不能把全部像素差消解为抖动，未证明逐像素等价。

## 代价和未验项

同 [#75 的 XZ256 口径](../luci-flash/README.md)：固定时间和单线程，
每个完整根各压两次，重复大小与哈希一致。相对 #75 的匹配重建，H 增加
1,748 B，V 增加 1,752 B。包含旧资源，不是可刷固件、速度提升或空间节约。

同板补验需另行授权及已验证的恢复路径：同一备机依次用原版、候选和恢复后的
原版，离线比较进入、改值、重置、仅暂存和回退的完整 UCI、控制台与峰值 RSS。
确需验证应用时用本地隔离服务和可恢复配置，核对 Apply/Confirm、重新登录及重启
后读回；记录中途失败和撤回，不用真实升级或账号。配置一致并不能证明后台
升级、请求、验证或整机接管成功。
