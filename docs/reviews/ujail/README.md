# ujail：可复验的隔离边界与成本

[0044 决策](../../decisions/0044-native-ujail.md) · [安全和调用合同](../../contracts/ujail.md) · [调查与验证账本](coverage.md) · [打包/回退](../../../packaging/ujail/) · [测试前冻结的方案](plan.md)

结论：**可独立审查的默认关闭候选，不建议据此直接切换设备。** 保留
`/sbin/ujail`、独立的监督进程和原权限授予者。原生路径不运行 C ujail，
普通命令和 OCI 共用一条过滤、挂载和收尾基础设施。代价包括约 345 KiB
额外压缩空间（含回退）、更多可见的直接分配、策略兼容性差异，以及
仍需真机确认的内核和恢复路径。没有测到可以归因于本改动的全路由器收益。

## 证据层次

- 固定主干 `545fb9bab4b39e5c90b9c37329215b68ca81a27f`，实现与验证代码
  `bbe72d3f06b8ab951f5fd3a447f04a0985502105`。行为比较使用 v0.4.1
  随附的 C 二进制，不用未优化重编 C 代替。上游 22 个文件的
  [146 个词法定义](source.tsv)逐一归属，不声称穷举每条内核执行路径。
- x86-64 Linux 隔离构建：自有 cargo 包装、fmt、clippy 和 19 个 ujail
  库测试。全镜像 ELF 专项在主机真实运行 GNU readelf，对照 173 个文件的
  430 个有序 PT_INTERP/DT_NEEDED 记录。受限主机上既有 socket 测试有
  EPERM，用户态 QEMU 也不能用来证明子进程和隔离。没有把这些失败改为通过，
  而是把三套完整 AArch64 库测试放进真实 guest 内核复验。
- Filogic SDK 生成静态程序、计数对照、两个离线 APK 和六个根树对照。
  全系统实验使用 QEMU 10.0.13 TCG、Cortex-A53、256 MiB，
  **OpenWrt armsr/armv8 Linux 6.12.112**；从 v0.4.1 选取指定程序和库，
  内存根、无硬盘、无网卡、无宿主挂载。不是 Filogic 内核、整机启动、
  已签名固件或 AX3000T 实测。每个 VM 独立解包，验证器要求收尾标记。
- 五次独立开机：[库](evidence/unit.log) platform 20、ubus 89、ujail 19；
  只忽略上述须有整个发布根和 readelf 的一项，另见 [ELF](evidence/elf.log)。
  [网络](evidence/network.log) 两次同名生命周期；[计数](evidence/counts.log)
  18 次；[仅原生](evidence/only.log) 90 项；
  [发货对照](evidence/lab.log) C 33、Rust 91、选择器 12 项。
  数字是各自断言记录数，不是彼此独立的测试分母，原生含扩展负例。
  [summary](evidence/summary.json) 还要求 16 个证据删改负控全部被发现。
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
| 附加包已装，仍走原版 | 166 | 10,559,404 | +352,948 |
| 原生 + 独立 C 恢复 | 166 | 10,559,632 | +353,176（3.46%） |
| 仅原生实验根 | 165 | 10,521,760 | +315,304（3.09%） |

回退实付差 **37,872 B**，包括选择器、独立副本、包元数据和压缩布局变化。
两种本地 APK 分别为 484,922 / 442,257 B，不是上表的差值。动态 C 95,289 B，
静态原生 835,696 B（`.text` 660,052，`.rodata` 76,596）；s/z 尺寸对照
737,392 / 716,912 B。另在相同工具链、相同实验元数据下重编 procd，
两份独立 ELF 的压缩根 10,526,836 B，模拟共享入口 10,309,224 B，
差 217,612 B。布局有价值，但既不代表可以移除监督进程，也不值得
在缺少启动和救援验收时把变更带给 PID 1。未选择或部署 s/z 及共享方案。

## 性能和资源

测试前冻结[假设和门槛](plan.md)。`bench.c` 在同一台 VM 依序启动真实
C 与原生程序，载荷都是 `/bin/true`。caps = wpad 能力文件；
mount = slim `-p`；aliases = 同样挂载再加同一程序的 12 个目标。
每场景各热身 1 次，再校准两批 C，再 5 组 CRRC，每批 8 次，
合计 534 次启动。`wait4` 取 CPU 和最大 RSS，单调钟取墙钟；表里时间是
**一批 8 次**之和的中位数，内存是批内最高值的中位数，非全部进程之和。
门槛 = max(15% 的 C 中位数，3 × 六对 C 重测绝对差的中位数)，严格大于；
不把低于门槛的差异称为优化。挂载基线须确实比最小能力场景慢。

