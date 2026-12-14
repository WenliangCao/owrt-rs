# fwtool 调查、契约与验证账本

路径相对 `fwtool-2025.10.03~04cd252e`，上游固定归档 14 个文件。
实现代码在 [components/fwtool](../../../components/fwtool)，
下文脚本在 [tools/fwtool](../../../tools/fwtool)。这是源文件、函数、判定和实验边界的
清单，不是动态行覆盖率、全路径证明或真机验证。

## 上游映射

| 上游 | 行为及实现 | 证据 |
|---|---|---|
| `fwtool.c:58–108, cleanup, main` (5) | `usage, open_file, set_file, cleanup, main` → `lib::parse/report/command`、`image::run`、`platform/entry.rs`。解析后才拥有一种操作；区分借用的标准流与本次打开的 OwnedFd。 | CLI 比对、GNU/严格 POSIX、组合短项、重复/互斥、位置参数、缺文件、`--`、路径字节、描述符短缺 |
| `fwtool.c:109–227` (6) | `trailer_update_crc, append_data, append_trailer, add_metadata, add_signature, add_data` → `format::Kind, Pending::scratch/seal`、`image::append/publish`。写入前分清签名和元数据，不反序列化负载。 | 双向对照、Python 独立编码、Cram 序列、写上限、短写、竞争、5 个故意写错的负对照 |
| `fwtool.c:228–283` (4) | `remove_tail, extract_tail, tail_crc32, validate_metadata` → `format::find` 返回借用切片，`crc::Tables::rewind`。外层通过不代替内层 CRC，未知记录不解释为签名。 | 位定义、完整长度低 16 位枚举、版本/flags/保留字节、链式查找、生成尾部、历史读取边界 |
| `fwtool.c:284–cleanup` (1) | `extract_data` → `image::Extraction::extract`；先输出过期块，尾部只旋转一次，先交付结果再截断；失败的 `-T` 有单独输出语义。 | 前缀先于 EOF，`-tTi-` 顺序、实际文件、管道、设备侧消费字节、`/dev/full`、部分输出和别名 |
| `fwimage.h`、`utils.h`、`crc32.h` | 头、尾、类型、字节序；只需要 BE32，不移植未用的 16/64 位及非 Linux 条件；`crc32_filltable` 和 `crc32_block` 由四路正向表和单字节反向索引替换。 | 原 CRC 向量、位定义、每字节和每路、反向重建、独立 zlib 编码 |
| `tests/test-crc32.c`、`tests/cram/test_{crc32,fwtool}.t`、`tests/artifacts/{metadata.json,key-build.ucert}` | 保留 5 个 CRC 答案（C 数组只初始化首字节，fox 包括 NUL）。复用公开的 516 B 不透明证书样本和元数据。在 512 KiB 上直接核对每个字节、状态及两次截断。 | `src/tests.rs`、`replay.py` 中 cram 和双向组；重述契约，未把运行 valgrind 或 ucert 算成实测 |
| 根、`tests/`、`tests/cram/` 三个 CMakeLists；`.gitignore`、`.gitlab-ci.yml` | 检查安装入口、测试开关、编译选项及上游测试入口。无需移植构建系统。 | 主机直接编译同一 C 源，设备侧使用发布 ELF；组件接入本仓库 Rust 门禁 |

上表涵盖 `fwtool.c` 的 **16/16** 个函数，不能据此推导所有系统调用、信号和存储
交错都已模拟。未将无用的宏和保留枚举翻译为新 Rust API。

## 可执行契约

- `fwtool` 只容许 `-I` 元数据追加、`-S` 证书追加、`-i` 元数据提取、`-s`
  证书提取之一。输入输出载荷路径 `-` 指向标准流；提取的固件 `-` 指 stdin，
  不能 `-t`；追加到名为 `-` 的文件按字面处理。`-t`/ `-T` 在追加时无效。
  `-q` 不隐藏 usage。成功 0，普通失败 1；见 [0045](../../decisions/0045-native-fwtool.md)
  的显式改动。
- `前缀 || body || FWx0 || crc:BE32 || kind:u8 || pad:3 || size:BE32`。
  size = body 长度 + 16。kind 0 为原样签名（写入上限 1,024），1 为 8 字节
  `version:BE32=0, flags:BE32=0` 加原样元数据（写入上限 30,720）。
  写入 pad 为零；非零 pad 和 flags 与 C 相同按不透明字节读取。读取历史 body
  上限 32,768，且在保留窗口中须有非空前缀。BE32 先验证再减，不依赖 C 布局。
- 元数据查询越过核验过的签名、扩展和新版 metadata；签名查询遇 metadata 即停止，
  不把其下旧签名当作新签名。未知类型只能跳过，永不解释或生成。命中时
  `-t` 保留前缀，去掉目标及其后的尾部；`-T` 送出该前缀。若载荷也到 stdout，
  顺序为早先完整块、命中载荷、保留尾块。无标记时 `-T` 原样流出并报未找到；
  跳过外层后才遇非标记时，兼容 C 的特殊顺序：当前前段、上次跳过的 body
  （新版 metadata 依 C 缩短 8 字节）、最后 16 字节。不得把失败流当作成功。
