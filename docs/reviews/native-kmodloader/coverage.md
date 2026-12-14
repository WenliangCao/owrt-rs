# 调查与验证账本

范围是 25.12.6 / AX3000T v0.4.1 的 ubox 模块管理、外部调用和包，不是整个
Linux 模块子系统。阅读覆盖、执行覆盖、设备验收是三件事。原版
`ubox-2025.10.30~6f78fa49/kmodloader.c` 共 1,397 行，SHA-256
`5a18248078ff16e358cabf0c217ca4bb71eeea66f7a8a7b0ec54ba43256a341c`。
下表按函数定义起点覆盖全部 **36** 个定义，包括三个 usage、
两个 ELF 类和一个多行签名；未把前向声明算第二次。对照输入以该文件摘要为门禁。

缩写：[D](../../../tools/kmodloader/replay.py) 记录器差分；
[N](../../../tools/kmodloader/probes.py) Rust 单侧负例/突变/系统调用；
[U](../../../tools/kmodloader/check.sh) Rust 测试；
[G](../../../tools/kmodloader/guest-init.sh) 全系统；
[P](../../../tools/kmodloader/profiles.py) APK/恢复。表中的验证是代表路径，
不是语句覆盖率、完整状态枚举或驱动验收。

| 起始行：上游定义 | 新职责和已验证路径 | 未覆盖/明确差异 |
|---|---|---|
| 88 init_module_folders、135 free_module_folders | `files::directories`、`system::roots/release`；D 无目录、多根；G overlay、uname | 未在实际 extroot、不同 libc 的安全执行模式重放 |
| 146 find_module、156 free_modules、170 get_module_path、188 get_module_name | `Catalog::lookup`、`name`、`files::resolve`、RAII；U 55 字节、非 UTF-8；D 文件前缀、路径和已加载；N 同名文件 | 显式 insmod 与命名加载不同，不保留 C 固定缓冲越界/截断路径 |
| 202 elf64_find_section、224 elf32_find_section、246 elf_find_section、383 mmap_modinfo | `elf::Reader` 分类和有界读取；D 真实 ELF64 与合成 ELF32；U 短读、位翻转、偏移、尾部；N 非普通文件 | 不允许异端序、扩展索引或不完整镜像；无 mmap 竞态复现 |
| 274 alloc_module_node、296 alloc_module、330 free_module、439 get_module_info | `register` 在发布 ID 前验证预算和依赖；D 重复别名、主名归一化、多重描述；N 重复/缺失依赖 | 异常输入可拒绝；未模拟分配器任意位置的系统级 OOM |
| 337 scan_loaded_modules、1000 main_lsmod | `loaded/list`：D 空、用户列表、额外模块、缺 proc；G 实时加载和引用 | 不要求损坏 proc 行逐字复制；没有真实硬件规模的并发变化轨迹 |
| 509 scan_builtin_modules | `builtins/builtin_index`：D 251 条、重复、缺失、别名，N 表只打开一次，G 内建查询和拒绝卸载 | 读取一个进程内的快照；不做跨进程缓存 |
| 563 scan_module_folder、609 scan_module_folders | 平坦 `*.ko` 首条优先，D 55 文件、多目录、忽略 .xz/.zst、实际清单 | 不实现 depmod、递归、自动解压缩；没有真实压缩模块配置 |
| 623 print_modinfo、1034 main_modinfo | `describe/describe_fields`：D 55 文件名、251 内建名、288 个不同字面别名及重复别名、参数顺序；G slhc/PPP/kvm | D 查询末尾增加一个无关的排序哨兵，避免依赖 C AVL 尾布局；不是把每个别名都声明为成功匹配 |
| 729 deps_available、797 load_moddeps、821 load_modprobe | `Plan::select/expand/execute/report`，D 72 组失败波次，U 全三节点模型，N 互环/自环/缺边，G 重试与幂等 | 不重放无界递归；缺失边诊断去重，内建视为满足。更大图靠算法约束而非穷举 |
| 754 insert_module、898 main_insmod | `image/insert/insmod`：D 完整载荷与参数、EEXIST/EIO/EINTR/EPERM、显式压缩后缀；U 尾部、文件替换；G 装载和内核拒绝 | 没有把签名校验移到用户空间；无已签名强制策略目标，无真实 MT76 装卸 |
| 963 main_rmmod | `rmmod`：D 归一化实际删除名、flags=0、失败；G 有/无、内建及拒绝 | 内核可能等待使用中的模块，保留 flags，不以超时或强制卸载替代原契约 |
| 873 print_insmod_usage、880 print_modprobe_usage、891 print_usage、1071 main_modprobe | `Log::usage/probe`：D argv、`-aqv`、`--`、混合已加载/缺失、PPP 三个调用；G musl 非法选项与实际依赖 | glibc 与 musl 的未知选项字串不同，前者不当目标；未覆盖多字节非法选项诊断 |
| 1162 main_loader | `loader/files::manifests`：D 默认、指定前缀、方括号、缺清单、立即/延后、首轮和末轮失败；G 启动、overlay、黑名单、重复、kmsg | 不保证特殊 locale、路径长度超限、并发改写的精确观察时间 |
| 1278 weight、1283 avl_modcmp | `weight/key`、稳定索引及有序计划；D 同义短横线、下划线、字面模式；U 逐字节规则 | 不扩展为 kmod/glob 风格模块别名 |
| 1298 load_options、1373 main | `files::options` 和现有多入口分派；U 注释、制表符、511 字节、原始值；D 累积参数和黑名单；G、P 所有六个入口 | 未注册的 basename 不自动落到 loader；非 ENOENT 的配置读取错误拒绝继续 |

