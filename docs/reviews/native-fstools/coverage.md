# fstools 的调查与行为覆盖账本

**口径**：[上游逐函数清单](functions.tsv) 用 `tools/fstools/census.py` 从固定的
`16718b6e` 生成。逐行保留文件、源码行、名称、下列处置组，包含条件分支中同名的不同
函数体、头内函数。范围是顶层 C 源及 `libfstools/*.[ch]`，190 个函数体，18 组；
不是 190 个执行通过，更不是所有动态路径已穷举。原始测试收据与每轮实测数见
[复核记录](README.md)。Rust 路径相对 `components/fstools/src`；平台调用在
`components/platform/src/fstools.rs`。恢复/授权协议及兼容差异见
[ADR 0046](../../decisions/0046-native-fstools.md)。

## 源文件 → 行为 → 检查

|组|数量|入口、处理及实际边界|
|---|---:|---|
|entry|4|`mount_root.c` → `lib.rs::mount_root`、`boot::{start,ram,done}`。不带命令即 start；PREINIT、`/tmp/.preinit`、SHUTDOWN、根挂载选项、未知命令分流。见 first/ram/warm/image-*/nand。|
|driver|5|原构造器按优先级注册和查找的 vtable → `Config`、`locate`、`Pinned`、`Volume`。依实际下层选后端，设备信息仅本次调用有效，跨重启不保留缓存。重复标签、名称不合法、异盘拒绝，见 discover 单测与 missing。|
|probe|5|有界 metadata、cmdline、sysfs、签名与压缩参数 → `discover.rs`、`media.rs`。未知、已映射 FF、老标记、升级内容、空白、已识别严格区分。见 malformed/mapped/bad-mount、签名/参数单测。|
|ubi|6|不把所有同名字符设备当目标；只读 ROM 对应控制器、唯一数据卷、健康检查、dev_t、卷名、sysfs inode、fd、UBIFS UUID。全部 LEB 未映射才允许空卷内核首挂。first/warm、missing/replacement、失败与断电组。|
|mount|10|原 /proc/mounts 查找、move、pivot、RAM → 逐决策 mountinfo 快照、statx 挂载 ID、`boot::{Staged,pivot,attach}`。覆盖绑定/嵌套/共享、双重直接根/上层、提交前失败与突停；可选 restorecon 仍为子进程，未在 SELinux 目标验证。|
|overlay|7|`Tree`、`Staged`、`boot.rs`：上层与 work 目录、首次 pending、ready、升级归档、临时 overlay，保留 noatime 目标配置。pending/invalid/layout/archive/pivot/readonly/space/nand，见下述事务。|
|reset|7|原入口和三段 glob 遍历 → `Intent`、`authorize`、`publish`、`offline`、`consume`、`Sweep`。测试大小写、惯用组合参数、交互拒绝、重复/冲突、普通与隐藏嵌套、绝对符号链接、保留升级归档、离线 mark、虚拟重启。无 raw 标记。|
|extroot|4|旧 `mount_extroot` 和 block 自身的三个 extroot 入口。保留 helper 解释 UCI/fstab、设备发现、UUID 与延时；`boot::extroot` 检查其退出结果及真实挂载。ext-direct/ext-overlay/ext-error/ext-empty 用可控 helper 与实际内核 mount/pivot，不是可选包全量验证。|
|mtd|8|`mtd` 与 `media::mtd` 识别原始 MTD 上现有 JFFS2。`mtd-blank/first/warm` 验证空白原始盘拒绝初始化、整盘摘要未变，以及内核显式预置 JFFS2 的文件可见；不以全 FF 视作同意擦写。无稳定 UUID 的原始介质拒绝原生 reset。|
|tail|10|`media::tail`、`tail`、平台 `LOOP_CONFIGURE`。SquashFS 与 EROFS 长度溢出检查，64 KiB 对齐，复用匹配 loop，空闲槽自动清理。tail-first/driver/warm/reset 使用预置 ext4；少 crc32c 模块时回 RAM 并释放槽，再次完整启动验证原数据。EROFS 仅元数据。|
|block-media|7|FIT 的 fit0/fitrw 及非 UBI 的 PARTNAME 发现，设备名和同盘限制。ext4/F2FS 签名与压缩选择；分区命令行、带空格标签、重复参数、UUID 边界单测。gpt-blank/first/warm/reset 使用真实内核解析 GPT、识别同盘 F2FS、存取哨兵和兑现清除；未跑实际 FIT 或可写直根板型。|
|deferred|5|不在不确定的挂载上把 RAM 内容、白化项和旧 JFFS2 状态复制过来。`done` 拒绝临时根；修复后下次冷启重新取持久层。仅需要原版延迟 JFFS2 在线切换的平台继续使用原版镜像。|
|format|2|不移植失败后选择 mkfs 或自动解包未认证原始内容的逻辑。非空卷损坏时不初始化，空白裸块需要外部显式预置。|
|raw|6|不提供原始 MTD 写入、擦除与其通用库封装。原版 snapshot、厂商 raw 后端留在独立兼容镜像。|
|snapshot|22|顶层 `snapshot.c` 及 `libfstools/snapshot.c` 的 raw bank、读写、归档、挂载分析；目标未安装 snapshot_tool。识别 OWRT 时拒绝普通持久使用，不能用 native-only 代替 snapshot 平台。|
|block|45|block 的配置、热插拔、检测、挂载、swap、信息与通知不由启动程序接管；保留原包及 /sbin/block extroot 合同。|
|blockd|23|自动挂载与 ubus 事件循环不在目标镜像，`find_mount_point` 等仍可能引用旧库。选装则保留 DSO 和原版兼容镜像，不能据本次闭包删除。|
|probes|14|可选工具 `probe.c`、`probe-libblkid.c`、`ubi.c`；libblkid-tiny、libubi 是各自的额外库，不是本次 `libfstools.so` 的 API 移植。只检查其构建、调用和外部边界，未计入库内部函数。|

