# 原生服务入口：AX3000T 两个根的差分

**结论**：可以继续做独立候选；不要启用为产品默认值。服务入口、
状态和声明有直接差分，jail 和两个事件链有实际消费者。不是完整开机、
联网、无线或掉电试验。算法依据见 [0050](../../decisions/0050-native-init.md)。

## 对象与选择

基线 `4e099f8d93581a6b982babdff54588fa8ff59e05`。H 与 V 分别是公开的
AX3000T 官方 25.12.6、owrt-rs v0.4.1；不把 V 称为 C 或当前主线。输入 SHA-256：

| 输入 | SHA-256 |
|---|---|
| H 镜像 | `286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043` |
| V 镜像 | `e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38` |
| 25.12.6 armsr/armv8 generic 内核 | `2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0` |
| ARM64 ELF（下列差分与体积） | `cb42107393a299495fc173efc5603a92c97c1a4520aee28a711d1d6812d9bddf` |

`components/init/src` Git tree `6c4038275ed24a6dc03311b9ff871fef487f77af`。
非发布 Linux CI，独立检出，工具链检查 rustc 1.100.1、huacnlee/cargo
0.103.0-1；Filogic SDK。主机与 AArch64 用户态 QEMU 各 10/10；
monitor 反例 1/1；fmt、Clippy -D warnings、仓库合同 9/9、选测规则
16/16。用同一源码另一次构建的哈希不同，不主张二进制可重复发布。
第二个 ELF（增加主机校验器后重建）SHA-256 为
`076e25a516f9f2fe27d442681c9df24de54b102f097e95f3742252315d50b855`。
两根各重新执行生命周期、配置、jail、拒绝及事件链，复用原版对照，
结果未变；本次未重复压缩体积测量。正式发布仍只认 0018。

| 进入候选 | 保留边界 |
|---|---|
| 入口 12/25 H、13/28 V：urngd、system、log、rpcd、wpad、odhcpd、cron、ucitrack、gpio_switch、sysntpd、ubihealthd、urandom_seed；V 另含 radius | 不改变 rc.d 选择，其他 init、procd、daemon、hotplug、wpad 里的 ucode 等原样 |
| 每次声明直接读 UCI、构造有序 ubus 消息、注册验证和触发器 | 不再 source rc.common、functions、procd、jshn，不调用 uci、ubus、jsonfilter、validate_data CLI 生成这些声明；没有删除其他消费者仍需的包 |
| ntpd-hotplug 同 inode；ucitrack affects 直接通知 | 守护进程、明确的外部命令、dmesg/hwclock、下游非原生服务仍可执行；非全系统无 Shell |

## 复核入口

只在满足仓库要求的 Linux CI/构建主机上，用已验证公开根、SDK 编译的
AArch64 ELF 和**不存在的输出目录**。不要指向运行中系统。stage 会用主机
的 GNU sha256sum 对比 originals.sha256。只改脚本体、不动 START 的 rpcd
及相同方式修改的 ntpd-hotplug 均在创建输出前被拒绝（2/2）。

```sh
m=components/init/Cargo.toml
sh tools/cargo.sh test --locked --manifest-path "$m"
sh tools/cargo.sh test --locked --manifest-path "$m" --example monitor
sh tools/cargo.sh run --locked --manifest-path "$m" --example stage -- "$ROM" "$ELF" "$NEW"
sh tools/cargo.sh run --locked --manifest-path "$m" --example monitor -- "$COUNT" "$REF" "$CAND"
```

用合成环境的 `ubus monitor` 两份文本作 REF、CAND，COUNT 取下表的
22、23 或 14。只给出合成服务的入向 invoke 行，排除其他对象。对每条
set/add/delete/signal 比较方法和完整 data（包括实例、触发器顺序与类型），
不比较临时连接号和 objid。只准一次 sysntpd 指定挂载集合缩小、一次
ucitrack 指定命令替换，二者必须各出现一次，不能用计数抵消。monitor
不负责执行客体或验证所有 CLI 输出，不能用两份空日志得到成功。

## 客体实测

