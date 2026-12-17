# 合同与验证覆盖

基线、依赖图和实验边界见 [README](README.md)。这里的分母是
[原始定义清单](functions.tsv)的 **139** 个函数（6 个 .c、4 个 .h，含
进度与 VM 绑定；文件散列见 [inventory.json](inventory.json)），
不是声称执行过每一条 C 分支。`inventory.py` 用已核验源码包逐文件比对，
检查每个顶格定义和人工分类计数；源版本改变须重审，不能复用本清单。另检查了
上游 CMakeLists、示例 `uclient-test.uc`、tests 夹具、libubox 的 usock/ustream、
ustream-ssl 的两个后端及 apk、owut、sysupgrade 的下载调用边界。这里不把源码检查、
模型、真实入口差分、SDK/QEMU、整机验收相互折算。

## 定义到行为

下表模块路径相对 `components/uclient/src`。名称见 [cases.tsv](cases.tsv)：
`differential` 是原 C 与 Rust 分别满足独立断言，并比对请求记录；
`differential-file-delta` 同样实跑两端、逐字比对请求、校验相同状态和 stdout，
但分别锁定两个输出文件内容（如下述较短 GET）；`native-control`
是**只运行新实现**的收紧策略或故障控制。最后两列为 1 才另逐字
比较 stderr（只去掉 ETA 时钟），不是全量日志相等。每条都检查退出、stdout 与
目录最终文件内容；有 peer 的包括方法、目标、字段顺序和解码后的上传体；Digest 的
随机 cnonce 用独立公式核验，不直接比较随机值。HTTP 物理分片、TCP 分组以及
不同系统库的错误翻译不在相等范围内。两种 ELF 的用例集合、退出、请求数、类型
及 stderr 断言范围必须一致。

|组/函数数|原职责与 Rust 归属|可执行证据；保留边界|
|---|---|---|
|O 3|选项、usage、入口 → `cli/options.rs`、`cli/mod.rs`|`usage` 至 `bad-url`、`permutation`、`long-prefix`、`wget-apk`；19 个长选项、`46cO:P:qsT:U:vY:`，不是 GNU wget 全集|
|P 7|进度、宽度、速率、完成 → `cli/progress.rs`、`connect::Observer`|`status-lines`、`status-file`、`spider`；独立一秒 tick，不证明所有终端宽度、暂停、宽字符或 ETA 舍入一致|
|L 5|日志与退出 → `Error`、`cli::Failure`|`verbose-404`、`redaction`、`sink-error`、`short`、`tls-*`；省掉 C 库调试文本和可能泄露凭据的诊断|
|U 5|地址、认证字段、解码和 setter → `url.rs`|`url-auth`、`ipv6-*`、`get-ok?*`、`validation_is_before_io_and_diagnostics_are_redacted`|
|N 7|连接、地址族、查询端点 → `connect.rs`、`Response`|`v4-last`、`v6-wrong-family`、`ipv6-*`、双栈 localhost、候选枚举、地址查询；不证明真实 DNS 时限或丢包下的竞速次序|
|X 3|代理选择与请求目标 → `cli/options.rs`、`request.rs`|`proxy-0..5`、`proxy-basic`、`no-forward-proxy-header`、`tunnel-*`；回环代理仅接受本测试，绝不实际转发|
|T 11|CA、握手、TLS 回调 → `tls.rs`、`Wire::encrypt`|可信根、缺根、缺中间、过期、错名、PEM/DER、重复 CA、空库、TLS 1.2/1.3、限套件、直连和隧道内外两层 TLS；不代替公网 PKI 或真实设备时钟|
|A 17|Basic、Digest、随机数、编码 → `auth.rs`|`auth-*`、`no-upload-retry`、`url-auth`、RFC 2617 已知应答、引号与不支持算法；Base64 用 rpcd 原实现，MD5 仅用于兼容摘要|
|Q 11|请求构造、字段、方法、上传 → `Request`、`send_body`|13 个 `method-*`、7 个 `body-*`、`--post-file*`、`--body-file*`、`reserved-*`、短写、间断读和窗口边界；不模拟上游 ACK 级回调；Linux 传输提示的 8 × 4 种长度/步长组合及两个边界见 `connect::tests::at_most_one_ack_hint_per_large_fixed_body`|
|D 3|Location 和状态转换 → `Url::redirect`、`Client::execute_with`|`redirect-*`、`relative`、`loop-stop`、`new-origin`、`no-downgrade`；头部缺失、未知状态和超限不继续|
|R 6|状态行与头 → `response::Head`、`cli::download`|`status-*`、`get-status/204`、`interim`、`header-limit`、歧义头与 bodyless 枚举|
|B 7|读写就绪、切片、分帧 → `Incoming`、`response::Body`、`cli::copy`|`get-binary`、`get-chunks`、`get-fragment`、`chunk-cut`、`short`、`close`、`extra`、穷举与变异见下|
|F 3|输出、续传、命名 → `cli/output.rs`|`basename-*`、`cwd`、`two-*`、`overwrite`、`resume*`、`complete`、`wrong-offset-*`、`truncate-200*`、`actual-output-range`、`no-unsolicited-416`、三种同名替换|
|E 24|建立/断开、超时、结束、释放、复位 → `Client`、`Socket`、`Cancel`、`Response`|`timeout-*`、`two-*`、取消前/中、drop 读端、低 FD、SIGTERM、重新选择和回退。语义按同步调用和资源所有权验证，不承诺异步 C 回调顺序|
|M 21|VM 注册、对象、SSL、读写和回调 → **原件保留**|真实 VM 经保留绑定运行 owut HTTP 函数中的 GET、HEAD、POST、重定向与释放；不是 21 个函数逐一打点，更不代表跑过 owut 主流程|
|V 6|`pending_bytes` 两层、VM 代理 setter、写就绪、写完成和错误回调 → **原件保留**|源级审查和导入验证；没有包装成同步伪接口。VM 脚本代理配置、大上传写回压、GC 重入、特定错误回调还需将来迁移时单验|

