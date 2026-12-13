# 状态机审查：进程、协议回调和请求体的所有权

基线 `fc31d52b7e1cd81375a53bed5bc1b31dc8765db6`，生产代码及回归测试
`d859c59ae2c015ae4719cb0aec300df01e8a3449`。下文按这两棵树固定分母，后面的审查工具和文档不改变产品代码。
没有导入其他未合并分支，没有改固件、上板或运行实际 PID 1。

**结论的边界**：完整枚举了这两棵树的路径和下述语法节点，不等于找到了每个隐式协议，也不等于穷举执行。
对有证据的五组组合状态做了产品改动。两条基线反例、一个有限投影的可达性分析、原始 C 函数决策差分、
分段输入穷举和 CI 用例记录分别回答不同的问题。没有把静态候选数加到测试数里。

## 先看两个失败

| 路径 | 输入和观察点 | 仅加测试的基线 | 修改后 |
|---|---|---|---|
| `procd/rcs.rs::RunQueue::start_jobs` | 串行队列依次放入缺失脚本、有效 boot、有效空参数；第一次 pump 后、reap 前观察队列 | 只剩 `["boot"]` | `["boot",""]` |
| `netifd/proto.rs::task_finish` | setup 脚本结束，要求 helper 却没有 helper，未挂 renew，checkup=10 | `[Teardown, ArmCheckup]` | `[Teardown]`，与 C 同序 |

前者是队列 API 反例。当前 inittab 分词还会过滤空 token，不能据此推断正常镜像已经丢过任务。
后者只在 handler 实际启用 checkup 时产生可见差别。目标镜像默认 handler 未声明此项，不能据此声称修好了设备重连。

## 迁移与不变量

### procd

`instance_start → proc::start → reap → instance_exited → collect_stopped`。
旧表示的投影是 3 个运行阶段 × PID 是否存在 × halt × restart × crash，共 48 种。
`reachability.py` 从初值闭包得到 7 个、51 条带标签边。没有把每次赋值之间的临时值当成外部稳定点。
脚本对重试是否耗尽取非确定性分支，不建模时钟、PID 复用或守护进程重入。它检验的是显式列出的旧规则，
**不是**编译器对 Rust 的全程序证明。`instance::lifecycle_tests` 对实际生产方法逐行检查同一投影和 ubus 字段。

| 现在的 Run | 持 PID | 再次要求启动 | 子进程退出 |
|---|---|---|---|
| Stopped | 否 | 尝试启动 | 无实际 wait；exec 失败模拟退出 127 |
| Running | 是 | 保留 | 普通退出，按有效策略决定后续 |
| Pausing | 是 | 保留 | 不以 halt 删除；停止时抑制 respawn |
| Deleting | 是 | 改成 Restarting | 清 pidfile 后退休 |
| Restarting | 是 | 保持 | 同样先清 pidfile，再请求启动 |
| Retired | 否 | 可尝试启动 | 由上层在通知之后回收 |
| CrashLoop | 否 | 可尝试启动 | 不回收；保留最后失败的可见状态 |

- 旧 `restart && !halt` 分支没有稳定入口：两处设置 restart 的路径要么已在 halt 中，要么同时请求 halt。
  非零 reload signal 则只发送信号。pause 和 delete 都能覆盖一个未完成的 restart，但只有后者授权超时强杀。
  新配置比较策略值，不因运行时抑制而误判配置改变。进程的日志管道和计时器继续归旧实例。
  保留 [0024](../../decisions/0024-procd-service-list-respawn-fields.md) 和 [procd 契约](../../contracts/procd.md)。
- PID 1 构造之前已经过早期准备；构造后的起点是 NotPid1 或 Ubus。删除没有构造路径的 Early，不跳过实际早期初始化。
- rcS 的待启动任务没有 PID、管道或运行时钟。成功才产生 Active；失败只删除当前条目。
  stop/shutdown 等待 15 秒，首次实际 TERM 后再等 10 秒，再到已发 KILL。迟到的 pump 不缩短宽限期；其余参数不挂时钟。
- 触发器以 Waiting(截止时间)、Running(PID)、Reaped 互斥。reap 只接受匹配 PID 一次；
  `pump` 先消费完成，再考虑 pending set 和单子进程门槛。未到期的重复事件只能延长；
  已到期但未启动、正在运行、刚收尸都可能需要一次额外运行，所以不能把 requeue 合并进 Running。
  保留相同参数比较、最小延迟和失败启动的出队语义。

### netifd

