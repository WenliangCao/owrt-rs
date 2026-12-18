# 0111：发布内核改用 Rust WED + PPE + FE（2026-12-18）

## 状态

生效，从 v0.6.0 起。替代 [0108](0108-v05-native-full-release.md) 中“Rust WED 内核”一条；0108 的其余部分不变。
[0109](0109-ppe-flow-ownership.md) 和 [0110](0110-frame-engine.md) 的“显式选择，默认 C”仍适用于源码构建，本决策只规定发布镜像选用哪一种。

## 决策

发布镜像的内核由 [`wed-tree.sh`](../../tools/release/wed-tree.sh) 在 Rust WED 树上再暂存 Rust PPE（#127）和 Rust FE（#134），
顺序 WED → PPE → FE，组合规则在 [`stack.mk`](../../tools/release/stack.mk)。这与 2026-12-18 上机的 fe-test2 内核同一做法。
`/lib/modules` 全部来自这一个内核 ABI。

## 影响的调用方和行为

- **FE 始终生效。** 它是以太网驱动本身（eth0 ↔ AN8855、WAN），所有有线和经 CPU 转发的流量都经过它，与 S4 开关无关。
- **PPE 只在硬件流卸载打开时生效。** 发布默认 `owrt-s4 off`，PPE 空闲；打开 S4 后由 Rust PPE 建立和统计硬件流。
- **WED** 与 0108 相同，默认关闭。
- 有意的差异见 0109（MIB 统计读的 1 ms 原子预算，超时下次重试并补记）和 0110（XDP 计数口径）。

## 依据与回归测试

- QEMU：FE 的 `full.sh` 跑出 `FE-IMAGE-PAIR-PASS`（C/Rust `fe-direct` 各 32 项，摘要一致）；PPE 直接测试和实验室差分通过。
- 实机：PPE 和 FE 首测结果见 [PPE 评审第八轮](../reviews/ppe/README.md) 与 [FE 评审](../reviews/fe/README.md#ax3000t-实机首测2026-12-18)，吞吐与 C 区间重叠，未见告警或错误计数。
- 未做：有线台架吞吐、尾延迟、复位恢复、长期稳定性和内存斜率。这些仍按 0109/0110 的资格验收要求补齐。

## 恢复

保留配置刷回 v0.5.0（C PPE/FE、Rust WED）即可回退；原厂 U-Boot 不会自动回退，按
[`RUNBOOK_AX3000T_RECOVERY.md`](../RUNBOOK_AX3000T_RECOVERY.md) 操作。
