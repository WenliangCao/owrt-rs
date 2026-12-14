# 可选下载入口与离线恢复

仅适用于固定版 AX3000T / OpenWrt 25.12.6、可信构建环境与一次性根目录。
这不是签名发布包或设备安装命令。不修改标准恢复清单、启动、软件源、正式镜像选择
或升级实现。默认 `uclient-fetch` 为 C。总体复现见
[实测与依赖账本](../../docs/reviews/native-uclient/README.md)，决策见
[0043](../../docs/decisions/0043-native-uclient.md)。

## 两种装配

先从正式 v0.4.1 归档的 `root` 成员提取公开文件树到 `PUBLIC_ROOT`，不是使用设备根。
以下命令只生成**未签名**候选包，`SDK` 指官方 Filogic SDK 的 `staging_dir`，
`QEMU` 为 qemu-aarch64 的绝对路径；先按复现步骤完成 SDK release 构建。

```sh
TARGET=aarch64-unknown-linux-musl
python3 -B packaging/uclient/package.py --host "$SDK/host" --root "$PUBLIC_ROOT" \
  --qemu "$QEMU" --layout separate --out "$OUT/separate" \
  --elf "components/uclient/target/$TARGET/release/uclient-fetch"
python3 -B packaging/uclient/package.py --host "$SDK/host" --root "$PUBLIC_ROOT" \
  --qemu "$QEMU" --layout shared --out "$OUT/shared" \
  --elf "components/uclient/shared/target/$TARGET/release/httpd-rs"
```

两份 `owrt-uclient-0.1.0-r1.apk` 是**互斥**布局，不要混装。构建器核对原 ELF 哈希、
版本、架构、执行位、wget 链接、alternatives 文本和真实下载入口；共享版还要核验服务与
四个 CGI 分派。依赖确切版本的 `uclient-fetch`、`libuclient20201210`；共享版另依赖
`uhttpd`。包名与版本不能证明哪份二进制正在使用，选择器另绑定 SHA-256。CA 包及
TLS 回退依赖必须继续存在；运行时没有可信根则默认 HTTPS 失败，不内置备用 CA 集合。

- 两版都只主动增加 `/usr/sbin/owrt-select-uclient`、独立的原 C 命令
  `/usr/libexec/owrt-uclient/stock` 及包清单；独立版另加
  `/usr/libexec/owrt-uclient/native`。均无 postinst、开机脚本或自动激活。
- 共享版**不安装 HTTP 服务**。必须另行配对打包精确的套件 ELF 到 `/usr/sbin/uhttpd`，
  不能拿旧服务端或独立下载 ELF 冒充；下载不要求服务端正在运行。常规服务器及 CGI
  工具的版本、散列和回退策略仍独立适用。若同时选择 #33，须用同一套件 ELF 重新生成
  CGI 选择器，不能沿用旧哈希。本矩阵未同时激活 CGI。
- `select.in` 是模板，不直接执行。`matrix.py` 用 SDK 在私有副本上 add/del，显式
  `--no-scripts`、`--no-network`、`--no-cache`、空软件源与记录式假 wget（含
  伪成功负对照）；仅这里允许本地未签名装配。真实 guest apk **查询**仅使用临时
  RSA 签名索引、独立公钥与回环测试地址。两套信任边界不同。

## 选择与回退契约

以下是将来受控验收的先决条件和接口说明，不是在线替换建议。须先有正式构建、签名、
外部可用的可信恢复件、独立管理通道和足够 overlay 空间。停止新的下载、包管理和
平台升级事务；不得与其他写入者并发。确认原 provider 仍是 `/bin/uclient-fetch`、
`/usr/bin/wget` 指向它，`uclient-fetch.alternatives` 仍是
`200:/usr/bin/wget:/bin/uclient-fetch`。脚本要求已有的 /bin/sh、mkdir、rm、rmdir、
cat、readlink、sha256sum、ln、cp、chmod 和 mv。

1. 选择接口 `owrt-select-uclient native` 核对独立回退件、当前目标、来源及两个 wget
   入口；只接受匹配的普通可执行文件。独占建立同目录锁，优先把新 ELF 硬链接到暂名，
   失败才拷贝并设执行位。复核散列与入口，rename 后再核验。已是目标则成功，不改文件。
   不覆盖未知目标，不在失败后尝试网络恢复，既有传输进程不被替换。
2. 恢复接口 `owrt-select-uclient stock` 从独立副本复制，校验后同目录替换；**不依赖
   Rust 或当前 HTTP 服务文件可用**。确认两个名称实际运行原命令、签名下载和模块
   契约后，才能移除 `owrt-uclient`。共享服务若也需退回，使用它自己的恢复流程。
   正常包升级、签名或校验、切换 wget provider 前同样先恢复 stock，避免已安装清单与
   激活内容不符。更改了 provider 的新版本必须重建、重新验收，不回写旧版本。
3. 同一锁只能串行化本选择器。其他包写入、硬链接原地截断、rename 前后的外部写入、
   突然断电、SIGKILL、跨挂载点及真实 overlay copy-up 都不是已证明安全的情况。
   使用硬链接时包更新必须替换 inode 而非原地改写；先退回 stock。遇锁残留、未知散列、
   缺回退件、空间不足或切换后校验失败，**停止下载和包操作**，通过独立恢复途径重新
   核验锁持有者、暂名、两个入口、原命令及依赖；不得盲删锁或盲目覆盖。自动回退会
   隐藏 TLS/签名失败并可能重放上传，因此不提供。

选择器在私有文件树实跑两遍：主机 sh 覆盖拒绝、幂等、复制和回退；另用 guest BusyBox
ash 运行实际选择和恢复，校验两次散列与 inode。后者将模板的五个绝对路径映射到私有根，
再把 PATH 限于固定的 QEMU applet 适配器，确认每个原链接确实指向同一 BusyBox。
这不是把生产脚本放进完整的 OpenWrt 虚拟机，也没有覆盖真正的 overlay 或开机环境。

私有矩阵的 `shared_experimental_provider` 仅证明临时同名新版本能持有命令与
`wget-any`，不是上述选择器安装步骤，不导出候选包。它没有内置 C 回退；不可把
移除旧命令等同于验证了无回退上线。C 回退文件的 ISC 与 BSD 声明保存在模板中；
再分发还需附带对应源码及所有静态依赖和底层软件包的许可证。
