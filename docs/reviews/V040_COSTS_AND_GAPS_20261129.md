# 0.4.0 候选：五项代价复核与性能验收补测（2026-11-29）

被测对象是合并分支 `merge/audit110-into-main`：audit110 round 3 合进 main（24ef91cf），外加 netifd 修复 a91c30a1。

- 全部测量都在 AX3000T 路由器上进行，跑在隔离 namespace 里（`isolated.sh /rom BUNDLE COMPONENT rs OUT N`），不替换线上进程、不重启、不写闪存，测完清理 /tmp。
- 除非另行注明，二进制都在 oracle 上用同一配方构建：aarch64-musl，`-z max-page-size=4096,now,relro,pack-relative-relocs`，`--locked`。
- V/A = v0.3.3 源码 + Rust 1.98.1；M/D = 合并 HEAD + Rust 1.100.0。
- 窗口交替运行，顺序为 ABBA 或种子打乱。

## 结论

| 代价（round 3 报告的数字） | 复核结果 | 处理 |
|---|---|---|
| logd 写入吞吐 −6.16% | 不复现：oracle 构建 −0.3%，CI ELF +0.5% / 墙钟 −3%，范围全部重叠 | 撤销 |
| procd RSS +60–64 KiB | 测量假象：tmpfs 上运行的 ELF 代码页被计入 RssShmem，+64 KiB 正好是一个 `fault_around_bytes` 窗口；线上设备同一程序是 RssFile 788 / RssShmem 0 | 门槛改看 RssAnon |
| netifd idle CPU +6 µs/s，RSS +4–8 KiB | 找到真实原因并修复（a91c30a1）；修复后 idle +1.4 µs/s，与 v0.3.3 范围重叠；RssAnon +4 KiB（一页） | 修复后接受 |
| odhcpd +4 KiB | 与 procd 同类（文件页 / 布局），一页；未单独复测 | 接受 |
| reload-config 峰值 484→488 KiB | 同类（一页文件页）；ELF 大小见下文 | 接受 |

## logd

syslog_128 工作负载，每次 100k 条消息，每组 8 个窗口，交替运行。

| 组 | 构建 | md5 | logd CPU ns/条（中位数） | 范围 | 墙钟 ns/条 |
|---|---|---|---|---|---|
| A | v0.3.3，1.98.1，v0.3.3 lock | 7e098437… | 6176 | 6129–7067 | 6552 |
| B | v0.3.3，1.100，v0.3.3 lock | 4c4a0aee… | 6215 | 6110–6388 | 6766 |
| C | v0.3.3，1.98.1，新 lock | 22a4e7c1… | 6175 | 6109–6509 | 6531 |
| D | 合并 HEAD，1.100 | deb9c94e… | 6159 | 6109–6216 | 6632 |

四组 HWM、匿名页、共享页相同（500/104/392 KiB）。工具链和依赖锁都没有带来可测的回归。

为排除"只有 CI 构建才慢"的可能，又用 CI 产物对比，syslog_128 每次 10k 条，每组 8 个窗口。E = 线上 v0.3.3 的 `/sbin/logd`（sha256 3a0311a3…），F = round 3 CI 镜像里的 logd（sha256 01417bcd…）。

| 组 | logd CPU ns/条 | 范围 | 墙钟 ns/条 |
|---|---|---|---|
| E | 6161 | 6108–6407 | 6635 |
| F | 6132 | 6101–6259 | 6418 |

−6.16% 在两种构建下都不复现。

## procd / reload-config / odhcpd 的 RSS

harness 从 tmpfs 运行被测二进制，所以代码页计入 RssShmem；设备上二进制在 squashfs 上，这部分是可回收的 RssFile。

- 线上 v0.3.3 的 procd：RssFile 788、RssShmem 0；harness 跑同一个二进制，报 shmem 784。
- Delta 在 main（Rust 1.98.1）上也测到同样的 784→848 跳变，可见与工具链无关。

验收门槛应该看 RssAnon，以及非回收页 + Mapped，不看总 RSS（参见 MemAvailable 只半额计入页缓存的说明）。

## netifd

每组 5 个窗口，N=2000，另加 30 s 空闲采样。A = v0.3.3（c8e0233e…），B = 合并 HEAD（7464edca…），C = 合并 HEAD + 修复（b34b8529…）。

| 指标 | A | B | C |
|---|---|---|---|
| idle CPU µs/s（中位数，范围） | 32.3（31.9–34.2） | 35.2（34.3–39.0） | 33.7（31.9–35.7） |
| RssAnon KiB | 192–196 | 200 | 200 |
| wireless_status netifd CPU µs/次 | 19.73 | 20.24 | 20.09 |
| device_status netifd CPU µs/次 | 388.9 | 393.3 | 390.3 |
| interface_dump netifd CPU µs/次 | 63.25 | 64.08 | 64.85 |
| lan_status netifd CPU µs/次 | 50.68 | 49.49 | 49.25 |

