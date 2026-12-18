# LuCI /admin/system/flash：隔离验证

[决策](../../decisions/0076-luci-flash.md) · [路由](routes.csv) ·
[直连 CGI](direct.csv) · [原工具只读试验](readonly.csv) ·
[无效文件校验](image-test.csv) · [回环实测](live.csv) ·
[页面](flash-visual.csv) · [审查框](review-dialogs.csv) ·
[同版本重复截图](repeat-spinner.csv) · [挂载页回归](mounts-visual.csv) ·
[体积](size.csv)

[桌面镜像审查](screens/image-review.png) · [移动简中操作页](screens/actions.png)

**不是设备升级验收。** 全部在无网卡、无磁盘的 ARM64 RAM 客机中使用
合成配置和无效文件。未写硬件、未安装软件包、未使用用户备份或真实凭据。
没有执行实际恢复、重置、刷写、重启或联网检查。

## 锚点

接 #74 d01318037b0696040211314289f724893e13f6fb。
受测 components/luci 树 5f278fa9439f881882e60a6cdd7d3c4e5527737e。
[公开根来源](../native-luci/README.md)：H 为 OpenWrt 25.12.6
AX3000T，V 为 owrt-rs v0.4.1。私有 Linux CI：huacnlee/cargo
0.103.0-1，Rust 1.100.1，Filogic SDK。两清单锁定依赖、fmt、
Clippy -D warnings；CGI 主机和 AArch64 用户态 QEMU 各 76/76，
浏览器模块 34/34，stage 2/2。运行 wasm-bindgen --target web，经 V
构建 stage。#57 的独立构建、一次用户态 QEMU 自启动失败及拆分复测
[沿用同一产物](../luci-mounts/README.md)，不把它算作本页新测试。

| 内容 | SHA-256 |
| --- | --- |
| H/V view/system/flash.js | da94090435e713e41f842cb4607ec23d77a82f9cfc974c19eae454c7b4949c61 |
| H/V sysupgrade | a24e6fec8f95643736e2b67844621f72e5f57339c5a3cfc07541f750f09d1c29 |
| H/V validate_firmware_image | 344d0f57b3af9ee13bb1fb4e64eca931d431b3c5157076d693d72a585fc46d43 |
| CGI，1,118,400 B | 77f5a65c3c1c73ddd818c3f9e5df0443e26108f8f41b1648d7d77a72b32c477e |
| 生成绑定，63,510 B | 1f7b448fccc3139f3790d8eb05340b67e181f029b9d29212afa253b824a944f9 |
| Wasm，1,093,415 B | c07fcbd4afeec068a11bebcb3bebce9d4db188a8e71c40adcb8edb64e34ea224 |

