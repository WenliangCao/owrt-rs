# 0033：局部写入失败后，按实际已发布的内容恢复

适用于本次修改的失败路径。正常时的 UCI 序列化、rpcd 事件格式、odhcpd 按映射触发和
ubusd 消息顺序不变。以下是对错误处理的有意取舍，不表示已经在 C 上复现相同故障。

* **UCI 库调用者与 rpcd**：commit/revert 重读失败不再使调用者持有的包索引指向相邻包。
  同一进程内，追加草稿失败时尽量截回原长度，过滤失败时尽量写回旧内容；恢复也失败则
  返回 Unknown，不能当作安全重试。没有草稿或行格式错误仍按原行为处理；打开、读取、
  写入失败不能由后续成功重读掩盖。revert 过滤完成后若重读失败，内存保留上一次视图，
  磁盘可能已过滤，调用者应重读。未改 CLI 的独立退出码规则。
* **LuCI、ubus 的 apply/confirm/rollback 调用者**：发现草稿时的真实 I/O 错误或无法无损
  表示的非空文件名返回 UNKNOWN_ERROR，不提交残缺的列表。已启用回滚时以备份完成时的
  包名集为准，不因快照暂缺或旧文件残留而增删包。空原配置也需恢复非空草稿。当前会话
  已过期或失去写权限时仅恢复配置。恢复失败期间不发送同批旧的待重试事件；成功后再
  通知，不阻塞其他包。仅限同一个 rpcd 进程，快照永久丢失仍需人工恢复。
* **odhcpd 的 hosts 消费者**：局部成功后不能相信上一次完整摘要。修复即使回到旧映射，
  也重新发布一次并恢复正常触发；单纯续租仍不触发。仅清理本进程在当前输出目录登记的
  名字，不跨目录删除。已运行的脚本和直接读者仍可能看到不同代的文件。
* **ubusd 与依赖服务**：更新客户端就绪兴趣失败时，只对 EINTR 原地重试一次。仍失败则
  像注册失败一样释放该客户端，让对端能感知断线，而非滞留队列或空转。释放产生的通知
  仍按顺序处理。客户端需自行重连；不保证在途调用恰好执行一次。

[复现、反例、边界及逐路径记录](../reviews/recovery/README.md)。有真实镜像的差分结果或
更强的设备级恢复需求时，分别复核这些错误码、定时和可见性边界，不推导跨文件断电原子性。

## RPC 与配置扫描的交接

LuCI 通过 `rpcd` 的 `uci apply` 或 `commit` 改动已有包，`procd` 收到
`config.change` 后加载 B。若上一次 `reload_config` 记录的是 A，此时 CLI
提交 A 再扫描，原版认为内容未变。磁盘、RPC 读回 A，服务仍用 B。直接把基线
改为 B 又会让晚注册的服务错过下一次扫描本可送达的 B。

## 取舍

* `rpcd` 成功提交带草稿的包或完成整批回滚后，按包名向
  `/var/run/rpcd-rs/reload-pending/` 写空文件，仍发送原来的直接通知。
  多次提交可以合并，空提交和重试投递不新增记录。记录失败写诊断，保留直接通知。
* `reload_config` 独占扫描锁后，在读取包内容前把记录移入 `reload-claimed/`。
  只遍历旧基线的条目，原顺序、重复行、载荷和 MD5 文件格式不变。带记录的条目
  即使摘要相同也通知。写完基线才清理已处理的记录，保留扫描中途新到的记录。
* 这项对 [C1-01](../contracts/config-change-dispatch.md) C-06、C-08 的例外
  需要两端同时启用。带记录的投递失败仍退出 2，只在后续扫描时补发仍在基线中的包。
  未标记的失败沿用原规则。首次扫描、新包只建立基线，删除后不再有可重试的行。
  确认、回滚或多次写回同值之后可能多触发一次重载。没有跨重启持久化或恰好一次保证。
* 记录目录只在 rpcd-rs 自己的 `/var/run/rpcd-rs/` 下，原版程序不读它。
  [C 对照](../C_DIFFERENTIALS.md) `rpcd-core` 只在候选的运行目录列表里接受这一项
  `reload-pending`，候选从未列出它也算失败。

## 回归

在 Oracle 或 CI 以普通用户执行。`RELEASE` 为解包的 v0.4.1，`KERNEL` 为
OpenWrt 25.12.6 armsr/armv8 通用内核，校验值见 [夹具](../../tools/config-handoff/check.py)。
默认取镜像内保存的原版，预期在 `restored` 行出现 `kernel=Boreal` 并失败。

```sh
python3 -IB tools/config-handoff/check.py "$RELEASE" "$KERNEL"
```

在仓库根目录构建并验证五个组件。去掉 `--peers components` 可改用原版
ubusd、procd 和 UCI。仅替换 `rpcd` 或仅替换扫描器均应复现原故障。

```sh
set -eu
for c in rpcd reload-config ubusd procd uci; do
    cargo -V | grep -F huacnlee/cargo || exit 98
    cargo build --locked --release --manifest-path "components/$c/Cargo.toml" --target aarch64-unknown-linux-musl
done
bin=target/aarch64-unknown-linux-musl/release
cargo -V | grep -F huacnlee/cargo || exit 98
python3 -IB tools/config-handoff/check.py "$RELEASE" "$KERNEL" --peers components \
    --rpcd "components/rpcd/$bin/rpcd-rs" --reload "components/reload-config/$bin/reload-config-rs"
```

[来宾](../../tools/config-handoff/guest.sh) 在无网卡的 ARM64 QEMU 内使用实际的
S10system。应看到 `Atlas → Boreal → Atlas`，第二次同值扫描不再触发，
之后验证晚注册、独立包、回滚保留草稿、扫描器连接失败后恢复。断开的是扫描器
新连接的入口，现有连接保持。未覆盖完整 LuCI 界面、总线进程重启或物理设备。
