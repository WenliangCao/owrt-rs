# 宿主脚本检查

从仓库根目录运行（Python 标准库，无 Rust 构建）：

```sh
python3 -B tools/check_host_scripts.py
python3 -B -m unittest discover -s tools -p 'test_host_scripts.py' -v
```

根 Makefile 的 `check-tools` 应调用第一条命令；现有 `test_*.py` discovery
自动包含第二条的测试。入口使用 `python3`，无需设置可执行位。

## 递归语法检查的边界

原 Makefile 只覆盖 `tools/*.sh`、`tools/benchmark/*.sh` 和三个指定的
`packaging/image` 脚本。审计快照中共 186 个文件；新入口覆盖 236 个，增加 50 个：

- `tools/dnsmasq`、`tools/r70`、`tools/mt7981b` 等嵌套目录，以及原两层目录内无 `.sh` 后缀的 shell 文件，共 25 个。
- `packaging/image/mt7981b`、OpenWrt 包的 init、switch、hotplug 和 dnsmasq shell 文件，共 25 个。

检查器递归遍历 `tools` 和 `packaging`，跳过符号链接文件与目录、`.git`、
`target`、`__pycache__`。所有 `.sh` 和第一行声明 `sh`、`ash`、`dash`、`bash`
的文件均纳入；识别直接解释器、`env bash`、`env -S bash`，不依赖可执行位。
Bash 文件调用 `bash -n`，其余调用 `sh -n`。`.sh` 中未知解释器和缺失源目录
会失败。每个解析进程限时 10 秒；任一失败使入口失败并显示文件路径。

解释器使用清洁环境，避免执行调用者的 `BASH_ENV`、`ENV` 或导出函数。
`/etc/rc.common` 等 shebang 参数不执行。只解析文件本身：heredoc 内生成的
脚本、Makefile 中嵌入的脚本、运行期命令存在性及 BusyBox 行为不在此检查范围。

## 休眠自测的取舍

先审查代码，再决定哪些可以进入默认宿主检查；没有直接运行下列特权测试。

| 自测 | 输入与行为 | 默认宿主检查的处理 |
|---|---|---|
| `native_trial_guard_selftest.sh` | Linux `/proc`、虚拟时钟、替换 rollback、`flock` 和被杀死的锁持有者 | 已在原 `check-tools` 中，无需重复包装 |
| `check_network_config_selftest.sh` | stdin 文本判定 | 已在原 `check-tools` 中 |
| `netifd_config_diff.sh --selftest` | 在 root 检查前退出，仅用内置文本测试 reference 判定 | 已在原 `check-tools` 中 |
| `power_archive_selftest.sh` | root、精确 rootfs、`mknod`、chroot；检查 gzip 与证据保留 | 将纯文件行为移植为普通用户临时目录测试；原精确镜像测试保留 |
| `power_guard_selftest.sh` | rootfs、真实 recorder 二进制、chroot、虚构 `/proc`、启动路径恢复 | 仍是显式镜像集成检查 |
| `stack_trial_guard_selftest.sh` | rootfs、部署 bundle、`ns-exec`、mount、chroot、reboot recorder | 仍是显式镜像集成检查 |
| `p6_switch_selftest.sh` | rootfs、sudo、PID/mount namespace、BusyBox、每场景真实等待 4 秒，共四场景 | 不提升为默认检查；超时上限每场景 15 秒 |
| `r84_switch_selftest.sh`、`r92_apk_upgrade_selftest.sh` | rootfs、bundle、APK、namespace/mount；后者启动私有总线和 daemon | 仍是显式镜像集成检查 |
| `r65_selftest.sh`、`netifd_suite_selftest.sh` | rootfs、候选二进制、完整差分驱动；注入 daemon 故障 | 仍需真实差分输入，不能用空 fixture 冒充覆盖 |
| `benchmark/stack_cycle_selftest.sh` | rootfs、bundle、namespace、真实 C/Rust daemon、总线 readiness 等待 | 仍是显式集成检查 |

`image_substitution_test.sh` 还会直接执行 Cargo 测试，故未运行；
`toolchain_negative_test.sh` 检查安装的工具链身份，有独立 Make 入口，未纳入本次测试。
这些集成测试的成本来自 rootfs 复制、特权设置、daemon 启动和真实等待，不能从
本次小 fixture 的时间推导其整体耗时，也不能把宿主 gzip 测试当作精确镜像证明。