新增 sha2 0.11.3（关闭默认特性），复用项目已有版本。按
[RustSec e38d1f95](https://github.com/RustSec/advisory-db/tree/e38d1f9528843c0beafa140dfd9f646e74728dec/crates)
逐项核对新增的 8 个锁文件包名。命中
[RUSTSEC-2021-0100](https://github.com/RustSec/advisory-db/blob/e38d1f9528843c0beafa140dfd9f646e74728dec/crates/sha2/RUSTSEC-2021-0100.md)，
此版满足已修复区间。不是全库 cargo audit、Miri 或硬件加速验证。

## 如何复核

1. 沿用[挂载页](../luci-mounts/README.md)的隔离启动、空白测试账户、
   会话和浏览器方法。只允许 PID 1、试验标记、lo、无外部磁盘的组合。
   默认把五个入口换成逐次核对过的惰性记录器：firstboot、sysupgrade、
   reboot、tar、validate_firmware_image。准备无 MTD、合成 MTD、
   移走 platform.sh 三种条件；合成表为 0/4/6/8 四行，含
   Firmware & recovery、firmware、rootfs_data。下载目标是内容为
   VIRTUAL-BLOCK-FOUR 的普通文件，备份输出为 SYNTHETIC-ARCHIVE。
   每根每条件 11 个登录、菜单及查看结果，66/66 HTTP 状态一致。
   viewer 无此 ACL、settings 只读、root 可写。V 注册对应语言条目。
2. 每个根直连 CGI 各 43 次：21 个 200（含明确业务错误），15 个 400，
   7 个 403。上传为 131072 个零字节、ASCII control、00 FE，超过普通
   表单上限；核对浏览器将收到的两个摘要。测试短读、陈旧内容、跨会话
   票据、重复确认、错误取消、不可强制镜像、未确认警告以及恢复失败。
   拒绝旧取消时保留新文件；恢复失败时无重启请求。单测另遍历 2,048 组
   容量、覆盖层、平台标志、检查结果和用户选项。这不是 2,048 次设备测试。
3. **另开只读对照**，取回原版的 tar，sysupgrade 包装器只允许
   --list-backup。加入 /etc/config/fixture，原工具与 CGI 返回的有序
   路径逐项相同：H 28/28、V 34/34。gzip USTAR 的普通文件
   etc/config/fixture、etc/inert name、etc/a&lt;text&gt; 各含四字节
   NOT 加 LF。两根均逐项列出，取消后清除；无效归档报错并清除。
   第二组仅允许原平台校验与 --test，输入严格固定为 not an archive
   加 LF，模拟板名 xiaomi,mi-router-ax3000t。原校验 valid=false、
   forceable=true，测试退出 1；候选提示、默认禁止继续并取消清除。
   其中 fwtool_signature=true 不证明签名有效，根缺少 ucert 时上游
   可以按策略返回成功。没有测试有效固件、强制更新或真实平台兼容性。
4. **真实 HTTP 交互**：隔离 Chromium → 专用本机回环桥 → 串口 →
   客机 lo 的 uHTTPd、CGI、ubusd、rpcd。仅允许受控路径、动作和
   合成载荷。桥重建请求头与长度，静态资源来自对应根和 stage；
   不是 HTTPS 或真实 WAN。每根分别跑原版、新页面、再加 #57
   native-luci-data 且去掉相应旧页面/提供者的组合。每臂 5 个新客机：
   编辑、只读、恢复、更新、重置。30 条浏览器流程、156 次状态核对
   （含 30 个初始保护检查）。原版登录前均有一次 uci.get 拒绝，
   保留在表内；登录后未容忍额外页面错误。审查载荷为 INERT、00、
   DATA、CR LF FF 和从 00 到 FF 的 256 个字节，合计 269 字节。
   对比下载名和字节、前后摘要、复选框记忆、取消清除、配置保存两次、
   操作顺序以及二次校验。回环列表输入包含字面文件名中的标签；原版
   创建节点，候选只显示文本。后续所有有副作用的设备命令均为计数器。
   请求数包含登录与协议差异，不能当作速度或内存证据。
5. **页面差分**：Chromium 156.0.8078.79，1366×768 / 390×844，
   浅色 / 深色，H 英语、V 英语和简中，核对 body 语言。重放实际
   CGI、翻译、资源和对应只读应答，点击标签、分区、列表、上传、选取、
   取消。普通列表用 etc/Keep & test，特殊字符反例留在真实回环。
   216 对视口，正文、可见元素位置、导航与控件状态 216/216 一致；154 对 RGB 完全相同。
   非文件选择状态的 168 对，单帧最多 34 个像素不同、通道差至多 1；
   48 对选择 / 已选状态单帧最多 113 个像素不同、通道差至多 33。
   截图未蒙版。选择框背景含原版加载动画；同一实现另采 48 对时序截图，
   不改变页面内容，仅在间隔 165 ms 后再截；最大差异同为 113 个像素、通道 33。另有 16 对真实上传后的审查状态，控件文字、状态、几何全部一致，
   8 对 RGB 完全相同，余下的单帧最多 4 个像素、通道差至多 1。
   初次发现操作按钮没有保留禁用及加载图标、禁用字段不再保留选择、
   审查复选框文字有亚像素差异；修复后重跑。抽查共用字节格式化的挂载页
   51 对，文本、几何及导航 51/51 一致，34 对像素完全一致，最大差 3 个像素、
   通道差至多 1。首次回归误把 17 个简中状态与英文基线比较；确认语言后
   改用 #74 真正的简中基线，未改动产品来迎合错误对照。未覆盖每一种错误文案、输入法、浏览器或系统主题。

## 体积与保留条件

每根使用同一 mksquashfs、XZ 256 KiB、单线程、固定时间、无尾填充，
每种两次且 SHA-256 相同。只叠加 stage，其他文件保留，日志入口与
CGI 硬链接。整项相对公开根 H +684,480 B、V +684,484 B；本页相对
同条件 #74 分别 +35,100 B、+35,100 B。**没有节省空间或加速结论。**

上板之前需在可丢弃环境补齐真实备份生成、超大清单与文件边界、并发
替换、会话失效、网络断开、真实签名链和错误回收。硬件验收须另行授权，
按恢复手册在可恢复的备用同型号设备上，以原版、仅此栈、再撤回的顺序，
先只读核对工具和分区、下载摘要、峰值内存、tmpfs 剩余量及取消清理。
涉及写入的验收须独立授权、验证离线恢复后才可考虑。以独立启动版本、
配置读回、LAN 和 LuCI 可达性作为结果；错误重试、误删、失联或无法
恢复均阻断默认切换。不能由本页状态推断 UBI/NAND、断电或配置恢复安全。
