# 在隔离 Linux CI 复现 fstools

[返回结果](README.md) · [方法冻结](protocol.md) · [覆盖账本](coverage.md)

**不要在路由器上运行。** 这是交叉编译和一次性 VM 驱动，不是开机脚本包或现场
恢复命令。不要单独运行 `guest-*.sh`、目标 applet 或计量器。只允许在无敏感资料的
非 root、x86-64 Linux CI 独立 checkout 上操作。驱动不需要宿主 mount、loop、
虚拟化特权、设备透传、联网或安装软件。给临时目录和缓存预留数 GiB，目录名不要有
空格、逗号或 shell 元字符。无需修改仓库正式构建、发布或预设镜像。

## 输入

以下均是可公开复核的材料，不接现场备份、日志、配置或闪存转储。先备齐后关闭下载。

* Linux x86-64、Python 3.12、GNU tar/zstd、make、dpkg-deb、readelf、sh、bash、
  `flock`（仅在多个任务共用机器时用）、执行所需的动态库。Rust 1.100.1
  （20ddd0171）、rustfmt/Clippy 和 `aarch64-unknown-linux-musl` std；
  `cargo -V` 为 huacnlee/cargo 0.103.0-1、1.102.0 d69fa5ba0。可信离线缓存
  需包括锁定依赖、为私有 UCI 试验重新解析锁的索引；不设置 CARGO_TARGET_DIR、
  CARGO_ENCODED_RUSTFLAGS，不清共享缓存。使用新检出，不使用本机已改动的组件。
