# LuCI 的两个数据消费者：从浏览器到原生 UCI

**结论**：在两个公开根中，这两个 RPC 可在没有旧模块目录和 CLI 的情况下
返回与官方一致的完整数据。未移除其他 ucode 依赖，未切换产品。设计见
[0056](../../decisions/0056-rpcd-luci-data.md)。

## 复现身份

* H 与 V 分别是 AX3000T 官方 25.12.6 和 owrt-rs v0.4.1。H、V 镜像和
  armsr/armv8 通用内核 SHA-256 分别为
  `286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043`、
  `e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38`、
  `2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0`。
  main 对照为 `4e099f8d93581a6b982babdff54588fa8ff59e05` 的 rpcd 源码。
  此分支接在 #53 `4034cd3ef62156b302e9de833b5a1c8339b18312` 后。
* 独立非发布 Linux CI：rustc 1.100.1、huacnlee/cargo 0.103.0-1，
  Filogic SDK，组件树 `ddcc94dbe59d79bdd306378b848795a87f3d966e`
  (rpcd)、`e9314e4111cc4a856ffa4e00b545a4690c8e8b89` (owrt-tools)。
  仓库合同 9/9，选测规则 16/16，导出器 1/1。默认、native-luci-data
  两构建分别 102/102、103/103（x86-64 和 SDK 用户态 QEMU 各一次），
  两者均过 Clippy -D warnings。以下 ARM64 ELF 各 1,315,072 B：
  默认 `be4b347c51d2d69e569d1b6834d72e20bf90d42e6f674a21e7be3a6c7b8e89b9`；
  新目录 `2cdf8fedf3262505298a898f0d69472487cea0ac4d7c421fa5ef3cf6d33a108a`。
  两个旧源路径均不再出现在新目录版 ELF 中。不是可复现发布声明。

仅在允许的 CI：`sh tools/owrt-tools.sh luci-data "$ROM" "$NEW"`。
ROM 指可信公开解包根；NEW 必须不存在。两根对照如下，均为 SHA-256：

| 输入/输出 | 字节（输出） | 哈希 |
|---|---:|---|
| usr/share/ucode/luci/version.uc | | `9f1d546d435a972adddc6ba95f94b9a2eda12bfbe4eb2687514ed03920972258` |
| usr/share/ucode/luci/zoneinfo.uc | | `54162a073660ea65706aa920a10cfbd3ee4d345e1e4ab3bed8a8d56c9cab3863` |
| usr/share/luci/version.json | 86 | `70524ff9e4c168f89a452adc6ac9c7bc5ffbccfbeb49127bfc405e3d0dcc4ec4` |
| usr/share/luci/timezones.json | 14489 | `f0733d4249ae0476f3b87326480acb8f610b7e69b18770d9cfc152582182b4fe` |

## 独立原版与反例

分别从只读 H、V 生成无网卡、无磁盘的 ARM64 内存客体。每根各五种：
原根、main、此分支默认、新目录、新目录且服务就绪后移走原路径
（thin）。前两者不装新文件。启动 ubusd/rpcd 等服务，等 luci 就绪。
执行 `ubus -S call luci getVersion '{}'` 和
`ubus -S call luci getTimezones '{}'`。判据为状态及完整 JSON，从原顺序
读出后以 UTF-8 紧凑序列输出（不排序、不把非 ASCII 转义），不是键数。

[134 行逐项记录](catalog.csv) 中候选 2 × (13+13+15) = **82/82** 与 H
一致。每个时区回复比较全部 445 个键、POSIX 和 active 的出现及顺序。
版本后依次验证以下状态；每变更一次立即调用一次时区方法：

1. 初始根；改为非 system 节 Warsaw、两个命名 system 节 London / Rome
   （均为 Europe 前缀）。首个 system 节生效。
2. 对 `system.@system[0].zonename` 暂存 `Europe/Berlin`、两端各一空格的
   同值、`日本`、删除、单项 Berlin 列表、再追加 Rome、revert。
   V 原根和两根的 main 只有空格和单项列表出错，把两个非相等状态
   都当成了 Berlin。H 不标记；两种新构建均不标记。
3. 匿名节 Pacific/Wallis；改为 Africa/Abidjan 并提交；单独把 /etc/TZ
   写成 Europe/Rome。仍以 UCI 为准。thin 将 /usr/share/ucode、
   /usr/share/rpcd/ucode（若有）、/usr/bin/ucode、/sbin/uci 移到私有
   位置，只有夹具按绝对路径使用一份独立 uci；最后也移走它，重读
   时区和版本。不是所有服务已能无 ucode 冷启的证明。

另两次启动保留旧源，分别制造缺版本、缺时区、重复版本键、重复时区键、
错误版本类型、单个坏时区值、截断版本、空时区对象：两根各 8/8 返回
NO_DATA，CLI 状态 5、stdout 为 0 B。恢复后每根各两次均成功。此检查
不能识别结构正确的恶意替换；发布时仍要校验产物和成对交付。

## 浏览器反证

使用 #54 的 CGI 与 Wasm（对应远端 `e6aee294b7f53f434e8c7f51be4a4fc26ce5968b`），
在 V 的三个独立内存客体中从启动前排除旧 CGI、JS、ucode 工具、库和
模块数据。Chromium 156.0.8078.79 经限定串口到客体回环 uhttpd，
正常登录，读取概览 **Firmware Version 行** 以及会话授权网关的
两个方法。并非页脚、伪造 RPC 或设备浏览器：

* V 发布版、main：版本行末为 `/ ? ?`，网关两个版本字段均 null，
  零个时区。可见的租约并不能否定这一缺失。
* 新目录版：末尾为 `/ LuCI (HEAD detached at 75a306df) branch 26.288.56989~75a306d`，
  网关 445 个时区且只标记 Berlin。此项只证明该组合的读取链。

## 资源诊断（非设备基准）

[40 个原始窗口](cost.csv)。AArch64 TCG 单核，无网卡，仅起 ubusd 与
对应 rpcd。原版用 H，其他四组用 V；固定暂存 Berlin。顺序为 H、V、
main、默认、新目录，再逆序。第 5 与 6 次启动之间执行环境中断，前五次
完整窗口保留，恢复后由第六次继续。每次先读版本再读时区；各预热一次，
再分别执行两组 40 次上述命令，输出至 /dev/null。每组前后读取客体
/proc/uptime、rpcd 的 /proc/PID/stat 第 14–17 项及 status 的 VmHWM/RSS。
时区方法每组构建共 160 次，各组自身 / 已等待子进程 tick 合计依次为
779/0、341/154、361/165、279/0、222/0，所见 rpcd VmHWM 峰值依次为
2388、1216、1184、1184、1188 KiB。包括客户端调度的墙钟受到宿主竞争，
H 和 V 也不是同一根；不从这些窗口推断同板快慢、节省内存或产品收益。

## 撤回和剩余门槛

关闭无盘客体并弃用新根。不得只换 ELF 或抽掉存量目录。后续先验成对
安装、升级失败、其他消费者和恢复；仅在另获授权、具备恢复通道的同板
环境，原版、单开、组合、撤回分别冷启，核对时区/版本、保存重载与登录，
记录首响应、稳定负载下 CPU/RSS、压缩根大小。空值静默成功、误选中、
登录变慢超出原版波动或恢复不完整均拒收。
