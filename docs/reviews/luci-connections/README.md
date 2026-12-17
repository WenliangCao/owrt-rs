# 实时连接：要能对到账，也要在正确的一拍显示名称

[决策](../../decisions/0063-luci-connections.md) · [输入](inputs.json)
· [首帧](matrix.csv) · [交互](interactions.csv) · [查名](lookup.csv)
· [六个启动](live.csv) · [中文手机](screens/v041-connections-root-zh-1-1-native.png)
· [英文开启查名](screens/stock-connections-root-en-0-0-native-resolved.png)

基于 #61 `2e6eae53e0cf9228023d102be7038542ab258081`，
受测 components/luci 树 `6abdb4c229d01134ca734857c734abccf31548aa`。
H 为 OpenWrt 25.12.6 AX3000T，V 为 owrt-rs v0.4.1；
沿用[根、工具链与命令](../native-luci/README.md)和
[隔离实验条件](../luci-interface-graphs/README.md)。非发布 Linux CI：
fmt、Clippy -D warnings、host 与 Filogic SDK + 用户态 QEMU 各 27/27、
浏览器状态单元测试 16/16、暂存验证 2/2。GitHub 默认 CI 不包含这些客体实验。

| 来源 | SHA-256 |
|---|---|
| 两根 view/status/connections.js | 7f18d86829d2a77ecea940a09f3b96a1ad73c8ce486e2566831ac0dcf180f041 |
| 两根 svg/connections.svg | 4d86cd04ad441e69b4a8cc7a3f981537583a2409067dc1169202b4bf9a2bea30 |
| 两根 ui.js | 00c1708f28fcd8991dbb259c1377911f65599fd71a9b1393469e8efc47375c52 |
| AArch64 CGI 856,256 B | d2c218a435893d8352c56bb6486c4c624293960760fb1e0e9772fa6b54cf30e9 |
| Wasm 471,270 B | caa5a6d1bda7e29d92669aa961a0066beaafd02d58c8521fbdaf9d88e322013d |
| 生成绑定 40,361 B | f10652cd14e9e323844767475995639e824afa768f7ecf33f80528ca17f27ae5 |

## 使用实际页面，固定 RPC 输入

H/V 各自原版 CGI、菜单、正式 CSS 和脚本与 Rust CGI、Wasm 比较。
在无持久盘和网卡的 ARM64 RAM 客体分别验证 /admin/status/realtime/connections：
合成 root 200，仅有 luci-base 的 viewer 403。Chromium 156.0.8078.79
隔离同源，禁外联；不改 CSS。驱动原版与候选实际页面，拦截 RPC 且
倒序回送候选批次。桌面 1366×768、触摸 390×844、DPR 1、浅/深色，
H 英文、V 英文和中文。每组如下：

* root：inputs.json 的 flows 和 stats.root；empty：空流与空序列；
  single、zero：同一 flows，分别一行和全零序列；full：同一 flows，
  j=0..329，行 [100+j,(13*j)%400,(17*j)%500,(19*j)%300,0]。
* 字体和首帧折线就绪后整页 RGB 先 A/A 再 A/B。60 帧共 62,433,636 像素，4,392 个矩形，74 个状态、222 条折线，差异均为 0。
* 每根英文桌面浅色另外运行六轮。如实输入“udp 192.0.2.”并触发 keyup，
  比较按键后和下一拍；清空、点查名，观察等待、服务名、下一拍主机名；
  再输“tcp secure.example”，关查名并清空，复核回到数字。两根均先用
  租约解析两个地址，只向反查交八个，再补提示及设备。查询的超时
  参数 5000，limit 1000，并非发出 1000 个查询。
* 另做六组：Transfer 和 Source 点击及跨拍恢复；关闭后重开全命中；
  空表开启；115 条记录 230 个不同地址仅前 100 个进入反查；所有
  来源返回状态 6，十个地址各查四次后停；含标记的域名
  `<b>literal & text</b>` 保持文本，未创建元素。lookup.csv 校验
  状态、顺序、RPC 序列与参数的规范 JSON（UTF-8，键排序，无额外空白）。
