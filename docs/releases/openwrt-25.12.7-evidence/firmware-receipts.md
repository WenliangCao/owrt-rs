# 固件复现与晚期验收的两类证据

1. **只做完打包**：完整输入经过公开的 `make image VERSION=25.12.7`、正式包依赖/文件所有权与解包回读，但还没有证明两份固件字节相同、未通过新系统运行检查。名称含 `unqualified-source-image` 的文件始终属于这一类。
2. **干净 A/B + 运行验证**：两台独立的原生 ARM runner、不同 GitHub job ID，以相同完整 Git 对象、源码版本、显式 DNS PGO 摘要及构建 epoch，分别从空目录完成七个编译目标、用户态和组装。同源二进制、Linux 变更覆盖、完整包清单/所有权、ELF 依赖及最终 sysupgrade 应逐字节或逐项一致。匹配内核的正式 .7、整个历史根、完整新候选必须实际进入晚期服务并完成 IPC；随后测试 WAN 与真实 uhttpd/uclient 的正常 HTTPS。（正式密钥、真实设备和个人配置均不参与。）
3. **为什么有独立复验入口**：历史用户态会主动将 console_loglevel 降到 4；早期测试器没有发出能被 pstore 捕获的晚期收据，不能因为这种纯观测错误把完整组装丢弃，也不能将其当成通过。在两份不可变的完整产物都存在时，写入 `tools/release/firmware-acceptance/receipt`，一行五项：`A_run A_job B_run B_job full_source_SHA`。专用 CI 从 GitHub 复核仓库、同一分支、规定工作流、各自独立的 a/b job、每次公开入口必须成功，再下载两份精确的归档，检查 PGO 记录、程序/内核/包收据和实际全固件字节，并在新鲜 ARM runner 重跑三组匹配内核/根、通用根、WAN 和 HTTPS。任何生产源码/组装配方变化都拒绝复用旧固件；只有明确列出的测试/证据文件可以后续修改。不能用两份相同文件的复制件冒充两个 job。
4. **四成品对照**：独立全量构建精确旧 main（不是 v0.6.0 标签），待旧 main 和上述 A/B 都通过后，`tools/release/25.12.7/comparison-request` 才填 `candidate_verified_run previous_main_run full_source_SHA`。该任务检查两次 CI 的真实身份与成功状态，再从各个镜像重新解包，比较正常 UCI、ubus、DNS、zlib、WAN 和 HTTPS 用户入口。还会把**第四套完整升级前 main 的内核、模块与其自己的用户态**放到同一套隔离虚拟启动验收中，不能借用已发布 v0.6.0 的结果。没有输入时不造占位收据、不宣称已经完成。

5. **WAN 双栈覆盖范围**：IPv4 与 IPv6 验收分别要求生产客户端绑定真实租约，公开 ubus 接口发起续租，对端实际收到请求并答复，续租前已经连接的 TCP socket 续租后仍能交换同样的数据。IPv6 场景使用正常路由通告和有状态 IA_NA 地址；不把 A/AAAA DNS 成功当作 IPv6 连通，不据此宣称验证了 IA_PD、DS-Lite 或真实 ISP。