该 DSO 的 23 个实际 `uclient_*` 导出（包括 `uclient_backend_http`，另有工具
函数）及两个消费者各自 18 个导入逐名列在 inventory。另扫全根的非前缀辅助导出
`base64_encode`、`bin_to_hex`、`http_digest_calculate_auth_hash`、
`http_digest_calculate_response`，只有该 DSO 导出且未见外部未定义导入；这不能排除
运行时按字符串查找，亦不把 ELF 初始化/终结符号当 API。新 API 不是同名 C ABI：
`new/set_url/set_proxy_url/set_timeout` → `Url/Request/Client`；
`connect/request/disconnect/free` → `execute[_with]`、`Cancel`、drop；
`set_header/reset_headers/set_request_type/write` → 每次独立构造并消费 `Request`；
`read/get_addr/get_url_filename/http_redirect` → `Response` 的 `Read/BufRead`、
端点、`Url::filename` 与重定向策略；`urldecode/strerror` → 内部严格解码和
带类型的错误；`new_ssl_context/set_ssl_ctx` → `Tls`，不暴露原生插件指针；
地址族 → `Family`。保留后端对象、VM/uloop、`pending_bytes` 和 C 结构体的理由
见 [0043](../../decisions/0043-native-uclient.md)。

## 关键路径和已知差异

