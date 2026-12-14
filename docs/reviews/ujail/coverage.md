# ujail 调查与验证账本

[主记录](README.md) · [完整函数清单](source.tsv) · [行为合同](../../contracts/ujail.md) · [决策和差异](../../decisions/0044-native-ujail.md)

基准是 `procd-2026.03.13~58eb263d.tar.zst` 的 `jail/`。`tools/ujail/ledger.py`
核对归档 SHA-256，逐个读 22 个源/头文件，消掉注释、字面量和预处理行，
输出词法函数定义、起止行与下表的行为编号，完整复现须逐字相同。
**146 是源码审阅分母，不是动态覆盖率。** 13 个文件含函数定义，归入下表
29 个合同；其余 9 个头文件没有单列函数：`capabilities.h` → CAP，
`cgroups-bpf.h` → DEVFILTER，`cgroups.h` → CG/IO，`elf.h` → ELF/SEARCH，
`jail.h` → MOUNT/NS，`log.h` → CLI/诊断，`netifd.h` → NET，
`seccomp-bpf.h` → FILTER，`seccomp.h` → PRELOAD。函数表含 2 个条件编译关闭时的桩，
4 个另包 preload 定义。还核对上游 `CMakeLists.txt:102–122`、两个名称表
生成器、固定二进制、包数据库，及本仓库的 procd、netifd、ubus、UCI、
platform、默认打包和救援路径。没有将未发生的内核错误算成已执行分支。

下表路径默认相对 `components/ujail/src`，`平台` 指
`components/platform/src/procd/jail.rs` 或其子模块。D = 同一系统 VM 的
发货 C / 原生双跑，K = 独立原生系统 VM 观察或错误注入，T = 主机或客机
纯逻辑与模型，S = 静态/构建核对，P = 合同对端。`tools/ujail/guest-run.in`、
`probe.c`、`lab.py` 给出具体输入及断言；索引名对应日志里的 `PASS`、
`CLI` 或相应模块的单元测试。不能由 D 推出所有上游行为相同。

