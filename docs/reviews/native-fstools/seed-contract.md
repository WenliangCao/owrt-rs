# 可选联合验证：重置未决时不承诺种子持久化

[主报告](README.md) · [单独复现 fstools](reproduce.md) · [#41 固定版本](https://github.com/WenliangCao/owrt-rs/blob/dc20389317e3bf1a3e1c9842ee2be0d9aaf8b74a/docs/reviews/native-entropy/README.md)

这不是生产依赖，也不影响本分支的单独编译、测试或选择。#41 已单独测试过原版存储栈
以及仿造标记**存在**时的拒写。这里使用两个候选的实际 APK 和一次**真实、明确授权**的
虚拟机内出厂重置，验证两项变更组合时的行为。没有共享活动镜像或持久化数据。

1. 先完成本分支的主验证和 #41 `dc20389317e3bf1a3e1c9842ee2be0d9aaf8b74a`
   的独立构建。使用这两个固定的输出目录，不合并分支，不修改主验证候选。下述命令
   仍只在[相同的隔离 Linux 环境](reproduce.md)中运行，非硬件、无网络、无宿主挂载。
2. `REPORT` 对应本分支的验证报告，`ENTROPY_OUT` 对应 #41 验证器的 `--out`。
   [校验器](../../../tools/fstools/seed_contract.py) 钉住 #41 的全部四个 fallback APK
   及内核、模块、SDK 工具和原始根，按一个离线事务装入全新副本，组合前重建
   本分支的 `-r940`。不替换正在运行的入口，不在宿主执行任何目标程序。共享宿主
   时，单独用 `flock "$FSTOOLS_LOCK"` 包住本命令；这不是主验证里的嵌套锁。
3. 单次调用在匿名 `memfd` 里创建一张 64 MiB 来宾盘，连用三次并最终关闭丢弃；
   不落磁盘快照、不读取或输出种子、不保存串口日志。来宾只向串口输出预设断言标签，
   [脚本](../../../tools/fstools/guest-seed.sh) 本身只查路径、模式和选择状态。
   生成与加载由被测组件完成。

```sh
python3 -B tools/fstools/seed_contract.py "$REPORT/release" "$ENTROPY_OUT/packages/fallback"
```

|启动|观察|
|---|---|
|create|原版 80 和 #41 的 81 在 ROM 上注册，先挂载再调用种子 hook。全新上层 1→2，选择 native，真实 UCI 系统配置指向自定义路径。命令成功，默认及自定义文件为 root:root、0600、单链接、512 B，核实自定义文件落在 UBIFS 上层。|
|request|第二次从原始 ROM 进入，挂载后选择仍是 native，已保存文件仍在。配置改指不存在的路径，真实 `factoryreset -y` 在 `.fs_state` 仍为 2 时提交请求。旧数据仍在线，`/sbin/urandom_seed` 返回 1，新路径在联合根与上层都不存在，不能把“ready”误当“将持续保存”。|
|cleared|下次启动 80 在离线上层消费授权，81 运行后、S99 之前检查旧路径和待办消失；overlay 中的选择也随用户设置一起清除，恢复 ROM 的 **stock**，状态从 1 完成到 2。不能据此声称最后一次 81 选择了 native。|

这次三组断言为 `saved`、`refused`、`factory`，都通过。输入 fstools APK
SHA-256 `3d1db1edc8d01d426adfad46f70162aa1fab27f4dba08643c8f6f67dfbf2ab45`，
联合 SquashFS 10,607,264 B，SHA-256
`cf05113478f7a3af3c32b293bfeb44d5d0e31cba10a2df3de29d3d58344fc15e`。
这是包含两组回退的特定镜像，不计作二者各自的额外收益。相对共同基线增加 400,808 B；
单独 fstools +210,592 B，#41 初装为 stock 选择的双路径根为 10,396,492 B（+190,036 B），
加入本分支后实测边际成本却为 190,216 B，两份单独增量相加会低估 180 B。
不要拿 #41 已激活 native 的 10,396,512 B 混算。只验证当前三个使用点，
不证明熵质量、设备冷启动随机性、S99 的实际调度或真实闪存持久性。