* 另有 46 张交互整页图，其中 40 张完全相同。6 张等待状态共 551 个不同像素，均在 20×20 的旋转图标内。 此处**不把动画算成零差异**。两根原版与候选按钮的
  尺寸、位置、伪元素和实际 mask-image 一致；CSS 内嵌 SVG 有 1 秒
  无限旋转。原版自身相隔 160 ms 也发生变化。逐帧列出原始差异数量、
  包围盒、重复采样差异和未裁切 RGB 哈希。
* 独立延迟实验 H/V 各一次，按住反查 3.11 秒，期间没有新轮。
  暂停并立刻恢复，送回标记旧名字，未更新也未追加旧一轮主机提示
  请求；新一轮重新解析且正常显示。不是实际 DNS 服务器测量。

初版在所有静态帧上也相同，却有两个反例。两个 1024 B 会话分别
携带 18 和 2 包。仅比较 data-value 会在升序时错排；原版实际上用
“原始字节数,带包数的显示字符串”排序。另一个是空队列时过早恢复
按钮。修复后重跑，不把“先看到主机名”当作性能提升。
[共享图表](recheck-graphs.csv) 14 帧、[共享排序代码](recheck-routes.csv)
16 帧做快速 A/B；后者用 #58 已保存路由 CGI 响应与新 Wasm，不是
路由 CGI 重测。

## 内核→RPC→浏览器，未注入响应

1. 使用 [官方 ARM64 客体](https://downloads.openwrt.org/releases/25.12.6/targets/armsr/armv8/)
   generic-kernel.bin（2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0）
   和同版 generic-targz-rootfs.tar.gz
   （b781548d30886845176fee8256e115188029de0c42af252ffc6ea94a62794381）
   内的 nf_defrag_ipv4、nf_defrag_ipv6、nf_conntrack，后者启用 hooks
   和 acct。启动前限定无网卡、无持久盘，客体内校验 PID 1、临时标志、
   仅 lo。**不在宿主机、路由器或真实网络执行。**
2. 在 lo 上使用文档地址 192.0.2.8:80 提供仅含合成文本的 HTTP。
   一条 keep-alive 连接保持 ESTABLISHED，另用 127.0.0.1:8080 提供
   管理页，通过受限串口转接真实请求；本地登录、Cookie、授权、文件、
   采样和 RPC 均未拦截替换。预热 luci-bwc：第一读可能尚无文件。
   只做一次即断开的请求会落入 TIME_WAIT，不应计作活动流。
3. 各根三次独立启动：ref 原入口，native 只换本候选，57 再叠加
   [#57](https://github.com/WenliangCao/owrt-rs/pull/57)
   `c8ba0d933ec721c5bcada7c299c1080b92287b65`，最后一组无原版
   浏览器 JS、LuCI ucode 和解释器；H 仍需其他进程使用的共享库。
   原版匿名登录页可能先出现 uci/get 拒绝，记录 302 后的认证页面，
   不把匿名请求算作成功业务。
4. 6/6 由 /proc/net/nf_conntrack 两方向核算：H 643+768=1,411 B、
   11+10=21 包，V 279+404=683 B、4+3=7 包。三种入口各自与所在
   根内核、RPC、页面一致。图中 TCP 为 1。暂停 3.7 秒调用数保持 1；
   开启查名并恢复，合成租约 workstation 和实际 /etc/services
   产生 workstation:WWW，关闭后回到数字，四拍完成。零次反查：
   租约已满足这条连接的全部地址。没有向外部 DNS 发送地址。

XZ 256 KiB、单线程、固定时间 1、all-root、无 xattrs、无填充，两次
输出一致。保留原版根 H 5,081,398→5,536,422 B，V 10,311,416→10,766,456 B；
相对 #61 增加 **16,780 / 16,780 B**。Wasm 原始体积增加 111,327 B；
不能从压缩量推断首次加载、内存、CPU 或真实流量差异。

板上仍需另行授权。在隔离 AX3000T 同板同配置按原入口→候选→还原，
用文档地址的测试端点维持已知 TCP/UDP 与 IPv6 会话，分别检查低负载、
多流、硬件流量卸载前后、只读角色、局域网反查可用/超时、设备断连、
暂停与恢复。每轮同时取内核原始行、计数图、表格和已授权解析轨迹，
比较非空计数间隔内的 CPU、内存、请求量和首次绘制。恢复原入口、
资源和开关，重新登录复核；任何越权、串用地址、卡死或账目不符即停止。
未做真实路由器、WAN、硬件卸载、外部 DNS 或非 Chromium 验证。
