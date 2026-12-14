# 调查和验证覆盖账本

口径是固定源树的入口和行为，不是动态行覆盖率。`ubox-2025.10.30~6f78fa49` 的
`validate/validate.c` 有 **55** 个函数定义（44 个规则、11 个支持函数），
`validate/cli.c` 有 **8** 个。下表覆盖全部 63 个定义以及
`libvalidate.h` 的 `DT_INVALID/BOOL/NUMBER/STRING = 0/1/2/3`，不将 C 的
未定义行为或所有可能的 UCI/文件系统状态计作验证完成。

逐一核对的上游文件（SHA-256，解包后）：

* `validate.c` 1,238 行，`60ff41069b90102f5f39f05da39ddc9e2e57c0dbbe1e6b42711ae5a05dabd970`。
* `cli.c` 248 行，`158e5163c88cae5719b1e4b447ee6ea0a63bc5826e06a9c76974edff080c129c`。
* `libvalidate.h` 13 行，`db2d28a78fdf960af64f919b2e827458fa95504b0c8bd7c62c5684a6f41cfd9b`。

## 引擎

对应文件在 [components/uci/src/validate](../../../components/uci/src/validate/)。
“对照”指 [differential.py](../../../tools/validation/differential.py) 的
NUL 分帧输入送入两套解析器，比较**分类和诊断字节**，不是只看布尔值。

| 上游定义（不重复计数） | 新入口 / 约束 | 证据和边界 |
|---|---|---|
| `dt_lookup_function, dt_parse_atom, dt_parse_expr, dt_parse_list` | `parser.rs` 名称穷举；前序子树跨度；先解析整条，最多 30 个显式项 | 裸函数、嵌套、可选参数、空项、尾逗号、未闭合、转义分隔、数字、引号、空白、错误、30/31 边界。不是标准 CSV 或正则语法 |
| `dt_parse, dt_step, dt_call, dt_test_number, dt_test_string` | `check, Rule, Evaluation, literal`；空值在解析前返回；真值和最后成功类型分离 | 字面量、转义、十六进制浮点、闭引号端点、失败分支的已访问状态。嵌入 NUL 仅 Rust API 可构造 |
| `dt_type_or, and, not, neg, list` | 短路、有界跳过子树、按值借用，列表仅以空格/Tab 分割 | 有限模型、生成表达式、空项、缺参、否定前缀、无内部共享游标；不重放嵌套 strtok 的未定义行为 |
| `min, max, range, minlength, maxlength, rangelength` | `scalar.rs` 按 LP64 窄化；长度以字节计 | 端点、溢出、无效参数、非 ASCII、多字节长度、负限值 |
| `integer, uinteger, float, ufloat, bool, string, hexstring` | 进制、符号、C 数字前缀、大小写与输出分离；`platform/text.rs` 封装 strtod | 进制 2–36、自动进制、十六进制、前导零、尾字节、整数边界、目标/宿主分歧；96 字节栈/堆边界 |
| `ip4addr, ip6addr, ipaddr, cidr4, cidr6, cidr, netmask4, netmask6, ipmask4, ipmask6, ipmask` | IP 家族、最长文本、前缀与掩码分离 | IPv4 /0…32、IPv6 /0…128 每个连续掩码，前缀越界、空后缀、混合家族；保留发布版 IPv6 仅整字节掩码的判定 |
| `port, portrange, macaddr` | 无符号前缀、窄化端点；musl MAC 规则 | 十进制 -2…65538 共 65,541 项；开尾、逆序和负号；六段 MAC、空段、前导零、超界由目标验证 |
| `uciname, wpakey, wepkey, hostname, host, network, phonedigit` | 纯字节谓词，无 DNS 调用 | 首尾标签长度不对称、空标签、十六进制密钥长度、`s:`、标点及无效字节 |
| `directory, device, file` | `metadata` 跟随链接并区分目录、常规和设备 | 普通文件、目录、软链、缺失、字符设备；未在设备检查块设备和挂载变化 |
| `regex` | 既有平台 POSIX ERE / NOSUB；按 `^pattern$` 拼接，不额外分组 | alternation、字符类、转义、编译失败、非 UTF-8；测试 LC_ALL=C，未证明任意模式的 libc 消耗 |
| `uci, dt_uci_lookup, dt_uci_cmp` | `reference`、已有 `file::load` 与 `Context`；默认每次值校验按需加载，或显式借用 | 命名节、`@type`、有/无选项、列表任意成员、不同类型、原始值精确比较、临时覆盖、保存增量、缺失。不是全局事务快照 |

## 命令、调用者、注册与恢复

