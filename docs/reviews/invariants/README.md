# 功能不变量：反例、边界与覆盖账本

基线 `6a4092098c07a0252f464de7de922ab4e85b384b`，独立分支
`verify/functional-invariants`。代码与探针快照 `7041e5146741f390e15215da3ba5580572e47e02`，
下文的“通过”只指列出的断言和输入域。**全仓做了语法建档，未逐函数证明整仓。**
现有证据支持修改两个路径族，其余路径明确分为局部保留、未覆盖和需外部验证。
没有在设备上启动进程、改路由、安装固件或执行升级。不能用此报告作刷机许可。

## 反例与生产改动

### P1：委派前缀的状态身份和通知不是同一个概念

路径：`proto::parse_prefix6` → 处理 `ip6prefix` 的循环（绝对截止时间、
`DevicePrefix::new` 清主机位、设置所属接口）→ `set_delegated_prefixes` →
`delegated_changes`、`replace_prefixes`/`update_prefixes` →
重算分配、输出上行 `ipv6-prefix` 及下行 `ipv6-prefix-assignment`。

* 一个上行内的键是 **(规范地址, 长度)**；全局还要区分上行。
  类型、排除区、首选/有效截止时间是内容。原来的整批替换把所有条目逐个前插；
  同一 /56 再带主机位续租一次，状态行变成 4 而非 3。改为同一键只保留
  最后一次回调并移至头部。其他上行及 ULA 不动。上行状态的键序与下行分配的
  遍历顺序仍是两种不同的可观察量。
* `keep=false` 时旧键未再出现必须撤销；`keep=true` 则保留。用输入长度
  判断集合相等会让 `[A] → [A,A]` 误报、`[A,B] → [A,A]` 漏报 B 撤销。
  现先对旧键计算撤销集合，用于删除对应 null route，之后才交换列表。
  新建、撤销、任一次更改截止时间都会置 `IUF_PREFIX`；仅改变 class
  或排除区不置该位，但仍更新内容、刷新分配。原先还把 class 变化算成通知。
* 归纳理由：固定一个初始唯一的键，未命中该键的回调不改其状态。
  若初始不存在，第一次命中必置位。若存在，在第一次不同于原截止时间对的
  输入之前，从未改变该对；第一次不同时必置位，改回也不清位。因此无需保留
  整条中间轨迹。最后仅在非 keep 且旧键未出现时撤销。所有键按 OR 合并。
  同一键删旧再前插，按最后回调序号降序排列；未动条目保持相对顺序。
  前提是初态每一所属接口键唯一、输入均由该上行的已规范化构造器提供。
  不涉及并行写入或跨服务的事务原子性。
* 独立版本映射模型：两种网段键、4 种初态、两种 keep、6 种动作的长度
  0–4 全部词，共 `4 × 2 × (1+6+36+216+1296) = 12,440` 次；Rust 测试
  另保留共享同一网段的第二上行。比较最终所有者、完整条目、顺序、
  变更位和撤销键。不是 12,440 次真实续租。

### P2：分配成功后必须仍能无损写入地址

路径：配置中对齐的 `ip6hint` 与 `ip6assign` → `assign` → `prefix_assign`
→ `Assignment.assigned` → `assignment_address`。/31 的前半个 /32 被排除时，
旧实现可选到第 2³² 个 /64 偏移，转为 u32 后回到已排除的 0。仅排除后半个
/32 时旧实现又会错误地遮掉 0。现在先以完整父前缀计算排除区相对位置，再以
`min(2^(64-parent),2^32)` 为右开上界。没有增大任何线上字段，也没有
丢弃原本允许的父长度或请求长度；没有可编码位置时沿用缩小子网直至放弃的流程。

