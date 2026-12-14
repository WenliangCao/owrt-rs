# 0035：S4 的 P1l 列表已满足时不重复删除再追加

状态：有效；这里只决定文件对账，不代表 WED、EDCA 或固件已通过设备验收。

## 行为与边界

`owrt-s4` 的 `configure`、启动时的文件对账、`reload` / `apply` 和
`on` 仍按原顺序处理模块选项、firewall 及 wireless。只在已启用 P1l、首个
5 GHz radio 的三项受管值都是十进制数字、`uci -q show` 确认它们是精确有序的
**列表后缀**、前部无其它受管项或通配歧义且 `uci -q changes wireless`
成功读到空结果时，才暂缓这组 `del_list`。**设置 burst 后**再用 `show` 核对
实际列表，仍满足才省去 `add_list`；末读失败或不符立即走清理和追加。
不求值 UCI 输出。
`get` 会把一个标量和多个列表成员打印成同样的单词串，不能据此作判定。
多余项、重复、顺序变化、staging 非空、读取失败或表示不符均走原路径。
禁用、stock 和找不到 5 GHz 的逻辑不变。

空的 changes 只说明此刻看不到暂存变更。若另一写者在首读后既替换又提交列表，
或在 burst 返回前暂存替换，只根据首读跳过追加会在缺少三项时错误地返回成功。
稳态多花一次读取，保留两个 commit 及独立的 live 修复。不能跳过原有的用户暂存变更
提交。各 CLI 之间没有新事务锁；最后一次读取之后的并发操作仍应由写者串行化。

## 有意差异与恢复

只因那三项而引起的同内容发布消失，文件时间、inode 和临时 delta 不保证与原来相同。
文本已经等价但带注释、手工空白时，也不会仅为这组配置而重新格式化。若空提交本身
失败，旧配置仍在，`configure` 继续返回失败；不再留下只为重复这三个值而产生的六条
delta。已有独立修改的失败路径保留原 delta 和重试行为。通过同一入口重新对账，
不以失败标志推断其它服务已生效。

[离线验证](../reviews/roadmap-execution/README.md) 覆盖发布版本、同镜像的 C 回退和
当前 Rust UCI；[主机回归](../../tools/roadmap/test_replay.py) 不调用真实 UCI。
若 UCI 改变列表输出或必须用无变化发布作通知，先撤回这个谓词，再核对调用方。

## #40：初始化成功后才允许移除钩子

[原始故障报告](../reviews/s4-defaults-retry.md)中的两个失败路径仍存在于
`676fdd97`。发布镜像的 `uci_apply_defaults` **先**记住子 shell 成功的文件，
**再**运行一次全局 commit 并删除这些文件。旧钩子总是返回 0；即使只改它，
中间的 `add_list` 失败也会被最后一次成功的 commit 掩盖。

- `07-owrt-s4` 运行 `configure --verify`，原样返回它的退出码。检查模块配置、
  防火墙选项、目标 radio 的 burst 和受管列表，且明确读取包的 changes，避免把
  尚未提交的 delta 当成落盘结果。允许无 5 GHz 的有效配置；读取包失败不能
  冒充没有 radio。含通配字符的无关列表项仍会触发重建，但不会单独使读回失败。
- 必需的写入或指定包提交出错立即返回失败；`start`、`on`、`off`、
  `reload` / `apply` 不再在这种失败后继续应用现场状态。原来允许缺失的
  可选 burst 删除仍由首次配置的读回兜底。正常 `configure` 和常驻入口
  不承担这组额外读回。不修改 UCI 的全局退出码、通用 boot 或 rc.common。
- 失败后**保留钩子**，下次运行 defaults 时重试，而不是当场循环。
  不回滚整个包，不丢弃其它调用者的暂存编辑。全局 commit 仍可能暂时写入
  不完整的列表，直至下次对账；不保证跨包原子性、断电持久性、最后一次读取
  之后的并发覆盖或同时发生的其它写者恢复。

### 隔离重放

使用 [replay.sh](../../tools/roadmap/replay.sh) 的非特权 Linux、v0.4.1
解包根 `V`、25.12.6 Filogic SDK、QEMU 和当前 AArch64 `uci-rs`（`M`）：

```sh
sh tools/roadmap/s4-defaults.sh "$V" "$M"
python3 -IB tools/roadmap/s4.py "$V" "$M" > s4-check.csv
cmp s4-check.csv docs/reviews/roadmap-execution/data/s4.csv
python3 -B -m unittest discover -s tools/roadmap -p test_replay.py
```

[回归](../../tools/roadmap/s4-defaults.sh)只提取 boot 的默认值函数，
去掉它不使用的系统库加载，把 sync 改为空操作，使用发布版 BusyBox、rc.common、
临时配置和真实 UCI，不调用 live 函数。三套 CLI：原 C、发布版 Rust、当前 Rust。
在临时配置目录去掉写权限，修复前持续失败三套重试后均 0/3；单次中间添加
失败三套均 2/3；仅首次提交失败时，原 C 0/3，两套 Rust 由全局提交补回 3/3，
三者都已提前删钩子。修复后 3 × 14 = 42 组通过：每套十种故障（包括
静默少写、只有暂存和读取失败）均先保留，解除后一次重试有序 3/3，原有无关项
保留且不重复；另查正常、禁用、stock 和仅 2.4 GHz。原回放 102 组 CSV
逐字节相同（稳态仍 11 次 UCI、无线文件 0 次重发），9 个负对照仍拒绝。
这是隔离函数和文件级验证，不是完整启动、真实无线或设备验收。

### 复审：暂存的 band 与两处读回边界

在 `c942aa9` 上，三套 CLI 均可复现：磁盘为 5 GHz，暂存改为 2 GHz，
仅让最后的全局 commit 在临时目录遇到 I/O error。旧检查因找不到 5 GHz
提前成功，钩子被删。更换为空 delta 目录模拟下次启动后，磁盘仍为 5 GHz，
再次运行 defaults 仍为 0/3。现在找不到目标时也须确认 wireless 没有暂存
变更，否则返回失败保留钩子，不自行提交或回滚那份暂存。新一轮 defaults
可恢复 3/3。真正仅有 2 GHz 且没有暂存时仍能一次完成。

另两种情况也纳入同一回放，合计每套 20 组：

- `nas_identifier=tx_queue_data2_home` 在旧检查中会让已正确写入的 3/3
  仍不能退出。最终读回现在按列表项起始位置识别受管前缀，不改变快速路径的
  保守条件。无关项须原样保留。
- 禁用时按 [fw4 的布尔语义](../../components/fw4/src/parse.rs) 将
  `1/on/true/yes` 都改为 `0`，而不是仅处理 `1`。启动时检查配置漂移也
  用同一谓词；本回放只运行 defaults 的文件路径，不执行现场动作。
