# 09 与 12 的故障边界（Oracle 隔离）

## 预设

1. C3（每个进程树 ≤45 s）。[C-08](../../contracts/config-change-dispatch.md) 与 `engine.rs` 预言先失败一次，恢复 `service` 后同值重试及提交再试均返回 0，却没有新通知，既有接口继续旧地址。改变内容、直接通知应能各自触发一次真实的 `network reload` 并使私有接口地址更新。检查码、摘要、通知、触发脚本、netifd 状态、内核地址逐层分开。增加一次接收成功但处理失败。若同值重试恢复则推翻漏通知判断。预计约 2 分钟。
2. C4（每棵树同限）。`rpcd` 的 `uci commit` 或 `uci apply` 直接通知，按源码失败后约每秒重试一个包。与延后执行 `reload_config` 的入口对比，预计恢复接收者后 4 秒内前者至少一次有效通知，后者漏发。核对确认与超时回滚的最终值。预计约 3 分钟。
3. S3（每棵树同限）。决定 0035 涉及的两个版本均在私有 tmpfs 对合成包执行 `configure`。按 S/S2 预计非末次失败可能返回 0，末次提交失败应非零，重试一次恢复完整尾序。另验真实提交失败、无关草稿的作用域和写者交错。优先用真实 CLI，按调用引入单处故障并记录是否命中。预计约 2 分钟。

以上不评价速度。一次错误的成功返回或持久内容不符即反例，初始和恢复对照须正确生效，先前故障均保留。

追加 C5（约 2 分钟）。保持私有接收端不存在直至手动回滚。用两个包模拟回滚时缺一份快照和其中一个目标临时不可替换；再恢复 receiver。V 按当前快照重扫文件，预计前者会误判整个批次成功，后者会在部分恢复时向接收者重发未完成批次。M 应保留批次且在恢复前不发，恢复后须重发两个包并复原原值。分别读文件、计时器重试、下游和通知。用完整批次作正对照。另在临时根里让 CLI 在取锁前后遇到一次替换，预计 M 读取新一代，V 可能读旧代。若没有观察到确实阻塞则不计换代结果。

C5 的两项反例都涉及恢复期间瞬时状态。加 R，只换 V 中的 `rpcd`，检查改变的观察是否跟它走。再加 `gap`，`service` 可接收时故意不注册规则。预期 rpcd 终止重试而内核和 HTTP 仍旧。S3 的最终版用发布根 `rc.common`，在另一个包及另一套 UCI savedir 中保留独立编辑，排除全局提交。预计新增约 3 分钟。

C6（约 1 分钟）。C5 能恢复缺失文件后，还须验证失败发生在 apply 而非 rollback 时。固定双包第二包临时不可发布，要求 apply 非零，第一包若已对 HTTP 生效，观察同一进程的超时回滚能否收回。单独在 `add_list` 的中间一步让 CLI 暂时无法写默认 delta 目录，检验仅用替身返回 1 的代表性。

## 09 的结论

保留 `9a4419ee` 的批次回滚和 `2d2eefaf` 的锁后重验。`33fde1f5` 之后，仍须单独检查派发和真实生效状态。以下 [131 个检查点](config-steps.csv) 都由 Oracle 的独立 PID、挂载及网络命名空间给出。使用 V 发布根、原 `ubus` 客户端、原 `uhttpd`，仅有私有 lo，临时文件系统。有进程、有通知、有地址、HTTP 能取回正文分别记录。procd 以非 PID 1 模式运行，触发器等价于最小网络重载，执行 `ubus call network reload` 或故意退出 17，没有跑整套 init 或真实无线。