验证假设：父地址规范对齐、排除区属于父前缀且对齐，提示按配置层对齐。
候选大小 1–65,536 单位。保护条件成立时整段在窗口内，故写回第二个字不会截断；
父地址中窗口对应位为零，按位 OR 与加上偏移相同。模型只证明**已通过
放置条件**的单次写回，不证明任意请求序列的最优装箱、剩余地址公平性或
所有错配配置。所有 /2–/64 父长度及 /48–/64 请求的 1,071 个无排除组合
实测；另测 /2–/31 的首个与第二个 /32 排除各 510 个组合。
有符号 32 位 C 哨兵在 /33 不可表示、更短时移位越界，不据此宣称兼容性。
见 [0034](../../decisions/0034-netifd-encodable-prefix-offsets.md)。

### N1、N2：主机分析器不能让舍入改变原始证据

路径：`owrt-tools analyze-candidate` → `dispatch` → 读取原始 JSON →
`serial` / `parallel_with` → 时钟差值、分辨率、HZ 与报告值校验 →
`stats` 和汇总 → `results.json`、`results.md`。这些代码不进入固件。

| 原来可复现的观察 | 修复后 |
|---|---|
| 整数 2⁵³、浮点 2⁵³、整数 2⁵³+1 在浮点比较时无法区分；一纳秒差异可被当作相等 | 整数精确比较，混合值按整数部分及小数符号判序。首个相等极值的原类型不变。错误原始差值不发布目录，修正后经真实 dispatch 生成两份文件 |
| `[i64::MAX,i64::MIN]` 的中位数为 0 | 先在 i128 相加，再得到 −0.5 |
| `9007199254740995 / 3` 的均值先舍入分子，得到 3002399751580332.0 | 从精确商、余数就近取偶，得到 3002399751580331.5 |
| 相邻大整数的样本标准差为 0 | 双双精度保留整数转换残差，两相邻点得到 √(1/2) |
| 有限极值对计算溢出后 `stats` 成功返回 JSON null 指标；异号无穷可判接近 | 序列化前拒绝非有限汇总；只有相等的无穷接近 |

`mean_samples(&[i64])` 直接对原始延迟求和；通用 `mean(&[Num])` 以 `try_fold`
先识别全整数输入，两条整数路径均不构造额外向量，统一通过 `integer_mean`
保留整数商或调用 `fractional_mean`。独立回归验证正负 9,007,199,254,740,995
分别与两个零的均值以及大整数相消，防止只修通用分支。混合值仍走原近似算法。

`py_eq` 的数值域是解码后的 i64、u64 与有限 f64；布尔仍非数字。
算术域为 i64 和有限 f64，明确拒绝仍被 JSON 保留为 u64 但超出 i64 的整数，
不再悄悄把它当浮点测量。原始 JSON 文本超出解码器能力时不能重建丢失的位。
对整数 `i` 与有限浮点 `f`，比较其饱和截断至 i128 的整数部分 `t`，
仅相等时用余数符号；饱和点在上述整数域之外。测试使用独立排序的
17 个点，遍历 289 个有序对、4,913 个三元组，包括 ±0 和 2⁵³ 附近。
`candidate_tests` 的临时目录通过实际命令分派而非模拟发布检查成功与失败；
不覆盖外层进程、并行采样器或磁盘断电。

非整数的整数均值：非空切片长度 `1 ≤ d < 2^64`，i64 项的精确和在 i128 内。
`n=abs(total)>0`，真值 `n/d` 在 2⁻⁶⁴ 与 2⁶³ 之间；按首位和正规化尾数得到
`e=floor(log2(n/d))`。将比值缩放至 [2⁵²,2⁵³)，左移分子后小于 2¹¹⁷，
右移方向改为左移分母也远低于 u128 容量。余数的两倍与分母比较，
恰好一半时仅当商为奇数才进位；最后乘 2 的整数次幂和恢复符号均精确。
可整除时直接返回整数。`properties.py` 逐位比较 Python `Fraction` 转 binary64：
252 个边界对及种子 93482 的 10,000 个非整比值。此推导不是浮点
全算法证明，混合均值与标准差仍是约 106 位双双精度近似。长序列 `sum_nums`
一旦超过 i64 转浮点，后续相消仍可能失真；吞吐率、配对比率和
`isclose` 等派生量仍有约定容差，并非任意精度或所有输出字段的有限性证明。

