# 0041：原生 CGI 复用 HTTP ELF，仍在独立进程内执行

仅限显式选择的 OpenWrt 25.12.6 / AX3000T。**不切换默认 CGI，不发布镜像。**
基准是 `cgi-io 2026.07.21~31cb3c89-r1`、[C3](../contracts/httpd.md)
及 [C5](../contracts/rpcd-plugins.md)。[测试与账本](../reviews/cgi-io/README.md)。

## 边界

`/www/cgi-bin/cgi-{upload,download,backup,exec}` 的四条既有链接不动。HTTP 前端照常
检查、排队、创建并回收独立的 CGI 进程；只由新进程在解析服务器参数前按精确的
`argv[0]` 文件名选择入口。没有在 HTTP 线程中接受文件、执行命令、使用其他请求的会话，
也不引入常驻进程。共享 HTTP ELF 是存储选择，不是服务合并。普通 HTTP、TLS 和
`/ubus` 的授权策略不变，直接调用 `cgi-io` 不启动服务器。

1. 只有 rpcd 的 `session.access` 能授权。先查 `cgi-io` 范围内的入口：
   `upload/write` 或 `download|backup|exec/read`。文件另查 `file` 里的路径和操作。
   执行命令先查规范化的命令行，再按需查找到的可执行文件，**不同于** RPC
   `file.exec` 的顺序。复用同一请求的连接，不复用许可；每次重新解析 session 对象，
   传输前释放连接。连接、lookup、invoke 分别有 500 ms 上限。缺会话、传输失败、
   非成功 STATUS、空回复或非唯一的真 BOOL 均不能给出许可。
2. 上传的有序元数据确定身份、目的文件及权限。按流写入 `/tmp` 匿名文件；写成功的
   同一片段驱动仓库的 RFC 1321 MD5 与已有 ring SHA-256。MD5 只兼容旧字段，绝不鉴权。
   同文件系统链接到随机暂名；不能链接时，独占创建暂名、只复制一次并检查长度与
   同步结果。两者都在描述符上设置权限，一次 rename 发布；检查最终名称的设备号、
   inode、长度和 mtime 与持有的对象一致后才给回执。不启动哈希进程或重开最终路径。
3. 下载从已授权、固定的对象流式输出，保留零长度虚拟文件、块设备查询、
   `sendfile` 和有界顺序读回退。`exec` 不经 shell、不作 ENOEXEC 脚本推断。
   `backup` 只调用原有 `/sbin/sysupgrade --create-backup -`，不修改实现及升级流程。
   固定生产者或已授权命令替换**本次 CGI 的进程映像**，不再另建子进程和中转管道。
   HTTP 的脚本槽、超时、反压、kill/wait 仍覆盖直接生产者，不保证杀掉自行脱离的后代。
4. 原 C CGI 在内部管道 EOF **且**直接生产者退出后才完成。去掉中转后，HTTP 不能再把
   任一个信号当成两个。无解释器、原版相对链接的 `cgi-exec` 和 `cgi-backup` 成功响应
   因此是 C3 的特例：先退出就继续读，先 EOF 就等退出。只用原脚本剩余时限，复用
   `platform::procwait` 的单所有者等待与回收；读错、取消和超时仍中止。其他 CGI 保留
   原来的先到者结束策略。必须与本版 HTTP 配对，不能只替换 CGI 入口。

## 有意差异

| 相对于 C 的决定 | 影响及回归入口 |
|---|---|
| 拒绝含 NUL、坏转义、无效长度、过长或矛盾的头和元数据、filedata 前重复上传会话及不完整的 multipart。只识别确切字段名，支持带引号的合法 boundary；文件里形似边界但后缀不符的字节保留。 | LuCI 正常 POST 和 PUT 使用的格式不变。坏请求不追求逐字节错误文案或原来的静默退出。见 `limits_and_broken_input`、`every_split`、`generated_payloads`、`urlencoded_metadata`。 |
| 解析路径沿用 rpcd 字节规则。与 C5 一样，下载对象、上传父目录若经链接指向另一文件名，对解析名也要授权。使用 `O_PATH` 与 `/proc/self/fd`，不跟随上传末端链接。命令仍按程序名授权，绝不把允许一个 applet 推广为允许整个 BusyBox。 | 只授权别名的第三方 ACL 可能需要调整；缺 procfs 拒绝。已发布 flash ACL 同含 `/proc/mounts` 和 `/proc/*/mounts`。拒绝在切到根目录后含义不明确的相对执行路径。见 `transfer_aliases` 和 `legal_argv`。 |
| 文件模式只接受 1–4 位八进制、数值不超过 0777，默认 0600。第一份 filedata 的路径和权限不受后续字段影响，完整成帧且声明长度读完才发布；不先删除旧文件。 | 相比 C 可更晚提交，跨卷替换要求在旧文件仍存在时容纳新副本，原路径不存在时不代建目录。故障不自动回放；rename 后的失败可能已生效。见 `all_24_metadata_orders`、`input_fault_at_every_byte`、`interrupted_and_denied`、`failed_publication`。 |
| 已承诺响应后不追加下载错误文本；生产者继承 CGI 的 stdout，输入和未请求的 stderr 指向 `/dev/null`，恢复 SIGPIPE 默认动作。备份主机名不适合响应头时用 OpenWrt。 | 若准备 `/dev/null` 或切换工作目录失败，则不执行程序，无响应头时 C3 报 502。非零退出或信号可直接成为 CGI 退出状态，旧父进程通常忽略它；C3 按已发 HTTP 响应处理。下载遇截断退出失败，不重发已传字节。见 `verify.py`、`producer_identity`、C3 relay 测试。 |

不带 CONTENT_LENGTH 的分块上传仍从 CGI 的 stdin 读到 EOF；如果完整 MIME 结束符
已到达，CGI 无法凭 EOF 区分正常结束与之后的 HTTP 分块错误。HTTP 仍关闭不可复用的连接。
回执描述的是提交时的内容，不是对后续写入的锁，也不是掉电持久性证明。匿名文件随
进程退出回收，正常失败清理本次创建的暂名；SIGKILL 发生在暂名建立与 rename 之间可能
遗留 `.cgi-io-<随机值>`。不自动删除目录中不属本次请求的文件。仅在请求之间手动
[选择、恢复](../../packaging/cgi-io/README.md)，不在一个请求执行了一半时改走旧实现。