## 重要外部契约

* `procd-2026.03.13~58eb263d/initd/init.c:138–160`：fork/exec 后最多轮询
  1,200 × 10 ms，每轮喂看门狗；不是一次授权超时杀进程。不能靠 overlay
  后安装的路径解决早期启动。G 是自备 init，**不是**运行完整生产 PID 1。
* `fstools-2026.05.23~16718b6e/libfstools/extroot.c:56–63`：这是只查脚本会漏掉的
  ELF 调用者。它设置 `LD_LIBRARY_PATH`，并显式传入内部 overlay 的清单前缀。
  G 让 slhc 仅存在于另一个库根，检查加载、`modinfo` 路径和卸载。未挂载真实
  extroot。两个源归档 SHA-256 分别为
  `8bd86938479609045e1ceebed904e4f5cb96fdb38220d41c3579b7e764fbb05b`、
  `c266c906cc40b0422f1e74e0118f68bb123c04233dfbf4689847eba74abec4eb`。
* 发布图静态扫描见 [audit.py](../../../tools/kmodloader/audit.py)。
  933 个普通文件、173 个 ELF。8 处非注释脚本文本命中：
  `etc/init.d/boot:50`、`etc/init.d/owrt-s4:159,162,164`、
  `lib/netifd/proto/ppp.sh:240,282,329`、`lib/functions.sh:377`。
  11 个 hotplug 普通文件未发现另外的直接调用。`boot` 的
  `wifi config` 先于第二次加载，其后才是 `uci_apply_defaults`，不能把
  模块扫描挪到无线配置之前。现行
  [S4](../../../packaging/image/mt7981b/owrt-s4.init) 仍取实际内核路径并传
  `wed_enable=0/1`。没有执行设备脚本。
* `lib/functions.sh:305–377` 和 [ubox 组包](../../../packaging/kmodloader/ubox_profile.py)：
  P 在隔离前缀仅重放原版 `update_alternatives` 函数的 install/remove；
  其余生命周期保留字节，完整 postinst、热插拔及卸载时序不在主机执行。
  验证改过的 `modules.conf` 连续升级保留且收到正确 `.apk-new`。
* [旧验证路径](../native-validation/README.md) 的规则引擎没变；
  [dispatch.py](../../../tools/kmodloader/dispatch.py) 用 #32 的 73 个真实 CLI
  向量对照发布版 C，另以 5 个名称 × 8 个读取命令对照默认 Rust UCI。
  这不是重做 #32 全量 DSL 或第三方 ABI 认证。

