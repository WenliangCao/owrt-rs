# LED 配置页：从浏览器到服务输入

[决策](../../decisions/0074-luci-leds.md) · [路由](routes.csv) ·
[直提](submit.csv) · [会话](live.csv) · [联合验证](chain.csv) ·
[手势](gestures.csv) · [视觉矩阵](matrix.csv) ·
[桌面](screens/stock-root-leds-en-0-0.png) ·
[移动](screens/v041-root-leds-zh-1-1-lan.png)

**四条路径都能确认；四条都需要在本夹具中显式运行服务才能观察到
目标写入。** 本夹具故意不注册服务触发器，并把 LED 目录替换成
普通文件，不能据此推断自动重载失效，也不能把文件当成驱动。

## 输入

接续 #72 944e219c96a69e2b940960cec01ebe0f2f962c21。
受测 components/luci 树 d8f19249143bdc46a067cae71126f5d9af16cfcb。
[H、V 根摘要与暂存方式](../native-luci/README.md)：
OpenWrt 25.12.6 AX3000T 与 owrt-rs v0.4.1。两个根的
view/system/leds.js 及 led-trigger/*.js 逐字节相同。

| 输入或候选 | SHA-256 |
| --- | --- |
| leds.js | 62f4797990e8380cda053ae0a19c1725811aa50137b68c3dd908e35399bfe7d5 |
| timer | 59498fbb07aa56d90233e423ac8202d88a324f047f638d80f47293991458e0b4 |
| none | f58f1552f5019976cf567513d3577b7ebede98e784156459306dc5ee2fb31932 |
| netdev | 40d900e27c7f35ff41134d673120e50be8c387bba20375a8f74b5938e39ede38 |
| heartbeat | 223d2088b989dd3eeb9a0d265a6e3e7baa8a4cd4d09aad4a01bd01d5d3bd6d2a |
| default-on | 01d478334bd8f0ba341c0f35a2264ab584512a425c3dd90681e2b3b2278b98bf |
| CGI，1,052,864 B | ab20698c59dc6c24b98c26e369fc20b1c78356508e013524dab5a83fa6ce87da |
| 生成绑定，56,665 B | ba57bbbc5360f50ebe81eff0af31f49eeab9407fd181f6871c4c4dbf00e232ff |
| Wasm，1,024,589 B | 8b39dcf652a77266bc5d62c8cbf07cb2c00f727741facd09e074cfc673b5a9fc |
| #56 服务 | 52f8e8ee291928e40dba26a873f050a7ccbd6c82814ef6e1c2a3133de0c0bc0e |

私有 Linux CI：huacnlee/cargo 0.103.0-1、Rust 1.100.1、
Filogic SDK。fmt、Clippy -D warnings，host 与 AArch64 用户态 QEMU
各 66/66、浏览器状态 33/33、暂存 2/2。验证不等于发布构建。

## 如何反驳或复核

1. 只在无网卡、无块设备的 ARM64 RAM 客机运行。PID 1 验证 ram、
   owrt_trial=1、仅 lo、没有无线或真实灯。将空 LED 类覆盖成
   RAM 目录。四个目录均设 brightness 12、max_brightness 255、
   trigger 为 `[none] default-on timer heartbeat netdev custom-fixture`；
   联合验证另把受测属性预置 0。system 保留非灯段并按序追加：

   | ID | 名称 | sysfs | 触发器与其他字段 |
   | --- | --- | --- | --- |
   | status | `Status <demo> & text` | red:status | heartbeat inverted=1 custom_owner=retain |
   | lan | LAN | blue:lan-1 | netdev dev=lo mode="link tx rx" interval=50 |
   | activity | Blink | usb | timer delayon=25 delayoff=100 |
   | green | Green | green | none default=1 |

2. viewer、只读 settings、root 分别检查登录、菜单、路由和语言，
   H/V 共 22 对状态码一致；viewer 403。两根各直提 43 次：31 次
   拒绝，12 次成功（含空保存）。跨类型、伪 ID、无效排序、隐藏
   字段、重复模式、控制字符、无权限、陈旧表单均不新增修改。
   live-stale 先在同一会话改 green.name，提交旧页面后只剩先前
   的 prior。每次直接核对会话日志以及未提交的磁盘文件。
3. Chromium 156.0.8078.79 经串口桥访问客机回环 HTTP，使用
   真实会话、UCI、ubusd 与 rpcd。H/V × 原版、候选、候选配 #57
   去掉旧 LuCI 脚本及 ucode × root/只读，共 12 条流，54 个状态。
   root 取消编辑，改 heartbeat 为 timer（301/795、间隔 800），
   改 netdev 为 link、link_1000、tx 有序列表，新增 default-on，
   删除新行，拖 green 到 lan 前保存，再撤销。每次核对会话顺序、
   目标内容、自定义字段、磁盘与两个亮度哨兵；匿名阶段 UCI 拒绝
   单列，按流而非按行计。只读不允许修改。
4. 独立的四次联合验证：两根分别走全原版与 CGI/Wasm+#57+#56，
   前两次编辑后点击带回滚的保存并应用。均收到一次确认 200；
   读回已提交的 timer 和三项模式。此时两个亮度仍为 12。
   重新验证客机标志、无无线设备及各 trigger 与夹具文件同 inode，
   再显式执行 `/etc/init.d/led start`。均返回 0，每组 13 个属性
   均与 chain.csv 一致，包括关闭 rx，保留另一灯 25/100，
   green=255。没有用 CGI 直接写 sysfs。
5. 固定客机产物与 RPC 样本，封闭 owrt.invalid。桌面双向列排序、
   触控拖动预览与落点、选五种模式后的折叠、输入 demo.1、取消，
   20/20 对观察一致。触控拖动用合成 TouchEvent，非实体屏幕。
   H 英文、V 中英文 × 桌面 1366×768/触控 390×844 × 明暗 ×
   root 八态、只读五态。原始布局采样、控件文本、几何与导航
   156/156 相同；完整视口 RGB 93/156 逐像素相同，其余每幅
   最多 36 个像素、单通道差值最多 1。没有裁剪、遮盖或阈值抹除。
   先前反例：新增时选中 timer，但帮助文字先沿用最后一行的
   已知触发器；多选多于三项需省略标记。按实测保留，重跑矩阵。

## 成本与边界

单线程 XZ 256 KiB、固定时间、每个输入独立两次相同摘要。暂存根
H 5,081,398→5,709,378 B、V 10,311,416→10,939,388 B，
较 #72 分别 +25,484 B、+25,460 B。保留未退休的文件，不代表
最终镜像，也不宣称性能提升。自定义插件、内核拒绝写入、热拔插、
自动服务事件与物理亮灭均未在这里验证。

硬件验收仅限另行授权的备用同板（约 25–40 分钟）：固定 H 或 V，
保存原配置和服务开关，选非启动/告警用途的灯，在全原版、仅页面、
组合、撤回四组比较。按实际支持项改一次 timer、一次 netdev，
记录 GET、保存、确认、服务重载计数、trigger、delay_on/off、
链路变化及视频亮灭周期，比较浏览器首次可操作、负载及常驻内存。
确认成功但未触发、写错灯或撤回后未还原即不通过。恢复原镜像、
原 system 和服务开关，核实原状态及灯行为，不在日用 WAN 做链路实验。