| 范围 | 检查及结论 |
|---|---|
| `main, print_usage` | `platform/entry.rs` 只按 basename 精确分派；`cli::run` 覆盖用法、直接值、空 section 描述、命名 section、0/1/255 和分离的 stdout/stderr。原 UCI 的 8 条只读请求 × 3 个启动名对照旧 Rust ELF |
| `parse_tuple, validate_option` | `Field::parse` 借用冒号分隔的三段，复现跳过一个字节和第三个分隔符截断；不跨输入。描述模式忽略坏元组、保留未知规则；取值模式拒绝不合法的赋值名。section 参数为字面量，type 不是过滤器 |
| `validate_value, bool_to_num, export_value, escape_value` | `Field::values, Value, cli::render` 区分默认/标量/非空列表成员，校验和转换分离；缺省、空串、坏规则、大小写、引号、反向坏成员顺序、错误写入。直接 API 保留每项结果 |
| 发布镜像调用图 | `lib/functions/procd.sh` 的注册、取值及失败重调；`etc/init.d/cron` 的 uinteger 和 `lib/netifd/proto/dhcpv6.sh` 的 cidr6。cron/dropbear/log/network/sysntpd/system 共 13 组 90 字段，文本提取，未执行原始启动脚本 |
| 真正注册到总线的文本 | 5 项含内层双引号。`or("tcp", "udp")` 经旧调用链展示为 `or(tcp, udp)`；原规则仍用于校验。对固定普通字面参数用 shlex 解析 C 输出，不调用 eval；以 `Field::registered_description` 对照，分别测试原始 DSL 和展示形式 |
| `ubus::service::append_validator` 与 procd | 先检查键长度、NUL、头、填充、累积长度和 MAX_MSGLEN，再写入数组。对照既有 JSON codec 及发布的 `libblobmsg_json` 字节；测试完整边界和超一字节。`components/procd/src/main.rs` 中 `set/add` 的三字段读取、替换、序号递增和 `handle_validate` 的排序过滤均不改动；`service.rs` 反序 verbose 输出仍属接收端。无 PID 1 或实际服务总线测试 |
| 非同一协议 | `netifd/proto.rs::dump_info` 和 `netifd/main.rs` 的 `validate` 是协议元数据，不是注册数组。无线 `wifi/validate.uc` 的 number、boolean、string、array、alias 在下界 0、布尔强转和别名处理上不同，不共享验证器 |
| 打包 | `owrt-uci` 分层包用私有硬链接，关闭/开启均检查真实 Prepare/install 配方（基础宏夹具，未执行正式 SDK 包构建）。镜像包用独立 APK 和 root；复查 165 包、原有生命周期脚本、逐路径变化、清单、所有者、模式、链接、压缩后文件及 CLI |
| 切换 | `native → stock → native`、重复切换不写、备份/DSO 损坏、未知入口与软链、复制/同步/重命名失败、硬链接不可用、独立恢复 UCI 后不误用旧 C 入口。只在临时目录运行本项目的选择器；sync 用无副作用替身，供电中断须实机验证 |

## 有限模型与反例

* [公开 API 测试](../../../components/uci/tests/validation.rs)以四个叶子
  `bool, integer, '1', string` 和一元 NOT、二元 AND/OR 独立推出真值、短路和
  最后成功类型。`N₀=4; Nₙ₊₁=4+Nₙ+2Nₙ²`，深度 ≤2 共 3,244 棵树，
  在 6 个指定值上核对 **19,464** 个结果。它不包含任意 arity、嵌套文件、
  UCI 或正则效果。另有固定种子 8,192 次字节变异，只检查确定性、无 panic、
  纯模式和元组边界，不把它当作兼容性证明。
* 扩充 18,306 条生成/边界输入时发现 124 行不符，来自 31 种表达式拼写。
  两个原因：空白项位于逗号或右括号前，C 报 unrecognized function，而输入真正
  用尽才报 unexpected EOF；尾部垂直制表符属于 C 的空白，Rust 的 ASCII trim
  不包含它。现在区分终点并统一空白集合，单测和最终差分均含此组。
* `or(and(integer,bool),not(bool))` 输入 `2` 是一个简单的反例：
  仅用 `Option<Kind>` 表示一棵子树会丢掉失败分支内的成功整数分类。
  `Evaluation` 独立保存最后一次分类，不把“为真”等同于“已分类”。
* 已验证的工程边界和公开的刻意差异见 [0040](../../decisions/0040-native-config-validation.md)。
  没有声称完整路径覆盖、证明 POSIX 库内部、验证任意第三方插件或做过真机启动。

## Rust 复核与负对照

* `M-UNSAFE` / `M-FFI-TRANSLATES`：验证模块继承 UCI 库的
  `forbid(unsafe_code)`。入口只在 libc 提供的 argv 有效期内借用切片。
  `float_prefix` 使用带 NUL 检查的栈/堆字符串，返回经检查的数字偏移而非指针。
  `regex_matches_bytes` 复用已对齐的存储及 regfree，保留原来的字符串接口。
* `M-STRONG-TYPES` / `M-SMALLER-CRATES`：私有 `Term`、`Operator` 与
  `Evaluation` 隔离编译和执行；公开 `Kind`、`Origin`、`Needs`、`Value`。
  `M-PUBLIC-DEBUG`：规则、值、字段调试信息不显示配置值；原命令仍按合同
  向 stderr 输出值，调用方应像以前一样保护这些诊断。
* `M-TAUTOLOGICAL-TESTS`：运行 [sensitivity.py](../../../tools/validation/sensitivity.py)
  对临时副本分别改变失败分支的分类保留、30 项上限、默认值转换、注册引号、
  blobmsg 恰好等于长度上限这五个行为。要求未改时指定测试通过，改后同名测试
  确实失败；编译错误、过滤为空和其他测试失败都不算检出。
  `check.sh` 也对定向测试数设下限。把 `service::` 临时改为
  `service::no_such_test_control` 后，libtest 返回 0（0 passed、87 filtered），
  外层按预期拒绝。不是对任意程序变异的证明。
* `M-HOTPATH` / `M-MEM-REUSE`：列表每次调用只编译一次；闭合纯规则
  不需要配置上下文，注册无需重新生成 JSON。保留单次 CLI、文件加载、
  正则、分配及固件大小的负面结果，详见[实测](measurements.md)。
