# 资源准入、降级与回收：证据和覆盖台账

**可以验证的是 5 个组件的局部上界，不能保证整台路由器永不耗尽。** 本次从 `fc31d52b7e1cd81375a53bed5bc1b31dc8765db6` 单独开分支。下面的测试与统计对应[五笔生产提交的末尾](https://github.com/WenliangCao/owrt-rs/commit/904ff6981ec60acd6aa2b64ae8af53471a49e354)（完整 tree `6af596796624ba58e639fb7d403d052430298383`）。后续台账和决策不改二进制。阈值取舍、与 C 的有意差异及调用方见[决策 0031](../../decisions/0031-resource-admission.md)。

## 复现

Linux x86_64 隔离 CI；`rustc 1.100.1`，`cargo 1.102.0`（huacnlee/cargo 0.103.0-1），使用已缓存的锁定依赖。不要在路由器上跑。仓库根执行：

```sh
sh docs/reviews/resource-bounds/verify.sh
```

脚本固化本次使用的分组选项、离线锁和预期数量；逐项结果在 [results.tsv](results.tsv)。每次只编译一个组件、一个测试线程，单组件最长 240 秒。测试只用局部容器、匿名 IPC、临时文件、假 PID、替身或小型合成数据；不启动系统服务、真实 DNS 解析、子进程动作或设备操作。第二次使用 OpenWrt 25.12.6 mediatek-filogic SDK，GCC 14.3.0，AArch64 musl 标准库，QEMU user 10.0.13。配置示例（SDK 和 runner 已安装；`STAGING_DIR` 指 SDK 下的 staging_dir，`TOOLCHAIN` 指其中的 toolchain 目录）：

```sh
export STAGING_DIR TOOLCHAIN
export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc"
export CC_aarch64_unknown_linux_musl="$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"
export AR_aarch64_unknown_linux_musl="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-ar"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$(command -v qemu-aarch64)"
export QEMU_LD_PREFIX="$TOOLCHAIN"
sh docs/reviews/resource-bounds/verify.sh
```

| 最终测试组 | x86_64 | AArch64/QEMU | 支持的结论 |
|---|---:|---:|---|
| ubus | 7/7 | 7/7 | 计数与字节不变量、队列持有、释放描述符、正常回复与通知顺序 |
| rpcd | 10/10 | 10/10 | 运行/待答/断连、拒绝进入解析、模拟 fork 和继承、MTD 窗口 |
| httpd | 5/5 | 5/5 | 完整列表或错误、统计省略、既有 JSON 封装和批次停止 |
| procd | 10/10 | 10/10 | 假任务回收、环境规则、既有 trigger 重排 |
| dnsmasq | 4/4 | 4/4 | 记录容量、通知聚合、原有 PCAP 文件和掩码 |
| 合计 | **36/36** | **36/36** | 同一组测试，不相加成 72 个独立用例 |

额外限制：开发阶段较宽的 `dump::tests::` 过滤还选中了不同模块的 `dns::daemon::dump::tests::server_dump_preserves_scope_and_c_fallback`，host 通过，QEMU 失败。单独复查时 `scope_index("lo")` 报 `bad interface name`，QEMU 系统调用跟踪中 AF_UNIX 数据报 socket 创建返回 EPERM；未改测试或把它算作通过。上表明确列的是 `dump.rs` 四个测试。五个组件最终 `cargo fmt --manifest-path components/<组件>/Cargo.toml -- --check` 及 `git diff --check` 通过。开发时对 ubus/rpcd/httpd 运行了 `cargo clippy --locked --offline --all-targets -- -D warnings`、对 dnsmasq/procd 运行 `--lib --tests`，均通过；ubus 的测试平台标签、dnsmasq 的长度预检还有后续改动，不能把先前检查当最终树全量 Clippy。未运行全套 C 差分、真实性能基准、设备升级、真实守护进程压力测试或长时间热机。没有 CPU、RSS、闪存寿命或吞吐提升的实测声明。

## 可核查的执行路径

**B1 · ubus/src/conn.rs**：原有通知等待限制未覆盖 `request_until` 的暂存和 DATA 收集。现在 `pending_budget` 先扣除旧队列，通知与普通请求都走 `queue_pending → admit`，在复制小帧前计入完整 blob 长度。正常从队首取走后，下次按剩余量重算。孤立的过期 DATA/STATUS 仍丢弃；匹配 DATA 在调用 reducer 之前另行扣费。错误路径 `abandon → shutdown + rx_reset + pending.clear` 释放用户态所有权；内核中尚未接收的 FD 要等连接真正关闭。没有将通知回调的外部内存混进这个总数。预算初始为 (N,B)，每次只在 n>0 且 cost≤b 时变成 (n−1,b−cost)，拒绝不扣费；故任意前缀的两项和都不超过初值。`frame_budget_matches_prefix_costs` 对 5×9×5⁴=28,125 组四步输入、112,500 次准入与独立的已收列表对照；不是 112,500 次总线请求。FD 测试使用 4 字节预算与本地 socket pair，并验证下一次预算、EOF 与回收。仍需测试多进程总内存和真实桥接重连；预算错误不意味着远端方法没有执行，不能盲目重放。

**R1 · rpcd/src/main.rs、rrdns.rs、rpcsys.rs 与 lucirpc_profile 替身**：原 `mpsc::channel` 与每请求线程无共同上界。`main → serve → Deferrer` 把 8 个许可放在连接循环外，回复通道仍逐连接创建。`Workers::reserve → Admission::defer → Done` 转移不可复制的许可；入队的一刻发送者持有一个，因此其余排队项最多 7 个，容量 8 的同步通道不因满额阻塞。答复完成、断连清队、创建线程失败丢闭包或准备失败，均由 Drop 归还；断连不会给新连接再发 8 个。单许可测试覆盖真实短线程在运行中、主循环持有完成项、交付后重新接纳、旧连接无法跨代投递、丢弃接收端释放排队项。rrdns 参数校验后先拿许可，再找服务器、打开套接字和复制地址；注入连接函数证明拒绝时不执行它，已准入的准备错误正常归还。其余调用方 file.exec、rc.list/init、rpc-sys.upgrade_test、luci-rpc 两个方法复用同一入口，部分前置校验和构造仍在许可前。未故意制造真实线程创建失败；永久不返回的 worker 仍占一个槽，未保证同一池内各方法公平。

**R2 · delayed.rs、rpcsys.rs、uciobj.rs**：`Children::start` 在 fork 前检查，非正 PID 不入队，成功的 PID 直到 `reap` 才释放。`reexec_pids → from_saved` 排序去重，继承数超额时保留回收责任；测试从 8 个假子进程加入重复和额外 ID，验证连续拒绝，不执行 fork，模拟移走两个后再接纳。真实 waitpid、HUP、升级、重启和恢复出厂设置未执行；旧版本环境变量解析和后代进程资源不由这个数量保护。

**R3 · iwinfo/utils.rs**：原分区全量 `read_to_end` 改为一块 4096 字节栈窗口，分区字节数不再决定这个缓冲大小。逆序步幅 0x800 个双字节字，首偏移是分区长度向下取偶后模 4096；每个识别字段都在同一窗口。逆序时 AR 命中就停，Rt/MediaTek 命中继续，因此正序中最后一个 AR 胜出，无 AR 才用第一个后备。先写局部副本并等读至 EOF 才提交。混合标识、奇数分区、末尾半字、7 字节短读、最后读取错误均有测试。仍读完整来源，未承诺 I/O 时间上界，不外推到其他设备数据库。

**H1/H2 · httpd/src/bridge.rs**：`do_list → list_response` 防止各路径分别有界、合在一个 JSON 对象却没有总预算。普通缺失对象仍跳过；跨路径累计不够、底层超额时，丢本地结果并返回 -32603。两项、两字节的替身覆盖恰好够、少一字节/一路、缺失及无路径错误。字节只计算原始键与签名，不是解码后的 JSON RSS；一轮 lookup 的临时结果尚在，串行 deadline 也不变。`Bridge::record → CallStats::record → inventory` 对调试计数同时限制键数和总键字节，保留旧键、计数饱和、排序只借用行；2 键/6 字节测试验证汇总与排序。main.rs、fast_tests.rs、profile.rs 仅初始化字段。未改变空闲池 8 个连接、生产默认关闭 call-log、可选清单仍按原时机写文件；没有磨损总量保证。

**D1 · dnsmasq/src/dump.rs**：`udp_with_context → record_size → Backlog::fits` 在构造记录前校验长度和额度。PCAP 文件头也计入；部分写仍持有原分配，`step` 完成或永久错误 `pop` 才扣回，WouldBlock、Interrupted 和 0 字节写不改变持有量。保留每步 16 KiB 写预算。`Notices::push` 超额不调用格式化闭包，`take` 只附加一个带总数和最高严重度的摘要。测试覆盖计数满、边界字节、释放 FIFO、纯整数极值判定和连续三轮单槽通知。无 logger 时仍有界，但不保证记录可见；PCAP 文件本身不会自动轮转，配置的存储空间仍需独立限制。

**P1 · procd/src/dispatch.rs**：原 `Dispatch::call` 成功后会直接追加任务。现 `queue_scripts` 先探测是否有脚本，再检查任务数，按 envp 容量、键值容量及脚本向量和字符串容量加入待持有字节。脚本扫描途中超过额度，释放候选，不提交前缀；成功时一次性排序并入队。任务持有数据不再改变，`pump → retire_finished` 只在最后一项且无运行子进程时删除。测试以一个槽、两条虚构路径验证边界、首项排序、空操作、在途和假 PID 回收。环境展开、当前候选、排序临时区、脚本本身的开销以及进程树不计入持有量；不把这里的额度误算到独立的内核热插拔事件流。

## 逐文件和函数索引

[rust.tsv](rust.tsv)（以文件路径为键）存 471 个 Rust 文件的行数、SHA-256、完整阅读状态、待核对的规则、路径证据/下一步、声明数、分支语法数和每类首个调用行。校验路径集合、行数和文件摘要均与 Git 源码相符；第二次生成逐字节一致。`yes` 仅限读完并核对最终文件的 delayed.rs 和 dump.rs；其他文件只核对改动、调用链、局部代码或结构，不将自动抽取冒充通读。`defer:consumer` 需核消费者与回收条件，`owner/time` 需核所有者和时限，`key-space` 需核键空间，`input` 需核输入上限，`caller` 需查间接路径，`fixture/tool` 不把夹具当常驻服务。分类按脚本优先级给一个入口，不是“其余类型安全”。未修改的 457 个 Rust 文件仍有未闭合路径。

独立报告脚本只读 Git blob，不执行目标脚本或编译目标。环境：Python 3，tree-sitter 0.26.1、tree-sitter-rust 0.24.2、tree-sitter-bash 0.25.1、tree-sitter-c 0.24.2、tree-sitter-python 0.25.0；不是构建依赖。检查固定生产版本（浅克隆需包含该提交）：

```sh
rev=904ff6981ec60acd6aa2b64ae8af53471a49e354
idx=docs/reviews/resource-bounds/index.py
python3 -B "$idx" --rev "$rev" ledger | cmp - docs/reviews/resource-bounds/rust.tsv
python3 -B "$idx" --rev "$rev" summary
for mode in files modules units sites errors; do
    python3 -B "$idx" --rev "$rev" "$mode" > "$mode.tsv"
done
```

`units` 输出声明起止行、所属 impl/模块、分支和直接调用类别。`sites` 逐调用输出所属函数、行、包围它的条件/循环/闭包位置；可按 `--prefix components/rpcd/` 缩小。Q 队列，A 分配/增长，C 容器/索引，B 缓冲读写，P 连接/进程，R 重试/等待，L 生命周期，G 局部保护。词表有歧义（例如 join 不一定等待线程），不做类型推断、宏展开、跨函数数据流证明或可达性判定。`errors` 保留恢复节点，含 Bash 23、C 6、Rust 1（工具模板 `tcp_snapshot_one_index_screen.checks.rs:2` 含待替换索引类型）。脚本的 Make/patch/workflow 行标记不等价于语义解析；ucode、内嵌脚本、生成代码和尚未分类的输入不能据此签收。

固定版本共 1,081 个文件。Rust 252,996→253,794 行，声明 9,032→9,076（8,861 个函数体、197 个签名、18 个宏定义，含测试），1,648 个 impl/模块/trait 标记，35,755 个分支语法节点，22,911 个直接调用标记。另 237 个 shell、61 个 C、26 个 Python 文件共 1,382 个函数定义。全树 24,649 个直接标记中 13,202 个带包围分支信息；这不是 13,202 条跑过的路径。

| 目录（先按独立 crate 归属） | Rust 文件 / 声明 / 调用标记 | 本次核对的边界和剩余工作 |
|---|---:|---|
| dnsmasq 主包 | 162 / 3733 / 8385 | D1；另核 `dhcp/lease::set_script_backlog` 按 max(2×容量,64) 扣当前与积压，分配还要过容量门；`neighbors` 等待与负缓存各有 256 界，TFTP 专用监听与单端口容量规则不同。不能把这些和 DNS cache 槽数当全局字节界。配置代、DNS/TCP 生命周期和跨组转发积压需另测。 |
| dnsmasq/platform | 17 / 122 / 70 | 接口索引经 if_nametoindex；见 QEMU 限制。未验证进程和内核资源余量。 |
| dnsmasq/fuzz | 5 / 0 / 0 | 入口由宏生成，零个显式函数不意味着零工作量。未跑 fuzz。 |
| fw4 | 16 / 358 / 891 | input::read_open 保留打开失败和读中断的差别。整份规则、集合文件和渲染占用依赖配置；不能人为截断后照常提交防火墙。需验证整体拒绝和上个生效版本保留。 |
| httpd | 11 / 367 / 1083 | H1/H2；`-N 0` 是显式不限，不能擅改。待测连接、脚本和 TLS 的联合峰值。 |
| logd | 3 / 85 / 158 | stream_pending_limit=max(3×ring,1 MiB)，总界 max(该值,4 MiB)，64 个流。大 ring 下不得按固定 4 MiB 估算；未量 allocator 和管道占用。 |
| netifd | 22 / 696 / 1649 | process.rs 每轮读取及部分行各 256 KiB；wireless_setup/teardown → wireless_pump 的顺序影响设备生命周期。未证明可合并队列，需重载和异步回调顺序证据。 |
| odhcpd | 12 / 329 / 850 | control 双向通道容量 8、请求体 16 KiB，DHCPv6 租约数 4096、IA 回复 512；不是内核路由或 PD 回滚积压上限。 |
| platform | 23 / 233 / 125 | 审阅 delayed_exec/reboot 的 fork 返回值与调用方归属；FFI、信号、epoll 的全局 FD 预算没有设备证据。 |
| procd | 25 / 399 / 1151 | P1；另有按子系统保留最新目标和失败延时重试、按路径去重的 watch_pending。动态键数、子进程行为和 PID 1 延迟仍需验证。 |
| reload-config | 7 / 57 / 174 | engine::read_baseline 读至 4096×320+1 检测超限，不能据此限制单个配置文件；需对照命令失败与基线保留。 |
| rpcd | 36 / 748 / 1388 | R1–R3；rrdns 并发参数 ≤1000、超时参数 ≤5000 ms，不等于解析总时限。会话寿命、外部插件子树和各方法临时分配未给总界。 |
| ubus | 10 / 303 / 634 | B1；零/负超时及跨方法串行耗时仍按各调用方处理。 |
| ubusd | 16 / 293 / 1009 | client::can_queue_command 单客户 64 条且 2 MiB，含续传键；enqueue 单端发送上限 1 MiB。不是所有连接、对象或订阅总界。 |
| uci | 20 / 250 / 535 | read_cache 的 32 KiB 输入/暂存、128 KiB 保留检查是缓存准入，不是对合法配置大小的限制；需另核整份导入/增量重放峰值。 |
| tools/benchmark | 15 / 153 / 547 | 样本和子进程计量为离线工具，保留证据口径，未对长观察期设截断值。 |
| tools/owrt-tools | 27 / 771 / 3705 | bench::analyze、构建和镜像工具由输入规模驱动；需独立宿主容量与证据完整性策略。 |
| 其他独立 Rust 工具 | 44 / 179 / 557 | 包含屏测模板、独立探针；未启动设备、网络或实机工具。 |

**审查约束。** [Rust 规则](../../RUST_GUIDELINES.md)固定版 136,201 字节，SHA-256 `e69533b0541a5d185ad9d8304f5eb5cf4b033135b7046f89c499b6126dced3b6`。按已核对的 M-TAUTOLOGICAL-TESTS、M-MOCKABLE-SYSCALLS、M-HOTPATH、M-MEM-REUSE、M-PANIC-ON-BUG 做局部核对；没有完整逐段阅读凭据，不宣称全项目符合。代码相对基线共 14 个 Rust 文件、+1049/-251 行（含测试与原逻辑移动）。未新增运行依赖，不改 SDK、镜像或设备。要证明持续过载下服务间隔离，仍需独立环境里的真实服务组合、长期内存/FD/子进程/存储水位、失败后的恢复和正常客户端时延证据。当前仅能确认上表所列局部机制。
