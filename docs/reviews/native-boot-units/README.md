# S00、S11 与 K90 对照

[设计和保留的 C applet](../../decisions/0060-native-boot-units.md) ·
[逐项记录](cases.csv) · [客体内核读回](kernel.csv)

基于 `1d8702c28b35f794ffb01afc7daf22b0070b0357`（#56）。
[根、工具链、内核和构建方式](../native-led/README.md)不变；每次只在新目录
暂存。H=官方 25.12.6、V=owrt-rs v0.4.1 的公开 AX3000T 根。
受测 components/init/src tree `f5a08e571aabd1bb26be7f25384b6dd14a03c405`。
ARM64 ELF 725,104 B，SHA-256
`124fc4a2e3b62dfc09e4d3cbbe99550c28273fd1e7bd27e7ac0f8dd1fa2165c5`。
独立非发布 CI：fmt、Clippy -D warnings、选测规则 16/16，host 与
Filogic SDK + 用户态 QEMU 各 20/20，monitor 另 1/1。两根暂存成功；
逐一改动 V 的 rpcd、ntpd-hotplug、led、diag.sh、leds.sh 及本次三项，
8/8 在创建输出前拒绝。此分支累计覆盖 H 17/25、V 18/28 个 init.d
入口，不计另一个分支的 uhttpd。

## 不是在测试主机上运行这些入口

每臂另起无 NIC、无磁盘的 ARM64 RAM 客体，PID 1 先检查一次性标志、
启动参数和无块盘。**在任何入口执行前**，客体 /bin/umount 被替换成
只记录参数并退出 7 的哨兵；真实设备没有参与。候选只覆盖三个描述
文件和 /usr/libexec/owrt-init。时钟只在客体中前后移动；/dev/rtc0
用普通文件替身，hwclock 和 logger 只观察命令，不写硬件。
不允许直接在主机或设备运行下述重放。

* [cases.csv](cases.csv) 对应 H、V 各自的同一条测试轨迹，核对两根
  所列每一字段相同后只存一份。共 103 行，100 行一致，其余三行是两个
  已记录的反例，不是 103 个独立场景。普通操作记录“退出码、stdout
  字节数、stderr 字节数、哨兵顺序”；没有把相同长度当作相同文本。
  链接、属性、时间、参数序列及 RPC 字段比较实际值。
* 三个入口逐一 enabled、depends、help、status、disable、enabled、
  enable、enabled；查看 S/K 别名。启动或重载 umount 不触发哨兵；
  stop、shutdown、K90 别名各仅一次相同参数并传出 7。不能据此声称
  真正卸载、sync 时延或写回持久性。
* S00：先移开 RTC，依次 start、stop、shutdown、restart、reload。
  客体时钟回到 2005，常规文件 mtime=2030-01-02 03:04:05 UTC，
  boot 前拨到该分钟，重试不再前拨。再装入可控 RTC，重复五动作
  和关机别名，再以退出 5 的 RTC 重测失败。仅空格文件名有更晚的
  2032 时间戳时，原脚本报错且停在 2030，候选读到 2032。
  另一轮让 date 只在 -s 返回 7，其他操作仍用真实 applet；两边时钟
  都停在 2005，原入口却继续调用写 RTC 和日志并返回 0，候选返回 7
  且不写。记录中的 rtc、logger 只表示调用，不证明硬件结果。
* S11 的普通文件实验：用 tmpfs 模拟 /proc，MemTotal 分别设为
  32768、32769、65536、65537、131072 kB。读回列依次为 min_free、
  IPv4/IPv6/conntrack-frag6 的 high、low，all/default/lo/wan.2 的
  accept_ra、kernel.panic。预置为 2；两个 11-*.conf 依次覆盖为
  5 和 9，另加隐藏项、目录、非 conf 文件，最后 /etc/sysctl.conf
  再改为 7；移走最后文件重载，结果为 9 且状态 1。字节长度抽查
  min_free、IPv4 high 和 default/accept_ra。第二轮以 IN_CLOSE_WRITE
  观察相同输入的 32768/65537 两点，分别 13/7 个事件的路径和顺序
  一致。相邻相同事件可能合并，不能把它当作系统调用数。
* 另在两根移开 sh、rc.common、ucode、uci、jshn、awk、find 后，
  重测 S11 全部五档和末项缺失、无 RTC 的 S00 空格路径和 umount
  restart，全部符合候选预期。已有的客体 PID 1 仍是测试驱动。
  这不等于系统不再需要解释器。

## 消费者和真实客体内核

1. 在 H、V 上分别用原有 rpcd 和 [#57](https://github.com/WenliangCao/owrt-rs/pull/57)
   的 native-luci-data 候选（源码头 c8ba0d933ec721c5bcada7c299c1080b92287b65）
   交叉复测。每根每种 rpcd 都与原入口逐项比较 28 行：三个服务禁用前、
   禁用后、重新启用后的 luci.getInitList、rc.list 和 setInitAction；
   luci.setLocaltime(1796073120) 读回 UTC 2026-11-30 21:12，
   RTC 调用顺序为 -w 再 -s。luci 对 umount restart 返回 true，
   哨兵未被调用。四组 28/28。**保留消费者之间原来的差异**：
   仅有 K90 时，luci 的 index=null、stop=90、enabled=true，
   rc.list 不返回 start，enabled=false。不能用其中一个接口替另一个作证。
2. [kernel.csv](kernel.csv) 使用未遮盖的 ARM64 通用内核 /proc、
   原根 sysctl.d 和原根 sysctl.conf。各全新客体原始 min_free 不同，
   表里保留了四个值。boot 后各自读回 12 个字段；在末尾文件只添加
   tcp_keepalive_time=241 和 tcp_fin_timeout=19，再 reload。两次
   操作的两组读回各 12/12 一致，各臂状态均为 0。不代表 Filogic
   驱动、其他内核或这些参数在真实负载下的收益。

## 空间和撤回

同 #56 方法，四组压缩各重复两次且字节哈希一致。原版→本分支的全暂存
根：H 5,081,398→5,390,086 B，V 10,311,416→10,620,020 B；
相对 #56 分别 +3,644 / +3,668 B。未测设备 CPU、RAM、启动时延或能耗。

这里只丢弃 RAM 客体，再用未覆盖的原根。板级验证另需独立授权、
实验同板与恢复通道：先记录原根完整启动和正常关机，再只替换上述三个
描述与 ELF，用既有恢复方案复测 UTC 下限、RTC 存取（如有）、S11
内核读回、新接口继承、挂载清单与下次启动的数据一致性。设时失败后
写入 RTC、重载触发卸载、S11 改错接口或任何文件系统恢复失败都拒收；
从可信原根撤回。此处没有执行这些真机步骤。
