# PPE 源码交付：候选开关与验证边界

**不是正式镜像。** 本轮沿用 [86aa4d6c](https://github.com/WenliangCao/owrt-rs/commit/86aa4d6c8d9533c590c964330794525064109895)
的驱动，补 OpenWrt 构建入口。研究树不修改正式配方、公共工作流、已有源码、
WED 或仓库默认选择。硬件范围仅限 AX3000T 原厂布局 + AN8855，不适用于
MT7531 实装机、ubootmod 或其他 Filogic 板。

## 交付边界

* [正式流程](../../RELEASE.md) 的 ImageBuilder 取现成 FIT。
  [输入锁](../../../packaging/image/ax3000t-fit-inputs.json) 和
  [构建检查](../../../tools/ci_build_image.sh) 要求保持原内核载荷。
  普通 PR 绿灯、用户态 APK、`OWRT_PPE=rust` 环境变量都不能改变它。
  本入口不是绕过正式审计的发布路径。
* [生成 A/B 和回退树](../../../packaging/kernel/ppe/README.md)：
  `c` 使用原 `target/linux/mediatek/Makefile`，`rust` 在新树里接入
  `Kernel/Prepare` → `KERNEL_MAKE_FLAGS` → `Kernel/Configure` 和最终
  `System.map` 检查。源码通过哈希固定为 OpenWrt `981c978e`，Linux
  `6.12.112`。两侧均含 mt76 `39c960c3` + 项目 910 补丁；不含 #84。
  所有运行时和对象级候选的区别见 [0106](../../decisions/0106-ppe-flow-ownership.md)。
* 原版三对象对应的 TC、RX、流归属、桥、各协议、DSA/WDMA、统计、
  debugfs、启动/MTU/复位/停止均有候选实现。[既有证据](README.md) 有明确
  的模拟边界。识别隧道描述符不等于新增硬件卸载；保留软件路径。
  现阶段没有找到整项未实现的原版接口，不据此宣称兼容性或性能已达标。

## 普通构建核对

| 项目 | 实际观察 |
|---|---|
| 源码和配置 | 导出 SDK 路径后直接运行上游 defconfig，`include/toplevel.mk` 的 `ifdef SDK` 忽略 Linux 包，缺 `kmod-nf-flow`、`kmod-nft-offload`。隔离 SDK / IB / STAGING_DIR / ARCH / CROSS_COMPILE 后恢复，两臂及全新 C 回退树的 .config 逐字节相同。无额外软件源，保留上游 12 条非本批包的可选依赖提示。 |
| 选择与内容 | Rust 的 20 项构建输入重新生成一致，C 回退树无 Rust 目录，板级 Makefile 与初始 C 相同。原生 prepare 应用 637 个 Linux 补丁、再核对 10 个依赖文件；mac80211 154 个和 mt76 98 个补丁（含 910）实际应用。 |
| 编译 | 在官方 Filogic SDK 工具链、源码树生成的内核配置下，编译整个内建 Ethernet 目录并复链。Rust 有 `owrt_ppe_command` 和原 WED 入口，三份旧 PPE 对象不再出现。NET_MEDIATEK_SOC、NET_MEDIATEK_SOC_WED、DEBUG_FS 为 y；NF_FLOW_TABLE、NF_FLOW_TABLE_INET、NFT_FLOW_OFFLOAD 为 m。 |
| 包版本 | 两次 Rust configure 的内核包标识均为 `de5137796dd259e0dc292a4410e218b7`，未加源清单的配置摘要为 `3a1c831e26f6d75979cfd968b3c202d0`。实际展开的 kernel、kmod-nf-flow 和 kmod-nft-offload 三份配方均指向 `6.12.112~de5137796dd259e0dc292a4410e218b7-r1`。配方不是打包结果。 |
| DTB | 解包官方 25.12.6、仓库 v0.4.1 的 sysupgrade，FIT 不同、压缩内核 SHA1 均为 `6012b7015c4b3c207f32fbcf1c4cfab791b9a2b0`。实际运行 OpenWrt 设备树目标：MT7531 节点 disabled、AN8855 保留、`bootargs-append` 为前置空格加 `loglevel=4`。与 v0.4.1 按 `dtc -q -I dtb -O dts -s` 排序后逐字节相同；原始 DTB 不同。 |

本轮中间输入 SHA256：

```
a3acb6d1e6ef66ca980f07077d9eda47f8ab02c78f334cc644072e05236dee6b  OpenWrt .config
87ca71cf447a3488610883fa86ff6bcd4d0eeaf05a9314a6041cea611e6f4dbd  Linux .config.set
5515659c982d9dae2285414aed52a1dbf100877799fdd2cdeddc95f803124227  Rust MANIFEST
21237c9db54d12bda6dbb9b0d1718bf08aa7d0651168fe7d1109b95f490e2a8e  source DTB
5ebbe0671eabe9b16f08573a6bc26192d7552e7447aadbc4c8a090c5b2ee1f3f  v0.4.1 DTB
9e00e08e586d6639d583d6179d7203fbbb3229663bf78b583e5af16b2375e21c  both sorted DTS
```

## 上板前后的正常工作负载（未执行）

1. 上板前先完成整套内核、同版本模块、固件、用户态与根文件系统集成，
   验证 FIT 载荷、签名、分区容量、全包依赖和两次干净构建一致性。
   这些是独立门槛，不能把本页编译结果当作已签名、可恢复的 sysupgrade。
2. 另获授权的操作者确认[救援与硬件](../../RUNBOOK_AX3000T_RECOVERY.md)。
   以 H=官方、V=现用镜像核对业务；先 A/A，再 A/B/B/A 和 B/A/A/B。
   同板固定温度、频点和端点；先无 HFO，再 HFO、HFO + WED，逐组只改一项。
   [时间窗、采样命令与判据](qualification.md)适用于这批配对。
3. 每次 DHCP、DNS、首个 TCP 后再观察至少 22 秒连续访问。比较有线
   IPv4 NAT、IPv6 路由、VLAN、PPPoE、桥及双频无线；对齐 HW_OFFLOAD、
   BIND 和 MIB，另取不读调试表的窗口。记录吞吐、尾延迟、丢包、CPU、
   整机内存、回收、重关联和 24/72 小时稳态。真机缺证据的字段保持未决。
4. 出现管理或持续业务中断、命中下降、资源持续增长等即停止；由操作者
   按手册恢复上一份已确认整机镜像和配置，再验 DHCP/DNS、首 TCP、
   持续访问和 A/A 窗口。原厂引导不会自动回退。`owrt-recover-c` 是用户态
   恢复，不能替换内建 PPE；不得在运行中混换模块或 DMA 状态。