## 证明、模型检查和实现之间的边界

[手写模型](../../../tools/invariants/smt.py) 使用 Z3 4.13.3.0、QF_BV，每次上限
15 秒，查询反例，非预期结果包括 unknown 均失败。六项 UNSAT、两项 SAT：

| 编号 | 否定的性质与域 | 实现连接和限制 |
|---|---|---|
| P1 | 单键五步，初始是否存在、keep、每步是否命中、初值和每次两份 Option<u32> 的 66 位表示均自由；逐步置位及末尾 flush 与批判定等价 | 只用相等关系，不包含遍历顺序；顺序另由版本映射和 C 差分核验 |
| P2 | 宽 0–62 位、任意父内连续排除段，已选位置及大小满足窗口和不相交条件；编码后仍同址、不相交 | 不是对整个 first-fit 搜索循环的证明。换回旧上界及 /31 示例有解（SAT） |
| P3 | 全部 2¹²⁸ 个地址、129 个合法长度，按 16 个字节展开的清零与单个 128 位掩码相等 | 对应 netifd `clear_if_addr` 和 odhcpd `Prefix::new`；不含字符串解码 |
| J1 | 任意 64 位字，整字特殊字符检测与八字节分别检测后 OR 相等 | 只判断是否存在，不给出偏移；去掉反斜线分支即 SAT |
| P5 | 剩余时间对任意 u64 截止时间和当前值，等同 65 位宽比较并饱和到 u32；全 1 截止时间为无限 | odhcpd `remaining`，不涉及系统时钟读数正确性 |
| N1 | i64∪u64 与抽象浮点整数部分 i128 及余数符号 −1/0/+1；比较结果与扩到有符号 130 位、乘二并加符号后比较一致 | 符号替代任意非零分数保留与整数的相对位置；不证明解析器、NaN 或浮点算术 |

[IR 符号执行](../../../tools/invariants/ir.py) 另从当前 Rust 源抽取 P5 和 J1，
只增加导出标记，使用同一 `INFINITE` 常量和 `rustc -O --emit llvm-ir`。
不直接相信手写模型：逐条解释这个编译器产生的整数 SSA 指令、
`usub.sat`、`umin`、`phi`、`select` 和分支，在路径条件下查询
`trunc nuw` 前提违反或返回值与宽算术/标量规范不符。x86_64 GNU 的
P5 两条分支、AArch64 musl 的一条 select 路径都可达（3 SAT），
三条路径均无反例（3 UNSAT）；两种目标各有一条 J1 路径，均无反例
（2 UNSAT）。分别去掉反斜线判据、重新编译，两次都找到反例（2 SAT）。
只支持这两个函数的无循环 IR 子集，未知指令直接报错；依赖 rustc、LLVM
内建运算语义、提取器、翻译器和求解器，不证明其他编译选项、LTO、
链接后的固件、机器码或完整服务。

### 其余有限域与处置

[源码属性探针](../../../tools/invariants/properties.py) 按路径引入模块，或抽取
同名顶层函数，编译时开启溢出检查。时钟、随机 ID 替身不可调用。
任何固定域的通过只作“本域保留”，不把缺少反例写成正确性证明。