QEMU virt、TCG Cortex-A53 ×2、256 MiB、无 NIC/驱动器/宿主挂载，独立
newc，PID 1 及 disposable 标记双重限定。只对候选覆盖 stage 且保留 ELF
硬链接。先转到 112 MiB tmpfs 的根，再启动原版 ubusd、procd、rpcd、netifd。
每次使用合成回环接口，Atlas / GMT0，无实际无线、证书、UBI 或 GPIO。

| 试验 | 原版/候选可比较操作 | 原始消息相同 | 仅允许两项改动后 |
|---|---:|---:|---:|
| H 生命周期 | 62/62 | 20/22 | 22/22 |
| V 生命周期 | 65/65 | 21/23 | 23/23 |
| H 配置 | 14/14 | 12/14 | 14/14 |
| V 配置 | 14/14 | 12/14 | 14/14 |

* 生命周期：S12rpcd boot 后等 rc、luci、network.interface.loopback。
  odhcpd 覆盖 inactive、restart、status、running、指定与不存在的实例、
  reload、stop、disable/enabled/enable；逐项 rc.list（跳过运行探测）与
  luci.getInitList、其余服务启动。再由 rc.init 启停和重载，检查
  cron 单实例 add/delete、trace、wpad 目录属主、system reload、内核
  主机名和 TZ、两种 service.validate、帮助和 crontabs 链接。比较操作、
  退出码、非空业务输出（JSON 按结构）；排除异步 crond 启动行、无 test
  用户和未启动防火墙两类已知诊断。不是每个后台进程的成功率。
* 配置：cron、log、sysntpd、system 各 default/configured/bad，另加
  log boot 与 ucitrack。比较退出码和 validation failed 标记。双 crontab
  root/test 与隐藏文件验证原版只保留**最后**一次 file 设置。远程日志
  TCP 192.0.2.90:234、带空格文件名、延迟挂载；NTP loopback/lab
  过滤、绑定、混合 peers；错误级别、99999 端口和非法 host。
* 两根的两侧均见 wireless → network → dhcp → odhcpd 配置事件。
  step 后无时间标记，两次 stratum 只产生一条 dnsmasq signal=2，原版
  25-dnsmasqsec 产生标记。没有验证 dnsmasq 消费信号后的 DNS 答复。
* 首次在初始 rootfs 上测到双方 ujail 的 pivot_root 失败，不能按
  service.list 有记录判通过。移到独立 tmpfs 根后，使用 192.0.2.10
  而非依赖解析的名称，两根的两侧 wpad、sysntpd 均返回 running。
  另外通过 procd 用相同 jail、ntp 用户组、权限与挂载显式运行
  `ntpd-hotplug step`；均记录 container=ujail、ACTION=step 和
  jail exit 0，原版额外有 SHLVL=1 与 PWD=/。没有假称真实对时。
* 原生负例每根 6/6：错误 S 序号、非单元、软链锁、描述被改、
  缺失 wpad capabilities、NTP hook 被换。四个关联服务仍未注册，
  锁目标内容不变。S00urngd 在锁目录未创建时能注册。

## 成本和撤回

取完整解包根 A 和按上述方式覆盖的 B，文件权限一致、保留链接。
mksquashfs 参数 `-comp xz -b 262144 -processors 1 -noappend -no-xattrs
-all-root -mkfs-time 1 -all-time 1 -nopad`；两根各 A/A、B/B 哈希相等。
ELF 659,568 B，双入口共享 inode。H 5,081,398 → 5,365,490 B
（+284,092），V 10,311,416 → 10,595,364 B（+283,948）。不是 APK、
最终 sysupgrade 大小，也没有 CPU、内存或启动速度提升结论。

本次恢复是关闭无盘客体并丢弃整个候选根。先在可丢弃实验根验证调用方、
打包、混合版本拒绝和全套恢复；在明确另行授权且有恢复路径后，才可在
同板对照原版、单项、组合、撤回。每组至少三次冷启，取 S00 到 rc 完成、
首个可用 LuCI、DHCP/DNS、NTP 同步、无线重连的时间线及 CPU、峰值 RSS、
I/O；核对真实 UBI、GPIO 和时钟结果。任一缺服务、权限变化、错误撤回或
恢复失败即停止，不能用虚拟机数据替代这些门槛。
