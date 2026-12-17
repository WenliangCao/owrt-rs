# v0.5.0 预览版：组装、验证与对比测量

状态：**实机对比已测完**（第 4 节），路由器现跑预览版。发现一处倒退：dnsmasq 重启多断约 5 秒，原因是 Rust ujail，修复见 #137，待上机。

镜像 `preview.bin`：18,637,088 字节，sha256 `184faa354b43ec13d152e5b348f7b8c9640097a101366c425bd368894b95eda7`；
相对 v0.4.1 的根文件系统改了 134 条路径。镜像、构建清单和改动清单存私有目录 `private/images/preview/`。

## 1. 预览版里有什么

v0.4.1 作底，用 main（`5a116c3ec`，含 #84）重编全部 Rust 程序，按各组件实测时的状态直接放到它替换的标准路径：

| 部分 | 内容 |
|-|-|
| 10 个核心程序 | fw4、uhttpd、logd、netifd（带 WAN 回调和原生无线两个 feature）、procd、reload_config、uci（带配置验证和 kmodloader 两个 feature）、ubusd、odhcpd、rpcd，全部换成 main 的版本 |
| dnsmasq | **沿用 v0.4.1 冻结的 PGO 版本**；main 上的审计修复（诊断缓冲上限、信号管道竞态、租约文件读取）不在本版 |
| 拆 Shell（#136） | `owrt-init` 的 stage 产物、system-rs 及其 5 个入口 |
| LuCI（#83） | luci-rs、浏览器端 wasm |
| WAN 回调（#30）、无线控制（#34） | `dhcp.script`、`dhcpv6.script`、`/sbin/wifi` 的首行改为 `#!/sbin/netifd --wan-event` / `--wifi` |
| 客户端与工具 | udhcpc、odhcp6c、ujail、uclient-fetch、fwtool、cgi-io（即 uhttpd 的硬链接）、validate_data 与 kmodloader（uci 的硬链接）、urngd / urandom_seed / getrandom（同一个 entropy 程序）、mount_root / factoryreset（fstools，第 6 轮的 fallback 布局） |
| 内核 | 第 9 轮的 Rust WED 内核和配套模块，WED 默认关 |

C 原件：核心程序沿用 v0.4.1 的 `/usr/libexec/owrt-stock`；fstools 按 fallback 布局存 `owrt-stock/sbin`；
其余存 `/usr/libexec/owrt-stock-preview`。`release.json` 的 layout 改为 `native-preview`、版本 `0.5.0-preview.1`，
这样 `owrt-recover-c` 会拒绝执行（它只换回 11 个 C 程序，和原生开机脚本搭不上）。**本版的恢复方法是保留配置刷回 v0.4.1。**

构建：[`preview-build.sh`](../../../tools/component-trials/preview-build.sh)；
组装：[`preview-image.sh`](../../../tools/component-trials/preview-image.sh)；
虚拟机：[`preview-vm.sh`](../../../tools/component-trials/preview-vm.sh) + `shell-vm.sh run W preview CASE`。

## 2. 对比测量（两版完全相同的步骤，WED 都关）

同一时段连续测，先 v0.4.1 再预览版。每版：

1. 保留配置刷入，SSH 回来后**重启一次**，等开机满 5 分钟。
2. 快照 S0：开机时序（LAN / WAN / WAN6 起来的时刻、各服务进程启动时刻）。
3. **空闲 3 分钟**：S0 → S1，各组件 CPU 时间、常驻内存（RSS、私有匿名内存）、整机 CPU、可用内存、上下文切换、中断。
4. **控制面负载**：路由器上跑 [`perf-load.sh`](../../../tools/component-trials/perf-load.sh)（N=100，两轮）：
   uci 读 / 写（写在 /tmp 副本）、ubus 常用调用、LuCI 的 luci-rpc 调用、ifstatus、fw4 print、
   reload_config（配置未变）、logread、DNS 缓存查询、LuCI 登录页和静态文件。每项得出每次耗时和 CPU；
   负载前后快照 S1 → S2 得出 rpcd、ubusd、uhttpd 等服务端的 CPU。
