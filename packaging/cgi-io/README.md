# 可选 CGI 选择器（OpenWrt 25.12.6 / AX3000T）

这是**独立的候选构建工具**。不改发布配方、标准 12/13/15 份恢复清单、包签名策略
或 `sysupgrade`。不是建议在线替换 `owrt-control-plane`、安装未签名包或刷机。
`owrt-httpd` 中间包现在也会复制嵌套模块。默认的四个 CGI 链接仍调用原有 C。

## 构建

先按 [发布说明](../../docs/RELEASE.md) 得到可信、集成候选的 **实际** HTTP ELF。
这里的 HASH 必须对应标准路径 `/usr/sbin/uhttpd`，不能拿其他宿主或旧 HTTP 产物替代。
在隔离的、无凭据的 Linux 构建环境中，用原版根文件系统副本提供 C 回退件：

```sh
python3 -B packaging/cgi-io/build.py --host "$SDK/host" --root "$PUBLIC_V041_ROOT" \
  --elf "$CANDIDATE_ROOT/usr/sbin/uhttpd" --out "$OUT" --qemu "$QEMU"
```

`SDK` 是官方 Filogic SDK 的 `staging_dir`；`QEMU` 为 qemu-aarch64 的绝对路径。
工具核验两项已装包版本、原 C 哈希、AArch64 静态 ELF 和四入口的无效表单响应，
输出未签名的 `owrt-cgi-io-0.1.0-r1.apk` 和它所需的确切 HTTP 哈希。版本不匹配、
C 已被替换或上游包缺失均拒绝。`build.py` 不安装它。将来如要发版，仍须通过
正常 CI、签名、隔离镜像与设备验收；原 C 文件随包再分发须保留原包许可与对应源码。

SDK 的 `--no-network --no-cache` 不能单独作为离线证明；即使下载器失败，本地安装
和移除也可能成功。在两次已安装版本查询及试装/卸载时，一律额外指定
`--repositories-file /dev/null`，私有 PATH 只提供 SDK 包装器需要的 bash、dirname
和一个记录后退出的假 wget。任何尝试都拒绝整轮结果。`check.py` 还分别用返回成功
但调用过该记录器的本地 add/del 夹具，确认能在两条路径上检测到尝试。无外部地址、
无真实下载器，不把退出码 0 当作离线证明。该约束针对上述固定版 SDK 和夹具。

包只增加 `/usr/libexec/owrt-cgi-io/stock`、`/usr/sbin/owrt-select-cgi-io` 和包清单，
无 postinst、开机脚本、自动切换或新服务。依赖确切版本的 `cgi-io` 和 `uhttpd`。
两个包在标准布局由原有清单提供；只有内容哈希还能证明实际安装的是对应的 Rust 构建。
`select.in` 中的两个哈希由构建器填充，不单独执行模板。

做离线检查时，输入的基线和候选 ELF 本身应当可执行。模拟服务恢复要保留新文件的
模式再 rename；只拷字节会把新建的替代文件变成不可执行。检查会在替换点核对
哈希、执行位和 inode，另行对内容正确却不可执行的服务做负对照。错误哈希、缺失
入口、坏恢复件、陌生 helper 均要求预期的拒绝信息，不能用任意失败代替。

## 操作与恢复契约

以下仅供已授权的候选验收。先暂停新 CGI 请求，确认没有并行包事务或其他选择器，
核对 `/tmp`、overlay 空间和可信恢复副本。**确认正在服务的 HTTP 进程已运行本次构建**：
只换磁盘 ELF、尚未切换运行中的旧 HTTP 时不能启用。选择器核验的是磁盘，不检查 PID。
新版中继保留执行/备份所需的管道 EOF **及**生产者退出两项完成条件，旧中继不具备这项契约。
不要让本选择器与其他工具并行写目的文件。

1. 选装本包并不会改变入口。显式 `owrt-select-cgi-io native` 核验四个原链接、
   恢复副本、在用文件及 HTTP 哈希，先硬链接（失败则复制），核验后在同目录 rename
   一次切换 `/usr/libexec/cgi-io`。不是指向 uhttpd 的软链接。新请求使用新入口，
   不重启 HTTP 或中止已有请求。原 cgi-io 包的这个文件会显示本地修改。
2. `owrt-select-cgi-io stock` 验证并从独立副本恢复 **原 C 字节**；不依赖
   HTTP 的当前版本。不运行任何已失败请求。相同选择重复执行无操作。两种选择都用
   SHA-256、拒绝未知 helper 或意外链接；校验失败保留现场，用维护通道核对来源，
   不自动覆盖。成功后再开放请求。只有操作时才使用 BusyBox 的 shell 和哈希工具。
3. **先选 stock**，再移除可选包、更换底层 APK、整机恢复或升级。此处未将 CGI 纳入
   `owrt-recover-c`；它以 rename 替换 HTTP，不会把正在使用的 CGI 一起切回。绝不原地
   改写共享硬链接的任意一端。全局恢复后若漏选 stock，仍可使用独立副本手工切回。
   不卸载 `owrt-control-plane`。
4. 无硬链接或 overlayfs copy-up 时要为一份完整 HTTP ELF 预留可写空间；SquashFS
   里的共享量不是现场 overlay 用量。选择器不会在单次请求中重试 C，也不会自动回滚
   一次已经成功 rename 的调用。意外掉电、只读层、空间不足和权限需做单独验收。

[一条命令的离线矩阵、测量与边界](../../docs/reviews/cgi-io/README.md)。