| 场景及版本 | 观察与结论 |
|---|---|
| C3 `direct` V、M、H | A 建基线，暂存 B 时缺 `service`。V、M 打印 delivery status 4，进程返回 2。H 的原 shell 返回 0。三组摘要均前移。接收者与匹配规则恢复后重跑、再提交 B 重跑，均返回 0，事件和脚本次数均为 0，netifd、内核、HTTP 都仍为 A。显式 `service event` 才使三层变为 B，随后新内容 C 正常派发。再改 D，令脚本退出 17，三组入口仍为 0，脚本恢复后同值重跑也保留 C，显式事件才生效。符合 C-08，漏发早于 M。改变重试契约须先处理重复执行与仅接收、未生效的歧义。 |
| C4 `rpc`、`gap` V、M | `uci.reload_config` 延后执行，两次 RPC 返回 0，缺接收者时仍更新摘要，恢复再试后 HTTP 保留 A。`uci.commit` 直接通知失败时也返回 0，接收者与规则恢复后无需重发命令，4 秒读点 HTTP 已到 C。但摘要仍在 B，随后 `reload_config` 又触发一次。若 `service` 可用且没有规则，即使 `config.change` 已发，补规则后等 4 秒也不重发。手动通知有效。缺接收者与接收后未处理须分开诊断。 |
| C4 `apply` V、M | 私有草稿 B 不改变 A。接收者缺失时 apply 已提交 B，恢复后自动通知并生效，确认后保持 B。再 apply C，超时回到 B，原会话草稿仍是 C，迟到确认返回 251。对同一草稿再 apply 和手动 rollback 后三层依次变 C、B。 |
| C5 `full`、`missing`、`busy` V、R、M | 双包 apply 后尚无接收者，马上手动 rollback，再恢复接收者和规则。完整快照三组均回到 A。临时移走 network 快照时，V rollback 返回 0，另一包还原，原队列使 HTTP 切到应撤回的 B。补回快照再等 5 秒仍为 B，再 rollback 返回 251。仅把 V 的 rpcd 换成 M（R）和整组 M 均返回 247，缺快照期间零通知，补回后两包自动恢复并各发一次，HTTP 持续 A。为验证另一种失败，在本命名空间自绑定 network 文件阻止重命名。三组均先报 247，V 失败期间已重发两个包，HTTP 短暂为 B，R/M 为 A。解除后都收敛至 A。这个差异随 rpcd 改变，与[决定 0033](../../decisions/0033-recovery-after-partial-publication.md)吻合。仅限同进程、临时故障。 |
| C6 `partial` V、M | 保留接收者，只阻止第二包提交。apply 返回 247，第二包仍旧，但第 2 秒第一包和 HTTP 已切到 B。解除后自动回滚收回 B，草稿还在。M 仍允许第一包先行生效，不提供跨包原子性。 |
| C5 [锁交接](config-lock.csv) | 持有文件锁，核实读者已打开目标且阻塞于 `locks_lock_inode_wait`，换代或保持路径后放锁。无替换均读到旧值。一次替换后 V 和镜像 C 仍读旧 inode，M 读新。三组读者退出均为 0，随后读回都为新值。未验证连续换代。 |

`rc` 为进程退出码或 `ubus` CLI 退出码，观察点 `auto`、`registered`、`held`、`repaired`、`restored`、`expired`、`private` 使用空操作返回 0。`digest` 为完整合成基线文件的 SHA-256，`dirty` 为共享草稿行数，`config` 包含共享草稿，`draft` 为 RPC 会话视图。A–D 代表合成地址代次，`other` 是第二包，`snapshots` 为保存的配置文件数。`trigger_runs` 只数 network 脚本，`event_trigger`、`config_change` 为两种累计通知，`other_notifications` 只数第二包的 `config.change`，`last_trigger_rc` 保留最后一次脚本结果。`changed` 和 `delivery_status` 仅来自直接执行的 Rust 追踪。每次观察对 A–D 各请求一次固定正文，只有一个成功才算收敛。测量之间的状态未知，不能推算断流时长或恰好一次语义。

## 12 的结论

