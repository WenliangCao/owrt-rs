# CI 验证账本

执行快照 `83d5b650011d0a44687605396bbe544d53f0e724`，主线对照 `6a4092098c07a0252f464de7de922ab4e85b384b`。
建议只把 `ci` 的 `host-tests` 设为所有 PR 的必需检查，要求最新合并结果通过。此处仅建议，未改变规则。

## AArch64 调度对照（历史范围）

`ssh oracle`，4 核 Linux AArch64 GNU，Rust 1.100.1，huacnlee/cargo 0.103.0-2。基于 `a4db8cb1` 的临时源码树，覆盖当时未提交的 `tools/owrt-tools/src/rust_check.rs` 和 `tools/benchmark/ci_host.py`，这两个文件随后原样提交到 `c2124dc69dabad04c5c2adc2d3f2ea0cd772590a`。复验用该提交的完整历史检出，运行 `cargo -V | grep -F huacnlee/cargo && python3 -B tools/benchmark/ci_host.py`。普通用户，需要 sudo -n 和网络命名空间。计时仅覆盖同一 runner 的 `rust-check test`（15 crate，包括工具、私有测试），不含启动器构建、fmt、check、Clippy、benchmark crate、musl 或 Actions 环境准备。

|顺序|墙钟秒|子进程 CPU 秒|多重集记录|
|---|---:|---:|---:|
|预热并行|42.28|50.30|3335|
|串行 A|102.00|26.21|3335|
|并行 B|41.45|25.81|3335|
|并行 B|41.09|25.62|3335|
|串行 A|100.56|25.63|3335|

五轮按日志文件、用例名、进程标记、移除时间后的 summary 比较多重集完全一致。含重复和 ignored 行，不能当成独立测试数。两次均值 101.28 → 41.27 秒，墙钟下降 59.3%，CPU 差异未定。后续主线新增测试，勿用 3335 作为新提交阈值。

## GitHub 端到端与实际覆盖

