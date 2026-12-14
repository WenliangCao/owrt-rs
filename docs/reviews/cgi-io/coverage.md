# CGI I/O 调查与验证账本

基线 `6254af6a83417186080ee5703ff1077645548ad6`，上游 `31cb3c89`。
这是调用链与差分覆盖，不是全路径穷举，也不是代码行覆盖率。
下列 31 个 C 函数按定义归组：main.c 19、util.c 6、multipart_parser.c 6。
`main.c` 的禁用建目录代码、multipart 未使用的数据接口及调试日志不构成 CGI 需求。
头文件 `util.h` 与 `multipart_parser.h` 分别核对长度、回调原型和所有权。CMake
生产选项 `-Os`，原仓库 cram 只覆盖三个 exec 请求；这次不运行外来命令。

* **H**：[Rust 测试](../../../components/httpd/src/cgi_io/tests.rs)，主机和 Filogic SDK/QEMU。
* **D**：[宿主差分](../../../tools/cgi-io/verify.py) 和 [SDK/QEMU CGI 重放](guest-diff.json)，
  相同的受限文件/命令夹具（后者的固定生产者、哈希程序仍由宿主运行）；
  比较 C、Rust 的退出码和原始 stdout。有效上传再对照单遍重读原型、独立摘要与落盘文件。
* **W**：[独立线协议回放](../../../tools/cgi-io/session.rs)，两端均用匿名 socketpair。
  只替换临时副本的建连点；真实的 HELLO、lookup、invoke、DATA/STATUS 和 CGI 判定。
* **Q**：[包与恢复回放](../../../packaging/cgi-io/check.py)，实际 AArch64 可执行文件，
  非法表单或缺会话，不模拟已登录设备。另有 [BusyBox 回放](../../../packaging/cgi-io/guest.py)，
  在私有临时目录核对目标 sh 与九个外部 applet 的实际选择和恢复。**P**：需要另行授权验证，不能从上述推断。

## 上游函数、状态和实现对应

| 来源 | 迁移与不变量 | 特定证据与剩余范围 |
|---|---|---|
| main:903 `main`；517 `free_charp` | `main.rs → cgi_io::dispatch` 在任何守护进程状态前执行，精确四个 basename；输入输出按请求所有，RAII 替代 cleanup。 | D 四入口 + Q 四链接，正常 httpd 路径跑原测试。非标准子串别名不保留。 |
| main:89 `session_access_cb`、105 `session_access` | `Grant::query` 和 `bridge::access_query` → `Connection`。每次查当前对象；只信成功状态里的一个 `access: true`。先入口后文件；没有从 HTTP 桥继承免鉴权配置。 | H 7 类请求字段，空、错类型、重复、缺终止符、不完整尾。W 5 组第二次查找改变对象 ID，分别允许/拒绝/无 DATA/STATUS 拒绝/连接关闭；传输前已释放。P 真 rpcd 和三方 ACL。 |
| util:86 `postdecode_fields`、138 `postdecode`、257 `urldecode`；main:227 `failure` | `form::prepare/parse/decode/nibble` 共享一份缓冲；正长度且小于 131072。`+`、百分号、原始非 UTF-8 字节、已知字段上限、缺字段。`Failure::respond` 保留状态与明文。 | H 长度、截断、NUL；D 缺字段、错误 MIME、长度、坏转义、latin1。拒绝非标准数字尾和歧义坏字段，不模拟 C 字符串截断。 |
| util:184 `datadup`、199 `canonicalize_path`；main:700 `lookup_executable` | `ubus::file_acl` 的按字节路径和 PATH 搜索由 rpcd、CGI 共用；词法名授权后，文件传输还核对已持有描述符的解析名，见 C5。 | H 额外链接授权的允许/拒绝、规范化、非 UTF-8、rpcd 原测试；D 规范化及文件不存在。P 设备 procfs、块设备名称和自定义链接。 |
| main:444 `init_parser`、488 `main_upload`、300 `header_field`、307 `header_value` | `Parts::start/header`，`boundary/disposition/trim`。按 MIME 识别 1–70 字节边界，每 part 头块 ≤16 KiB；只承认完整 name，不用浏览器文件名决定服务器路径。 | H 引号、缺失、重复、非法、超长、未知字段；D 浏览器风格文件头。无通用 MIME/折行头或 preamble 支持。 |
| multipart:12 `multipart_log`、76 `multipart_parser_init`、102 `_free`、106 `_set_data`、110 `_get_data`、114 `_execute` | 初始行 → 头行 → 内容 → 候选前缀 → 下一段或结束。`Parts::body` 按块交付确定字节，仅跨块候选按字节核对。边界不含 CR，失败前缀不必回溯，未消费的错位字节重新参与扫描。 | H 固定二进制载荷的每个切点、所有正读取窗口、每个严格前缀，及 257 长度 × 5 窗口的确定性随机载荷。`ambiguous_delimiter_suffixes` 比较独立模型的文件内容及未消费余量，1,365 个候选后缀 × 9 窗口。尾部刚好是完整结束符的前缀可独立成帧，但声明长度未满不能发布。不是任意输入的机器证明。 |
| main:338 `data_begin_cb`、361 `data_cb`、399 `data_end_cb` | `receive/scalar/permission/destination`。每个元数据值 ≤4095 字节，先身份、路径许可，固定目录，才建匿名临时文件；只有第一份 filedata 使用前置模式。 | H 四字段全部 24 种排列，8 种发布；单一载荷每个字节前注入断流、末端回写失败、坏权限、空文件、缺会话、无许可、后置字段。 |
| main:137 `checksum`、183 `response`、242 `filecopy` | `Upload::publish`、`Stage::drop`、`Receipt`、`reply/hex`。写入成功的同一数据增量进入 MD5 与 SHA-256；同卷 link 或独占跨卷复制后原子替换。完整读完和固定对象复核前不报告成功。 | H RFC/FIPS `abc`、替换前旧 fd、目录失败不污染；D 18 上传含 15 成功，1 B–4 MiB、填充/读取边界、跨挂载，3 种实现的文件字节/权限/回执及 hashlib。P ENOSPC、断电、overlayfs、SIGKILL 暂名清理。 |
| main:525 `main_download` | `Download::open/send`、`Headers::checked/send`。仅普通或块设备；零长度不发长度头，非零不超过已声明长度；`sendfile` 不可用时从实际偏移继续。 | H 验证在发头后改变文件长度（普通输出与 O_APPEND，后者使 Linux sendfile 回退）；D 21 组下载含拒绝、报头白名单、空文件及大文件；SDK 编译 BLKGETSIZE64 断言。未验证真实设备 ioctl、已部分传输后才切换读取方式；P。 |
| main:625 `main_backup` | `Headers::backup`、`Program::backup/execute`，本地日期与主机名；直接替换为原备份命令，不读取或生成真实配置。 | D 8 组，含 argv、工作目录、二进制模拟归档和响应头；生产者 PID 实验。P 真实归档的权限和内容，非升级验证。 |
| main:744 `main_exec`；util:13 `parse_command` | `form::command`、`Program::prepare/execute`、`platform::httpd::replace_cgi`。分隔空白、反斜杠、按整行再按可执行文件授权。只传单个 NUL 分隔 argv，不走 shell；保留 cwd、stderr=1。 | D 14 组，固定打印程序、命令不存在、空命令、转义空白、多个参数、非 UTF-8、stderr、报头。H 拒绝路径逐次比对；P 第三方程序、重定向与超时。 |

