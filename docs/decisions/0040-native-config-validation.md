# 0040：可选的原生配置验证与独立恢复

状态：可选，默认关闭。不改变已发布镜像、原来的发行构建或设备配置。

## 决策

* 在 `owrt-uci` 的 `validation` feature 下实现 ubox 的 `libvalidate`
  规则语言和 `validate_data`。`Rule` 借用规则文本，固定大小的前序表同时约束
  解析和求值深度；只在真正执行 `uci(...)` 时创建默认上下文。用已有
  `Context` 的调用者可显式选择同一个配置快照。没有进程全局缓存。
* 选择 `uci-rs` 共享 ELF，按 `argv[0]` 最后一段精确分派；两个入口仍是
  独立进程。新增的查询、文件检查和 POSIX ERE 不进入 PID 1。
  不合并 ubusd/procd 进程、不赋予新权限、不新增守护进程。
* 原生使用者可直接得到每项结果，再使用 `owrt_ubus::service::append_validator`
  构造现有 `service.set`/`service.add` 的 `validate` 数组，不在发送端构造
  shell 或 JSON。保留 [procd 两种输出顺序](../contracts/procd.md)和现有
  订阅者；不改变服务端代码。`Field::description` 是原始规则，
  `registered_description` 才是旧脚本经过双引号处理后的显示形式。
  二者不能互作求值输入。
* 不把无线 JSON Schema 的 alias、默认值、数值强转或布尔语义当作这门 DSL
  的谓词。与无线侧复用现有 UCI 和平台层，没有跨 PR 构建依赖。
* 此处提供等价的 Rust API，不以 Rust 导出动态 `dt_parse` 符号。
  有第三方 C 消费者的系统必须保留原始 DSO。带回退方案将
  `/sbin/validate_data` 与 `/sbin/uci` 做成**硬链接**，不使用指向
  `/sbin/uci` 的符号链接。C UCI 恢复时会原子替换该路径，符号链接会错误地
  变成 C UCI 命令。原始验证程序及 DSO 可单独恢复。先恢复验证入口，
  再按既有程序恢复其余组件。历史恢复清单不加行、不换文件。
* 实验性无回退 APK 只拆出 `ubox` 的验证文件和已不用的直接 libuci 依赖。
  保留 kmodloader、模块配置、五个 alternatives、包身份和生命周期脚本。
  它只检验闭合镜像，不是通用替换方案，不能用于设备。

## 调用者及明确差异

`lib/functions/procd.sh` 会 eval 验证命令的 stdout，并在失败后再执行一次取
诊断。cron 和 DHCPv6 前缀提示只消费直接校验状态。上游存在若干不直观但可观测
的规则：布尔验证不分大小写、shell 转换只认小写；列表退出状态看最后一个非空
成员；无效默认值按字符串导出；否定为真不等于已获得转换类型。这些都保留。

以下差异不应当在后续“优化”中改回去：

1. **数据不是命令。** 拒绝输出非 shell 标识符的赋值，复合数值用单引号作为一个
   值导出。描述中仅对非普通引号跨度和会被 shell 解释的字符做字面编码。
   正常 init 声明仍逐字节相同。参见 `only_shell_identifiers_can_be_exported`、
   `scalar_list_default_and_compound_number_output` 和
   `nonidentifiers_and_nonliteral_descriptions_stay_data`。
2. **没有越界游标或共享分词状态。** 元组只读本条输入；嵌套 `list` 使用
   本层的迭代器，不把 C 的共享 `strtok` 游标及其释放后的状态视为契约。
   无效进制返回不匹配。Rust 直接 API 拒绝嵌入 NUL 的输入而不截断。
   参见 `tuple_grammar_preserves_escaped_colons_and_legacy_cursor`、
   `classification_includes_release_quirks_not_just_truth`。
3. **以目标平台为准。** 超出 int 范围的 float 转 int 在 C 中未定义。
   对 `ufloat` 采用 Rust 的饱和转换，在已测样本上与发布的 AArch64 一致；
   不追随 x86-64 的三个不同输出。MAC 采用目标 musl 的六段解析，不能用
   宿主 glibc 的宽松形式代替。
4. **输出失败不报告成功。** 检查写入和刷新错误，有可报告的 I/O 错误时返回
   255；沿用已有 libc 入口的 SIGPIPE 行为。直接 API 逐项返回原始分类/语法错误；
   兼容 CLI 保留最后一项、默认值转换等旧语义。参见
   `shell_output_and_diagnostics_are_independent_byte_streams`。

器件上的启动、进程峰值、断电和物理恢复不由离线对照证明。
[覆盖、依赖、测量与复现](../reviews/native-validation/README.md)。