## 新增离线回归

`test_host_scripts.py` 的 9 个 unittest 仅执行语法检查器和已审计的
`power_archive.sh`。所有 fixture 都在 `TemporaryDirectory` 下；环境仅保留
本地命令路径与临时目录，禁止命令桩包括 ssh/scp/curl/wget/cargo/sudo/reboot/mount。
不启动服务，不请求网络，不读取设备或私有捕获，不需要 SDK、root 或编译器。

归档测试使用真实宿主 `gzip`、`sha256sum`、`awk` 和 shell，仅把全局 `sync`
替换为 no-op，避免刷新整个宿主文件系统。因此它验证文件行为，不验证断电持久性：

- 完成的启动目录中四类二进制证据逐字节解压一致；当前启动目录完全保留；重复执行不重复归档记录。
- `.gz.partial` 中断恢复，以及已有完整 `.gz` 但原件尚未删除时恢复。
- 损坏 gzip、内容不匹配的有效 gzip、压缩器失败均返回非零并保留原件。
- 符号链接启动目录和符号链接源文件被跳过；空目录树是 no-op。

语法检查 fixture 覆盖嵌套与含空格路径、无后缀 init、非 shell 文件过滤、
Bash 方言选择、缺失源目录拒绝、三个嵌套语法错误，以及启动钩子和脚本体不执行。

## oracle 证据与复现

最终验证与 mutation 在 `ssh oracle` 的唯一临时目录
`/tmp/owrt-host-scripts.eiXsAg6S` 运行；子 fixture 通过该目录下的 `TMPDIR`
创建。首次传输在另一个 `mktemp` 目录试跑，其 fixture 使用默认系统临时目录并自动清理。
Mac 仅编辑与传输。无 Rust 构建、设备、部署或推送。

复现时从仓库根目录创建新的唯一目录，并只传输源文件：

```sh
scratch=$(ssh oracle 'umask 077; mktemp -d /tmp/owrt-host-scripts.XXXXXXXX')
COPYFILE_DISABLE=1 tar --no-xattrs --exclude=target --exclude=__pycache__ -cf - tools packaging |
  ssh oracle "tar -xf - -C '$scratch'"
ssh oracle "cd '$scratch' && mkdir tmp && TMPDIR='$scratch/tmp' /usr/bin/time -p python3 -B tools/check_host_scripts.py && TMPDIR='$scratch/tmp' /usr/bin/time -p python3 -B -m unittest discover -s tools -p test_host_scripts.py -v"
```

本次实测（单次 wall time，非性能承诺）：

| 调用 | 结果 | 时间 |
|---|---|---|
| `python3 -B tools/check_host_scripts.py` | 236 文件通过 | 0.75 秒 |
| `python3 -B -m unittest discover -s tools -p test_host_scripts.py -v` | 9 测试通过 | 1.19 秒；unittest 自报 1.066 秒 |

首次传输包含 AppleDouble `._*.sh` 元数据文件，计数膨胀为 439；弃用该次
计数，使用 `COPYFILE_DISABLE=1` 重新传输后得到上述 236 个真实源文件。

对 oracle 临时副本逐一进行以下 mutation，运行对应单测；每次都以
`finally` 恢复源码，未修改仓库中的生产脚本：

| 注入变化 | 捕获的测试 | 结果与 wall time |
|---|---|---|
| 移除当前启动目录排除 | `test_round_trip_current_boot_and_repeat` | rc=1，0.926 秒 |
| 接受已有压缩副本的 SHA-256 不匹配 | `test_corrupt_or_mismatched_copy_preserves_source` | rc=1，0.323 秒 |
| 遍历符号链接启动目录 | `test_symlink_boot_and_source_are_skipped` | rc=1，0.281 秒 |
| 停止遍历子目录 | `test_rejects_nested_syntax_errors` | rc=1，0.208 秒 |
| Bash shebang 改用 sh 解析 | `test_nested_sources_and_shebang_dialects` | rc=1，0.115 秒 |

mutation 全部恢复后，再次运行上述两条命令：236 文件通过（0.44 秒），
9 测试通过（0.55 秒；unittest 自报 0.465 秒）。这些时间不包含 SSH 与传输。

前述注入验证了测试能拒绝破坏保护条件和发现规则的变化。完整 `make check-tools`
由根 Makefile 的维护者集成后验证；此分工未改 Makefile 或 CI 文件。