- 入口仅指 OpenWrt 的 wget 别名。允许选项与 URL 交错，支持合并短选项、
  `--`、长选项唯一前缀、多个 URL、相对 `-P`、原始文件名和 body 字节。
  超时是十进制整数秒，0 用默认 30 秒，溢出/非法不交给 atoi；没有新的重试开关。
  多 URL 保留首次失败，显式 `-O` 共享输出，默认名分别排他创建。`-c` 加多个 URL
  加同一普通输出文件有歧义，拒绝。路径不展开 shell。仅显式、非续传的 `-O`
  允许按调用者指定的传统文件语义覆盖。隐式名拒绝跟随符号链接，空名、点和双点
  改为 index.html；文件名可能仍含查询，敏感请求应显式指定输出。参数隐藏不等于
  抹去父进程、环境、文件名、URL 路径和所有内存。安静模式不承诺错误文案一致，
  唯一例外是证书被拒：与原版一样，`-q` 下仍输出 `SSL verify error: <原因>`，
  过期、吊销、不受信任沿用 mbedTLS 后端文案；另加原版没有的“尚未生效”，
  路由器时钟未同步时最常见。域名不符只在非安静模式说明。见 `tls-expired`、
  `tls-chain` 和 `refusals_name_the_failed_check`。
- URL 使用小写 http(s)://、ASCII DNS 主机或方括号 IPv6、有效端口及 UTF-8 目标；
  不做 IDNA、zone id、FTP、空格/反斜线容错。只解码 userinfo；fragment 不发出。
  保留 libuclient 的相对路径追加约定（双斜线仍是根路径），不声称通用浏览器 URL
  解析。仅 CLI 取小写 `http_proxy` / `https_proxy`，按上游不解释 NO_PROXY；
  禁用代理后忽略。启用时两者均预先校验，因此无效但未用的代理也可能令命令失败。
  CONNECT 是有意收紧：不将未验证源站的 HTTPS URL 当明文代理目标，代理须支持隧道。
  只给代理发送它的 Basic 凭据或明确的 Proxy-Authorization，不自动重试 407。
- `301/302/303/307/308` 最多 10 跳，303 非 HEAD 变 GET。其余按原实现保持方法但
  **不**重发已消费的上传；因此不是保证请求体重放的通用 307/308 客户端。重定向不
  允许 HTTPS 降级、对端注入凭据或多个 Location。跨源清除原字段（含认证、Cookie、
  自定义头和 Range）与源凭据；调用方需要跨站保留字段时应禁用自动跟随并另建请求。
  401 仅对无实体方法且没有显式认证头者每跳最多重试一次；Basic 凭据 ≤512 B，
  Digest 为 MD5、qop=auth、用户名 ≤256 B，不把不支持的 Digest 降为 Basic。
- 默认 CA 在实际 TLS 连接才加载，读 `/etc/ssl/certs/*.crt` 或用户提供的 CA 列表
  （非追加默认根）。PEM 包中不能作为 anchor 的证书不增加信任，空集、不可读/坏格式、
  超过 1024 文件或总计 4 MiB 均拒绝；可复用 `Tls` 缓存，文件更新后由调用者 `reload`。
  rustls/webpki 与 mbedTLS/OpenSSL 的名称、签名、链和算法支持不完全相同。
  `--ciphers` 仅允许 ring 已支持的明确套件，未知项不会扩展集合，全部未知则失败；
  不支持任意 OpenSSL cipher 表达式、自定义 C SSL context、客户端私钥 API、
  降级到明文或自动选择 C。明确的旧式跳过选项边界见 ADR。
- 默认连接与请求各有 30 秒预算，正文按已消费字节重置空闲时限；DNS 沿用系统
  同步解析，不在候选连接计时内。最多 8 个同时候选、双栈先 IPv6、250 ms 交错，
  当前全部失败则立即继续；候选上限不是解析器内部内存上限。仅可取消的等待最多
  50 ms 检查一次，另加调度延迟。阻塞的 DNS、文件、调用者读写与事件回调不可抢占；
  这些时限不是整个程序的保证。未设置固定下载总量或总传输秒数，可靠的上限仍取决于
  调用者、文件系统和远端持续供数。
- 仅 HTTP/1.x。响应头和各自的 trailer 总量各 64 KiB，单行 8 KiB，最多 256 字段，
  最多 8 次临时响应；不接受 101、矛盾长度或不支持的传输编码。正文不做解压。
  非 HEAD、非无体响应没有长度和合法 chunk 终止时可输出前缀，但断开不能宣称完整。
  发送保留字段 Host / Content-Length / Transfer-Encoding 归传输层；CLI 无实体却
  指定 Content-Type、重复上传、方法不接受实体或续传时再指定 Range 均拒绝。
