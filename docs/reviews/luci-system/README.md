# 系统属性：从控件到两份 UCI 配置

[决策](../../decisions/0067-luci-system.md) · [路由](routes.csv) ·
[实际会话](live.csv) · [变更原文](journal.txt) · [提交边界](submit.csv) ·
[原表单行为](oracle.json) · [初始投影](before.json) ·
[浏览器差分](matrix.csv) · [键盘与错误](keyboard.csv)

基于 #65 `b067ec26e46833c1250a5bf5d5206d2ecef9f2d7`，
受测 components/luci 树 `beb41333b0166694725d55a722b291e93eabc0a4`。
H 为 OpenWrt 25.12.6 AX3000T，V 为 owrt-rs v0.4.1。
两根 view/system/system.js 的 SHA-256 均为
`de84bf99630270a5a4acb4e267dbc1daaa62aac288f7490932b7e9d0ff7e68b0`。
[输入、暂存与构建命令](../native-luci/README.md)。私有 Linux CI：
huacnlee/cargo 0.103.0-1，Rust 1.100.1，Filogic SDK，fmt、
Clippy -D warnings、host / AArch64 用户态 QEMU 各 38/38，
浏览器状态单测 29/29，暂存 2/2。非发布构建，不是默认 GitHub CI。

## 实际调用和反例

* 仅在无网卡、无持久盘的 ARM64 RAM 客体内执行。以真实
  rpcd 会话访问 admin/system/system。H/V 各 15 对 CGI 响应
  包括 4 次登录、4 次菜单和 7 次表单；只读 luci-base 的 viewer
  被拒绝；增加 luci-mod-system-config 的 sparse 能看页面，
  再加 unauthenticated 与 luci-base-network-status 的 reader
  能看到可选控件但不能保存。H 的中文请求不能证明安装了中文目录。
* 原版、替换 LuCI、再叠加 #57 rpcd 数据候选，各在 H 和 V 上
  进行 root、reader 两种独立 Chromium 会话，共 12 次。动态请求
  经串行桥接到回环 uhttpd，静态文件取同一根或其暂存内容；
  不使用生产身份。原版在登录前可报一次匿名 uci.get 拒绝，不是
  登录后的调用。进入页面均为 4 标签、446 个时区选项。只读
  路径复核禁用状态和磁盘未变。启动前用 PID 1、内核参数、
  RAM 标记及网卡检查保护夹具；sysntpd 只替换为记录 enable、
  restart 的无操作入口，不启动守护进程，不改实际时间。
* 在主机名 Atlas、UTC/GMT0、conloglevel=8、cronloglevel=7、
  四个默认服务器、lang=auto 的基础上，先点 NTP 同步、编辑再
  Reset；然后按 journal.txt 的值改四页并 Save。六次可写会话
  均显示 22 条变更，顺序和文本相同（摘要不含末尾换行），
  编辑后读回 Boreal 和 Europe/Berlin，但两包磁盘内容仍相同。
  从变更窗口 Revert 回到 Atlas。再改主机名与表格过滤选项，
  Save & Apply：apply_rollback、confirm 均 200，磁盘实读
  Boreal 和 tablefilters=1；记录 restart、enable、enable。
  这是提交和持久化证据，**不是**下游服务已应用、网络可达或
  时钟已同步的证据。未经检查的应用仅验证选择，没有实际提交。
* 另做 V 数据删除对照。前一版（相同服务端源码，修正键盘前）
  在移除所有旧 LuCI/ucode 文件时，两次只剩 UTC。V 自带 Rust
  rpcd 仍按路径解析 15,882 B 的 usr/share/ucode/luci/zoneinfo.uc。
  只恢复这一数据文件即回到 446，最终 V 单替换会话保留它。
  H 单替换保留原 rpcd 所需代码和数据。#57 组合在两根都移除
  该时区文件、旧视图、LuCI ucode 服务和对应插件，改用独立
  数据，仍有 446，且柏林 POSIX 规则与原版一致。不能把组合
  结论归于单独的页面变更，也不能推断系统已不再依赖 ucode。

## 可复核的差分

