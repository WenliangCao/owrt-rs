# fstools 的离线候选镜像

默认镜像、feed、设备和运行中根目录均不改动。只适用于[固定输入与验证过程](../../docs/reviews/native-fstools/README.md)
所述的 AX3000T v0.4.1 已解包根。**不能用运行时 bind mount 启用早期启动代码。**
正常使用的四个入口必须实际在只读下层，且不能依赖尚未出现的上层文件。

## 构建和选择

先跑 `sh tools/fstools/check.sh /绝对路径/新的报告目录`。以下是通过验证后，
由固件构建者在独立、离线的构建目录中导出本地 APK 的例子；只生成包，绝不安装：

```sh
python3 packaging/fstools/fstools_profile.py fallback "$REPORT/release" "$WORK/native-rescue"
python3 packaging/fstools/fstools_profile.py native-only "$REPORT/release" "$WORK/native-test"
python3 packaging/fstools/fstools_profile.py rollback "$REPORT/release" "$WORK/stock-rescue"
```

* 默认与回退对照：原版 `fstools 2026.05.23~16718b6e-r1`。单独重打的
  `rollback`（-r942，仅本地对照）恢复全部五个原始载荷、执行位和别名，不是假装
  原来的已签名包。正式回退必须使用已核验的原始镜像。
* `fallback`（-r940）：`/sbin/mount_root` 和 `/sbin/factoryreset` 为同一
  静态 ELF 的两个硬链接，另外两名仍是目录内的相对符号链接。保留
  `/lib/libfstools.so`；把原版命令和别名放到
  `/usr/libexec/owrt-stock/sbin/`，不加入 PATH，不提供自动切换脚本。
* `native-only`（-r941）：仅限隔离镜像与验证，去除旧的两个命令和 DSO。
  **不得叠加**需要 libfstools 的 blockd、snapshot_tool、第三方插件或不明 overlay。
  以后增加软件包或升级源版本必须重新跑闭包检查；静态扫描不能排除动态拼接名字。
* 另三种 split/matched/shared 只用于成本对照，不提供发布选择。shared 必须连同
  重新构建、独立拥有 `/sbin/uci` 的控制面包一起比较；两包各持一份内容，
  没有跨包链接，压缩去重不表示能在安装介质省去一个 APK。

构建者应在**新镜像**选择上述单一 provider，保持 `fstools-any`、依赖、包文件清单、
生命周期脚本及目录归属。参见 `tools/fstools/profiles.py` 中封闭软件源、本地
临时根、禁止执行脚本、校验所有者和重解压的完整例子。测试包未签名，受限选项
只为该临时 DB 所需；不进入 feed，不拿它覆盖 live 系统，也不从旧版 overlay
临时拷入 ELF。APK 脚本逐字节比对不是在真实设备安装执行过它们。

## 失败时

1. 如果根为 `overlayfs:/tmp/root` 或状态还不是 ready，将会话视为**非持久**。
   记录只读挂载关系、当前设备和挂载错误；不要因启动失败调用 reset、mkfs、
   旧的 `jffs2mark` 或自动重试升级。不得把 RAM 里的可见设置等同于保存成功。
2. 若有 `.owrt-reset-v1`、状态异常、备份冲突或升级尚未恢复，先停止切换，保留原
   卷和可信离线副本，交由管理员核对授权与数据。未执行完的重置可在**同一份经验证的
   原生恢复环境**按该意图重试；若意图不清则不要继续引导会自动执行它的镜像。
   不覆盖、移动或自动删除控制记录。不在活动 overlay 下面手工修改 upper。
3. 单独保存的原版仅供确认没有待办事务的受控救援；旧版可能清除 pending 内容。
   本测试只在虚机用原版重新启动已完成且没有未决记录的数据卷，并确认仍能读取数据。
   本地 rollback 交易也在另一棵临时树完成。不要将这两件事当作能从坏 ROM 自动恢复。
4. 实机仍须按[恢复手册](../../docs/RUNBOOK_AX3000T_RECOVERY.md)核实具体板型、备份、
   救援入口和人工恢复能力。库存 U-Boot 不保证自动回滚。本改动不提供刷写、重启设备、
   擦除卷或“开机试试看”的授权。