- 200/204 普通成功；206 只在**最后一跳有本地续传依据**时接受匹配当前 offset、
  总大小和实际字节数（HEAD 没有正文）的完整剩余区间。416 同样需要最后一跳的
  续传依据，还须有 `bytes */N` 且 N 与未变的已有文件长度相符；长度不是
  内容身份或 ETag 证明。GET 续传遇 204 仅再发一次不带 Range 的原请求：
  发现隐式旧文件时拒绝覆盖（实测原命令 3），显式 `-O` 才能替换。检查打开对象的
  dev/ino/长度/mtime/ctime，不能替代与主动写入者同步。无 fsync、断电事务或失败后
  自动清理；与原流式接口一样挂起或中断可能留下前缀。其余状态（包括 201）CLI
  视为 HTTP 失败；库调用者能读取最终状态而不限于 200。
- 返回码：0 完成；1 参数、地址或 cipher 配置；2 写出；3 打开输出；4 传输、上传、
  解析、超时或早断；5 证书/主机名；8 HTTP、恢复、认证或重定向。对照中一次 host
  OpenSSL 验过期证书时同步回报错误，导致 `uclient-fetch.c:950–957` 在进入 uloop 前
  返回 4 而非通常的 5。另做 3 类证书 × TLS 1.2/1.3 × 80 次：480 次均无应用请求，
  其中 1 次 1.3 缺根同样提前返回 4。用此前 C 对照再做[480 次独立复验](control-probe.json)（`--probe`），
  全部返回 5，仍无应用请求；不能以稀有分支未出现否定上一轮，也不把上轮频率当成稳定概率。
  在 `cc3d5b54` 上，SDK/QEMU 也实测到同一 C 控制流：验证失败在
  `init_request` 内就已报告，未走 `uclient-fetch.c:525–529` 的通常回调。
  发布根 `bin/uclient-fetch` SHA-256 固定为
  `899a27bc08f58cb302ddba34ab09d0e66143cb85f3f3938681cf42379657f13c`。
  在续传修正前（`65a14074`，[对应 ELF](matrix-before-resume.json)），
  从 v0.4.1 SquashFS 新解包，在[独立](guest-control-probe.json)和
  [共享](suite-guest-control-probe.json)布局分别与其配对。每类 120 对，
  按缺中间证书、过期、缺根顺序，C 提前返回 4 的次数分别为 **1、3、0** 和
  **2、4、0**；其余 710 次 C 均为 5。另一次独立复核的缺根用例为 1/80，
  诊断与缺中间证书逐字相同；它不计入上述分母。Rust **720/720 为 5**；双方均无 HTTP
  请求、stdout 或新增文件。两种布局是重复验证，不代表 720 种合同或稳定概率。
  本次续传修正后，四臂主表都实测三类拒绝，未触发 C 提前返回分支；
  不把先前的 720 对计入新 ELF。`--probe` 运行相同门禁，次数不是通过条件。

  仅在上述三例、原 C 对照、预期 5 实际 4 时，逐字核对两行 stderr（含末尾换行）：

  |对照|第一行 `SSL verify error: ` 后的原因|第二行 `Failed to send request: ` 后的文本|
  |---|---|---|
  |host OpenSSL / glibc|过期 `certificate has expired`；其余 `unable to get local issuer certificate`|`Unknown error -1`|
  |guest mbedTLS / musl|过期 `certificate has expired`；其余 `certificate is self-signed or not signed by a trusted CA`|`No error information`|

  `ustream-mbedtls.c:466–477` 决定原因，`uclient-http.c:980–990` 报告验证失败。
  单臂 JSON 将实测的 4 和完整诊断保存为 `c_early_rejections`，总驱动复核事件后
  再比较布局；`cases.tsv` 仍要求 Rust 为 5、请求数为 0。一般传输错误、无诊断、
  其他用例或 Rust 的 4 均不属此例外。`test_report.py` 逐一注入错误后端、
  不匹配原因、额外输出、请求和文件，检查单臂与汇总门禁，不依赖竞态碰巧出现。

