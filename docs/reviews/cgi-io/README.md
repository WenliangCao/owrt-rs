# 四个原生 CGI 入口：兼容性、成本与依赖账本

**建议仅显式试用，不默认切换，不删旧包。** 这是同一 HTTP ELF 内的四个
独立进程入口，不在 HTTP 或 rpcd 线程内处理文件或执行命令。最明确的收益是：
常规同卷上传不再重读文件做校验，也不再启动两个 BusyBox；执行和备份不再另设
中转进程。代价包括较大的 HTTP 二进制、额外的路径核验、申请量和部分短请求开销。
没有声称整机加速、缩小固件或通过真机验收。

| 审查入口 | 内容 |
|---|---|
| [0041](../../decisions/0041-native-cgi-io.md) | 选择、授权、原子发布、失败边界及所有已知语义差异 |
| [覆盖记录](coverage.md) | 上游三个实现文件、31 个函数、调用者、失败点、测试与缺口 |
| [测量前计划](plan.md) | 输入、顺序、噪声下限；初始提交 `a0d74022` |
| [包和恢复](../../../packaging/cgi-io/README.md) | 无自动切换的选择器，先恢复 CGI 再替换 HTTP |
| [主试验](host.json)、[追加诊断](diagnostic.json)、[镜像](build.json)、[依赖](inventory.json) | 原始计数、成对观测值与尺寸；不含二进制、请求凭据或设备数据 |

共同源基线 `6254af6a83417186080ee5703ff1077645548ad6`（#31 之后）；
首轮宿主数据对应四入口实现 `8ccedfb4ff1294adac2e0823d62641fc1eb889c5`。
中继复测发现两种先后顺序不兼容，修复后生产实现为
`524164d3c60a2f2c6c86bad757e81a6268016d15`。不替换首轮观测；
下文另列修复后同方案复测。构建矩阵使用修复版。
参考 `cgi-io 2026.07.21~31cb3c89-r1`。上游包运行时、宿主编译对照、当前 main
对应的 Rust HTTP 和旧发布根互不等价，下面分别注明。

## 一、可证的兼容范围

* 主机和 Filogic SDK/QEMU 各 15 个入口测试。覆盖四字段排列全域 24 种
  （其中 8 种应当提交）、指定报文的每个切点、断流与回执失败、定长/扩缩文件、
  有效/无效的解析名授权、257×5 个生成样本。对一字节边界的所有 0–5 字节后缀
  （字母表 CR、LF、`-`、`x`）和 1–9 字节读取窗口，12,285 组与独立整缓冲模型逐字节相同，
  包括后继未消费字节。这是有界探索，不是任意输入的证明。
  [W 回放](../../../tools/cgi-io/session.py) 另在两端以匿名 socketpair 验证
  `session.access` 的真、假、无数据、拒绝状态和中断；第二次查找更换对象 ID。
* 宿主 C 与 Rust 退出码、stdout 字节 **61/61**：上传 18、下载 21、备份 8、
  执行 14。15 个成功上传对照同一组 C、Rust、单次重读原型，含跨挂载；
  另用 Python hashlib、目的字节和实际权限校验。执行与备份的测试子进程只回显
  固定参数或产生合成归档；它的 PID 与 CGI 相同仅出现在 Rust 一侧。
* [SDK/QEMU 交叉差分](guest-diff.json) 同样 **61/61**。SDK 编译的 C（`-Os`）、Rust 及
  单次重读原型（`dev`，启用调试断言）在 AArch64 QEMU 运行；固定程序和
  BusyBox 哈希仍由宿主执行。
  不增加不同场景的计数，不含真实会话、路由器或物理 A53 计时。仅在临时授权见证中
  允许被替换的建连函数未使用的告警，不对正式构建放宽。
* [HTTP 中继测试](../../../tools/cgi-io/relay.rs) 不开监听端口，使用真实路径查找、
  四条相对链接、C3 BodyReader、spawn、非阻塞管道、relay 和 Response。C 和 Rust
  都通过 131073 B 定长 POST 与分块 PUT 上传、下载、备份和执行（各 5 例）；
  Rust 再验证声明长度少收到一个字节时不覆盖旧文件。子进程用上面的受限夹具。
  新增两项顺序对照：先关输出、后做清理；先退出、后代仍有最后 4 B 输出。
  将 HTTP 中继单独换回共同基线，原 C 两项通过，直接 exec 的 Rust 两项失败。
  修复后四项均通过。再让 Rust 生产者输出 `ready`、持有文件锁、关闭 stdout、
  延迟写入标记；原 2 秒脚本期限后锁已可获得且未写入延迟标记。普通 CGI 的
  13 项 C3 测试仍通过。两种顺序另有一项无需上游源码或镜像的常规 CI 用例，
  主机及 SDK/QEMU 均通过。这个对照不要求测出的延迟恰好等于某个毫秒数。
