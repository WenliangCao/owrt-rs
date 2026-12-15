# nftables 状态：从实际内核读取，到规则跳转和旧表提示

[决策](../../decisions/0064-luci-firewall-status.md) ·
[内核 JSON](kernel.json) · [仅展示的边界输入](custom.json) ·
[视觉矩阵](matrix.csv) · [六次启动](live.csv) · [授权对照](acl.csv)

基于 #62 `28676a5aead781a0333c9b9aa3c31c66c56b1fad`，
受测 components/luci 树 `15abcd7f6385b83d802bf7e832d6c5e928847064`。
H 为 OpenWrt 25.12.6 AX3000T，V 为 owrt-rs v0.4.1。
沿用[基线及构建命令](../native-luci/README.md)。
私有 Linux CI 不是发布或 GitHub 默认 CI。使用仓库指定的
huacnlee/cargo 0.103.0-1、Rust 1.100.1 和 Filogic SDK；
fmt、Clippy -D warnings、host / AArch64 用户态 QEMU 各 29/29，
浏览器状态单元测试 18/18，暂存验证 2/2。

## 以原版为考官

两根的 status/nftables.js 与 cbi.js 相同；下面为 SHA-256。

| 输入 | 摘要 |
|---|---|
| nftables.js | d1be9a0c33790498171e4ec6206729a8a8a978be1dd57849d1ad8cf8047f3c4f |
| cbi.js | 0102055c56e2e0bf7e190eb1df37f5bc4e3be13afe1fb11e4d1276d3d35859de |
| 25.12.6 armsr/armv8 generic-kernel.bin | 2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0 |
| 同版本 generic-targz-rootfs.tar.gz（仅取匹配模块） | b781548d30886845176fee8256e115188029de0c42af252ffc6ea94a62794381 |
| fw4 print，2,856 B | 7667d9fb01dbeb09005df7b736017dd481c2763fcc5296310607e764a6710e3c |
| nft --terse --json list ruleset，7,009 B | eb0463745ef5a352df9d9adae286c9dda11542ed5ca40d57367db9c2d648f8d9 |

只在 PID 1、测试标记和内核参数均通过且仅有 lo 的无网卡、
无持久盘 ARM64 RAM 客体中，用合成网络、lan 区和默认策略
(input/output ACCEPT、forward REJECT) 分别运行 H/V 的 fw4。
实际内核加载之前先检查语法，再读出 1 表、21 链、18 规则。
重启独立客体时导入同一份已经核对摘要的 **输出**，避免因
剔除旧解释器而把生成策略和读取状态混为一谈。
custom.json 不加载到内核，故意含同名异族、未知钩子、列表、
计数阈值、前缀、端口范围、判定映射、游离表达式与标记。

## 视觉回归

Chromium 驱动两个版本的真实 CGI HTML、正式主题、旧版资源或
原生 Wasm，禁外联。同源拦截中给两边同样输入。对比 kernel、
custom、空数组、缺少 nftables 属性、kernel 加旧表提示五组；
H 英文、V 英文与简中，各 1366×768 和 390×844 触屏，
亮暗各一次。旧表读数用含 LF 后接 “-A ” 的合成文本，
两个 stat 探针均返回未找到。全页 RGB 字节摘要不含 PNG
元数据；同时对照标题、哈希、滚动位置、链接及元素坐标；
页头、警告和页尾用可见文本，其余含隐藏提示的原始文本。

首帧 60/60、悬停 9/9、链跳转 9/9、关闭提示 3/3 一致，
共 214,921,344 个 RGB 像素，另做 3 组原版自对照。交互在亮色桌面执行。
[桌面扩展输入](screens/stock-nftables-custom-en-0-0-native.png) ·
[手机内核输入](screens/v041-nftables-kernel-zh-1-1-native.png)

反例优先：

* `%.1024m` 不是以 1024 为基数。原版把点后的部分当精度，
  分母仍是 1000，严格大于才换单位。1,024 B 显示为 1.0 KB，
  1,536 B 为 1.5 KB。初稿在英文扩展输入上差了 12,739 个像素。
* 简中需带 “nft amount of flags” 的复数上下文；分隔词 “ or ”
  的查表键去两端空格，英文查表失败则保留两侧空格。