| 编号 | 对象、可观察结果 | 范围以外 |
|---|---|---|
| P3/P5 | netifd、odhcpd、fw4 对 129×130 个长度与单比特/全零/全一地址结果一致；fw4 与 rpcd 的 33+129 种掩码字节、往返一致；P5 另测 25 对边界 | 无真实内核地址或路由 |
| P4 | odhcpd `place_pd`，八个槽位 256 种占用，/60–/64，11 种提示，14,080 次与保留零槽后的逐槽枚举比对 | 不含多种大小历史租约及持久化 |
| J1 | ubus 任意两相邻字节×7 个位置，其余为空格，458,752 个实际整字判定 | 不证明完整 JSON 读写 |
| B1 | ubus 内存/流式结果与 reload-config `Checksum::of` 逐字节一致，`as_bytes` 由 `parse` 回读且与 Python 独立 32 字符十六进制摘要相符（0–256、8191–8193 字节） | 固定循环字节，不覆盖读取错误，也不作密码学保证 |
| B2 | uci `djbhash` 与 dnsmasq `client_hash` 各自对全部双字节输入符合独立的封闭公式；uci `strtol` 7 个整数边界×5 种前缀 | 不断言无碰撞或所有数字格式正确 |
| B3 | procd `matches` 5 个事件×5 个规则；保留遇到 `.*` 前缀即匹配的现有行为 | 不是通用正则匹配或触发器队列验证 |
| B4 | httpd `http_date` → `parse_http_date` 围绕 Unix 纪元连续 146,097 天，每天一个时刻可逆 | 双向函数可能共享错误，未核对每秒或区域设置 |
| B5 | logd `Ring` 七种容量×192 次插入，检查 ID 单调、末项和五种截取窗口 | 以全量迭代为窗口参考，不证明物理回收、ID 回绕 |
| B6 | ubusd `Registry` 固定两个订阅者与一个目标，枚举四个动作的 0 至 7 步全部 21,845 条操作词，含原 4⁷ 条；逐步检查订阅顺序、首个/末个信号及双向重数 | 端点固定，只在末尾清空后销毁，不覆盖断连及中途删除 |
| B7 | `owrt-benchmark` 的 fw4 输出规范化，3⁵ 种子网词，倒序相等、重复规范化不变、少一项不相等 | 不推广至任意 nft 输出或集合 |

B6 通过 `subscribers()` 比较目标端最新在前的有序多重集，并检查各源端的
`newest_target()`。仅看表头无法证明重数，故对每个前缀重放、逐一反向退订，
每次都要求 `Some(是否刚移除最后一个)`、顺序及两端观察正确，最后所有对象
均可销毁；无对应订阅时要求 `None` 且状态不变。这样既能检出遗漏的反向边，
也能检出多余的边，不需要访问私有索引。固定 ID 之外的生成替身不可调用。
B1 用 `extern crate self as owrt_ubus` 将探针内实际的 digest 源模块提供给
`Checksum`，二者共享算法不是两份独立证据；外部参考值仍由 Python 计算。

## 覆盖账本

[每个 Rust 文件](rust.tsv) · [实跑测试](tests.tsv) · [统计](counts.json) ·
[解析缺口](parse.tsv) · [生成明细校验和](generated.sha256)。
对 `git ls-files` 去除验证工具及本报告两个目录后共 1,159 文件；
`files.tsv` 对每个文件给出分组、SHA-256、行数、语法和计数。
其中 Rust 496 文件、259,431 行，483 外部模块声明、295 内联模块、
9,073 个函数体、180 个无体签名、45,667 个控制跨度及 125,068 个语法调用点。
另有 C 65 文件/446 函数、脚本 239/654、Python 50/480，其他 309 项
（含构建配置、内核补丁和资料）仅做清单。语法缺口为 Rust 1 处
（含占位符的检查片段）、C 5、shell 15。树中宏、条件编译、生成源码、
间接调用、脚本解释器差异和编译器内联都可能改变实际执行路径。

* `modules.tsv` 逐模块、impl、trait、Python 类；`routines.tsv` 逐函数、
  方法及签名；`flow.tsv` 逐分支、循环、返回、短路、闭包等；
  `calls.tsv` 逐语法调用及宏位置（不做动态目标解析）。这些约 21 MiB 的表
  不作为难审阅的大段 diff 提交，可按下文原样生成。坐标均为文件、起止行列
  （1 起，右开）及带父函数起始行的词法作用域。`mapped`、`positive`
  是落在跨度内的不同 LLVM 区域起点个数，跨目标按位置 OR，过滤 gap；
  正计数可能来自嵌套体，不等同于调用数、边完全覆盖或某个断言看过该结果。
