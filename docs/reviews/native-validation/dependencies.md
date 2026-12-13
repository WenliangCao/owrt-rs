# Dependency Elimination Ledger

范围：以 `6254af6a` 为源代码基线，以 v0.4.1 的其余发布文件为固定环境。
“移除”仅指实际重打并再次解压的离线 SquashFS；“验证完成”还要求相应设备
功能及恢复验收，本 PR 不作后一项断言。

| 对象 | 开启原生入口且有回退 | 实验性 native-only | 证据 / 限制 |
|---|---|---|---|
| C `validate_data` | 执行绕过，备份保留 | 原始二进制移除，路径由 Rust 硬链接接管 | 新 ELF 按 basename 分派；原文件 8,155 B |
| C `dt_parse`、`/lib/libvalidate.so` | 原生路径绕过；17,522 B DSO 为回退和二进制使用者保留 | 固定集合内可移除且实际移除，验证限定于离线 | 无新 Rust DSO、无 ABI 冒充；未知插件或新固件必须重新盘点 |
| `ubox` | 原版本保留，控制面包仅覆盖 CLI | 替换为剔除两个文件的同名包。去掉它对 `libuci20250120` 的直接边 | kmodloader 仍需 libubox、libgcc、libc；保留 modules.conf、rmmod/insmod/lsmod/modinfo/modprobe alternatives、ubox-any 以及两条生命周期脚本；procd、fstools 仍依赖 ubox |
| `libuci20250120` | 原生路径绕过；实际保留 | 保留 | 另有 libiwinfo20230701、netifd、odhcpd-ipv6only、procd-ujail、rpcd、uci、ucode-mod-uci 七条包依赖。运行时绕过不等于可删除提供者 |
| `libubox.so.20260213`、`libgcc_s.so.1`、`libc.so` | 保留 | 保留 | 不以静态 ELF 的出现推断 DSO 闭包消失；不借此删除 ubus、ubusd 或其他命令 |
| Shell / jshn / JSON / ubus | 现有 init 入口仍然使用。原生生产者可绕过 shell、校验子进程和 JSON 重建；远程注册仍有一条 ubus 请求 | 同左 | 发布脚本中成功一次命令，失败重调一次，没有改写这六个服务，不把“可以绕过”计成实际省下的进程 |
| ucode、无线和协议脚本 | 保留 | 保留 | 无线 schema、netifd 协议元数据不是 libvalidate DSL。没有声称减少它们的执行次数 |
| Rust | `owrt-uci/validation`、原生 ubus 组包函数；无新增生产 crate、无新生产 Cargo.lock 项 | 同左 | 复用 UCI、BlobBuf、平台 strtod 和 POSIX regcomp/regexec/regfree。静态 musl 代码和 DSL 增大单个 UCI ELF，未制造常驻缓存或新进程。两个名称、一个 inode；跨镜像/进程不假定页全部共享 |
| 新的冷路径 | 手工选择器、版本依赖、回退文件和清单信息 | 无选择器和备份；有替换 ubox 的包元数据 | 选择器仅使用已有 BusyBox ash、sha256sum、readlink、mktemp、cp、ln、mv、sync、rm、rmdir；正常校验不执行它。复制回退会在 overlay 额外占用一个文件 |
| 工具链/测试 | Linux、Python 标准库、SDK、QEMU、GNU make/tar、zstd、SquashFS、C 测试驱动、Rust examples、已有计量器 | 同左 | 均不装入镜像。`wire.c` 只在测试使用 libblobmsg_json/json-c；没有改 procd、没有增加常驻权限 |

## 为什么不是直接删掉 ubox

1. 固定输入取自同一发布镜像，排除设备节点后有 933 个普通文件（含 173 个
   ELF）、218 个软链、142 个目录。先验证安装库、完整路径/模式/内容/链接指纹，
   再查 `libvalidate` 和 `dt_parse`。仅有四处：`/sbin/validate_data`、
   `/lib/libvalidate.so`、`/lib/apk/db/installed` 和
   `/lib/apk/packages/ubox.list`。检查链接目标，单独解开并检查
   `scripts.tar.gz` 内 324 个文件。没有间接插件名生成、运行时下载或第三方
   overlay 的完备证明。
2. C CLI 的动态依赖含 libubox、libuci、libvalidate、libgcc、libc。
   仅凭 DSO 自身的 NEEDED 会漏掉 UCI：在这个镜像里，libvalidate 只声明了
   libgcc 和 libc。`readelf -d` 与实际 dlopen/解析对照共同限定结论。
3. 拆分保留 ubox 的包身份、原依赖中的其余项及原始 loader。仅在实验组用
   `ubox=2025.10.30~6f78fa49-r901` 锁定替代版本。两包一同放入临时根，
   实际 apk 解析所有权和依赖，安装后仍为 165 包，不强行覆盖冲突、不执行
   安装钩子。再次解压确认两个历史文件的状态、硬链接、原生入口和 kmodloader。
4. 下一步替换 kmodloader 时，需要重新验证五个名称、模块顺序、别名、配置、
   早期 init 依赖和恢复能力，再决定 libubox/ubus 系列包边。该步骤不包含在
   本 PR，也没有运行任何内核模块命令。

补充复查（使用 [README](README.md) 的同一输入，原始根，未装入候选）：

```sh
for f in sbin/validate_data lib/libvalidate.so sbin/kmodloader; do
  printf '%s\n' "$f"
  readelf -d "$INPUT/v041/$f" | grep NEEDED
done
awk '/^P:/{p=substr($0,3)} /^D:/{for(i=1;i<=NF;i++){
  sub(/^D:/,"",$i);if($i=="ubox"||$i=="libuci20250120") print p,$i
}}' "$INPUT/v041/lib/apk/db/installed"
```

## 与 #23–#31 的关系

[告警和收益口径 #23](https://github.com/WenliangCao/owrt-rs/pull/23)
提供镜像与软件包盘点思路；使用实际发布文件重新核查，不能用潜在动作数表示
CPU 节省。[#24](https://github.com/WenliangCao/owrt-rs/pull/24) 的成对测试和
[#25](https://github.com/WenliangCao/owrt-rs/pull/25) 的内存边界说明启发了
预定判断线、分离冷/热开销，未转用其它工作负载的数据。
[#26](https://github.com/WenliangCao/owrt-rs/pull/26) 不提供此路径的设备调用频率，
不能换算开机秒数或整机 CPU。[#27](https://github.com/WenliangCao/owrt-rs/pull/27)
提示应在目标 ABI 和真实 ELF 上判断；
[#28](https://github.com/WenliangCao/owrt-rs/pull/28) 的 blobmsg 直接生成与
[#29](https://github.com/WenliangCao/owrt-rs/pull/29) 的离线计量器分别用于验证
发送端和分配成本。参考 [#30](https://github.com/WenliangCao/owrt-rs/pull/30)
对共享 ELF 与独立恢复的拆分，以及
[#31](https://github.com/WenliangCao/owrt-rs/pull/31) 对 SDK 和运行时验收的分离。
没有引入这些功能的运行依赖。

各方案的 CPU、分配、RSS/PSS、峰值、ELF、压缩体积和未测量项见
[实测](measurements.md)。三个配置的差值是互斥比较，不得相加。
