# v0.5.0 预览版：组装、验证与对比测量

状态：**镜像已组装，虚拟机验证中**。路由器未动。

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