* 18 个主测试目标列出 2,070 项，白名单选中并成功 700 项。8,385 个
  Rust 体有映射；129 文件中的 2,368 个体、9,548 个控制跨度至少含一个
  正计数起点。**6,705 个体、36,119 个跨度未获得此类命中。** 其中可能有
  仅由独立探针、其他 test target 或条件编译触发的代码。不能据此删除代码。
  `coverage.py` 只给所选目标加 instrumentation，不给所有依赖加。
  旧快照初试把两个涉及 App 初始化的 odhcpd 用例纳入时出现状态 101，未保留充分
  诊断，不推断根因；不依赖内核快照的选择单独重跑。这两个用例不计为通过。
* `full` 表示全文核对，不等于全证明；`section` 是局部路径；`not-claimed`
  不作人工通读声明。`changed` 为修复或测试变更，`bounded-only` 见上述
  具体编号，`retain:fixture-only` 仅因相关既有用例未显示应改，
  `open:*` 未据此决策。规则列是按文本/角色选出的适用项，不是 lint 认证。
  依据 [Rust 规范](../../RUST_GUIDELINES.md) 固定的完整 136,201 字节参考文本
  （SHA-256 `e69533b0541a5d185ad9d8304f5eb5cf4b033135b7046f89c499b6126dced3b6`，
  1–600、601–1200、1201–1800、1801–2400、2401–3000、3001–3529），
  全读文件的行数及哈希见表。M-STRONG-TYPES、M-DOCUMENTED-MAGIC：
  明确宽度和表示界限；M-UNSOUND、M-UNSAFE：生产无新增 unsafe 或 ABI；
  M-PANIC-IS-STOP：证据异常返回错误；M-STATIC-VERIFICATION、
  M-TAUTOLOGICAL-TESTS、M-MOCKABLE-SYSCALLS：宽算术、独立版本映射、
  源码对照和负控，不使用线上服务。

## 独立复现

在基线提交可用的完整、干净检出中从仓库根执行。使用项目允许的隔离 Linux
构建环境，非路由器、非 macOS；本次使用 x86_64、GCC 14.2.0、Git 2.56.1、
Python 3.12.16，`rustc 1.100.1 (20ddd0171 2026-11-25)`，
`cargo 1.102.0 (d69fa5ba0 2026-11-16) (huacnlee/cargo 0.103.0-1)`。
需要相同版本的 AArch64 musl 标准库、llvm-tools-preview 的
`llvm-profdata`/`llvm-cov`（放入 PATH）、系统 `libz3.so.4` 4.13.3.0。
这些只是验证工具，无新增固件或 Cargo 依赖。不要使用 `python -O`，
不要更换或清除共享目标目录。预先在可联网构建环境按对应 Cargo.lock
准备 crates，所有实测命令离线。

```sh
set -eu
cargo -V | grep -F 'huacnlee/cargo 0.103.0-1'
rustc -V | grep -F 'rustc 1.100.1 '
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0 PYTHONDONTWRITEBYTECODE=1
work=$(mktemp -d)
# 仅当对应缓存尚未准备好时，在上述允许的环境中预取：
# for i in components/{platform,dnsmasq/platform,ubus,uci,ubusd,reload-config,logd,odhcpd,fw4,httpd,procd,rpcd,netifd,dnsmasq} tools/{benchmark,owrt-tools}; do
#   cargo fetch --locked --manifest-path "$i/Cargo.toml"
# done
net() {
  cargo test --offline --locked --manifest-path components/netifd/Cargo.toml \
    --bin netifd-rs -- --test-threads=1 ip::tests prefix_status_tests \
    proto::prefix6_tests config::tests::a_hint_is_aligned_to_the_assignment \
    status_preserves_wire_types_order_and_omissions_in_each_state \
    daemon_status_overrides_uptime_and_protocol_prefixes_without_mutating_state \
    an_immediate_teardown_must_not_rearm_the_setup_checkup
}
net
cargo test --locked --offline --manifest-path tools/owrt-tools/Cargo.toml \
  --bin owrt-tools -- --test-threads=1 bench::
python3 tools/invariants/controls.py
python3 tools/invariants/smt.py
python3 tools/invariants/ir.py
python3 tools/invariants/properties.py
```

