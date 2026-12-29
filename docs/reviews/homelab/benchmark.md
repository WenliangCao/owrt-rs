# LuCI HomeLab 性能对照实验

本实验在 AArch64 oracle 的独立 QEMU TCG 虚拟机中比较两个 stage overlay。
结果只描述模拟 guest 和 QEMU 宿主进程，不能换算为 AX3000T 的 CPU、内存、闪存或无线性能。
实机测量仍需另行授权并准备恢复路径。

## 当前模型

总成本分为静态体积、CGI 渲染、QEMU 运行时和未覆盖的真实浏览器及设备成本。
baseline 的整个根普通文件为 47,134,068 B，发布参数 squashfs 为 11,513,284 B。
真实 overview 轮询每 5 秒一次，6 次覆盖 30 秒，QEMU 宿主 CPU 约消耗 25 秒。
当前共享四核主机噪声足以覆盖数个百分点，体积结果可以直接裁决，运行期结论必须超过自对照差异并复测。

## 测量方法

- 独立工作目录为 `~/luci-hl-d56e61794/bench-lab`，软链接复用公开 v0.4.1 根和下载内核。
- 独立端口为 `127.0.0.1:18086`，baseline 与 candidate 顺序运行，不使用主实验端口或 guest。
- guest 为 2 个 Cortex-A53 vCPU、256 MiB RAM、无磁盘。使用真实 uhttpd、CGI、rpcd、ubus、菜单和 UCI。
- 语言固定为简体中文。登录是 RAM guest 内的一次性合成 `root` 空密码。
- 每次请求新建 HTTP 连接并经过真实 uhttpd 与 CGI。首屏请求一次，轮询使用真实 `overview?poll=1`。
- 原始资源取合并 overlay 后的普通文件字节。squashfs 使用发布压缩参数和 `-repro-time 0` 时间戳归一化。
- QEMU CPU 取 `/proc/<pid>/stat`，分辨率为 10 ms。RSS、PSS、HWM 和线程数取 `/proc/<pid>/status` 与 `smaps_rollup`。
- 调度指标汇总 QEMU 宿主全部线程的标准 `/proc/<pid>/task/*` 计数。`voluntary_context_switches` 作为任务唤醒代理，`task_wakeups` 在当前内核未提供 `nr_wakeups` 时为 `null`。
- `schedstat_wait_ns` 是调度等待时间，可辅助判断唤醒延迟。它和 context switch 都只属于 QEMU 宿主线程。
- 可选 `--residency-seconds` 与 `--residency-sample-seconds` 在轮询后保持 guest 无新请求，记录 CPU、RSS、PSS、HWM、线程、context switch、调度等待和主机繁忙率趋势。
- 结果 JSON 不记录 cookie、请求体、凭据或 guest 控制台日志。`console.css` 只是候选静态资源名。

脚本为 `tools/luci-homelab/benchmark.py`，复用同目录 `guest.py`，不修改 guest 实现。
当前输出 schema 为 2。结果写入 oracle 的 `~/luci-hl-d56e61794/bench-lab/results-*.json`。

## baseline 自对照与仪器噪声

同一 baseline overlay 对同一 baseline overlay 的自对照结果如下。

| 指标 | baseline 臂 | 候选臂 | 相对差 |
| --- | ---: | ---: | ---: |
| overlay 普通文件 | 15,914,912 B | 15,914,912 B | 0.00% |
| 整个根普通文件 | 47,134,068 B | 47,134,068 B | 0.00% |
| squashfs | 11,513,284 B | 11,513,284 B | 0.00% |
| squashfs SHA-256 | `ea62277a…770aef` | 相同 | 0.00% |
| 空闲 8 秒 QEMU CPU | 0.05 s | 0.05 s | 0.00% |
| 空闲 RSS 最大值 | 269,896 KiB | 278,328 KiB | +3.12% |
| 轮询 QEMU CPU | 25.03 s | 24.37 s | -2.64% |
| 轮询延迟中位数 | 4,107.53 ms | 3,689.73 ms | -10.17% |
| 轮询 RSS 最大值 | 271,168 KiB | 282,984 KiB | +4.36% |
| 轮询 PSS 最大值 | 259,804 KiB | 272,596 KiB | +4.92% |

该自对照来自加入驻留与调度计数的 schema 1。schema 2 压缩了重复逻辑，基础字节和运行时字段保持一致，并已用 baseline 对 `ui01` 重新校验。
共享主机结束 loadavg 为 3.77。运行期差异低于上表时应记为未分辨。空闲 CPU 的 0.05 秒只有 5 个 tick，不能裁决亚 tick 差异。

## baseline 对 ui01 初测

初测命令使用 60 秒驻留和 5 秒采样。主机结束 loadavg 为 7.48，空闲、轮询和驻留窗口的主机繁忙率均为 99.8% 至 99.9%。运行期数据只用于校验工具和发现待复测信号。

