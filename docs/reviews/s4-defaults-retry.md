# 首次配置失败后初始化钩子消失

关联 #28、0035。建议暂留减少重建的改动，单独修复中间失败传播、提交后的读回与重试。问题在 v0.4.1（0779ba25）已存在，6254af6a 仍可复现，两版 S4 路径到 676fdd97 未再改变。未测试完整开机或真实无线。

Oracle 独立挂载、PID、网络命名空间中使用发布版 boot 的 uci_apply_defaults 函数、07-owrt-s4、rc.common 和合成无线配置。以计数替代 sync。各测发布版与候选脚本，分别配原版 25.12.6 C UCI、发布版和候选 release UCI。仅在临时根让无线配置不能被重命名，覆盖最后一次无线提交及后续全局提交，然后解除。预期配置完整或保留重试机会。实际钩子退出 0 被移除。四组 Rust CLI 全局提交打印 I/O error 却仍返回 0。再次运行默认值函数不修复。显式 configure 恢复三项。只阻止首次无线提交时，四组 Rust CLI 可被全局提交救回。另在中间 add_list 单次失败，六组都只落两项。

以下三列分别为 CLI、脚本、条件。H 为原 CLI，V 为发布版，M 为候选。末五列为首次无线提交返回码、剩余钩子数、首次、再次和显式修复后的受管项数。离线检查持续失败的恢复结果可运行 `awk '$3=="stuck" {print $1,$2,$5,$7,$8}' docs/reviews/s4-defaults-retry.md`。请只在一次性隔离根复现。

```text
H V transient 1 0 0 0 3
H V stuck 1 0 0 0 3
H V delta 0 0 2 2 3
H M transient 1 0 0 0 3
H M stuck 1 0 0 0 3
H M delta 0 0 2 2 3
M V transient 1 0 3 3 3
M V stuck 1 0 0 0 3
M V delta 0 0 2 2 3
M M transient 1 0 3 3 3
M M stuck 1 0 0 0 3
M M delta 0 0 2 2 3
V V transient 1 0 3 3 3
V V stuck 1 0 0 0 3
V V delta 0 0 2 2 3
V M transient 1 0 3 3 3
V M stuck 1 0 0 0 3
V M delta 0 0 2 2 3
```
