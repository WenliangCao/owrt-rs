# ujail：可选原生启动与隔离合同

决定见 [0044](../decisions/0044-native-ujail.md)，[证据、门槛和复现](../reviews/ujail/)、
[离线包和回退](../../packaging/ujail/)。目标是固定版 OpenWrt 的启动器，
不是通用 OCI runtime、不可变文件系统或对任意 root 策略的安全承诺。

## 权限边界

- 只供可信 root 启动，实际和有效 UID 都须为零，不能做 setuid 入口。
  服务定义、ubus 权限、UCI、策略文件、hook、根与挂载源、镜像和程序本身
  均由管理员授权。root 提供一个命令并不意味着要自动降权。**仅选择 namespace
  不等于去掉 root 权限**；既要文件系统又要权限隔离时，策略必须明确两者。
  只给 `-C` 的 wpad 不凭空获得独立挂载。只给 `-c` 不足以成为策略。
- 不接受把未受信任的文件当成管理员指定的 bundle/hook。hook 是显式授权的
  特权可执行程序，某些阶段先于凭据收紧，**不是**受最终载荷策略保护的插件。
  允许的读写 bind、外部可写根、overlay upper、被授权的设备和控制接口都
  属于权限本身。固定 FD 解决重解析，不冻结同一 inode 的内容；不支持其他
  写入者同时修改 bundle、载荷、策略、命名空间目标和运行目录。
- [procd](procd.md) 仍然决定是否有 jail。`components/procd/src/proc.rs`
  构造 argv；`instance.rs` 继续保留已有 `trace`、入口存在性和
  `requirejail` 语义。**入口缺失且未要求 requirejail 时，调用方可能根本
  不启动 ujail。** 原生实现只能保证进入本入口后的行为；绝不要删除入口
  来做回退。若服务必须隔离，须先核查其实际服务定义和调用方策略。

## 调用者与 CLI

v0.4.1 的 `etc/init.d/wpad:17–22,34–39` 生成 hostapd 和 wpa_supplicant
的用户、组、能力与 no-new-privs；`sysntpd:73–83` 另有 ubus 和脚本；
`dnsmasq:1279–1290` 有日志、只读文件与套接字目录、可写运行目录。
原版救援 procd 和脚本也保留。`lib/functions/procd.sh` 接受更广的字段；
不能从这三个脚本没使用某选项推断可以删掉该选项。

| 输入 | 行为 |
|---|---|
| `-d LEVEL -t SEC -n NAME -P FILE -E` | 诊断、TERM 宽限（默认 5 s）、名称、写子 PID、要求隔离；原生失败始终停止。 |
| `-e VAR -- PROGRAM ARG…` | 只按名称传入已有值，额外 `container=ujail`，高调试级别含 `LD_DEBUG=all`。在 `--` 或第一个位置参数停止解析，保留载荷的原始 Unix 字节。不是 shell，不解释字符串。 |
| `-U USER -G GROUP -C FILE -c -S FILE` | 名称、组、五套能力、no-new-privs、seccomp。无其他 namespace 也仍有独立监督进程。 |
| `-h HOST -N -f -F -j PID:NS,…` | UTS、网络、用户、cgroup、加入已有 namespace。支持 user、mount/mnt、ipc、uts、network/net、cgroup、pid、time。精简模式新建 namespace 时自动补独立 IPC 和 PID，不替换显式 join。仅 join 不隐式创建。 |
| `-r SRC[:DST] -w SRC[:DST] -p -s -u -l -D -o` | 只读/可写 bind、proc、sys、ubus、日志、udebug、只读根。普通 bind 来源 ENOENT 和缺少可选调试套接字可略过；已选命令、解释器、库、`-l` 和 `-u` 必需。同一槽位只有同一对象、同一权限的重复请求才可折叠。只读根不把单独授权的可写子挂载改为只读。 |
| `-R ROOT -O DIR -T SIZE` | 外部根、持久 upper/work、临时 tmpfs upper/work。两种 overlay 互斥。路径、目标与容量先检查；要求新 mount namespace。 |
| `-J BUNDLE -i -y` | 从 `config.json` 读取 OCI；立即启动或先等 `container.NAME start`；PTY 主端交给 `container.console_set`。OCI、新网络和控制台都要名字。OCI 只接受 bundle 的 argv/env，不接受额外命令和 `-e`。 |

