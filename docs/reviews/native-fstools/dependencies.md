# 依赖消除账本：改变的是两个入口，不是整套存储栈

[结论与资源](README.md) · [各包的原始收据](evidence.json) · [复现](reproduce.md) · [镜像选择](../../../packaging/fstools/README.md)

口径为固定的 AX3000T v0.4.1 原始树，不叠加其他未激活 PR。**Bypassed** 指启用路径
绕开；**Retained** 指仍需保留；**Removable** 只在已检查的消费者集合内可删；
**Removed** 指确实从候选镜像消失；**Verified** 只限下列已经执行的检查，
不表示通过硬件验证。一个对象可以同时属于多项。

## 谁还在调用

原版 165 包。先用 [`reference`](../../../tools/validation/images.py) 核对整棵树的
路径、模式和内容摘要，导出 APK 的命令也做此检查。对副本只增加一个未知文件的
负对照，命令拒绝且没有创建输出。[`closure`](../../../packaging/fstools/fstools_profile.py)
扫描 173 个 ELF 的动态依赖，包含救援副本；检查整个目录内库名、若干敏感函数名和
链接。额外可在[相同环境](reproduce.md)中独立运行：

```sh
python3 -B tools/fstools/linkage.py
sh tools/cargo.sh tree --offline --locked --manifest-path components/fstools/Cargo.toml --target aarch64-unknown-linux-musl
```

[linkage.py](../../../tools/fstools/linkage.py) 从库本身读取除初始化、终结函数外
33 个全局定义，再独立查未定义导入和 NUL 定界的符号名。两个方法都只命中以下两处：

* `/sbin/mount_root`：`fs_state_set`、`get_var_from_file`、`jffs2_switch`、
  `mount_extroot`、`mount_overlay`、`mount_snapshot`、`ramoverlay`、`volume_find`。
* `/sbin/factoryreset`：`find_filesystem`、`find_mount_point`、`fs_state_set`、
  `overlay_delete`、`volume_find`。两个兼容名字是符号链接，不另算两个 ELF。

另外 11 个 ELF 含 `dlopen` 或 `dlsym` 名字，包括动态加载器本身、rpcd 插件、
libucode、pppd 等；未发现对该 DSO 的字面引用。非可执行的命中为包数据库、清单、
`lib/upgrade/emmc.sh` 注释。按名字拼接、磁盘外的调用者、未来安装和用户自定义
overlay 不在静态结论内。上游可选包及其辅助库的边界见[逐函数处置](coverage.md)。

## 保留与消除

|对象|状态与证据|
|---|---|
|C mount_root、factoryreset 和 libfstools 实现|**Bypassed** 于原生入口；**Retained** 于 fallback 镜像中的隔离旧命令和原路径 DSO。**Removable / Removed** 于 native-only 固定树。**Verified**：全树无这三件旧载荷摘要、独立解压校验、无 DSO 的两次真实挂载与恢复归档、另建离线回滚树恢复五条原路径；不是对任意第三方 ABI 的承诺。|
|`fstools` 包、`fstools-any` provider、旧别名|**Retained / Verified**。`base-files` 直接依赖包名；继续提供两个正式路径和两个相对符号链接。APK 清单、依赖、所有权、原有的两份生命周期脚本及其他包脚本逐一复核，不是用 `--force-broken-world` 拆包。没有移除任何整包。|
|`libc.so`、`libgcc_s.so.1`、`libubox.so.20260213`|**Bypassed** 于静态 Rust applet 的运行时加载。**Retained**：排除旧 applet 和 DSO 后仍分别有 103、101、47 个直接依赖 ELF。Rust 仍静态携带 std、musl 等，绝非“无 C 代码”。|
|`ubi-utils`、`ubox`、原启动和升级栈|原 D: `libc ubi-utils ubox` 和组件分工 **Retained**。内核仍负责 SPI NAND、坏块和 UBI、日志、文件系统、OverlayFS、页缓存、日志重放与 mount 语义。`mtd`、`ubi*`、sysupgrade、preinit、按键、rpcd、firstboot 不是本变更的替换对象。|
|block、blockd、snapshot、restorecon|主树不因此减包。可选 helper 边界 **Retained**，使用原 block 解释 fstab，外部 overlay 和直接根为独立结果。可选消费者和不支持的 raw 平台选择保留旧库的兼容镜像，不能由此断言它们支持 native-only。|
|Shell / ucode / IPC|现有脚本入口与顺序 **Retained**；本固件内部卷普通路径没有额外服务、长期进程、IPC、JSON 或 UCI 往返，不声称每次启动都省掉外部进程。可选 block、kmodloader、restorecon 直接按 argv 启动，环境限定在子进程；无新解释器。已装目标无 block，此分支收益不计入日常启动。|
|重复处理|**Bypassed**：通过实际只读根限制后端搜索，不执行全部候选驱动的轮询；按一次调用解析 cmdline，使用固定布局与有界探测，避免动态驱动注册、glob 和拼接递归删除路径。无跨启动缓存；mount 拓扑有变化、清除前或确认身份时主动重读，避免拿早先的快照当授权。代价是多次挂载记录读取、状态同步、预检和复核，见实测。|
|Rust 依赖和权限|新增 `owrt-fstools`、复用 `owrt-platform` 和 rustix 1.1.6；目标普通依赖还含 bitflags 2.13.2、linux-raw-sys 0.12.1。锁文件中的其他目标项不等于已链接。平台只新增两个调用边界，无常驻状态，不把存储写权限给 PID 1、UCI 或 RPC 守护进程。|
|构建与验证|新增 ARM64 系统模拟器、Linux 虚拟内核及模块、镜像工具和一次性测试盘，均非固件运行依赖。SDK ABI 检查、用户态测试、系统 VM、实际硬件是四层不同证据。|

## 为什么不直接合入 UCI

共享代码、装入同一 ELF、并为同一进程是三个决策。两个存储入口互相需要发现、挂载、
身份和抹除请求的两半；同包的两个硬链接无跨包升级窗口。共享 UCI 的试验则保持**两个包
各自拥有一份相同 ELF**，既不使 UCI 成为早期启动前置条件，也不使 UCI 失效时阻断恢复。
SDK SquashFS 能去重相同内容，但单独更新其中一包会失去去重，两个未压缩文件和两份
APK 并没有省掉。匹配试验的独立 UCI 为 491,680 B，存储为 508,048 B，共 999,728 B；
两份各 643,232 B 的共享版合计 1,286,464 B，反而多 286,736 B。

该试验只验证同工具链压缩收益、真实挂载、重置、升级归档和一次 UCI 查询，不具备跨版本
升级矩阵、回滚、与其他 UCI 特性共存或破损 UCI 救援的保证。本次不发布共享版，不合并
进程，不向其他组件重复计入相同的 std、musl 或 UCI 去重收益。完整数字见[资源表](README.md)。