| 指标 | baseline | ui01 | 相对差 |
| --- | ---: | ---: | ---: |
| overlay | 15,914,912 B，11 文件 | 16,381,598 B，12 文件 | +2.93% |
| CGI | 2,298,240 B | 2,363,776 B | +2.85% |
| Rust Web 资源 | 2,125,369 B | 2,198,839 B | +3.46% |
| LuCI static | 3,461,248 B | 3,534,718 B | +2.12% |
| `www` | 5,760,152 B | 5,899,158 B | +2.41% |
| 整个根普通文件 | 47,134,068 B | 47,600,754 B | +0.99% |
| squashfs | 11,513,284 B | 11,537,024 B | +0.21% |
| squashfs SHA-256 | `ea62277a…770aef` | `e71fe33c…24884a` | 不同 |
| 空闲 QEMU CPU | 0.07 s | 0.06 s | -14.29% |
| 轮询 QEMU CPU | 26.07 s | 27.70 s | +6.25% |
| 轮询延迟中位数 | 4,518.69 ms | 5,135.00 ms | +13.64% |
| 轮询 voluntary context switch | 38,506 | 42,969 | +11.59% |
| 轮询 `schedstat_wait_ns` | 12,730,231,240 ns | 14,833,780,440 ns | +16.52% |
| 轮询 RSS 最大值 | 284,584 KiB | 291,516 KiB | +2.44% |
| 60 秒驻留 QEMU CPU | 0.43 s | 0.52 s | +20.93% |
| 60 秒驻留 RSS 增长 | +536 KiB | +11,176 KiB | 增量不同 |
| 60 秒驻留结束 RSS | 284,688 KiB | 302,192 KiB | +6.15% |
| 60 秒驻留 voluntary context switch | 2,629 | 2,796 | +6.35% |

两臂 `task_wakeups` 均为 `null`，因为该 oracle 内核的 `/proc/<pid>/task/*/sched` 没有 `nr_wakeups`。可用唤醒代理为 voluntary context switch。
`ui01` 初测显示可精确复测的静态体积增加约 0.21% 至 3.46%。轮询 CPU、延迟和调度等待同时上升，但主机负载接近满载，需要空闲主机复测。
更值得定位的是 `ui01` 在停止请求后的 60 秒驻留期间 RSS/PSS 继续增长约 11 MiB，baseline 约 0.5 MiB。当前结果不能证明泄漏，也不能排除 QEMU TCG 与宿主压力，只记录为候选复测的优先信号。

## 复测命令

```sh
ssh oracle "cd /home/ubuntu/luci-hl-d56e61794/bench-lab && \
PYTHONDONTWRITEBYTECODE=1 python3 benchmark.py \
  --work /home/ubuntu/luci-hl-d56e61794/bench-lab \
  --fixtures /home/ubuntu/luci-hl-d56e61794/lab/fixtures \
  --baseline-overlay /home/ubuntu/luci-hl-d56e61794/baseline \
  --candidate-overlay /home/ubuntu/luci-hl-d56e61794/ui01 \
  --port 18086 \
  --residency-seconds 60 --residency-sample-seconds 5 \
  --mksquashfs /home/ubuntu/owrt-wo-20261226/wed-integrated-25126/rust/staging_dir/host/bin/mksquashfs4 \
  --output /home/ubuntu/luci-hl-d56e61794/bench-lab/results-ui01.json \
  --case ui01"
```

省略两个 `--residency-*` 参数可做快速对照。候选若改变真实轮询路径，再传 `--candidate-poll-path`。

## 尚未覆盖与下一轮裁决

- 当前覆盖原始文件、squashfs、QEMU 空闲与轮询 CPU、RSS/PSS、真实 CGI 延迟、可选驻留趋势及 QEMU 宿主调度计数。
- 当前未覆盖浏览器进程内存、真实页面动画与长时驻留、无线吞吐和延迟、AX3000T 空闲 CPU/内存及真实闪存占用。
- QEMU TCG CPU 是翻译执行成本，context switch 和 wakeup proxy 是宿主线程计数，均不能当作 guest 或路由器指标。
- 下一轮在主机负载下降后复测 `ui01`。静态体积可直接裁决。运行期差异需超过自对照噪声，驻留增长需要独立复测确认。

## 2026-12-29 实验分支复测

使用上面的 benchmark.py，基线 d56e61794，候选 51432383，增加 --residency-mode poll，驻留 60 秒。此轮在确认反馈修订 414b977cc 前完成。对照使用通用客机板名。SquashFS 11,513,284 → 11,673,272 B。概览首请求 3649 → 3560 ms，6 次轮询中位数 3285 → 3434 ms，QEMU CPU 23.10 → 23.79 秒。驻留各 12 次请求，中位数 3287 → 3738 ms，RSS 增量 −40 → +68 KiB。驻留期宿主繁忙率 39.63% → 65.68%，本次不能归因于界面，也不推断设备性能。

模型提交 0048c9751 相对引入前的 LuCI，按 www 下每个文件独立 gzip 级别 9 计算，共 1,836,350 → 1,845,433 B，包含 CGI、样式、加载代码和 WASM。它与整个迁移的 SquashFS 增量口径不同。