idle 回归的根因：`pump_prefix_expiry` 每秒对每个 Up 接口解析设备号；没有缓存的 `device_index` 时，就要走一次 RTM_GETLINK netlink 往返。修复后先检查是否真有路由或地址过期，再做查询。

Delta 报的 wireless_status 吞吐 −9.8%、CPU +4.6% 不复现：所有工作负载差异都在 ±3% 以内，范围重叠。

RssAnon 多出的 +4 KiB 是一页，来自 audit110 的 netifd 正确性修复（05eb3710、fe1a7cc7）新增的状态。

## httpd JSON-RPC 与 reload-config（补测）

二进制（md5）：
- V = v0.3.3 + 1.98.1：httpd f53978ed…，reload_config_rs 78049572…
- W = v0.3.3 + 1.100：httpd 572f9896…
- M = 合并 HEAD + 1.100：httpd cc297461…，reload_config_rs b5007bcf…

harness 用的 owrt-benchmark 是合并 HEAD 构建的（05810d30…），已带 minflt/majflt 采样（60fbf981）。

### 第一轮：V/M

6 个块，每块 V 和 M 按块交替先后顺序运行。httpd N=2000；reload-config 测 5 个场景，每个场景 100 次 exec。

| httpd 工作负载 | V CPU µs/次（范围） | M CPU µs/次（范围） | V ops/s | M ops/s | minflt/次 V / M |
|---|---|---|---|---|---|
| static_16k | 140.09（137.8–143.7） | 144.08（142.7–157.8） | 2880 | 2805 | 0 / 0 |
| cgi | 715.1（702.1–723.3） | 722.4（714.7–743.5） | 438 | 437 | 1.46 / 1.46 |
| jsonrpc | 318.3（311.1–329.8） | 317.3（311.8–331.1） | 1166 | 1224 | 0.019 / 0.019 |

httpd 内存：RssAnon 两边都是 84–88 KiB。HWM 和 RssShmem 的 +64 KiB 同样是 tmpfs 代码页假象。

static_16k 的 +2.9% 两边范围几乎不重叠，于是第二轮加上 W 做三组消融（每块随机顺序，6 个块）：

| httpd 工作负载 | V | W | M |
|---|---|---|---|
| static_16k CPU µs/次 | 146.95（139.9–152.4） | 140.97（138.1–150.2） | 143.97（141.3–153.4） |
| cgi | 717.1 | 716.4 | 734.1 |
| jsonrpc | 315.1 | 319.7 | 321.6 |

第二轮里方向反了，三组范围全部重叠：第一轮的 +2.9% 是噪声。Delta 报的 JSON-RPC 吞吐 −6.5% 两轮都不复现。

### reload-config

每次 exec 的命令 CPU，单位 µs：

| 场景 | V（范围） | M（范围） | maxrss KiB V / M | minflt V / M |
|---|---|---|---|---|
| first_baseline | 3076（3033–3171） | 3093（3039–3129） | 388 / 388 | 59–61 / 60–61 |
| unchanged_config | 3151（3097–3179） | 3136（3107–3174） | 388 / 388 | 60–62 / 60–62 |
| single_change | 3619（3546–3646） | 3551（3542–3593） | 388 / 388 | 63–64 / 64 |
| multi_change | 3664（3623–3790） | 3616（3602–3692） | 388 / 388 | 58–59 / 58–59 |
| comment_only | 3195（3154–3261） | 3158（3140–3203） | 388 / 388 | 61–63 / 61–63 |

5 个场景全部持平或略好，exec 峰值 RSS 和缺页数相同。合并 HEAD 的 ELF 是 463,056 字节，在 512 KiB 预算内。

## 测量事故

第一次 V/M 补测时，每个 reload-config 窗口会留下约 12 MB 的逐次 exec 目录，把路由器 /tmp（tmpfs，116.7 MiB）写满了。

- 线上 odhcpd 在 11:44–11:51 持续报 `lease state files: No space left on device`。
- 腾出空间后它在 11:51 自动重写了租约文件，没有重启任何服务，所有服务进程都在。
- 那一轮作废后重跑。重跑时每个窗口跑完立即压缩并删除原目录，可用空间低于 40 MiB 就停止；/tmp 最高只用到 11%。

以后在设备上跑多窗口 reload-config 矩阵，必须照此执行。