`proto_cmd → plan → Slot → reap_children / pump_proto_deadlines → finish_proto_task → task_finish`。
只有 Idle/Setup 能带一个合并的 renew。成功 link-up 不丢 renew。teardown 进入关闭态后不能保留它；
普通 teardown 挂 5 秒，Setup 且脚本仍在运行则先进入 SetupAbort、挂 1 秒，再发 TERM。
超时回调消费截止时间，清除两个槽，按一次完成处理；批量快照中的名称在处理前复核。
这与 [协议契约](../../contracts/netifd-proto-shell.md) 一致，不修改重试或允许的脚本参数。

- helper 退出：Idle 先 LinkLost，Setup 不报 LinkLost，二者随后 Teardown。
- 脚本退出：pending renew 优先；否则需要 helper 而没有时立即 Teardown。
  C 在同一栈内完成状态迁移后才判断 `S_SETUP`。Rust 返回有序效果列表，必须在请求 teardown 后停止生成 setup 效果。
- SetupAbort 等两个子进程都消失再下达正式 teardown；Teardown 等脚本，若 helper 仍在，只请求一次自动 TERM，
  最后 Down。显式 action 2 的终止信号标记属于当前子进程，不随 Slot 被下一个进程继承。
- 槽是 Empty、Live(Process) 或 FailedScript。同步 exec 失败没有活 PID，下一轮才模拟脚本完成，避免递归重试。
  替换、超时或已消费的失败不能再发一次完成；普通 helper 启动失败不欠回调。
- C 差分的 6 个控制投影 × 5 种退出/幸存组合 × 2 种 no_task × 2 种 checkup = 120。
  5 种组合是脚本结束而无 helper、有 helper、已有终止标记，以及 helper 结束而无脚本、有脚本。
  比较动作次序、下一控制投影和剩余 teardown 截止值。原函数未改写；外部信号、启动、事件、计时器由记录器代替。
  序列化和启动假定成功，不比较真实调度、errno、环境、内核或完整 ubus。同步失败另由槽测试验证。
  R90 对关闭期 renew 和新 helper 标记的已有处理不改回上游内部表示。

### httpd

`run_connection → dispatch → BodyReader::{read,read_all,drain} → keepalive`。CGI 流式消费，/ubus 收集；
未消费完则必须成功排空才可能复用。原有 framing、stage、chunk_left、done、bad 合为一个枚举：

- 无请求体为 Absent。固定长度 Length(nonzero) 读尽转 Complete。
- 分块从 Size 开始，正数转 Data(nonzero)，读完转 AfterChunk，消费 CRLF 后回到 Size；
  零块转 Trailer，读到空行才 Complete。部分行可跨 WouldBlock 保留，Interrupted 按原来的位置重试。
- 格式失败、意外 EOF 或超出收集上限转 Rejected。即使最后一次读取正好读完，也不能变成可复用。
  Absent 和 Complete 都能复用，但 `present()` 对二者结果相反。旧 `take_line` 没有返回 Ok(None) 的路径，去掉空分支。
- 保持 [HTTP 契约](../../contracts/httpd.md) 的语法、长度上限及错误种类。
  一字节分块样本有 11 个线缆字节、10 个内部间隙；枚举 2¹⁰ 种切分，逐次检查停顿和解码字节。
  完整样本、固定长度样本的每个严格前缀 EOF、终态重复调用、下一请求字节保留另测；不是对任意 HTTP 输入的穷举。

## 台账和证据的分母

- [machines.tsv](machines.tsv)：72 个责任组，按正则从上到下首次整路径匹配；258 个具名函数锚点在组内校验。
  记录入口、状态、触发条件、失败/终止路径和处理理由。一份文件可容纳多个相关协议，分组不是状态机总数。
- [base-groups.tsv](base-groups.tsv)：基线 1,081 个路径，17 个 Cargo 清单，471 个 Rust 文件。
  8,817 个 Rust 函数体（测试上下文启发式标记 2,858 个）、197 个签名、742 个模块声明、18 个宏定义。
  另有 shell 652、C 428、Python 302 个解析到的函数体。25 个 Rust 文件没有函数体，仍保留文件行。
  16 个文件共 30 个解析诊断，均在工具/打包侧，组件目录为零；仍可能有无诊断的宏、片段或条件编译差异。
- [products.tsv](products.tsv)：基线 1,180 个 Rust struct/enum 定义里，269 个含至少两个直接 bool/Option 命名字段。
  其中 5 个改动、41 个保留独立轴、46 个待验证、1 个专用测试模型，另 176 个标为输入/策略/观察值等 projection，
  不从字段个数推导联合生命周期。投影候选不等于证明无状态；该筛选也会漏掉数字哨兵、位图、集合和跨对象协议。
  单字段槽、无入口阶段、字符串哨兵和嵌套队列的改动来自执行路径检查，不依赖该筛选。
