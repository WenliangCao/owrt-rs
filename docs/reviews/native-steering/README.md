# Shell → ucode → taskset：packet steering 证据

## 对照

沿用 [原生服务入口](../native-init/README.md) 的 H、V、内核和非发布
Linux CI。本次 ARM64 ELF 725,104 B，SHA-256
`0dceddad395d8146a57a0f68f682157959664871c79b0dab6f72f13d95b77d4f`；
`components/init/src` tree `3428a379a9829ac175749f4a88d98f1178793961`。
两份原版的 init 和 ucode 哈希分别为
`a684596526de45c920382086413542ede5447bc153a99dccca7873c56e62a43e`、
`f3621cb1b931cdff9f5359f9de043370f4c0014771a893a0f9324a4633026e60`。
stage 在输出前校验。受影响入口累计 13/25 H、14/28 V；CLI 由同一
inode 提供，其他 ucode 仍在。没有启用产品、加载真机配置或改变设备。

工具链同 0050，主机、Filogic SDK + QEMU 各 12/12，monitor 另 1/1，
fmt、Clippy -D warnings、仓库合同 9/9 及选择规则 16/16。复核时只用
合规 CI/构建主机，不要在工作电脑执行实验入口。

```sh
m=components/init/Cargo.toml
sh tools/cargo.sh test --locked --manifest-path "$m"
sh tools/cargo.sh test --locked --bins --target aarch64-unknown-linux-musl --manifest-path "$m"
sh tools/cargo.sh build --locked --release --example steering --target aarch64-unknown-linux-musl --manifest-path "$m"
sh tools/cargo.sh run --locked --example stage --manifest-path "$m" -- "$ROM" "$ELF" "$NEW"
```

## 行为判据和反例

1. **并列顺序。** 固定 ucode 85922056（镜像源码归档 SHA-256
   `8c6f586f90e704827dc8736bf3726d15989a978c6a726a52d51e33f8019403b6`，
   lib.c 的 array_sort_fn、types.c 的 ucv_array_sort_r 和
   include/ucode/util.h 的 uc_vector_sort）。两根真实 ucode 各生成
   2..64 核 × 20 种宽度。初值 391，逐项乘 48271 模 2147483647，
   再模宽度后除以 16，每组把 CPU 对象按 load 差排序。保留所有结果
   ID，不只检查“已排序”。按 `核数:宽度减一:逗号分隔编号` 加换行，
   1,260 行 SHA-256 均为
   `e1800e91908a101daa2009f5b1a1869e37f67d81822a4a7c6e9b6fb9bce322b5`。
   rank.rs 对连续 ID 序列的 FNV-1a 64 回归值为 857949f0d32d6e95。
   此处验证排序，不代表 64 核全路径都跑过。
2. **完整计划。** [guest 例程](../../../components/init/examples/steering.rs)
   配对运行真实旧程序和候选，保留实际 Linux 进程名、exe 魔术链接、
   退出未回收的任务和 ENOENT。设备目录是合成文件，不是假装有无线硬件。
   1/2/3/4/6/8 核 × 独立/同核兄弟 × 空值/0/1/2，含共享物理设备、
   多队列和任务数不等、lower_*、虚拟接口、无任务和单缺属性。H、V
   **每根 48/48，1,560 条操作逐字、逐序相同**；还比较 debug 的全部
   设备和负载 JSON。曾在 2 核禁用时发现 2.0 被写成 2，已保留浮点
   类型再重跑全部。-n 的哨兵文件未改。并独立用原 taskset 与相同
   Rust 亲和力函数只更改测试进程自身，1 → 0 → 0,1 三组读回均相同，
   结束已复原。不是实际 NAPI 可调度性证明。
3. **启动与动作。** 另一对客体保留真实 ubusd/procd/rpcd，替换
   S25 指向的描述及同一 ELF。5 个合成队列，boot(1,43)、reload(2,44)、
   interface.update(0,452)、无关 ipsec、network(1,127)、firewall(2,111)、
   restart(空,空)、reload(0,-43) 各读回两个字段。H、V **每根 80/80**。
  ；无关事件不改变结果。rc.list 和 luci.getInitList、无实例状态和
   shutdown 后 inactive/退出码 3 一致。4 个有序 set/delete 方法和
   data 相同，保留 1,000 ms 声明。H 两侧另各有两条“未启动防火墙”
   异步诊断，先核数再拆出，其中一条插在 boot 输出中间。没有测量精确延迟。

## 如何重跑和推翻

用上述无盘无网卡双核 AArch64 客体，不映射宿主路径。启动参数含
`owrt_trial=1`，`/etc/disposable-integration` 内容为 `ram` 加换行。
保留真实 procfs、原 ucode 和原 CLI，在该**独立客体**中让 /sys 为
合成空目录（不挂载 sysfs），只建 class、bus 和 .steering-fixture
（内容 synthetic 加换行），候选 CLI 在 /candidate/packet-steering.uc。
运行编译的 steering 例程，要求退出零且有上述条数。缺标记、错误根或
错误 CPU 数必须失败；丢弃整个客体即恢复。启动试验另用新客体，只把
stage 的相关条目覆盖进根，不与前述 CLI 对照同路径混装。

匹配整根 SquashFS 口径同上，A/A、B/B 字节哈希一致。H 5,081,398 →
5,377,526 B、V 10,311,416 → 10,607,424 B；相对上批隔离候选分别再增
12,036、12,060 B，不做分模块可加推断。

仅在另有授权、有恢复路径的同板实验中，按原版 → 仅本项 → 撤回，
以相同流数分别检查禁用、默认、全核及接口重建后的任务与队列 mask、
flow_cnt、/proc/interrupts、各核 softirq、丢包、吞吐和 p99 延迟。
控制 Wi-Fi IRQ、offload 和 datapath-tune 不变。任务漏绑、队列漏改、
撤回后掩码不复原或吞吐回退均可推翻候选；未测，不是部署建议。
