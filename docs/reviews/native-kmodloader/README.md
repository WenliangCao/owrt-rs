# Native module management · OpenWrt 25.12.6

**决策：保留默认 C。可选原生路径使用已有 UCI ELF、独立进程和 ubox 原有文件
所有权。** 不把管理内核的工作放进常驻服务。实验性 native-only 确实去掉两个
C 程序与 `libvalidate.so`，没有去掉 ubox 包、libubox 库、现有启动脚本或一个
正常运行的进程。它不是设备升级建议。

[决策与差异](../../decisions/0042-native-kmodloader.md) · [预先冻结的方法](PLAN.md) ·
[结果与代价](measurements.md) · [覆盖/验证账本](coverage.md) ·
[依赖消除账本](dependencies.md) · [完整机器结果](report.json)

## 入口与边界

```text
procd initd → /sbin/kmodloader /etc/modules-boot.d/   (overlay 之前)
libfstools → LD_LIBRARY_PATH + <overlay>/etc/modules-boot.d/
boot: wifi config → /sbin/kmodloader → uci_apply_defaults
apk: default_postinst → kmodloader  (有模块清单且不是离线根)
ppp.sh → modprobe -qa …             owrt-s4 → rmmod / insmod
/sbin/{insmod,rmmod,modprobe,lsmod,modinfo} → /sbin/kmodloader
```

1. [CLI](../../../components/uci/src/kmod/mod.rs) 保留六种入口和各自的返回值。
   已完成扫描的 loader 记录探测失败但仍返回成功；`modprobe` 返回 255。
   不将某个模块的故障回滚为卸载所有成功模块。
2. [文件](../../../components/uci/src/kmod/files.rs) 和
   [节读取器](../../../components/uci/src/kmod/elf.rs) 不执行外部程序、不映射
   可被截短的文件。先处理实际模块目录，再叠加 proc 和调用者所需的内建视图。
   [目录](../../../components/uci/src/kmod/catalog.rs) 只为有需要的命令保留描述。
