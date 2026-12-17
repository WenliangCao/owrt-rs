# S96led：真实入口，模拟属性

[0059](../../decisions/0059-native-led.md) 的隔离候选，不是 AX3000T 灯效验收。
发现一个有业务后果的上游差异：按字面点名 `wifi.1`，原脚本会把相邻
`wifiX1` 的恢复记录一起删除。原来的命令都返回 0，直到下一次全量
恢复才看到后者仍是 71 而不是 12。

## 复核入口

基于 [0051 的候选](../native-steering/README.md)，原根、通用内核和工具链
沿用 [H/V 的哈希和 CI 说明](../native-init/README.md)。本次源码
`components/init/src` tree `72fef307c29d6cb03da737029876f6dcca92a01f`。
ARM64 ELF 725,104 B，SHA-256
`52f8e8ee291928e40dba26a873f050a7ccbd6c82814ef6e1c2a3133de0c0bc0e`。
两根的 led、diag.sh、leds.sh 入口哈希见
[原文件清单](../../../components/init/examples/originals.sha256)。仅在合规 CI 或指定构建机执行：

```sh
m=components/init/Cargo.toml
sh tools/cargo.sh test --locked --manifest-path "$m"
sh tools/cargo.sh test --locked --bins --target aarch64-unknown-linux-musl --manifest-path "$m"
sh tools/cargo.sh build --locked --release --target aarch64-unknown-linux-musl --manifest-path "$m"
sh tools/cargo.sh run --locked --example stage --manifest-path "$m" -- "$ROM" "$ELF" "$NEW"
```

独立非发布 Linux CI：主机和 Filogic SDK + QEMU 各 16/16；另有 monitor
1/1、Clippy -D warnings、fmt、选测规则 16/16。H/V 新目录各暂存一次；
在 V 输入副本逐一改动 led、diag.sh、leds.sh、rpcd、ntpd-hotplug 内容，
5/5 在创建输出前拒绝。

## 与原入口同场对照

每臂另起无 NIC/无磁盘的 ARM64 RAM 根。原版使用原脚本、BusyBox、
rc.common、UCI；候选只覆盖 `/usr/libexec/owrt-init` 和
`/etc/init.d/led`。PID 1 在一次性客体标记与启动参数同时成立后，
用两个 tmpfs 模拟 /sys 和 /proc。属性全是普通文件，无 LED 驱动响应。
不得在设备或主机上做这样的替换。每个根都从原始根再跑一遍对照，
没有安装到固件。

* 初始九灯 brightness=12、max_brightness=255、trigger 为
  `none [timer] heartbeat netdev`，多色起值 8 9 10。boot 指向
  red:status（heartbeat），running 从颜色 3、功能 lan、编号 1 推导。
  空配置依次执行 enabled、turnoff、blink、turnon；恢复九灯亮度 12
  和 `none [timer] heartbeat` 后执行下列配置的 start。
* system 两节的 leds_off 顺序为 1→0。按下表顺序放置九个 led 节，
  属性预置 0；USB 的两个 ports 项为 usb4-port1 和 2-2-port4。
  本轮 34 个属性关闭事件顺序两边完全相同。
* 清空配置，依次执行 start red:status、start wifi.1、reload。改为
  system.leds_off 0→1，再执行 start wifi.1、stop、shutdown、depends。
  [逐步记录](operations.csv) 每根 12 对，比较 rc、21 个属性、
  状态文件；10/12 完全相同。区别仅上述一次记录丢失及随后一次恢复。
  新客体只改名为 `wifi-1` 的负对照，每根 12/12 完全相同。
* 每根在另一新候选客体移开 /bin/sh、/sbin/uci、/usr/bin/ucode、
  /usr/bin/jshn 和 /etc/rc.common 后重做，12/12 同普通候选；
  已运行的 PID 1 测试驱动仍在，不能推论整根可去掉解释器。

| sysfs | trigger | 其余输入 |
|---|---|---|
| red:status | heartbeat | default=yes color_red=511 inverted=on |
| blue:lan-1 | netdev | dev=br-lab mode="rx tx" |
| usb | usbdev | dev=4-1 |
| green | usbdev | dev=2-2.4 |
| sw | switch0 | port_mask=3 speed_mask=4 mode="link rx" |
| port | port_state | port_state=5 |
| timer | oneshot | delayon=91 delayoff=92 |
| wifi.1 | gpio | gpio=9 inverted=1 |
| wifiX1 | 缺省 | default=1 brightness=71 |

另起带观察者的四臂：只在九目录和两个 USB ports 目录上排队
IN_CLOSE_WRITE，子进程运行入口退出后按顺序读。每根原版 101、候选 103；
唯一顺序差异是候选在 reload 末尾多出应恢复的
wifiX1/trigger、wifiX1/brightness。观察者开关两侧的字段结果一致。
相邻相同事件可能合并，这不是系统调用或硬件写次数。

CSV 中的短摘要是 SHA-256 前 16 个十六进制字符，仅便于定位，比较用完整值。
顺序摘要的输入是逐项 `目录/文件;`，字段摘要按 `|` 分隔 rc、各值和
`state=`（行末换成分号）。按表中灯序读：第一灯 brightness、trigger、
invert、multi_intensity；第二灯 brightness、trigger、device_name、
tx、rx、interval；两 USB 的 ports 值；sw 的 port_mask、speed_mask、
mode；port_state；delay_on、delay_off；gpio、inverted；末灯 brightness。

## 故障、代价与撤回

[候选专测](faults.csv)：两根都拒绝坏数字、0666 的状态文件且不改亮度；
恢复 0600 后可重放。目标消失时跳过并消费其记录，**不会等待热插拔补写**。
缺失 timer/trigger 时返回 1，后续 wifiX1 仍设 71 且保留原值 33；
清空配置重载后恢复 33。未模拟内核动态创建的属性或断电。

整套暂存目录叠到原根，同 0051 SquashFS 口径，每种重复两次字节哈希
一致：H 5,081,398→5,386,442 B，V 10,311,416→10,616,352 B；相对
0051 各 **+8,916 / +8,928 B**。不是单入口 ELF 差，也不是速度证据。

撤回用未覆盖的原根重新启动隔离客体。在另行授权且有恢复通道的同板，
先记录原根冷启动灯→运行灯及接口活动，再只换这两个文件的离线候选，
同输入复测颜色、亮度、触发器、关灯重启和设备重现。任一非目标灯变化、
配置恢复失败或其他服务受阻立即停用，用原根回验；本次未碰设备。
