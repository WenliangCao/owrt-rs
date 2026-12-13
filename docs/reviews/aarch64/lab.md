# 重建、差分与复核

[结论和路线图](README.md) · [覆盖账本](coverage.md)

## 一条验证命令

在独立、无敏感挂载的 Linux x86-64 测试环境，以普通用户运行，不能用 root 或 `python -O`。这里执行的是固定发布物中的用户程序、动态加载器和库；**QEMU 用户态不是安全沙箱**。只传入合成数据，既不连接路由器，也不启动服务、更新包、装内核模块或写系统配置。获取输入之后可以在无网络的临时环境中复验。

本次环境：Python 3.12.16，GNU tar、zstd、curl、GNU readelf 2.44、unsquashfs 4.6.1、Debian qemu-aarch64 10.0.13。完整源索引还用 `tree-sitter==0.26.1` 和 `tree-sitter-c==0.24.2`；装在隔离 Python 环境即可。建议 SDK 以外预留 1 GiB 以上工作空间，尤其是临时目录。不要把输入缓存、解包文件或跟踪日志提交进 Git。

先下载并按[官方清单](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/sha256sums)验证 [Filogic SDK](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/openwrt-sdk-25.12.6-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64.tar.zst)（本次压缩包 SHA-256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`）。解包后令 `SDK` 指向其中的 `staging_dir/toolchain-aarch64_cortex-a53_gcc-14.3.0_musl` 而不是 SDK 顶层。`qemu-aarch64` 要在 PATH 中，也可用环境变量 `QEMU` 指向其完整路径。仓库根执行：

```sh
python3 -B tools/aarch64/run.py --sdk "$SDK" --cache "$HOME/.cache/owrt-a64" --out "$(mktemp -d)/results"
```

- [入口](../../../tools/aarch64/run.py)下载缺少的两个镜像、发布清单和 [47 个输入](../../../tools/aarch64/sources.tsv)，逐个验 SHA-256，包括已有缓存。发布物 URL 和缓存名 `v041.bin/stock.bin/manifest.json` 固定；源包用 [OpenWrt 镜像](https://sources.openwrt.org/)或两个固定 commit 的 codeload 压缩包。若上游移除文件或重新压缩，须提供同哈希缓存而非放松校验。`--offline` 禁止自动下载；`--out` 必须是新目录，父目录允许已存在。
- `--fast` 仍跑镜像检查、七个相关源包、所有原型、反例、整程序和流实验，只省全源索引和对应核对。完整/快速入口均已在已填充的离线缓存上运行。完整重跑与 [8 份原始账本摘要](data/SHA256SUMS)一致。成功摘要包括 `1495996 cases; 158 paths twice; 13/13 mutants detected`。`make check-tools` 是仓库原有检查，不等于复现本实验。
- 比较提交的十份确定性 TSV 与新结果的原始字节，另对 [activation.tsv](data/activation.tsv) 校验对象、叶名、是否实际进入、是否带模型及基本数值关系。进程地址、字符串对齐、环境和散列种子会让真实计数改变：两次 `sort` 总数 422,289 与 422,312，`vm` 总数 832,953 与 825,821，`vm` 中 `strcmp` 返回 269 与 107 次。绝不以绝对计数相等作整程序验收。

## 哪个实现和哪个比

[测量入口](../../../tools/aarch64/measure.py)针对 [Filogic 配置](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/target/linux/mediatek/filogic/target.mk)使用 SDK GCC 14.3.0、`-Os -mcpu=cortex-a53 -fno-lto -fPIC -ffunction-sections -fdata-sections -fno-plt`。原始函数单元为保留 musl 宏允许其括号告警；其余按 `-Wall -Wextra -Werror`。探针非 PIE 便于划定 PC 区间，库仍动态加载。本实验不是整个包的原始编译选项或 LTO 环境的复刻。

1. **image**：QEMU `-cpu cortex-a53 -L` 加解包的 v0.4.1 用户态，按 `dlopen/dlsym/dladdr` 验证加载对象、符号相对偏移，再与磁盘文件的 `readelf -DsW` 交叉核对。十个公开入口，共 1,295,749 个案例。无发布入口者表内标 `-`，不是用交叉编译值代填。
2. **ref**：`source_controls` 从固定归档按明确行号抽出原函数体，前缀改名、补必要声明与宏。移去 `cw2ecw` 的局部链接属性；`olbc_rates` 只抽出最后的循环/返回，使用等长字段。包括这两者和 `script_hexlify` 的源码对照独有案例为 200,247 个。源码不是设备完整补丁后的二进制，能直接对照的十项同时必须匹配 image。
3. **alt**：[相同算法的 C 或 NEON intrinsics](../../../tools/aarch64/control.c) 七项，解决“改算法就够了，还是值得手写”的问题。未声称是所有编译器和所有 C 写法的最优值。
4. **asm**：[独立函数体](../../../tools/aarch64/leaves.S)全部手写，无调用外部 helper。两个 16 B 表另计。构造器 [setbuf.S](../../../tools/aarch64/setbuf.S) 是独立共享库实验，不计入 13 项。

[案例数与符号大小](data/leaves.tsv)的 B 是单个 `st_size`，不含另一个函数、常量池、展开表、动态表、分支跳板或页对齐。链接替换可能引入额外分发或丢失内联。计数中的 image 与 ref 差异真实保留；例如 `memcmp` 正文为 48 或 64 B，不可混用分母。所有示范均不进入产品 Makefile 或镜像。

## 可核查的合同与边界

[差分驱动](../../../tools/aarch64/diff.c)把 40 页普通可读写内存夹在两侧禁止访问页之间，测试首尾、不同对齐、短尾和哨兵。整数按 ABI 宽度比较，比较函数要匹配**有符号差值的确切位型**而非仅比较正负；指针按原地址；输出比较完整缓冲区；每次检查 errno 保持。页保护检测跨页，不证明同页未越界。无竞态、设备内存、信号打断或瞬态侧信道保证。没有把无效指针或 C 未定义行为当作要支持的业务功能。

|原始合同与执行面|推导、验证和边界|
|---|---|
|musl 1.2.5 `src/string/{memcmp,memrchr}.c`|`memcmp` 仅当剩余 ≥8 才读双字。小端异或的最低置位经 RBIT、CLZ 和 `&56` 选出首个不同字节，再相减。`memrchr` 从末端取完整 16 B，比较向量的每字节为 00/ff，按半字右移 4 缩成 16 个半字节；最高非零位置由 `15-clz(mask)/4` 恢复，残余单字节倒扫。0–128 每个长度、16 种起点偏移、每个差异/匹配位置、各字节对及较长数据。`c` 截至低 8 位。两者都要求 n 字节范围完全可读，允许比原实现的早退读取更多范围内字节，非恒时。|
|musl `strlen/strcmp/strncmp`|严格逐字节，遇 NUL、差异或界限即止。`strcmp` 用条件比较合并“相等且非零”。0–256 长度、相等、多种上界、逐位置插入 NUL 或高位字节、交换方向。带 n 的 `strncmp` 另含 n=0；计数样本中 `aligned-N` 的 n 为 N，**不含**结尾 NUL；`strcmp` 含 NUL。|
|odhcp6c `src/script.c:31,87–95,181,567`，`src/ubus.c:294,631`|OPTION 与 PASSTHRU 生成小写 hex。要求输出有 `2n+1` 容量且算术可表示。分离时 TBL 两次、ST2 交错；重叠时逐字节，写完高半字节再读低半字节，不能复用旧读。最后的 NUL 在读取全部结束后写。0–256 独立输入，0–65 遍历夹具中可放下的所有输入偏移。比对输出、NUL 和余部；不替换调用者、内存分配或环境发布。|
|libnl-tiny `attr.c:401–408,426–432,584–594; msg.c:188–195`|保留 int→size_t 的原转换、头长度与上界、低 14 位类型、首个匹配和 4 字节对齐。两种头的 0–65,535 长度与相邻余量、短于头部不读取、额外 32 位边界；查找使用 0–64 项含填充的自建数组，含重复类型和标志位。查找只论完整对齐数组，不作为外部数据验证器。合并两个 helper 不等于保持动态插桩语义。|
|ucode `include/ucode/types.h:32–54; types.c:41–50`|先用指针低两位，不是立即数才看 NULL 或四字节头的低四位。空值、65,536 种头部低位、每个对应三种立即标签。绑定精确布局和位域约定，未证明 GC、其他版本或其他端序。|
|zlib `adler32.c:10–125`|对 16 个字节 x，`a' = a + Σx`，`b' = b + 16a + Σ(16-i)x[i]`，i 从 0 起。双半部积和最大 `(16+8)×255=6,120`，点积最大 34,680。每 65,536 B 取模 65,521，b 上界 `65535×65537 + 255×65536×65537/2 < 2^40`，64 位寄存器足够。保留一字节特例对非常规种子的调整。两种数据、七个种子、NULL/0、0–256、5,552 和 65,536 周边、131,072/131,073。不是密码校验。|
|hostapd `src/drivers/driver_nl80211_capa.c:1689–1700,1812–1815`|非零每右移一位直到 1，结果等于位长，即 `32-clz(w)`；零的 AArch64 CLZ 结果是 32，C 对照单独分支。实际调用的 u16 域 65,536 个值全部跑到，另测 32 位高位分界。|
|hostapd `src/ap/ap_list.c:43–50; sta_info.h:55`|只算 OLBC 末段。低 7 位乘 5 等于 60/90 或大于 110，等价于原值为 12/18 或大于 22。把两个相等条件的命中变为 ff，与去掉高位的值 OR，再取无符号最大值，≤22 才通过。16 种对齐 × 32 个位置 × 每位 256 种值，另含混合输入。依赖完整 32 B 可读且稳定，不声称穷举所有数组，也不替换前置策略。|

**整个库也有反例。** `procd/service/setlbf.c:3–6` 的动作是 `setbuf(stdout,NULL)`，即无缓冲，而不是 [Rust 调用点注释](../../../components/procd/src/proc.rs#L245-L250)说的行缓冲。保持标准 CRT、SONAME、初始化数组、PIC/GOT、RELRO、立即绑定与不可执行栈，仅把全部业务构造器换成手写尾调用。在探针中 `fputc('Q', stdout)` 后立刻 `_exit`，不用换行和显式刷新。[管道结果](data/constructor.tsv)：不预载为空，发布库、提取 C、S 都得到 `51`（十六进制）。只在被模拟探针内设置该选项。没有证明所有 stdio 路径和异常退出都等价，更没有必要把 libc 也写一遍。

## 计数和反例

- [AAPCS64](https://github.com/ARM-software/abi-aa/blob/main/aapcs64/aapcs64.rst) 小端 LP64，参数为整数或指针。叶实现不动 x18、栈、被调用者保存寄存器；使用普通 AArch64 与部分 ASIMD 指令。`.cfi` 展开描述、非执行栈标记、私有前缀；[公共门](../../../tools/aarch64/gate.S)保存 FP/LR、按 16 B 调整栈。这里没有为其他 ABI、BTI/PAC、硬化工具链或内核调用作证明。
- [QEMU 用户态](https://www.qemu.org/docs/master/user/main.html) `-one-insn-per-tb -d exec,nochain`，逐条取客体 PC。只数 `gate_call` 之后、`gate_exit` 之前，含返回和经过 helper 的指令，不含探针、计时器和外层调用。每个记录首 PC 必须等于实际函数地址；空 RET 和运行两轮（一次回跳）的循环校准应分别为 1 和 6。每次 546 条记录（含两条校准），158 个[输入场景](data/guest.tsv)整批跑两次，全格相等。不是宿主时间、硬件 PMU、流水线周期或延迟。
- [13 个错误对照](data/negative.tsv)逐次换一个运算、常量或返回方向，各自重新链接；必须是对应名字的 asm 差异且退出码 3。崩溃、链接错、其他测试报错不算通过。它只证明检查能抓到这些具体变体。
- 四个未改的镜像客户用固定输入并检查 stdout：BusyBox sort、grep -F 共用 64 条倒序接口记录，jsonfilter 提取静态字段，ucode 构造 32 个对象。每次由 musl 入口和同次运行的客体 openat/mmap 地址换算偏移。leaf 计数为该符号区间实际 PC 次数；用唯一 RET 作调用次数（`memcmp` 有回边直达入口）。总量包含加载器。`asm_model` 是代入次数的估计，不是劫持库后重测。令 C 为返回次数、p(k) 为入口偏移 k 字节的 PC 次数，固定镜像下：
  - `strcmp = 2C+5p(4)`，比较字节对数含终止对；
  - `strlen = 6C+2[p(8)+8p(44)+p(72)]`，分别为前导字节、整字、尾部前进次数；
  - `ucv_type = 4C+3p(16)`，后者为实际读头次数。没有推测未知长度分布。
- [流探针](../../../tools/aarch64/stream.c)使用发布 libz 的 inflate 系列函数，比对 4,096 B 每一字节和流状态；[原始数据](data/streams.tsv)分别用 -15（raw）、31（gzip）、15（zlib），解码另加 47（自动识别）。从 `dladdr` 取库基址，统计两个校验入口、区间以及 `crc32_z` 中七个 CRC32X 地址的执行次数。不是安装包、网络事务或升级测量。

## 真机门槛（未执行）

1. 只有经过另行授权、具备恢复路径时才做真机实验。先核对镜像、调用者、加载库与符号、核修订、`AT_HWCAP`、硬化配置及卸载状态。保持独立测试程序和原实现，不替换系统 libc，不改无线或升级状态。无对应指令集、端序、可读性或 ABI 把握就回原实现。
2. 对固定的真实分布和合成长尾分开测：短串长度、公共前缀与错位；十六进制选项长度、重叠与事件率；仅在现有证据允许时测 OLBC 进入率与早退位置。只存桶计数和去标识化结果。保留失败、空输入、混合和极端样本。先跑相同版本 A/A 建立噪声，再原版/优化 C/S 交错重复，固定输入、后台负载、核亲和、温度和冷热缓存条件。保留每轮原始数据、配对差与置信区间，时间分辨率不足则增加单轮固定工作量。
3. 同时报每调用周期或 CPU 时间、完整场景 CPU-s 和唤醒、RSS/PSS 和峰值、每批耗时与 p50/p95/p99、网络可用性/吞吐及重连、镜像含回退的压缩字节和只读常量、I/O、温度与功率（有仪表才下结论）。没有写入、内存或功耗改善证据就不给收益；不要把频率变化与单次成本变化重复计算。
4. 若有时间占比 f、同机路径加速比 s，串行无其他变化的理论上限才是 `1/(1-f+f/s)`，不能把客体指令占比代入当作时间。实际调用稀少、置信区间不超过 A/A 波动、C 已足够、长尾或镜像倒退、语义/兼容/安全未验证，任一成立即暂停汇编投产。只有通过上游合同、完整产品和恢复验证，才值得另开实现 PR。
