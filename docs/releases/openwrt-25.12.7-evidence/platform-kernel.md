# 从物理设备描述到内核及 Rust 的接口：十个源码对照

[十份原文件的双 SHA](platform-kernel-paths.tsv) 来自两个已校验的正式 Linux 压缩包；核对范围不是 commit message。另对 .7 的实际 OpenWrt 补丁后源码、目标 DTS、仓库 Rust 入口进行交叉核对。这里说明哪些代码应该共用、不能重复改写，**不等于验证了实体板**。

| 普通行为路径 | .6 → .7 实际改动／项目决策 |
|---|---|
| `drivers/mtd/nand/spi/core.c`；目标 DTS 的 `spi_nand` | 旧版设置一次 Quad Enable，新版在 `nand->memorg.ntargets` 上逐 die 选择并设置，遇错终止。无独立 ECC engine 时会选供应商 OOB 或无引擎默认布局，计算真正可用的 OOB 字节数；有独立管线仍保留原分支。AX3000T 共用 DTS 确实声明通用 `spi-nand` 和 4 线收/发，原厂分区 DTS 保留 NMBM 参数。保留 .7 原版 SPI-NAND/MTD，不在 fstools-Rust 中再次配置闪存，也不臆断某块实物芯片的 die 数。|
| 对照 `drivers/mtd/nand/raw/nand_samsung.c` | 老的扩展 ID 代码把除法放在移位量一侧，新版先导出块大小再除以页大小。它属于 **raw NAND Samsung** 后端，不是上述 SPI NAND 节点；不据此调整 AX3000T 卷或分区大小。|
| `drivers/net/dsa/mt7530.c` | 管理总线先检查从间接 MMD 读出的返回值，才做掩码更新；MT7531 的地址阶段和数据阶段都先检查写回，PLL 访问的错误逐级返回。EN7581 的 CPU 端口选择改动仅对该型号追加，不能照搬到 AN8855。板级共用 DTS 同时列出 MT7531 与 Airoha AN8855 MFD/交换机，不能以名字断言某块实物装的是谁。该仓库已有的 `board.patch` 专选 AN8855，不是通用的 MT7531 型号固件：项目发布版和本次实际构建都禁用 `switch@1f`，启用原有 AN8855 MFD，保留原分区。保留各自的原版交换机驱动，Rust FE 负责 MAC/DMA，不复制型号判定或把外置交换芯片归到 PPE。|
| `net/8021q/vlan_dev.c` → `packaging/kernel/fe/tx.c`, `src/tx.rs` | 线内 VLAN 标签在原 .7 条件允许时交给底层设备的 tag metadata，以便保留 checksum/TSO；没有相应硬件特性则保留软件表示。记账取转换前长度。下游 FE 正常从 `skb_vlan_tag_present/get` 提取标签，将其传给 Rust；后者只在首段请求插入标签，且已有需要保持线内的分支。因而不在 Rust 再 pop 一次、不因这条变化把 feature 普遍打开。[已通过的实际 C/Rust TX 描述符对照](https://github.com/WenliangCao/owrt-rs/actions/runs/50822438476)包含 VLAN 标记与常规未标记情形；不等于板上有线 VLAN/TSO 速度或 VLAN 穿越受测。|
| `drivers/pinctrl/mediatek/{pinctrl-moore,pinctrl-mtk-common,pinctrl-paris}.c` 和 `pinctrl-mt7629.c` | GPIO provider 的生命周期转给设备管理；错误或解绑阶段不再依靠多条手工释放路径。MT7981 driver 确实调用 `mtk_moore_pinctrl_probe`；Paris/Common 不因同属联发科就成为 MT7981 的第二条实际路径。MT7629 的九个 2.4GHz 引脚与九个功能选择器恢复一对一，型号专用，不修改 MT7981 的天线/信道配置。|
| `drivers/clk/mediatek/reset.h`、`drivers/leds/trigger/ledtrig-cpu.c` | 前者改动是接口名称与参数的内核文档，不表示寄存器/Rust 复位逻辑变化。后者把 CPU LED 回调接入新的 syscore 对象，保持原有亮/灭动作；它不是 AX3000T 电源/Wi-Fi LED 配置或省电收益，保留原版。|

**还差什么：** 源码哈希与 DT 包含关系不能代替物理 NAND、交换机选择、带标记有线通路、硬卸载命中和功耗验证。完整源码构建另以实际 Kbuild `.o.cmd` 区分此次编译观察到的源码/头文件与未观察到的文件；这也不是上板执行证据。
