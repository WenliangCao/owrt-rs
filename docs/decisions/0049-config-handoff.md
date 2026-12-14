# 0049 混用直接通知和配置扫描时保留一次核对机会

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
