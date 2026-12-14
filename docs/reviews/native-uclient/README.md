# 原生 HTTP 下载：共享实现、保留进程、暂不删除动态库

**建议：只评估可回退的共享版，不默认切换。** Rust 替代下载命令和它用到的
HTTP(S) 客户端职责；没有替代 VM 的 C ABI。共享和独立两种布局都会增加压缩后的体积。
明文请求的初始化和大文件写调用减少，但大 TLS 下载的累计堆分配增加。
缓解了回环 TLS 下载结束时的长尾，没有证明真实 WAN 上也有相同效果。
这是实现和可审阅实验，不是发布、用户设备上的加速承诺或批准切换升级路径。

- [0043 架构与安全边界](../../decisions/0043-native-uclient.md) ·
  [库和独立 CLI](../../../components/uclient) · [可选共享构建](../../../components/uclient/shared)
- [覆盖和兼容差异](COVERAGE.md) · [139 个定义](functions.tsv) ·
  [逐项差分](cases.tsv) · [进程故障与同 ELF 验证](operations.json)
- [冻结方案](PLAN.md) · [实测表](MEASUREMENTS.md) · [全量 ABBA](bench.json) ·
  [镜像矩阵](matrix.json) · [邻接组件](neighbors.json) · [包与 ABI 清点](inventory.json)
- [装配、选择和恢复](../../../packaging/uclient/README.md)

## 交付边界

以 #34 后 `545fb9bab4b39e5c90b9c37329215b68ca81a27f` 为共同源码基线。
#23 的单程序和库大小只是线索；#24–28 的局部路径、设备数据、模型和 ABBA
不能折成这次下载收益。沿用 #29–31 的明确合同、独立回退与设备门槛，#32–34
的三种布局、实包依赖与不重复计算规则；特别复用 #33 的离线 SDK 防误下载检查
和根压缩参数。没有修改 apk、owut、sysupgrade、DNS、正式发布配方或恢复清单。

`owrt-uclient` 提供 `Client`、`Request`、`Response: BufRead + Read`、
`Url`、`Method`、`Tls`、`Family`、`Cancel` 与 `Event`。入口示例及本地套接字用例见
[库根](../../../components/uclient/src/lib.rs)和
[公共 API 测试](../../../components/uclient/tests/client.rs)。它不读取代理环境，
不装信号处理程序，不设置全局 rustls provider，不新建线程；持有配置的调用方可以
复用 CA 和 TLS 会话缓存，不必复用请求、凭据或套接字。实际程序的代理环境和进度属于
CLI。只有下载进程才需要处理 SIGPIPE、stdio 和原始 argv。独立和共享 ELF 运行同一实现。
正式构建沿用原发布选择；CI 校验两个候选，但不会因此把它们打进镜像。

### 验证范围

