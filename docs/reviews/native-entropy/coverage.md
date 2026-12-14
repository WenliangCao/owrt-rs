# 覆盖账本：系统熵

[逐定义索引](source.tsv)按源归档的路径和行号列出 115 个 C 定义（含条件编译变体）和 10 个发布件 Shell 定义。由 [ledger.py](../../../tools/entropy/ledger.py) 去注释、字面量和预处理指令后按这组源的定义格式提取；不是通用 C 解析器，不计宏、原型、内联汇编、纯声明头，不能把 125 个入口当作 125 次动态覆盖。主命令先校验来源、数量及整张表。下表区分由合约覆盖、保留、未选用和未验证的路径。测试根为 [tools/entropy](../../../tools/entropy)，业务库为 [components/entropy/src](../../../components/entropy/src)。

## 入口与依赖闭包

| ID（定义数） | 判定 / 新边界 | 可执行检查、未覆盖范围 |
|---|---|---|
| DAEMON (4) | `urngd_init/done/usage/main` → `service::run/options` + 固定入口；无全局服务单例 | 发布 ELF 与原生 `-S`、错误选项、启动、TERM、INT、procd 启停、当前时钟拒绝。未将日志时间戳、无效多字节短选项的每一诊断字节或启动中每个信号时刻等同。 |
| FEED (4) | 移除 pool_info 分配、内部 memcpy、OUT 回调和授信；交由 `Conditioned::gather`、`feed_until_ready`、`ready`、`send` 和析构 | 初始必混，冷态 0…1,024 次后转就绪；初始化/分配/读/写/等待失败分别终止，错误块不交给 mix。真实设备冷态待测。 |
| ABI (1), CORE_IO (7) | 核心 3.0.0，malloc 的 collector 和 2,048 B 访问区每轮释放；无外置线程源、外部加密库或 FIPS 状态文件开关 | 与归档三文件比较、版本检查、硬缺时钟和健康门；分配失败经安全接口建模，不声称实测 C 分配器耗尽或芯片质量。 |
| CLOCK (2), TIMER (4), THREAD_OFF (5) | ARM 用原 CLOCK_REALTIME 路径；x86 的 rdtsc 不代表 ARM。选用高分辨率版本；软计数线程分支逐项标作不纳入 | `health.c` 假时钟只供失败路径；真实 ARM 指令在 QEMU 的两个虚拟计时器上运行；无硬件采样。 |
| HEALTH (7), START (2) | `jent_stuck`、一二三阶变化、APT、RCT、粘滞失败标志、启动时钟检查保留；额外检查最后未满窗 | `health.c` 断言 APT 基准值之后第 324/325 次边界、reset 后仍失败、OSR 1…4 的 RCT 两侧；`check.in` 验证错误 9 退出 255，不自动换源。未分别注入所有硬件异常。 |
| SHA3 (16), JITTER (6) | 保留 little-endian 转换、Keccak 轮、SHA3、抖动采集、memory walk、非 stuck 次数、输出后额外轮；**没有新密码算法** | 原 SHA3 KAT，负控禁止优化，双频来宾。KAT 是实现检查，非熵统计、独立密码复核或正信用依据。 |
| SIGNAL (10), LOOP (12), EPOLL (4), AUX (19) | 调用方只需一只 random fd 与服务信号；旧 waker、注册、分发、清理以 poll + 异步退出替代。超时/interval/进程注册/子信号管理没有此服务的业务负载；即使旧循环有空表分支，仍不移植这些 API | 两个信号，默认 procd 与前台服务，2 s idle 差分；不承诺 libubox 等价实现。无法分辨长时空闲或所有唤醒源。 |
| LOG (10) | 仅 KMSG 和已选 stdio；无 debug 构建和 CLI 守护。身份、默认日志设置、syslog 和 udebug 其它用途保留在共享库 | 原 `usage` 和 stderr 检查、合格与失败日志、错误时无字节输出；不声称日志设备失效时仍送达。 |
| CLI (2) | `getrandom` 参数、TTY、二进制、0 flags；两个层次 `fill` 和 `send` 分别保证完成读和写 | 正数前缀 4,096 × 3、边界/溢出；9 种长度 × 4 种步距、EINTR 读写、零进展/超长返回/EAGAIN/ENOSYS；真实程序使用长度、写失败、TTY 而非比较随机值。 |
| LOAD (3), SAVE (1) | `configured`、`directory`、`inspect`、`load_one`、`save_one`、`Pending`。81 先默认后自定义，99 先自定义后缺省。读失败非致命，保存不吞错 | `check.in` 的 normal/safety、`probe.c`，真实发布 preinit 钩子、UCI conf2dir 和 saved delta、权限/路径/锁/写入中断、恢复。见下表。 |
| PROCD (3), PIVOT (3) | 两份 init 脚本逐字节保留，80 与挂载组件不改写；`do_mount_root` 在 81 前，必须延后选择 | 两个 S 链接的 boot 入口对真实 ubus/procd service list；模拟 source 后更改选择；独立 UBI 首启、温启。未执行配置归档恢复分支中的账号补行、reset 擦除、真实 sysupgrade 或板上 reboot。 |

## 结构约束和失败路径

