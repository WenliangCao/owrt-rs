# fstools 实机刷机方案（待批准，未执行）

2026-12-17 起草。只在用户另行明确同意后执行。依据：[发布流程](../../RELEASE.md)第 4–5 步、
[救援手册](../../RUNBOOK_AX3000T_RECOVERY.md)、[fstools 镜像说明](../../../packaging/fstools/README.md)、
[0046](../../decisions/0046-native-fstools.md)。

## 1. 要回答什么

虚拟机已经测过状态记录、恢复出厂和升级恢复（[第 6 轮](DEVLOG.md)），但 armsr 内核没有 UBI。
路由器的可写层是 UBI 卷 `rootfs_data`，所以还差三件只能在实机上回答的事：

1. 新版 `mount_root` 在真实 NAND/UBI 和真实 procd 下能否正确识别并挂上可写层。
2. 升级保留配置后的第一次开机：`rootfs_data` 被删掉重建，里面只有 `sysupgrade.tgz`，新版能否把配置恢复回来。
3. 之后的重启和断电，设置是否保留、`.fs_state` 是否为 `2`。

## 2. 候选镜像

- **基础**：v0.4.1 发布镜像（SHA-256 `e2d6dc81…a38`），内核原样不动。
- **唯一改动**：按 `fstools_profile.py fallback` 换掉 fstools。`/sbin/mount_root`、`/sbin/factoryreset` 是新版
  的两个硬链接，`jffs2reset`、`jffs2mark` 仍是链接；C 原件和 `libfstools.so` 放在 `/usr/libexec/owrt-stock/sbin/`，
  不在 PATH 里，也不会自动切回去。
- **新版程序**：main `47aef844`（含 #135）在 oracle 上的构建，记录哈希。
- **构建**：在 oracle 上用固定 SDK 的 apk、mksquashfs 参数重新打根文件系统（`tools/fstools/profiles.py` 的做法），
  沿用 v0.4.1 的内核和镜像元数据，生成 sysupgrade 镜像。不发布、不打标签。
- **离线检查**：解包后与 v0.4.1 逐文件比较，只允许 fstools 的文件和 apk 数据库不同；镜像结构和元数据与 v0.4.1 一致。

## 3. 前提条件（缺一项就不刷）

- **你在路由器旁边。** Mac 有网线和转接头，能插 `lan4`；手机热点可作第二条上网通道。
- **刷前现做一份配置备份**（`sysupgrade -b`），在 Mac 上确认能解开；v0.4.1 镜像和哈希在 Mac 上。
- 小米原厂固件和分区转储都在（救援手册第 8 节，2026-12-13 已核对）。
- 路由器状态：`.fs_state` 为 `2`，没有 `.owrt-reset-v1`，`/tmp` 空闲大于 40 MB，`sysupgrade -T` 通过。
  WED 保持关闭（`owrt-s4 off`），配置会原样带过去。
- 留出约 45 分钟，期间不要断电。

## 4. 步骤

| 步 | 做什么 | 断网 | 看什么 |
|-|-|-|-|
| 1 | 上传候选镜像，核对哈希，`sysupgrade -T`，然后保留配置刷入 | 约 3–4 分钟 | Wi-Fi 自己回来 |
| 2 | 第一次开机后检查 | — | 根目录挂载是 `overlayfs:/overlay`，下层是 `ubi0_1`；`.fs_state` 为 `2`；`/sysupgrade.tgz` 已删；`mount_root` 哈希是新版；无线配置哈希与刷前相同；两个 Wi-Fi、WAN、IPv6、DNS 正常；日志无 fstools 错误 |
| 3 | 写一个标记设置，重启 | 约 1 分钟 | 标记还在，状态 `2` |
| 4 | 再重启一次 | 约 1 分钟 | 同上，并记开机耗时 |
| 5 | 你拔一次电源再插上（可选） | 约 1 分钟 | 同上 |
| 6 | 刷回 v0.4.1，保留配置 | 约 3–4 分钟 | 程序哈希回到原值，配置相同；更新配置备份 |

每一步都在约 3 分钟内看完。性能只比较开机时间（preinit 结束时刻、LAN/WAN/Wi-Fi 就绪时刻），对照 12-17 的原版开机记录。

**不做实机恢复出厂。** 恢复出厂后 Wi-Fi 默认关闭，只能用网线恢复配置，虚拟机已经测过这一项。
如果你想测，要另外说，并且全程插着网线。

刷回 v0.4.1 前必须确认 `.fs_state` 为 `2`、没有 `.owrt-reset-v1`，否则会出现 0046 说的新旧版本混用。
刷回时 `rootfs_data` 会重建，不会留下新版的记录。

## 5. 出问题时

| 现象 | 原因的大概方向 | 处理 |
|-|-|-|
| 能 SSH，但根目录是 `overlayfs:/tmp/root` | 新版没认出 UBI 卷，进了内存临时根；配置是出厂默认，**Wi-Fi 关闭** | 插网线到 LAN 口，`ssh root@192.168.1.1`（无密码）。上传 v0.4.1 和刷前备份，执行 `sysupgrade -f <备份> <v0.4.1 镜像>`。**不要用“保留配置”**，那样会存下默认配置。新版不动原卷，数据不会丢 |
| Wi-Fi 正常但配置不对或部分丢失 | 配置恢复环节有问题 | 先记录现场（`logread`、`dmesg`、`ls -a /overlay`），再同上刷回 |
| 蓝灯不亮、SSH 不通 | preinit 卡住或崩溃 | 走救援手册第 3 节 failsafe（mesh 键，`lan4`，未演练）。**在 failsafe 里不要运行 `mount_root`**（那是新版），直接上传 v0.4.1，`sysupgrade -n`，开机后插网线恢复备份 |
| failsafe 也进不去 | — | 救援手册第 6 节，小米 TFTP，回到原厂固件，耗时数小时 |

内核和引导流程与平常升级完全相同，原厂 bootloader 不会因为这次改动而起不来。
最可能的坏情况是第一行：进内存临时根、Wi-Fi 关闭，需要网线，大约 10 分钟能恢复。

## 6. 尚未验证的

- 新版在真实 NAND/UBI 上只有作者用 Debian 内核加 block2mtd 做的隔离测试，没有完整开机过。
- 镜像重打包的流程还没跑过；第 2 节的离线检查不过就不刷。
- failsafe 和 TFTP 救援从未在这台路由器上演练。