- 在隔离 Linux x86-64 和发布根下的 AArch64 用户态 QEMU，Rust 各 14 个库测试、
  6 个外部 API 测试、2 个真实共享入口测试，另有宿主文档示例。
  每布局每平台 **192** 条命令：宿主 127 条原 C 差分 + 65 条原生专测，SDK 128 + 64。
  两端各有两项差分故意不复制旧 GET 文件尾；37 项续传回归和旧版负对照见
  [逐跳证据](COVERAGE.md#续传与请求的绑定)。
  多出的发布差分是 mbedTLS 套件拼写。两种布局均有同等退出、数据、文件和请求断言；
  不把四轮相同场景计为 768 个独立合同。每轮 249 个预期请求，除 ETA 外逐字比对诊断的
  子集为宿主 16、guest 20，其他仅比对路径要求的输出。另有 10,922 种分块、15,360 次定向变异、
  短写、取消、候选模型等，界限及逐项例外见 [COVERAGE](COVERAGE.md)。
- 每种布局/架构均在 `RLIMIT_NOFILE=24` 下连续下载 64 个文件，验证断管退出 2、
  上传读错 4、SIGTERM 时只留下已写 4 B 且关闭连接，以及收到 200/206/416 前
  另一程序替换同名文件时拒绝并保留新内容。共享版用**同一份 ELF 两个进程**
  分别启动本地 HTTP/HTTPS 服务端和 wget，逐字核对 66,304 B，服务仍在。
- 6 个受控根状态（基线；两版启用及各自恢复；实验性 provider）各跑 HTTP、HTTPS。
  每组严格核对 9 个请求。真 guest `apk-mbedtls 3.0.5-r3` 的
  `io_url_wget.c` 启动 `wget -q -T 7 URL -O -`，只有 exec 桥经私有 PATH
  映射到同根的 QEMU 下载 ELF。只查询回环签名索引，**不做 update/install**。
  有临时公钥须返回准确包名、版本且无警告；移走公钥也可能退出 0，所以另要求
  空结果和 `UNTRUSTED signature`。HTTPS 临时信任根只进一次性副本并在压缩前删除。
- `/sbin/sysupgrade:374` 只取 `wget -O<file> URL` 调用形状，目的地为临时普通
  文本，校验 200/404、错误退出及旧输出不被覆盖；**从未运行升级**。
  实际 ucode、原模块和原库运行从锁定 owut 提取的 HTTP 函数，外层日志及进度由
  夹具替代，核对 GET/HEAD/POST/重定向的状态、方法、content_read、文件与实际线序。
  不运行 owut 主程序、不连接外网、不把它算作 Rust 性能。仓库
  `tools/mt7981b/deploy-datapath-combo.sh:390–391` 的安静探针仍有兼容入口；
  仅在本地测选项语义，不执行部署脚本。

## 依赖消除账本

[静态清点](inventory.json)核验 165 包、1,151 个文件/链接、173 个 ELF。
除所有 `DT_NEEDED`、动态符号与包 depends/provides，还查了链接、脚本和二进制
字面量、`uclient_new_ssl_context` 的运行时加载、压缩根与真实消费者。
不是对未来第三方包、字符串动态构造或完整设备启动的封闭世界证明。

|对象|状态|依据与边界|
|---|---|---|
|下载命令 C → libuclient → uloop/ustream/SSL 加载|Bypassed；在独立实验 provider 中旧命令 Removed|新的 AArch64 静态入口不调用旧库、blobmsg 头转换或 1 ms 回调链。常规选装包仍 Retained 旧命令作为独立恢复件。临时同名 provider 在实际 APK 事务后遍历根确认原 20,524 B 命令散列不存在；只证明这个用户空间候选，不证明可安全取消恢复。|
|`libuclient20201210` / `ucode-mod-uclient` / `owut`|Retained，非 Removable|两个直接 ELF 消费者分别是命令与 `/usr/lib/ucode/uclient.so`。另一个消费者仍导入 18 个 API；owut 的包依赖和运行时 import 都在。不能再减 24,578 B DSO 或 16,386 B 模块。|
|`libubox20260213`、`libustream-mbedtls20201210`、mbedTLS、CA|下载路径前几项 Bypassed；全局 Retained|旧库仍需 libubox、运行时加载 libustream；luci-ssl 与 apk-mbedtls 的包依赖和 TLS 使用也仍在。CA 是新旧共同需要，不删。|
|`wget-any`、`uclient-fetch-any`、Shell 与 ucode|Retained|保留现有 wget alternatives、apk 外部子进程、sysupgrade shell、VM 调用和标准输出管道。实验 provider 仍实际提供 `wget-any`。一次性选择器另用 BusyBox applet，无常驻状态。未发现主线 Rust 业务中可直接改为库调用的下载子进程；**实际减少的外部进程数为 0**。|
|TLS、日志、编码和缓冲|共享代码，按布局增加静态代码|两份锁文件对应的 31 个注册表包版本与 httpd 集合相同（包括构建和非目标包，非“31 个都链接”）。客户端没有新增第三方版本。复用 RPCD 的 Base64、ubus 的 MD5、platform 和既有 ring/rustls；不动 DNS 热路径。单独 ELF 会重复 TLS 机器码，共享版不复制 daemon 状态。|
|命令回退与签名|已验证有回退配置的限定操作；**无回退不标 Verified**|真实 SDK add/del，主机和 BusyBox 选择，独立恢复件、错误散列、无执行位、替代入口、复制与硬链接、原子替换服务器、两次选择和恢复；签名索引正负均过。不宣称设备恢复、断电或包管理器升级通过。|

### 实际成本

静态 ELF：原主线服务端 1,696,088 B；套件 2,007,392 B（增 311,304 B）；
独立命令 1,417,304 B。共享的选择器 APK 为 11,544 B，但**不含**另装的套件；
独立选择器含新命令为 839,823 B。实验 provider 的 APK 为 1,147,969 B，因为它
自行持有一份套件字节。不要用 APK 差值代替镜像差值。

|决定性配置|压缩根 B|较主线 B|
|---|---:|---:|
|主线 HTTP，C 下载|10,236,424|0|
|Rust 共享 + 回退|10,369,892|+133,468|
|Rust 独立 + 回退|10,920,924|+684,500|
|共享，仅原生命令的实验 provider|10,358,140|+121,716|

在相同恢复策略下共享比独立少 **551,032 B**，高于预先预测的 150 KiB。
共享版回退相对实际实验 provider 净 **11,752 B**，其中也含 ownership、依赖及
清单变化；仅按同元数据文件比较为 11,680 B，独立版 11,804 B。与未改的公开
重压根 10,206,456 B 相比，主线服务器本身另增 29,968 B，这不是本次客户端成本。

九种根状态用同一公开 v0.4.1 背景，排除设备节点 dev/console，正常化时间、root
所有者、无 xattr，SDK `mksquashfs4` XZ 9e、256 KiB、无尾填充；四个决定性布局
分别重压两次，长度与 SHA-256 均相同。`public_repack` 不改应用文件；`baseline`
换入共同主线构建的服务器。`*_installed_off` 表示候选供应件已在根上但命令未切换，
不是默认发布。`*_no_recovery_files` 仅对文件做同元数据比较；
`shared_experimental_provider` 用独立 inode 和真实同名新版本所有权，去掉对旧库的
命令包依赖，保留其余消费者。压缩去重不意味着 overlay 安装也可免费复制。
不把这里的受控重压称为完整固件、预留闪存、实际写放大或 OTA 净收益。

另做一次[关联组件对照](neighbors.json)，把**同次**新旧 RPCD 和默认 HTTPD
同时代入同一根，避免把 Base64 移动和 ubus 变化免费化。RPCD 1,274,112 →
1,270,016 B，默认 HTTPD 1,696,088 → 1,696,088 B；两者散列都改变。
[ACK 提示前](neighbors-before-hint.json)的 RPCD 从 1,265,920 变为 1,270,016 B，
[续传修正前](neighbors-before-resume.json)则是 1,270,016 → 1,270,016 B；
三次候选散列一致，变的是重新编译的基点。差额从 +4,096 到 0 再到 −4,096 B，
不把它归因于提取 Base64，也不能保证不同构建环境总是零增长。
压缩根 10,234,436 → 10,234,704 B（+268）；再启用共享版加回退为 10,368,200 B，
较该组原版净 +133,764 B。它与主表是**不同对照，不能相加**。没有证据把其中
的微小压缩差当作固定成本或归因于某个函数。此前[同源服务器](matrix-borrow.json)
相对[提示前](matrix-before-hint.json)也有不同哈希和 148 B 重压差异；已证的是同批
输入**重复压缩**一致，不是跨构建目录 ELF 必然逐字相同。

## 结果与反例

冻结方案先于实现；保留首次完整系列和所有后续完整系列，不择优。
每个负载每布局 7 轮交替 ABBA/BAAB，独立子进程 wait4、单调时钟、峰值 RSS；
服务端在计时子进程以外，先单独核对负载与结果，每个 POST 再核对实际内容。
启用分配跟踪或 guest 日志时不计时。host 对照是固定源码优化 `-Os`、动态
libubox/libuclient/ustream-OpenSSL；不是板端 mbedTLS。TLS 负载固定 TLS 1.2、
ECDHE-RSA-AES128-GCM-SHA256、相同临时信任与全新进程。HTTP 的 host C 默认读
**主机** CA，包含其初始化，不隔离出某一个算法的份额。SDK 侧直接执行发布 ELF；
guest 的日志只用于计数，绝不用 QEMU 墙钟代表 A53。

- [逐行数据](MEASUREMENTS.md)包括每个未过门槛的负载。16 个布局/负载组合里
  CPU 11 项、墙钟 10 项通过本次主机计时判据，二者均通过的是 9 项。
  共享版明文 GET 4 KiB 墙钟中位数 17.36 → 1.95 ms，配对 −88.50%；
  独立版 17.34 → 1.85 ms，配对 −89.33%。4 MiB 明文定长 CPU 共享版
  21.30 → 2.36 ms，配对 −89.125%；独立版 23.02 → 2.11 ms，配对 −90.81%。
  这次两版均达到前述定长 4 KiB 墙时减少 ≥1 ms 与 4 MiB CPU 减少 ≥10% 的预测。
  不能推及分块传输（两版 CPU 均未过），也不把同一预测变成跨主机保证。
  [续传修正前](bench-before-resume.json)同侧重复波动较大，当时只有共享版 TLS 4 KiB
  的 CPU 和墙时过线。两轮并非只改变续传逻辑的隔离计时，不据此声称修正带来加速。
- 发布 C 与共享 Rust 的 guest 明文 4 MiB stdout 成功写次数 16,384 → 265，
  分块 17,392 → 1,286，均超过 8× 预测；HTTP 默认 CA bundle 打开次数 1 → 0
  （发布根 bundle 为 181,603 B）。主机明文 GET 4 MiB 堆峰 1,200,272 → 18,062 B，
  共享 RSS 中位 5,760 → 1,598 KiB；POST 4 KiB 与 4 MiB 两端实测堆峰各自
  相同，不能由此声称 C 必然缓冲全部上传或 Rust 解决了已测的 C 内存增长。
- **TLS 4 MiB 并非全面改进。** 共享版 CPU 16.68 → 4.47 ms，配对 −69.715%，未过，
  墙时 18.82 → 6.22 ms，配对 −60.25%，未过；独立版墙时
  18.80 → 5.77 ms，配对 −68.466%，通过。主机共享峰值堆 617,008 → 79,199 B、
  峰值 RSS 中位 5,632 → 2,880 KiB，而累计分配 **939,282 → 5,862,647 B**。
  rustls 0.23.47 的 `CommonState::take_received_plaintext` 仍有逐记录所有权成本
  （分窗大小也影响分配），其 unbuffered 路径也用同一队列；未自行实现 TLS 或改动其
  内部安全边界。分配次数与累计字节不可互换，峰值也不能推导 PSS/COW 或长期增长。

### 实验怎样改变了实现

1. 第一份[完整系列](before-vectors.json)的共享 TLS 4 KiB 墙钟 12.17 → 47.46 ms，
   4 MiB 20.09 → 91.83 ms，**方向明确地变慢**。临时重建同一源码树的原版、
   TCP_NODELAY、向量写以及二者兼用，[分阶段观测](tls-probe.json)表明：默认服务端、
   4 KiB 场景下，服务端握手阶段中位数分别为 44,260 / 2,163 / 1,431 / 1,482 µs。
   Rust 的默认 `Write::write_vectored` 只交出首个非空片段。改成完整转交 rustls
   的向量而不是全局关 Nagle，[下一组](vectors.json) 4 KiB 降到 3.95 ms，
   但这次相对 C 的墙钟差未过预设噪声门槛，且大包仍慢。
2. 发现第二个读窗没有业务价值，改借 rustls 已有窗、普通 TCP 只保留一个窗，
   消费成功才更新状态。[借用版](borrow.json)共享 TLS 4 MiB 诊断峰值
   95,323 → 79,199 B，但累计分配仍随记录增长。最后还把地址候选枚举从克隆
   resolver 的拥有型迭代器改为只克隆借用游标。各版编译物与系统负载可能不同；
   不把跨轮时差冒充隔离过的边际收益。另存[借用版镜像](matrix-borrow.json)。
3. 剩余长尾不是首个握手问题的简单重复。继续用 [向量写](body-tail-vectors.json)、
   [借用](body-tail-borrow.json)和[提示前](body-tail-before-hint.json)分别对照文件与空设备、
   对齐与非对齐、服务器 Nagle 开关。向量写版 4 MiB 到 /dev/null，服务器 sendall
   返回至子进程结束的中位数，共享/独立 45,158/46,125 µs；只改**测试服务器**
   TCP_NODELAY 后为 435/306 µs。对齐并未稳定消除；这支持包调度解释，
   不是内核归因证明。另试[两种客户端 ACK 提示](tail-probe.json)：每次读等待
   都提示会添加潜在的每次 poll 系统调用；只在最后窗口跨界提示又留下文件场景
   42,541 µs 的中位尾部。因此都不纳入生产，也不改冻结基准。此时独立版 TLS 4 MiB
   墙时配对 **+119.32%**，是明确回归；共享版 21.53 → 49.32 ms，方向未过门槛。
4. [有界试验](edge-probe.json)把提示收敛到**只在跨过最后 16/32/64 KiB 边界后，
   第一次确实要等网络读取时**。观察“sendall 返回到子进程退出 ≥35 ms”的次数；
   35 ms 是事后用来描述这簇停顿的阈值，不是 ABBA 判据。默认测试服务器，
   TLS 1.2 标准 4 MiB 到 /dev/null，无提示 Rust 对照和三种边界各 7 次，分别 4/5/5/0。
   64 KiB 并非普适常量；再用[留出负载](edge-holdout.json)检查 TLS 1.2 的
   256 KiB、2 MiB 和 TLS 1.3 的 4、8 MiB。默认服务器 × 两种尾长 × 两种输出
   × 4 种负载 × 7 次，无提示 Rust 对照 31/112、64 KiB 版 1/112，仍有一例，不能称为根除。
   首次留出试跑未生成完整结果：子进程可能在服务器线程记录结束时刻前退出；
   加事件同步后才取两端时间，保留原始时间戳和有符号差，不给客户端附加等待成本。
   由此选择限定版，仅用于 Linux 下有已知长度的大 TLS 响应，至多一次
   `TCP_QUICKACK` 提示，不切换常驻策略，不依赖调用成功。
   在真实 SDK 命令上[故意延后最后 32 B](edge-observed.json)，核对两种入口的
   guest 事件及完整输出；大定长 TLS 各触发一次成功调用（等号后为 syscall 返回值），
   明文、4 KiB TLS 与 chunked TLS 均未触发。[提示前 Rust 对照](edge-negative.json)
   两套均为零。负对照可用 `51ffe25d90aba11b2bab47a69d1ec90c1c3f1a63`
   源码按相同 SDK 参数另建两个 ELF，再把本版本的 `edge_observe.py`
   复制进旧检出树的 `tools/uclient/`，从旧树根执行 `python3 -B tools/uclient/edge_observe.py
   --before --root "$PUBLIC_ROOT" --qemu "$QEMU"`。`PUBLIC_ROOT` 是公开根镜像的
   私有解压副本（同 `reproduce.py` 的 `unsquashfs4` 参数），不是设备。
   [最终分段](body-tail.json)里，TLS 1.2、标准 4 MiB、默认服务器及空设备，
   共享/独立 drain 中位数 210/241 µs。两版各 2 种对齐 × 2 种输出 × 2 种服务器
   × 7 次，分别 1/56 达到 35 ms；默认服务器、空设备仍各有一次 42,795/40,665 µs
   的长尾。该分段不是完整命令，不能替代 ABBA 结论。
   有界主机现象不能替代不同 MTU、带宽时延积、丢包和实际 ACK 成本验证。
   [续传修正前完整测量](bench-before-resume.json)、[根](matrix-before-resume.json)、
   [邻接](neighbors-before-resume.json)与[尾部](body-tail-before-resume.json)，以及
   [ACK 提示前完整测量](bench-before-hint.json)、[根](matrix-before-hint.json)、
   [邻接](neighbors-before-hint.json)与[尾部](body-tail-before-hint.json)一并保留。

## 复现

使用无凭据、允许本机 loopback 的 Linux 构建环境和完整 Git 历史（须含上述基线及
本分支历史树，不能只取最终 diff）。预装项目固定 rustc 1.100.1、huacnlee/cargo
0.103.0-1、rustfmt、Clippy、AArch64 musl 标准库、已缓存锁定依赖。实测 x86-64
glibc 2.41、GCC 14.2、Python 3.12.16（ssl 报 OpenSSL 3.5.9）、系统 OpenSSL 3.5.10、
QEMU 10.0.13；另需 GNU tar、
zstd、binutils、libssl 开发文件、prlimit、glibc libmemusage.so 与普通磁盘上的
空输出目录名（SDK apk 不能用某些 tmpfs）。操作不需要外网、sudo、binfmt 或 chroot。

1. 取[项目 v0.4.1](../../releases/v0.4.1.md) 的 AX3000T sysupgrade 归档，
   `tar xOf "$V041" sysupgrade-xiaomi_mi-router-ax3000t/root > "$WORK/v041.sq"`；
   SquashFS 散列须为 `c45689d41e3de807aeefd69b91e5b479a5f6e0938053b91901e905670d8d7ec6`。
   `SDK` 为官方 25.12.6 mediatek/filogic GCC 14.3.0 SDK 的 staging_dir，
   `QEMU` 为 qemu-aarch64 绝对路径；可用 `--host` 单独指定同版 staging_dir/host。
2. `SRC` 预置 OpenWrt 的 `uclient-2026.06.07~daad21fa.tar.zst`、
   `libubox-2026.06.19~7dd12784.tar.zst`、`ustream-ssl-2026.03.01~99f1c0db.tar.zst`，
   三者按 [control.py](../../../tools/uclient/control.py) 核对源码哈希。
3. 在仓库根执行下方命令。`OUT` 必须尚不存在。仅复验当前实现可去掉 `--probe`；
   它额外重建历史诊断和留出复测，依赖原 PR 提交历史。主程序的门槛不靠这些重建通过。

```sh
python3 -B tools/uclient/reproduce.py --source "$SRC" --sdk "$SDK" \
  --image "$WORK/v041.sq" --qemu "$QEMU" --out "$OUT" --probe
```

脚本检查工具链、格式、Clippy、主机和 SDK 测试，构建四个下载入口、C 对照、
主线及候选邻接组件，运行上述回环、真实消费、选择恢复、压缩和计时。
`OUT/series.log` 保存逐项计时，`host.json`、`suite-host.json`、
`guest.json`、`suite-guest.json` 保存逐轮用例。`cases.tsv` 的退出码是 Rust 必须
达到的结果；原 C 特定的同步证书拒绝另存于每轮 `c_early_rejections`，详见
[COVERAGE](COVERAGE.md)。`--probe` 另用两种布局分别复核三类证书，每类 120 对，
输出 `guest-control-probe.json` 和 `suite-guest-control-probe.json`，不计入 192 条。
[最终尾部分段](body-tail.json)不参与 ABBA 判定。临时根、密钥和测试证书自动清除。
`python3 -B tools/uclient/report.py "$OUT"` 可从原始样本重算门槛并生成实测表。
如结果有出入，先核对 SDK、Cargo 标识、ELF 哈希、CA 和调度差异，不删除失败样本。

## 并行开发边界

实查 #35 `4079b9b7eb46c2be585468b47ba2b99342de8bad`、#36
`c26ca4b0447907c230d360719d353700449941de` 在同一主线基点与本 PR 的交集。
按 `Makefile`、`docs/decisions/README.md`、`tools/owrt-tools/src/rust_check.rs`
顺序对三份共享文件做三方重放。重验时在临时目录为每种排列都从该基点取原文件，
依排列为每个 PR 的修改文件执行 `git merge-file -p 当前副本 固定基点 该头版本`，
只用成功的 stdout 作下一步副本。三文件按上述顺序直接拼接，六种应用次序均无冲突，
SHA-256 都是 `c4702ccc7304cb9e41237635313a3c150e5bd3d3e484670128e9bb201c494fa0`。
没有改任何其他分支。这里只核与下载 PR 的文件交集，不是另外两项间的全量合并测试，
不证明联合固件体积、编译、ABI 或整机行为；改头需再查。

## 上线前仍需验证

没有真机、整机虚拟启动、带签名发布、部署或合并。遵守
[发布流程](../../RELEASE.md)与[恢复边界](../../RUNBOOK_AX3000T_RECOVERY.md)。
本地 Linux 环境对已有 UnixListener 测试返回 EPERM；rpcd 98/98 通过，ubus 83/87、
httpd 101/102 的其余原测试失败，未跳过或放宽。新代码用既有锁定依赖，没有新增
注册表包；未声称完成新一轮在线依赖公告审查或跨架构 Miri。进一步要求：

- 在正式 CI 和独立验收里重新构建、检查关联 ELF 和发布散列，不擅改参考值；
  发布的 dnsmasq 独立冻结，与本次 ubus 修改分开处理。第三方 C/VM 使用者需另做清点。
- 由获授权者在可恢复、已签名的隔离镜像上验证启动早期、时钟/证书轮换、实际软件源、
  镜像获取与包管理器恢复。需分别验证真实 PATH、alternatives、切换时中断、断电、
  overlay 空间与 copy-up、包升级后恢复；不应把本 PR 包直接安装在设备上。
- 板上量冷/热启动、CPU、真实 RSS/PSS 与并发下载下的内存/FD 峰值，弱网 IPv4/IPv6、
  DNS、代理、重连、丢包、真实闪存写入、尾延迟和供电热约束。这里没有 A53 周期、
  净吞吐、功耗、系统启动或整机内存节省数字；这些不能由 host 或 QEMU 推算。
