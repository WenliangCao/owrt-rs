# AX3000T 升级归档恢复补丁

[补丁](100-ax3000t-restore.patch) 针对 OpenWrt 25.12.6 源码树的 `package/base-files/files/`。
仅在下面的隔离实验中应用。当前 ImageBuilder 使用上游 `base-files` 包，合入本补丁
不会改变发布配方、已安装脚本或默认 `mount_root`。三个文件须一起验证和交付。
行为取舍见[决策 0046](../../docs/decisions/0046-native-fstools.md#升级归档的恢复与清理)。

## 如何识别失败

`80_mount_root` 解包时，若目标文件被同名非空目录挡住，BusyBox tar 可以写入其他
文件后报错。原脚本随后继续同步，S95 仍删掉来源、执行 `rc.local` 并设置完成灯态。
即使换掉 `mount_root`，上述两个脚本仍决定归档的命运。

补丁只适用内部 `rootfs_data` 的可写 UBIFS 和其上的 OverlayFS。preinit 在解包前
把持久归档移到 `/.owrt-restore/sysupgrade.tgz`，同步后才开始写配置。临时归档
`/tmp/sysupgrade.tar` 保持原位。对两份归档分别记录同一次启动的解包结果。
两份中只有一份解开时，在公共步骤成功的前提下只清理成功的那一份。S95 仍返回失败。

若见到 `configuration restore incomplete`，先保全归档和当前配置，在隔离环境中
对照已恢复内容、错误和后续改动。还要检查未能移动的 `/sysupgrade.tgz`。
`/tmp` 中的材料要在重启前另存。不要把含有设备配置的材料提交到仓库。
仅保留的持久归档就足以阻止下次启动自动重放，仍需人工处理。补丁不会撤销已经写入
的部分文件，不提供物理断电或任意并发修改下的事务保证。

## 隔离复现

只在非 root 的 Oracle Linux 主机或 Linux CI 驱动虚拟机。不要单独执行来宾脚本。
从仓库根运行，预先准备以下输入，路径均为绝对路径。

* `STOCK_ROOT` 是解包的项目 v0.4.1。`KINPUT` 存放 [fstools 的五项内核和驱动输入](../../docs/reviews/native-fstools/reproduce.md#输入)。
  在 AArch64 主机上把其中的 kbuild 换成 `linux-kbuild-6.12.117+deb13_6.12.117-1_arm64.deb`。
  [准备脚本](../../tools/fstools/prepare_guest.py) 校验输入，模块只在虚拟机内加载。
* `WORK` 是仓库外的空目录，路径不含空格和逗号。安装 GNU patch、Python 3.12 或更高版本、
  AArch64 GNU 编译工具、make、dpkg-deb、SquashFS 工具及 QEMU。下面给出 AArch64
  实测环境的路径，使用 GCC 15.2、mksquashfs 4.7.5、QEMU 10.2.1 和 Rust 1.100.1。

```sh
set -eu
export STOCK_ROOT KINPUT WORK
export CC_arm=/usr/bin/aarch64-linux-gnu-gcc SQFS=/usr/bin/mksquashfs
export SQFSLIB=/usr/lib/aarch64-linux-gnu FSTOOLS_SYSTEM=/usr/bin/qemu-system-aarch64
export FSTOOLS_DEB="$WORK/kernel" TMPDIR="$WORK/tmp"
export FSTOOLS_BLOCK2MTD="$FSTOOLS_DEB/block2mtd.ko"
mkdir "$TMPDIR"
python3 -B tools/fstools/prepare_guest.py "$KINPUT" "$FSTOOLS_DEB" "$CC_arm"
cargo -V | grep -F huacnlee/cargo || exit 98
cargo build --locked --release --target aarch64-unknown-linux-musl --manifest-path components/fstools/Cargo.toml
for mode in stock fixed; do
    python3 -B tools/fstools/restore.py "$mode"
    cargo -V | grep -F huacnlee/cargo || exit 98
    python3 -B tools/fstools/restore.py "$mode" --fstools components/fstools/target/aarch64-unknown-linux-musl/release/fstools-rs
done
```

[驱动](../../tools/fstools/restore.py) 校验发布文件并在临时目录以零模糊匹配应用补丁。
[来宾](../../tools/fstools/guest-restore.sh) 用虚拟 MTD、UBI、UBIFS 和 OverlayFS，
通过 `rc.common` 调用 `done boot`，以标记观测 `rc.local` 和灯态。`stock` 模式
验证旧行为可复现，进程成功退出表示复现符合预期。

| 同一启动内复用已挂载卷的检查 | 原脚本 S95 | 补丁 S95 |
|---|---|---|
| 无归档、两份有效、仅临时归档有效 | 3 次成功 | 3 次成功 |
| 挂载结束失败、卷仍未就绪、解包记录缺失 | 3 次成功 | 3 次失败 |
| 截断、无效临时归档、失败后临时归档消失、两种部分解包失败 | 5 次成功 | 5 次失败 |
| 等内容替换、原地编辑、归档晚到 | 3 次成功 | 3 次失败 |

两种挂载器的结果一致。上述 14 项复用首次真实挂载，替代 `start`，只有挂载结束失败
和假成功两项替代 `done`。另验新卷首次恢复、部分失败后编辑并重启、RAM 根和补丁
解包后在 S95 前中断 QEMU 再启动。中断时 C 已移除初始状态链接，Rust 仍为 `1`。
两者重启后各自保留了相同 SHA-256 的归档，都拒绝报告恢复成功。中断点在同步后，
未模拟 NAND 断电、完整设备启动或真实刷写。目标机的挂载布局及现场恢复仍须另验。