[主线 233 秒](https://github.com/WenliangCao/owrt-rs/actions/runs/49105769793) → [PR 187 秒](https://github.com/WenliangCao/owrt-rs/actions/runs/49107993774)，测试合并提交 `3edff032`，Ubuntu 26.04 x64。不同缓存与机器，非受控加速比。11 次额外 examples 检查被 all-targets 覆盖，保留普通编译及 Clippy。PR 未保存缓存。14 个 AArch64 musl release 配置 check，237 个脚本语法，6 文件 53 个 Python 测试。libtest 汇总 3281 → 3289，含嵌套子进程和重复配置。组件执行记录逐项一致。新增两个 runner 测试、两个 benchmark 示例配置各三项。另有两项 runner 测试改名并拓展。

- 单独隔离执行 DNS 19 项、odhcpd 2 项，使用私有 ubusd-rs。procd 和 DNS 所有进程套件仍走隔离 runner，核对独立进程标记。
- 未执行 DNS 精确 C 配置 4 项、缓存 5 项、测量 2 项和 stock rootfs 替换 1 项。未执行 SDK 链接、完整 C 差分、固件、设备或恢复验收。
- [可选变异实跑](https://github.com/WenliangCao/owrt-rs/actions/runs/49107989029) 29 秒，5 个组件 20/20 触发断言。`gh workflow run ci.yml --ref ci/verify-execution-fc31d52b -f mutations=true`。旧判定器误收 9/7/5 项，当前 0/0/0。

## 复验与证据保留

在具备完整 Git 历史的 Linux CI 或 oracle 上用普通用户运行。需要 Rust 版本文件列出的目标、Clang、C 编译器、Python 3、nftables、iproute2、libcrypt-dev、util-linux 和非交互 sudo。不要在设备上运行。

```sh
set -e
cargo -V | grep -F huacnlee/cargo
make check-toolchain check-toolchain-negative
make -j2 check-tools check-target
make fmt-check test check-rust check-benchmark
```

下面的命令可在仓库根目录重放历史对比。原始 Actions 日志按平台策略过期。Rust artifact 保留 30 天，变异日志保留 7 天。过期后可在相应提交复跑，墙钟和压缩哈希不保证重现。

```sh
set -e
d=$(mktemp -d)
for run in 49105769793 49107993774 49107989029; do
  gh run view "$run" --json headSha,jobs
  gh run download "$run" -D "$d/$run"
done
python3 -B - "$d" <<'PY'
from pathlib import Path
import sys
sys.path.insert(0, 'tools/benchmark')
from ci_host import inventory
old, new = [inventory(next((Path(sys.argv[1])/r).glob('rust-host-*')))
            for r in ('49105769793','49107993774')]
print('removed', old-new, 'added', new-old)
assert not [key for key in old-new if key[0].startswith('components-')]
PY
```

| 运行 | 下载档案 SHA-256（Actions API digest） |
|---|---|
| 主线 Rust | `163543340da42a8fe46e23d486efc9febe39d092aa583c0f89df455f400473b9` |
| PR Rust | `170dec1561f1255a41e8d27d320e4696b1a006e0cb028e47ab38077466df2ec9` |
| 手动 mutation-logs | `5bf866d486f0e3285acc62bcea08e743c98487b7b242ea608488d23a9bf864bd` |

`inventory` 得到 3458 → 3468 条记录。删项仅为 `rust_check` 中替换的两个旧检查名和变化的工具汇总行。格式计划从检查两层组件目录改为核对全部 17 个跟踪 manifest，示例清单扩展到工具。日志数量 119 → 110（去 11 加 2）。主线 Rust 步骤 162 秒、工具 16 秒、安装依赖 11 秒、缓存存回 6 秒。候选 Rust 步骤 104 秒、工具与目标并行 54 秒、依赖已满足、缓存存回跳过。前一组主线 `f6c19c19` 与 PR `3e7080d5` 的 job 分别为 295 和 156 秒（49104157229、49105356603）。缓存冷热和并发负载会改变收益，尚无冷缓存长期分布。

## 组件账本

计数来自 `components-*-test-default.log` 的 libtest 成功汇总，包含内部重启的子测试，排除另列的配置和私有组。每个 crate 的测试名、模块路径、拒绝或忽略原因见同名日志。没有用源文件个数或行数估算分支覆盖。合同与可执行的上游比较见[组件索引](COMPONENTS.md)和 [C 差分](C_DIFFERENTIALS.md)。

| crate | 默认 | 路径与可发现的错误 | 仍需另验 |
|---|---:|---|---|
| platform | 15 | directory、信号管道、errno、readiness、描述符传递 | musl 布局、真实信号时序 |
| ubus | 84 | conn 分帧和期限、blob 类型、JSON 字节、摘要 | libubus 客户端互操作与长时间压力 |
| uci | 62 | parse、delta、缓存、提交失败、CLI 引用和索引 | C 的命令、状态码和文件副作用 |
| reload-config | 19 | engine 基线、删除与顺序、trace、syslog | 真实调度和持久化故障 |
| logd | 29 | stream、ring 回绕、帧边界 | 镜像 logread 过滤及内核流 |
| httpd | 86 | HTTP 帧、CGI、文件、连接取消、ubus 转发 | 镜像 TLS 与真实客户端 |
| fw4 | 40 | sections、flowtable、offload、规则生成 | 固定 firewall4 与硬件路径 |
| rpcd | 102 | iwinfo、session、文件、重连、uciobj | 插件、LuCI、实际驱动 |
| ubusd | 55 | server、client、ACL、恢复，另有 fuzz 示例 1 | C 客户端以 root 和 ubus 用户运行 |
| netifd | 212 | proto、config、ip、wireless、netlink，库复用二进制测试 | 延时接口、真实内核状态、完整 34 项差分 |
| procd | 97 | instance、rcs、dispatch、watch，另有全特性 97 和进程所有权 | 真实 PID 1、启动、升级、看门狗 |
| dnsmasq/platform | 6 | process、datagram、interfaces、poll | 目标系统调用和资源限制 |
| dnsmasq | 1020 | dns、dhcp、config、daemon、hosts、TFTP，另有全特性 1020、进程与私有组 | C 语义、PGO 冻结版本、长期负载 |
| odhcpd | 89 | DHCPv6、RA、control、kernel、租约，另有私有 2 | C 回复、真实链路及计时 |
| owrt-tools | 176 | 运行器、镜像清单、冻结输入、PGO、设备窗口模拟、统计 | stock rootfs 替换与完整发布 |
| benchmark | 24 | CLI、进程时钟、失败请求、计数，全特性 25，示例每配置 3 | 实际负载、噪声和回滚 |

### 检测能力实验

- `tools/audit/mutate.py --current-only` 在临时 Git 归档逐一替换表达式。先通过相同过滤器的正对照，再要求 libtest 失败并出现断言或 panic 证据。编译失败与空选择均使实验无效。ubus 9 项覆盖摘要填充、长度、短读错误、JSON 转义、代理对、blob 类型及 NUL 等，uci 4 项覆盖复制、编号、分隔符和引用，logd 2 项覆盖边界和回绕，reload-config 4 项覆盖摘要解析和基线顺序，procd 1 项覆盖读空文件。仅代表这 20 个变异。原有历史与扩展变异入口保留。
- `tools/audit/check_receipts.py` 用同一批合成结果比较 `9ff2a206` 与现行无线、超长日志、环回绕判定。空 JSON、异常状态、截短输出等即使两边相同也应拒绝。仅执行固定哈希的判定片段。21 个误收是历史对照，基线主线已修复，本次接入持续检查。
- 在临时 `platform/src/lib.rs` 末尾追加 `#[cfg(all(target_arch="aarch64", target_env="musl"))] compile_error!("musl-only-mutation");`。oracle 上 GNU `cargo check --locked --all-targets` 成功，musl `--release` 检查报指定错误。在临时 `examples/check.rs` 写入 `#[cfg(not(test))] compile_error!("example-normal-mutation"); fn main() {}`，`--all-targets` 与 `--examples` 都报相同错误，故去掉重复命令。以上均为编译路径实验，不计入 20 项。
- `rust_check::tests` 注入空结果、无匹配、错误名称、漏进程标记、普通套件新增忽略、嵌套或块注释中的伪 forbid、带注释的合法 TOML。旧前缀筛选会跳过移到新模块的私有测试。新入口将普通运行的忽略项与 lib/bin 列表及实际成功名称核对。只按精确名字豁免外部用例。进程标记只证明到达记录点，不能证明各断言质量。libtest 文本格式受 Rust 版本约束。删除测试、条件编译掉单项、测试体提前成功仍可能逃逸。
- [头文件检查](CI_HEADERS.md)记录 `FRA_SRC` 和带注释的 `nofile` 错值被旧提取器漏掉的反例。合成扩展不具备 SDK 证明力。[脚本检查](CI_SCRIPTS.md)记录子目录、解释器、归档完整性与中断实验。最初 186 → 236，主线后续又加入一个脚本。嵌套 Python 回放原先未发现，现按跟踪文件单独运行，空套件失败。

## 运行策略与取舍

| 频率 | 选择和理由 | 边界 |
|---|---|---|
| 所有 PR、main 和手动 | `host-tests` 首先核实工具链和反例，防止用错误编译器产出绿灯。脚本、Python、仓库契约和判定回放拦截错误测试入口、坏链接、错误忽略和部署辅助逻辑退化 | 第二套编译器不在时两类反例跳过。忽略样本无法识别任意私密内容。语法不保证运行期行为 |
| 同上 | Rustfmt、普通 all-targets、Clippy、锁文件、禁止警告。保留普通编译以覆盖非 Clippy 配置。release musl 暴露目标架构、libc 和非调试条件。五个 DNS fuzz 入口做 API 编译检查 | 无完整特性幂集、模糊探索、非 Cargo 探针全编译或 SDK 链接。跨编译只检查当前源码 |
| 同上 | 默认与全特性、适用 doctest、独立示例、进程隔离、基准 release 构建和三个 C 文件语法。阻断真实行为断言、测量器失真、工具回归。保留完整 Git 历史核对冻结档案，去掉旧版缺历史直接成功路径 | 同一 libtest 仍单线程。只让已有独立网络、挂载和 PID 命名空间的两套与其余串行测试重叠，仍共享宿主 CPU 和磁盘 |
| 条件 | `mt76-wed-kmod` 保留路径触发与手动构建，检查 SDK 编译和 vermagic，涉及补丁时复核。组件可观察行为改变时跑相应 C 差分，改判定器时加 `--prove-red` | 路径过滤有 300 文件限制，大改动手动补跑。该实验模块不等于发布模块。不要设成全局 required |
| 按需 | 手动 `mutations=true`，以及 [审计工具](../tools/audit/README.md)、并发模型、状态机、资源、恢复、模糊测试、Miri 适用子集和长时测量。变更特性时测单项，依赖变更时另查公告 | 固定文本变异易随重构失效，模型和历史读码账本不自动跟随生产实现。未添加无专人处理结果的定时任务 |
| 发布 | [发布流程](RELEASE.md) 的 PGO 三阶段、x86 SDK、ABI、APK、mt76、镜像内容与哈希、双构建、AArch64 rootfs、C 对照和人工恢复资格 | PGO 按冻结提交构建，必须审查与主线的差异。完整镜像最近三次成功运行约 32–73 分钟。`make ci-image` 当前未单独调用 `ci_build_mt76.sh`，不要用它代替正式 workflow。未触发发布或连接设备 |

[GitHub 限额](https://docs.github.com/en/actions/reference/limits)和[缓存规则](https://docs.github.com/en/actions/reference/dependency-caching-reference)决定缓存策略。抽样时 20 个 PR 缓存占 8,352,293,068 字节，主线单份约 450 MB。PR 可恢复主线前缀，其他 PR 无法复用其写入。仅成功 main push 按锁文件、编译输入和工具链更新。保留 fork 实际使用的共享目录，不覆盖 target。新保存路径尚待首次主线 push 验证。公开仓库标准 Linux runner 免分钟费，减少运行时间和缓存写入不折算成账单节省。

借鉴 [OpenWrt](https://github.com/openwrt/actions-shared-workflows/blob/main/.github/workflows/packages.yml) 的主线写缓存和取消过时 PR。[Rust](https://rustc-dev-guide.rust-lang.org/tests/ci.html) 的分批入队适合耗时更长的矩阵。本仓库共享 platform、ubus、路径引入和冻结输入，按 PR 路径剪枝难证明完整性。单 job 避免重复下载、跨机转存及跳过状态。沿用 [SQLite](https://sqlite.org/testing.html) 的分层验证思路，把慢速资格检查留在发布。原生 ARM runner 可以补 GNU 执行差异，仍缺固定 SDK、rootfs 和设备，暂不复制整套 PR 作业。公开 PR 不接入长期 oracle 主机。不自动重试测试，防止隐藏时序问题。
