# Dropbear 初始化：注册消息不等于能登录

[决策与差异](../../decisions/0098-native-dropbear-init.md) ·
[三轮摘要](summary.csv) · [114 个原版窗口](windows.csv) ·
[13 份原始声明样本](../../../components/init/src/dropbear/registrations.json) ·
[对应 Rust 断言](../../../components/init/src/dropbear/tests.rs)

**所有客机观测均为两份原版入口**。基底 #85
`1c86bb969af87a57fbe4e916dea5bf1666e9c513`。H=官方 OpenWrt 25.12.6，
V=owrt-rs v0.4.1，见[来源与服务实验](../native-init/README.md)。
两份 init.d/dropbear 均为 12,451 B，SHA-256
`2bed21dcd3c6324c1ebfb75cf3c76952c0d258f33feacc675aec200e64a63ab1`；
rc.common、procd.sh、network.sh 分别也同源，ubusd、procd 和 netifd
的 ELF 则各不相同。Dropbear 服务和身份工具（指向同一 ELF 的链接）
在每个客体启动前分别替为惰性记录器，不进行 SSH、认证或真实身份操作。

## 观察

六个 AArch64 全系统 RAM 客体。三轮各 H、V 一次。每根 57 个窗口、
62 次选定入站 invoke、27 次 service.set；两根对应窗口的退出状态和
有序调用内容均相同。输出摘要 56/57 相同，status-held 的 stderr 不同；
按窗口划分的身份工具调用 55/57 相同。这里的分母是窗口对，不是独立
服务或性能样本。没有测 Rust 端到端运行、监听效果或设备收益。

* **fixed**：每根 32 窗。空配置仍生成三类缺失身份并发布空声明。boot
  记录 S19 路径；重载改用标准路径；restart 先 delete。状态查询在
  同名服务锁释放前无业务调用。停止后 K50 返回 1 而 killclients 为 0。
  多实例场景中 ForceCommand 为单个参数，三个自定义项保留首尾有效值，
  窗口上限 10,485,760。十二次重复回环只发布十个端点。五个无效段
  不占实例编号。旧配置的备份与原始字节相同，二次声明相同。一次生成
  非零退出且仅留下部分文本，未安装残片；重试补上缺项。
* **异步反例**：固定等两秒，config 的 set 落在 unrelated，接口事件的
  dump 落在 if-unrelated，set 甚至进入 if-stop；两个根在接口事件的
  逐窗 verify 次数也不同。由这个切窗推断“不相关事件触发重载”是错的。
* **joined**：每根 14 窗。相关事件等到三个验证记录出现，再获取并
  释放同一把 procd_dropbear.lock。config.change 在 H/V 各一次 set，
  窗口 3880/3820 ms；interface.up 各一次 dump 后 set，6270/6330 ms。
  两个无关事件只观察到注入本身，四秒观察期内无验证或注册。耗时含
  主动等待、TCG 和观察器，绝不能当作设备启动/重载性能。
* **edge**：每根 11 窗。补足列表接口、禁用、无效条目的修复订阅、
  全空白接口、显式身份、大小写与端口拼写。尤其要区分 `-p 0022`、
  `ssh_0022` 与数值 22。发现缺少约束的原注册后，候选对少数高风险
  条目故意不照搬，详见决策；这里并未观察真实监听。

## 复核

1. 在全新一次性根启动前替换 /usr/sbin/dropbear 与 /usr/bin/dropbearkey
   （后者原为链接）。PID 1 验证专用 RAM 标志、`owrt_trial=1`、
   仅 lo、无物理块设备和射频、空身份目录、两个记录器散列且无相关
   监听。服务记录器仅核对固定前缀及 PID 文件路径、计数并等待。
   身份记录器仅用合成文本标志模拟三个算法、验证或非零退出。头尾
   检查服务散列、监听、network/wireless/system/firewall 四份配置。
2. 在临时 system 末尾加匿名 service，respawn 依次为 1234、3、6；
   清空 wireless 与 dropbear。启动本根 ubusd、procd、netifd，等待
   network.interface.loopback 报 127.0.0.1。按 windows.csv 的顺序执行。
   测试里的 NETWORK、MULTI、wait、bad、edge 等配置与观察输入对应。
   对合成身份路径的规则测试仅替换为本 crate 现有常规文件名，不读取
   内容；实际验证器由固定判定函数代替。测试不启动 daemon、不发信号。
3. 每窗前用 ubus -v list 固定对象号，service.list(name=stage-窗口名)
   至 stage-end 之间只取 service、network、network.interface 和
   network.wireless 的入站 invoke（含注入事件及子调用，并非单 PID
   归因）。锁测试占用三秒，在释放前额外用 stage-release 标记。
   summary.csv 的 invokes_per_root 包含标记与观察器清理。原始 monitor
   为 JSON，不是捕获的二进制帧。拒绝重复键。events_sha256 的输入为
   依次排列的 [对象名,方法,参数对象] 数组；set_vector_sha256 只取 set 的
   参数对象数组。均按原字段顺序、紧凑逗号/冒号、UTF-8、无末尾换行。
   测试样本将各次相同的 name、validate 提至第一项，测试时按原位还原。
   same_output 同时比较两根 stdout/stderr 长度和摘要。guest_ms 来自客体
   /proc/uptime，粒度约 10 ms。不发布原始日志、敏感数据或影像。

## 仍需完成

* 仓库 CI：工具链身份锁定为 huacnlee/cargo，按既有
  `make -j2 check-tools check-target`、`make fmt-check test check-rust check-benchmark`
  执行。单测比较完整字段、类型、顺序、失败选择与文件操作模型。
  CI 的 AArch64 musl check 不是链接或执行。通过前不认定测试已过。
* 对应 SHA 的目标 ELF 到位后，沿用[构建与暂存入口](../native-led/README.md)，
  仅替换配套解释器和本入口，在全新双根重放三轮；比较登记向量、
  返回、锁、修复与非目标子调用。生成后新增的验证必须单独计数。
  逐个让旧辅助程序在该入口下失败；再注入无效/损坏的配置、残留备份、
  已有草稿、目录不同步、无空间及重启恢复。进程测试只用隔离的可控
  假进程树，验证调用方、主进程和复用 PID 不受影响。
* 另需明确许可和独立救援路径的隔离验收：固定同版内核、网络和服务，
  仅临时身份与隔离回环先确认监听地址及会话生命周期，再以备用 AX3000T
  和串口救援做原根→候选→原根，三轮冷启动。只在测试 LAN 量首次 TCP、
  首个可用会话及 120 秒稳定性，观察接口上下线后的可达性与身份连续性、
  内存和闪存改变量。任何意外暴露、误伤或身份改变即停止，密钥内容不留档。
  每轮约 10–15 分钟，关机后从独立介质恢复已核验原根。未执行。
