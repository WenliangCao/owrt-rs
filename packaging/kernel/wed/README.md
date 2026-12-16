# AX3000T 的 Rust WED 候选

针对 OpenWrt 25.12.6、Linux 6.12.112、mt76 `39c960c3` 和发布版 910 补丁。此目录不改变默认发布构建。板上吞吐、时延、丢包、内存和恢复仍待[同机验收](../../../docs/reviews/wed/qualification.md)。禁止在未单独授权、未验证恢复路径的路由器上部署。

## 从调用方读起

* [内核补丁](kernel.patch)和 [Kbuild](wed.mk)将一个 `no_std` ARM64 软浮点对象和 Linux 绑定链接进 `mtk_eth`，替换四个 WED C 对象。原版保留在对照树中。mt76 和 Ethernet/PPE 继续由 Linux 驱动提供。所有引用公开结构的模块必须与内核一起重建。
* 从 [ops](bridge.c) 进入 [Rust 回调](lib.rs)。[注册表](lifecycle.rs)保护绑定和 PPE 流。[offload](offload.rs) 处理 TC 绑定和 PPE 接收提示。启动、重排序和中断在 [hw](hw/mod.rs)，[DMA](dma/mod.rs)负责描述符与缓冲所有权，[WO](wo/mod.rs)管理固件和消息。设备可能仍持有 DMA 地址时，[复位](reset.rs)和解绑路径保留资源并隔离绑定，见[决策 0048](../../../docs/decisions/0048-wed-rust-candidate-and-failure-boundary.md)。
* [mt76 补丁](mt76/)协调两个无线 RX 环的长度、BM 首填和停机次序。默认每环 1,536 槽，BM 首填 12,288。`--compact` 仅切换直接片段布局，`--ring` 和 `--npkt` 分别改变环和首填量。三个因素可以单独测试。TX 保持 4,096。成本及反例见[内存账本](../../../docs/reviews/wed/memory.md)。

## 复现

在 Oracle 或 ARM64 CI 的仓库根目录运行。需要仓库指定的 Cargo、Rust 1.100.1 与 `aarch64-unknown-none-softfloat` 标准库目标，另需 OpenWrt 构建依赖、静态 libc、ASan、UBSan、liburcu-dev、dtc（含 fdtput 与 fdtget）、QEMU ARM64、Python 3、curl 和 zstd。产品测试需要 `dumpimage`（u-boot-tools），使用镜像自带的 `nft` 和 musl。给三套独立工具链、源码和诊断内核预留足够空间。使用无空格的私有空目录，保留日志与产物。

```bash
set -euo pipefail
export RUSTUP_TOOLCHAIN=1.100.1
cargo -V | grep -F huacnlee/cargo
rustc -V | grep -F 'rustc 1.100.1 '
wed=$PWD/packaging/kernel/wed
work=$(mktemp -d "$HOME/wed.XXXXXXXX")
echo "$work"
"$wed/tests/integration/prepare.sh" "$work/pair"
"$wed/tests/qemu/kernel.sh" "$work/pair/linux" "$work/guest"
"$wed/tests/check.sh" "$work/pair" "$work/guest" |& tee "$work/check.log"
"$wed/tests/integration/cross.sh" "$work/pair" "$work/products" |& tee "$work/cross.log"
```

`WED-CHECK-PASS` 覆盖源码身份、设备树、C 差分及 28 次诊断内核启动。两项需要原始固件的 WO 测试另用[固件回放](wo/tests/firmware.sh)。`cross.sh` 为 C、等容量 Rust 和直接片段加 512/4,096 三组分别构建 OpenWrt、无线模块和 `sysupgrade` 镜像。产物位于每组的 `bin/targets/mediatek/filogic/`。仅用于隔离台架，不能当作项目发布固件。不要提交镜像或固件。

[镜像检查](tests/integration/image.py)核对板型、版本、FIT、DTB、压缩文件系统、四个无线固件和内核 ABI。`target/install` 可能用 initramfs 覆盖 Linux 构建目录的 `Image`。测试从 `sysupgrade` 解出普通内核，要求它与 OpenWrt 保存的 `Image` 和从 `vmlinux.debug` 生成的裸二进制一致。对照组之间核对配置、包版本（单列 kernel ABI）、设备树、固件及选定的用户空间文件。每组的 16 个测试模块都与打包目录和 APK 哈希比对。

已有三组构建时可独立复验。每组分别拒绝另外两组的无线前端与 Connac 模块，共六个方向。每次启动要求一次 `WED-MODULES-PASS` 和各三次 `WED-FLOWTABLE-PASS`、`WED-TC-PASS`、`WED-NETNS-PASS`，覆盖软件及请求卸载的流表、多端口绑定回滚、注销与跨命名空间并发。每次启动在六个流表窗口运行镜像内的 BusyBox 和台架采样脚本，要求内核 notes、三个模块、四份无线固件和三项设备树属性的摘要匹配本组、拒绝另一组。最终应输出 `WED-IMAGE-BOOT-PASS`。`cross.sh` 将三个清单写入 `$work/products/identities/`。独立运行时可指定新的输出目录。

