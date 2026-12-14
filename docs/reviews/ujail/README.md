# ujail：可复验的隔离边界与成本

[0044 决策](../../decisions/0044-native-ujail.md) · [安全和调用合同](../../contracts/ujail.md) · [调查与验证账本](coverage.md) · [打包/回退](../../../packaging/ujail/) · [测试前冻结的方案](plan.md)

结论：**可独立审查的默认关闭候选，不建议据此直接切换设备。** 保留
`/sbin/ujail`、独立的监督进程和原权限授予者。原生路径不运行 C ujail，
普通命令和 OCI 共用一条过滤、挂载和收尾基础设施。代价包括约 346 KiB
额外压缩空间（含回退）、更多可见的直接分配、策略兼容性差异，以及
仍需真机确认的内核和恢复路径。没有测到可以归因于本改动的全路由器收益。

## 证据层次

- 固定主干 `545fb9bab4b39e5c90b9c37329215b68ca81a27f`，含 PID 修正的程序和探针
  `7e217ddbf100d6792ad2cdfaf9468a9a0de5d045`（修正前数据单列）。行为比较使用 v0.4.1
  随附的 C 二进制，不用未优化重编 C 代替。上游 22 个文件的
  [146 个词法定义](source.tsv)逐一归属，不声称穷举每条内核执行路径。
- x86-64 Linux 隔离构建：自有 cargo 包装、fmt、clippy 和 21 个 ujail
  库测试。全镜像 ELF 专项在主机真实运行 GNU readelf，对照 173 个文件的
  430 个有序 PT_INTERP/DT_NEEDED 记录。受限主机上既有 socket 测试有
  EPERM，用户态 QEMU 也不能用来证明子进程和隔离。没有把这些失败改为通过，
  而是把三套完整 AArch64 库测试放进真实 guest 内核复验。
- Filogic SDK 生成静态程序、计数对照、两个离线 APK 和六个根树对照。
  全系统实验使用 QEMU 10.0.13 TCG、Cortex-A53、256 MiB，
  **OpenWrt armsr/armv8 Linux 6.12.112**；从 v0.4.1 选取指定程序和库，
  内存根、无硬盘、无网卡、无宿主挂载。不是 Filogic 内核、整机启动、
  已签名固件或 AX3000T 实测。每个 VM 独立解包，验证器要求收尾标记。
- 五次独立开机：[库](evidence/unit.log) platform 20、ubus 89、ujail 21；
  只忽略上述须有整个发布根和 readelf 的一项，另见 [ELF](evidence/elf.log)。
  [网络](evidence/network.log) 两次同名生命周期；[计数](evidence/counts.log)
  18 次；[仅原生](evidence/only.log) 94 项；
  [发货对照](evidence/lab.log) C 33、Rust 95、选择器 12 项。
  数字是各自断言记录数，不是彼此独立的测试分母，原生含扩展负例。
  [summary](evidence/summary.json) 还要求 19 个证据删改负控全部被发现。
