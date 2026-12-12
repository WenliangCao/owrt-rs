# dnsmasq 行为合同

基准是 OpenWrt 打过补丁的 dnsmasq **2.93**（`nodhcpv6` 变体）。除下表外，对外行为与它一致；
源码对应关系见 [DNS_SOURCE_MAP](../dnsmasq/DNS_SOURCE_MAP.md)。

v0.4.1 起镜像默认开启上游容错（对冲重试、熔断、预取）。它改变选择上游的方式和何时查询上游，不改变应答内容；
关闭后（`/etc/owrt-dnsmasq-resilience.conf` 的 `enabled=0`）回到本合同的行为。

## 有意与 C 不同

2026-10-06 由用户逐类确认或按 C 缺陷处理。完整的证据和 C 行号见归档的
[原表](https://github.com/WenliangCao/owrt-rs/blob/archive/docs-20261212/docs/dnsmasq/M5_BEHAVIOR_DIFFERENCES.md)。

**不让一个慢读写方拖住全部服务**

| 场景 | C | Rust |
|---|---|---|
| 配置、hosts 文件是写端未关的 FIFO | 主循环阻塞，DNS/TFTP 和退出都停住 | 分段读取，服务照常 |
| 日志接收方停读 | 写日志时阻塞，TERM 后可能无法退出 | 有界队列，溢出时明确记录；退出最多收尾 100 ms，丢弃未写记录 |
| 抓包 FIFO 停读 | 约第 58 个查询后停住 | 队列上限 256，满后报错并继续服务 |
| 内核邻居表查询迟迟不结束 | 同步等待，主循环停住 | 有界等待，缺失结果走后备路径 |
| 日志 FIFO 断开 | 泄漏旧 fd | 关闭旧 fd |

**不复制 C 的内存错误或损坏报文**

| 场景 | C | Rust |
|---|---|---|
| 第二个空 `conf-file` | 空指针崩溃 | 正常启动 |
| `boot` 空 tag、BOOTP 空条件、PXE 空菜单或 vendor | 接受配置，运行时解引用空指针 | 拒绝配置 |
| `boot` 的文件名或服务器名超过 255 字节、PXE prompt 超过 251 字节 | 长度被截成一字节，选项损坏 | 拒绝配置 |
| 非法 `dns-rr` 十六进制、超过 u16 的 CAA、负的 IPv6 前缀长度、超出 int 的 TFTP/PXE 整数 | 超大分配、越界或未定义行为 | 拒绝配置 |
| 超大 SOA 的缓存副本超过 u16 | 之后返回损坏的应答 | 不缓存，重新询问上游 |
| 合成 PTR 的名字超出 DNS 限制 | 返回损坏的 PTR | 不合成，按正常路由转发 |
| TFTP 协商出零长度块 | 重复发送空数据 | 返回 ERR4 |
| TFTP 单端口模式下同一客户端再次请求 | 发送旧文件数据并泄漏 fd | 发送当前文件 |
| TFTP 到 IPv6 link-local 客户端 | 清掉 scope，传输失败 | 保留 scope |
| TFTP 单端口、绑定 IPv4 | 使用未初始化的源地址 | 使用已验证的接收地址 |

**安全或正确性**

| 场景 | C | Rust |
|---|---|---|
| 合并相同问题的查询 | 忽略 ECS/MAC/Umbrella 身份，可能把一个客户端的结果给另一个 | 身份选项不同就不合并 |
| 同一 TCP 连接上前一个查询带过 EDNS | 后续本地应答残留 OPT | 每个查询独立 |
| 邻居表枚举中途出错 | 保留部分结果 | 只发布完整结果 |
| TFTP 路径含 `..` | 只检查第一处，可被绕过 | 设置了根目录时拒绝任何 `..` 组件 |
| CHAOS NOTIMP 的查询日志 | 可能附加未初始化的 EDE | 不附加 |

**诊断输出**

- `--version` 首行追加 `dnsmasq-rs … (Rust implementation)`。
- 接受 `log-malloc`，但不输出逐次分配记录（用户 2026-10-06 确认）。
- 信号唤醒管道创建失败时继续运行，C 会以退出码 5 结束。

## 已知但未确认意图的差异

2026-10-14 审计时记录，之后没有逐条重测。修改相关代码前先重现：

- 查询名使用向后的压缩指针时，C 会解析并回答；Rust 在 UDP 丢弃、TCP 返回 REFUSED。
- `auth-zone`、`dnssec`、`conntrack`、`enable-dbus` 的部分 `--test` 返回值不同。
- TCP 访问被 ACL 拒绝时，表现为 EOF 还是 RST 可能不同。

同一次审计的另外两条，当前源码已有对应处理和单元测试，但没有重新与 C 对照：

- TCP 查询已缓存的 CNAME，终点命中 `local=` 或 `address=` 时应在本地回答
  （`shared_lookup_preserves_cname_cursor_for_tcp_forward_rules_only`，只覆盖 AAAA）。
- 过期缓存应答附带 EDE 3
  （`configured_cname_to_stale_and_filtered_cache_terminals_return_expected_ede`）。