| 编号（函数数） | 新归属和已走的路径 | 证据、未覆盖处 |
|---|---|---|
| CLI (2)、ENV (2) | `cli/lib/oci`：30 个 getopt 选项；命令边界、服务 argv、显式继承、OCI env | D files、四个程序的只读入口；T packed 选项和不透明参数；诊断与错误码例外见 0044。 |
| SEARCH (7)、ELF (9) | `discover/elf`：程序、shebang、PT_INTERP、PT_LOAD 重定位、DT_NEEDED 递归、路径及 inode 去重、ld.so.conf/include | D alias、ntpd、dnsmasq；T 全镜像 readelf、32/64 位非平坦文件、截断和字节扰动。未枚举 dlopen 或第三方加载器语义。 |
| MOUNT (12)、ROOT (5) | `mount_plan/filesystem`：挂载与权限、外部根、mask、切根、持久/临时层 | D files、root-ro、extroot、oci、两种 overlay 与 lower-intact；K 缺少只读槽位、二次访问持久层；T 传播/选项。没有物理闪存、实际 overlayfs 断电恢复或每种递归传播组合实测。 |
| DEV (3)、PTY (2) | `mount_plan/filesystem/network`：设备、链接、控制台、PTY FD 交接 | D /dev 与 OCI lab-null；K+P 真实 PTY 三路 stdio、读写握手；无串口设备和真实硬件节点验收。 |
| NS (7)、MAP (5) | `namespace/credentials/supervisor`、平台：唯一来源、进程目录、setns、clone3、映射和恢复 | D h/p/F/s、user-map、join、user-proc-denied；K joined-root、bad-join；P 新网络；T 双轴重叠。时间 namespace、嵌套用户映射和全部 join 顺序未做内核矩阵。`-f -p` 在本内核 C 和 Rust 都拒绝，不计成功隔离。 |
| CAP (5)、CREDS (3) | `credentials`：显式/命名用户、组、五套能力、过渡与最终上限 | D 网络用户 101/掩码 0x3400，ntp 123/0x2000400，nobody 有效集为 0；K bad-user、bad-caps、conflicting-caps；T 根 exec 上限。任意文件能力与锁定位组合不是已证明性质。 |
| FILTER (9) | `seccomp`、平台 execute：匹配 ABI、规则名称与 64 位联合条件、安装 | D 动态 seccomp；K static-filter、OCI restrictions、错误配置；观察 mode=2 和一个普通调用返回 EPERM；T 比较解释器。仅本机 ABI，不做跨 ABI 或全 syscall 探测。 |
| PRELOAD (4)、OFF (2) | 原生路径改为 exec 前安装；独立跟踪包保留，不走未启用桩 | S 链接及包清点；D/K 同上一行。不对 utrace、外部 LD_PRELOAD 或禁用 seccomp 的产品作承诺。 |
| OCI (3)、SYSCTL (2) | `policy/oci/worker`：bundle、属性、进程、独立 namespace 键 | D oci；K relative、unrelated、restrictions、private-sysctl，子 UTS 值变而父保持；T 重复键与拒绝域。没有逐项写入全部可选 sysctl。 |
| LIMIT (4)、CG (10) | `oci/cgroup` 与监督器：rlimit、oom、控制器、独占叶、退出清理 | D NOFILE 32/64；K live 中确认子 PID、pids 4、memory 16 MiB/high 12 MiB、cpu.weight 39、oom 40，restrictions 单独用 pids=1 验证一次新增进程返回 EAGAIN；K 既有叶和不存在的控制器设置。没有耗尽内存或施加实际 CPU 压力。 |
| IO (3) | `cgroup`：每设备权重及四种带宽/IOPS 的聚合和重复拒绝 | T 明确的 io.max、cpu、swap、内存、pids 转换与错误；系统 VM 故意无块设备，不声称实测磁盘限流。 |
| DEVFILTER (5) | `cgroup` 与平台 `devices`：设备类型、号码、默认规则、权限、安装 | K device-control 只在自有 VM 对零设备读取被拒，null 可读；T 设备决策表。未授予一般程序载入接口，未探测其他设备。 |
| OWNER (7)、PID (1) | 所有权、`PidFile`、`Group`、`Directory`、`Pending`、`Child` 与 CLOEXEC | D 三个信号例查实际回收；K 继承 FD、PID 文件竞争、配额失败与即时重试、启动取消、确认后清理两次；T 短写不发布、替换和原地编辑不删除。进程被杀或对端失联后不承诺全局事务。 |
| GATE (7)、BUS (3) | `supervisor/worker`：创建与启动分离、一次性门闩、状态/信号、启动错误哨兵 | D 真实 `ubus call service set` → 发布版 procd → `/sbin/ujail` → PID 1 标记；K gated、start、running、duplicate-start、kill、wait、noexec-hook、no-bus。不是完整路由启动。 |
| LIFE (6)、HOOK (7) | `supervisor/wait/hooks` 和平台：转发、TERM 时限、wait、五阶段 | D 37/42/43/9，K wait-owner=27、hook 按序、失败、超时、取消及失败清理。不证明特权 hook 本身的正确性。 |
| UCI (1)、NET (10) | `network`：投影、发布，服务订阅、网络 FD、内部总线握手、重载及撤销 | P 两个完整同名生命周期、真实两层 ubusd、替身容器服务与 netifd；T 只选当前 jail；K 实际缺少服务端时拒绝。没有物理链路、真实虚拟接口或硬件数据面验收。 |

## 反例与校验器的边界