保留 [0035](../../decisions/0035-s4-idempotent-p1l.md) 的稳态判断，另修中间错误传播、重试后验证及草稿归属。[S3 表](config-s4.csv) 将 V、M 两个完整脚本与 V、M、C 三种 CLI 交叉，每组 15 个场景，首次加一次无故障重试，共 180 行。执行发布根的 `rc.common` 和 `configure`，不触发 live。所有名称、选项和文件均合成，不含设备数据。`effective` 含默认草稿，`disk` 隐去草稿复读，依次是 HFO、两个包的独立字段、burst、有序列表。`fw_swap` 和 `wifi_swap` 为前后 inode 是否不同，`pending` 为各包剩余变更行数。`operations` 按实际顺序保留命令，略去 `-q`、已知节名和受管列表前缀。`injected` 表示命令替身返回 1，`real-N` 记录原 CLI 真实返回，`replace` 是同一 CLI 的第二写者。

- `stable` 首次无线已正确，HFO 需设一次。三套 CLI 均由 15 降至 11 次调用，V 换 wireless inode，M 不换。重试已无需设 HFO，分别 14 与 10。`steady_busy` 让目标无法被重命名，V 仍重建并报 1，M 无发布、真实 commit 返回 0。`steady_add` 同样只有 V 命中错误。改善局限于不需重建的路径。
- `pending` 共享草稿中的 firewall 和 wireless 独立编辑都被提交。六组的其他包和单独 savedir 编辑均不被这两次提交带走。脚本会提交同包的共享编辑，不能扩展成所有 LuCI 私有草稿都受影响。
- `add` 令第二个 `add_list` 返回 1。`delta` 用非目录临时遮住默认草稿目录，仅这一条操作交给真实 CLI 遇错。两种场景均为六组返回 0、两包独立编辑已写入，三项中漏 cwmin。`strip` 出现新旧 cwmin 并存，`burst`、`hfo`、`band` 均有中间失败后的不完整成功。`racing` 在设置 burst 时换掉尾部，均能重建。`late` 在最后提交前替换列表，六组都仅剩替换值且返回 0。末读未提供事务隔离。这些反例均早于 #28。
- `fw_busy` 将目标自绑定，真实 commit 返回 1，被 `configure` 掩盖为 0，wireless 已发布。`wifi_busy` 则末次错误 1 传给调用者，firewall 已发布。V、M 的 Rust UCI 分别保留 2、5 条待提交编辑，重试后两项独立编辑都在。原 C 回退清掉失败包的编辑，重试只恢复受管内容，缺一项独立编辑。六种组合再次对账都恢复了受管尾序。尚未测真机 overlay、掉电、驱动、实际 EDCA 或在线应用。

### S5 稳态的写入边界

[OverlayFS 表](config-overlay.csv) 在 Linux 7.0.0-1017-oracle 上每种场景使用全新的上层和下层，两层均 tmpfs。两组脚本各配三种 CLI，7 个场景各两次共 84 行。最初仅下层有配置，结束时检查下层 wireless SHA-256 不变。`swap` 为合并目录内无线 inode 是否变化。`upper` 为对应上层文件状态，只要存在就用 cmp 核实与合并视图内容相同。`fw_upper` 仅观察上层是否出现 firewall，`delta` 为未提交无线行数，`owner` 记录共享编辑是否已写入，`options` 为受管项行数，末列为无线合并视图 SHA-256。

- `get` 两次上层都没有 wireless。单独的无变化 `commit` 和同值设置再提交 `same` 首次已创建上层文件，字节与 `get` 相同，合并路径 inode 不变。三种 CLI 一致。M [文件提交](../../../components/uci/src/file.rs) 在检查变更数之前就打开可写流以加锁，符合这个结果。
- `stable` 中 M 脚本首次三组都复制到上层，复读仍是原内容，第二次执行上层 inode 保持。V 首次重写规范化文本，两次都换 inode。`drift` 均修复，`pending` 均包含共享编辑。`busy` 模拟无线目标暂不可替换，两套脚本都返回 1，Rust 留 7 条共享变更，原 C 清掉，重试后只有前者恢复独立编辑。S3 的 `wifi_busy` 从空尾序开始，S5 从已有完整尾序开始，待提交条数不能混用。
- 由此将 #28 的收益限定为稳态少重建列表、少更换文件。不能把不换 inode 解释为免复制、无写放大或延长 NAND 寿命。对真实设备的 6.12 内核、下层初始状态、挂载选项、闪存和断电都没有外推依据。候选下一步应先保证中间故障和并发编辑可见，再比较实际发布开销。