- 复核发现 `-P` 文件写入失败可能占住名字。已改为匿名写完再独占发布，
  收尾保留原目录及原文件身份。真实入口分别在 0 / 1 字节的文件大小上限下
  失败且没有执行载荷，恢复到 128 字节后各自立即在同名路径启动并回收。
  详见 [短写、竞争、编辑和替换回归](coverage.md#反例与校验器的边界)。
  匿名文件支持和两份额外 FD 只针对 `-P`；无此参数的启动不打开它们。
- 不是只核对 CLI：在 `/sbin/ujail` 启动的普通载荷中核对凭据、五组
  能力、只读写拒绝、可写回传、命名空间、PID 映射、受限 FD、终止与
  回收、过滤器实际拒绝、设备权限及新进程上限。通过真实 ubusd 向发布版
  procd（非 PID 1 模式）提交 requirejail 服务，只有命名空间 PID 1 才写
  成功标志。四个发布程序另用只读入口比对：`hostapd -v` 为 1、
  `wpa_supplicant -v` 为 0，均显示 2.12-devel；`ntpd --help` 为 0，
  BusyBox 1.37.0；`dnsmasq --test` 为 0、syntax check OK，不启动业务服务。
- **外部阻断**：当前 Rust procd 只注册 `container` 签名（方法拒绝），
  Rust netifd 不受理 `netns_updown`。因此该组合不能承诺可用的容器
  网络或 console_set。生产实现保留完整客户端协议；缺对端即拒绝载荷。
  独立 guest 的 `examples/peer.rs` 只模拟缺失的服务方法和通知，
  不执行消息中的命令，嵌套 ubusd、namespace FD、PTY 和重新发布是真实的。
  这不计入真实网卡、生产对端和无线业务验收。

## Dependency Elimination Ledger

| 资产与路径 | 状态与实际边界 |
|---|---|
| 发货 `/sbin/ujail` 及 `procd-ujail` | Bypassed：选择原生后载荷不经过 C；Retained：默认与回退；Removed：只有实验根，SDK APK 删除后校验包集合和全部普通文件不再有旧哈希。没有宿主或生产删除。 |
| 旧包能否移除 | 固定库中没有其他包按原名显式依赖它，但 world、init、procd、救援副本及外部消费者不是同一回事。只有在原路径有兼容替代的实验副本中可替换；原生单独运行检查通过，但没有独立 C 恢复、设备或外部虚拟 provider 验证。**没有**将其记为生产 Removable 或 Verified。 |
| libblobmsg_json、libc、libgcc_s、libubox、libubus、libuci | 原生静态 ELF 绕过这些动态导入；另外 14 / 105 / 103 / 49 / 21 / 8 个 ELF 仍直接导入各自的库。全部 Retained。不能把共享库体积当作可省。静态 musl 及内核 ABI 并未消失。 |
| procd-seccomp/preload、utrace | `-S` 原生路径 Bypassed；另包和 C 回退 Retained。没有删除系统级跟踪设施。 |
| Shell、ucode、外部进程 | 监督路径不经 shell 转译；但原 C 也不是 shell 脚本。保留 procd、一个监督器、一个载荷、显式 hooks、可选的内部 ubusd/netifd 和外部 init/hotplug。没有证明可以删除任何通用 shell/ucode 包或常驻服务。新增仅供手工切换的 BusyBox 脚本，不在每次启动上执行。 |
| IPC、表示与静态代码 | 父子使用一个 socketpair 代替两组管道；在进程私有内存里传递已解析的策略。UCI 直接投影并发布，不重复运行 UCI CLI；保留 ubus、FD 交接和面向 netifd 的文件契约。复用 owrt-platform/ubus/uci 和现有 rustix 1.1.6；没有新第三方 crate 名、运行时解析 daemon 或外部 ELF 库。每个独立 ELF 仍复制一部分静态运行时和公用代码。 |
| `-P` 文件 | 新增目标目录所在文件系统对 `O_TMPFILE` 与匿名文件独占链接的要求；监督期间保留目录和文件两个 FD，不依赖外部临时文件工具。未指定 `-P` 时绕过整条路径。 |
| 已验证范围 | Verified 仅限列出的 VM 入口和离线回滚步骤，不等于某软件包已通过生产移除或恢复认证。证据的严格范围是 [layout.json](evidence/layout.json) 的固定输入。 |

## 体积与布局

同一公共 v0.4.1 root，跳过 `dev/console`，SDK 4.7.4、单线程、
XZ 9e、lc=0/lp=2/pb=2、块 256 KiB、统一时间戳、root-owned、无 xattr、
无填充。单位为字节；这是按文件实构并重压的用户空间，不是含内核、
设备节点、签名、分区对齐和 overlay 的可刷写镜像。不要与改写其他
入口、重编其他基线的 PR 直接相减。

| 根树 | 包数 | 压缩 B | 相对原树 |
|---|---:|---:|---:|
| 原版未改 | 165 | 10,206,456 | 0 |
| 附加包已装，仍走原版 | 166 | 10,560,484 | +354,028 |
| 原生 + 独立 C 恢复 | 166 | 10,560,716 | +354,260（3.47%） |
| 仅原生实验根 | 165 | 10,522,904 | +316,448（3.10%） |

回退实付差 **37,812 B**，包括选择器、独立副本、包元数据和压缩布局变化。
两种本地 APK 分别为 485,806 / 443,219 B，不是上表的差值。动态 C 95,289 B，
静态原生 831,600 B（`.text` 658,148，`.rodata` 76,636）；s/z 尺寸对照
737,392 / 716,912 B。另在相同工具链、相同实验元数据下重编 procd，
两份独立 ELF 的压缩根 10,528,080 B，模拟共享入口 10,309,800 B，
差 218,280 B。布局有价值，但既不代表可以移除监督进程，也不值得
在缺少启动和救援验收时把变更带给 PID 1。未选择或部署 s/z 及共享方案。

与[修正 PID 发布之前](https://github.com/WenliangCao/owrt-rs/blob/7514af1203d2d395454129582bb36a1f624c9ca5/docs/reviews/ujail/evidence/layout.json)
相比，原生 ELF 缩小 4,096 B，但含回退的压缩根反而增大 1,092 B，
仅原生压缩根增大 1,136 B。文件大小不等于可省的固件空间。

### 复编为何需要固定源码根

旧打包工具在[首次提交的完整证据](https://github.com/WenliangCao/owrt-rs/tree/c26ca4b0447907c230d360719d353700449941de/docs/reviews/ujail/evidence)
中使用随机临时目录或直接从检出编译。更换检出位置再跑一整轮，C 和原根哈希
不变，五个编译产物各自的文件长度和记录的段大小都相同，**五个哈希全部变化**。
原生 ELF 从 `395c4a6e…` 变为 `8cbb2170…`，含回退的压缩根
10,559,632 → 10,559,732 B，仅原生 10,521,760 → 10,521,892 B。
另用两个位置都去掉源码根重映射的对照，哈希仍不同；Cargo 的本地
ubus、platform、UCI 依赖指纹不同，rustix 相同。没有由此断定具体代码或
某个私有编译选项是唯一原因，保留两条路径重映射。

现在沿用 [0018](../../decisions/0018-canonical-build-host-ci.md) 的固定构建路径原则。
本次 PID 修正后从两个位置取相同源码并完整复验，同一套工具与
Cargo 目录，5 个构建 ELF、2 个 APK、6 个 XZ 根的长度和哈希全部相同。
五份特指 `native / opt-s / opt-z / procd / shared`，不包含实验专用的
其他文件。`bench`、两个 C 探针、`count-c` 和 `unit/platform` 也逐字节
相同；另编的 `peer`、`count-r`、`unit/ubus`、`unit/ujail` 则不同。
后四份没有进入候选包，重跑时仍要检查各自的实际输出。可在两个输出目录
分别用 `sha256sum bench probe static-probe peer unit/* build/*` 核对。
新 `layout.json` 的 SHA-256 为
`58b5565203de75493c6731fc8475da7251b3030ace23c68d5a97d5fa6dcf8b04`，
原生 ELF 是 `1e2f969ebfbc74a89ced02070d4dea11d54ddaf1bcc0870016c97b6eb1a5110a`。
并发启动的第二次构建被拒绝，原目录身份未变。单轮只留当前压缩对照，
不为后续步骤保留之前的临时镜像。没有假定全部来自清空的缓存，也不据此
推断异构宿主、不同注册表缓存或正式 CI 签名产物的哈希相同。

## 性能和资源

测试前冻结[假设和门槛](plan.md)。`bench.c` 在同一台 VM 依序启动真实
C 与原生程序，载荷都是 `/bin/true`。caps = wpad 能力文件；
mount = slim `-p`；aliases = 同样挂载再加同一程序的 12 个目标。
每场景 C 和 Rust 各热身 1 次，再校准两批 C，再 5 组 CRRC，每批 8 次，
合计 534 次启动。`wait4` 取 CPU 和最大 RSS，单调钟取墙钟；表里时间是
**一批 8 次**之和的中位数，内存是批内最高值的中位数，非全部进程之和。
门槛 = max(15% 的 C 中位数，3 × 六对 C 重测绝对差的中位数)，严格大于；
不把低于门槛的差异称为优化。挂载基线须确实比最小能力场景慢。

| 场景 | 指标 | C | 原生 | 变化 | 门槛 | 超过 |
|---|---|---:|---:|---:|---:|---|
| caps | 墙钟 µs | 451159.5 | 230485 | -48.91% | 18.52% | 是 |
| caps | CPU µs | 407739 | 192456 | -52.8% | 18.05% | 是 |
| caps | 峰值 KiB | 870 | 862 | -0.92% | 29.66% | 否 |
| mount | 墙钟 µs | 491433 | 440256 | -10.41% | 19.28% | 否 |
| mount | CPU µs | 442874.5 | 388934 | -12.18% | 20.54% | 否 |
| mount | 峰值 KiB | 1236 | 864 | -30.1% | 19.42% | 是 |
| aliases | 墙钟 µs | 675286 | 596576 | -11.66% | 31.83% | 否 |
| aliases | CPU µs | 619270 | 541498.5 | -12.56% | 34.02% | 否 |
| aliases | 峰值 KiB | 1316 | 868 | -34.04% | 15% | 是 |

**校准失败也保留。** 上表是本次 PID 修正后第一轮交错全流程观测，不是挑最好的一轮。
以下逐轮列出 C 墙钟中位（8 次启动，µs）和各轮越过门槛的计时项，
不跨构建混算。`score.py` 检查顺序和样本并计算数值；`report.py` 还要求 C 的
mount 比 caps 慢。首次虽有全部启动批次并以 `LAB_DONE 0` 结束，仍被
验证器如期拒绝；保留失败记录，没改阈值、执行顺序或程序。第二次用
完全相同的已构建程序、包和探针重复了五台 VM。第三次是打包修正前
的全新检出。第 4–6 轮使用字节相同的固定路径候选：先单独重打包、
复用探针和单元测试执行全部五台 VM；再从头构建并跑整个验证流程；
该轮功能标记齐全但正控未过，未作为整轮通过，保留失败数据后用该批
产物从头重跑全部五台 VM，正控仍未通过。没有改变原有判定。

原来每个场景测完再测下一个，跨场景正控共 3/6 次未过。因此在**追加实验之前**
[另行冻结调度敏感性方案](https://github.com/WenliangCao/owrt-rs/blob/4d5c1a7c75689e807275dc61fbeb11a440f031fe/docs/reviews/ujail/plan-v2.md)。
第 7–8 轮不再连续跑完整个场景，而是在每一行轮换最先测量的场景，每个场景在
首、中、尾各 8 次。每场景的 CRCC + 5 × CRRC、批次大小、正控、门槛和
判据完全不变；两轮都独立开五台 VM，先用已有候选和新测量驱动，再**含构建
与打包**走完整流程。保留 `--contiguous` 复现原方案；该开关编出的旧驱动
与原始驱动逐字节相同。只改变实验编排，不改被测进程。不把两套样本混合。

第 9 轮起是 `-P` 修正后的新程序，在原检出和另一个干净的源码根分别
运行完整交错协议。下表保留修正前的八轮。测试驱动的二进制和批次协议
不变，三种计时命令都**不带** `-P`，不是对 PID 发布本身计时，不跨版本
合并结果。

[排序检查](../../../tools/ujail/test_score.py) 把同一组观测分别排成上述
两种顺序，要求估计值相同；两种顺序各删去任意一行和交换任意两行，
共 144 次删除和 5,112 次对调，验证器都必须拒绝。另有随 `report.py`
执行的首行对调负控，只改变跨场景顺序、不改变单个场景的任何数值。

| 轮次 | C caps | C mount | 越过幅度与噪声门槛的时间项 |
|---|---:|---:|---|
| [首次](evidence/failed-calibration.log) | 719431.5 | 547794.5 | 正控未过 |
| [同一产物重试](https://github.com/WenliangCao/owrt-rs/blob/c26ca4b0447907c230d360719d353700449941de/docs/reviews/ujail/evidence/lab.log) | 585596.5 | 898401.5 | caps 墙钟、caps CPU |
| [换检出位置](evidence/relocated.log) | 695864.5 | 783333.5 | 均未过 |
| [固定路径原顺序对照](evidence/fixed-contiguous.log) | 733351 | 909251.5 | 均未过 |
| [固定路径原顺序全流程](evidence/failed-fixed.log) | 794527.5 | 781521 | 正控未过 |
| [固定路径原顺序重试](evidence/failed-repeat.log) | 697168 | 554633.5 | 正控未过 |
| [固定路径交错对照](evidence/rotated.log) | 423954 | 471867.5 | caps 墙钟、caps CPU |
| [修正前固定路径交错全流程](https://github.com/WenliangCao/owrt-rs/blob/7514af1203d2d395454129582bb36a1f624c9ca5/docs/reviews/ujail/evidence/lab.log) | 399229.5 | 457607.5 | caps 墙钟、caps CPU |
| [PID 修正后全流程](evidence/lab.log) | 451159.5 | 491433 | caps 墙钟、caps CPU |
| [PID 修正后独立检出](evidence/pid-repeat.log) | 514744 | 659777 | caps CPU、mount 墙钟、mount CPU |

这里的“正控未过”也不是功能通过的代称。固定路径原顺序全流程结束时，另把
lab、only、elf、network、counts、unit 的断言摘录与前一轮比对，去除
BENCH/MEM，统一子 PID 与单测计时后，242 / 158 / 2 / 21 / 21 / 16 行
分别相同。这是定位失败性质的辅助检查，不将这轮改判为通过。poststart
不是业务就绪信号；另一次重试中，载荷自报和 poststart 的相对先后有变，
五阶段 hook 自身的顺序不变。

**不作稳定提速结论。** 单次门槛不能消除跨场景的计时漂移。以固定路径
原顺序全流程这次校准失败为例，去掉热身和校准后，mount 的 10 批 C 墙钟
为 485,513–1,182,509 µs；其中前 4 批中位数 988,069.5 µs，后 4 批
612,966.5 µs。相比之下同轮 C mount 和 C caps 的整体中位数只差
13,006.5 µs（方向反转）。没有按此差值回调参数或把某轮归因于特定宿主任务。
挂载场景的批次峰值 RSS 差异不代表整机可回收相同数量的物理页。TCG 调度、
页共享、动态装载和静态布局均为混杂因素。

在等待 USR1 的相同监督场景，某一时刻 `/proc/PID/status` 的 VmRSS
1,076 → 764 KiB，RssAnon 112 → 40 KiB，VmHWM 1,088 → 764 KiB，FD
7 → 7。该项带 `-P`，相比本 PR 修正前原生监督器的 5 个 FD 增加了
目录和文件两个 FD；二者都用 CLOEXEC，子进程早于 PID 文件的创建。
不是长时稳态分布；本 guest 无 smaps_rollup，**PSS 未测**。
内存根的共享映射不是磁盘固件上的冷启动缓存。未量 PID 1 常驻变动，未加
后台 daemon。不能把这组数据和批内峰值重复相加。

**分配逆向代价。** `count.py` 另编 C -Os 与 Rust release 对照，在
可执行文件链接时用 `counter.c` 包装七个分配入口；发布版动态库已去节表，
因此用固定源码生成只用于链接的 DSO，核验 DT_NEEDED 后只把计数程序
和实际发布库放进 guest。只统计**父进程中能被链接器包装的直接请求**，
不是释放后的存量、不是 kernel/child/动态库内部或装载器的总量。
静态 Rust 可见的调用更多，不能拿两个值作全进程倍率。每个条件 3 次相同：

| 场景 | C 请求 / 字节 | Rust 请求 / 字节 |
|---|---:|---:|
| caps | 2 / 26 | 59 / 10,811 |
| mount | 32 / 1,192 | 92 / 18,130 |
| aliases | 68 / 2,802 | 171 / 25,312 |

已减少 ELF 扫描工作：按 inode 去重，不读完整导出字符串表，按需要读取
每个依赖名最多 256 字节；仍须保存每个授权的目标、独立 FD 和策略对象。
增加的直接请求和 ELF 字节没有被 RSS 或某个计时结果抵消。

## 复现

1. 使用独立、无敏感资料的 **x86-64 Linux 非 root CI**，不要直接运行
   `guest-init.in`、`guest-run.in` 或探针。工具：本次 CPython 3.12、
   GNU tar+zstd、readelf、shell、SDK 宿主工具及其运行库、QEMU
   `qemu-system-aarch64` 10.0.13、Rust 1.100.1（含 aarch64-unknown-linux-musl
   和仓库要求的 `huacnlee/cargo`）。提前用受信任的 CI 缓存备好仓库
   依赖及索引，包含生成一次性共享入口对照锁所需的离线解析数据。不要设置
   CARGO_TARGET_DIR、清理共享缓存或在 Mac 构建。`/tmp` 和 TMPDIR 都应
   可执行，TMPDIR 须可作临时构建；另备可写磁盘目录用于 APK 私有根。
   `/tmp/owrt-ujail-profiles` 必须不存在，遇到其他运行或遗留时拒绝复用。
   为五种构建、缓存和临时树留出数 GiB 余量。
2. `SDK` 指向 [25.12.6 Filogic SDK](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/openwrt-sdk-25.12.6-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64.tar.zst)
   解包后的 `staging_dir`（含 `host`、`toolchain-aarch64*`，GCC 14.3.0）。
   [官方清单](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/sha256sums)
   对应 SDK 归档 SHA-256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`。
   `KERNEL` 指向 [armsr/armv8 官方 generic-kernel](https://downloads.openwrt.org/releases/25.12.6/targets/armsr/armv8/openwrt-25.12.6-armsr-armv8-generic-kernel.bin)，
   SHA-256 `2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0`。
3. `V041` 为[本仓库 v0.4.1 可核验公开输入](../rewrite-discovery/reproduce.md)
   中的 `v041.bin`，不是 stock.bin。`SOURCES` 放 [#27 固定清单](../../../tools/aarch64/sources.tsv)
   中的 procd、libubox、ubus、uci 四个 tar.zst 和 json-c-0.18-nodoc.tar.gz，
   均取自 [OpenWrt 源归档](https://sources.openwrt.org/)；精确名称与 SHA 由
   [count.py](../../../tools/ujail/count.py) 校验。`QEMU` 为可执行文件绝对
   路径；如不是系统安装，可另传 `--qemu-libs` 指定解包库目录，仅影响 VM。

在仓库根执行整个块，`WORK` 是空目录的绝对路径。驱动核对输入摘要、
源清单和 AArch64 syscall 字典、构建、执行 APK 对照、逐次开机、核验
19 个删改反例并重新计算本轮结果。单台 VM 限 600 秒，不需要特权。
资源噪声可能触发正控失败；不得删掉该检查、只汇报最快一轮或把功能标记
等同于性能通过。仅在保存失败整轮之后独立重复。默认按补充交错方案运行；向同一命令
追加 `--contiguous` 复验原顺序，两次必须使用独立输出目录。

```sh
set -eu
export CI=true CARGO_NET_OFFLINE=true
cargo -V | grep huacnlee/cargo
echo "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  $V041" | sha256sum -c -
tar -xOf "$V041" sysupgrade-xiaomi_mi-router-ax3000t/root > "$WORK/v041.sq"
python3 -B tools/ujail/verify.py \
    --staging "$SDK" --host "$SDK/host" --image "$WORK/v041.sq" \
    --sources "$SOURCES" --kernel "$KERNEL" --qemu "$QEMU" \
    --work "$WORK" --out "$WORK/out"
```

`out/layout.json`、`out/summary.json`、六份 `*.log` 为复查入口。
要复核打包重现性，在同一隔离 CI 上串行切换到另一个干净的同提交检出，
使用**不同**的空 `WORK`、相同工具链、相同 Cargo 环境和输入重复整块。
用 `cmp` 比较两份 `out/layout.json`；不能用这个检查代替执行验证。
仓库只保留按稳定记录前缀摘取的公开夹具输出（去掉 ANSI、构建路径和非断言
诊断；虚拟 PID 和时间不要求逐字复现），未提交二进制、私有抓取、临时根或
设备数据。只用已提交证据重新核算：

```sh
set -eu
D=docs/reviews/ujail/evidence
python3 -B tools/check_python.py tools/ujail/test_score.py
python3 -B tools/ujail/report.py "$D" | diff -u "$D/summary.json" -
for log in failed-calibration relocated fixed-contiguous failed-fixed failed-repeat rotated lab pid-repeat; do
    python3 -B tools/ujail/score.py "$D/$log.log"
done
```

## 仍需独立授权的设备验证

- 先审查精确提交、实际内核配置、署名与原版副本、权限及包升级行为。
  验证带外控制台、恢复镜像、备份和回退均可用。参照 [RELEASE](../../RELEASE.md)
  和 [恢复手册](../../RUNBOOK_AX3000T_RECOVERY.md)。没有这些前提就保留默认 C。
- 核对当前镜像、真实服务声明及第三方策略，而非假定与测试输入相同；
  尤其核对 `requirejail`、`trace`、静态程序、执行前过滤器和 hook；
  使用 `-P` 时核对实际 PID 目录支持 `O_TMPFILE` 和独占发布、FD 预算。
  如果实际要启用容器网络或控制台，先验证两个真实服务端的合同。
- 在独立批准的窗口内，逐服务核对启动、重载、信号、退出、故障恢复、
  权限及套接字、日志和可写目录。单独验证真实 Wi-Fi、DNS/DHCP、授时、
  内存压力、重启顺序和设备特有挂载。检查残留 PID、挂载、cgroup、
  目录、FD 和进程；验证切回且未来启动重新使用原版。未经授权不实施。
- 真机采集空闲与峰值 PSS、CPU/时间、内核内存、分区与 overlay 实占、
  写入量、完整固件尺寸以及恢复用时。不要从 TCG 时间外推 Cortex-A53
  周期、能耗或寿命。