OCI 处理 `1.0` 系列的 `root`、`hostname`、`process`（argv/env/cwd、
user/additionalGids/umask、capabilities、noNewPrivileges、rlimits、
oomScoreAdj、terminal）、`mounts`、`annotations`、五阶段 `hooks` 和
`linux`（namespaces、双向 ID 映射、readonlyPaths、maskedPaths、
devices、rootfsPropagation、sysctl、seccomp、resources、cgroupsPath）。
只支持 [oci.rs](../../components/ujail/src/oci.rs) 等明确列出的键。
不承诺其他 OCI 版本、外部安全框架、跨 ABI 模拟、cgroup v1 或任意扩展字段。
受支持但目标内核缺失的机制要报错，不降级。bundle 的相对根在同一个
目录 FD 内解析；首次传入的绝对根由管理员指定。
控制对象 `state` 返回 1.0.2、id、status、bundle、可选 pid 和 annotations。
`start` 是接受请求，不是载荷长期存活证明；不可重复。`kill` 无参数为 TERM。

## 启动次序和失败所有权

| 状态 | 前置、效果及失败 |
|---|---|
| 入口 → 计划 | `platform/entry.rs` 验证身份，取得单线程 `ProcessOwner`，标记非标准 FD 为 CLOEXEC，建立 signalfd 并恢复 SIGCHLD 的 wait 归属。`lib.rs` 和 `oci.rs` 将配置拆成父/子私有的计划；校验失败不建载荷。连接主机 ubus，准备可选的 PTY、网络目录和对象。 |
| 计划 → Creating | `namespace.rs` 为每个 PID 固定一个 proc 目录和 NSFS FD。`platform::procd::jail::Launcher` 在唯一线程上仅为后续子进程临时切换 pid/time，然后恢复。固定白名单 clone3 或无新 flags 的 fork，不共享地址空间、栈、FD 表或 wait 所有权。子进程设父死信号，加入其余 namespace，以 `i` 报到并等 `O`。 |
| Creating → Created | 父进程应用 oom、独占 cgroup、ID 映射、网络和 PID 文件，执行 createRuntime。子进程再创建 cgroup namespace、主机名、允许的局部 sysctl 和文件系统，执行 createContainer，进入新根，报 `r`。任何一步出错，关闭信道、终止并回收唯一子进程。 |
| Created → Running | 只有 `Phase::Created(UnixStream)` 拥有一次性门闩。收到 `!` 后执行 startContainer、rlimits、组/GID/UID 与能力收紧，重新设置父死信号，再设置 cwd、查找程序。`x` 后清理继承 mask、确认 CLOEXEC、安装可选过滤器，唯一一次 exec。不使用 shell 或 C 重试。成功时 exec 关闭信道；显式 `e` 阻止 poststart；未收到 `x` 的关闭不算成功。 |
| Running → 回收 | 启动后执行 poststart。父进程在 SIGCHLD/ubus 上等待，批量上限 64 个信号和 16 条消息，不做空闲轮询。首个 TERM 确定 KILL 时限，不因重复 TERM 延长。单一 `Child` 只回收一次；退出值为退出码或终止信号编号。回收后停止已确认建立的对端，执行 poststop，释放 PID、cgroup 和目录。 |

边界：CLOEXEC 的 EOF 也可能是进程死亡。过滤器若连报错写入都拒绝，
或者进程在 exec 交接时死亡，不能凭 EOF 证明载荷已经运行，poststart 可能
观察到极短的退出窗口；以 wait 和服务自己的就绪信号为准。hook 没指定
超时时不凭空加上限；丢失对端、内核不可中断等待和受信任 hook 自己的副作用
不具有跨进程事务保证。只回收明确拥有的子进程和控制组，不把任意外部进程组
视为自己的。SIGKILL、掉电或 OOM abort 不保证运行析构或 poststop。

### 可选的 `-P` 文件

只有需要 PID 文件的服务才多保留两个 CLOEXEC FD：原目录及本次写入的
普通文件。先在同一目录下用 `O_TMPFILE` 写入匿名文件，完整写出十进制
子 PID 和换行、核对长度后，使用 `linkat(AT_EMPTY_PATH)` 独占发布。
因此写入错误、空间不足或同名竞争不会让半行 PID 对外可见，也不需要
按名字猜测失败时应该删哪个文件。若文件系统或权限不支持匿名文件和
链接，则拒绝本次启动；不退回原地写入。启用前须核对实际 PID 路径和
可用 FD。这里保证的是发布顺序，不要求持久化到闪存。