* 相同 outerHTML 不能证明可见行为相同。合并相邻文本节点
  让英文手机判定映射错开 161 个像素，桌面标记宽度差 1/64 px。
  仅拆分文本节点的三组对照消除了差异，最终采用不产生布局
  盒子的边界，未改字体、宽度、缩放或像素阈值。

## 不能只看截图

H/V 各跑原版、候选和候选 + #57（rpcd-data
`c8ba0d933ec721c5bcada7c299c1080b92287b65`）。Chromium 同源请求经串口
送到客体回环上的 uhttpd，静态资源由对应根或候选暂存树提供。客体内
动态请求没有 RPC 替身。#57 组合在启动前还断言未装 ucode 可执行文件、
LuCI 版本和时区脚本、rpcd ucode 插件、旧 luci.js。不能据此声称其他
消费者已经全部迁移。原版匿名登录表单可能先发出被拒绝的 uci/get，
判断以登录重定向和后续真实读回为准，并未把匿名拒绝算作成功调用。

* 6/6 经登录读回同一完整 JSON（含 metainfo 共 41 条）、21 链、
  9 个链接，首个跳转到 #fw4.input_lan、scrollY=1278。
  两根未安装旧表 save，IPv4/IPv6 两种协议的读取都返回 404，未破坏主表。
  候选缺令牌、错误令牌 8/8 拒绝。独立 CGI 快照中，仅 luci-base 的
  viewer 在 H/V 原版和候选均为 403；合成 root 为 200。
* 同一个只读检查员只授权 luci-base 与 luci-mod-status-firewall，
  保持菜单可见。另启两轮只去掉 cgi-io.exec 或只去掉具体命令的
  file.exec。每轮均重新启动 rpcd 并重新登录，模式间不复用授权。
  两根均为允许 200、拒绝 403/403，拒绝时 CGI 自身退出 255，
  响应无规则。合法令牌配未知 source 6/6 返回 400。
* 向候选单独注入 60 层嵌套集合和带标签、引号、%s 的展示值。
  H 英文与 V 简中都只渲染字面文本和站内片段链接，未产生新标签、
  外部请求或嵌套倍增（#view 内 HTML 15,936 / 15,868 B）。
  这是有限输入反例测试，不代表对任意体积或深度的证明。
* 回归共用 CGI 读取的日志入口：V 的 logd 环形缓冲区和仅有日志
  文件两种场景，均在真实客体浏览器经过系统日志、过滤和反选、
  内核日志及时间范围交互，未用宿主机日志。

## 成本、依赖和未覆盖项

| 候选产物 | 字节 | SHA-256 |
|---|---:|---|
| ARM64 CGI | 856256 | e5f9da16676b8c54252fbb1bf7cf5382cc17800537bcb62f249a2fa023223ade |
| Wasm | 579020 | 8aa783243b5ccceecc3ad4c33c407d5df3c67cff3ca3bd022e2db9f599ecf656 |
| 生成绑定 | 41171 | 4cb804a448884539d8339733231cf948552a3dbb909ebefa7fe6abe4ffe63b7b |

相同固定时间、XZ 256 KiB、单线程、保留其余旧文件、5 入口
4 inode 的根目录实验，各前后重复 2 次摘要一致。H 5,081,398 →
5,557,654 B（+476,256）；V 10,311,416 → 10,787,692 B（+476,276）。
较 #62 暂存组合分别多 21,232 和 21,236 B。Wasm 为整页共享下载，
相较 #62 原始大小多 107,750 B；不能把静态体积或少发两个浏览器
stat 请求解释成速度收益（后端仍发起这两次探测）。

两边均保留 nft、cgi-io、rpcd、现有 LMO 和主题。候选路由不再
加载 nftables.js、LuCI 的 view/UI 运行时或旧 ucode 页面。
真实混装 legacy 二进制与大规模规则集未覆盖。若在已获授权、
有恢复路径的独立 AX3000T 验收，固定同一规则集、网络与客户端；
分别读取原版与候选，检查 JSON 计数、链顺序、提示与导航，
交替冷/热加载并记录传输、峰值内存和响应时间；随后恢复原入口，
检查登录及状态读取。对不上即停止替代；本批不做设备变更。
