# MT7981 PPE：显式选择的 ARM64 内核实现

**默认仍是 C，不是可装载的替换包。** 这是接入 Linux 内建
`mtk_eth` 的候选。源码、接口、已知差异和验证边界分别见
[决策](../../../docs/decisions/0106-ppe-flow-ownership.md)、
[实验](../../../docs/reviews/ppe/README.md)、
[同板门槛](../../../docs/reviews/ppe/qualification.md)。
不改默认镜像、工作流、现有设备树、WED 或队列容量。不要将测试模块装进主机或路由器。

## 构建边界

仅在 CI/Oracle 上，使用项目 [Rust 指南](../../../docs/RUST_GUIDELINES.md)
要求的 `huacnlee/cargo` 和 rustc 1.100.1，官方带校验的
`aarch64-unknown-none-softfloat` 目标（不使用用户态 musl ABI 编译驱动）。
GCC 14.3.0、ARM64 LE、6.12.112、OpenWrt 25.12.6 Filogic。未验证的
CFI、shadow call stack、BTI、指针认证组合直接拒绝。Linux 6.12 的
`CONFIG_RUST`、bindgen、用户态堆、标准库和另一个模块加载器均不需要。
Kbuild 强制审计核心的未解析符号；tests/objects.sh 复查复合对象及 FP/SIMD。

## 成对的 OpenWrt 源码树（首选，原 WED）

正式 ImageBuilder 使用固定内核；传入 `OWRT_PPE=rust` 不会使它重编。
这里仅生成两个独立的研究构建树，限原厂分区 + AN8855 的 AX3000T。
需 Linux 主机满足 OpenWrt 的普通 defconfig 前置条件。用以下入口，
不要在产品树或已构建目录内切换。输出路径必须不存在且不含空格。

```sh
P="$PWD/packaging/kernel/ppe"
src=/inputs/openwrt-981c978e.tar.gz
work=$(mktemp -d)
"$P/openwrt/prepare.sh" "$src" "$work/A" c
"$P/openwrt/prepare.sh" "$src" "$work/B" rust
cmp "$work/A/.config" "$work/B/.config"
(cd "$work/B/target/linux/mediatek/owrt-ppe" && sha256sum --strict -c MANIFEST)
# 在同一台已准备好源码构建依赖的 CI 主机上，以树内 make-ax3000t 代替 make：
# "$work/B/make-ax3000t" -j2 target/linux/prepare V=s
# "$work/B/make-ax3000t" -j2 target/linux/compile V=s
# 单独复验回退，不复用 B 的 build_dir、模块、包目录或 ABI。
"$P/openwrt/prepare.sh" "$src" "$work/rollback" c
cmp "$work/A/.config" "$work/rollback/.config"
test ! -e "$work/rollback/target/linux/mediatek/owrt-ppe"
cmp "$work/A/target/linux/mediatek/Makefile" "$work/rollback/target/linux/mediatek/Makefile"
```

两侧共同采用 [AX3000T 选择](openwrt/ax3000t.config)、仓库现用的 mt76 910
补丁、外置 mt7915e 的 Kconfig 依赖和设备树两项变更。只有 B 在标准 Linux 补丁后自动 stage、在各次
Kbuild 中选择 Rust，并将输入清单纳入内核包依赖版本。不能跨树混装 kmod。
树内入口会隔离 SDK 环境变量；首次 defconfig 后逐项核实卸载与无线依赖。
两树都打开 OpenWrt 的可复现调试信息并把 C 的路径映射同步给汇编器，保留
DWARF 和原生 GNU Build ID。调试源码时按构建目录映射到本地工作副本。
[构建证据、剩余交付关卡和恢复](../../../docs/reviews/ppe/release.md)。

### 离线复验：完整 Image、内核 FIT 与配套 kmod

只在全新目录运行 [openwrt-build.sh](tests/openwrt-build.sh)，不在上面的
A/B 源码目录里重跑。此入口直接调用同一个 `prepare.sh`。准备：