| 范围 | 不变量和反例 | 证据层次 |
|---|---|---|
| 原始/条件化/内核/持久化 | 原始计时值不跨 C ABI；只有成功 64 B 产生 `Conditioned`。读取旧种子的类型与 `Fresh` 不同，`Pending::stage` 只接受后者。估计不能作为 kernel 操作参数。 | 类型检查 + 负路径测试；不声称形式证明 C、内核和所有 ABI。 |
| 服务状态 | 每个非终止轮只有 gather → mix → wait 一条路径。对轮数归纳：成功完成 k 次 wait 后恰有 k 次完整 mix；Cold 进入下一轮，Ready 唯一出口，任何错误无新增整块。阻塞或信号退出不保证活性。 | 有界遍历 + 真实 TERM/INT、初始化失败、procd 无 respawn；上界是测试域，不是实际重试轮数限制。 |
| 计数与中断 | 唯一进度是非零且不超过剩余长度；`EINTR` 不推进；`fill` 失败时该块从未传给 stdout。前缀已写则不能回滚。 | 确定性短传输、错误序列与 CLI 全系统差分。 |
| UCI 与目录 | 固定 root 管理的 dirfd，缺失目录不在一次查找中重新授权，/var 下逐层检查；`/proc/self/fd` 身份确认。覆盖、基础文件及保存区前后核对 inode。软链接、非普通文件、可被组/他人写入、>256 KiB 不合格。 | 真实 `uci -q set`、conf2dir、delta、非可信文件和目录、超大配置；2 s 协作式预算不抢占内核 I/O。假设可信 root，不承诺抵御任意有特权的并发修改或写入期间内容未改 inode。 |
| 存储可用性 | 不用同名前缀猜挂载：statx 的 mount ID 与 mountinfo 精确匹配。要求 mount 与 superblock 均 rw；/overlay 为持久介质、upper 正确且同挂载，READY=2，无已发布 reset 请求。 | 前缀碰撞、全部截断、只读、错误后端、超长表、独立 ext4、tmpfs、UBIFS 上层、PENDING、缺失标志及 reset 标志；jffs2/f2fs 规则未在板上验收。 |
| 保留项与恢复 | `check_destination` 在 `directory` 中先于目标查找检查父目录身份。状态、预备状态、复位标记及待恢复归档即使缺失也属于其它组件。不同路径但目录同设备同 inode 不可绕过；同名异目录和相似名字不被误拒绝。 | `controls`：2 个挂载点 × 5 个路径 × 读写，活动根归档读写，已有不透明标志的 2 个别名 × 读写，已有标志下普通保存，共 **27** 项拒绝。核验不存在的项不出现、原始 inode 保留、普通配置恢复后正常轮换、已存在标志未删除或替换。使用独立内存盘，仅检查元信息；未发出或执行复位。 |
| 挂载别名与卷状态 | `mounts::direct` 按目录的设备号关联同一后端，`ready` 对真正挂载于 `/overlay` 的文件系统应用同一状态门。原始路径可写不是充分条件；无独立挂载的普通目录不提供控制权。 | `blocked_volume`：缺失状态、PENDING、后端只读、已有不透明复位标志 × 原始入口、同文件别名、子树绑定中的已有文件与新文件，共 **16** 项拒绝。每项验证既有 inode 和暂存槽，每组在另一个独立 ext4 上成功创建或轮换，解除只读后正常别名立即恢复。第二块盘另用 chroot 验证缺少或仅有普通 `/overlay` 目录的直挂根。UBIFS 温启也验证 bind 下的未就绪、复位、恢复。 |
| 写入 | 不持锁等 CRNG；持锁重验路径后独占创建。锁冲突、短写、SIGXFSZ 都不改变旧文件；中断后只清理受信私有槽。新建用 NOREPLACE，轮换核对旧身份。先同步文件，再 rename，再同步目录并重验实际路径。 | `probe.c` 的 flock、127 B 限制及两种信号处理，进程中断留下私有槽并在下次恢复；持久层二次启动。rename 后失败只报错，不删除已落位的文件。并未断电验证闪存屏障。 |
| 选择与恢复 | 发布默认未改；双路径一个目录链接切换。不能安装损坏的原生文件，恢复不能反过来依赖该文件正常。 | 非法参数、损坏模式、模式正确但内容不同、忙锁、重复选择、预载钩子切换、移除原生执行位后回退并重新走原始命令。 |

## 观测器也必须可能失败

* `test_recorded.py` 另对三种原生来宾的控制名和卷身份检查分别删除、改数和重复结果，旧回执不能满足新合约。
* `test_metrics.py` 逐条删除/重复/替换 72 行 ABBA 时间表，另测负计数、恰在门槛、离散、方向反转、少行和错误来宾类型。输出正确结束标记还不够，必须按顺序具备所有检查结果。
* SDK 的 ELF 动态符号用 `readelf -W -sD`。发布件可能已去节表，单用 `--dyn-syms` 在本镜像漏掉 Dropbear 的 `getrandom` 导入；以 libc 定义和 Dropbear 未定义引用为对照。字符串命中不是调用次数，动态拼接路径也不能被该扫描排除。
* 不把 `started` 当老服务完成采集的证明。原版先记录再采集，`uloop_run` 入口会清除取消状态。前台测试先等启动、再确认睡眠，信号前恢复正常处置；未对极早信号宣称逐指令等价。
* `ready` 是在来宾中执行阻塞式 `getrandom 1 >/dev/null` 成功之后的标志。原版只在该标志后启动，避免用未验证的旧记账操作初始化来宾。主机不运行熵服务、种子工具或加载任何测试模块。