预期：netifd 31/31，benchmark 41/41。`controls.py` 将 HEAD 中的独立测试和
依赖拷入临时目录，恢复基线生产代码，仅把原有通知/撤销计算提到与新测试
相同的纯函数签名。要求恰好指定的 3 个 netifd 和 9 个 benchmark 用例在
旧语义下失败（不能用编译失败代替）。包括错误摘要输出、相邻计数、整型舍入、
非有限值与真正的分析入口。模型和探针结果见上；不同分组有交集，不能相加。

AArch64 交叉复核（OpenWrt 25.12.6 Filogic SDK、GCC 14.3.0、QEMU 用户态）：
把 `STAGING_DIR` 指向该 SDK 的 staging_dir，`QEMU_AARCH64` 指向可执行文件。
沿用上面的 shell 函数。结果同为 31/31，不指代真实目标内核。

```sh
(
  export STAGING_DIR
  toolchain=$(realpath "$STAGING_DIR"/toolchain-*)
  export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$toolchain/bin/aarch64-openwrt-linux-musl-gcc"
  export CC_aarch64_unknown_linux_musl="$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"
  export AR_aarch64_unknown_linux_musl="$toolchain/bin/aarch64-openwrt-linux-musl-ar"
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$QEMU_AARCH64"
  export QEMU_LD_PREFIX="$toolchain"
  net
)
```