5. **数据面**：你用手机连 5 GHz 测速一次，前后快照 S2 → S3。
6. 静态：固件大小、剩余闪存、各程序大小、进程数。

采样脚本 [`perf-snap.sh`](../../../tools/component-trials/perf-snap.sh) 只读，只输出名字和计数；
分析 [`perf-analyze.py`](../../../tools/component-trials/perf-analyze.py)。原始数据存私有目录，报告只写汇总。
单次手机测速受无线环境影响，只看是否同一量级。

## 3. 虚拟机整机验证（2026-12-17）

armsr 内核 + 模拟无线，预览版的根文件系统盖在虚拟机原版上（`preview-vm.sh`），跑和第 7、8 轮相同的用例，四项全过：

| 用例 | 结果 |
|-|-|
| 首次开机 + 三次重启 | 41 / 41 / 32 秒回来；22 条常用命令全部成功（另 2 条非零与原版相同） |
| 原版 → 预览版 → 原版（各带配置） | 来回配置保留；两边 LuCI 登录页、空密码登录（2/2）、错误密码均正常；回原版 65 秒开机 |
| 保留配置升级 | 42 / 40 秒，主机名和 `/root/keep` 保留 |
| 两次中途断电 + 重启 | 32 / 44 秒回来，命令全部成功 |

与第 8 轮原生 LuCI 那次相比：

- 无线日志里的 “command failed: Not supported” 没了（原生无线控制生效）。
- 新增一条开机早期的 “wan6: Failed to send RS (Address not available)”，WAN6 随后正常拿到地址；接口地址还没就绪时发 RS，属时序。实机上 v0.4.1 开机也有同样一条，不是新问题。
- 关机时 “DHCP publication failed” 取代原版的 “Permission denied” 通知失败，同属关机时 ubus 已断。
- 首次开机快照里防火墙规则哈希不同，但探测用例逐行比对 nft 规则集和 ujail 参数，与原生版一致。

## 4. 实机对比（2026-12-17 晚，同一时段连续测，WED 都关）

步骤按第 2 节：保留配置刷入 → 重启一次 → 开机满 5 分钟 → 空闲 3 分钟 → 控制面负载 N=100 两轮 → 手机测速。
原始快照和截图在私有目录 `private/ax3000t-field/perf-20261217/`。

| 项目 | v0.4.1 | 预览版 |
|-|-|-|
| 空闲整机 CPU | 1.16% | 1.08% |
| 空闲上下文切换 / 中断（每秒） | 687 / 498 | 679 / 475 |
| 可用内存（MemAvailable） | 135,300 KB | 134,456 KB |
| 用户进程常驻内存合计 / 私有匿名内存合计 | 30,032 / 3,932 KB | 27,700 / 3,628 KB |
| 页缓存（Cached） | 29,776 KB | 34,004 KB（根文件系统更大） |
| 开机到 LAN / WAN / WAN6 就绪 | 13.9 / 14.9 / 17.9 秒 | 11.4 / 12.4 / 16.4 秒 |
| 开机 5 分钟内创建的进程数 | 3,992 | 2,193 |
| 固件大小 / 剩余闪存 | 14,571,808 B / 54,416 KB | 18,637,088 B / 50,936 KB |

控制面负载，每次操作的耗时（毫秒，两轮均值）：

