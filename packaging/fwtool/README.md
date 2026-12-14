# fwtool：显式构建、隔离选择与恢复

此目录生成 **本地实验包**。不改当前设备、全局主机工具、CI 镜像选择或签名策略。
[0045](../../docs/decisions/0045-native-fwtool.md) 说明 CLI 契约及故障边界；
[复现指南](../../docs/research/fwtool/README.md) 列出离线输入和完整命令。

## 构建和使用

准备复现指南的环境；只接受自己验证过的构建和固定的原始根。
脚本会在 QEMU 用户态执行传入的 ELF，请勿传入不受信的程序。
以下均从仓库根执行，`$OUT` 是检出目录以外的新目录。主机可独立测试：

```sh
sh tools/cargo.sh build --manifest-path components/fwtool/Cargo.toml --release --locked --offline
hosttool="$PWD/components/fwtool/target/release/fwtool"
"$hosttool" -i - "$INPUTS/v041.bin"
```

构建系统通过固定绝对路径调用工具；在隔离的构建副本中给同一组调用传入
`$hosttool` 即选择原生，恢复原来的 ImageBuilder 命令路径即恢复 C。
不要仅改 PATH 并假定生效。出错先丢弃有疑问的临时产物，不能对可能修改过的
文件重试第二种实现。正式的 `tools/ci_integrate_image.sh` 仍使用原来的固定路径。

```sh
# lab.py 生成主机对照与 SDK 目标，不修改 $INPUTS
python3 -B tools/fwtool/lab.py "$OUT/build"
python3 -B packaging/fwtool/package.py --root "$INPUTS/v041" --host "$STAGING_DIR_HOST" \
    --native "$OUT/build/arm/fwtool" --qemu "$QEMU" --out "$OUT/fallback" --mode fallback
```

| mode | 同名本地包 | `/usr/bin/fwtool` | 额外文件 |
|---|---|---|---|
| `baseline` | r901 | 原版 C | 无 |
| `fallback` | r902 | 原生，普通可执行文件 | `/usr/libexec/owrt-fwtool/{native,stock}`、`/usr/sbin/owrt-select-fwtool` |
| `native-only` | r903 | 原生 | 无，纯研究布局，不能本地切回 |

三者保留 owner `fwtool`、`fwtool-any`、原有 libc 包关系、文件清单和原有两份 APK
生命周期脚本；回退额外声明 busybox。版本只用于区分实验，绝不能作为官方升级源。
完整验证命令在**每组独立的新根**显式禁用网络、仓库和脚本；仅临时测试库接收
本地未签名样本。检验 SDK 的联网企图、包归属、两份生命周期脚本的内容与其他包
脚本未变、覆盖范围、重装以及压缩后重新解包的模式和摘要。没有真实执行 APK hooks。

## 回退的前提

仅用于明确选择 **fallback** 布局的可写、隔离、受信系统。外部保证无并行包变更、
升级或不协调的写者。在仿真实验中显式调用 `owrt-select-fwtool stock` 让**后续**
运行使用 C，`owrt-select-fwtool native` 恢复原生；重复调用幂等。不会自动重试图像操作。
选择器不在正常执行路径，不是升级校验器。完整性摘要只检查与打包时的本地副本
是否一致，不代替受信软件包或固件的签名。

- 核对运行库链接、libc、libgcc、旧入口、恢复副本和选定来源的摘要、root 归属、
  普通文件类型、模式。在同目录创建排他锁，复制、设模式、复核后再原子更名。
  现有打开文件仍是旧实现；升级 RAM 根只复制选定的活跃入口及其运行库。
- 失败、异常断电、残留锁或未知摘要都应停止。独立检查活跃文件和受信恢复副本，
  必要时从已验证镜像重新构建临时根；切勿自动删锁、强行覆盖或继续写入固件。
  原子更名不是整个 overlay 的掉电恢复证明。
- 手动切回 C 会使活跃文件与 APK 中默认原生摘要不同。修复/重装包可能重新选回
  原生。不得在回退状态直接进行正式升级或发布。纯原生候选若需恢复，须用另一个
  已验证基线重新建立根。没有开放任何设备动作或正式激活路径。