- 同一台 x86-64 Linux 构建机的可丢弃 [Filogic SDK](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/)
  副本，按官方清单核对 SHA256；另备官方 25.12.6 和仓库 v0.4.1
  的原厂布局 AX3000T sysupgrade 作为只读对照。校验值见脚本和[基线](../../../docs/reviews/ppe/README.md)。
- 将 [OpenWrt 981c978e](https://codeload.github.com/openwrt/openwrt/tar.gz/981c978eff636fc7d81f0ed17b00e2a6317c949a)
  存成 `openwrt-981c978e.tar.gz`。同目录准备内核模式所需的
  Linux、backports、mt76、libnl-tiny 和两份 broadcom-wl 源归档；文件名与
  SHA256 见脚本的 `archives`。
  后两份是上游 mac80211 的下载前置条件，不选装 Broadcom 驱动。
- 普通 OpenWrt 构建依赖，另需 GNU binutils、Python 3.10+、dtc、
  fdtget、dumpimage、unsquashfs、xz、zstd。保留 SDK 的 staging_dir 相对布局。
  若软浮点目标独立解包，设置同版本的 `PPE_SYSROOT`。每臂预留 ≥4 GiB
  可用空间，并为链接另留内存，资源紧张可用 `JOBS=1`。

```sh
export SDK=/inputs/filogic-sdk-private
export PPE_IMAGE=/inputs/openwrt-25.12.6-ax3000t-sysupgrade.bin
export PPE_V_IMAGE=/inputs/v0.4.1-ax3000t-sysupgrade.bin
P="$PWD/packaging/kernel/ppe"
work=$(mktemp -d)
set -eu
for arm in c rust; do
    "$P/tests/openwrt-build.sh" /inputs "$work/$arm" "$arm"
    # 下列检查可对保留的完整源码树单独复跑，不需要重编。
    python3 -B "$P/tests/openwrt-check.py" "$work/$arm" "$arm" > "$work/$arm.check"
    grep -x "PPE-OPENWRT-PASS $arm" "$work/$arm.check"
    grep -E '^(\.config(\.set)? |Linux \.config |built\.dtb |apk_metadata |modules=)' \
        "$work/$arm.check" > "$work/$arm.common"
done
cmp "$work/c.common" "$work/rust.common"
test "$(awk '/^kernel=/{print $1}' "$work/c.check")" != \
     "$(awk '/^kernel=/{print $1}' "$work/rust.check")"
```

两边均须出现 `PPE-OPENWRT-PASS`。比较三份配置、DTB、APK 元数据和两套
模块集合的摘要；内核包版本必须不同。先逐包验证版本，再对元数据中的内核
版本归一、去掉包自身散列，保留全部载荷散列。工具只核对源码、符号、打包输入、APK 元数据
与公开镜像，不安装 APK，也不更改签名策略。此处未组装用户态、工厂
initramfs、根文件系统或完整 sysupgrade。不得跨树混装或热切换。

### 独立配套包与跨目录复建

`--firmware` 不是驱动模式，不编译内核。除 OpenWrt 归档外只需另备
[linux-firmware-20260221.tar.xz](https://cdn.kernel.org/pub/linux/kernel/firmware/linux-firmware-20260221.tar.xz)
（约 583 MiB，解包约 1,762 MiB），用独立源码目录调用上游配方。两个内核
模式均不解包该归档。WO 与 EIP197 是既有固件，不是从固件内部源码重编。

```sh
"$P/tests/openwrt-build.sh" /inputs "$work/fw" --firmware
"$P/tests/openwrt-build.sh" /inputs "$work/second-fw" --firmware
diff -qr "$work/fw/bin" "$work/second-fw/bin"

# 在上面的 c、rust 首轮目录之外，为每臂再建一棵不同路径长度的新树。
kd=build_dir/target-aarch64_cortex-a53_musl/linux-mediatek_filogic
for arm in c rust; do
    a="$work/$arm"
    b="$work/longer-path-$arm"
    "$P/tests/openwrt-build.sh" /inputs "$b" "$arm"
    cmp "$a/$kd/xiaomi_mi-router-ax3000t-kernel.bin" "$b/$kd/xiaomi_mi-router-ax3000t-kernel.bin"
    cmp "$a/.config" "$b/.config"
    cmp "$a/$kd/image-mt7981b-xiaomi-mi-router-ax3000t.dtb" "$b/$kd/image-mt7981b-xiaomi-mi-router-ax3000t.dtb"
    for f in .config .config.set .vermagic arch/arm64/boot/Image vmlinux \
             arch/arm64/kernel/vdso/vdso.so.dbg System.map Module.symvers; do
        cmp "$a/$kd/linux-6.12.112/$f" "$b/$kd/linux-6.12.112/$f"
    done
    diff -qr "$a/bin" "$b/bin"
done
```

同臂跨目录要比较未改写的完整文件，不用上一节的归一化元数据代替。
若磁盘不足，先保存第一个目录的文件摘要，随后在新目录按相对路径逐项校验。

## 仅做 Linux 对象实验的手工入口

在**全新且可丢弃**的 OpenWrt 工作树 `target/linux/prepare` 完成后，
首次编译前，令 `K` 指向实际 Linux 源码目录：

```sh
P="$PWD/packaging/kernel/ppe"
sh tools/toolchain_identity.sh
"$P/stage.sh" "$K"
make -C "$K" ARCH=arm64 CROSS_COMPILE="$CROSS_COMPILE" OWRT_PPE=rust Image
```

OpenWrt 顶层后续重建必须同样显式传入 `OWRT_PPE=rust`；选择器为空或
`c` 时链接原始三对象。在不同的树、相同的配置下做 C 对照；同一批不要
混用生成物，重新 prepare 后重新 stage。若已有独立 WED 变体，**先**应用
[#84](https://github.com/WenliangCao/owrt-rs/pull/84)
`856e95dea629f2be720e46fd08db15ccdbd59032`，再 stage PPE；其
`include/linux/soc/mediatek` 与驱动必须配套。上游/补丁哈希不符或二次
stage 时停止，不能手工删除校验。恢复用已验证的对应 C 镜像，不热切换
DMA、模块或内核。此处没有写设备或发布命令。

## 一条命令复验

准备已解包的官方 SDK；保留原始各目录相对位置（SDK 的 fixdep、modpost
用到 `staging_dir/host`）。主机还需 GNU make、patch、xz、tar、Python 3、
cpio、dtc 的 fdtget/fdtput、QEMU system ARM64（验证用 10.0.13）。
工具和输入只从调用环境读取，无网络、无 sudo。构建脚本不部署进路由器。

```sh
export STAGING_DIR="$SDK/staging_dir"
export CROSS_COMPILE="$(echo "$STAGING_DIR"/toolchain-*)/bin/aarch64-openwrt-linux-musl-"
export PPE_LINUX="$(echo "$SDK"/build_dir/target-*/linux-mediatek_filogic/linux-6.12.112)"
export PPE_IMAGE=/inputs/openwrt-25.12.6-ax3000t-sysupgrade.bin
# 若 softfloat 不在 rustc 的原始 sysroot，仅指向独立且同版本的官方 rust-std 前缀：
# export PPE_SYSROOT=/inputs/softfloat
packaging/kernel/ppe/tests/check.sh /inputs/linux-6.12.112.tar.xz /inputs/openwrt-981c978e.tar.gz
```

若有上游已经 prepare 的原始内核源码，直接执行
`tests/objects.sh "$K"` 和 `tests/linux/run.sh "$K"`。后者从原 C 和
Rust 源码自行构建同一独立测试模块，在无磁盘、无网卡的 virt 来宾用真实
AX3000T 发布内核运行；不是给主机执行的 `insmod`。可再将 `PPE_IMAGE`
改为仓库 v0.4.1 对照。要核对 WED 组合，给 `tests/objects.sh` 和
`tests/linux/run.sh` 分别传入
#84 已安装、PPE 尚未 stage 的全新树，并设置相应的 `PPE_LINUX`。
普通 PR host-tests 不运行这些内核测试。

双核模式还会校验并从相同内核源码暂取 nf_flow_table_offload.c 中的
直接设备绑定和规则生成/分派函数，测试两张注册设备的双向 Flower。
因此 tests/linux/run.sh 的输入必须含 net/netfilter/nf_flow_table_offload.c，
旧的最小子集请用本版 tests/reference.sh 在新目录重建。实际判断取决于
PPE-LAB-PASS 和 PPE-LAB nf-bidirectional=40 nf-foe=80 nf-rejected=26。
该源文件不会被安装到候选，也不会进入性能筛查。

## 内建 Image 和直接调用

可另外运行（还需要 flex、bison、bc、OpenSSL 开发头和库，以及约 3 GiB
独立可执行临时目录；JOBS 默认 3）：

```sh
packaging/kernel/ppe/tests/linux/full.sh /inputs/linux-6.12.112.tar.xz /inputs/openwrt-981c978e.tar.gz
```

该命令从校验过的上游归档还原所有相关 overlay 和 637 个补丁，以官方 SDK
配置做 olddefconfig，拒绝 rustc 探测项之外的配置漂移。先构建两种实际的
内建内核，检查符号，分别启动及运行外部差分模块。随后在**临时副本**单独
增加只供 QEMU 使用的 [late initcall](tests/linux/direct.c)，重新构建、启动两次，
直接调用两侧内建驱动。后两种镜像有测试代码，不能做大小对照或用于发布。
四次都必须正常卸载、关机，最终标志 PPE-IMAGE-PAIR-PASS。
没有生成 sysupgrade、签名、模块集合、根文件系统或物理设备启动证据。

## 只在单核虚机筛查指令工作量

这是独立的性能反例测试，不会代替双核差分或真机实验。沿用上面的
SDK、PPE_IMAGE 和未 stage 的原版 K，在仓库顶层执行：

```sh
P="$PWD/packaging/kernel/ppe"
"$P/tests/linux/profile.sh" "$K"
old=$(mktemp -d)
git archive c398c97ff2f59a3c06861041aadac39824a1d6c7 packaging/kernel/ppe | tar xf - -C "$old"
cp -r "$P/tests/linux/." "$old/packaging/kernel/ppe/tests/linux/"
"$old/packaging/kernel/ppe/tests/linux/profile.sh" "$K"
```

两次使用同版测试，但生产代码分别来自当前树和 c398c97f。仅认可输出
PPE-LAB-SCREEN-PASS 且包含 13 × 8 个完整配对的数据；保留控制噪声
超标的组，不补跑到达标。详见[结果和限制](../../../docs/reviews/ppe/README.md)。

## 仅供离线 QEMU 的内存、锁和 DMA 诊断

另外准备[官方 rust-src-1.100.1](https://static.rust-lang.org/dist/2026-11-27/rust-src-1.100.1.tar.xz)，
归档 SHA256 `7fa2b6310c255785f6567c5745b38a7c75070703f777d0c8c53a867019b31128`，
编译依赖和 full.sh 相同。用独立、可执行且可清理的 TMPDIR：

```sh
packaging/kernel/ppe/tests/linux/diagnostic.sh /inputs/linux-6.12.112.tar.xz \
    /inputs/openwrt-981c978e.tar.gz /inputs/rust-src-1.100.1.tar.xz
```

这次另建 tinyconfig+诊断内核，非 Filogic 发布配置。KASAN 同时覆盖 C
与 Rust：仅 [instrument.sh](tests/linux/instrument.sh) 的三个隔离 rustc
子进程启用实验参数，重建临时 core、compiler_builtins 和测试对象。
不使用产品对象或系统 sysroot 的预编译 core，不把诊断对象交给产品 Kbuild。
检查 768 MiB 双核来宾中 KASAN、lockdep、DMA-API 实际启动，遇到告警、
断言不符、未卸载或未关机直接失败，成功标志 PPE-DIAGNOSTIC-PASS。

特殊对照：原版 mtk_ppe_offload.c 在锁诊断下会触发 RCU 读侧告警。
该诊断专用 oracle 只把这三个查询改用 rhashtable_lookup_fast，**不是**
未改原版差分的替代。负对照在上述命令前加 `PPE_DIAG_BARE=1`，预期因
`WARNING: suspicious RCU usage` 和原版 original_tc 调用链而失败。
普通 SDK、内建及工作量筛查始终使用原版调用，不受此开关影响。