| 操作 | v0.4.1 | 预览版 |
|-|-|-|
| `uci show` / `uci get` / `uci set+commit` | 4.2 / 1.55 / 3.75 | 4.15 / 1.6 / 3.8 |
| ubus：board / 接口 dump / 服务列表 / file list | 4.05 / 4.1 / 4.2 / 4.5 | 3.95 / 4.05 / 4.1 / 4.4 |
| luci-rpc：设备 / 无线 | 11.7 / 29.4 | 11.6 / 27.0 |
| `ifstatus wan` | 9.15 | 2.55 |
| `fw4 print` / `reload_config`（配置未变） | 6.7 / 5.35 | 6.6 / 5.0 |
| `logread -l 100` / DNS 缓存查询 | 8.25 / 2.65 | 8.0 / 2.75 |
| 本机取 LuCI 登录页 / 静态图标 | 88.0 / 33.7 | 13.9 / 2.8 |

- 最后两行主要是客户端 uclient-fetch 的差别：在预览版上用保存的 C 版客户端取同一图标仍是 35 毫秒。服务端 uhttpd 在负载窗口里两版都用 0.40 秒 CPU。
  登录页一项两版内容不同（预览版的 LuCI 未登录返回 403 登录页），不可比。
- 负载窗口内服务端 CPU：rpcd 6.12 → 5.60 秒，ubusd 1.26 → 1.13 秒，uhttpd 0.40 → 0.40 秒。

数据面（手机 5 GHz，Cloudflare 测速）：

| | 下载 / 上传 | 丢包 | 测速期间整机 CPU |
|-|-|-|-|
| v0.4.1 | 458 / 395 Mbps | 0.7% | 3.4% |
| 预览版 第 1 次 | 410 / 275 Mbps | 0.2% | 2.5% |
| 预览版 第 2 次（7 分钟后） | 222 / 316 Mbps | 0.3% | 8.9% |

同一版本 7 分钟内下载差近一倍；手机无线链路为 80 MHz HE-MCS 11、1,200 Mbps，路由器 CPU 不高，瓶颈在公寓上游。测速分不出两版差别。

### 倒退：dnsmasq 重启多断约 5 秒

开机后 WAN6 起来时，接口触发器让 procd 重启 dnsmasq（两版都会）。按进程启动时刻：

- v0.4.1：WAN6 17.9 秒就绪，新 dnsmasq 18.4 秒启动（日志里停与起同一秒）。
- 预览版：WAN6 16.4 秒就绪，旧 dnsmasq 收到 SIGTERM 后 5 秒，新的才在 22.2 秒启动。这 5 秒里本机 DNS 和 DHCP 都不应答。

原因（2026-12-17 查明）：dnsmasq 的 `reload` 先让 procd 重启沙箱，紧接着发 SIGHUP。这个 HUP 常常落到**新**沙箱还在启动的那一刻；
Rust ujail 在启动阶段收到任何信号都当作“取消”，以 1 退出，procd 当它崩溃，按 5 秒重拉间隔再起。
上游 C ujail 在启动阶段收到信号只是丢弃，但程序一启动就转发；若程序还没装好 HUP 处理，同样会被杀死。
所以 C ujail 也有一个更窄的窗口：v0.4.1（C ujail）实机这次没撞上，虚拟机里 v0.4.1 开机却也断了 6 秒。

- 实机：临时测试服务“重启后立即发信号”，1 秒后 3/3 次都是未运行、退出码 1。
- 虚拟机：测试服务的子进程是 shell，C ujail 下也常被转发的 HUP 杀死；用 v0.4.1 的 Rust procd 或 C procd 都能触发，C procd 撞上得少些。
- 修复 [#137](https://github.com/WenliangCao/owrt-rs/pull/137)：启动阶段只有 SIGTERM 取消，其余信号丢弃，与上游一致。
  虚拟机里测试服务 0/10 → 10/10 立即在运行；dnsmasq 每次 reload 的断档 5～6 秒 → 0～1 秒；开机那次 10 秒 → 0 秒。
  复现脚本 `tools/ujail/restart-signal-probe.sh`。尚未上实机。程序启动后、装好信号处理前的那一瞬仍与上游一样有窗口。
- 同样受影响的还有其它带沙箱、重载时会发信号的服务（hostapd、wpa_supplicant、ntpd 也在沙箱里）。