C 差分沿用 [25.12.5 的源码清单](../../../manifests/ax3000t-stock-openwrt-25.12.5/sources.json)；
[25.12.6 intake](../../../manifests/ax3000t-stock-openwrt-25.12.6/intake.json)
记录 `/sbin/netifd` 字节相同。使用下列 revision 的干净源码根目录，
非本机任意库。`prefix_diff.py` 会校验关键源码文件 SHA-256。
可从 [netifd](https://github.com/openwrt/netifd/tree/cbb83a1857407a28a63dc09412a1f209195914ef)
和 [libubox](https://github.com/openwrt/libubox/tree/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d)
的相应快照准备，也可用本地只读镜像：

```sh
git -C "$NETIFD_GIT" archive cbb83a1857407a28a63dc09412a1f209195914ef --prefix=netifd/ | tar -x -C "$work"
git -C "$LIBUBOX_GIT" archive 7dd127841e82eb1cfb61185da37dde7b9bd9ba6d --prefix=libubox/ | tar -x -C "$work"
python3 tools/invariants/prefix_diff.py "$work/netifd" "$work/libubox"
```

输出 `12440 renewals + 4641 placements: 7268a6304fc73a6945876b107906ae23b7b2aa976820be964e1ed891d5e7830a`。
逐行比较：使用上游 `prefix_cmp`、清地址、构造、vlist/AVL 和回调中置位及
链表逻辑（空节点使用 safe container 转换），只投影标志、撤销键掩码及
地址/长度、class、两个截止时间、排除长度的有序行；输入截止时间为
无或具体的 5/8，不涉及零与无限别名。放置直接用 `interface_prefix_assign`，
构造 /34–/64 哨兵、/48–/64 单请求、无/0/块大小提示、不排除或前/后半排除
（/64 只测无排除），比较分配长度和位置。**不是完整 C 守护进程或
SDK 二进制差分**；没有覆盖多请求迁移、过期时刻、OS 副作用、内核
null route 调用顺序/失败、并发回调、多个上行重叠时的地址所有权、真实
ubus 事件或 LAN 客户端观察。

生成逐函数和路径明细（Python 环境预装 `tree_sitter==0.26.1`、
`tree_sitter_rust==0.24.2`、`tree_sitter_c==0.24.2`、
`tree_sitter_python==0.25.0`、`tree_sitter_bash==0.25.1`）：

```sh
python3 tools/invariants/coverage.py "$work/observed"
python3 tools/invariants/ledger.py "$work/observed" "$work/ledger"
report=$PWD/docs/reviews/invariants
for file in rust.tsv tests.tsv counts.json parse.tsv; do
  cmp "$report/$file" "$work/ledger/$file"
done
(cd "$work/ledger" && sha256sum -c "$report/generated.sha256")
awk -F '\t' '$1=="components/netifd/src/ip.rs"' "$work/ledger/routines.tsv"
awk -F '\t' '$1=="components/netifd/src/ip.rs" && $6~/assign@/' "$work/ledger/flow.tsv"
```

工具拒绝在仓库内覆盖实测表；持有相同源文件哈希才拼接观测。
如编译器、测试清单或目标不同应记录差异、重新解释，不改旧证据以求通过。
没有为此运行全套宿主集成测试、硬件/故障注入、非 Rust 程序路径穷举、
厂商封闭部分、冻结发布树、外部插件或形式化并发验证。此类路径均不可由
内存模型代替。纯函数修改不主张性能收益；整批续租仍有重复扫描和前插，
最坏二次时间，避免了错误的重复条目但并未给出吞吐保证。

## 主线同步与历史证据

[原审查快照](https://github.com/WenliangCao/owrt-rs/tree/6745eaecf322ed7bbc82567b531bd4e7b0998245/docs/reviews/invariants)
基于 `fc31d52b`；原来的 701/2,023、8,833 个体中 2,329 个含正计数起点、
28/28（主机、QEMU 各一组）、40/40 及 3+8 负控，只属于该版本。
当时与 #17 一次性合成的 37/37 也不是现在的集成证据。可在上述旧提交
单独按其自带文档重放。不可在新版本复用旧哈希或把两个版本的次数相加。

[第一次同步快照](https://github.com/WenliangCao/owrt-rs/tree/3c6692820e62a86dd8844f420234c08eb51c430c/docs/reviews/invariants)
基于已包含 #17、#18、#20 和 #21 的主线 `f6c19c19`。当时的 700/2,064、
9,053 个体中 2,368 个含命中点仅属于该版。旧属性脚本在仅消除统计模块冲突后仍有
11 条编译错误；修复只在探针里适配公开接口。统计模块采用先前验证的
`b4d9fc64076d74f98ba8afd20a4590225ee64b37` Git blob 的实现，再增加双入口
回归；不改变 `analyze.rs` 的调用或增加生产依赖。新主线的
`native_and_generic_integer_means_round_the_ratio_once` 负控和原有 11 个负控
均按名失败；新代码全部通过。双目标 IR、SMT、C 投影和属性均独立重跑。

本次同步至已合入 #19 的 `6a409209`。唯一冲突是决策索引末尾同时插入两行。
保留主线全部行，只在 0033 后追加 0034；0031、0033、0034 均唯一、有序且指向
实际文件。`python3 -B tools/test_repository_contracts.py -v` 通过 6/6。
本分支生产代码、测试及属性探针相对第一次同步快照未改；仅将旧逻辑重放基线
切到新主线，并重跑上文的主机、QEMU、负控、C 差分、属性与符号检查。

基于这次同步后的干净检出重新编译 18 个白名单目标、导出 LLVM 区域并生成
全量表；脚本选择表达式未变，主线的测试清单和路径已变。`full` 仍只表示
4 个文件，另有 20 个文件仅核对局部；其余 472 个不作全文审阅声明。
两处改动 crate 的 `cargo fmt -- --check` 与
`cargo clippy --locked --offline --all-targets -- -D warnings` 均通过。
本地仅做上述限定检查；CI、物理设备和完整运行时验证是不同证据。