- 全量生成的 `files.tsv` 逐文件记录摘要、组和计数；`units.tsv` 逐声明记录范围、上下文及计数；
  `shapes.tsv` 给出枚举和命名字段；`sites.tsv.gz` 给出路径、所属单元、行列/节点、就近控制父节点、
  写入、调用和返回边界。基线共有 262,131 个记录点。其中 Rust 的控制节点 38,297，直接赋值 6,808，
  疑似变更调用 8,854；4,142 个 Rust 函数体至少含一处赋值或此类调用。末尾问号的栏目是名称启发式。
  位置为 1 起始的行/字节列。父链是语法嵌套，不是动态 CFG、数据流或可达性结论。
  `lexical` 仅补 Make、workflow、patch、ucode 和脚本内嵌定义的候选位置。没有执行归档内的程序。
- 生产树 1,082 个路径，8,859 个 Rust 函数体、197 个签名、743 个模块声明，262,678 个记录点。
  增量包含测试，不将代码量当作性能结果。
- [host-tests 49100186274](https://github.com/WenliangCao/owrt-rs/actions/runs/49100186274) 成功。
  [ci.tsv](ci.tsv) 来自该次 rust-host 日志。3,225 次 passed，63 次 ignored；按 crate + 完整测试名合并默认、
  全特性及独立 namespace 重跑，得到 2,092 个通过名，另 12 个只见 ignored。
  2,087 个通过名能按 crate + 唯一叶名对应静态测试上下文定义。其余不猜，保留未匹配。
  此数不是 2,087 个业务函数被执行：同一测试可能跨多个实现，多个二进制亦可能使用同名测试。
  9 个 dnsmasq 精确 C 驱动、2 个网络测量和 1 个 stock rootfs 替换测试在本次日志中只见 ignored。
  非 libtest 的自定义进程测试不并入上述计数。

## 复现

在 Linux CI 从仓库根执行。使用仓库锁定 Rust 1.100.1 与 huacnlee/cargo 0.103.0-1；依赖已缓存时可离线。
以下各套件分别在 Linux 主机和 OpenWrt 25.12.6 Filogic SDK、AArch64 musl + QEMU user 下通过，
每个平台 43 + 52 + 13 = 108 个定向测试，另有三个 crate 的 all-targets Clippy。QEMU 复用宿主内核和本机脚本，
不代表 ARM 路由器端到端验收。

```sh
cargo -V
for p in procd netifd httpd; do
  cargo clippy --locked --offline --manifest-path components/$p/Cargo.toml --all-targets -- -D warnings
done
cargo test --locked --offline --manifest-path components/procd/Cargo.toml --lib -- instance:: service:: trigger:: rcs::
cargo test --locked --offline --manifest-path components/netifd/Cargo.toml --bin netifd-rs -- proto::tests:: process::tests:: proto_keep_tests:: reload_tests::
cargo test --locked --offline --manifest-path components/httpd/Cargo.toml --bin httpd-rs -- body_ chunked_ chunk_length_boundary_is_checked interrupted_body_reads trailer
```

目标复跑：安装 `aarch64-unknown-linux-musl` 标准库，令 `STAGING_DIR` 指向上述 SDK 的 staging_dir，
`TOOLCHAIN` 为其中的 toolchain 目录，导出以下变量后重复上一段。在独立 shell 运行，避免污染主机侧编译。

```sh
export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl QEMU_LD_PREFIX="$TOOLCHAIN"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER=qemu-aarch64
export CC_aarch64_unknown_linux_musl="$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"
export AR_aarch64_unknown_linux_musl="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-ar"
```

基线反证：在新建的临时 worktree 只插入四个测试。前两条测试应各自断言失败（见开头），
HTTP 的两个新测试应通过。编译、环境、fixture 或加载错误都不是反证。

```sh
audit=tools/audit/state_machines
base=fc31d52b7e1cd81375a53bed5bc1b31dc8765db6
dir=$(mktemp -d)
git worktree add --detach "$dir/base" "$base"
python3 "$audit/controls.py" | git -C "$dir/base" apply -
git -C "$dir/base" diff --stat
cargo test --locked --offline --manifest-path "$dir/base/components/procd/Cargo.toml" --lib -- a_failed_start_is_not_an_empty_queue_parameter
cargo test --locked --offline --manifest-path "$dir/base/components/netifd/Cargo.toml" --bin netifd-rs -- an_immediate_teardown_must_not_rearm_the_setup_checkup
cargo test --locked --offline --manifest-path "$dir/base/components/httpd/Cargo.toml" --bin httpd-rs -- body_partitions an_absent_body
```

决策差分使用 netifd 固定提交的 [proto-shell.c](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto-shell.c)。
脚本校验源码 SHA-256，提取原 `proto_shell_handler` 与 `proto_shell_task_finish`，
本机 cc 编译再同实际 Rust 测试逐行比较。以下为主机侧命令。

```sh
audit=tools/audit/state_machines
python3 "$audit/reachability.py"  # 7/48, 51 edges
dir=$(mktemp -d)
curl -fLsS https://raw.githubusercontent.com/openwrt/netifd/cbb83a1857407a28a63dc09412a1f209195914ef/proto-shell.c -o "$dir/proto-shell.c"
python3 "$audit/proto_finish.py" "$dir/proto-shell.c"
# 120/120, SHA256 cbd066539e4d7683c0cf05c609bd0ced1e576f4ea69643b8f073f99d4320e8c4
```

独立生成台账（Python 依赖仅用于离线审查，不加入产品或默认构建）。脚本读取 Git 对象而非工作区；
目标文件必须不存在。基线会拒绝漏掉候选行、未匹配路径或缺失具名锚点。

```sh
audit=tools/audit/state_machines
docs=docs/reviews/state-machines
base=fc31d52b7e1cd81375a53bed5bc1b31dc8765db6
product=d859c59ae2c015ae4719cb0aec300df01e8a3449
dir=$(mktemp -d)
python3 -m venv "$dir/venv"
py="$dir/venv/bin/python"
"$py" -m pip install tree-sitter==0.26.1 tree-sitter-rust==0.24.2 tree-sitter-bash==0.25.1 tree-sitter-c==0.24.2 tree-sitter-python==0.25.0
"$py" "$audit/checks.py"
"$py" "$audit/ledger.py" "$base" "$dir/before"
"$py" "$audit/ledger.py" "$product" "$dir/after"
cmp "$docs/base-groups.tsv" "$dir/before/groups.tsv"
gzip -dc "$dir/before/sites.tsv.gz" | sha256sum
# be745ca0b41ec2925e11926ed2d35fef3d15c312904a785c6494045c5ed4df1c
awk -F '\t' '$1=="components/netifd/src/proto.rs" && $7~/task_finish|plan/' "$dir/after/units.tsv"
gzip -dc "$dir/after/sites.tsv.gz" | awk -F '\t' '$1=="components/netifd/src/proto.rs" && $7=="write"'
```

CI 复核：下载上面运行的原始 `rust-host-*` ZIP 作为 `$zip`。归档到期后，可在生产提交对应的干净
Linux CI 环境按 `.github/workflows/ci.yml` 跑 `make test check-rust fmt-check check-benchmark`，
再用 `python3 -m zipfile -c "$zip" work/out/rust-host/*.log` 重建。
不需要设备私有日志。工具只解析输出，不解压或执行归档内容。

```sh
python3 "$audit/evidence.py" "$dir/after" "$zip"
cmp "$docs/ci.tsv" "$dir/after/ci.tsv"
sha256sum "$dir/after/tests.tsv"
# c921891773b603230b75cc122b3f9d779f7afde690fc9642573daff0f429eaa6
```

## 明确未解决的边界

1. **网络与控制面**：`netifd` 路由、PD、无线 handler 与驱动需要网络命名空间和相同镜像；
   `odhcpd` 的文件、触发器进程组、内核快照与 RA 定时不能用单一 pending 位替代。
   `rpcd` 的 rollback 和事件重试、`ubus(d)` 的描述符/半包、UCI 持久化和 fw4 内核代际需要各自故障差分。
2. **DNS**：`TcpUpstream::set_server_order` 重排成员，`Exchange` 按游标前进；守护进程在新建服务时才配置顺序。
   库调用者若在交换中途改序，是否拒绝还是延后到下一轮没有明确协议。本次未验证或改动该路径。
   DHCP 文件扫描可在读取单个文件时暂停，不能只把 scan/job 改成二选一；完整 FIFO、watch、重载交错未覆盖。
3. **进程与时间**：inittab 的 console 热插拔可以早于已挂的 respawn，不能据 PID 存在就断言定时器非法。
   没有验证真实 PID 1、驱动时序、重启恢复或所有子进程交错；不改变服务重试上限和固件部署策略。
4. **范围**：没有做全仓宏展开、跨线程模型检查、全分支覆盖测量、完整 C 镜像差分或真机性能/刷机测试。
   静态筛查、命名测试与直接验证的转换分别列出，未验证的候选不是已证实缺陷。