```bash
WED_IDENTITIES="$work/replay-identities" "$wed/tests/integration/product-boot.sh" "$work/products"/{c,rust,compact}
```

如需同时复验发布基线，给上面的命令添加 `WED_RELEASE="$RELEASE_BIN"`，指向[救援手册](../../../docs/RUNBOOK_AX3000T_RECOVERY.md)所列 v0.4.1 原厂布局 AN8855 镜像的绝对路径。额外启动一次发布版，只加载原包模块，运行三轮装卸与六次流表采样，写出 `release.json`。发布版不加载 TC 测试模块，也不做模块混装。三组重建镜像均校验与发布版相同的 DTB 摘要。提供发布镜像时另逐一比对无线固件。

测试使用 QEMU virt 设备树和临时 initramfs。`model`、`bootargs-append` 和交换机 `status` 来自 FIT，放在单独的 `/board` 目录供采样脚本读取。此步骤只验证属性字节和解析。内核、模块、`nft` 及运行库来自对应镜像。不会运行板级引导器、启动 OpenWrt 服务或挂载真实闪存。

QEMU 使用虚拟 CPU 和 Linux 内存管理。硬件寄存器、无线收发和固件应答由夹具提供，产品内核启动时没有无线设备。分别查看[启动与 IRQ](../../../docs/reviews/wed/hw.md)、[DMA](../../../docs/reviews/wed/dma.md)、[WO](../../../docs/reviews/wed/wo.md)、[恢复](../../../docs/reviews/wed/reset.md)及[诊断](../../../docs/reviews/wed/debug.md)的观测范围。

## 带 RX 快照的产品镜像

`--diagnostic` 只在三组的 mt76 包中追加 `924-wed-rx-memory.patch`。使用同一源码、构建时间戳和工具链，另建输出目录。`products.sh` 校验 `debugfs.c`，镜像检查从实际打包的 `mt76.ko` 识别读取接口和计数项。独立复验这三组时给 `product-boot.sh` 设置 `WED_DIAGNOSTIC=1`。

```bash
"$wed/tests/integration/cross.sh" "$work/pair" "$work/diagnostic" --diagnostic |& tee "$work/diagnostic.log"
for mode in c rust compact; do
    python3 tools/wed-bench/bench.py pair "$work/products/identities/$mode.json" "$work/diagnostic/identities/$mode.json"
done
```

每档应有一个 `WED-PAIR-PASS`。它要求镜像摘要不同，WED 导入、内核版本一致，清单内只有 `mt76.ko` 文件摘要改变。它不比较清单以外的文件。实机计时使用性能组，停流快照使用诊断组，详见[台架流程](../../../docs/reviews/wed/qualification.md)。

## KASAN 诊断内核

需要同版本的 `rust-src` 组件。在上面的 `prepare.sh` 之后执行，使用全新的目录。仅在诊断子进程允许 rustc 的实验选项。`kernel.sh` 用与测试对象相同的内核地址检查 ABI 编译独立 `core` 和内建库，保留产品工具链与标准库原样。

```bash
(
    set -euo pipefail
    export RUSTC_BOOTSTRAP=1
    cargo -V | grep -F huacnlee/cargo
    "$wed/tests/qemu/kernel.sh" "$work/pair/linux" "$work/kasan" --kasan
    "$wed/tests/check.sh" "$work/pair" "$work/kasan" |& tee "$work/kasan.log"
)
```

检查每个客体 Rust 驱动对象的 `__asan_*_noabort` 引用，避免只观察到 C 侧插桩。KASAN 检查 CPU 访存，UBSAN 的边界检查针对内核 C 代码。DMA 写入仍依赖设备模型与映射账本核对。`integration/kbuild.sh` 用已存在的正常目标文件和故意失败的编译、链接命令检查增量构建，要求两次失败都向上传递且不更新命令缓存。

产品检查还会对链接进 `mtk_eth` 的 Rust 对象运行 [object.sh](tests/integration/object.sh)，按目标内核的 `CONFIG_FRAME_WARN` 核对 `checkstack.pl` 识别到的单个栈帧。它检查 ARM64 ELF 段、外部引用、反汇编中的浮点与向量寄存器以及陷阱指令。此检查无法给出包含中断、内核及跨语言回调的整条调用链的最大栈深。

[rebuild.sh](tests/integration/rebuild.sh) 从 C 对照源码重新生成的 overlay 独立编译，在临时目录使用相同的相对输入路径、Rust 工具链与 OpenWrt 链接器，再与 Kbuild 的 `core.o` 逐字节比较。该检查可发现沿用旧版本对象的增量构建。内核、无线模块和 APK 仍须分别核对。