- `-P` 的原实现先创建目标名、再写预期的完整字符串。写入失败时，空文件或
  半行匹配不了清理条件，导致下一次启动报已存在。现在只在全部写完后
  原子链接，写入失败不走路径清理。`supervisor::tests::pid_*` 在普通临时
  目录核对 `4321` 加换行：0–4 字节后返回空间不足、4 字节后误报写完、
  5 字节完整写入，逐项检查写入期间连临时名字也不可见，正常或失败后
  均可立即重试。另测预存文件、写入间隙出现的同名文件、内容相同但对象
  被换，以及保留对象但同长度内容改变。普通文件检查不代替设备断电测试。
  两个原生 VM 还在 `/sbin/ujail -P` 的调用进程单独设置 `RLIMIT_FSIZE`
  为 0 和 1 字节，各要求退出 1、报告 EFBIG、不启动载荷、不遗留名字，
  各自紧接着恢复为 128 字节，在同一路径执行并正常收尾；两次之间不删文件。
  两份日志里 `PAYLOAD-STARTED` 位于失败检查之后、重试检查之前，
  对应恢复配额的那次启动。独立复编的对照 VM 中，1 字节失败记录带有额外的
  `jail: setup:` 前缀，[原样保留](evidence/pid-repeat.log)。判据是错误号、退出值、载荷和路径状态，
  不要求并发诊断逐字相同。
  `pid-quota-*` 和 `pid-retry-*` 的证据也接受独立的缺失负控。
- `ubus` 的既有发送取消测试在模拟 CPU 上可能尚未写出首字节就触发超时。
  用基线复测，失败前实际观察为 0 字节。现在先分配输入、限制发送缓冲、
  在接收端用 MSG_PEEK 确认真实前缀，再触发同一取消；仍要求非空且不完整
  及时间上界。改的是测试的起跑条件，不是生产取消判定。
- 第一次网络对端由测试自己移除 socket，没让内部服务生成解析器文件。
  在旧树 `0c2abda8affc5b6fa5018423448c831ab0454c3b` 的原生 ELF 上换用
  生成输出、只停止 daemon 不清理文件的对端，收到完整 delete 但
  `NET_DONE 0 0 1`（[旧观察](evidence/previous-network.log)）。现在只回收
  删除获确认且仍为原对象的两个预期输出，立即以同一名字再来一次。
  如果目录里有未知对象或对端未确认，不递归清空。不宣称清理可以和另一
  个写入者无锁竞争。
- 测试装载器曾把开发机上的探针链接原样放入 guest，得到失败而非通过。
  `Archive.tool` 现在要求常规可执行 ELF；CLI 内容、每个观察值、hook
  的顺序、完整最终标记、交替测量批次均单独核对，不能用一行退出码代替。
  `report.py` 在内存中删改证据，要求验证器逐例拒绝；APK 增删另有两个
  假下载控制。负控验证的是对这些错误的敏感度，不是形式化完备性。
- 尚未覆盖的并列诊断：若创建子进程和恢复临时 PID/time 设置同时失败，
  `platform::procd::jail::Launcher::spawn` 只返回创建错误，不同时报告恢复错误。
  `supervisor::Runtime::run` 在该次 `spawn(...)?` 立即返回，入口随即退出；
  不会进入服务循环或继续另一次启动。这是本次代码路径核查，未做双故障注入。

## 有限模型分母

- ELF32/64 各 412 个必需前缀截断都须报错；各 432 字节 × 4 种扰动检查无
  panic，即 824 个截断和 3,456 个局部变体，不要求所有变体语义都非法。
- `seccomp::tests` 七个比较 × 8 个常量 × 8 个输入 × 2 个调用 × 3 条
  断言，共 2,688 个解释器结果，跨过 32 位和符号位边界。不是所有 64 位
  值或内核验证器的证明。
- 平台设备表单规则 2 × 7 × 2 × 2 × 2 × 7 = 784 个解释结果；
  ID 映射 8 × 8 个相对位置；小能力集上限 8 × 8 组、每组三个断言。
  这些分别检验边界、重叠和集合性质，不是 Linux 整体隔离证明。