* AArch64 上用 v0.4.1 原 C、共享 ELF、独立 ELF 运行四条入口，各两种无有效会话
  的表单。比较 8 个不同请求的原始 stdout 与退出码，不把多次重跑算新样本。
  离线 APK 试装、重复选择、拒绝错误哈希、HTTP 替换、恢复、拒绝损坏备份及
  陌生 helper、缺链接、无硬链接时的复制路径、卸载均独立检查。
  在另一份私有目录，还用发布版 AArch64 BusyBox 通过硬链接、重复选择、恢复、
  强制复制与再次恢复五个步骤，逐项核对哈希和 inode 关系。
  巡审指出草稿 `5e4f12bd` 的模拟恢复用 `copyfile` 新建替换文件，导致
  umask 022 下模式为 0644。单跑 APK 与选择器部分（不压缩、不测启动）
  复现强制复制处 `Not the matching build`；`dded5260` 保留模式后
  022/077 各通过一次。只把替换处的 `shutil.copy` 变异回 `copyfile`，
  新的执行位/哈希/inode 断言立即拒绝。还单独取消正确 ELF 的执行位，
  证明不能选择；五个拒绝场景均检查退出码及确切错误，不接受任意失败。
  下列完整压缩结果使用修正后的重放，不使用此前的初测值。
* 遵循 [Rust 规则](../../RUST_GUIDELINES.md)：`M-STRONG-TYPES` 的入口、操作、
  生产者及已授权传输类型；`M-UNSAFE` / `M-FFI-TRANSLATES` 的固定 ioctl、argv
  与信号边界在平台层，业务仍 `forbid(unsafe_code)`；`M-PANIC-ON-BUG` 不以
  断流或坏输入触发 panic；`M-MOCKABLE-SYSCALLS` 的故障读写、临时授权见证和
  独立进程，`M-HOTPATH` / `M-MEM-REUSE` 对应下表。未审计整个项目。
* 附带检查：主机 rpcd 全套 98/98；移入 platform 的限时等待 3/3、
  ubus 摘要 3/3 在主机和 SDK/QEMU 各通过一次。SDK/QEMU 另跑 rpcd 25 项及
  1 项 umask 子测。原测试自执行 AArch64 程序在本机报 ENOEXEC，改用独立 QEMU
  直接进入它的子测试分支（检查本身通过，非再次 exec 的证明）。四个组件的
  Clippy 全目标在两端通过，格式和 SDK ABI 检查通过。
  **本地完整套件不是全绿**：HTTP 101/102、ubus 80/84；各有 1 和 4 项原有测试在
  `UnixListener::bind` 得到 EPERM（`bridge.rs:891`、`connect.rs:140`）。
  未删除或放宽。上面的匿名 socketpair 回放不是替代这五项测试。