## 续传与请求的绑定

1. **方法与输出。** `-c --method=HEAD` 不改变已经核对的已有文件。隐式
   `/ok` 和显式 `-O file` 都取五字节 `stale`，对端忽略 `bytes=5-` 回 200，
   声明长度 2，HEAD 不送正文。宿主 C/OpenSSL、发布 C/mbedTLS 和两个 Rust
   布局均退出 0，原内容仍为 `stale`。GET 收到 200 与正文 `ok` 时，原 C
   `uclient-fetch.c:124–132,154–168` 从头写却不截短，结果为 `okale`；
   Rust 将它当作完整新对象，**结果必须为 `ok`**。四条配对分别是
   `resume-head-200{,-O}`、`truncate-200{,-O}`。后两项不是字节相同的声称。
   显式输出时夹具另放等长 `ok` 原文件并核对它不变，避免把 C 拿 URL
   基名做 stat 的差异混入对照。独立的 `resume-distinct-head` 不放基名，
   确认 Rust 从实际输出取偏移。没有把该规则扩大到非续传的 `-O`，也没有
   把 HEAD 改成 `--spider`；缺失的目标仍按原输出规则处理。
2. **资格与路由。** 初始资格只在有非零现有长度且成功添加自动 Range 时建立。
   令第 i 跳的资格为 `rᵢ`。同源重定向保留，跨源以新请求继续，
   `rᵢ₊₁ = None`，同时舍弃原字段。认证重发不更换同源请求；
   GET 204 后是独立普通请求，资格也是 None。故任意次跨源后，包括返回原源，
   沿后续重定向都不能恢复资格。它随本跳实际请求进入响应，不再从初始选项推断。
   这是一条按跳数归纳的局部不变量，不证明服务端版本一致或并发文件事务。
3. **真实入口。** 两个独立回环端口 A、B，分别实测 AA、AB、ABA、ABB、AAB。
   依收到请求的先后次序核对方法、每跳 Range 的完整值及个数：
   `++`、`+-`、`+--`、`+--`、`++-`（+ 是唯一 `bytes=5-`，− 是无该字段）。
   每条路线均跑 GET、HEAD × 200、206、416。AA 允许合法 206 续写或 416 确认完成，
   其余路线的 206、416 均须退出 8、保留 `stale`；完整 200 仍可成功。
   另两项 `resume-204-no-range-*` 明确核对回退请求不带 Range，并拒绝随后的
   206、416。共 37 个定向场景，已包含在主表中。常规 CI 还通过
   `cli_resume_uses_the_final_hop_and_keeps_head_metadata_only` 在公开 CLI 入口跑 9 条，
   不把它们重复计入主表。