## 有界推理与反证

* `plan_tests.rs` 穷举 2⁹ 个包括自环的三节点有向图、8 个根集合、8 个
  固定失败集合，共 32,768 组。每个根请求两次。独立模型分别求可达集合、
  从空集出发排除失败者并要求所有先驱成功的最小不动点。逐次断言请求可达、
  依赖已满足、不得重复成功，最终集合和未决数量相等。另测编号屏障后的
  重试和内建依赖。该穷举不证明任意瞬时内核变化或多进程并发的线性一致性。
* 人工终止性论证：一次发现立即变为 Pending，入队至多一次，单边至多保留
  一次；同一轮中成功者退出 active，不能再次排队。无成功的一轮只能终止或
  获得一次 retry；无进展 retry 后必停。故有 n 个待处理项的一次 apply 至多
  2n+2 轮，且不递归。I/O 和内核系统调用的阻塞时间不在该证明内。
* `elf_tests.rs` 对 278 字节有效元数据容器测试全部 278 个严格前缀及
  2,224 个独立位翻转；接受时必须返回原始文件内以 NUL 结尾的切片。另测
  五个极大偏移或长度、前次成功后的失效、替换与截短以及原始尾字节保持。
  这是固定语料的确定性变异，不是无界模糊测试。
* N 单侧输入只进入替身，拒绝无穷递归、歧义依赖、异常目录项与预算超限。
  真实编译的七个单点错误分别破坏 EEXIST、黑名单、选项、加载次序、
  缺边根次序、依赖子树展开及重试。必须先证明原版正对照匹配，再按预先
  指定的退出码、请求字节或日志差异杀死突变。
  契约不依赖 Rust 测试数量或 CI 的绿色状态。

### 缺边诊断次序

[首轮独立审查](https://github.com/WenliangCao/owrt-rs/pull/35#issuecomment-7694313178)
指出 `0fc120cb` 的发现顺序不等于 C 的日志顺序。将
[七个无可执行内容的例子](../../../tools/kmodloader/replay.py) 送入旧记录器，
两个架构各有四例只在诊断顺序上不同：

* `modprobe -a beta zed` 应按主名先报 `missing2` 再报 `missing1`，旧版相反。
  同测倒序参数、别名次序与主名相反、下划线和数字的规范排序。
* `x → (a, unavailable2, b)`，`a → unavailable1`，`b → unavailable3`。
  `modprobe x`、`modprobe -a x z` 和仅含 `x` 的非编号清单应报 1、2、3，
  旧版为 2、3、1。只改成先进先出的依赖队列不足以恢复声明位置。

修复后两个架构各 7/7 逐字节相同，计入 `root-order` 和 `nested-order`。
只在发现缺边时遍历新增请求，复用执行顺序的主名比较，不在成功路径重走图。
另用 512 个三节点有向图 × 8 个根集合，逆序提交根，在每个节点的邻接表前后
各夹一个缺边标记，按独立的有界递归定义核对 4,096 次非递归输出。该定义
只核对每个节点第一次展开的次序；共享子树与跨批重试不重复报告同一条边，
这仍是 [ADR 0042](../../decisions/0042-native-kmodloader.md) 所列有意差异。

## 专属设备门禁

1. 独立可信恢复镜像、串口与原有配置备份就绪；验证 ROM 阶段、挂载前后、
   failsafe、普通 overlay、真实 extroot 和恢复中断。不得把普通路径切换等同
   于恢复了 ROM。所有设备操作需单独授权。
2. 核对本机 vermagic、签名/锁定策略和全部实际驱动；确认早期 GPIO/LED、
   MT76、WED、IEEE 802.11 热插拔、PPPoE、重连、模块安装更新和并发重复事件。
   检查真实 kmsg/守护日志、加载状态和服务可用性，避免远程卸掉管理通路。
3. 单独记录冷启动到可联网的分布、看门狗余量、CPU、可用内存、峰值、
   并发内核内存及实际 overlay 可用空间。没有从 qemu-user、TCG 计时或
   SquashFS 代理推算这些结论。
