# LuCI /admin/system/mounts：隔离验收

[决策](../../decisions/0075-luci-mounts.md) · [路由](routes.csv) ·
[提交](submit.csv) · [真实会话](live.csv) · [页面](mounts-visual.csv) ·
[触屏时序](timing-visual.csv) · [LED 回归](leds-visual.csv) · [大小](size.csv)

[桌面挂载表](screens/mount-table.png) · [手机简中根目录提示](screens/root-notice.png)

**两个出厂根都没有 /sbin/block，页面都是 404。** 下面的正向实验用惰性工具
显式打开同一菜单条件，并不证明 AX3000T 已装存储驱动或能使用外置介质。
只在无网卡、无磁盘的 ARM64 RAM 客机内运行。没有向真实设备写入。

## 锚点

接 #73 f6039bd29dde2d0aa6246d945902d316e1ee9f9f。
受测 components/luci 树 dd8fd84f0895c612d41a750388c60406180ea62a。
[H / V 来源与公开根](../native-luci/README.md)：
OpenWrt 25.12.6 AX3000T、owrt-rs v0.4.1。H 和 V 的
view/system/mounts.js 相同。私有 Linux CI：huacnlee/cargo
0.103.0-1、Rust 1.100.1、Filogic SDK。两清单 fmt、Clippy -D warnings；
CGI 主机、AArch64 用户态 QEMU 各 71/71，浏览器状态 33/33，stage 2/2。
运行 wasm-bindgen --target web，stage 使用 V。不是发布构建。

| 内容 | SHA-256 |
| --- | --- |
| 原版 mounts.js | 9c79149d38f36fe8e36af77b3d24c5693006e64a4031ea68a7be063043094bfa |
| CGI，1,052,864 B | 0b4f14d02488096ff65140cbedfcf8f6dd41218a8b00d79411d2228f61f75ad3 |
| 生成绑定，58,098 B | b10b52ee3dc8d32e942caef2a9f933a6445f1579e465cee98af2fda352f8e6fd |
| Wasm，1,049,082 B | c55af707972c70b4ffcf6455f599f80cf4c0832e48eb17937fb378a48f87efdc |
| #57 native-luci-data | f3a7ff41b16ea910f8f628ef061cb767e62bee06df066fba823ed734ee078a04 |

#57 单独从 c8ba0d933ec721c5bcada7c299c1080b92287b65 构建，包括各自根的
版本与时区表。主机 103/103；用户态 QEMU 一次自启动 ARM 测试进程
报 Exec format error。重跑 102/102，另以 OWRT_RPCD_UMASK_TEST=1、
--exact file::tests::write_respects_umask_and_masks_special_mode_bits
--test-threads=1 在独立进程执行同一子用例 1/1。不是单次全绿。

## 如何复核

1. 原公开根只读。用临时 initramfs、armsr 25.12.6 内核、QEMU virt、
   Cortex-A53 TCG、256 MiB、-nodefaults -nic none、无 drive。
   PID 1 核对临时标记、owrt_trial=1、仅 lo、没有真实块设备和无线。
   身份是合成 root、只读 settings、无该页权限 viewer。原版和候选
   比较登录、菜单、英文及中文请求状态共 44 对。无 block 时均 404；
   增加可执行替身后 viewer 403，另两者 200。此表只比状态，不据请求
   语言断言实际翻译；中文渲染另测。
2. 仅在 RAM 根内：/sbin/block info 报 demo1（ext4、DEAD-BEEF、
   Atlas）、demo2（swap、6666-7777、Extra）、mtdblock12（jffs2、
   0000、Onboard），每个 8192 个 512 B 扇区。/etc/filesystems 为
   exfat、ext4、vfat。/mnt/Demo disk 是 4 MiB 的 fixture tmpfs，
   填充 384 KiB。断言替身仍在位，mount 与 /bin/umount 只记计数，
   后者只收上述唯一路径；detect 只输出带 synth 的合成配置。
   getMountPoints 另含根与 /sys/class/block 的 RAM 绑定。
3. fstab：settings 的 anon_swap/anon_mount/auto_swap/auto_mount/
   check_fs = 0/1/1/1/0，delay_root 8。main = DEAD-BEEF、
   /mnt/Backup、ext4、noatime、vendor_field preserve；missing =
   标签 Spare & Standby、/mnt/Second；scratch = /dev/demo2；
   absent = UUID BEEF-0000。后四行类型依次 mount、mount、swap、swap，
   enabled = 1/0/1/0。每个直接提交使用新会话，在两根各跑 57 例，
   各 47 拒绝、10 成功。对照状态码、会话变化、调用计数、原文件。
   external 和 prior 先暂存一项，拒绝探测后仅保留原差异；命令返回
   7 时 HTTP 200 的载荷必须是 7。仅 detect 替换文件，核对后复原。