| 场景 | 指标 | C | 原生 | 变化 | 门槛 | 超过 |
|---|---|---:|---:|---:|---:|---|
| caps | 墙钟 µs | 585596.5 | 307039.5 | -47.57% | 43.41% | 是 |
| caps | CPU µs | 524109 | 254663.5 | -51.41% | 38.92% | 是 |
| caps | 峰值 KiB | 864 | 842 | -2.55% | 15% | 否 |
| mount | 墙钟 µs | 898401.5 | 697361.5 | -22.38% | 40.1% | 否 |
| mount | CPU µs | 799945 | 607951.5 | -24% | 39.09% | 否 |
| mount | 峰值 KiB | 1260 | 868 | -31.11% | 15% | 是 |
| aliases | 墙钟 µs | 1038950.5 | 944788 | -9.06% | 42.77% | 否 |
| aliases | CPU µs | 947455 | 847331 | -10.57% | 44.88% | 否 |
| aliases | 峰值 KiB | 1264 | 862 | -31.8% | 15% | 是 |

**校准失败也保留。** 完整构建后的[第一次原始记录](evidence/failed-calibration.log)
有全部启动批次并以 `LAB_DONE 0` 结束，但 C mount 墙钟中位 547,794.5 µs
反低于 caps 719,431.5 µs。验证器如期拒绝；未将那次的时间当作收益，没改
阈值、执行顺序或程序。以上表格是使用**同一批已构建程序、包和探针**、
相同输入重新执行 `verify.observe` 全部五台新 VM 的完整第二轮结果。
即使第二轮 caps 两项越过门槛，因首轮跨场景正控失败，**不作稳定提速结论**。
其余两个场景的计时未过门槛；挂载场景的批次峰值 RSS 较低不代表整机
可回收相同数量的物理页。TCG 调度、页共享、动态装载和静态布局均为混杂因素。

在等待 USR1 的相同监督场景，某一时刻 `/proc/PID/status` 的 VmRSS
1,040 → 824 KiB，RssAnon 108 → 36 KiB，VmHWM 1,128 → 824 KiB，FD
7 → 5。不是长时稳态分布；本 guest 无 smaps_rollup，**PSS 未测**。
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
16 个删改反例并重新计算所有结果。单台 VM 限 600 秒，不需要特权。
资源噪声可能触发正控失败；不得删掉该检查、只汇报最快一轮或把功能标记
等同于性能通过。仅在保存失败整轮之后独立重复。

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
仓库只保留按稳定记录前缀摘取的公开夹具输出（去掉 ANSI、构建路径和非断言
诊断；虚拟 PID 和时间不要求逐字复现），未提交二进制、私有抓取、临时根或
设备数据。只用已提交证据重新核算：

```sh
set -eu
D=docs/reviews/ujail/evidence
python3 -B tools/ujail/report.py "$D" | diff -u "$D/summary.json" -
python3 -B tools/ujail/score.py "$D/failed-calibration.log"
```

## 仍需独立授权的设备验证

- 先审查精确提交、实际内核配置、署名与原版副本、权限及包升级行为。
  验证带外控制台、恢复镜像、备份和回退均可用。参照 [RELEASE](../../RELEASE.md)
  和 [恢复手册](../../RUNBOOK_AX3000T_RECOVERY.md)。没有这些前提就保留默认 C。
- 核对当前镜像、真实服务声明及第三方策略，而非假定与测试输入相同；
  尤其核对 `requirejail`、`trace`、静态程序、执行前过滤器和 hook。
  如果实际要启用容器网络或控制台，先验证两个真实服务端的合同。
- 在独立批准的窗口内，逐服务核对启动、重载、信号、退出、故障恢复、
  权限及套接字、日志和可写目录。单独验证真实 Wi-Fi、DNS/DHCP、授时、
  内存压力、重启顺序和设备特有挂载。检查残留 PID、挂载、cgroup、
  目录、FD 和进程；验证切回且未来启动重新使用原版。未经授权不实施。
- 真机采集空闲与峰值 PSS、CPU/时间、内核内存、分区与 overlay 实占、
  写入量、完整固件尺寸以及恢复用时。不要从 TCG 时间外推 Cortex-A53
  周期、能耗或寿命。