* [GitHub CI 49177848028](https://github.com/WenliangCao/owrt-rs/actions/runs/49177848028)
  （分支 `5e4f12bd`）的 `rust-host` 归档 `16703266271`，ZIP SHA-256
  `25aa53bf17ef819f87e9293bc154811e9a8dca653fee963bef81f07a4bdfbc55`：
  逐项核对 `components-{httpd,ubus,rpcd}-test-default.log`，HTTP 102/102、
  ubus 84/84、rpcd 98/98，无忽略项。上述五项在托管环境均有具名的 `ok`，
  两种生产者完成顺序的回归亦实际执行。不将子测试回显重复加总。

## 二、宿主成本：没有一个通用的加速比

主试验：Linux x86_64；C `-Os`，Rust `--release`（LTO、单 codegen-unit、
opt-level 3）。二者**仅在临时副本**将会话授权换成相同的受限见证，只允许
本次夹具路径、打印程序和合成备份。C 用上游 `UNIT_TESTING` 排除 libubus；
因此测不到实际 IPC 成本，更不能把结果当作现网 LuCI、真实备份或 SDK 周期。
另有未缩减的 C ARM ELF 验证拒绝路径。无路由器、登录、公开监听或升级。
测试程序只在私有临时目录运行；绝不把见证或原型安装进候选镜像。

每项各预热一次，七个 ABBA 块，每块四次启动。CPU 为 `RUSAGE_CHILDREN` 的用户
加系统时间差，含已等待的后代，不含 Python 本身；墙时包含启动和输入输出。
下表是每侧 14 个观测的中位数（μs）。百分比为七个 `(B₁+B₂)/(A₁+A₂)−1`
的中位数，非表内两数相除。斜线后是噪声下限：
`max(5%, median |A₁/A₂−1|, median |B₁/B₂−1|)`。绝对变化不超过下限为
未分辨；这不是置信区间。多任务共享宿主，短进程方差很大。

| A → B（默认 C → Rust） | CPU μs | CPU Δ% / 下限% | 墙时 μs | 墙时 Δ% / 下限% |
|---|---:|---:|---:|---:|
| 上传 4 KiB | 20246 → 9724 | −50.07 / 76.32 | 28084 → 14794.5 | **−52.24** / 44.00 |
| 上传 4 MiB | 264876 → 142257.5 | **−50.91** / 23.69 | 427521.5 → 302153 | **−36.28** / 22.55 |
| 重读 → 流内，4 KiB | 10138.5 → 12899 | **+105.08** / 79.59 | 12983 → 17778.5 | +14.64 / 82.49 |
| 重读 → 流内，4 MiB | 137273.5 → 117472.5 | −16.99 / 18.12 | 193654 → 202309 | +4.48 / 28.78 |
| 下载 4 KiB | 2114 → 6837.5 | **+210.90** / 70.67 | 11343 → 10254.5 | −0.90 / 54.62 |
| 下载 4 MiB | 6668 → 6561 | +9.03 / 33.51 | 57943.5 → 62209.5 | +11.52 / 18.16 |
| 合成备份 | 7778 → 11857 | **+92.85** / 49.66 | 11438 → 13317 | +6.63 / 22.31 |
| 固定命令 | 6200.5 → 7981.5 | −5.66 / 88.34 | 12078.5 → 9889.5 | −32.26 / 144.93 |

**回归调查。** 既不把减少 fork 当成降低短请求 CPU 的证明，也不只挑上传结果。
4 KiB 通常一次写入即完成计算；重读版在同一私有 fd 上 rewind、按 8192 B 读到
EOF 并同时算两个摘要。选择流内是为了结构上取消 N 字节读和第二次遍历，未证明
普遍比重读快。下载的解析名检查多了一次 O_PATH、readlink、已持有对象重开；
备份额外构建安全的环境快照、设置描述符和 SIGPIPE。进程启动与映射也不同。
这些都是候选解释，不能把任一项当作已分离的原因。

追加的空请求启动控制不做授权、生产者、文件或摘要；CPU +31.82%（下限
143.06%），墙时 +9.76%（97.55%）。`host.json` 的 `launch_control` 在主试验后
独立运行，使用同一对已编译夹具的逐字节副本，现已并入复现命令。
为降低单次启动波动，又在独立构建中重复 7 个 ABBA 块，每格 **8 次** 全新进程
相加（见 diagnostic.json，不能直接与上表微秒数比较）。短输入均为 4 KiB；
下列百分比同上。**空请求和下载都变贵**，说明至少有一部分开销在文件 I/O 之前，
但不能从不同请求中位数相减来给某个 syscall 记账。备份、执行和流内对重读的
CPU 差没有稳定越过两轮下限；保留主试验的反向结果。

| 追加 8 次/格 | CPU Δ% / 下限% | 墙时 Δ% / 下限% |
|---|---:|---:|
| 空请求启动 | **+80.66** / 30.02 | **+49.57** / 40.73 |
| 上传 | **−60.27** / 24.27 | **−58.41** / 17.72 |
| 重读 → 流内 | +6.02 / 31.18 | −7.96 / 23.27 |
| 下载 | **+83.23** / 28.47 | **+34.84** / 19.35 |
| 合成备份 | +20.19 / 28.43 | +11.94 / 24.78 |
| 固定命令 | +29.14 / 34.72 | +8.56 / 28.50 |

**分配和内存（同一宿主）。** 三次独立插桩的逐列中位数。申请次数/总字节是
链接器直接包装本 ELF 的 malloc/calloc/realloc，非存活量，也不统计共享库内部、
栈、BusyBox 或其他后代。RSS/PSS 来自退出时 smaps_rollup，峰值是自身
VmHWM；单位 KiB。子进程未相加，哈希子进程的 CPU 则已包含在主试验。
临时程序置于 tmpfs，PSS 含较大的共享内存映射，不能解读为设备匿名内存代价。

| 工作负载 | 申请次数/字节 C → Rust | RSS C → Rust | PSS C → Rust | Pss_Anon C → Rust | HWM C → Rust |
|---|---:|---:|---:|---:|---:|
| 上传 4 KiB | 4/141 → 25/10840 | 764 → 2044 | 165 → 1380 | 112 → 176 | 764 → 2044 |
| 上传 4 MiB | 4/141 → 25/10843 | 764 → 1924 | 165 → 1260 | 112 → 172 | 764 → 1924 |
| 下载 4 KiB | 2/85 → 13/2061 | 704 → 1704 | 155 → 1044 | 108 → 164 | 704 → 1704 |
| 下载 4 MiB | 2/85 → 13/2061 | 704 → 1712 | 155 → 1052 | 108 → 164 | 704 → 1712 |

Rust 进程的直接申请和测得的匿名 PSS **上升**。上传使用标准输入缓冲及可增长、
有上限的 MIME 行和元数据，下载直接填充唯一表单缓冲。1,024 倍载荷下申请次数不变；
这验证了这两个样本的流式行为，不是内存节省。URL 表单小于 131072 B，multipart
边界 ≤70 B，每段头 ≤16 KiB，每个元数据值 ≤4095 B，不把文件或命令输出放入内存
队列。整份上传仍占用 /tmp（在目标机上为 tmpfs，**不计入上表**）；跨卷另需
目标卷上 N 字节并在提交前保留旧文件。没有绕过原系统的文件空间、并发或超时限制，
也没有凭两个样本加入一个会截断合法固件上传的任意文件大小上限。

### 修正中继后的独立复测

[同一主方案](repeat.json) 和 [8 次/格诊断](repeat-diagnostic.json) 重新从源构建，
不沿用旧时序。四入口仍为 61/61，两个顺序反例、关输出后的期限及截断上传均通过。
主方案和 8 次/格只测独立 CGI，不给 HTTP 父进程的等待逻辑记加速。未合并两轮样本。
用更严格的跨轮结论：**4 MiB 上传墙时两轮都下降**；CPU 复测没有越过下限。
4 KiB 下载 CPU 两轮和两次批量诊断都上升。空启动、短命令与备份的具体幅度不稳定，
不能用目标架构的启动指令数来否定宿主回归，也不能反向推算设备时延。

| 复测项目 | CPU Δ% / 下限% | 墙时 Δ% / 下限% |
|---|---:|---:|
| 上传 4 KiB | −30.92 / 61.61 | −37.72 / 62.37 |
| 上传 4 MiB | −34.94 / 39.74 | **−34.12** / 19.44 |
| 重读 → 流内，4 KiB | +4.89 / 54.48 | +2.18 / 48.31 |
| 重读 → 流内，4 MiB | −20.22 / 32.43 | −3.23 / 14.56 |
| 下载 4 KiB | **+305.91** / 69.39 | +25.75 / 61.72 |
| 下载 4 MiB | +38.22 / 104.96 | −10.91 / 23.58 |
| 合成备份 | +41.52 / 48.37 | +29.27 / 51.04 |
| 固定命令 | **+110.44** / 56.24 | +12.11 / 35.85 |
| 空请求启动 | **+188.72** / 64.92 | +49.73 / 71.23 |
| 空请求启动，8 次/格 | +33.33 / 42.16 | +17.82 / 23.27 |
| 上传，8 次/格 | **−56.14** / 30.15 | **−60.67** / 14.66 |
| 重读 → 流内，8 次/格 | −4.20 / 18.22 | +13.04 / 28.67 |
| 下载，8 次/格 | **+40.48** / 17.10 | +20.60 / 20.66 |
| 合成备份，8 次/格 | +8.14 / 31.85 | +12.40 / 29.49 |
| 固定命令，8 次/格 | +1.81 / 14.39 | −6.05 / 31.81 |

复测 4 MiB 上传 CPU 中位数 226470 → 152534 μs，墙时 332638 → 229492 μs；
4 KiB 下载分别为 958 → 6599、7404.5 → 8230.5 μs。分配计数和字节量与上表一致。
上传两种长度 Pss_Anon 分别增加 56、60 KiB，下载增加 48、52 KiB。

[生产者快照](producers.json) 的 `first` 和 `repeat` 分别保留两轮；下表取后者。
Rust 已没有会返回的 CGI 父进程，因此在执行映像切换前另行采样；C 在中转父进程
退出前采样。额外的诊断 fd 只用于收集计数，exec 时关闭。两次采样点不同，
均不包含生产者本身，不是整棵进程树的峰值。Rust 侧含显式 argv、环境快照及
安全的 fd 准备，不能把减少一次 fork 计作内存节省。

| 入口 | 申请次数/字节 C → Rust | RSS | PSS | Pss_Anon | HWM | 直接 fork |
|---|---:|---:|---:|---:|---:|---:|
| 备份 | 1/18 → 42/3047 | 812 → 1864 | 195 → 1199 | 112 → 168 | 812 → 1868 | 1 → 0 |
| 执行 | 4/182 → 43/3147 | 740 → 1732 | 173 → 1124 | 108 → 164 | 740 → 1736 | 1 → 0 |


## 三、构建矩阵：隔离不等于多发一个 ELF

同一官方 SDK、`aarch64-unknown-linux-musl`、包的 release 链接选项，
HTTP、ubus、platform 三个组件分别从固定基线或候选工作树复制。
[compare.py](../../../packaging/cgi-io/compare.py) 在临时树另试只保留四入口和
真实会话调用的独立 ELF；去掉监听器根后由 LTO 丢弃无关代码。它是**尺寸原型**，
不另发软件包。三种正式对照均维持每个请求一个 CGI 进程。

本轮在同一临时构建树续接已完成的基线，三份 ELF 就绪后使用修正了离线事务和
可执行模式检查的 `dded5260` 版 `check.py` 单独重放。排除 `target`，将实际
构建输入与两份 `git archive` 和从候选归档派生的 `standalone()` 逐文件比对，
三臂 56、63、63 个文件均相符；rpcd 两臂 105、107 个文件也相符。
独立原型 ELF 的 SHA-256 为
`ca57d99546a9cf3db2bc4c0479f4a0de455ed9daf0e1452ffe1cdbad8465e991`，
其余两个见 [build.json](build.json)。

| 同轮 Filogic 对照 | 主要 ELF 字节（不同 inode） | SquashFS 字节 | 相对基线 |
|---|---:|---:|---:|
| 基线：原 HTTP + C helper | 1630472 + 20571 | 10207104 | 0 |
| 原生 + C 回退 | 1696088 + 20571 | 10241792 | +34688 |
| 实验性原生，保留包记录 | 1696088 | 10229708 | +22604 |
| 独立原生 CGI 尺寸原型 + 原 HTTP | 1630472 + 463024 | 10392616 | +185512 |

共享 HTTP ELF 增加 **65616 B**。细分到同轮 HTTP 的 `readelf -W -S`（另以 `size -A`
独立比对），`.text` 增加 57376 B、`.rodata` 176 B、
`.data.rel.ro` 600 B、`.data` 80 B，另有
`.bss` 208 B（NOBITS，不计入文件）。这不是全部节或对齐填充的总和，
也不是实驻内存。发布的 C 助手已无节表，不作同口径拆分。

相较独立的原生 CGI 原型，共享版原生根少 162908 B，但仍比 C 基线大 22604 B。保留 C 回退的增量为
**12084 B**，包括选择器、回退文件和 APK 事务元数据，不等于
未签名选择器 APK 的 12108 B。硬链接共享同一个文件，不能把两个文件名的
`stat` 长度相加；回退到复制时的现场 overlay 占用未计入这个硬链接对照。

另测[同配置 rpcd](rpcd-size.json)：1274112 → 1274112 B（长度不变，哈希不同）。
这是共享路径和等待代码移动后的独立 ELF 观测，不把其变化直接加到压缩根差值中。
除固定输入外，未重建所有依赖 platform 的程序。

**目标启动对照。** 使用 `qemu-aarch64 -cpu cortex-a53`，仅对空表单
`cgi-exec` 的相同 400 正文和 255 状态计数。按 #27 的每 TB 一条指令、
禁用链式跳转的 trace 方法跑两遍，另用 `-strace` 统计用户态可观察的调用：

| 版本 | 两次来宾指令数 | 系统调用次数 | 其中 openat |
|---|---:|---:|---:|
| 发布 C（含动态加载） | 276722、276722 | 34 | 4 |
| 集成 CGI 的 HTTP | 11001、11001 | 23 | 0 |
| 独立原生原型 | 10889、10889 | 22 | 0 |

两次计数相同不代表换一个运行目录或地址布局仍会逐条相同。这里只调查启动路径
差异，不等于 CPU 周期、缺页、磁盘读量或真实响应时间。
宿主 C 夹具排除了 libubus，ABI、链接方式和启动环境也不同，因此不能用这张表
推翻上述宿主开销回归。该请求不包含授权、正文传输或命令执行。

这些是**实际压缩的受控候选根文件系统**，不是能刷写的固件，也不是旧发布文件的
文件长度相加。用固定的 v0.4.1 已发布根作共同背景，只换 HTTP/CGI、可选包及其
APK 事务元数据，不将 v0.4.1 的其余用户态误称为 #31 全量发版。普通用户解包
排除 `dev/console`；SDK mksquashfs4，XZ、256 KiB 块、无 padding、无 xattr、
单线程、时间归零。旧发布 `bytes_used` 10206660，不用它替代重打包的基线。
未重做内核、UBI 或设备填充；未更新正式发布哈希、签名或系统级恢复清单。
临时路径会进入 Cargo 的依赖身份，不能承诺每次生成相同的文件哈希；比较以**同回合**
的尺寸为准。`build.json` 固定的是这次实际产物及输入，不是要求接受其他构建的哈希。

## 四、Dependency Elimination Ledger

这里的状态按路径、文件、包和能力分别记账，不用“Rust 实现”代替“依赖已消失”。

| 层次 | 状态与可复核证据 |
|---|---|
| C CGI | **Bypassed**：显式选择后，四条原链接通向同一 HTTP ELF 的独立入口，守护进程仍执行 CGI。**Retained**：默认仍为 C，选装回退包另存原字节，SHA-256 `7f468b271f5563cac9ac92ce358906025ffe7da21c0d5fd81dabfd6febf05f5e`。 |
| 执行、Shell、ucode | **Bypassed**：每次成功上传 2 个直接 fork 和 2 次 BusyBox 路径哈希（插桩 2→0），不再解析它们的文本；按实际操作少 2N 字节文件读，非块设备 I/O 计数。exec/backup 各少 1 次 fork、一根 pipe、一次 splice 中转循环和对生产者的二次等待；不是删除生产者。**Retained**：原有 LuCI/ucode、调用者、备份脚本和授权命令不改；没有删 Shell 包、ucode 或 BusyBox applet。新增选择器仅人工操作时使用 Shell 工具。 |
| 会话和查询 | **Retained**：rpcd 仍拥有会话和 ACL；CGI 直接发 blobmsg，不新加 JSON-RPC 转换。普通上传和下载保留入口+文件两次授权、两次 lookup，备份一次；执行看整行结果决定是否再查可执行文件。许可不缓存。较 C 每次重连，连续检查可复用连接；解析名变化可能新增一次授权和连接，见 0041。 |
| Rust 与 ABI | **新增**：HTTP 直接引用已由 rustls 链入的 ring 0.17.14，用其 SHA-256 和系统熵；启用 rustix system。Cargo.lock 只在 HTTP 的依赖列表多一行，不增加包版本。复用现有 MD5，提取而非复制 rpcd 的路径规范化、命令搜索与单所有者限时等待；无新常驻对象、工作线程或服务。静态代码、受信 execve 与块大小 ioctl 的代价计入 ELF。没有新动态共享库。 |
| 原包和动态库 | **Retained**：`cgi-io` 在 `/etc/apk/world`，`luci-base` 及 `luci-app-attendedsysupgrade` 按名依赖。排除 C helper 后，其他 ELF 对 libubox、libubus、libgcc_s、libc 的 DT_NEEDED 直接计数分别 49、21、103、105；其他包对 libubox20260213、libubus20251202、libc 的确切依赖分别 33、21、108。运行时绕开这一个消费者不代表能移除任一库。 |
| 选择和恢复 | **新增**：可选 `owrt-cgi-io` APK，固定两个版本和两个文件哈希。**Removed** 仅限实验 Rust-only 根：全树无原 C CGI 哈希对应文件，不装选择器或回退件；兼容包记录、入口、其他库仍在，不能据此发布。**Removable**：无已证实可删的旧包/库。**Verified**：离线激活与回退，不是删包后真机启动、掉电或恢复验证。 |

[inventory.py](../../../packaging/cgi-io/inventory.py) 读取公开根 165 个包、173 个
ELF 魔数文件（包含无 DT_NEEDED 的对象），逐个检查直接动态依赖。原 helper
无 dlopen/dlsym 动态导入。14 个文件有 CGI 名称字面量：1 个 helper、3 个 APK 记录、
6 份 ACL、4 个前端文件，另有 4 条链接。10 个选择器命令/解释器及 md5sum 仍由
BusyBox 提供。未发现额外开机调用；动态拼接名字、插件和用户脚本不能由此排除。
代码共享、ELF 共享和进程合并是三项不同选择。这里前两者成立，最后一项不做。

## 五、复现

只在隔离 Linux 构建环境中运行。按仓库规则使用 Oracle 或 CI，不改 Cargo target
目录或清理共享缓存。检出完整 PR 和共同基线提交，并准备锁文件依赖。
这里使用 Python 3.12.16、GCC 14.2.0、Rust 1.100.1、huacnlee/cargo 0.103.0-1、
qemu-aarch64 10.0.13。还需 git、GNU tar/zstd、readelf、Linux procfs、可执行且支持
O_TMPFILE 的 /tmp、另一个暂存挂载点（默认 /dev/shm）、可写且非 tmpfs 的 `DISK_TMP`。
夹具根及 BusyBox 路径使用无空格的绝对路径。不要指向真实设备或含私有配置的镜像。

1. `SOURCE`：[上游包](https://sources.openwrt.org/cgi-io-2026.07.21~31cb3c89.tar.zst)，
   哈希见 [#27 的 sources.tsv](../../../tools/aarch64/sources.tsv) 和 `host.json`。
   `BUSYBOX`：Debian amd64 busybox 1:1.37.0-6+b9 的 usr/bin/busybox，
   deb SHA-256 `b88c3b899e16bf64347d63235128df9efbcf1f964e4841bc9b37d7856bed35bf`，
   ELF SHA-256 见 `host.json`。不要把它替换成原固件的 ARM 程序。
2. `V041`：[#23 的 v041.bin](../rewrite-discovery/reproduce.md)；
   `SDK`：官方 25.12.6 mediatek/filogic GCC 14.3.0 SDK 的完整 `staging_dir`，
   SDK tar.zst SHA-256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`。
   `QEMU`：qemu-aarch64 绝对路径。`HOST` 通常等于 `$SDK/host`，也可用同一归档
   另解的 host 工具。SDK 主机工具和 SquashFS 校验值内置于 check.py。

先用独立的有理数实现从归档的 7×4 组原始值检查中位数、幅度、噪声下限和方向。
它不验证样本来源或在线设备结果。调换顺序、删除末块、改方向、中位数、下限或百分比
六种负对照均被拒绝。也可以传入新生成的 JSON。

```sh
d=docs/reviews/cgi-io
python3 -B tools/cgi-io/audit.py "$d/host.json" "$d/diagnostic.json" "$d/repeat.json" "$d/repeat-diagnostic.json"
```

宿主对照（先不设置 CARGO_BUILD_TARGET、跨编译 RUSTFLAGS 或将临时见证的未使用
建连函数当作错误；正式构建不豁免告警）：

```sh
sh tools/cargo.sh test --locked --manifest-path components/httpd/Cargo.toml cgi_io::
python3 -B tools/cgi-io/session.py
python3 -B tools/cgi-io/verify.py --source "$SOURCE" --busybox "$BUSYBOX" > host.json
python3 -B tools/cgi-io/diagnose.py --source "$SOURCE" --busybox "$BUSYBOX" > diagnostic.json
python3 -B tools/cgi-io/diagnose.py --source "$SOURCE" --busybox "$BUSYBOX" --relay-control
python3 -B tools/cgi-io/verify.py --source "$SOURCE" --busybox "$BUSYBOX" --producer-profile > producers.json
sh tools/cargo.sh test --locked --manifest-path components/httpd/Cargo.toml -- cgi::tests:: --test-threads=1
sh tools/cargo.sh test --locked --manifest-path components/platform/Cargo.toml --lib procwait::
sh tools/cargo.sh test --locked --manifest-path components/ubus/Cargo.toml --lib digest::tests::
sh tools/cargo.sh test --locked --manifest-path components/rpcd/Cargo.toml -- --test-threads=1
```

离线根与包（在同一个新的可写目录准备 `WORK`；以下命令从仓库根执行）：

```sh
HOST="$SDK/host"
tar xOf "$V041" sysupgrade-xiaomi_mi-router-ax3000t/root > "$WORK/v041.sq"
"$HOST/bin/unsquashfs4" -strict-errors -processors 1 -d "$WORK/public" -excludes "$WORK/v041.sq" dev/console
python3 -B packaging/cgi-io/inventory.py --root "$WORK/public" > inventory.json
TMPDIR="$DISK_TMP" python3 -B packaging/cgi-io/compare.py --staging "$SDK" --host "$HOST" \
    --image "$WORK/v041.sq" --qemu "$QEMU" > build.json
```

compare.py 全自动重建三个 ELF 和四份压缩根，独立检查选择与回退。若已有三份
**同轮**产物，可用 `packaging/cgi-io/check.py --help` 查看单跑参数。它只修改
临时解包目录。APK 使用 SDK 主机工具，无安装脚本。仓库列表显式设为 /dev/null，私有 PATH 以
假 wget 检测尝试；两次 query、一次 add、一次 del 均未触发，模拟吞掉失败的 add/del 均被拦截。
选择器重定向四个绝对位置后由宿主 /bin/sh 运行，非 overlayfs 或实际 BusyBox 事务。
另用目标 QEMU 检查切换后的程序。若还要验证目标 BusyBox 的 shell 和 applet，用上述解开的公开根和
候选构建的实际 HTTP 文件（`ELF`）。[guest.py](../../../packaging/cgi-io/guest.py)
不更改输入根，仅在私有临时目录实例化选择器。四个绝对位置重定向，关闭 PATH
回退，另用函数为每个外部 applet 补上独立 QEMU runner；不等于验证了真机 PATH 或包管理器。

```sh
python3 -B packaging/cgi-io/guest.py --root "$WORK/public" --elf "$ELF" --qemu "$QEMU"
```

只在已授权的维护窗口考虑使用[恢复说明](../../../packaging/cgi-io/README.md)。

跨端、ABI 和基础回归：

```sh
(
  export STAGING_DIR="$SDK" SDK
  export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
  TC=$(realpath "$SDK"/toolchain-aarch64*)
  export CC_aarch64_unknown_linux_musl="$TC/bin/aarch64-openwrt-linux-musl-gcc"
  export AR_aarch64_unknown_linux_musl="$TC/bin/aarch64-openwrt-linux-musl-ar"
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$CC_aarch64_unknown_linux_musl"
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$QEMU" QEMU_LD_PREFIX="$TC"
  export RUSTFLAGS="-Dwarnings --remap-path-prefix=$PWD=/build --remap-path-prefix=$CARGO_HOME=/cargo -Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs"
  env -u RUSTFLAGS CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 python3 -B tools/cgi-io/verify.py --source "$SOURCE" --busybox "$BUSYBOX" --arm-differential > guest-diff.json
  sh tools/check_abi.sh
  sh tools/cargo.sh test --locked --manifest-path components/httpd/Cargo.toml -- cgi_io:: cgi::tests::packaged_producers_need_both_exit_and_eof --test-threads=1
  sh tools/cargo.sh test --locked --manifest-path components/ubus/Cargo.toml --lib digest::tests::
  sh tools/cargo.sh test --locked --manifest-path components/platform/Cargo.toml --lib procwait::
  sh tools/cargo.sh test --locked --manifest-path components/rpcd/Cargo.toml -- session::tests::constant_access_wire session::tests::access_preserves_typed file::tests:: util::tests:: --skip file::tests::write_respects_umask_and_masks_special_mode_bits --test-threads=1
  OWRT_RPCD_UMASK_TEST=1 sh tools/cargo.sh test --locked --manifest-path components/rpcd/Cargo.toml -- --exact file::tests::write_respects_umask_and_masks_special_mode_bits --test-threads=1
  python3 -B tools/cgi-io/session.py
  for c in httpd ubus rpcd platform; do
    sh tools/cargo.sh clippy --locked --manifest-path "components/$c/Cargo.toml" --all-targets -- -D warnings
  done
)
for c in httpd ubus rpcd platform; do
  sh tools/cargo.sh fmt --manifest-path "components/$c/Cargo.toml" -- --check
  sh tools/cargo.sh clippy --locked --manifest-path "components/$c/Cargo.toml" --all-targets -- -D warnings
done
make check-tools
```

补充的 rpcd 尺寸检查独立于已冻结的根文件系统对照；只构建，不启动守护进程：

```sh
SDK="$SDK" CARGO_HOME="$CARGO_HOME" sh packaging/cgi-io/rpcd-size.sh
```

## 六、还需独立授权的设备验收

* AX3000T 上用真实 LuCI、受限账号、第三方 ACL 验证上传、别名、下载、备份内容、
  允许的命令与错误。复查块设备大小、procfs、配置导出和厂商定制路径；不触发升级。
* 对照原生、C 和回退：并发数、慢读/断开、超时/回收、启动与热缓存 CPU、尾时延、
  Pss_Anon/File/Shmem、HTTP 共享页、临时文件与 tmpfs 余量。C3 曾观测的
  `-n 3 -t 60` 不是所有配置的保证，`-t 0` 禁用脚本超时。
* 核实真实 overlayfs 的硬链接、copy-up、可写空间不足、升级事务与恢复次序。
  若被 SIGKILL，核对残留暂名和最终 inode，不能无条件重放已提交请求。未验证
  崩溃持久性、整机掉电、引导回退、功耗、温度或长期磨损。本次没有登录、部署或刷写。