4. **负对照。** 用修正前 `65a14074fc7e1a07b9ef7e9f23ce7406f0fa848b` 的
   现有四个 Rust 发布档重跑这 37 项，各自 13 通过、24 被新断言拦下：
   8 项 HEAD 200 误截短，16 项在跨源后把 206 或 416 当成成功；修正后分别
   37/37。旧版两个 AArch64 可执行文件散列见[前一轮矩阵](matrix-before-resume.json)。
   正式驱动遇首例立即退出。下面的可选夹具只用于统计旧版命中情况，不修改
   当前门禁。用相同参数在临时检出树构建旧提交。将两种旧 ELF 分别放到
   `$OLD/release/` 和 `$OLD/aarch64-unknown-linux-musl/release/`，
   名为 `uclient-fetch` 和 `httpd-rs`；`C_ORACLE` 是按
   `python3 -B tools/uclient/control.py --source "$SRC" --out "$CTL"`
   新建的 `$CTL/uclient-fetch`，`PUBLIC_ROOT` 是按主驱动解压的公开根副本，
   `QEMU` 见[复现](README.md#复现)。回到本提交仓库根执行，输出每臂
   `8 16 13`，分别为上述两类旧失败、其他通过项。

```sh
PYTHONPATH=tools/uclient python3 -B - "$OLD" "$C_ORACLE" "$PUBLIC_ROOT" "$QEMU" <<'PY'
from pathlib import Path
import hashlib, sys, tempfile
from differential import Matrix, STOCK_SHA, serve, route
old, control, root, qemu = map(Path, sys.argv[1:])
stock = root / "bin/uclient-fetch"
assert hashlib.sha256(stock.read_bytes()).hexdigest() == STOCK_SHA
routes = ("AA", "AB", "ABA", "ABB", "AAB")
cleared = {"resume-head-200", "resume-head-200-O", "resume-distinct-head"}
cleared |= {f"resume-{r}-HEAD-200" for r in routes}
accepted = {f"resume-{r}-{m}-{s}" for r in routes[1:]
            for m in ("GET", "HEAD") for s in (206, 416)}
prefixes = ("resume-head-200", "truncate-200", "resume-A",
            "resume-distinct-head", "resume-204-no-range-")
class Prior(Matrix):
    def case(self, name, *args, **kw):
        if not name.startswith(prefixes):
            return
        try:
            super().case(name, *args, **kw)
        except AssertionError as error:
            reason = "wrong file bytes" if name in cleared else "expected 8, got 0:"
            if not str(error).startswith(f"{name}/native: {reason}"):
                raise
            failed.add(name)

for target, base, runner, tree in [
    ("release", control, None, None),
    ("aarch64-unknown-linux-musl/release", stock, qemu, root),
]:
    for command in ("uclient-fetch", "httpd-rs"):
        failed = set()
        with tempfile.TemporaryDirectory() as tmp, serve(route) as srv:
            m = Prior(base, old / target / command, Path(tmp), runner, tree)
            m.http(srv)
            m.resume_redirects()
            m.controls(srv)
            assert failed == cleared | accepted and len(m.rows) == 13
            print(target, command, len(cleared), len(accepted), len(m.rows))
PY
```

## 有限状态检验

`response::Body` 的固定/分段剩余量为正。每次可消费上界为 min(当前窗口长度, 剩余量)；
消费 n>0 且未超过借用时，剩余严格下降，等于 n 才转完成或 CRLF。零消费不前移，
越界令状态失败。读取下一块只从合法 CRLF 和 size 进入数据；零块须经过 trailer 结束。
先把状态换成 Failed 才尝试可能中断的帧解析，故任何中途错误不会在重读时伪装为 EOF。
这是对单所有者、遵守 Rust I/O 契约的流的归纳论证，**不是**网络活性、内核、密码库
或全程序的机器证明。下面的枚举直接调用生产代码：

1. NUL/LF 两值字母表、1 至 7 字节的每个取值与所有连续分块，读窗 1 B，共 10,922 种；
   两条 43/81 B 完整固定/分块报文的每个二分位置和真前缀，124 组；60 B 种子逐位置
   轮换 256 值，共 15,360 次（含原值），要求完整与 2 B 分窗结果一致且输出有界。
2. 字段、数字、临时响应、块尾和不可逆失败的正负边界；借用窗重复读取、部分消费、
   过量消费；上传覆盖窗口两侧、短写、Interrupted、读错及反复中断时取消/超时。
   IPv4/IPv6 各 0 至 10 个候选、三种族策略共 363 组，核对独立交错模型。
3. `tests/client.rs` 实际套接字与同步通道检查事件、端点、连接释放及取消。进程级
   另见 [operations.json](operations.json)。这不是无界 fuzz 或逐分支覆盖率；
   真实链路拥塞、DNS、SIGKILL、存储和启动边界仍见主报告的验收清单。
