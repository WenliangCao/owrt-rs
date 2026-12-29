# 审核修订后的完整成品（2026-12-22）

[原始审核](https://github.com/WenliangCao/owrt-rs/pull/149#pullrequestreview-6455736569)对应首次候选 `65dc7174`。[首次实测](final-products.md)仅保留为历史。下文实测的是**审核后生产 SHA `4ce49d66a3a148bf4a5964cfb85a6310ff4b1a84`**，不是旧镜像或两程序混合 fixture；未作 AX3000T 实物验收、未刷写/发布。

## 审核处理

| 审核项 | 实际处置 |
|---|---|
| DNS 008 / 021 / 026 | 在 Rust 采用 .7 的 SOA 归属和标准记录字段：完整标签、ASCII 大小写无关、两个名称后固定五个 32 位字段位于同一记录。合法普通 SOA 的负缓存 TTL 仍取记录 TTL 与 MINIMUM 较小值。另同步 023 对请求 ECS 的当前选项长度要求。[代码提交 684f6659](https://github.com/WenliangCao/owrt-rs/commit/684f6659207b415892fc3152a55b167d43b457ef)。 |
| DNS 019 / 024 / 025 | 官方 C 包带完整修复；Rust 本地源复用是有意保留的不同传输合同，不称防御等价。[决策与三条正常多目的地/复用测试](../../decisions/0112-dnsmasq-upstream-udp-pool.md)。 |
| DNS 补丁全表 | [001–036 完整处置及 100/200 的继承说明](dnsmasq-patches.md)，分别记录已有、修复、不适用与刻意不采纳。 |
| 迁移专属工作流 | ARM 控制、旧基线、包选择、分阶段测试、WAN、修订复验与训练改为手动；主分支不因历史标记自动启动。完整构建仍走 `make image VERSION=25.12.7`，真实冻结输入更新时只有工作分支自动启动；四方手动支持真实 run/源码 SHA，同仓库精确核验代替硬编码分支。观察器不能掩盖生产 `root-member.py` 变化。保留旧证据，未打新标签、未删除资料。 |
| procd、HTTP 及共用 .6 路径 | procd 对混合环境数组返回 INVALID_ARGUMENT，不部分合并，也不排队；`ASYNC=0` 仍为 NOT_SUPPORTED（[b9d40835](https://github.com/WenliangCao/owrt-rs/commit/b9d408350f8cba4646c21eb91c853ce4353a96f5)）。HTTP 的 `-W <0` 恢复自动值，0 仍明确关闭每来源限制（[3540a58f](https://github.com/WenliangCao/owrt-rs/commit/3540a58f8a87cf8c3d7957754275fff2e3245156)）。[共用 .6 的行为与天线规则](../openwrt-25.12.7-audit.md#审核补遗产品契约与范围)明确记录。 |

## 重新冻结、双重构建与逐字节复现

- [原生 ARM 训练](https://github.com/WenliangCao/owrt-rs/actions/runs/51012306137/job/157491402485)：13 个 SOA + 1 个 ECS 测试、7 个普通合成 DNS/DHCP 负载的 24,000 个正确结果，0 错误或超时。新 LLVM 计数 1,368,784 B，SHA-256 `8ce0033e9a12980b4406b0ce162873a5cb7796e2a990a7a072f339f9308d18cf`，11 项输入严格核验，未替换为旧 PGO 或放宽校验。[完整 host CI](https://github.com/WenliangCao/owrt-rs/actions/runs/51014034172/job/157497380465) 实际运行了新增 procd/HTTP/DNS 用例。
- [独立 A](https://github.com/WenliangCao/owrt-rs/actions/runs/51014022843/job/157497267738)、[独立 B](https://github.com/WenliangCao/owrt-rs/actions/runs/51014022843/job/157497267763) 与 [CI 整包比较](https://github.com/WenliangCao/owrt-rs/actions/runs/51014022843/job/157607574012) 全部成功。另下载两个真正的整包，各先比对 GitHub ZIP 摘要再比较内层的 **18,872,608 字节**，全部一致，SHA-256 **`37adf55e0cb377bfd5c5f40d2501a3abe45265477df6f0da929ff8eaf05479b8`**。22 个构建程序、24 个完整原版 LuCI feed APK 的摘要与 8 份原始收据均相同。审核版有效 SquashFS 14,468,232 B，SHA-256 `76deb96c0523ce964acbe20459c3d6a1ce089819742bbd706be0b17fc91d1af0`；比首次候选少 1,540 字节，整包大小不变；较精确旧 main 整包仍多 51,200 字节。
- 逐项核对初稿 B 与审核版 B 的真实输出：22 个 Rust/Wasm 项只变了 **dnsmasq、procd、httpd** 三个 ELF；另 19 项、完整内核 FIT（SHA-256 `718227c145dbee7f0c7fa2b6c8c72ba72fb3efb761161c140bcd3be656aeafee`）、内核源码覆盖收据、164 包清单及 24 个原版包完全相同。没有重新混装旧 kmod、改变 wpad 或调整 ring。

## 审核版四方功能与性能

[全量 CI 和收据](https://github.com/WenliangCao/owrt-rs/actions/runs/51046716351/job/157608234177)将审核版与官方 .7、已发布 v0.6.0 及精确旧 main `1f4266b2` 的完整镜像同轮比较：

- 四套各自内核、模块和用户态达到晚期启动并通过 IPC；普通 UCI 提交、自动生效及恢复均通过。16 个实际 ubus list 客户端×服务端组合、576 个 UCI 读取、32 个 DNS 重载前后 A/AAAA × UDP/TCP、96 次 libz 读写互操作均成功。
- 真正安装的 `sysupgrade -T` 有 16 次正确接受、16 次错误分区拒绝；四份合成备份到四个新临时 overlay，16/16 恢复。没有写 MTD/NAND、执行 cron 恢复钩子或使用私人配置。
- 四套各有 2 次 DHCPv4 ACK、1 次 IPv6 IA_NA RENEW 与 2 次 REPLY，且每套原已建立的 IPv4、IPv6 TCP 均跨续租续用。WAN 用私有 veth 与普通 ARM runner 内核；fw4 只验证规则生成，IPv6 不包括 PD/DS-Lite。DER 四组通过、常规 PEM 链只有原版 .7 和审核版候选通过，两个历史项目版拒绝 PEM 的事实保留。

同轮原生 ARM 普通负载中位数（[原始样本](reviewed-arm-measurements.json.gz)，gzip 内原始 JSON SHA-256 `46ea60d6b263ad75efec1691385c632ea9c287eb57cda0d3e608ae63d7402a83`）：

| 量测 | 官方 .7 | v0.6.0 | 精确旧 main | 审核版 |
|---|---:|---:|---:|---:|
| UCI get，1024 段，ms（各 72 次） | 2.854 | 1.771 | 1.025 | 1.028 |
| ubusd PSS KiB / CPU µs/次（各 4 进程×64 次） | 912 / 45.70 | 500 / 54.24 | 552 / 46.06 | 552 / 46.72 |
| 本地 DNS PSS KiB（其中匿名） | 1116 (112) | 2360 (184) | 2386 (210) | 2384 (208) |
| 本地 DNS CPU µs/答复 | 9.02 | 9.71 | 9.39 | 9.26 |
| 本地 DNS RTT p95，µs | 23.03 | 23.93 | 23.65 | 23.41 |
| libz 解码 16 MiB，ms（各 24 次） | 10.823 | 11.136 | 11.134 | 10.814 |

DNS 每套 4 新进程×128 普通 A/AAAA，候选及旧 main 的逐进程 CPU 范围约 9.07–10.36 / 9.00–10.26 µs/答复，有重叠；PSS 和尾延迟相对旧 main 无明显变化，比官方原版仍多 1,268 KiB DNS PSS。两批 CI 宿主的绝对计时不能互相相减当作改动效果。仍未做[同板启动、双频漫游、硬卸载/FE 吞吐、实物 NAND 或多日长稳](board-handoff.md)；这些软件验证不构成硬件性能或发布结论。
