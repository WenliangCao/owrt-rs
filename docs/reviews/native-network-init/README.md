# S19 firewall / S20 network：原版控制面行为

[决策](../../decisions/0096-native-network-init.md) ·
[固定入口](../../../components/init/examples/originals.sha256) ·
[两根摘要](reference-summary.csv) · [80 个观察窗](reference-steps.csv) ·
[108 个有序调用](reference-calls.csv) · [14 次注册](reference-service.csv)

**这里的运行记录全部来自原版入口，不是 Rust 候选成绩。**
基底 #59 `8028d18be50a59a9fd38f40e856cb012159be9b5`。
H、V 的公开根与隔离边界见[首批服务](../native-init/README.md)。
本次 Rust `components/init/src` tree `754dfa0fa9f75de3b6b83dfe4032420c1037ec8b`。
公有工作流包含 init 的 host tests、Clippy 与 AArch64 musl 检查，
不交付可用作隔离客体输入的目标 ELF。以对应提交的检查结果为准。

## 观察到的契约

* H=官方 25.12.6，V=owrt-rs v0.4.1；双根均为无网卡、无外接块设备、
  无射频的 AArch64 全系统 RAM 客体。原始 init.d 入口、procd、
  ubusd、netifd 和 CLI 实际运行，**fw4 仅为记录器**，nft 不可用。
  脚本哈希相同不等于下游相同：network.reload 及 network/wireless
  配置事件各观察到 H 多 6 次 service.get_data，V 没有这些调用。
  因而按各自根比，不以跨根忽略调用来宣称相同。
* 两根各 40 个窗口。monitor 开始到结束分别见 192、150 个入站
  invoke 标记，包含观测标记、窗口间活动及结束后的监视器自身清理；
  **不是**被测入口发起的业务调用计数。以每步之前的对象 ID 和
  service.list 标记切窗，只取 service、network、network.interface 和
  network.wireless，H 63、V 45。包括测试注入的 service.event、
  netifd 的子调用，不等同于对单一进程的归因。仅在窗口内的其他目标
  为 11、8 次；未记录 lookup 或 STATUS 帧。最后一个 stage-final 标记
  之后不再解析，monitor 自身的 remove 可打印无效 JSON。
* 两根首次 S19 声明均无实例、有 2 条订阅；S20 有 1 个实例、2 条订阅、
  7 个验证描述。两根对应的 7 次注册一一相同。启动别名与 init.d
  路径在 script 字段上有区别。Rust 单测以同一消息的**有序字段**
  重新编码作为比较端，并覆盖 core/IPv6 各开关的四种组合。
  原始 monitor 提供的是 JSON，不是内核或总线上捕获的二进制字节。
* fw4 统一返回 7 时，boot 仍 set、带实例的 start 仍 add、stop 仍
  flush 后 delete，三步均返回 0。reload 与 restart 直接返回 7，不做
  注册或删除。两个相关事件分别触发一次 reload，无关包不触发。
  network 对象不存在时 reload 返回 1，stderr 26 字节。
* stop/restart 先无线 down；K90 或撤销 wifi 可执行位则没有这一步。
  运行时接口顺序为 lab0、lab9、loopback，非写入 UCI 的顺序。
  shutdown 后 running 仍成立。锁占用的 4 个观察窗/根在 release
  标记以前未见选定调用或记录器进入。stderr 包含 ash 作业提示，
  保留摘要，不能从其长度推断服务诊断。
* 每个原版窗口只跑一遍，耗时来自客体 /proc/uptime 差（10 ms 量级），
  含等待、监视器和 TCG 干扰。不是本机或硬件性能对比。调用 SHA-256
  使用 JSON 原字段顺序、UTF-8、紧凑逗号和冒号，不排序。顶层原始哈希
  只用于识别该轮，不要求重跑时随机对象 ID、时间和进程调度相同。

## 复跑与反证

1. 仅在有救援边界的全新 RAM 客体中使用上述公开根。PID 1 先验
   `owrt_trial=1`、专用 RAM 标记、仅 lo、无物理块设备和射频。
   **在启动服务前**把 fw4 换成只记 argv 与退出码的惰性记录器，
   校验其哈希、撤出 nft；不执行规则。清空临时 wireless，network
   按 lab9、lab0 顺序追加两个 proto none 接口，system 追加匿名
   service 的 respawn_threshold=1234、respawn_timeout=3、respawn_retry=6。
   记录四份 UCI（另含 firewall）摘要，结束逐一核对不变。
2. 只拉起 ubusd、procd 和 invoke monitor；按 [reference-steps.csv](reference-steps.csv) 的顺序调用 help、depends、
   enabled、启动别名、状态与生命周期。每窗前用 ubus -v list 冻结
   对象 ID，service.list(name=stage-步骤名) 与 stage-end 划界。事件由
   service.event 注入，等待 2 秒；无关项为 not-firewall 和 not-network。
   held 项占用 /var/lock/procd_服务名.lock 三秒，1.5 秒采样进程，
   释放前另加 stage-release 标记；记录器若提前进入即失败。
3. fw-fail-boot 传额外参数 extra，fw-fail-start 传 instance1。
   五个 fw-fail 步骤只改变记录器退出码 0→7，然后恢复。net-boot 后
   等待 network、network.interface 和三个接口就绪。net-held 同样是
   shutdown，net-no-wifi 是撤销执行位后的 stop，net-absent 在服务已
   删除后再 shutdown。结束检查仅 lo、原配置哈希和记录器未变。
4. **待验证**：只在仓库许可的 CI 或指定构建机核对 huacnlee/cargo 后，
   沿用[服务构建和暂存入口](../native-led/README.md)生成配套目标 ELF；
   对两个全新根只替换 network、firewall 与配套解释器，按上述序列
   逐项比较返回、输出、声明、下游调用顺序及触发器效果。再将旧的
   ifup、wifi、rc.common、procd.sh、validate_data 逐个替为可执行的
   失败哨兵，区分 init 路径与 netifd 后台操作的调用归属。
   改动入口、别名、增添任意 .sh 钩子均应在发出目录前拒绝。单独注入
   restart 中断、总线断开、失效接口和规则加载错误；信号处理、
   部分失败诊断和重复操作的恢复尚未证明。不能把静态测试算作这些运行。
5. **仅硬件后验，未执行**：隔离备用 AX3000T、串口救援及可恢复原镜像，
   固定同一版 netifd、fw4 和无线栈。原根→只换 S19→撤回→只换 S20→
   两者→撤回，每组至少三次冷启动；用隔离端点并行记录首次 DHCP、
   首次 TCP、随后 120 秒重连、规则生效与无线关联，比较进程树、内存、
   启动分位点和稳定吞吐。确认不相关事件不加载规则，禁用无线时不误启；
   任一错误放行、重复断线、服务失联或无法恢复立即停止并从原镜像恢复，
   复核版本与同一业务探针。预留至少 2 小时，不在日用 WAN 上做。