## 复核和复跑

运行 `python3 -IB tools/ax3000t-field/night_config.py`。入口用 [32 组身份](config-runs.csv) 校对 [制品表](artifacts.csv)。每行先记 UCI、reload_config、ubus CLI 的文件 SHA-256，再按运行顺序记 ubusd、netifd、uhttpd、可选 rpcd 和各次 procd 的 `/proc/.../exe`，S3、S5 改为 `rc.common`、两个 S4 文件，S6 在 `rc.common` 后加发布根的 `boot` 和 `07-owrt-s4`。V 是发布版，M 是固定研究构建，R 仅替换 rpcd，H 在 V 上换成同镜像 C UCI 和原 shell。CLI 用绝对路径或受控 PATH，未在每个短命进程内抓取映像。每类服务重启均在命名空间内部。

只在 Oracle，用 [lab.md](lab.md) 的 BASE（含 `lab/{ns,limit}`、`bin/`）、IMAGE 及本分支完整 Git 检出。在检出根设置 `BASE` 和 `IMAGE` 为绝对路径，再执行以下命令。输出需保留在私有目录，失败检查原始日志。脚本不接受路由器目标。

```sh
set -eu
umask 077
export BASE IMAGE
T=$PWD/tools/ax3000t-field
W=$(mktemp -d)
cp "$T"/night_config*.sh "$T/night_lab.sh" "$W/"
git show 0779ba25:packaging/image/mt7981b/owrt-s4.init >"$W/s4V"
git show 6254af6a:packaging/image/mt7981b/owrt-s4.init >"$W/s4M"
(cd "$W" && sh night_config.sh)
python3 -IB "$T/night_config.py" --extract "$W/raw" --directory "$W"
```

预演保存在私有 `config/`。`pilot1` 查询内建对象无匹配，改为等待目标对象。`pilot2`、`pilot3` 各四组因 BusyBox 不支持小数 sleep 和缺少 usleep，分别退出 1、127，改为 `ubus wait_for`。`lock1`、`lock2` 各三组无法从 `/proc/locks` 确认等待者，退出 1，改查读进程 wchan 和已打开文件。`s4a` 用摘出的入口对照，最终按 `s4b` 改用完整脚本与 `rc.common`。不把预演当作独立样本。

`final1` 汇总时新加外层 `umask 077` 后 131/131 读点 HTTP 正文消失，内核与 netifd 地址仍有效，检查失败。单独用合成正文 0644 和目录 0755 恢复早期条件，重做全组（约 6 分钟）。

S5（仅 Oracle，上层和下层均 tmpfs 的独立 OverlayFS，每棵进程树 45 秒以内）。S3 在平面文件系统只证实无线 inode 重用。新问题是文件只在下层时，无变化的 commit 是否仍会先复制到上层。以读、无变化 commit、同值 burst 加 commit 逐步校准，随后实跑 `configure` 稳态、漂移、独立编辑及一次自绑定提交失败。预计 V 脚本三种 CLI 各两次稳态路径都发布，M 在两种 Rust CLI 下不发布，原 C 的读写打开或许就已触发复制。预演约 1 分钟。

`layers1` 三套 CLI 的 `stable` 均在上层生成 wireless、firewall，M 的无线 inode 均不变。`commit` 单独执行也发生复制，推翻仅 C 会复制的猜测。复验增加上层逐字节比对，并显式记录两轮上层 inode 是否更换。预计 M 首轮仍会出现同样内容的上层文件，再次执行沿用已有 inode。