1. 用 before.json 的给定次序作为本页投影，对同一 URL POST
   当前会话令牌、action=save、before 与 values（JSON 字符串，
   表单编码）。每例新登录，只读或错误令牌 403；篡改初值、缺字段、
   加字段、重复键、无效主机名、NUL、非法服务器、时区、接口、
   非整数的浏览器时间、未知动作 400。每根 13 次拒绝均为零服务
   调用、空会话变更、两包未动。再验证原样保存、关闭客户端、
   缺 ntp 后开启、enabled=0 后开启四例。各一次服务 enable，
   两包仍未落盘。命名添加在 rpcd 变更里呈现为 set ntp timeserver，
   而非字面 add。submit.csv 共 34 条，使用实际 CGI 和 rpcd。
2. oracle.json 是原版页面针对固定应答的 12 组**请求**，不是
   真实执行。缺 ntp 后开启时 add 的 values 为空；关客户端仍会
   enable 并删除依赖项。无效主机名也触发一次 enable，候选不触发。
   同步到浏览器只比请求类型和整数秒，未执行设置时钟。ZRam
   仅模拟原版能力开关，两根默认均无该标签，未验证候选运行结果。
3. Chromium 156.0.8078.79；H 英、V 英/中，root/reader、
   1366×768 桌面和 390×844 触控、亮/暗，24 组。固定时钟
   1767225600，使用实际 CGI 框架和受控 RPC，应答项来自同一
   夹具。每组比较首屏、日志、时间同步、语言、回到常规；另对
   可写亮色六组比较编辑、NTP 提供与绑定、增添候选、关/开、
   语言和应用下拉等十态。共 180/180 所选节点内容、几何、
   标题/滚动/锚点一致；忽略随机复选框 ID，非完整 DOM 等价。
   整页 RGB **178/180 完全相同**；H/V 英文桌面展开应用菜单
   各有 4 个像素差，x=1189、y=459/460/481/482，红或蓝通道
   差 1。原版独立重复两次均与各自基准一致，不能把差异归为
   随机抖动。[桌面](screens/stock-root-form-en-0-0.png)、
   [中文触控](screens/v041-root-form-zh-1-0-network.png)
   两张候选 RGB 摘要与相应原版完全相同。
4. keyboard.csv 在 V 另测中英两种错误提示、同步意图、候选去重
   和删除、方向键、选择及取消，英文补测左右键、空格和 Tab。
   值包含展开标志、选项、活动元素及高亮项；invalid 与 del 的
   末尾数字记录累计写意图和（如有）页面异常。原版无效保存多
   一次 enable 与一次页面异常，候选保留原错误弹窗而不写入。
   这是浏览器输入与拦截请求，不是服务执行。未穷举拖放、移动
   手势、主题、并发更新或所有机型。无项、异常段及权限错误
   必须另看失败边界，不能将可用性推及所有配置。

## 代价与实机边界

| 暂存产物 | 字节 | SHA-256 |
| --- | ---: | --- |
| ARM64 CGI | 921792 | d1e6048b19105f2e5171853c8850a27bc7974df22b0672b35add2175d290e891 |
| Wasm | 817018 | 3bd9a9bb0df7b011e01fcb8f14fddf17d5c30abd45e262cee6d0433edd903be3 |
| 生成绑定 | 43187 | ffd22725a406d71ff9fe623417b87756fb8f695b4d912cb0e1eb8afa49d89d46 |

同 #65 固定时间、单线程、XZ 256 KiB，保留其余原文件，
五入口四 inode，仅暂存 LuCI；每项前后各两次摘要一致。
H 5,081,398 → 5,625,654 B（+544,256）；V 10,311,416 →
10,855,684 B（+544,268）。比 #65 分别多 31,744、31,740 B，
共享 Wasm 多 63,103 B。未证明加速、降内存或整机净收益。

未接触真机。后续只在有独立授权、可回退的隔离同板环境里，
固定 H/V 与候选版本，记录服务链接、系统时区、日志目的地、
NTP 状态及业务连续性；用同一受控时间源和本地浏览器复测
时区、夏令时跨界、重连、超时撤销、服务实际读回与冷/热资源传输。
只读身份不得产生动作。若失联、状态不一致或越权立即中止，
按预先验证的恢复方案恢复两份配置、服务链接、时间源和原管理
入口，复核登录及业务。不得在日用设备直接执行这些实验。