4. 真实 ubusd、rpcd、uhttpd 回环。Chromium 拦截测试域，静态资源
   从同一根或 stage 读取；动态请求经串口传给客机内 HTTP/1.0。
   登录重定向在桥内按同一路径接续 GET；不是 TCP、TLS 或重定向压力
   测试。H/V × 原版、候选配原 rpcd、候选配 #57 × 编辑、只读、
   即时操作 = 18 条流、78 个读回点。#57 组合不装旧 LuCI JS、控制器、
   原 rpcd ucode 插件与原视图，H 保留其他调用者需要的库。
   原版匿名阶段的 UCI 拒绝按流计，不能按 CSV 行累加。
   - 编辑：取消修改、同项重开仍在高级选项；UUID 改 Extra 标签并改
     /mnt/New target、exfat、ro,noexec；交换项改 UUID；新增、删除；
     切两枚复选框并拖动第二个交换项到第一个前；保存、刷新、撤销。
     逐步核对实际会话顺序、字段、两个未编辑哨兵与磁盘原件。
   - 只读：能看详情，保存、新增、删除、探测禁用。另直接拒绝越权。
   - 即时：卸载、挂载、探测各计一次。读回 synth.enabled=0 和
     /mnt/Synthetic。此处没有测试实际挂载、交换启用或整机 Apply。
5. 视觉与上面的实时流分开。Chromium 156.0.8078.79，DPR 1，
   桌面 1366×768、触摸 390×844，浅/深色，H 英文、V 英文和简中。
   无初始语言注册时 V 的 zh 请求其实回退英文，不能当简中证据；
   简中另按出厂默认项设置 luci.languages.zh_cn，检查 body 的实际
   语言及 LMO 中文。原版加载原 HTML、JS 与录制 RPC；候选加载真实
   CGI 输出、绑定和 Wasm。为消除 statvfs 的 RAM 空间波动，仅在此
   视觉样本用原根 getMountPoints 的三项结果固定返回；V 候选截图
   改用 H 的原提供者载入该样本，不用来证明 V 运行时兼容。
   - 两角色各看首页、表格、四项和高级标签；root 另新增两类及查看根
     目录提示。204 对可见关键元素文字、矩形和导航全等；137 对 RGB
     全等，其余每图最多 28 像素有差异，单通道最大 1。不裁剪、不遮盖。
   - 反例：最初快速点选根目录时移动弹窗漏掉滚动。修订后额外比较
     一次事件内连选与等待 350 ms 再选，12 对几何、文字、导航均等。
     连选后滚动英文 15、简中 11 px，等待后均为 0。10 对 RGB 全等，
     另两对各 7 个像素不同，单通道峰值 21。不是所有动画帧全等。
   - 共用控件后复测 [LED 样本](../luci-leds/README.md)：
     156 对几何、文字、导航相同，85 对 RGB 全等，其余最多 36 像素、
     单通道 1。这里只验证 LED 展示与弹窗切换，没有重做驱动联合验收。

## 成本和剩余验收

重新以同一工具、同一权限和输入建立原根、#73、当前三组，各独立压缩
两次并比较摘要。全根副本仅叠加 stage，保留其他文件，CGI 与日志入口
用硬链接。mksquashfs -all-root -processors 1 -comp xz -b 256K
-nopad -all-time 0 -mkfs-time 0。相对本次重建的 #73，H +21,324 B、
V +21,320 B；绝对值不混用往期报告。不是最终镜像或性能收益。

硬件只在另获许可的可恢复备机做：记录固定 H/V、候选树及可撤回的
外置存储软件包；保存 fstab、挂载表和配置，准备无数据的可丢弃 USB
分区，不在运行根或日用系统上探测。先原版再候选，记录插拔、同标签
不同 UUID、延迟识别、只读文件系统、忙卸载失败、重启后自动挂载和
交换状态；分别比会话、确认、服务事件、mountinfo、/proc/swaps、
输入输出校验、可操作时间及内存。错误目标、意外写盘、确认后未生效
或撤回不复原即失败。恢复原镜像、包、配置和挂载并复核。没有恢复路径
则不开始；不在此流程启用 extroot。