正常收尾时在原文件上复核长度和全部内容，再以固定的目录 FD、不跟随
最终符号链接，复核设备和 inode 后删除。内容改变或目录项已被替换则
保留。最后的核对与删除不是原子的 compare-and-unlink，必须由受信任的
服务管理器独占目录，不接受同时改写。发布后被强制终止或无法完成清理时，
管理员应核对进程、目录和文件归属，不能把任何既存文件都视为可删。

## 逐项核查内核效果

1. **挂载与根。** 在宿主固定来源 FD，`open_tree(CLONE)` +
   `mount_setattr` 只加限制，不清除源安全位；在新 namespace 把传播改为
   递归 private，私有 tmpfs 遮住准备区。用 `openat2` 限定根和目标，
   不沿目标符号链接创建目录；用 `move_mount` 附着。保留 bind/rbind、
   明确的传播、tmpfs、proc、sysfs、devpts、设备、只读和遮蔽。
   `pivot_root` 后脱开旧根，按请求设置根只读与传播。默认 `/proc/sys`
   只读，只有新 netns 的隐式默认保留 `net` 子树，不能覆盖显式限制。
2. **身份和过滤。** 对齐可信文件系统里的用户/组。临时保留必要的
   SETUID/SETGID/SETPCAP，在执行载荷前完成最终能力、securebits 和
   no-new-privs。UID 0 的显式 inheritable 不得超出已声明的权限上限；
   未指定时只收窄继承。seccomp 先验 ABI，按规则首个匹配，各参数取与，
   支持 64 位比较和 masked equality；数字按有符号 64 位 JSON 整数承载
   位模式。标志仅 TSYNC/LOG；不支持 listener。静态和动态程序都走同一路径。
3. **资源。** 独占 cgroup v2 叶子，在加入子进程前设置 cpu/cpuset、
   memory、pids、blockIO、允许的 unified 项和可选的 cgroup-device 策略。
   只在要求时开启祖先控制器，不在离开时关闭可能正被其他服务使用的位。
   只对本实例叶子请求 cgroup.kill，按 inode 逆序移除新建的空目录。
   对端任务尚未退出或控制器拒绝时，报告遗留，不递归删除其他服务。
4. **网络与控制台。** 直接从 UCI 选择 jail、映射 host_device 和 device、
   必要时补 loopback；写独立文件后 rename 发布。新网络 FD 经 host
   `network.netns_updown`，主机 `container.add` 启动单独 ubusd 与有
   `requirejail` 的 netifd；订阅 `service.config.change` 并请求内部网络
   reload。停止时反向传 FD 并按 netifd、ubus 次序 delete。只在各自删除
   成功、再核对目录及对象身份后移除本次的解析器输出和套接字；外部替换、
   不确定回复或留有其他内容时需要人工核实。身份核对和删除不是内核原子
   compare-and-unlink，运行目录须单写者。当前 Rust procd 的 `container`
   服务方法和 Rust netifd 的 `netns_updown` 还不可用；这是外部依赖，
   不是用测试 peer 就能解决的部署问题。

必要条件是 Linux AArch64、procfs、ubus、signalfd、close_range；
依所选策略还需要 clone3、setns、相关 namespace、openat2、open_tree、
move_mount、mount_setattr、pivot_root、tmpfs/devpts、sysfs、overlayfs、
用户映射和权限、cgroup v2/指定控制器、cgroup-device BPF、seccomp filter、
可传 FD 的 Unix socket 或 PTY。不能从 generic guest 推断 Filogic 全启用。

## 有限输入与剩余边界

- 每个策略文件为普通文件，最大 512 KiB；环境至多 64 条（含自动项），
  每个 hook 阶段至多 64 个；ID 映射每轴最多 340 段且编码短于 4 KiB，
  两轴都不能重叠。mount、readonly、masked 各至多 512，设备 256，
  控制组深度 32，设备规则最多 240，seccomp 最多 4096 指令、每条 32 个
  参数条件。它们是审核和资源准入上限，不是设备实测容量。
- 解析小端 ELF32/64 和绝对 shebang；不依赖节表或 mmap。每表 64 KiB，
  每个 ELF 最多 256 个直接库名、每名含终止符最多 256 B。解释器、
  `DT_NEEDED`、常规库目录与有界 `ld.so.conf`；不是完整动态装载器。
  运行时 dlopen、PATH 依赖、脚本动态调用和数据文件需要调用方显式传入。
- inode 别名仅检查一次，需要的每个挂载目标仍保留。查询、解析和 FD
  分配失败停止启动；不能承诺内存不足时能写诊断。管理员需保证监督进程有
  可用的文件描述符和足够内存；无系统整体资源预留或断电恢复保证。