* `SDK` 指向 [25.12.6 Filogic SDK](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/openwrt-sdk-25.12.6-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64.tar.zst)
  的 `staging_dir`（[清单](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/sha256sums)，
  归档 SHA-256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`），
  保留 host 整个启动器和库树。交叉 GCC 14.3.0、SDK apk-tools 3.0.5、
  mksquashfs4 / unsquashfs4 4.7.4。私有小 ROM 单独使用 `SQFS` 指向
  Debian mksquashfs 4.6.1；`SQFSLIB` 为其库目录。计价只用 SDK。
* `V041` 是[本仓库 v0.4.1 AX3000T 固件](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin)，
  不是 OpenWrt 官方同名文件。`VERSIONS` 是只读目录，含
  [fstools-2026.05.23~16718b6e.tar.zst](https://sources.openwrt.org/fstools-2026.05.23~16718b6e.tar.zst)
  和 [libubox-2026.06.19~7dd12784.tar.zst](https://sources.openwrt.org/libubox-2026.06.19~7dd12784.tar.zst)。
  [build.py](../../../tools/fstools/build.py) 在解包前校验两份哈希。
* `QEMU` 和 `FSTOOLS_SYSTEM` 分别指向 Debian qemu-aarch64 和
  qemu-system-aarch64 10.0.13（1:10.0.13+ds-0+deb13u1）。非系统目录时可设置
  `FSTOOLS_SYSTEM_LIB` 单独传递给全系统模拟器。
  `FSTOOLS_ARMSR_ROOT` 指向 [25.12.6 armsr/armv8 rootfs](https://downloads.openwrt.org/releases/25.12.6/targets/armsr/armv8/openwrt-25.12.6-armsr-armv8-rootfs.tar.gz)
  SHA-256 `8fcb00eb886d9add37e111a4ec43d47d57aa74742281c6a8f348a7a7ec37edb7`，
  只给额外的块设备场景提供虚机内的 mke2fs、mkfs.f2fs 和 DSO 来显式预置测试数据。
* `KINPUT` 放下列 5 个文件。Debian 包来自 [linux-signed-arm64](https://deb.debian.org/debian/pool/main/l/linux-signed-arm64/)
  下的内核镜像和 [linux](https://deb.debian.org/debian/pool/main/l/linux/) 下的
  headers、kbuild。镜像仓轮换时按版本查 [Debian Snapshot](https://snapshot.debian.org/)；
  用 Debian 签名归档元数据核验。驱动源码取
  [Linux v6.12.117 原版 block2mtd.c](https://raw.githubusercontent.com/gregkh/linux/v6.12.117/drivers/mtd/devices/block2mtd.c)。
  [prepare_guest.py](../../../tools/fstools/prepare_guest.py) 列出并校验每个文件的
  SHA-256；只提取，不向宿主装包、编译运行中的内核或加载任何模块。

```text
linux-image-6.12.117+deb13-arm64_6.12.117-1_arm64.deb
linux-headers-6.12.117+deb13-arm64_6.12.117-1_arm64.deb
linux-headers-6.12.117+deb13-common_6.12.117-1_all.deb
linux-kbuild-6.12.117+deb13_6.12.117-1_amd64.deb
block2mtd.c
```

OpenWrt armsr 6.12.112 的已得启动输入不足以组成所需 UBI/UBIFS/MTD 实验栈，
故使用 Debian ARM64 6.12.117 和该版本自己的模块 ABI。这里验证的是同一 OpenWrt
入口在实际 Linux 虚拟挂载栈上的行为，不是目标 6.12.112 的真实 NAND 驱动或启动链。

## 一次准备与单命令运行

上述变量用绝对路径；`WORK` 为仓库和输入树之外的新空目录。下面在仓库根执行。
设备节点不从原镜像解到宿主。若多个任务共机，可把 `FSTOOLS_LOCK` 设成大家约定
的同一普通文件，驱动按重编、每份压缩、每台 VM 各自取得和释放，不在外层再持同一把锁。
默认串行；独占机器可选 `FSTOOLS_PAIRED=1`，把功能与中断两组并行（最多两个
相互独立、只做正确性验证的 VM，共享读锁）。每个并行进程每第三次先等已有读锁
释放，给等候中的独占任务留出空档；计时及重编仍互斥。

```sh
set -eu
export CI=true CARGO_NET_OFFLINE=true PYTHONDONTWRITEBYTECODE=1
export QEMU FSTOOLS_SYSTEM SQFS SQFSLIB VERSIONS FSTOOLS_ARMSR_ROOT
export STAGING_DIR_HOST="$SDK/host"
export CC_arm="$SDK/toolchain-aarch64_cortex-a53_gcc-14.3.0_musl/bin/aarch64-openwrt-linux-musl-gcc"
export STOCK_ROOT="$WORK/v041" FSTOOLS_DEB="$WORK/kernel"
export FSTOOLS_BLOCK2MTD="$FSTOOLS_DEB/block2mtd.ko"
export TMPDIR="$WORK/tmp"
mkdir "$TMPDIR"
cargo -V | grep huacnlee/cargo
echo "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  $V041" | sha256sum -c -
tar -xOf "$V041" sysupgrade-xiaomi_mi-router-ax3000t/root > "$WORK/v041.sq"
"$STAGING_DIR_HOST/bin/unsquashfs4" -strict-errors -processors 1 -d "$STOCK_ROOT" -excludes "$WORK/v041.sq" dev/console
python3 tools/fstools/prepare_guest.py "$KINPUT" "$FSTOOLS_DEB" "$CC_arm"
sh tools/fstools/check.sh "$WORK/report"
```

`check.sh` 输出目录必须事先不存在。分步日志名和 release 文件列表分别见
[入口](../../../tools/fstools/check.sh)与[构建器](../../../tools/fstools/build.py)。
如任一步失败即停止，保留失败日志，重新运行时另用空报告目录。
已提交收据仅含公开夹具的断言、数值和输入摘要；不提交内核、模块、镜像、APK、
私有路径或设备数据。只用已提交结果离线核算，不做任何交叉编译或启动：

```sh
python3 -B tools/fstools/results.py docs/reviews/native-fstools/evidence.json
```

## 可检验的隔离与复现边界

* SDK 压缩统一 root-owned、XZ 256 KiB、preset 9、extreme、lc/lp/pb=0/2/2、
  无 xattr、时间 0、单线程、不补尾。输入按路径、权限、内容和链接重算
  `62e05454dcd857f59dbeccb9362f3589a3a88921b40800741aa73b362658d7ee`，
  用第二份基线核对二进制完全相等。离线临时根通过空仓库、禁联网和缓存、
  禁执行钩子、本地文件和假 wget 拦截；校验每个钩子、包归属、其他路径及重解压后的
  文件内容、硬链接、别名和模式。
* `guest.py` 只构造临时普通文件盘，TCG 单 Cortex-A53、192 MiB、无网络、
  无监视器、无宿主目录或宿主设备。vda 为 64 MiB 擦除态，额外 JFFS2 场景
  使用第二块 8 MiB vdb。独立 GPT 实验例外：只在新建稀疏普通文件内给出 192 MiB
  的分区布局；所有挂载、格式化和重置均在虚机内部。initramfs 只从已知输入生成 newc。6.12.117 内核
  SHA-256 `0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65`。
  模块含随机构建目录；只去调试段和 GNU build-id 后的 18,472 B
  `block2mtd.ko` 校验值为
  `fa5b22e3ca1a2ad3f2a8d03e7f32a49d6448abbf1be90b3768b6bbd9e2528223`。
* 只有 guest PID 1 且存在专用标志、测试内核参数、预期磁盘容量时才执行挂载。
  128 KiB 虚拟擦除块上由内核及 stock ubi-utils 生成 rootfs 和 rootfs_data。
  SDK 镜像只在传给虚拟卷时补到 4 KiB，计价及摘要始终用原始未补尾版本。
  在叠加 ubiblock 前，先逐字节比对虚拟 UBI 字符设备和 ROM，这会预热页缓存。
  未声称是冷 NAND 读延时。SDK 另以 `-fsyntax-only` 校验两个 ioctl 编号、参数大小和结构体偏移。每次启动超时 90 秒；卡住、未命中指定停车点、
  任何预置断言失败、错误重启或意外退出都算失败。
* 真实计时用同一 ROM、同一组经初装和暖启预置的盘快照；不同命令不会在真实
  用户数据或宿主文件系统上执行。形式模型不代替这些执行。运行时间、匿名内存、
  首次生成的文件系统 UUID 和虚拟内核调度不应逐字重复；复算所有配对和门槛。

## 旧版本与首批成本复核

[另存的诊断样本](diagnostics.json) 不替换主结果，也不改变门槛。
有主报告时可从这里开始，只在同样的离线交叉编译环境中重放：

```sh
python3 -B tools/fstools/order.py "$WORK/report/release" > "$WORK/order.log"
python3 -B tools/fstools/order.py "$WORK/report/release" --as-installed > "$WORK/as-installed.log"
python3 -B tools/fstools/results.py docs/reviews/native-fstools/evidence.json docs/reviews/native-fstools/diagnostics.json
```

[首次执行诊断](../../../tools/fstools/order.py) 在
[固定方法](https://github.com/WenliangCao/owrt-rs/commit/cfcb1642bd82fcf825ac31392c0ac40f8b6a3a5e)
之后只更改临时测量根的来宾入口，不改变任何 ELF。默认使用独立 inode，
补充的 [--as-installed](https://github.com/WenliangCao/owrt-rs/commit/8b8e2414f7ad17a4bb9f087743d1dc8695e3ef58)
与最终主试验一样，对同一 ELF 的两入口使用硬链接，以 SDK 重解压核对 C、Rust
和计量版的实际布局。两组各 1 次准备与 5 对启动，不并行计时。最后一条命令
无需工具链或 VM，会另核对前版计时、两组共 10 对诊断的每批次数、二进制和
重算结果。收据只能检查内部一致性；重放才是独立的实证。

* 在独立 checkout 取
  [前一候选 bfee824](https://github.com/WenliangCao/owrt-rs/commit/bfee8240bbaadec5e0156e9893b3d4b1afbaabbe)，
  用相同的 `sh tools/fstools/check.sh "$WORK/before"` 可重测前版 5 组；
  该版主验证是 150 次启动，不含后加的三个无驱动相关用例。
  以当前 checkout 的 `python3 -B tools/fstools/guest.py "$WORK/before/release/fstools-rs"`
  在一次性虚机上充当前版负对照：first 通过，warm 应出现
  `FS:FAIL:unexpected-stdin-consumption` 并非零退出。它不计入主验证。
* 中间试验只为定位分配，不是可用候选。要单独复查，从当前版本的另一隔离
  checkout 开始，保持其他源文件，用前版 `boot.rs`、去掉 `reset.rs` 新增的两行
  `boot::require_overlay()?;` 和 `discover.rs` 中只为该检查增加的
  `needs_initialization` 方法。运行 `python3 -B tools/fstools/build.py "$WORK/trial"`，
  再用 `python3 -B tools/fstools/cost.py "$WORK/trial" --counters-only`；
  同样的第二条命令把输入换成 `"$WORK/before/release"` 可对照前版另测值。
  两次各 8 次启动，包括准备和仪表测试。**不要**用中间试验包替代正式实现，
  不把其缺少的检查当作性能收益。