## 真实调用链

* [目标板记录](../../platform/mt7981b/README.md)：128 MiB FORESEE SPI NAND，
  128 KiB PEB、2 KiB 页、NMBM + UBI，`/dev/ubiblock0_0` 上 256 KiB XZ
  SquashFS 为只读 ROM，`/overlay` 是 UBIFS。不能据实验盘大小推断实际余量或擦写寿命。
* 出厂文件 `/lib/preinit/80_mount_root:36` 传 `start "$opts"` 后触发 hook、
  恢复 `/sysupgrade.tgz` 或 `/tmp/sysupgrade.tar`；真实脚本处理合成配置归档。
  `/etc/init.d/boot:23` 在 proc 挂载表不存在时的应急调用不表示在缺少 proc、sysfs、
  devtmpfs 的裸内核上可安全发现卷。preinit 缺少必需挂载时拒绝，不在根上猜测。
* `/etc/init.d/done:6`（S95）调 `mount_root done` 再清归档；脚本自身不会把
  `done` 失败变成启动失败。不能仅以该脚本退出码证明 ready。nand 用原函数和
  替代 LED 回调，直接核对状态链接、归档消失和解包内容。未执行整机 rcS。
* `/lib/upgrade/stage2:41` 的 RAM 复制列表包含 mount_root。nand 调用
  `/lib/upgrade/common.sh:install_bin`、`/lib/upgrade/nand.sh:nand_restore_config`
  的原始函数，验证复制产物、stop、UBIFS 卷顶层备份及 preinit 恢复。
  不执行刷写、分区重建或整条 sysupgrade，eMMC 脚本的库名只出现在注释。
