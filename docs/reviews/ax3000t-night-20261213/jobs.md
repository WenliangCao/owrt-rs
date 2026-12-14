# Q2 · rpcd 正常事务并发

预案（Oracle，2026-12-14）。按[决定 0031](../../decisions/0031-resource-admission.md)，两类工作各有独立 8 槽。预期 V、M 同时接收 8 个 `uci.reload_config` 和 8 个 `rc.list`。满额后 M 应拒绝新工作而保留同步 `uci.configs`，V 应继续接纳。回收后完整交付和 FD、线程、子进程数应恢复。每个错答、漏答或误报成功都值得复核。先同版两次，再 VMMV，仅作功能筛查。固定 V 总线与 V 网络服务。CLI 调用开销预计 1–10 ms，`reload_config` 子进程按合同延迟约 2 s，`rc.list` 的 running 检查限 3 s。普通命令按 1 μs 记录，关注 100 ms 以上阻塞，计入启动 CLI 和 chroot 成本。

候选实验按信息量排序。单测之外先做双池同时占用和正常 LuCI 请求（约 5 分钟准备），再测取消后余下工作是否清理（约 2 分钟），最后视结果决定是否在途重连（约 3 分钟）。独立临时根只启用 lo 和仿真脚本，不接触设备，无无线硬件。单命令外层限 30 s，一轮不超过 100 个合成调用。

追加 Q3。Q2 发现 M 第九个工作被拒。检验 8 个客户端退出是否立即归还槽位，以及替换私有总线是否误重置额度。预计 M 两种情况下都会继续拒绝新后台任务，直到原有 `running` 进程正常结束，且原工作不会污染新连接。原客户中断后不验其内容，核对退出码、脚本完成计数和恢复后五个探针。每次单独增加 8 个 `rc.list`，合计每轮 84 个合成调用（不计注册状态观察）。

## 04、10 结论

[完整 Q2 与 Q3](jobs06.jsonl) 六窗 V V V M M V。先验与结果一致。**保留 8+8 上限，按真实工作量复核刷新并发**。7 个 `running` 检查和 8 个延迟子进程同时停在独立同步点时，两版的额外 `rc.list`、`luci-rpc.getHostHints` 和 `getWirelessDevices` 顺序查询均成功。8+8 时 M 两窗均拒绝第 9 个延迟操作和上述三个后台查询，V 四窗均成功。`ubus` 状态 UNKNOWN_ERROR 对应 CLI 247，拒绝时无数据。先前接纳的 8 个 `running` 检查每窗均完整回答。释放工作后仍有 8 或 9 个延迟子进程在等，三个查询又都成功。M 已有最低可复现的正常业务碰撞条件。不能据此声称家庭环境发生过。

- 同步 `uci.configs` 的 120/120 次输出完整，最长 6.081 ms，含启动 CLI。满额时 M 的工作线程更少，FD 更多。稳定读数为 M 23 FD、9 线程、16 子进程，V 15 FD、17 线程、17 子进程，其中 V 已另接纳第九个延迟子进程。不能把这种工作量不同的瞬时值算成资源收益。
- `cancel` 的 48 个原 CLI 因 1 秒超时退出 249，`reconnect` 的 48 个原 CLI 在私有总线更换后退出 246，均未返回数据。两组里，原 8 个 `running` 检查尚未结束时，M 仍拒绝三个后台查询，V 仍能答复。M 的两窗合计 20 个显式拒绝，V 为零。离线工作继续占用额度，立即重试可能再次失败。
- 释放后各窗回到 7 FD、1 线程、0 子进程，结束探针全部成功。每窗 `running` 仿真进程实计完成 24 次。延迟脚本实际执行 M 9 次、V 10 次，符合首次 8 个、第九次按策略接纳和恢复后再接纳一次。没有使用真实 reload 或生产服务，不代表配置应用成功。无线与主机查询在空网络返回空表，不代表真实 iwinfo 或网页交付。

[独立 Q2](jobs03.jsonl) 六窗同方向。另有三次夹具失败。首次 Python 控制进程占用 PID 2，原脚本要求其子进程也为 PID 2 导致隔离检查退出 125，后改成父子身份分别核验。[第一次取消](jobs04.jsonl) 的 V 在 SIGTERM 后 1 秒内未收到 CLI 退出，改用客户端主动限时。不能推定 SIGTERM 永久无效。[第二次](jobs05.jsonl) 的第六窗在清场时读取已退出线程的 children 引发 FileNotFoundError，保留五个完整窗及中断点。改为等待完整快照，重新按预设顺序跑六窗。失败批次均未计入上方六窗数字。

## 复跑

Oracle 按 [lab.md](lab.md) 备好 `lab/ns`、`lab/limit` 和 `lab/bin/rpcd-rs`。`T` 指工具目录，`IMAGE` 为绝对路径的 V 发布根，`. ~/.cargo/env` 后运行 `sh "$T/night_jobs.sh" "$PWD/lab" "$IMAGE" >jobs.log`。私有临时根内真实 `rc.list` 的 running 检查、真实 `uci.reload_config` 的延迟执行分别由两个只写完成标记的脚本等待释放。`network.wireless` 由 V netifd 注册。每窗按 `artifacts.csv` 回查运行哈希。CLI 耗时取单调时钟。`python3 -IB "$T/night_jobs_verify.py" jobs.log` 校验合成正文并导出 JSONL。每个 `calls` 项依次为方法、退出码和微秒，`state` 为 rpcd FD、线程、子进程、已到同步点的工作脚本和延迟脚本数，`running` 为正文含完整 `running=true` 的退出码，`exits` 为原客户退出码和回复字节。`completed` 记录工作和延迟脚本完成数。无参数 `python3 -IB tools/ax3000t-field/night_jobs_verify.py` 离线核验已提交记录。