3. [执行计划](../../../components/uci/src/kmod/plan.rs) 对待处理项排序、在本轮
   观察此前的成功、保留失败重试约束。缺边诊断另按主名与声明顺序输出，
   [两类反例](coverage.md#缺边诊断次序)约束其顺序。若驱动需要的参数来自另一个清单，不能
   为节省一次进程而把所有请求预先合成一批。只有
   [系统边界](../../../components/uci/src/kmod/system.rs) 提交镜像或卸载名字。

## 一次完整的离线核验

Linux CI / Oracle，使用仓库锁定的 Rust 1.100.1、huacnlee/cargo、AArch64 musl
标准库及已缓存的锁定 crates；不要设置 `CARGO_TARGET_DIR`。用完整 checkout，
或至少带 `545fb9bab4b39e5c90b9c37329215b68ca81a27f` 和仓库收据校验所需的
`9ff2a206506c60bf8e5749e17877baebe865a2df`。Python 3.11+、GNU make/tar、zstd、
GCC、readelf、SquashFS 4.6.1 及 QEMU user/system AArch64 10.0.13。
`LC_ALL=C`；输入和临时目录使用不含空格或 shell 特殊字符的绝对路径。

* 复用 [#32 的输入准备与解包](../native-validation/README.md#离线复现)。
  `INPUT/v041` 是公开的 v0.4.1 AX3000T 根（不是 OpenWrt 通用根），保留模式、
  链接，排除设备节点。`SOURCES` 包含 `ubox-2025.10.30~6f78fa49`、
  `libubox-2026.06.19~7dd12784` 和 `uci-2025.12.02~66127cd7` 的 tar.zst。
  复用的构建器对归档和发布路径全集核验 SHA-256。`SDK` 是同版 Filogic
  SDK 的 staging_dir；若工具独立存放，额外传 `--host /path/to/staging_dir/host`。
  `QEMU`、`SYSTEM` 分别为 qemu-aarch64 和 qemu-system-aarch64 的路径。
* `ARMSR` 目录的两个 [25.12.6 官方 ARM64 通用目标文件](https://downloads.openwrt.org/releases/25.12.6/targets/armsr/armv8/)
  是同一架构的**另一**内核和模块集合，验证前强制核对
  [固定摘要](../../../tools/kmodloader/guest.py)。不要拿 Filogic 模块换进来。
  若系统模拟器使用私有动态库，`KMOD_QEMU_LIB` 只传给该模拟器。
* `OUT` 为 checkout 和发布根以外的新目录。checkout 的父目录需是可写的
  非 tmpfs 目录，供 SDK apk 使用；不要并发复用固定的
  `/tmp/owrt-kmod-comparison-v1`。若它已存在，脚本会拒绝接管。
  不需要 root，不需要网络，不执行安装钩子，不挂载主机设备。

```sh
export LC_ALL=C
sh tools/kmodloader/check.sh "$SDK" "$QEMU"
make check-tools
python3 -B tools/kmodloader/verify.py \
  --root "$INPUT/v041" --sources "$SOURCES" --sdk "$SDK" --qemu "$QEMU" \
  --qemu-system "$SYSTEM" \
  --kernel "$ARMSR/openwrt-25.12.6-armsr-armv8-generic-kernel.bin" \
  --guest-root "$ARMSR/openwrt-25.12.6-armsr-armv8-rootfs.tar.gz" \
  --out "$OUT" --keep-fallback
```

最后一条命令构建全部对照，跑两种架构的差分、负例、系统调用清点、突变，
实装四组 APK 到离线根，核验压缩后文件及恢复路径，在隔离来宾中执行实际
内核操作，最后测量主机时间和直接分配。`report.json` 包含原始数据。
`--keep-fallback` 只留下本地的、**未签名**的回退候选 APK 对；不提交
二进制、机密、SDK、用户配置或固件。不把这些包当作可刷写镜像。
测试用 C/Rust 记录器只在临时副本内替换系统边界，生产没有测试环境开关。
不要在主机直接执行这些内核命令或来宾 PID 1 脚本。

## 构建、启用和恢复的三个不同阶段

* 开发包：`CONFIG_OWRT_UCI_KMODLOADER=y` 把六个名字安装到
  `/usr/libexec/owrt-uci/`，`CONFIG_OWRT_UCI_VALIDATION=y` 独立控制验证入口。
  不去覆盖 `/sbin`，不改变早期启动。以开发包验证真实加载仍需设备授权。
* 镜像实验：[构建器](../../../packaging/kmodloader/ubox_profile.py) 的
  `fallback` 使用来自同一构建的版本匹配 APK 对；用 [离线装配](../../../tools/kmodloader/profiles.py)
  使 `ubox` 自己提供真实的 `/sbin/kmodloader`，不是启动后的 bind mount。
  控制包锁定 ubox 版本，不要混装 #32 的实验 APK。两个包都携带 ELF，
  代价见[测量](measurements.md)。`native-only` 和 `standalone` 只做对照。
* 普通根可用并已获准维护时，先停止并发包变更，确保已有外部恢复方式。
  `owrt-select-kmodloader stock` 和 `owrt-select-validation stock` 分别切回
  经校验的备份；`native` 需要仍为匹配摘要的原生 UCI。选择器拒绝未知
  内容和符号链接，原子改名，不触发模块动作、重启或服务重载。必须在
  通用 `owrt-recover-c` **之前**处理这两个入口。它们不是双文件事务；
  若中断，逐项核对摘要和执行权限，重做失败的一项。不会改动已加载的模块。
* **overlay 不等于 ROM。** 在可见根切回 C 不会替换挂载前运行的加载器；
  这也是保留旧 ROM/可信恢复镜像及串口通路的原因。设备合入前按
  [恢复手册](../../RUNBOOK_AX3000T_RECOVERY.md) 另行验证；本 PR 不给出
  自动部署、刷写、重启或卸载驱动脚本。

### 补充复核：仅在隔离的 RAM 来宾中恢复

此项单独完成，不计入 `verify.py` 的三组模块命令对照。复现时取
`fallback` 的解压根，保留权限及硬链接，制成独立的 newc initramfs。
在与 [guest.py](../../../tools/kmodloader/guest.py) 相同的无盘、无网来宾里
改用一次性测试 PID 1，挂载 proc，核对两个 SHA 清单和入口 inode。
逐个选择两个入口的 stock → native → stock，每步核对目标摘要且另一个
入口不变。最后执行原版通用恢复，与 `stock.sha256` 对应的 13 个备份
逐一比对，并要求两个选择器都拒绝再选 native。此次 13/13 字节相同，
恢复后的 `lsmod`（空表）和 `validate_data bool 1` 均成功。来宾随即断电；
没有运行真实 preinit 或重启恢复后的完整系统，不能替代设备验收。
