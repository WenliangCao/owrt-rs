# ujail 离线候选包与恢复

只在一次性 Linux CI 目录和无网 QEMU 系统虚机中验证。**没有改镜像
默认项、仓库源、设备或正在运行的服务。** 下文只描述供独立复核的
包和恢复合同。不要把本目录生成的未签名实验包直接用于路由器。

## 构建和检验

完整输入和[一条命令](../../docs/reviews/ujail/README.md#复现)
涵盖全部步骤。需要单独重建时，在仓库根执行以下离线子集。
`SDK` 是 Filogic SDK 中的 **staging_dir**，`IMAGE` 是已固定的
v0.4.1 原始 SquashFS root 成员；`WORK` 是空的磁盘工作目录，不是
宿主根目录。正式产物仍须按 [0018](../../docs/decisions/0018-canonical-build-host-ci.md)
在受控 CI 生成、审计和签名。

```sh
set -eu
export CI=true CARGO_NET_OFFLINE=true
python3 -B packaging/ujail/profiles.py --staging "$SDK" --output "$WORK/build" --controls
python3 -B packaging/ujail/compare.py --host "$SDK/host" --image "$IMAGE" \
    --builds "$WORK/build" --work "$WORK" --out "$WORK/pkg" >"$WORK/layout.json"
```

- `profiles.py` 构建独立静态 ARM64 程序。`--controls` 还会构建 s/z、
  重编 procd 和双入口 ELF 反事实对照，不修改产品 procd。五种源码副本
  都在新建的私有 `/tmp/owrt-ujail-profiles` 内，避免把检出位置及随机
  目录名计入本地依赖的构建身份。需要独立的 CI 实例和可执行的 `/tmp`；
  同一实例请串行执行。若目录已存在（含并发或上次被中断），本次立即失败，
  不复用或删除原目录。正常收尾只删除本次副本，不覆盖目标目录或清理
  Cargo 共享缓存。固定源码路径不保证不同工具链、缓存路径或宿主逐字节相同。
- `package.py` 的常规入口只制造 `owrt-ujail-0.1.0-r1.apk`；包不拥有
  `/sbin/ujail`，没有安装脚本，不替换原版。依赖精确版本的
  `procd-ujail=2026.03.13~58eb263d-r1`、ubusd、BusyBox。
  含上游 C 原件时须同时遵守其分发与对应源码义务。未签名包及 ELF
  不进 Git。
- `compare.py` 验 SDK 工具和原始 root 哈希、查询 APK 库、核验动态
  依赖和调用方，在独立树内执行真实 SDK APK 增删（用户模式、不运行
  脚本、空仓库、禁网并捕获 wget 尝试）。它还在**未启动的另一个副本**
  中用 `owrt-ujail-only` 替代原包，仅用于测量；没有独立回退，不能
  用作在线迁移顺序。根树的 `/sbin/procd` 和 `/sbin/sysupgrade` 哈希
  必须不变（另列的 ELF 布局实验除外）。逐份计算临时压缩镜像长度和摘要，
  在生成下一份前释放上一份。
- `tools/ujail/verify.py` 用实际解出的文件另起 VM 执行 BusyBox 选择器，
  同时验证两种入口、高层调用和回退。离线文件树的复制只是压缩对照，
  不能冒充选择器或挂载、权限验证。

## 选择与恢复合同

1. 安装默认不生效。选择器 `/usr/sbin/owrt-select-ujail` 只接受一个参数：
   `native` 选择候选，`stock` 恢复原版。检查原件、目标及被选程序都是
   root:root、0755 的非链接普通文件，SHA-256 对应生成脚本内固定值。
   原件和候选分别为 `/usr/libexec/owrt-ujail/{stock,native}`。
   `stock` 不要求损坏的备用 native 能正常工作，但要求当前入口仍可识别。
2. 管理员须独占可信的根目录、`/sbin` 和包目录，禁止并发包升级、修复、
   卸载或外部写入。`/sbin/.owrt-ujail-lock` 只串行化本选择器。临时
   文件与目标同一文件系统，独立复制、核验、同步，再核对旧目标后原子
   rename 并复验。重复选择不动入口。不存在先删除再复制的窗口。
   同步不等于给实际闪存、overlay copy-up 或掉电一致性背书。
3. 只影响**未来启动**，不发信号、不自动重启服务、不在失败后重跑命令。
   已运行的 supervisor 和载荷仍是原进程；仅切回文件不等于迁移正在跑的
   服务。候选接管时文件与原 APK 所有者的记录会不同。必须先恢复、核验
   原版启动，再移除附加包或升级原包。签名、文件元数据与镜像策略均需单独审计。
4. 锁残留、来源/目标未知、模式或哈希错误时停止。由授权操作者从预先
   验证的带外控制台核查进程、独立备份、目录及磁盘状态；不自动删锁，
   不把坏目标当成已回滚，不以删除入口、放宽权限或略过 `requirejail`
   恢复。若现有入口不再可信，使用已验证的完整恢复路径，不强制覆盖。

实机前仍需 [RELEASE](../../docs/RELEASE.md) 和
[AX3000T 恢复手册](../../docs/RUNBOOK_AX3000T_RECOVERY.md) 的独立批准、
确认可用的恢复入口与已验备份。原厂 U-Boot 不保证自动回退。
