# Dependency Elimination Ledger

基线由 main `545fb9ba` 和同一份公开 AX3000T v0.4.1 文件树组成；已合入
#32 的代码可用，但产品默认仍是 C。**Bypassed** 是启用后不再调用，
**Retained** 是仍需保留，**Removable** 只针对这个固定闭包，
**Removed** 必须从实际重打、解压核验的镜像消失，**Verified** 另要求相应
功能与恢复成立。这里的 Verified 只覆盖明确列出的离线层，不是设备验收。

| 路径/成本 | Rust + fallback | Rust-only candidate | 核验与限制 |
|---|---|---|---|
| C `/sbin/kmodloader`（20,545 B）和五个 alternatives | Bypassed；C 备份 Retained | 原始 ELF Removed，六条路径都保留 | 不是省掉六个文件或六次进程；比较原始 SHA、所有者、模式、链目标，G 运行 |
| C `/sbin/validate_data`（8,155 B）和 `libvalidate.so`（17,522 B） | Bypassed；CLI 备份和 DSO Retained | 已闭合集合内 Removable、Removed | #32 实现，不能重复记功。1 个直接 ELF 使用者就是该 CLI；扫描名字、`dt_parse`、软链及生命周期存档。未知插件需重新审查，Rust 不提供 C DSO ABI |
| `ubox` / `ubox-any` | Retained，同名升级，两个可执行文件仍由 ubox 拥有 | Retained，不是空包 | fstools、procd 直接依赖。保留 `/etc/modules.conf`、conffiles_static、配置、alternatives 优先级 100、pre-deinstall 与 post-upgrade。165 包不减 |
| `libubox.so.20260213` | 原生路径 Bypassed；库与回退依赖 Retained | ubox 直接包边 Removed，库 Retained | 50 个直接 ELF 消费者中只少两个；原有 34 个直接包声明。libubox **不是** ubox |
| `libuci.so.20250120`、`libubus.so.20251202` | Retained | ubox 的直接包边 Removed，库 Retained | 分别有 9/22 个直接 ELF 消费者、8/22 条原包依赖。保留 libc、ubus、ubusd；不能把仅靠传递依赖存在的包当作已删除 |
| 内核、procfs、配置和模块 | Retained | Retained | 没有改动签名、驱动、内核配置、模块自动加载机制或模块清单；55 个 .ko 和 251 行内建表保留 |
| Shell / ucode / IPC / 子进程 | Retained | Retained | 原来就是单个命令；正常路径新增/消除子进程都是 0。init、extroot、hotplug、PPP、S4、安装脚本及其他验证调用者仍在。未凭空计算 JSON、Shell 或 ubus 收益 |
| 冗余工作 | 重复内建表打开/映射、重复依赖展开、显示时重开文件 Bypassed | 相同 | 每次调用仍扫描平坦目录，读取实际插入镜像，不能按“消除全部扫描”统计。详见 [系统调用与突变](../../../tools/kmodloader/probes.py) |
| Rust 和静态代码 | 已有 owrt-uci、owrt-platform、rustix 1.1.6；无新增生产 crate、lock 或守护进程 | 相同 | system feature 原本已由平台选中；增量为业务代码与其实际被链接部分。两个 APK 各含同一份组合 ELF；包内硬链接、包间独立 inode、压缩块可去重。无跨进程注册表或常驻状态 |
| 新的冷路径 | Retained：两条选择器、备份、摘要、版本配对 | Removed / 不提供 | BusyBox ash、sha256sum、readlink、mktemp、cp、ln、mv、sync、rm、rmdir 仅在人工恢复时用。跨层复制或重激活需额外 overlay 空间 |
| 工具链 | 不进入镜像 | 不进入镜像 | Python 标准库、GNU 工具、SDK apk/fakeroot、QEMU、SquashFS、测试替身和计量器只用于离线构建 |
| 资源 | [实测](measurements.md) | [实测](measurements.md) | 至少报告处理器、内存、累计直接分配、包、ELF 和压缩镜像；未对设备能耗、总启动时间或写放大作正向声明 |

原始清点和每个直连使用者列于 [report.json 的 release_inputs](report.json)。
无回退根还逐个检查原 CLI/DSO 的 SHA 不以别名留存、安装数据库无旧 DSO、
解压后的入口和 selector 存在性。没有借此删除独立的 logd、logread、ubus、
libuci 或 libubox。fallback 的两个独立选择器有离线恢复证据；native-only 没有
等价本地 C 恢复路径，故**不能**标记为完成设备层 Verified，也不能用于现场。

## 已合入工作的使用边界

| 参考 | 这里采用的结论，不继承其性能数字 |
|---|---|
| #23、#24 | 看启动链、绝对代价与验证分母；测试脚本要求真正执行模块测试，不能把空过滤算通过 |
| #25、#26 | 复用只属于当前扫描的缓冲并测新增保留成本；分开报告离线/来宾/真实设备，不触碰现场验证工具 |
| #27、#28 | 沿实际消费者而非函数名计收益；比较完整命令，复查文件身份，不把映射字节当作实际读取或闪存收益 |
| #29、#30、#31 | 保留既有调用、所有权和单独进程；用对照与失败注入检查重复事件，不把“共用 ELF”偷换成“撤去隔离” |
| #32 | 直接启用 validation，复用 release 指纹、包重建、离线 downloader 拒绝、选择器、验证向量、测量与动态库闭包；**不**堆叠原实验包 |
| #33 | 同一 ELF 可有独立权限与恢复边界；复制后重新核对执行位，测单独 ELF 反事实 |
| #34 | 不抢 netifd 的无线配置或代管热插拔，保留 wifi config 在加载前、真实硬件出现后的事件顺序 |