最终取 `final2`（26 组）和 `layers2`（3 组），私有原始记录和脚本逐文件 SHA-256 复查通过。C3–C6、S3、锁实验与各自成功预演独立提取的结果逐字节一致。故意给离线副本引入 5 种错误（重试 HTTP、回滚通知、未命中故障、未复制到上层、身份缺失），五次均被拒。S5 的正式记录补全了上层内容校验。S6 之前共 29 个命名空间，无实机访问和产品变更。

### S6 首次初始化调用者（约 1 分钟）

S3 的 `configure` 只能说明直接调用。发布根启动脚本的 `uci_apply_defaults` 先执行 `07-owrt-s4`，后者直接 `exit 0`，外层再执行全局 `uci commit` 和删除成功的钩子。预期临时提交故障在 Rust CLI 下可被第二次提交救回，持久故障和中间错误可留下无钩子又不完整的结果。另用无钩子、仅空钩子、仅失败钩子对照，检查无关包何时被提交。仍在 Oracle 同一隔离条件，每树 45 秒，合成包、只调用这个函数，以本地标记代替 sync，不执行 boot 或 live。

`defaults1` 临时失败的 Rust UCI 被全局提交救回，持续故障时仍清除了钩子，留有 5 条无线 delta。再执行 defaults 不重试。追加在解除故障后只执行 `configure`，预测恢复所有受管项，C 的独立编辑仍会丢失。为辨别全局提交实际报错，记录其 stderr 是否出现 I/O error。第二个对照只运行 `on --no-apply`，不执行任何 live 操作，预计和 `configure` 的最后一步失败退出码不同。

[正式批次 defaults2](config-defaults.csv) 又有 3 个命名空间，32 组身份均已核对。两脚本、三种 CLI、八种场景分别记录首次、第二次执行默认值函数、显式 `configure`，共 144 行。读取 V 的 `/etc/init.d/boot` 中 `uci_apply_defaults`，使用同一镜像的 [07-owrt-s4](../../../packaging/image/mt7981b/07-owrt-s4)、`rc.common` 和真实 CLI。只用合成三包。同步操作由计数替代。`rc` 为外层函数或 S4 入口返回，`wireless_rc`、`insert_rc` 为末次无线提交和注入失败的中间命令，`global_rc`、`global_io` 记录全包提交退出码和错误文本次数。`hook` 为钩子是否还在，`extra_disk`、`owner_disk` 读无关包和无线共享编辑，`options` 为受管项行数，最后两列为剩余变更行数。

1. 无钩子不提交。放一个仅退出 0 或仅退出 1 的钩子，均提交独立 `extra` 编辑，只有退出 1 的钩子留存。因此启动时无关包被带走有启动脚本自己的原因。直接 `configure` 只提交操作的包。
2. `transient` 的末次提交报 1，原钩子仍返回 0。四种 Rust UCI 组合经全局提交均恢复 3 项和独立编辑。两组 C 已丢失草稿，无线文件没有新内容。`stuck` 持续阻止替换直到全局提交完成，四组 Rust 打印 I/O error 但全包 CLI 仍返回 0，钩子消失，保留 5 条草稿。解除后重跑默认值函数不重试。`delta` 在中间一步出错，六组均只写入两项，钩子也消失。最后单独调用 `configure` 全部恢复三项，C 已丢的独立编辑无法恢复。
3. `noapply` 首次只调用 `on p1l --no-apply`，六组无线提交均返回 1，外层均返回 0。S3 直接 `configure` 在相同末次失败时返回 1。直接命令、首次初始化和不在线应用的开关各有不同的失败边界。建议后续修复同时覆盖调用者和最终状态检查。这里未执行完整启动序列，后续 S98 还会对账，不能把中间结果视为实际开机末态。