* `/sbin/firstboot:3` → `factoryreset`，`/etc/rc.button/reset:26` 为
  `factoryreset -y && reboot`；[rpcd](../../../components/rpcd/src/rpcsys.rs#L285)
  调 `jffs2reset -y -r`，legacy rpcsys.so 仍保留。验证真实 firstboot、
  两别名和 guest kernel reboot，不接真实按键、RPC、ubus、LuCI 或硬件电源。
  `/etc/banner.failsafe` 和 `/usr/sbin/owrt-recover-c` 是人工指引，不是另一个库消费者。
* 与 entropy 的边界只有已有挂载、`.fs_state` 和只读待办判断：
  `80_mount_root` 成功并恢复配置后才到 `81_urandom_seed`，此时可能尚未 ready；
  S00urngd、S95done 和 S99urandom_seed 不能合并推理。持久上层必须核对实际挂载、
  可写性与当前路径落点；`overlayfs:/tmp/root` 不是持久层；直接 extroot 可以没有
  `/overlay`。命中已标记上层 `.owrt-reset-v1` 时不承诺保存。种子任务只观察是否
  有待办，不解释、不触碰请求；本任务不读取、写入或统计任何种子。

## 时序、错误与证明边界

1. **识别 → 挂载 → 对照**：检查 8 KiB cmdline、每项 4 KiB sysfs、64 KiB
   mtd 表、最多 1,024 个发现项、256 KiB/1,024 行 mountinfo、8,192 个 LEB、
   8 个 loop 槽、8,192 个 MTD 擦除块头。任何不完整读、冲突或关键错误都不构成初始化授权。内核仍有权拒绝
   签名正确的损坏数据。mount 可发生内核日志重放，拒绝 raw 处理不等于介质零写入。
2. **准备 → 提交**：新根先验证再 move proc，pivot 是不可逆边界。既有下层完整
   才可转 RAM；pivot 后出错须人工检查，绝不再 pivot 或自动调用旧程序。
   `pivot` 案例在提交前让预定 put_old 位置不可用，另有提交边界整机突停。
3. **恢复 → 就绪**：丢失状态、新启动、pending、ready、无效状态分开。
   `pending` 人为移除状态，离线 mark 必须拒绝；再提供 1，验证原数据仍在。
   创建 `.owrt-ready-next`、rename、sync 是提交顺序，重复完成不再写。
   只接受顶层或 upper 一个 root 所有的常规单链接升级文件，不解包用户指定路径。
4. **授权 → 离线执行**：仅 `-y` 或输入小写 y；挂载态数据可见直到下次原生启动；
   按名称和 UUID 读回请求，预检最多 96 个目录层级、262,144 个条目。depth 构造 97 层时必须在首次删除前拒绝并保留请求。
   离线时先保全归档，逐 fd 清除所有选定内容，再查空、同步、删除控制记录。
   `replacement` 让同名同设备号但新 UUID 的新卷携带旧请求，必须保全测试文件。
   大小写、截断、单比特修改、策略冲突、挂载别名、只读与空间不足另有测试。
  warm 在同一输入流执行显式与交互确认，剩余字节必须仍在。arm-offline 在
  已有卷离线提交，no-overlay 单独省去 OverlayFS 模块，旧请求、原数据及原根
  必须仍在，恢复内核能力后 offline 才执行。no-overlay-first 另起空白卷，
  比较首 4 KiB 确认未出现超级块，不据此宣称整块介质零写。
5. **有限模型**：`model.py` 穷举两种授权/保留/身份、三种归档位置、0–3 个普通
   条目及首次发布可能不可见的分支。允许在任一可达状态重启或停留；有进展的边沿
   逐步完成归档保全、减少条目、同步、提交。假设最终不再注入故障、同一文件系统内
   原子改名且同步持久。检查未授权不变、归档保全、清除前不丢授权和无死端；
   每条非故障边都必须严格降低有限字典序（未完成、归档在 upper、存在归档、剩余
   条目数、未同步）。所以在不再重启且继续执行的前提下，不可能把无进展重试算成
   完成。四个授权/归档/提交反例以及复算脚本故意加入的一条无进展自环均须被拒绝。
   这是独立抽象模型，不是 Rust 程序或 NAND 的形式证明。
6. **实际中断**：`cuts.py` 仅在私有源副本的 19 个边界插入停车点。
   分别为上层暂挂、pending、移动、目录、联合挂载、proc、pivot、恢复基本挂载；
   ready 改名前后；发布链接/同步确认；预检、归档提升、部分清除、清完、核实、
   删除请求、最终同步。看到准确标识后关停该独占 QEMU 进程，下一次在同一虚拟盘
   上总是用无探针 release。发布但未确认时允许“完整旧数据”或“已兑现清除”，
   确认后不再允许前者。验证具体归档内容、隐藏项和哨兵，不把到达探针当作恢复通过。
   不能覆盖所有 syscall 内部时点、特权并发换盘、闪存写撕裂或硬件层重排。

## 界限依据

板上整个 128 MiB / 128 KiB 也只有 1,024 个物理擦除块，尚未扣除 UBI、坏块、
内核和只读镜像。8,192 是覆盖此规模且阻止畸形几何触发无界扫描的上限，不是估算实际
耗时。1024 个发现项和 mountinfo 行、256 KiB 快照是针对嵌入式启动而非容器宿主的
保守界限。普通短路径受限于一个控制器；单独的 UBI 设备和逻辑块有不同分母。
清理遍历的栈包含起始目录在内最多 96 框，每框保留目录及枚举句柄，不依赖线程栈；
每一趟至多 262,144 个候选条目。它们是清理预算，不是声称穷尽了真实板上可能构造
的目录树。超出范围、fd 不足或 IO 错误保留授权以便人工恢复；先遍历预检降低部分
清理的风险，但中途错误仍可能只完成一部分。没有无限重试、自动降级成 raw 擦写
或未经验证的“扩大上限即可恢复”保证。