## 交界面

* [真实中继回放](../../../tools/cgi-io/relay.rs)：经四条相对链接、真实 CGI 管道和内存客户端，
  对照 C/Rust 的定长 POST、分块 PUT 及下载/备份/执行，另核对 Rust 在少收最后一个字节时保留旧文件。
  `--relay-control` 把旧版中继单独换回同一个临时 HTTP，要求准确检测先 EOF 时丢失收尾、
  先退出时丢失尾部输出两个反例，再验证修复版。超时场景检查生产者确实启动、未写入
  延时标记，且其专有锁已释放。`cgi::tests::packaged_producers_need_both_exit_and_eof` 让两种顺序也进入常规 CI。
* `components/httpd/src/{main,files,cgi,http,bridge}.rs`：`ScriptSlots` 准入，
  `files::lookup` 与 `cgi::run` 传原链接作为程序名、清空环境并映射请求头，
  `BodyReader` 负责定长/分块请求，`ChildGuard` 负责直接进程。HTTP 不读写 CGI 文件，
  不把上传装入 64 KiB JSON 缓冲。沿用脚本超时及反压；`-t 0` 仍代表禁用脚本超时。
  `-S` 禁止原有出根符号链接时不绕过该限制。没有声明长度且完整 MIME 结束符后
  发生的传输错误无法与正常 CGI EOF 区分，见 0041。
* `components/platform/src/procwait.rs`：从 rpcd 连同三个时序回归原样提取
  `wait/wait_until`；pidfd 等待、50 ms 降级、零预算、早醒、回收时机。rpcd
  不引入第二个收割者，`tools/concurrency/check.sh` 仍跑全部原测试。
* `components/rpcd/src/{session,file,util}.rs` 与 `components/ubus/src/{blob,conn,connect,file_acl,digest}.rs`：
  沿用 `session.access` 的字节对象、有效期和 ACL；不搬进 CGI 进程，不缓存许可。
  `rpcd file.exec` 的有界 JSON 回复与 ACL 先后次序不同，不能用它替代直接流。
  `platform/src/{httpd,unix,clock}.rs` 集中 ABI、SIGPIPE、错误文本和本地日期。
* v0.4.1 的 `www/luci-static/resources/`：`fs.js` 的 read_direct、exec_direct，
  `ui.js` 的浏览器上传及文件选择，`view/system/flash.js` 的 backup、分区下载、
  上传恢复包/固件；`view/attendedsysupgrade/overview.js` 的 multipart PUT、0600
  和 SHA-256。核对 `usr/share/rpcd/acl.d` 的入口范围和对应文件授权，未修改 UI、
  策略或脚本，也未触发升级。第三方客户端和已登录浏览器端到端行为未实测。
* #23 的 165 包清单、#24 的实际执行与筛选区分、#25 的首次与热路径分账、#26 的设备
  验收边界、#27 的源码哈希和 #28 的离线对照是本次输入。#29、#31 的显式选择和
  #30 的同 ELF 分入口是工程先例，未串接其网络路径或借用任何网络性能数据。
