# 常量与头文件验证

两个验证器保持原有参数接口，依赖 POSIX sh、Python 3 和支持 C11 的 C 编译器：

```sh
sh tools/check_netlink_consts.sh components/netifd/src "$CC"
sh tools/check_rlimit_consts.sh components/procd/src/sys.rs "$CC"
python3 tools/test_header_consts.py
```

`CC` 参数可以包含编译器及空格分隔的 flags；包含空格的路径请使用 wrapper。
默认第二参数为 `cc`；直接运行脚本时，环境变量 `CC` 不会替代第二参数。
测试程序读取环境变量 `CC`，默认也是 `cc`。
两个验证器只生成 C 静态断言并用 `-std=c11 -c` 编译，不链接、不执行目标程序；
可直接使用目标交叉编译器。临时文件位于 `${TMPDIR:-/tmp}` 下的唯一目录，退出时清理。
解析失败、输入缺失、头文件缺名称、值不一致及编译器失败均返回非零，并保留诊断输出。

## 覆盖范围

| 验证器 | 输入 | 当前断言数 | 范围 |
|---|---|---:|---|
| netlink | `components/netifd/src/{netlink,sys,ethtool}.rs` | 116 | 下列名称前缀的无符号整数常量 |
| rlimit | `components/procd/src/sys.rs` 的 `RLIMIT_NAMES` | 14 | 整张表逐项对照 `RLIMIT_<大写名称>` |

netlink 前缀为 `RTM_`、`IFLA_`、`IFA_`、`RTA_`、`RTAX_`、`RT_TABLE_`、
`RT_SCOPE_`、`RTN_`、`RTPROT_`、`RTNH_F_`、`IFF_`、`NLM_F_`、`NLMSG_`、
`NLA_`、`AF_`、`RTNLGRP_`、`NDA_`、`NUD_`、`NTF_`、`FRA_`、`FR_ACT_`、
`SIOC`、`ETHTOOL_`、`ETH_`、`DUPLEX_`、`SPEED_`。
相对原脚本的 106 项，补入现有 `FRA_*` 三项、`FR_ACT_UNREACHABLE`、`NTF_*` 两项、
`ETH_SS_FEATURES`、`ETH_GSTRING_LEN`、`DUPLEX_HALF`、`SPEED_UNKNOWN`。
`RTNLGRP_*` 检查的是组号，而非 `grp()` 转换后的位掩码。
`SPEED_UNKNOWN` 在 C 中是 `-1`，按其 Linux u32 协议表示比较为 `UINT32_MAX`。

netlink 接受十进制、十六进制、二进制、八进制整数、数字下划线、无符号类型后缀、
括号、`|`、`<<` 和 `u{8,16,32,64}::MAX`；不执行 Rust 表达式。
选中前缀的声明若采用其他类型或表达式会失败，不能因换行、可见性或表达式格式改变而静默跳过。
三个输入文件各自必须至少有一项。rlimit 完整消费表体，接受换行、注释、十进制/十六进制、
数字下划线及 `i32` 后缀；拒绝空表、重复名称及未解析表项。

这些是有限 Rust 源码格式的提取器，不是 Rust 解析器；支持普通行注释和非嵌套块注释。
不解析宏展开或条件编译，所有选中声明都会检查；新增语法需同步维护验证器和测试。
不检查其他文件、新增前缀、裸数字、结构体布局、syscall 号、内核行为或常量是否被正确使用。
`ethtool_modes.rs` 的模式表也不在范围内。合法删除一个声明或表项不会自动判为错误；
当前断言数是审计快照，不是锁定清单。

## 检测能力与头文件匹配

selftest 会在唯一临时目录复制输入，通过真正的 C 编译器检查原有及新增前缀的错误值、
位运算、组号、换行和后缀格式、不能解析的表达式、输入缺失、空输入、重复 limit、未知头文件名、
编译器失败及临时文件清理；也会用 `#include_next` overlay 改写 netlink 和 rlimit 的头文件值。
一个 wrapper 拒绝非 `-c` 调用，用于验证不依赖链接和执行。

测试专门提供合成的 `RTN_FAILED_POLICY=12` 头文件扩展，使常见 Linux 主机可验证检测逻辑；
该 fixture **不是 OpenWrt SDK**，生产脚本没有添加 fallback。
因此 selftest 通过不能证明当前源码匹配目标镜像头文件。

在 `ssh oracle` 临时目录中，
使用 AArch64 Linux、Ubuntu GCC 15.2.0 验证：

- 原生头文件：rlimit 14 项匹配；netlink 因缺少 `RTN_FAILED_POLICY` 失败。
- 显式合成扩展：netlink 116 项、rlimit 14 项匹配，12 组 selftest 全部通过（1.842 秒）。
- 旧版反证：`FRA_SRC` 从 2 改成 99，旧脚本仍报 106 项匹配；
  `nofile` 从 7 改成 99 并加行尾注释，旧脚本仍报 13 项通过。新版均拒绝。
- 执行了 `sh -n tools/check_netlink_consts.sh tools/check_rlimit_consts.sh`、
  `shellcheck tools/check_netlink_consts.sh tools/check_rlimit_consts.sh`、
  `python3 tools/test_header_consts.py` 和原生 `sh tools/check_rlimit_consts.sh`。
  shell 语法及 ShellCheck 通过；没有 Rust 构建或设备操作。

缺少 `RTN_FAILED_POLICY` 与仓库审计中记录的 OpenWrt 6.12 补丁差异一致，见
[审计证据](reviews/OWRT_RS_ENGINEERING_AUDIT_20261212.md) 的 106/106 检查记录及其中引用的 670/671 补丁。
本次没有取得或验证完整目标 SDK。不要为让主机检查变绿而在生产验证器定义缺失名称，
也不要据此修改 Rust 数值。

## 接入

`make check-tools` 通过 unittest discovery 运行上述自测。真实目标核对另用
`make check-netlink-consts check-rlimit-consts CC="<target-cc> --sysroot=<sdk-sysroot>"`，
使用应用目标内核补丁后导出的 UAPI 和对应 libc 头文件。不要混用宿主头文件。