- 读取 B = 32,768；累计送出每个不再可能属于最后一对块的完整块一次。EOF 时
  留存 `N < B ? N : B + N % B`。最大合法的一对新记录 30,744 + 1,040 =
  31,784 < B，故不受读边界影响；这不是任意深度归档器。每个有效跳过都使长度
  至少减少 16，窗口 < 65,536，无递归或二次重复校验。仅在读取命名普通文件且
  长度 > 65,536、没有 `-T` 时，额外预读末尾标记；无标记不做整文件 CRC。
  对 `-`、管道、带标记输入、`-T` 不跳过应做的读入或核验。
- CRC 范围包括此前所有字节和本次 body，不包括当前 trailer。初值全 1，
  反射多项式 0xedb88320，无最终异或，即 Python `~zlib.crc32(prefix) & 0xffffffff`。
  设正向一步 `y = T[i] XOR (x >> 8)`，其中 `i = lo8(x) XOR b`。
  高八位 `hi8(y) = hi8(T[i])`，枚举全部 256 项互异，故
  `i = inv[hi8(y)]` 唯一，`x = ((y XOR T[i]) << 8) | (i XOR b)`。
  反向遍历尾部即得到前缀状态。四路正向按 GF(2) 线性分解，每路 256 个值与位级
  定义比较，覆盖 4 个输入字节与寄存器异或的所有组合。证明限于该递推式和表，
  不证明文件系统行为、编译器或密码安全。

## 验证范围

- `src/tests.rs`：8 个测试，两端同跑。包括 196,608 组反向单步样本、
  65,536 个连续长度及 4 个 u32 边界值、2,048 条由独立预期模型生成的 1–9 层链、
  8,192 个固定种子原始/结构化输入（截断和单比特损坏）、历史向量与全部 4 路。
  不宣称覆盖引导式长时 fuzz。另有主机集成测试 `tests/command.rs` 运行实际命令。
- `replay.py`：主机与 AArch64 用户态各 **328** 组。同一用例不跨端累加为独立证明。
  参数及路径 27，缺失/损坏 24，屏障和扩展 6，C 写 Rust 读和反向各 32，历史上限 4，
  Cram 5，块边界写入 64，验签输入/剥离输入/载荷共用 stdout/嵌套截断各 32，
  两份公开固件各 3。逐项比较状态、载荷、诊断（只替换程序路径）、stdout、
  映像内容及 inode，不只比较命令成功。两份输入只在副本上修改。
- Rust 专项故障和进度项（主机 27、AArch64 25）见 [compatibility.json](data/compatibility.json)。
  同步点是观察到排他锁或读到首字节，不靠睡眠推断；限制文件增量 7 字节触发
  部分追加、限制载荷输出 3 字节测试 `-t`，逐项回读。仅主机还测了关闭 stdout
  与低 fd 上限，避免假设 QEMU 的宿主描述符分配。未把上游未定义操作当对照。
- `screen.py`：在临时副本分别改变长度字节序、padding、类型、CRC 字节序和满额探测，
  要求特定测试运行且失败，不把编译错误当作检出。非性能判定的
  `test_bench.py` 也用未过噪声、方向不足及零基数反证统计门槛。
- [调用清单](data/inventory.json)由 `audit.py` 从固定根和上游压缩包重算，字面命中
  不等于执行次数。主机 `include/image-commands.mk`、`scripts/sign_images.sh`、
  `target/linux/ramips/image/mt7621.mk` 的追加/移除契约和两个包 Makefile 已核对；
  当前 Filogic 主机构建使用固定 tar 生产器和仓库实际三次 fwtool 调用顺序。未完整运行
  其他目标的构建。设备 `lib/upgrade/fwtool.sh` 消费证书、验签前缀和元数据，
  `emmc.sh` 使用 stdin 剥离，`stage2` 列出 RAM 根需复制的入口，
  `usr/libexec/validate_firmware_image` 聚合结果。只回放输入，不启动 eMMC 写入或 stage2。
- [全系统记录](data/guest.json)：无盘、无网、256 MiB QEMU virt / cortex-a53 TCG；
  25.12.6 armsr/armv8 Linux 6.12.112 加发布根中的相关用户空间，比较 3 个布局。
  从实际压缩根重新取回入口；运行未改的 `validate_firmware_image` 及
  `install_bin` + chroot。验证原始版、错误板名、主版本冲突、次版本保留配置冲突和
  强制签名时的拒绝。v0.4.1 无 ucert，默认签名项为 1 不代表验过签名。
  回退布局另查参数、占锁、权限、内容和运行库异常，回到 C 再回原生并逐项重复。
  无真实引导加载器、MTD/UBI、物理 RAM 压力、断电、密钥或真机。
