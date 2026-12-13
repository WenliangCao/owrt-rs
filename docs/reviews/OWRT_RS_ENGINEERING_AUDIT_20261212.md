# owrt-rs 工程审计：从配置变更到实际生效

**2026-12-12 · [main / v0.4.1 同一源码](https://github.com/WenliangCao/owrt-rs/tree/0779ba252728b38761843698ed1c226c7aa588bb) · OpenWrt 25.12.6 · AX3000T AN8855**

**建议保留现有分进程架构。下一版先补“成功之后的证据”，再优化热循环。** 最需要解决的几类问题有共同点：内存里的路由仍显示已启用，但重新上线时可能没装回；RPC 返回成功，数据未必收齐；恢复了磁盘文件，正在生效的配置却可能没换回；两次候选构建相同，却不能据此认定标签镜像就是同一份。再多一次只看退出码的测试，也覆盖不了这些情况。

### 先处理哪些

| 顺序 | 判断及条件 | 最短验收路径 |
| --- | --- | --- |
| 1 · 先保网络状态 | [N29](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L4456-L4538)：同一接口实例下线再上线，静态路由记录与内核可能分离。另看 [N13](#n13)、[N25](#n25)、[O4](#o4)、[O8](#o8) 的前缀对齐、增量续租、池缩小与撤销。 | 不重建整个服务，逐阶段核对内核、ubus、文件和客户端收到的状态，再查下一次变化。 |
| 2 · 保住未提交和已提交的配置 | [C3](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/delta.rs#L279-L423) 的错误保留、[RC25](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/uciobj.rs#L1400-L1455) 的同名覆盖层与 [RC26](#rc26) 的空基底。[C4](#c4) 的并发覆盖是待验证风险。 | 本地替身模拟合法写中断、两个配置层和计时回滚；验当前有效值、草稿、恢复事件，不能只看返回值。 |
| 3 · 区分应答、交付与生效 | [B8](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L3352-L3372)、[UB1](#ub1) 的主体与终态，[F1](#f1) 的渲染与安装，[R3](#r3)–4 的设备设置与配置加载。 | 逐层定义允许空结果的方法，记录各阶段失败，最后读取实际结果。 |
| 4 · 复查常驻路径 | [D25](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L4912-L4914) 影响的是重载后的单次唤醒捷径，**不是关闭 DNS 缓存**；[D3](#d3)、[D16](#d16)、[D24](#d24)、[D26](#d26) 是不同等待条件与消费条件的偏差。 | 可控时钟与等待器下，验证每次唤醒能推进、重排或退出；再测重载前后稀疏流量与混合负载。 |
| 5 · 修验收再比较速度 | [UB6](#ub6) 的通知测量没有见证正常投递，[T23](#t23) 的排序目标与登记目标不同；[R9](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_check.rs#L715-L727) 重装夹具少一项，[R34](#r34) 两轮候选和标签的最终摘要不同。 | 先做动作完成、文件集合和最终摘要的正反对照；**不**因此否定无关项目的已有收益。 |

这不是漏洞清单或发布许可。独立的防御核验项（如 G9、N15、N43、RC13、RC30、D79）与上述功能验收并行，不能因默认路径通过而豁免。本公开报告只保留防护目标、边界及安全验证原则，不提供敏感细节。

### 如何阅读

- **[1 发布与证据](#release)**：R1–36，含候选、标签和训练资料对照。**[2 架构与投入顺序](#design)**：跨组件调用、算法、算子、硬件（HW4–7）与实验设计。**[3 系统组件](#system)**：C、F、H、L、N、O、P、G、RC、B、UB。**[4 dnsmasq](#dns)**：D1–96。**[5 测量与数据面](#bench)**、**[6 验证矩阵](#validation)**：T1–54、HW1–3、主机检查、原 CI 与证据缺口。**[7 逐文件清单](#ledger)**：按模块折叠，含每项行数、摘要、阅读状态和结论。
- **范围**：3,475 个文件逐件清点。全部 13 个组件目录、运行时、测试、示例、工具、配方、补丁等 **848 份 / 296,967 行**逐行阅读，另查外部冻结源与原版实现。其余文档、历史数据和图表按用途核实，范围见末节。没有声称通读所有第三方源码、附件或历史文字。只增加本报告，不改产品、配置或测试。
- **证据口径**：除明确标注实跑、复算、原 CI 或发布者设备记录外，“确认”指在固定源代码或工件中可直接查到的行为，**不是在用户设备复现**。事实后的“可能”只描述满足所列条件时的下游影响；依赖未观测调度、配置、权限、硬件或调用方的推断按风险处理。候选、比较次数、容量和推导不是实测收益。给出的测试建议均是下一步，不混进已执行结果。
- **严重程度**：高指可能影响网络、配置、交付、控制面持续可用性，或足以使关键验收与发布结论不成立；中指条件性差异、时序/资源代价和局部证据不足；低指边缘兼容、维护或小额冗余。历史、选配和旧安装链的等级仅在使用时适用。“高潜力”等是实验优先级，不是缺陷严重性；纯证据、正向核对和已覆盖项不评缺陷等级。每个编号可以含成对观察、反证及优化，不按编号数统计 bug。
- **定位**：仓库路径一律基于顶端提交，文件后数字为 1 起的闭区间；仅写 `:行号` 时承接同段所指文件，省略目录时以所在组件 `components/<组件>/src/` 为根，例外在各节注明。上游、设备记录、历史工具与现版路径分开。查编号可用下方分组导航或在 Markdown 源文件中搜索，如 `N29 ·`。对安全敏感个案，只记相关模块和防御目标，不公开可复现细节。

| 从这里进 | 按问题查 |
| --- | --- |
| 交付 | [本地与 CI](#r1) · [原生包和验收](#r9) · [训练、依赖和构建](#r15) · [初始化](#r20) · [旧包与手动入口](#r22) · [发布比对与 DNS 成绩](#r34) |
| 配置和应用 | [reload-config](#c1) · [uci](#c3) · [procd](#g1) · [netifd](#n1) · [odhcpd](#o1) · [fw4](#f1) |
| 进程与数据交换 | [httpd](#h1) · [ubus](#b1) · [ubusd](#ub1) · [rpcd](#rc1) · [logd](#l1) · [platform](#p1) |
| dnsmasq | [转发](#d1) · [缓存](#d10) · [重载](#d16) · [本地回答](#d18) · [主循环](#d24) · [脚本](#d33) · [hosts](#d37) · [接口](#d40) · [启动](#d44) · [TFTP](#d47) · [总线](#d52) · [平台](#d54) · [配置](#d57) · [DHCPv4](#d76) |
| 测量 | [实验顺序](#design) · [处理器与算子](#hw4) · [基准入口](#t1) · [DNS 探针](#t8) · [采集与分析](#t17) · [WED](#t23) · [内核与设备](#hw1) · [ubusd](#t33) · [执行边界](#validation) · [历史差分](#t36) · [逐件证据](#ledger) |

<a name="release"></a>

## 1. 版本、构建链和能复查到哪一层

- 审计树 `0779ba252728b38761843698ed1c226c7aa588bb`（Git tree `2f71b0ea25e4a5d2b65dfdc48b1ac3bc0faf2103`）。取证和交付前复核时，默认分支 `main` 与最新正式发布标签 [v0.4.1](https://github.com/WenliangCao/owrt-rs/releases/tag/v0.4.1) 指向同一提交。发布于 2026-12-06 15:59 UTC，附注标签对象 `5f8e6a08eb0ac8c21db44bca02b8101a639dbd89` 不是另一个代码版本。目标限定为 OpenWrt 25.12.6、Filogic、原厂引导的 AX3000T AN8855。[README.md:3–8](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/README.md#L3-L8) 仍称 v0.3.3 是当前 Latest；[docs/RELEASE.md:3–20](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/RELEASE.md#L3-L20) 是历史记录。**低，已证实**：入门页会将人引到旧产品。用单一当前版本索引，CI 比对原生包版本与说明，旧记录保留其时间点。
- 一共 3,475 个 Git 文件（3,374 个 100644、101 个 100755，无子模块或符号链接）；473 个 Rust 文件 251,645 行，其中组件 384 个 217,659 行、工具 87 个 33,775 行、文档内证据代码 2 个 211 行。13 个组件目录、14 个独立 crate 入口（多一个 dnsmasq/platform），并非 14 个替代程序；11 个实际交付程序见下。docs 与 reports 共 2,492 文件，检出包含 NUL 的五个文件都是 R84/R86 的 PNG 和 R92 的 PDF，不是可执行文件。旧恢复试验、原始结果、历史补丁、示例与模糊测试目标不按量产路径计。
- 对照点不是今天的 OpenWrt master。[镜像修订 981c978e](https://github.com/openwrt/openwrt/tree/981c978eff636fc7d81f0ed17b00e2a6317c949a) 和 [发布标签提交 64900e75](https://github.com/openwrt/openwrt/tree/64900e756efa667774214f9c6b17c113222e01f7) 的 `package/` 差异只有 `base-files/image-config.in` 的两行替换。核对了前者的配方，取回对应源码（含 libubox）；内核模块构建使用后者。见 [manifests/release-25.12.6.json:31–46](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/manifests/release-25.12.6.json#L31-L46)、[packaging/image/native-25.12.6.json:424–438](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/native-25.12.6.json#L424-L438)。dnsmasq 2.93 原包 SHA-256 `0c00d4e5c97c8306e5fb932b348b34269c9c29a0e7df0e8e82958b407092bc19` 校验通过，需结合 OpenWrt 的 100、200 补丁而不是把裸包当设备。
- **冻结提交不等于代码落后。** 此版 dnsmasq 取自 `ec224265325e0a8af81d5aa6f82cb2d35274b26c`；`git diff ec224265 0779ba25 -- components/` 为空。逐项重算当前树 233 个冻结输入的 SHA-256，233/233 与 [发布 DNS 清单](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/dnsmasq-build-manifest.json) 及配方相同；独立 frozen-v041 JSON 与 native 内嵌对象相同。PGO 摘要 `f6bacd47…`，1,318,080 B；链接位于旧输入标签下，但不能据此判定是旧 profile。spec 未选 `cargo: stock`，按决策 0020 用 fork；不是 v0.3.3 的历史组合。清单的 6 行 warning 分类为 SDK 元数据，未发现分类为编译器或未分类的项。
- [发布 manifest](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/manifest.json) 的 11 个 binary_sha256 与 [binary-sha256.txt](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/binary-sha256.txt) 以及 native spec 的 10+1 个 ELF 参考值一致。DNS 的 ELF 为 `5065a6420d1b16eb75aa83ab18c359fd9bde575996ba9f2c64be598f4177ade7`。发行 API 的 sysupgrade 摘要 `e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38`。这是**清单交叉验证**，不等于独立重建、解包或刷机；`flashed:false` 也是构建时字段，不能反驳之后的部署记录。SDK、ImageBuilder、stock、LuCI 翻译源、wpad、固件、训练画像与二进制附件不以“读过其源码”代替逐字节验收。

### 源码对照索引

以下固定到镜像包或 feed 引用的 Git 提交。对照范围是接口、相应实现、相关配置和补丁，**不是逐行审完这些第三方仓库**。文中 C 文件行号默认指该提交的原文件；明确说“补后”的除外。镜像层的 `package/…` 相对 [OpenWrt 981c978e](https://github.com/openwrt/openwrt/tree/981c978eff636fc7d81f0ed17b00e2a6317c949a)。LuCI 以 25.12.6 feed 为准；dnsmasq 的原包及两个补丁见 R20、D1、T11。另核了 [json-c 0.18 的配方](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/libs/libjson-c/Makefile#L9-L15) 与原包、BusyBox 1.37.0 和 musl 1.2.5 的相关路径。目标系统使用的完整编译开关、内核及设备状态必须另行验收。

| 源 | 精确提交 | 用于判别 |
| --- | --- | --- |
| [firewall4](https://github.com/openwrt/firewall4/tree/b6e5157527d361f99ad52eaa6da273cb0f2dfd59) | `b6e5157527d361f99ad52eaa6da273cb0f2dfd59` | F / root 下 shell、ucode、模板与用例；并非 C 守护进程 |
| [iwinfo](https://github.com/openwrt/iwinfo/tree/66bdd1a071895d91babc9b9228bb84626bbce226) | `66bdd1a071895d91babc9b9228bb84626bbce226` | RC / nl80211、工具函数、类型与 100-multi_radio 补丁 |
| [libnl-tiny](https://github.com/openwrt/libnl-tiny/tree/40493a655d8caa2ccf5206dde1e733abe2920432) | `40493a655d8caa2ccf5206dde1e733abe2920432` | RC、HW / 消息、属性与内存 |
| [libubox](https://github.com/openwrt/libubox/tree/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d) | `7dd127841e82eb1cfb61185da37dde7b9bd9ba6d` | B、G、RC / blob、JSON、摘要、事件与容器语义 |
| [luci](https://github.com/openwrt/luci/tree/75a306df84a020c57a631ef5b4c02ace56d93387) | `75a306df84a020c57a631ef5b4c02ace56d93387` | RC / ucode 与 C 模块、UI 的能力判断 |
| [mt76](https://github.com/openwrt/mt76/tree/39c960c3ada558b4c2e7915772483d3731573d09) | `39c960c3ada558b4c2e7915772483d3731573d09` | HW、R / 上游补丁集之后另核 900 与 910 |
| [netifd](https://github.com/openwrt/netifd/tree/cbb83a1857407a28a63dc09412a1f209195914ef) | `cbb83a1857407a28a63dc09412a1f209195914ef` | N / 配置、协议、设备、路由、事件、系统层；无线还比镜像下的 wifi-scripts |
| [odhcpd](https://github.com/openwrt/odhcpd/tree/5d7be43f8b9dec0eb47e245cfab81108bb131273) | `5d7be43f8b9dec0eb47e245cfab81108bb131273` | O / src 下 RA、DHCPv6、状态、ubus 与内核事件 |
| [procd](https://github.com/openwrt/procd/tree/58eb263d5abe03f8c1280bdfa65a3b052614215d) | `58eb263d5abe03f8c1280bdfa65a3b052614215d` | G、C / 服务、实例、触发、PID 1 及热插拔；reload_config 见镜像配方 |
| [rpcd](https://github.com/openwrt/rpcd/tree/d99f703e4035d03fbcfbada3cb697db346c2b984) | `d99f703e4035d03fbcfbada3cb697db346c2b984` | RC / 核心、会话、插件、配置、文件与执行 |
| [ubox](https://github.com/openwrt/ubox/tree/6f78fa496bf36c55864a41e353df7d13f04b1077) | `6f78fa496bf36c55864a41e353df7d13f04b1077` | L / log 下日志环、服务和客户端 |
| [ubus](https://github.com/openwrt/ubus/tree/24864e7840b3a02a9ef76284a373f6b2f00b8a9b) | `24864e7840b3a02a9ef76284a373f6b2f00b8a9b` | B、UB / libubus、ubusd、帧定义与代理 |
| [uci](https://github.com/openwrt/uci/tree/66127cd76c5d0bd46d5a90302cc6110f53a4e2f8) | `66127cd76c5d0bd46d5a90302cc6110f53a4e2f8` | C、N、O、RC / CLI、库、blob 转换与持久化 |
| [uclient](https://github.com/openwrt/uclient/tree/daad21fa2c17cae54d37149bf27bb3dd78e50a3f) | `daad21fa2c17cae54d37149bf27bb3dd78e50a3f` | T / 观察脚本所依赖的下载客户端语义 |
| [ucode](https://github.com/jow-/ucode/tree/85922056ef7abeace3cca3ab28bc1ac2d88e31b1) | `85922056ef7abeace3cca3ab28bc1ac2d88e31b1` | F、RC / 数值、注册与内置函数 |
| [uhttpd](https://github.com/openwrt/uhttpd/tree/373145f72c884c36a2b16f7f47e74ffae06bd754) | `373145f72c884c36a2b16f7f47e74ffae06bd754` | H / 客户端、文件、CGI、桥接与认证 |

<a name="r1"></a>

### R1 · 中 · 已证实：本地 ci-image 缺少模块生产者

[Makefile:87–92](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/Makefile#L87-L92) 宣称同 CI，但 `make -n ci-image` 只列出四步。对比 [.github/workflows/release-image.yml:109–117](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/.github/workflows/release-image.yml#L109-L117)，少了 tools/ci_build_mt76.sh。默认配方 :429–438 需要 mt76.ko，[tools/owrt-tools/src/native_image.rs:452–504](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_image.rs#L452-L504)、1149–1153 从 work/kmod 直接取文件并算摘要。**新目录没有生产者**，即使前几步全成功，prepare 也不能通过；旧目录若恰存已接受的同哈希文件会掩盖问题。并不指控 CI 出错。建议合并阶段编排，显式准备 jq、固定编译器及构建槽，增加空目录入口测试，要求 prepare 前存在本轮生成且摘要匹配的模块。

<a name="r2"></a>

### R2 · 中 · 已证实：公开校验表无法原样校验公开附件

[tools/owrt-tools/src/native_image.rs:1791–1822](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_image.rs#L1791-L1822) 给全部输出生成校验表；[.github/workflows/release-image.yml:158–177](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/.github/workflows/release-image.yml#L158-L177) 先校验完整 artifact，再只上传子集。实查 [SHA256SUMS](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/SHA256SUMS) 有 **53 条**，含未发布的 40 个 .log；除表本身的 13 个公开附件仅 7 个同时匹配名称与摘要，另 6 个 APK 名中的 `~` 在发布列表中为 `.`。13/13 都能按摘要对应，不是内容损坏的证据，但用户按发布名下载后直接运行 `sha256sum -c SHA256SUMS` 会失败。将 CI 全量表与发布表分开，生成后者前固定对外文件名；草稿发布回读，按对外原名在空目录完整验证，断言一一对应且没有忽略缺失项。

<a name="r3"></a>

### R3 · 高 · 已证实错误状态可被吞；无线中断时长未实测

[packaging/image/mt7981b/owrt-s4.init:65–107](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/mt7981b/owrt-s4.init#L65-L107)、143–199、207–218、249–255。on/off 先持久化再同步多处状态；切换 WED 时即使模块切换失败也会继续，Wi-Fi、firewall 和最后的 tune 返回值可被忽略，没有用最终读回决定退出码。隔离 shell 仅取 apply_live 函数，屏蔽所有设备操作，令模拟模块加载与 Wi-Fi 操作失败，令 flowtable 输出为目标值，**模拟加载确实失败但函数返回 0**。只证明错误丢失，不证明实机必然断网。手动/开机切换都可能把部分成功当完成。应先记录旧状态，只写变化项，限时读回模块、AP、flowtable，用明确的失败/回滚状态代替固定 sleep；对每个子操作做成功、失败、慢就绪的桩测试，校验返回码、有效值与恢复路径。部署前仍需离线恢复门，不能把本报告当作线上切换许可。

另有两个可独立修正的契约：:78–91 每次 enabled 同步都提交 firewall，并删后重加 EDCA 列表，**有可确认的命令开销，但不能直接等价为每次都擦写闪存**；离线比较连续两次 apply 的命令、实际写入字节和服务重载数。[docs/platform/mt7981b/RESEARCH_LOG_20261204-05.md:105](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/platform/mt7981b/RESEARCH_LOG_20261204-05.md#L105) 与 [optimization-opportunities.md:465–469](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/platform/mt7981b/optimization-opportunities.md#L465-L469) 记的是早期 enable/disable，当前脚本 :1–13 明确业务命令为 on/off，rc.common 的 enable/disable 管启动链接；应在历史说明顶部标明新旧区别并用桩测试锁住分发。

<a name="r4"></a>

### R4 · 中 · 已证实首次配置失败返回成功；降级需满足 jail 条件

[packaging/image/mt7981b/08-owrt-dnsmasq-resilience:3–10](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/mt7981b/08-owrt-dnsmasq-resilience#L3-L10) 只给第一个实例加挂载，add_list 失败仍 exit 0。用随树配置文件作存在性替身，模拟 UCI 读取成功、添加失败，返回 0。[OpenWrt boot:7–20](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/base-files/files/etc/init.d/boot#L7-L20) 会移除返回成功的 defaults 脚本。[packaging/openwrt/owrt-dnsmasq/files/dnsmasq.init:1264](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-dnsmasq/files/dnsmasq.init#L1264)、1280–1285 依赖额外挂载；若 jail 无其他路径能看到该文件且无环境覆盖，[components/dnsmasq/src/main.rs:969–991](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L969-L991)、dns/resilience.rs:152–169 会按禁用处理。结果可能是 DNS 能用但新容错未启用。不能由此推断已验收设备没开。让失败保留重试条件；定义单实例或多实例策略；在干净安装、保配置、第二实例、首次 UCI 失败再重启四组夹具里检查最终可见配置和实际模式，而非只测能否解析。

<a name="r5"></a>

### R5 · 中 · 流水线确实成功过；复用、模拟和并发不足以互证

下文无前缀的 .rs 相对 tools/owrt-tools/src/。[cargo_build.rs:17–40](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/cargo_build.rs#L17-L40)、51–67、73–148 收集真实编译器等身份，区分 stock/fork 主要靠版本串，部分复用依赖产物与平台库摘要。[core_manifest.rs:13–79](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/core_manifest.rs#L13-L79) 验成员与摘要数，重复校验名可被映射折叠；目标是声明，没有按 ELF 头实际比对。[tools/owrt-tools/tests/scripts.rs:247–375](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/tests/scripts.rs#L247-L375) 假 cargo 按预设布局吐纯文本，验证归档动作，不证明真实 fork 路径和 ABI。tools/ci_build_core.sh:38–58 的固定源槽跨轮同步，在常驻主机并发会互相影响；独占 CI runner 不必然触发。保留确定性路径，隔离挂载或锁住含清理、复制、读取的全轮，直接消费 compiler-artifact 的 executable，校验 ELF/解释器/架构与输入散列；用真 fork 一次冷、一次热、两轮并发和重复摘要负例核验，目标须仍可重现。util.rs:79–85 的 repo() 来自编译期目录，移用缓存工具时另核工作树指纹。

<a name="r6"></a>

### R6 · 中 · 工具的 timeout 没有覆盖全生命周期

[util.rs:938–994](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/util.rs#L938-L994) 在建立读线程和计时前同步写完整 stdin；写失败提前返回，未统一回收。直接子进程正常退出后 join 也不受原期限约束；超时时只处理直接子进程，继承管道的后代可使读者存活。[native_check.rs:193](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_check.rs#L193) 提供脚本，通常很小；[device.rs:125](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/device.rs#L125)、131、1017 和 bench/run_candidate.rs:232 不送输入，仍有后半段边界。:1076–1091 的小 cat/sleep 不证明大日志和继承描述符行为。按本轮自有的进程组做并发泵送、有界缓存、绝对期限和统一回收，外部设备会话另有独立终止/恢复确认，不因本机超时假定远端已停。用纯本地有限输出、提前结束和短时继承者验完成时间、内存、孤儿和退出状态。:882–916 的临时目录 keep 还可避免 clone 再 forget 导致原路径常驻，低优先。

<a name="r7"></a>

### R7 · 中 · 零个检查不等于零问题

[rust_check.rs:13–45](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/rust_check.rs#L13-L45)、68–78、110–141、157–260 的业务 unsafe 白名单式扫描没覆盖 odhcpd 的同类边界；lib 和 main 混有 netio/ABI，不应为规则一刀切，宜把需 unsafe 的适配器移到窄边，业务模块用编译器 forbid。依赖字符串识别 manifest、feature 和文档也会漂移，改消费 cargo metadata 和编译结果；不同配置的 examples 检查不宜直接删。:294–349、353–428 的 namespace 测试回退在读取失败或匹配为空时可零项成功，:655–682 未把空集合当失败；:454–461 host 查询还应绑定实际所用编译器。[warnings.rs:13–32](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/warnings.rs#L13-L32)、37–64、68–125 会跳过不存在的显式日志，目录扫描忽略读取失败且只看顶层 .log；:145–206 应补缺文件、空日志、零测试和预期角色未到场。构建先声明必需输入与 case ID 集，缺失/跳过单列，只有完整匹配才算通过。

<a name="r8"></a>

### R8 · 中 · 生成器对“识别不了”和“目标没有”未分型

[generate.rs:95–162](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/generate.rs#L95-L162) 依赖正则提取 ethtool 枚举/行，未识别行可能静默缺失，版本注释固定 25.12.5；:169–225、241–253、285–297 对 C 表达式、别名等不能视同预处理器的定义性判断。与 netifd 的 [system-linux.c:2833–2845](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/system-linux.c#L2833-L2845) 及 N9 联看。不要继续扩大正则语法；在固定 SDK 用同条件的预处理/编译探针导出定义性、数值、行序、别名及末尾项，输出源摘要与未识别数，有差异即停。测试两个 SDK 及表达式、别名、缺项的最小头；本次宿主头一致不等于目标 SDK 一致。

<a name="r9"></a>

### R9 · 高 · 本版 APK 重装夹具与待验集合确定不相等

[native_image.rs:1080–1088](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_image.rs#L1080-L1088)、1159–1176 将组件和模块原包都计入 stock_packages；[native_check.rs:22–41](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_check.rs#L22-L41)、715–727 只收九个原包及可选 odhcpd-ipv6only，默认仍用 25.12.5。**即便显式指向 25.12.6**，用 Python 对当前 spec 的组件 owner 与 v0.4.1 的 [manifest](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/manifest.json) 实算，前者 10，后者 11，差集恰为 `kmod-mt76-core`。:484–550 按后者逐一拼文件名、删 list 再验恢复。只用生成器产物，不能完成它要求的全套重装；不意味着真实镜像漏包。:519–524 和 :220–247 的重装后归属/身份也没有穷举模块、平台文件及链接。

把一份完整 owner→文件与模式映射供打包、正控、负控共用，按需区分使用原包与 unsigned/no-scripts 载荷。[native_image.rs:2053–2081](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_image.rs#L2053-L2081)、2239–2256 的历史测试未覆盖此组合；增加真正 25.12.6 集合相等、缺一模块、跳过任一原包、错误模式及重装前后内容/归属都检验。[native_check.rs:613–629](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_check.rs#L613-L629) 不给可选项会跳过镜像和 APK；[docs/RELEASE.md:271–273](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/RELEASE.md#L271-L273) 要求保存当前结果，所引 tools/native_boot_check.sh 本树也找不到。让“准备成功”“部分通过”“全套通过”产生不同状态，负控除返回失败还须断言具体失败原因，避免准备阶段失败误判为防护命中。

<a name="r10"></a>

### R10 · 中 · 模拟迁移、首次策略和恢复范围

[native_check.rs:259–377](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_check.rs#L259-L377) 的旧树、新树都从同一个 source 复制，模拟禁用状态，再单独运行 05 和 10；不是历史版→当前版实际首次启动，不能覆盖新增 06–08、完整 defaults 调度和后续重启。[packaging/image/05-owrt-native:6–18](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/05-owrt-native#L6-L18) 首次重新启用三项是文档声明策略（[docs/RELEASE.md:245–251](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/RELEASE.md#L245-L251)），并非确认缺陷，但不区分旧分层和用户主动禁用。明示首迁例外，保留 native-nine-v1 旧 marker，补原版、旧分层、上个 native、保留手动策略与 defaults 中断再启动矩阵。每次比较配置、服务及下一次启动实际状态。

[packaging/image/owrt-recover-c:10–50](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/owrt-recover-c#L10-L50)、60–77 有整套清单校验和全量准备，十三次逐个替换不是事务，文档 :265 已承认。恢复范围不包括模块、WED 调优、无线包替换等，不能当作整机 stock 回归。保证可重复恢复优先于大改：离线模拟每个替换边界中断后重入，检查同一代文件、临时文件、剩余空间和服务未被意外启动；可考虑进度标记与统一后验核对。**未**在实机或活动系统执行。

<a name="r11"></a>

### R11 · 中 · 文件核验方向与历史发布工具

[native_image.rs:190–317](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_image.rs#L190-L317) 的 FIT 拆分和 DTB 精确重建、:740–832 替换包成员相等和 :1485–1549 分组核验是优点。:1615–1663 却只从原树走向新树，不能排除未列的新增文件；替换二进制和恢复副本未像原树或部分平台文件那样统一核类型、模式和归属。:1667–1678 取首个镜像和所有 APK，独立 verify 未强制基数。用“原树减去替换项，再并入发布白名单”的双向集合和元数据表，测试新添普通文件、丢失可执行位、两个镜像及多余包；设备测试不应由硬编码 true 推断。:861–886 版本解析失败当 0、:909–968 接受没有 release_qualified 的旧格式，仅在显式旧 schema 保留兼容；新格式拒绝缺项。[pgo_wrappers.rs:47–194](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/pgo_wrappers.rs#L47-L194)、210–337 的编译计划与实际产物分开记账值得保留，但先写计划回执不证明构建成功，摘要读取失败也不应按两个 None 相等处理，消费方仍须核产物、工具和状态。

[native_release.rs:18–25](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_release.rs#L18-L25)、66–138、189–215 是 **Rust9 历史** 工具，不是本版 release-image。原表只核列出的条目，证据提交只解析不验证对应文件，输出部分验收声明固定；:360–383 的夹具从 11 项只删 dnsmasq，仍有 10 项却标 native-nine，:448–472 仍能期待成功。若保留应冻结历史精确集合、校验完整输入与证据归属、缺失不输出已验；否则明确封存，不拿它给本版背书。

<a name="r12"></a>

### R12 · 高 · 两条设备验收路径对“实例”的定义不同

[device.rs:227–375](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/device.rs#L227-L375)、383–398 按 supervisor 选主进程并双取样；部署的 :838–874、1170–1205 却先按全表同 ELF 数量等于受管实例数。[packaging/openwrt/owrt-dnsmasq/files/dnsmasq.init:1097–1099](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-dnsmasq/files/dnsmasq.init#L1097-L1099) 在有处理器或用户脚本时追加 dhcp-script，[components/dnsmasq/src/main.rs:1028–1044](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L1028-L1044)、1364–1367，helper/process.rs:138–155、544–605，经 platform/src/process_fork.rs:131–155、206–221、258–265 创建同 ELF 的常驻 helper。**能看到 helper 的环境里一个正常实例即可多一个同摘要进程**；短时解析 worker 和隔离副本也可能重叠。结果可能是主进程完全正常、观察器却持续拒绝，影响试用确认；不等于已在当前设备发生。合并为单一按父子关系和代次关联的身份快照，额外进程分型记录而不冒充主实例；保留同父多个主候选即拒绝。device/tests.rs:490–594 和 :830–860 应喂同一组主、helper、短命解析进程、独立副本、复用 PID。两次全表逐文件哈希成本不可当作业务开销；先按角色缩小再做二次身份确认，不缓存跨代结果。:35–38 硬编码 ujail 摘要见旧 25.12.5 executables.json:10921–10923，另一路从 gate 传入；改为按目标清单统一绑定，未证实两版本字节不同。

<a name="r13"></a>

### R13 · 高 · 试用确认和健康采样不是强连续性证明

[device.rs:580–588](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/device.rs#L580-L588) 只按地址认租约；:621–656 只验 AP 总数至少二，不能保证各 radio 各一。:407–473 的 A/AAAA 都用 IPv4 上 TCP 做 DNS，HTTPS 分族另发；不等价于 IPv6 DNS 传输或该次应答驱动了 HTTPS。:1285–1296 从 LuCI 容量视图推断完整挂载状态，[components/rpcd/src/luci.rs:1137–1161](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/luci.rs#L1137-L1161) 只列可取得统计且块数非零项；缺信息应为未知。按契约把“客户端本轮拿租约”“两频各一 AP”“分族 DNS 与独立 HTTPS”“完整身份核对”拆开，为两 AP 同频、旧租约、缺样、缺视图分别做离线假主机测试。

:1510–1613 的连续秒数是两次或多次成功观察跨越的时长，没有最大采样间隔，也没有在每个阻塞调用后复核总期限；[device/tests.rs:172–178](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/device/tests.rs#L172-L178)、303–314 的模拟时钟每查一次就跳 100 秒。[tools/native_trial_guard.sh:145–193](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/native_trial_guard.sh#L145-L193) 的确认标志、健康次数和超时原点分别推进，晚到的确认不一定已经被稳定状态接纳。还要分清外网暂不可达和设备自身故障。建议给每轮最大空白、最少采样数、观察器与守卫共同的有界状态转换，回执区分“请求确认、稳定接纳、交接待核”；保留交接不确定时禁止自动重复动作。仅靠虚拟时钟和假主机交错测试确认延迟、丢样、短时上游异常和守卫应答，不在真机注入。

<a name="r14"></a>

### R14 · 中 · 备份的失败原子性与内存

[device.rs:1707–1724](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/device.rs#L1707-L1724)、1764–1780、1839–1875、1899–1906、1955–2015 先读原压缩包又把全部成员读入，再复制回滚镜像、备份，重读完整产物；最终输出创建早于完整校验，旁车冲突发现很晚。中途失败可能留下同名未完成件且重试被拒。保留逐项类型/属主/内容比对和私有输出，先验证双输出槽，使用同目录独占临时件与最后提交的完成记录；成员摘要流式比对、路径无损表示或明确拒绝不支持的名称。设备端重新打包需对照解包后的成员多重集及元数据，尤其目录与子项同时入表。测试压缩包往返、写满、旁车已存在、目录+文件与符号链接。只在主机工具衡量峰值，不算进路由器常驻收益。

<a name="r15"></a>

### R15 · 中 · PGO 回执与独立打包的证据级别

- **正证。** [dnsmasq_ci.rs:444–478](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/dnsmasq_ci.rs#L444-L478)、541–625、651–691、948–1054 把发布 HEAD、冻结产品、提交时间、准备后文件、编译输出和最终 ELF 区分开。对照 [v0.4.1 构建清单](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/dnsmasq-build-manifest.json)，上述 233 个输入中 216 个在 components/；plan、wrapper、profile 的 SHA 字段和回执相等，effective 只有一个 profile-use 和一个缺函数告警开关，executable_reused/platform_reused 都是 false，link.map 有留存记录。清单声明 ELF 2,374,619 B、APK 1,342,819 B，对应 2,500,000/1,400,000 上限，余量 **125,381/57,181 B**，是独立包预算，不是整机可用闪存。:702–719 与决策 0020 的 stock 特例只用于声明它的冻结产品，不能把 v033 的 Cargo 结论套到 v041。
- **验证链仍可加强。** :360–439 验模式、适配器和输入，没硬性要求实际 flags 中“恰好存在”对应模式，:1914–1965 测试中没有该开关的假回执也被接受。[pgo_wrappers.rs:126–194](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/pgo_wrappers.rs#L126-L194) 真封装会添加，冻结 ELF 还有末端硬门，故这不是本版没用 PGO 的证据。复核 plan、wrapper 和精确 flags，分开“使用了”和“带来收益”。同一硬件比 plain/use 的冷启动、热路径与代码页，训练和留出负载分开；旧 profile 不能移用到改变符号的新二进制。
- :1296–1327、1408–1437 的 retained 与 [.github/workflows/dnsmasq-pgo-candidate.yml:94–111](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/.github/workflows/dnsmasq-pgo-candidate.yml#L94-L111) 上传集合不等：如 cargo-*.json*、runner-recipe 不在前者；扫描告警重复，保留失败还可能掩盖原错误。统一证据表，区分未生成与保存失败；覆盖日志采集失败和编译失败同时发生。独立 [dnsmasq_package.rs:150–232](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/dnsmasq_package.rs#L150-L232)、829–851 选入适配器却未穷举入 git status；:1015–1119、1201–1239 校最终 ELF 但缺少 CI 同等的编译产物回执核验和告警硬门。:499–544、1627–1659 核必须依赖的子集而输出固定表，测试允许额外依赖，脚本只验标题。区分 required/observed，全清单验证，异常中断用独立 SDK 或恢复日志；:418–459 的普通 Err 能回收，不等于进程意外终止也能。输入去重可保留 Vec 顺序另建索引，避免 :226 逐个寻址；几百个冷路径文件，先不重构。

<a name="r16"></a>

### R16 · 中 · 通过的补丁门和 ABI 门分别证明了什么

- [.github/workflows/mt76-wed-kmod.yml:4–9](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/.github/workflows/mt76-wed-kmod.yml#L4-L9)、28–34 虽对补丁目录触发，[tools/build_mt76_wed_kmod.sh:5–12](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/build_mt76_wed_kmod.sh#L5-L12)、28–52、69–83、109 验的是 **900 / mt7915e** 试验模块。引用 64900e75（与发布 981c978e 的 package/ 差异核到 base-files/image-config.in）；不直接断言所列 MT76_COMMIT，首个匹配 APK、构建目录 .ko 和版本模式选定的原包，仅比 vermagic、depends 不足以证明产品来源。[tools/check_mt76_wed_patch.sh:40–61](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/check_mt76_wed_patch.sh#L40-L61) 默认只做文本门，:83–96 切目录后再展开传入的上游路径，相对路径可能一个也没命中。先绝对化并校验补丁有序清单、数量、构建对象唯一性及准确身份。
- 真正的发布是 [packaging/image/native-25.12.6.json:424–438](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/native-25.12.6.json#L424-L438)、[.github/workflows/release-image.yml:113–117](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/.github/workflows/release-image.yml#L113-L117)、[tools/ci_build_mt76.sh:18–54](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/ci_build_mt76.sh#L18-L54)、64–81 的 **910 / mt76.ko**，有 SDK、版本与取已打包剥离模块的独立流程。PR 绿灯不证明这一条。此次独立在 [mt76 39c960c3](https://github.com/openwrt/mt76/tree/39c960c3ada558b4c2e7915772483d3731573d09) 应用 [目标 97 个上游补丁](https://github.com/openwrt/openwrt/tree/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/kernel/mt76/patches)，900 和 910 各自单独 git apply --check 都过；沿 910 展开阅读。没编译/加载。PR 矩阵应跟随 spec，两个产物独立校验，加入空目录、两包并存、路径为相对名的夹具。
- [tools/ci_build_core.sh:35](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/ci_build_core.sh#L35) 的目标 ABI 编译检查和 [tools/check_abi.sh:10–20](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/check_abi.sh#L10-L20) 有价值，未涵盖所有常量。[Makefile:42–66](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/Makefile#L42-L66)、.github/workflows/ci.yml:42–54 未把 netlink 和 rlimit 的独立门都纳入；给它们独立且显式的 CI job。tools/check_netlink_consts.sh:22–26、45–54 只识别部分源码形式且需运行本地二进制，生成管线应硬验预期集合非空、完整、各段返回值；可改用编译期断言。tools/check_rlimit_consts.sh:21–35 走编译路径，补目标矩阵。详细本次结果见验证记录。

<a name="r17"></a>

### R17 · 中 · 先造过渡镜像再取文件，额外故障面在构建期

[tools/ci_build_image.sh:98–110](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/ci_build_image.sh#L98-L110)、146–168、218–226、238、247–261、270–296、308–328：输入校验部分依赖同源下载的摘要，解包目录可复用；检查原 FIT 后就地替换，再跑有机会在原件校验止步。defconfig 错误、缺解包工具、通配符多匹配及包名到版本的折叠应显式判错。中间镜像使用滚动源、局部密钥和临时标记，不能把这些当成成品内容。**最终** [tools/ci_integrate_image.sh:28–57](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/ci_integrate_image.sh#L28-L57)、58–71 回到 stock 根文件系统和固定 APK、离线不跑脚本，再解包并验 FIT、CONTROL、fwtool。末端门有实际防护，不抵消中间源变化导致的提前失败。

保持独立可回滚的发布、精确文件身份和 SDK strip 语义。每次隔离工作目录，先固定 IB/SDK 元数据，再评估能否直接从六个成品 APK 取所需 ELF、独立准备 FIT，省掉完整中间镜像构造。需枚举被消费的其他元数据、脚本副作用与链接，保留独立安装测试；比较空缓存逐阶段耗时/下载量、失效重跑，以及两次最终镜像、包、清单逐字节一致。此项不会加快路由器运行。

<a name="r18"></a>

### R18 · 低 · 归档恢复设计不是发布备援证明

[archive/h1-physical-recovery/H1_3A_RECOVERY_DESIGN.md:3–16](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/archive/h1-physical-recovery/H1_3A_RECOVERY_DESIGN.md#L3-L16)、38–68 清楚限制在 25.12.5 的离线候选。本次从 [f0a60eee](https://github.com/openwrt/openwrt/tree/f0a60eee2fe051741c643ea6118718aae1ef17fb) 获取归档补丁引用的五份文件，逐个核原 blob，补丁 SHA-256 与声明一致，git apply --check 通过。对比 mtk_bmt.c:94–171、405–467 与 mtk_bmt_nmbm.c:1880–2010、2166–2279，归档补丁 :27–98、115–208 在只读模式拒绝重映射和修复；:210–269、recovery.config、六处覆盖脚本配合约束生成物与默认钩子。保留“不自动修复”的专用语义，不把此模式外推给正常运行。候选 FIT 不在仓内，归档记录不等于验证了启动或零写入。:89、125–128 的旧相对入口已失效；补固定树链接、旧 gate 的原提交和离线夹具即可，不要为本审计重开实机阶段。

<a name="r19"></a>

### R19 · 低 · 分包、工具和锁图应各归其位

17 对 Cargo.toml / Cargo.lock 逐项解析，顶层名称、版本、直接依赖名、本地 path 和所指版本匹配；外部按名称、版本、源去重共 79 组（77 名），组内 checksum 一致。多版本是 windows-sys 和 getrandom，不直接证明目标重复链接。并未独立复验所有 registry 内容。运行栈靠共享源码而非单一动态库：platform（rustix）为底；ubus、uci 分立；fw4、netifd、reload-config、rpcd、odhcpd 同用两者，odhcpd 又取 netifd 库；procd、logd、httpd、ubusd、dnsmasq 依赖 ubus，dnsmasq 另有平台子包；Rust 依赖不等于运行时所有的 IPC 关系。[components/httpd/Cargo.toml:15–18](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/Cargo.toml#L15-L18)、[Cargo.lock:98–109](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/Cargo.lock#L98-L109)、124–136 中 rustls 声明下限与落锁版分别为 0.23.46、0.23.47（ring 0.17.14）。[rpcd/Cargo.toml:7](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/Cargo.toml#L7) 仅说插件，遗漏核心职责。除工具与库，release 多为单 codegen-unit、LTO、abort、strip、O3，components/reload-config/Cargo.toml:20–25 用 s。实际以打包回执为准。保持分包可复现和分进程隔离；统一做锁图漂移门，按 link.map / ELF 分摊热点、共享源静态复制和未用段，勿从 feature 列表直接预测 ROM 或强推全工程动态化。

<a name="r20"></a>

### R20 · 中 · 继承自上游的 dnsmasq 启动行为也需要验收

packaging/openwrt/owrt-dnsmasq/files/ 与 [目标同目录](https://github.com/openwrt/openwrt/tree/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/services/dnsmasq/files) 逐一比对，10 个文件中 8 个相同。仅 dnsmasq.init 的二进制变更感知与套接字目录挂载、dnsmasq_acl.json 的发布名表有差异；两件 SHA-256 匹配 [native-25.12.6.json:91–105](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/native-25.12.6.json#L91-L105) 参考值。下面前两项既见于上游也见于本树，修复需显式记录契约而不是依样保留。

1. **确认选择逻辑与注释冲突。** [dnsmasq.init:995–1003](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-dnsmasq/files/dnsmasq.init#L995-L1003)、1336–1377 在节回调内读 disabled，但 [functions.sh:107–125](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/base-files/files/lib/functions.sh#L107-L125) 此时才开始读这一节；匿名优先的判断用的是 cfg 而非回调的 name。主机 ash 以固定 Shell 函数和两节 UCI 导出顺序隔离重放（替代网络加载与实际启动）：“alpha 禁用、beta 启用”仍选 alpha；“alpha、匿名”仍选 alpha，匿名在前的对照则选匿名。实际启动另检查禁用项，结果可能是活实例没有默认对象名，不是禁用服务会运行。R4 只给首节挂载更放大了多实例差异。加载完再按有效配置选默认与附加挂载，测试四种顺序、全禁用、按名重载与对象可见性。非默认实例还须单独界定支持范围。
2. **确认额外配置残留；热重载效果有条件。** :1171–1185 仅非空写 extraconfig.conf。主机桩在同一临时目录给正常 TTL 再置空，旧文件仍在。[components/dnsmasq/src/config/loader.rs:480–530](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/loader.rs#L480-L530) 下次完整载入仍会读它；只改此字段时，:1266–1268、1380–1383 所列文件可能未变，[procd/src/instance.rs:259–270](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/instance.rs#L259-L270)、704–716 → [components/procd/src/main.rs:1726–1746](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L1726-L1746) 不一定重启，dnsmasq/src/main.rs:3536–3577 的信号重载是数据文件路径，并非从头解释全部选项。保留用户手写文件，给脚本所有的内容独立可识别的生成位置，按需原子替换/清空，将有效内容变化纳入重启判定。按非空 A→B→空、同值、独立/共享目录、无关文件、重载与重启分别对照 TTL、PID、生成物和事件。
3. **确认额外读取，修法只改实现。** :1268 多加 $PROG 是为了可执行文件变化时正确重启，不能简单移除。结合 G10，每次重新解析这一 file 列表，除配置外，当前版本仅 DNS 二进制就读入 **2,374,619 B** 并由进程管理器同步摘要。换现有 8 KiB reader 仅就该输入缓冲的量级约缩小 290 倍，不是 RSS 或耗时测量，整文件摘要工作仍在。用本机同类控制器负载测堆高水位和连续多接口更新的 IPC p95，额外对照同内容换 inode、内容变化和不可读恢复。先做固定空间，再决定有没有必要改调度。

<a name="r21"></a>

### R21 · 低 · 首次迁移的成功条件

[packaging/image/05-owrt-native:6–18](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/05-owrt-native#L6-L18)、[06-owrt-log-settings:4–22](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/06-owrt-log-settings#L4-L22) 和 [tools/owrt-tools/src/native_image.rs:1195–1206](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_image.rs#L1195-L1206)。布局标志是迁移代次，不应拿 native-nine-v1 当交付程序数。日志首次运行把缺省或旧值迁往 2048 / 4，并用 keep 保留标志。隔离重放 OpenWrt boot 的子 Shell 条件语境：模拟服务 enable、system 节读取、commit 分别失败时确会返回失败且不写标志；但可选 log_size 读取失败被当缺失，随后写入且设完成标志。只有真实值存在且读取暂时失败又能成功提交时才会误改，未证明发生率。可一次读完整节并区分不存在与 I/O 错误；测已迁移、新装、用户手动同旧值、重复启动、服务故意停用与瞬时失败。首次迁移语义见 R10。

<a name="r22"></a>

### R22 · 高（仅旧分层安装）· 手动切换不等于原生镜像

以下路径以 packaging/openwrt/ 为根。发布虽复用部分 ELF，最终 native 保留原服务脚本（DNS 除外）；不要把这些包装器的缺陷无条件归到刷入的 v0.4.1。

- **已证实。** [owrt-logd/files/owrt-logd-switch:27–39](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-logd/files/owrt-logd-switch#L27-L39) 与 [owrt-logd.init:13–40](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-logd/files/owrt-logd.init#L13-L40) 停原整项 log 却只重建 logd，不重建 [原 log.init:44–116](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/system/ubox/files/log.init#L44-L116) 按配置启动的文件、远程读者与挂载触发器。[docs/contracts/logd.md:36–39](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/logd.md#L36-L39) 说“由原 logread 实例承担，不变”，在有这些配置的分层模式下并不成立。复用同一服务定义并仅换程序，或对超范围设置明确拒绝；比较生成的服务清单、读者存活和普通日志端到端。
- **已证实。** [owrt-httpd/files/owrt-httpd.init:25–82](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-httpd/files/owrt-httpd.init#L25-L82) 与 [原 uhttpd.init](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/services/uhttpd/files/uhttpd.init) 的命令生成、索引、别名、证书准备及部分策略不等价，不能只看 Rust 已支持哪些参数。切换前拒绝任何不能完整表达的有效配置，验证原生与分层策略等价后才能放行。[owrt-httpd-switch:17–29](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-httpd/files/owrt-httpd-switch#L17-L29) 注释说首端口，桩给 8080、8081 实得 8081；只验一个 HTTP 回环 URL 不涵盖 HTTPS-only、无该文件、多个监听或特定绑定。改按实际地址族、监听集和应用响应确认，别把进程存在当健康。
- **已证实。** [owrt-rpcd/files/owrt-rpcd-switch:24–44](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-rpcd/files/owrt-rpcd-switch#L24-L44)、53–90、105–114，“并非全部存在”被当作“全部消失”；桩中两个对象只剩一个仍立即成功。回退的等待结果会被忽略；运行 enable 会撤销原启动项，boot-enable off 只删标志，[owrt-rpcd.init:13–24](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-rpcd/files/owrt-rpcd.init#L13-L24) 还看易失标志。[docs/RUNBOOK_AX3000T_RECOVERY.md:109](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/RUNBOOK_AX3000T_RECOVERY.md#L109) 已提示部分风险。把运行与下次启动的状态分别提交，按对象逐一核对，区分总线不可用、未找到和确认卸载，补中途停止、部分注册、重复调用、断点重入夹具。
- [owrt-switch/Makefile:15–22](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-switch/Makefile#L15-L22) 仍说五件，[files/owrt-switch:8](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-switch/files/owrt-switch#L8)、25–63 实为六件。两个子检查均返回 1 的桩实见两行 error 而汇总返回 0；启用遇错继续。[owrt-httpd-switch:40–49](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-httpd/files/owrt-httpd-switch#L40-L49) 和 owrt-logd-switch:29–39 中 stop/start 自身返回失败时，set -e 还可能在补救分支前退出。记录本轮改动与原状态，失败时只逆序补偿本轮项，按约定区分未启用（3）、错误和未知。原已在用的服务不能因回退被一并停用。以上三种桩均只执行抽出的纯选择/等待/汇总逻辑，不做实际切换。

<a name="r23"></a>

### R23 · 高（旧工具、自选）· “独立 socket”不等于独立运行环境

owrt-ubusd/files/owrt-ubusd-verify 的服务提供者检查仍涉及正常服务的状态生命周期；换 socket 并不隔离挂起配置，普通启动的清理副作用可能影响其他会话。已有另一个校验进程时也不能把它纳入本轮清理；PID 存在和套接字目录项不是所有权证明。**只做静态核查，未运行。** 用纯模拟 provider 或完全独立的临时根、运行目录和假配置；确认每轮唯一所有权、限时就绪、失败回收、开始前后外部哨兵不变。不要以活动设备验证。相邻 [owrt-ubusd-boot-switch:28–45](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-ubusd/files/owrt-ubusd-boot-switch#L28-L45)、58–73 对 ROM 和 candidate 的身份假设仅适用旧 stock + overlay；native 的只读层可能本就是候选。保留覆盖层恢复语义，但先逐一核实旧、新和预期只读层的身份、模式、可用空间，未知状态拒绝。不是 11 组件恢复入口。

<a name="r24"></a>

### R24 · 中 · 复用路径和旧门的维护代价

- owrt-{fw4,httpd,logd,reload-config,rpcd,ubusd,uci}/Makefile 重复临时根、编译、安装逻辑。例 [packaging/openwrt/owrt-fw4/Makefile:55–78](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-fw4/Makefile#L55-L78)、[packaging/openwrt/owrt-rpcd/Makefile:57–82](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-rpcd/Makefile#L57-L82)、[tools/ci_build_core.sh:39–59](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/ci_build_core.sh#L39-L59) 追求稳定路径有理由，但同一主机不同工作目录构建同名包会共享槽，存在相互清理、覆盖交付的窗口，影响可重复性。保留进程内固定规范路径，在独立构建环境中显式隔离，或加覆盖准备到取产物整个区间的互斥。共用宏只抽一致部分；验证两次并行、同名异版、冷/热编译的文件清单、符号与 ELF 身份。tools/r92_apk_upgrade_selftest.sh:21–27、53–76 刻意不运行脚本，证明的是替换和旧进程保持，不是这些 postinst/prerm 的生效行为。
- owrt-{fw4,reload-config,uci}/files/ 下切换器应在撤销前先证明是自身覆盖，再校验原件，不能仅按挂载点存在做决定。[owrt-uci-switch:36–63](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-uci/files/owrt-uci-switch#L36-L63) 的目录列表摘要不能证明内容不变；同长改写、不可读和正常并发都需专门区分。和 [owrt-fw4-switch:36–51](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-fw4/files/owrt-fw4-switch#L36-L51) 一起用独占临时区、简要差异摘要、全路径清理，避免打印配置到公共日志；分别验证独立 gate 与 enable 内调用的非零码、内容一致和命令失败，保持“确认为原件才切换”的契约。

<a name="r25"></a>

### R25 · 高（仅手工试验链）· 条件失败并不都阻止下一阶段

- tools/offload_trial_guard.sh 的预检、确认和恢复完成判定，tools/offload_runtime_guard.sh 与 tools/odhcpd_trial.sh 的部分前置条件依赖隐式 Shell 退出。主机 BusyBox 1.37.0 只做常量布尔语义对照：一组“都需成立”的条件中，先失败与最后失败并不等价，存在检查未通过仍执行下一条的语义。最值得先核的是**恢复记录是否必然代表原件已验证**。没有运行任一真实守卫。把每个必要条件写成明确的失败返回，状态持久化前重核每个前提，不把外部确认的文案当设备观察。以纯函数状态机为基线，逐项置未知、模拟过期/重入/锁忙和改变发生在首个与末个条件，断言不前移、不误记。
- [tools/odhcpd_trial.sh:59–90](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/odhcpd_trial.sh#L59-L90)、155–199、225–274 有 PID+启动时刻和有限回退，确认后仍恢复原服务是设计，不是部署；守卫成功退出与结果分开，未确认、候选丢失等也可能成功**恢复**。上层应只在最终状态和原件/配置核对同时符合时判试验通过。恢复前厘清当前占有状态，再动服务；重试边界保留。[tools/offload_runtime_guard.sh:62–99](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/offload_runtime_guard.sh#L62-L99)、140–170 恢复会覆盖配置，应能区分本轮与并行用户更改，独占事务或遇漂移停止并保全两份现场。工具使用者还须区分流表声明和实际双向命中（T24）。
- [tools/mt7915_kmod_trial_guard.sh:40–80](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/mt7915_kmod_trial_guard.sh#L40-L80)、94–124、126–188、219–235 是旧试验模块，不是 R16 的发布门。部分准备与实际操作分开，步骤本身无统一墙钟上界；确认与回退同时到达要有明确优先级，原装恢复意图与真正读回也要分开。任何外部操作前用独立监督、所有权和不可重入阶段记录；合成时间轴模拟超时、子进程无响应、同时请求和上轮遗留，不能只覆盖“最后进程还在”。禁止因回执不明自动重复不可逆动作。

<a name="r26"></a>

### R26 · 高（另行显式运行的调优器）· 回退不还原原状态

[tools/mt7981b/deploy-datapath-combo.sh:91–145](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/mt7981b/deploy-datapath-combo.sh#L91-L145)、182–215、238–253、280–399，[rollback-datapath-combo.sh:63–76](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/mt7981b/rollback-datapath-combo.sh#L63-L76)、82–145。预检能记录现值，停止却以固定预设还原；未保存同名脚本、工具、保持项和初始启用态。安装分段，只有部分失败进入即时回退，中途退出不是事务。自动识别、强制接口、热插拔及回退的接口过滤条件不一致，不能无条件承诺不动非目标频段。等待一段时间再查一次不证明恰好跨过续租；按内核日志行数既可能因无关变化误报，也可能漏掉环形替换。回退计划说要零增量，末段主要打印，工具已不在还可能记为未查。

统一目标选择与状态格式，变更前保存精确可恢复快照及归属，独立本地看守交接，恢复后先读回再清理；对照真实事件计数而非等待秒数。主机只跑离线 dry-run：两种渲染模式和回退均退出 0，两套生成的 init/hotplug 都过 sh -n；没有远程连接。下一步用假目录、假命令与虚拟时钟检验预有脚本、原本关 GRO、晚到 AP、无 IRQ、空集合、不同频段、同名工具和每个安装边界中断。

<a name="r27"></a>

### R27 · 高（归档脚本）· 旧环境断言不能充当清理所有权

[tools/h1_4_shadow_device.sh:19–72](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/h1_4_shadow_device.sh#L19-L72)、97–116、140–176 与 [h1_5_disabled_install_device.sh:53–104](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/h1_5_disabled_install_device.sh#L53-L104)、118–170、180–218 绑定旧哈希、旧包与旧接口；清理早于身份检查注册，部分动作依据“已存在”而不是“由本轮创建”。预检失败也可能尝试更动既有状态。后者应先完整证明基线与所有权，再逐步登记已完成动作；前者的假 CLI 路径不再能代表 [components/reload-config/src/engine.rs:275–346](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/reload-config/src/engine.rs#L275-L346) 的直接 IPC。旧脚本应明确封存，不以当前二进制重跑。final_window_device.sh:1–7、25–36 还记五件和旧版；日志管线最后阶段的状态不等于包管理器状态。用只记录调用的假命令模拟原有目录、原有包、预检失败、过滤器成功但生产者失败，断言不回退他人内容。

<a name="r28"></a>

### R28 · 高（旧分层实验）· 复原与确认的状态机有断点

- [tools/p33_switch.sh:31–56](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/p33_switch.sh#L31-L56)、[p5_switch.sh:26–51](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/p5_switch.sh#L26-L51)、[p6_switch.sh:4–15](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/p6_switch.sh#L4-L15)、33–47、66–99、105–126 假定原始 ROM，识别输出不是 ELF 证明。p6 描述 480s，实际 900s 从 S99 启动起算，不保早期失败；竞争单次重命名是好设计，但磁盘内容一致不意味着重启并实际运行过，恢复中断后的状态也不全能续上。p6_switch_selftest.sh:9–36、43–91 的假重启与卡住诊断有价值，没证实新启动身份。
- [tools/r84_stack_switch.sh:20–58](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r84_stack_switch.sh#L20-L58)、99–139、141–190 对九件套增加了启动代际、进程哈希和过期定时器校验，仍是文件级原子而非跨文件事务，恢复中断和手动切换并发未全覆盖；固定服务启用集合也不一定等于原用户配置。[r84_switch_selftest.sh:25–79](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r84_switch_selftest.sh#L25-L79) 禁用了包脚本，证明的是脚本不运行时能否准备和撤销，并非普通安装无副作用。
- [tools/power_guard.sh:20–55](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/power_guard.sh#L20-L55)、57–104 只管九个路径，以单程序身份代表整套，部分回退后下次可能不再继续；外部探测连续不通不一定是本地软件故障。[power_guard_selftest.sh:63–127](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/power_guard_selftest.sh#L63-L127) 是合成健康状态与整步转换。按版本封存这批入口；有效模式需绑定原件、目标与实际进程，记录可恢复的分阶段清单、上一轮归属及冲突处理。用纯文件/时钟模型遍历每个持久化边界、混合状态、过期确认和外部不可达；真实断电恢复须另行具备离线恢复条件。以上没有执行任何切换或重启。

<a name="r29"></a>

### R29 · 高（历史手动入口）· “只读”须由副作用证明

tools/r17_go_live_device.sh 与 r20_go_live_device.sh 把一组可能改变状态的调用描述成只读。后者有一项预设“无待用文件”，而对应 C/Rust 服务都会实际执行清理；如果另有待办工作，就可能破坏它。未运行。两者不宜再用于现有设备；将有副作用的验证移到一次性假根，无操作的状态采集只在批准后进行，改为按方法白名单声明读写和脱敏范围，测试存在别的会话和已暂存内容时不变。正则抹除测量值时也别掩盖能力位或退出码差异（[tools/r20_go_live_device.sh:18–25](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r20_go_live_device.sh#L18-L25)）。

r05、r09、r09b、r13–17、r20 的 *_go_live_device.sh 都是旧包与固定初始状态下的观察脚本。以 [tools/r05_go_live_device.sh:40–73](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r05_go_live_device.sh#L40-L73)、[tools/r16_go_live_device.sh:41–64](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r16_go_live_device.sh#L41-L64)、74–78 为例，部分安装、内容不符或运行切换失败只打印，后面仍有操作；双包变更也不等价于完整逆变换。[r14_http_probe.sh:4–18](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r14_http_probe.sh#L4-L18) 无逐条断言，不能证明证书身份。r23_reboot_gate.sh:13–30、35–50 又可能拿到管线末端状态；“前后相同”与“两边采集都成功且确实重启”不同。保留历史出处并明确非现行入口；将观察、变更、判定三类命令分离，按实际返回码和不可重复的启动身份决定是否继续，假命令测试空输出、双边失败、单项变化与状态未变。

<a name="r30"></a>

### R30 · 高（旧九件套，非本次发布）· 恢复、试验、冷切换之间的相互作用

[tools/restore_all_stock.sh:15–18](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/restore_all_stock.sh#L15-L18)、38–86、90–176、195–242 明确 25.12.5，核九份只读层哈希、备份、启动项、进程和外网；其中 fw4/reload_config 是脚本入口而不是 C ELF。备份可解压不等于状态可精确还原，单一路径可达不等于控制面全健康。它查 P6、R84 状态，不含 [tools/stack_trial_guard.sh:11–25](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/stack_trial_guard.sh#L11-L25)、29–70 的独立租约，后者和 R84 各有时间与竞争范围，单看任一不能推出全局互斥。重启会从头开始睡眠，且试验自测 :30–57 有 T48 类隐式 Shell 条件。保留明确版本限制；将所有授权窗口、原件身份、剩余时间策略、断点重入与排他状态纳入同一账本，假根验证分阶段失败、重启、旧定时器及两种守卫交错。不得将此作为 native 镜像的恢复证明。

[tools/release.sh:19–56](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/release.sh#L19-L56)、78–94 默认拒绝是对的。按七包旧配方拷入即可用的假设依赖提供的包列表真正选择它们；清单若不选而又固定改变服务启用态就不是预期镜像。应冻结为独立历史工具，使用离线版本化输入、全新 SDK 目录和安装后服务清单断言，取消隐式读取设备。不要混用 [tools/ci_build_image.sh:1–31](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/ci_build_image.sh#L1-L31) 的旧注释与其后真正的 native 分支。

<a name="r31"></a>

### R31 · 中 · “工具链正确”与“可追溯的编译动作”是两件事

[tools/install_cargo.sh:9–20](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/install_cargo.sh#L9-L20) 确实固定下载摘要和 fork 版本标记，host CI 日志与预期标记相符。[tools/toolchain_identity.sh:40–81](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/toolchain_identity.sh#L40-L81)、90–106 对 fork 主要看品牌，编译器命令由字符串推导，详细版本管线不单查生产者状态。[Cargo 配置搜索](https://doc.rust-lang.org/cargo/reference/config.html#hierarchical-structure)从调用目录开始，脚本扫描却从仓库根开始，正则也不是完整 TOML 解析。[tools/cargo.sh:12–18](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/cargo.sh#L12-L18) 在 RUSTC 未设时会主动选择 rustup 路径，但这不是所有工具的共同入口。不能据此指称实际发布用错编译器。固定执行文件摘要、完整版本、目标、调用目录、配置摘要与最终 compiler-artifact；独立清洁环境按实际构建角色验，非标准运行明确分层。

[tools/toolchain_negative_test.sh:21–59](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/toolchain_negative_test.sh#L21-L59) 在该轮 [host 日志](https://github.com/WenliangCao/owrt-rs/actions/runs/47666876817/job/146136762469) 的确跳过第二套 rustc 和 Cargo，末尾仍“all as expected”；:60–70 更会临时改动受跟踪的 pin，中断只清临时目录而不能保证还原，并行也可能污染。未在本树运行。改在独立只用副本的夹具中测同名不同版、搜索目录、完整详情不可用与并行；报告 skip 原因和覆盖矩阵，正式门强制需要的反例。

<a name="r32"></a>

### R32 · 高（手动 WAN6 观察）· 恢复成功与实验成立分开判

[tools/wan6_observation_guard.sh:29–46](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/wan6_observation_guard.sh#L29-L46)、49–80、96–118 有启动身份、配置核对、有限次数和只做局部恢复的好设计。预检不要求已获委派前缀，恢复却要求；原本合法无前缀时可能误判。反向地，未证明曾发生所需的状态转移，末态正常不能证明观察窗口存在。硬期限检查不预留整条后续调用链预算，锁取得、状态持久化和清理并非一个事务。以原始能力和前后事件定义独立的前提、实验和恢复判据，按剩余单调时间约束每个操作；用合成回放覆盖原无前缀、未实际转移、最后一轮响应迟到、重入和退出中断。未运行。

<a name="r33"></a>

### R33 · 高（可选 WARP 工具，不是默认发布服务）· 接口存在不是备用路径就绪

[tools/warp-failover/warp-failover:20–46](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/warp-failover/warp-failover#L20-L46)、63–90。仅抽选择逻辑，路径中无外部程序，以函数桩模拟设备已创建但配置失败：第一次返回 1，第二次返回 0，配置只尝试一次；规则变更桩失败仍记录已切换且返回 0。这个结果只说明编排把部分完成认作成功，不说明某台设备已断线。安装与停止还缺逐项所有权、原状态和完整恢复保证（同目录 install.sh、warp-failover.init）。建议将已存在、已配置、可达、已接管分开，安装前完成可恢复准备；按归属和读回结果变更，发生冲突时停止。用假命令与时钟测试部分完成、旧状态、可达性漂移、停止与启动交错。不要以活动网络试错。

中等优先：:49–61、73–90 说数 TCP 握手，实际是四个下载进程、子 Shell、临时文件与统计，等待最慢者后再睡眠。固定 [uclient-fetch.c:196–212](https://github.com/openwrt/uclient/blob/daad21fa2c17cae54d37149bf27bb3dd78e50a3f/uclient-fetch.c#L196-L212)、:276–280、285–317、471–491、511–534、930–944 可跟随跳转、受代理影响、按正文完成/证书等返回；[uclient-http.c:886–889](https://github.com/openwrt/uclient/blob/daad21fa2c17cae54d37149bf27bb3dd78e50a3f/uclient-http.c#L886-L889)、:1265–1273 还按进度重置计时，不是整轮三秒。保留“本机原生出口与转发策略分离、连续好坏轮滞回”；先决定要测 TCP、HTTP 还是应用可用性，变更语义需另批。若契约允许，可用单进程并发、每目标和整轮截止、明确出口与有效见证，消掉每轮进程/目录开销；代价是常驻内存和调度逻辑。虚拟时间回放慢响应、跳转、真实中断和恢复，量目标常驻 PSS、唤醒、进程数、每轮耗时、误判率及切换延迟，低频场景未必值得重写。

<a name="r34"></a>

### R34 · 高（发布证据）· 两个候选一致，不等于与用户下载的镜像一致

在 [候选 A](https://github.com/WenliangCao/owrt-rs/actions/runs/47657298281)、[候选 B](https://github.com/WenliangCao/owrt-rs/actions/runs/47657309965) 及 [标签构建](https://github.com/WenliangCao/owrt-rs/actions/runs/47666886499) 分别校验归档 ZIP 摘要，只读其中三份 JSON、二进制摘要表和总校验表。**以下是这些表对成品的记录，不是解包固件重新验算。** 标签归档的这五份材料逐字节对应公开附件。参考 [.github/workflows/release-image.yml:78–82](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/.github/workflows/release-image.yml#L78-L82)、113–128；前面日志里先看到的 sysupgrade 是**过渡镜像**，不计入比较。

| 项目（提交 ID 或 SHA-256 前 12 位） | 候选 A | 候选 B | v0.4.1 标签 |
|---|---|---|---|
| 源提交 | aa5163a2e9be | aa5163a2e9be | 0779ba252728 |
| 最终 sysupgrade | 36e8db3bf65e | 36e8db3bf65e | e2d6dc818809 |
| owrt-control-plane APK | aad964fdca8c | aad964fdca8c | 1e81a4e3d0e4 |
| manifest.json | 8fba6e147f67 | 8fba6e147f67 | 9097f1ce7620 |
| binary-sha256.txt | 6d28c5d6235c | 6d28c5d6235c | 6d28c5d6235c |
| build-inputs.json | 76d20d132b90 | e002d0f26414 | 32df78fe598b |
| **中间** dnsmasq APK（未单独发布） | b0b642e2bd23 | f0f9c0afd30f | f0f9c0afd30f |

- [docs/releases/v0.4.1.md:55](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/releases/v0.4.1.md#L55) 的两轮一致，限定为同 SHA 两次候选的最终镜像、八个 APK、主清单时成立。两候选的 build-inputs.json 不同，差在过渡镜像、关联清单摘要、DNS 独立中间 APK 的摘要与大小（1,342,825 / 1,342,819 B）；同一 DNS ELF 并不保证中间 APK 字节一样。要求中间包也可重复时再比成员元数据、排序、压缩和签名，不能猜是哪一项。
- [候选到标签](https://github.com/WenliangCao/owrt-rs/compare/aa5163a2e9bef7ba01077238625384af31da01d0...0779ba252728b38761843698ed1c226c7aa588bb) 只改发布说明。两个主清单结构化差异恰为源提交、整镜像、主包与四个翻译包的 SHA，镜像均 14,571,808 B。[tools/owrt-tools/src/native_image.rs:1219–1231](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/native_image.rs#L1219-L1231)、1319–1327 按提交时间戳写主包和翻译树；[tools/ci_integrate_image.sh:44–55](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/ci_integrate_image.sh#L44-L55) 也用 HEAD 时间。机制可解释差异，未证明仅有时间戳差异。**既不能说正式版的程序变了，也不能把任一候选的整机验收无条件授予标签镜像**。没有公开的、可独立绑定那 20 分钟观察至某一镜像摘要的回执，本次不推断实际刷了哪版。
- 最好在最后一次文档修改之后冻结提交，重复构建同一提交，锁住最终交付集合与摘要，发布已通过并核定的同一份产物。若必须重做外层包装，区分载荷等价与字节一致，列出所有差异并按最终摘要绑定验收；公开两次构建 ID 与不含设备身份的比对表，完整日志留在内部。用仅改文档的提交验证门不会把新包视作旧包，也不会把 ZIP 日志差异误报成产品差异。

<a name="r35"></a>

### R35 · PGO 来历核验与复现边界

- 比对 [v0.4.0 manifest](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.0/manifest.json) 与本版：11 项中只变 dnsmasq-rs（b2192268… → 5065a642…），内核模块替换表与 stock 包表相同。平台表 10 → 12，增加 DNS 配置与 defaults，另改升级保留项。不是“镜像里只有一个文件变化”。[generate](https://github.com/WenliangCao/owrt-rs/actions/runs/47645656323/job/146069873166) 与 [candidate-use](https://github.com/WenliangCao/owrt-rs/actions/runs/47646879109/job/146073738258) 中的 ELF 摘要分别为 3eacfe81… 和 5065a642…；后者与三轮镜像的构建清单一致。直接读取 [训练画像](https://github.com/WenliangCao/owrt-rs/releases/download/dnsmasq-v033-pgo-inputs-20261023/dnsmasq-ec224265-f6bacd471ad03339d1933b8bd72d7aa56e7df54298cfb7dd3832bc8622800dfd.profdata)，1,318,080 B、实算 SHA-256 匹配 [manifests/dnsmasq-pgo-frozen-v041.json:16–22](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/manifests/dnsmasq-pgo-frozen-v041.json#L16-L22)。
- 比 [docs/reviews/v041-dnsmasq-pgo/plan.json:2–151](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/v041-dnsmasq-pgo/plan.json#L2-L151)、[collection.json:1–1163](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/v041-dnsmasq-pgo/collection.json#L1-L1163)、[training-receipt.json:1–272](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/v041-dnsmasq-pgo/training-receipt.json#L1-L272)、generate-manifest.json:332–334、580–606 与 manifests/dnsmasq-pgo-training-v033.json:12–155、179–245。11 场景参数、次序、训练种子相同；50 条 profile 路径和摘要分别唯一，记录合计 39,629,408 B，逐场景成功退出 PID 与文件名、各条长度/摘要在两份表间相符。实算 plan、collection、training-receipt、generate-manifest 的摘要逐层相符。没有原始 profraw，不能重跑合并。五个 workload helper 的 ELF 摘要都与 v033 那批不同，源码相同不能代替二进制一致。
- 14 个训练源码项：五个 C 与本树一致；r3.json 摘要对应 manifests/dnsmasq-pgo-training-audit110-r3.json；另八个从 [fbb81257 的 tools/dnsmasq](https://github.com/WenliangCao/owrt-rs/tree/fbb81257695b110cf651ab54dfba3c8f69e62130/tools/dnsmasq) 取回，逐个核摘要并静态读完（另计 1,408 行）。仅在内存重算 [pgo_train.py:18–31](https://github.com/WenliangCao/owrt-rs/blob/fbb81257695b110cf651ab54dfba3c8f69e62130/tools/dnsmasq/pgo_train.py#L18-L31) 的两个文本变换：perf_opt_device_case.sh 生成的用例摘要吻合，pgo_lifecycle_exit.c 与现有 C 拼接的 helper 源码摘要也吻合。没有执行这些工具。
- **中，需补独立训练入口。** [pgo_train.py:34–61](https://github.com/WenliangCao/owrt-rs/blob/fbb81257695b110cf651ab54dfba3c8f69e62130/tools/dnsmasq/pgo_train.py#L34-L61)、64–136 的采集与本轮记录相合；:139–260 的整链执行却依赖额外计划字段，:214–217 的收据也非现用完整格式。[pgo_train_cargo.py:14–60](https://github.com/WenliangCao/owrt-rs/blob/fbb81257695b110cf651ab54dfba3c8f69e62130/tools/dnsmasq/pgo_train_cargo.py#L14-L60) 和 pgo_sdk_smoke.py:320–330 是旧工具链，不能冒充本次 CI；复用后者 :42–64 的回收助手与运行整份旧脚本不同。perf_opt_device_run.py:20–32、110–150 核数量、生命周期与非空业务结果；:216–230、267–283 的旧独立入口续跑不保证控制器、场景和每个窗口均有效。perf_opt_oracle_run.py:24–38、93–104 也分开了 complete 与 valid。perf_opt_nice10.c:5–13 固定优先级不是 CPU 独占。保留每个原件的来源与最终驱动、helper 构建回执、采集及合并参数；把可执行条件从可禁用断言改为显式错误；不复用旧设备控制路径。分小型留出负载、正常并发与容错场景；先验证功能，再分别比较无训练、原分布与有控制变量的新分布，不能把每文件等权解释成每场景或每函数等权。

<a name="r36"></a>

### R36 · 中 · DNS 实测表比合计更可信，但没有消除环境混杂

[docs/releases/v0.4.1.md:11–37](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/releases/v0.4.1.md#L11-L37)、47–56 与 [PR #11](https://github.com/WenliangCao/owrt-rs/pull/11)。这是**发布者的设备记录**，非本次重跑。未注入损失一行，未命中且客户端 1 秒重试，每档 900 次，超过 1 秒 51 → 4（5.67% → 0.44%），p95 1,012 → 120 ms、p50 15.8 → 21.5 ms；另一组 65 → 3。两行相加应是 116 → **7**，PR 写 8，版本正文应保留分组，调取原始统计前不替任何一方改数。网络在变，两种条件也不能直接合池给出因果效应。CPU +4.5% 是**关闭容错的新版**与 v0.4.0 比 UDP 命中，不是开关成本。“命中不受影响”也需要拆前台应答与接近过期时的后台预取；“内容不变”需可互换、同一时间视图的上游，不能据此承诺所有 TTL、顺序或跨服务器答案相同。关掉后仍有 D1 等差异。

当前树可见训练凭证，没找到能从逐窗数据独立重算这两组 900 次或 60 个对比窗的完整材料。补交分组计数、时间定义（> 与 ≥、超时/终止对分母的处理）、每窗直方图和环境摘要。按 ELF × 容错开关分开做等强度配对，命中分新鲜、临近到期、资格不足三组，统计前台尾延迟、后台工作量、每客户端查询对应上游发送数以及得不到答复的次数；按时间块估不确定性，不能把同段网络上 900 次请求当 900 次独立网络状态。

<a name="design"></a>

## 2. 从结果倒推架构

**不用合并成一个守护进程。** 进程故障隔离、PID 1 责任、OpenWrt 的启动/替换方式、既有脚本和跨语言客户端都依赖现有边界。真正值得统一的是边界上的判据：哪个配置版本、哪个接口实例、哪一次请求、哪一份产物。以下是沿调用链读到的交接点，不是假定每个场景必经所有节点。

| 入口 → 交接 | 在哪里容易过早报成功 | 该由谁证明结果 |
| --- | --- | --- |
| LuCI → httpd 桥 → ubusd → rpcd → UCI | HTTP 结束、STATUS 成功和 DATA 完整是三件事。两道独立边界见 [H16](#h16)–17、[B8](#b8)、[UB1](#ub1)。 | 分方法声明是否必须有主体，是否可多帧/空结果；服务生产、代理接纳、客户端收齐分别记账。发送未知不可无条件重放有副作用的请求。 |
| 配置保存 → 应用限时确认 → reload_config → procd 服务事件 | 正在读的文件、快照和撤销写回可能不是同一层。基线推进不是每个变更均已交付。[C1](#c1)、[C3](#c3)–4、[RC25](#rc25)、[G13](#g13)。 | 同时核有效值、层和文件身份、草稿、恢复结果、事件序与最终服务代。外部不支持事务时显式报告部分成功，别靠改一个退出码假装原子性。 |
| procd → netifd → 内核 → 接口事件 → fw4 | 配置说应存在、状态说已启用、内核确实安装、后置脚本已完成互不蕴含。[N19](#n19)、[N25](#n25)–29、[N33](#n33)–35、[F1](#f1)–2。 | 对象保留目标状态和带代次的实际状态；撤销、重新安装、拒绝及对象复用均推进或明确保留。取真实路由、规则、事件和解析文件与控制面并排比。 |
| 上游委派变更 → netifd → 地址/路由与 ubus → odhcpd → RA、DHCPv6、租约与 hosts | 旧前缀可以保留作撤销历史，不一定仍能分配或证明出口可达；池的长度也会变。[N13](#n13)、[N25](#n25)、[O4](#o4)、[O8](#o8)–12。 | 比完整时间线：老项如何退出、新项何时生效、各寿命/默认网关选择、客户端续租、撤路由和 hosts 刷新。不能用最终文件相等代替。 |
| procd → init 脚本 → dnsmasq → 上游、缓存、DHCP 与辅助脚本 | 配置源、生成文件、进程重启和数据 HUP 并不同步，后续请求还受偏好、退避、剩余寿命与轮转影响。[R20](#r20)、[D1](#d1)–6、[D25](#d25)、[D76](#d76)、[D82](#d82)–85。 | 比有效配置、进程是否应换代、包序列及下一次选择、回调次数、文件与日志。分普通 DNS 命中、本地回答、合并转发、主动刷新、TCP 快照；不能拿任意一种充当全部。 |
| 服务输出 → procd → logd → logread / 总线 | 每行归属、丢弃、环中次序与最后一条标记都不同。[G11](#g11)、[L1](#l1)–7、[T1](#t1)。 | 对照每次分片、尾行、丢弃、重连、截断和最终交付的有序记录，不让聚合把丢失抹掉。 |
| 提交 → 训练/编译 → 打包 → 镜像 → 公开附件 → 验收 | ELF 相同不是包相同；候选相同不是正式镜像相同。[R2](#r2)、[R9](#r9)、[R12](#r12)–13、[R34](#r34)–36。 | 用**最终可下载的文件名与摘要**串起发布和验收，回执不能只写版本号。 |

### 兼容契约与自由设计

1. **先钉住调用方看得见的事。** CLI 比原始字节、退出码、写入和锁；IPC 比类型、原始名字、重复键、顺序、分帧、附带描述符寿命和终态；网络比包、接口、路由、计时、重试、状态与后继请求；系统比 PID、信号、文件原子性、日志和失败后的恢复。时钟、随机数、临时 ID 应可控或按等价关系配对，不应整列删掉。多比较一次“下一步”尤其有用，[D1](#d1) 与 [N29](#n29) 都可能在这一轮看似正常。
2. **上游是行为参照，不是所有行为都值得保留。** [C1](#c1) 的新增静默有实际兼容代价，不应顺手改变；[O8](#o8)、[R20](#r20)、[C3](#c3) 的共同问题也不能因“两边结果相同”而通过。对旧行为、公开协议及项目承诺分三栏判定。偏离须说明受影响调用者、迁移或兼容开关和锁住新行为的测试，按 AGENTS.md 的决策流程另行落地。对未定义行为、所有权错误或不安全的平台假设不做字节级仿真。
3. **内部自由到哪一步？** 遍历顺序是契约时可用稳定槽位 + 顺序索引，不必保留链表；需要回滚时可用变更日志或未发布的新代，不必复制整库；必须逐项校验时可按本次请求共享只读快照，不能跨代缓存权限、实时计数、旧对象或内核确认。单线程串行语义不等于任一同步调用必须无界占用主循环。
4. **把重复的大模块按可验证的转换拆，不按 C 函数拆。** dnsmasq/src/main.rs 的等待计划、分发、完成/重排应共享一张事件说明；netifd/src/main.rs 把协议结果→目标集合→提交→发布拆成可观测阶段；rpcd 保留方法自己的权限和格式边界，抽取共用的带截止时间 I/O。拆分先固定轨迹再移动代码，不改进程模型。跨包先复用已有的摘要、地址显示或 ABI 小边界（[G10](#g10)、[F6](#f6)、[P3](#p3)–4），不要引入一个不断增长的通用服务框架。

### 性能投入顺序：优先去掉整个动作

下表是**工作量推导 / 候选**。左侧是源码确有的循环、调用点或缓冲，右侧是尚未合入的设计，**没有任何一项表示实测提速**。容量、次数、延迟不可互换。按“在现有规模就会发生、变更容易验证”优先，稀有大表单列。编号处展开前提、代码、代价与验证。

| 建议档次 | 可消掉什么工作 | 仍须付的成本及主要风险 |
| --- | --- | --- |
| 先修计量和无效工作 | [UB6](#ub6)、[T1](#t1)、[T14](#t14)、[T23](#t23)–24 先保证动作完成；[D3](#d3)、[D16](#d16)、[D24](#d24)–26 把未消费唤醒与重载后迟迟不恢复分开。 | 改等待条件不能丢事件。记录每轮就绪原因、推进数、重排点和最老等待者。若没有无进展轮次就不能拿它解释 CPU。 |
| 先做，常规负载也有重复 | [R20](#r20)/[G10](#g10)：单份输入缓冲 2,374,619 B → 8 KiB；[RC32](#rc32) 的指定查询至少 14 个 GET_INTERFACE 调用点 → 同请求共享 1 份；[RC21](#rc21) 少每接口十次统计文件打开；[RC33](#rc33) 取 247 项不必 30,628 次回查。 | 摘要总字节不变。接口快照时点、驱动缺项、错误顺序与外部更新要定义。只在已需读取的请求内复用，别加跨请求常驻缓存。 |
| 低成本组合 | [G11](#g11)、[C2](#c2)、[H20](#h20) 消除重复前移/扫描；[D7](#d7) 消掉无需修改时的整包转手；[N16](#n16) 取消比较器内分配；[F15](#f15) 先判是否需要名字；[B4](#b4) 静态常量、[G7](#g7) 等值比较去重。 | 可能受 syslog、进程启动或网络等待支配。先测单项，再将同一路径的小改做一包及逐个去除对照；不能把百分比相加。 |
| 规模敏感，先画曲线 | [D38](#d38) 把多文件未发布批次变成一次事务；[F14](#f14) 只投影所需元数据；[L4](#l4) 取最近少数记录只走命中区间；[D84](#d84)、[UB2](#ub2) 消去平方项；[H1](#h1) 去掉每个事件的全表计数。 | 新索引占常驻内存，变更、删除与回滚更难。先看真实规模和触发频率；极端规模的加速不能抵消常见小表退化。 |
| 有明显所有权或顺序成本，后做 | [O7](#o7) 事务日志，[D12](#d12) 双向索引，[D78](#d78) 占用位图，[D96](#d96) 规则预编译，[UB3](#ub3) 多接收者只共享不可变部分，[B3](#b3) 大对象位置索引。 | 保持小表直线扫描作为基线，保留末值、顺序、撤销、逐接收者字段和独立慢读者预算。不把所有权转移换成每帧原子引用计数。 |
| 看到指令热点再做 | [RC7](#rc7) 先做逆表；[B3](#b3) 附近的字符串扫描对照 8/16 B；热点布局与编译参数分开。 | 短输入、尾部回退、额外分支和代码膨胀可能抵消收益；优先去掉编码或重复读取，再调单个算子。 |

**三个可复核的量级例子。** 本次 x86_64 主机用 Python 3.12 做离散模型，未执行 Rust 候选，未把 Python 时间当产品时间。

- [G11](#g11)：每次读入 4,096 B、每行含换行 (w) B、无跨批残余，现有逐行头删的逻辑后缀总量为 `w × n × (n−1) / 2`，`n=4096/w`。16、32、64 B 分别为 522,240、260,096、129,024 B。用“逐次取首行”和“分块扫描、留下最后未完成段”两个模型，枚举长度 1–8、每字节为普通字符或换行、所有读边界组合和末尾 EOF，**43,690** 例输出逐条同值。未覆盖真实调度、64 KiB 上限与系统日志；模型说明为什么值得改，不替代 [G11](#g11) 的差分。
- [B3](#b3)：枚举长 0–6、三个名字任意重复、值为输入位置的 **1,093** 个序列，比较“线性查找后原位覆盖”和“索引到首次槽位、原位覆盖”，输出的有序键值对均一致。仍要按真实键长、重复率和哈希开销找阈值。原始 blob 上不能先行合并。
- [D84](#d84) 与 [UB2](#ub2)：按各自所述前提取 150 项，至少 45,000 次脚本待办检查；对象头插移动 11,175 个 ID，缩表检查 11,325 项。1,024 项分别为 2,097,152 / 523,776 / 524,800。这是刻意分开的两个规模模型，不能相加；真实对象数不足时优先修短路径。[D38](#d38) 的 100×100 例同理。即便某一段完全免费，若它只占总时间 10%，串行路径的加速上界也是约 1.11 倍；要声称端到端十倍，须先找到占原有时间至少九成的可消除工作。

### 硬件：把能跑的指令和真正花时间的地方分开

<a name="hw4"></a>

**HW4 · 中，历史归因过强。** [docs/platform/mt7981b/cpu-microarchitecture-isa.md:15–22](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/platform/mt7981b/cpu-microarchitecture-isa.md#L15-L22)、51–76、99–110、134–155 记载双核 Cortex-A53 r0p4，顺序核，每核 L1I/L1D 各 32 KiB，共享 L2 256 KiB，报告有 ASIMD、AES/PMULL、SHA、CRC，未列 LSE。这是原项目的板上资料，不是本次读取寄存器，也不把其中每条指令的周期、实际 DDR 档位或每个二进制的动态使用比例当作已证。[docs/decisions/0017-release-profile-opt3-static.md:10–22](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/decisions/0017-release-profile-opt3-static.md#L10-L22) 的旧板测中，同为静态优化 3 的 uci 全量导出 5.3 对 5.6 ms，show firewall 2.6 对 2.6–2.8；**另一个程序**在 [docs/dnsmasq/PERF_EXPERT_REVIEW_20261016.md:93](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/dnsmasq/PERF_EXPERT_REVIEW_20261016.md#L93) 只报本地 .text +8.7%，注明未测。不能由二者推出该编译开关已经让 DNS 变慢。历史 200 qps 与饱和的 IPC 差异提示唤醒和工作集效应，但不是对停顿成因的分解。总文本增量也不等于热页增量。

<a name="hw5"></a>

**HW5 · 中，内存机制可疑但不唯一。** 上述平台文档 :112–132；对 [musl 1.2.5](https://musl.libc.org/releases/musl-1.2.5.tar.gz) 的 src/string/memcmp.c:3–8 及 src/string/aarch64/ 核对属实：前者逐字节，后者只有 memcpy.S 和 memset.S。不能由此推出目标每个切片比较都会调此版本，先按最终 ELF 查实际调用、长度和首差位置。[libnl-tiny 的 nl.c:388–455](https://github.com/openwrt/libnl-tiny/blob/40493a655d8caa2ccf5206dde1e733abe2920432/nl.c#L388-L455) 的初始接收区确实是四页 calloc，但 mallocng/free.c:38–98、117–150 的整页建议释放、组释放与 munmap 各有条件，不是固定每 16 KiB 一次。也不能把 C 依赖的行为直接归给自写 netlink 的 Rust。若要解释次缺页，先在相同事件量下按调用方对齐分配尺寸、系统调用、缺页与 CPU 时间，再对比连接内复用与按需扩展，保留消息边界和完整性；若缺页不动就推翻归因。不要凭文档换全局分配器。

<a name="hw6"></a>

**HW6 · 中价值，按热度决定。** 优先压请求数。Linux [6.12 接口统计](https://docs.kernel.org/6.12/networking/statistics.html#sysfs) 明确单项 sysfs 读取也取整套统计；RC21 与 N11 的收益来源不仅是路径查找。再做布局：把 DNS 选路的短键、截止、代号与罕用诊断分开；参考 D3、D12、D38 所列存取，先量每轮访问的条目、字节与指令页，少走一层指针可能比预取更有效。小表用连续扫描，冷数据按稳定 ID 关联；额外间接访问、孔洞和代号检查是代价。保留现有单 owner，不把单线程引用一概改为原子；确要隔离慢工作时，只下发有界、带期限的只读快照，过期或失去授权的完成结果不得生效，副作用一次性提交。分线程独占统计，先证明确有共享写争用再做填充，避免为每个小对象付一行缓存。验证慢任务与普通 IPC 交错时最老等待、过期回收、内存及尾延迟。

<a name="hw7"></a>

**HW7 · 低至中，算子实验。** [components/ubus/src/json.rs:180–233](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/json.rs#L180-L233) 已用 8 B 并行检测，不是逐字节基线。对长且几乎不转义的块，比较现状、交错两个独立 8 B 检测、16 B ASIMD 无符号小于空格/等于引号/反斜线的标志合并后横向归约（如 [vmaxvq_u8](https://doc.rust-lang.org/stable/core/arch/aarch64/fn.vmaxvq_u8.html)）。阳性块及不足一块的尾部走原编码，不能越界预读或把字节强转文本。用所有字节值、偏移、各块交界、密集转义、空串与长连续文本逐字节差分。比较 cycles/B、分支、代码与常驻空间、实际桥接页延迟；短键、频繁阳性、向量到标量依赖可能更慢。先考察安全实现生成的机器码，不能破坏业务层 forbid(unsafe_code)。RC7 的逆表、B4 的摘要常量优先于新汇编；不能用 SHA/CRC 指令替换有公开结果的 MD5、校验或路由哈希。TLS 要看协商、会话恢复、证书与记录尺寸和既有库的实际调用，不凭二进制内出现加密指令再造密码实现。

### 怎么让下一轮实验足以改变决定

1. **先承诺判断标准。** 按 [docs/RESEARCH_GUIDANCE_FROM_FABLE.md:8–64](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/RESEARCH_GUIDANCE_FROM_FABLE.md#L8-L64) 预先写成本分解、预测、最小有意义变化、样本无效条件及反例。先有相同 ELF 的 A/A 噪声和等长 I/O 骨架；骨架单独报告，不把不同系统的均值直接相减。若 100 Hz 计数窗口只做 5,000 次，1 tick 对应 2 µs/次；要看更小变化，延长窗口或换已验证分辨率的进程时钟。退出状态、结果完整性、丢失和超时先过，速度无权豁免。
2. **拆开生效路径。** 命令行分冷启动与重复调用；DNS 分空闲、稀疏、200 qps、速率扫描、饱和及混合 DHCP，分成功新鲜命中/临期/转发；IPC 分单客、四客、慢读者及真实对象数；数据面固定吞吐与饱和分测。发生器要记录计划到达、实际发出、收齐时钟和样本删失，避免只统计成功完成的请求。结果按负载分行，不把小表换成千项表给平均值上色。
3. **在获授权的同型号目标环境比较。** 固定 A53 板、内核、镜像、配置、编译器、依赖、训练输入和后台负载；先做旧版/候选交错 ABBA 及反序 BAAB、随机化块起点，按时间块配对报分布与区间。拆 PGO 开关、目标调度、单算子、热冷布局，试验和留出数据分离。记录用户/系统 CPU、上下文切换、分配与逻辑复制字节、系统调用、峰值私有内存、映像尺寸、p50/p95/p99 与最差客户端；若有可用且校准的 PMU，另报周期、指令、分支失误、L1I/D refill、TLB，分组复跑防多路复用误差。没有计数器就标未知，不能从低 IPC 反推出唯一原因。x86 或 Neoverse 只用于语义和筛查，不替 A53 投票。
4. **成对保留负结果。** 每项候选独立开关、同一套正确性门；连续同量级小改一起测，并做逐项移除。对小表或关键路径的退化、响应用时变短但丢答增加、CPU 降低却显著增加内存，单独记录，不相互抵消。样本量不足、观察器干扰、环境变化和仪器分辨率不足都写作“不足以区分”，不是“无影响”。只有真实规模下、可重复、能被一个固定入口复验的结果才建议升级为产品结论。

<a name="system"></a>

## 3. 系统组件与进程间契约

<a name="c1"></a>

### C1 · 中 · reload-config → UCI → ubus → procd

[上游 reload_config:1–17](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/system/procd/files/reload_config#L1-L17) 对上一轮基线做校验，不会对纯新增项发送事件，投递失败后也重写基线。[components/reload-config/src/engine.rs:93–185](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/reload-config/src/engine.rs#L93-L185)、425–490 按旧顺序处理删改，并用临时文件、同步和 rename 提交；:295–369 复用连接、逐次查 service、调用发出后不盲重试。不要“修复”新增静默或无条件重放模糊结果；[main.rs:95–110](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/reload-config/src/main.rs#L95-L110) 额外给出了失败码，调用者应识别它。[README.md:21](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/reload-config/README.md#L21) 已明示 `--root` 不隔离 delta、ubus、syslog；这是工具边界，不是新缺陷。建议把该限制也放入 main.rs:28–31 的帮助，并说明 unix.rs:11–27 的等锁只检查取消，10 秒默认值不是总超时。

<a name="c2"></a>

**C2 · 低 · 确认重复工作，收益待测。** 同目录 [trace.rs:14–29](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/reload-config/src/trace.rs#L14-L29)、80–94 对每个变更项分片写入；[syslog.rs:67–80](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/reload-config/src/syslog.rs#L67-L80) 每次 write 都从 pending[0] 开始找换行，emit 还会另备一份 datagram。在同一行有 k 个长度相近的配置名时，反复扫描前缀累计可达 Θ(k²)；上界 4,096 项，合同中日常仅约 19 份配置。改为只扫描新入字节，复用组包缓冲；验证 0、1、19、数百条，不同写入分片与粘连行字节一致，并分别测扫描字节/CPU。优先级低于避免丢配置。

### UCI · 库、CLI 与 rpcd 的三层返回语义

<a name="c3"></a>

**C3 · 高 · 已证实错误会丢失；是否发生实物写故障未测试。** [components/uci/src/delta.rs:279–381](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/delta.rs#L279-L381) 的注释只适用于重建前的错误。局部撤销中先 set_len(0)，再写留下的其他配置项；若写入或 flush 失败，未撤销的草稿也可能丢失。filter_delta 不返回 Result，revert 只要重载成功就清掉 ctx.err。全包撤销（[components/rpcd/src/uciobj.rs:1060–1092](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/uciobj.rs#L1060-L1092)）没有保留项，但打开/截断失败且能重读时同样可能假成功。与 [上游 delta.c:355–462](https://github.com/openwrt/uci/blob/66127cd76c5d0bd46d5a90302cc6110f53a4e2f8/delta.c#L355-L462) 有共性；CLI 在完成查找后特意按 [cli.c:530–532](https://github.com/openwrt/uci/blob/66127cd76c5d0bd46d5a90302cc6110f53a4e2f8/cli.c#L530-L532) 返回 0（[cli.rs:435–440](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/cli.rs#L435-L440)），不能不经决策全面改码。

独立路径 [delta.rs:405–423](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/delta.rs#L405-L423)：追加前 take 走内存草稿；落盘中断即使返回 Err，同一个 Context 直接重试也不再拥有这批修改；行中途失败还可能只写入前缀。应把“未写、完整写入、状态未知”分开处理；锁内先序列化，记录原始长度或保留备份，失败时恢复或明确报告无法恢复，不能盲目重复追加列表项。内部返回真实错误，CLI 兼容和 rpcd 策略独立记录。给读、锁、截断、部分写、flush 和恢复逐个注入普通 I/O 失败；校验草稿、未选条目、RPC 状态和重试恰好一次。[tests/commit_failure.rs:15–45](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/tests/commit_failure.rs#L15-L45) 仅覆盖配置临时文件建不出来，[tests/libuci_fidelity.rs:445–560](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/tests/libuci_fidelity.rs#L445-L560) 锁住了正常局部撤销，不覆盖上述失败点。

<a name="c4"></a>

**C4 · 高 · 待验证，并发路径。** [file.rs:48–50](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/file.rs#L48-L50)、280–318、333–386。在 A 持锁时 B 已打开旧文件等锁，A rename 新文件并解锁后，B 会从旧 fd 重新读；若 B 有自己非空的另一份会话草稿或内存变更，后一次提交可能覆盖 A 已提交的非冲突字段。没有变更会在 :314 直接返回，不能省掉这个前提。Rust 为清草稿失败加了回滚，较 [C file.c:758–828](https://github.com/openwrt/uci/blob/66127cd76c5d0bd46d5a90302cc6110f53a4e2f8/file.c#L758-L828) 改善，但锁住文件描述符并不等于不断锁住路径。先用双进程屏障固定 open、flock、rename 顺序，在两份 savedir 与 C/Rust 混用下核对两个字段；锁后比对描述符与当前路径的文件身份，变化则在碰草稿**前**有界重开；单方面换一把 C 不认识的锁无效。还应测目标 overlay 对 hard_link 及回滚分支的支持。

<a name="c5"></a>

**C5 · 低 · 确认额外复制，收益待测。** [cli.rs:388–395](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/cli.rs#L388-L395) 为一次只读 get 整体克隆值；[model.rs:52–95](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/model.rs#L52-L95) 的长 Bytes 和列表会复制堆数据，但 [show.rs:76–105](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/show.rs#L76-L105) 仅需借用。去掉 clone，并将 show.rs:24–34 的逐字节 write_all 调整为按引号分片，注意这是 Write 调用数，不直接等于系统调用数。对标量、列表、转义、非 UTF-8 的输出做字节差分；测调用数和分配，再决定是否保留。read_cache.rs:140–199 的命中只省解析，不省锁、原始读取、比对和当前 delta；别改为按 mtime 命中，tests/read_cache_files.rs:58–139 表明会打破同尺寸重写和跨会话隔离。

<a name="c6"></a>

**C6 · 低 · 确认局部测试不足。** [ops.rs:844–857](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/ops.rs#L844-L857) 写的是“已知哈希”，实际只断言前缀和长度。按 [list.c:128–176](https://github.com/openwrt/uci/blob/66127cd76c5d0bd46d5a90302cc6110f53a4e2f8/list.c#L128-L176) 独立计算，首个空选项 defaults 为 `cfg01e63d`；把固定输出加入断言并用精确 C 样本验证，另覆盖重复匿名节与计数器边界。这里批评的是这项测试，不是算法或全部差分。

### fw4：输出、安装、查询是三份不同承诺

本节基于 `components/fw4/src/`。参照是 [firewall4 b6e51575](https://github.com/openwrt/firewall4/tree/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root) 的 shell、main.uc、fw4.uc 和模板，不存在一个可以照抄的 C fw4。实际比较了 /sbin/fw4 的 SHA-256，与 [packaging/image/native-25.12.6.json:9–14](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/native-25.12.6.json#L9-L14) 的原件值相同。入口由 [build.rs:9–16](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/build.rs#L9-L16) 的 musl 链接参数和 [platform/entry.rs:4–23](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/platform/entry.rs#L4-L23) 的 libc main 衔接，保留 SIGPIPE；argv 仍是有损文本。启动模型只适合一次性单线程命令。

<a name="f1"></a>

**F1 · 高 · 把上一阶段的失败与最终退出码分离。** [lib.rs:146–162](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/lib.rs#L146-L162)、187–202、423–461、464–490、531–575：保存的是渲染状态，不是提交回执；写管道错误未单独采集，应用失败不建新缓存但仍运行 includes，最终返回后者结果。stop/flush 的清理错误也丢失。上游 [sbin/fw4:19–41](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/sbin/fw4#L19-L41)、48–69、97–118 同样容易遮住前段状态，但末尾删除状态文件失败仍会传播。restart 的检查与实际使用分别渲染、分次持锁，不保证验过的代就是安装的代。保留 fw4 调用方要求的调用和输出顺序，增加可审计的渲染、提交、状态持久化、includes 四项结果，严格模式再讨论是否改退出码及单代切换。用假安装器验证正常、写失败、空间不足和配置恰在切换间更新，核对状态查询与实际提交代，别只核对 print。另 -q 参数与继承的 QUIET 不完全等价：lib.rs:73–78、500–519、552–575 对后者仅影响渲染，原 sbin/fw4:14–16、113–118 检查变量本身；扩展的独立 includes 也不是原 wrapper 子命令。

<a name="f2"></a>

**F2 · 中 · 复用已安装规则是有意的行为变化，性能取决于事件比例。** [reload.rs:150–215](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/reload.rs#L150-L215)、235–295 与 [lib.rs:438–461](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/lib.rs#L438-L461)：无自定义活动内容/脚本/命名集合等前提下，比剔除未引用定义后的文本、当前静态内核表和各自观察窗口内 generation；不是只比哈希，也没有证明从上次安装到此次检查之间从未发生事务。输入戳在本次比较窗口内核对，非跨次持久化。倾向保留这些保护及失败回退。跳过意味着运行态、计数器可能保留且没有 verbose 回显，应把 [docs/reviews/FW4_RELOAD_V023_20261017.md:33–44](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/FW4_RELOAD_V023_20261017.md#L33-L44) 并入 docs/contracts/fw4.md:22–30 的例外，而不是称 reload 等价。原版 hotplug 与 procd 的两路触发仍在。

复算 [docs/reviews/V023_FW4_FOLLOWUP_20261017.json:8–203](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/V023_FW4_FOLLOWUP_20261017.json#L8-L203) 所有四项各四对：变化 reload CPU 中位 24.013→38.588 ms，四对均超噪声，start 23.200→23.602 ms，零对超门；变化墙钟校准噪声明显过大。另一次、另一个 ELF 的不变事件 78.775→22.046 ms 墙钟但 CPU 仅 23.897→21.138 ms（[V023_DEVICE_AB_20261017.md:10–21](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/V023_DEVICE_AB_20261017.md#L10-L21)）。不能混两组算盈亏点，也不能套在本版 `1eee80a5…`。同一 A53 二进制重测首次、命中、变化、不可认证四类，各列父子 CPU、锁等待、系统调用、尾时延与真实事件权重。若一次变更后少有重复，考虑可配置的认证策略；不能把工作挪到下一次而不计。

<a name="f3"></a>

**F3 · 中 · 先分解整表快照成本。** [reload.rs:91–130](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/reload.rs#L91-L130) 每文件和父链反复 stat/link/stat，纯注释还多次读；:203–215 每个定义一次全文搜索再逐行扫前缀；:217–256 另起 nft，:274–291 再复制两段大文本序列化。可在渲染时记录受控定义及引用，未知引用保守保留；同一校验阶段去重父目录，跨起止屏障绝不合并。若子进程主导，再评估同等覆盖的直接快照，必须保留外部变更复核、原子记录、严格相等和冷回退；先通过文档 41 场景及计数器、并发、目录变更、错误退化，再比较总开销。[flowtable.rs:30–111](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/flowtable.rs#L30-L111) 的单对象直查是好方向，8 KiB 栈加返回 Vec 和每次新 socket 可改为借用解析与同进程复用，顺序号/来源/完整性仍要核对；:123–140 测试把本机端序属性写成小端常数，只覆盖当前靶机。

<a name="f4"></a>

**F4 · 中 · 20 ms 是等待策略，不是脚本工作量。** 对每个启用的脚本，[lib.rs:220–240](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/lib.rs#L220-L240) → [input.rs:380–415](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/input.rs#L380-L415) 先 try_wait，未完成就 sleep 20 ms；即使脚本立即结束也可能多等近一轮，且持有 fw4.lock，按脚本串行累积。用有截止的子进程就绪通知配合回收，保留 30 s 直接子进程边界、信号退出码、脚本顺序和 fd 关闭语义（[main.uc:118–135](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/firewall4/main.uc#L118-L135)）；验证短/长/信号、deadline 附近、无脚本和并发查询。在多条短脚本环境这是比 SIMD 值得先量的假设。

<a name="f5"></a>

**F5 · 中 · 每次热插拔查区域也在复制整个状态。** stock [etc/hotplug.d/iface/20-firewall:3–17](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/etc/hotplug.d/iface/20-firewall#L3-L17) → [lib.rs:205–218](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/lib.rs#L205-L218)、295–355。[input.rs:224–239](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/input.rs#L224-L239) 无论编码是否有效都另分配文本；[statefile.rs:224–285](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/statefile.rs#L224-L285) 解析后的 zones 又深拷，ipsets 复制后再构造条目，即使只需一项匹配。反向 :189–207 也克隆全部 ubus 规则；uci.rs:46–73 消费 Package 却借用值再分配。先用 String::from_utf8 消费有效字节，保存查询只借用一个根树，按需解析非查询部分；更大表再考虑一次写入分段索引。保持跨实现读写、区域和设备顺序及空区域成功语义。:76–142 未写 zone.helper 等完整对象，故“同形”不能推成第三方全字段兼容。配置和文件的非 UTF-8 替换、读错当 EOF 是明确偏差，测试须覆盖真实 UCI 与 JSON 两条路。用普通十区、多集合、空表及混写测试，测锁内时间和峰值内存。

<a name="f6"></a>

**F6 · 低至中 · 两份逐字相同的地址实现用的是主机格式。** ip.rs 与 [components/rpcd/src/ip.rs:4–191](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/ip.rs#L4-L191)（两处正文相同），[parse.rs:712–774](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/parse.rs#L712-L774) 和 [rpcd/src/luci.rs:352](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/luci.rs#L352)。核对 [ucode 85922056 lib.c:3019–3057](https://github.com/jow-/ucode/blob/85922056ef7abeace3cca3ab28bc1ac2d88e31b1/lib.c#L3019-L3057) 最终用 inet_ntop；目标 musl 1.2.5 src/network/inet_ntop.c:18–42 仅对 mapped 地址用点分尾，Rust :180–183、288–297 也对旧 compatible 形式如此。地址相同、字符串不同，如 `::1.2.3.4` 在目标为 `::102:304`。musl 按字符数而非单元数选压缩串，开头与中间同长零组也需对照。共用固定数组表示与目标格式器，消除 :4–8、138–140 两次小分配及逐组 format；测文本、规则顺序和 LuCI 展示而非只验往返地址。另 :227–241、345–356 对非连续掩码沿袭 [fw4.uc:215–236](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/ucode/fw4.uc#L215-L236) 的特殊处理，建议在配置校验中单独提示而非悄悄“修正”已生效策略。

<a name="f7"></a>

**F7 · 低 · ucode 数值不是只有 i64 和 f64。** [val.rs:37–69](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/val.rs#L37-L69)、72–114、242–254 与同版 ucode [vallist.c:49–134](https://github.com/jow-/ucode/blob/85922056ef7abeace3cca3ab28bc1ac2d88e31b1/vallist.c#L49-L134)、[types.c:1784–1796](https://github.com/jow-/ucode/blob/85922056ef7abeace3cca3ab28bc1ac2d88e31b1/types.c#L1784-L1796)、2224–2300。上游保留完整 unsigned，Rust 大正整数走 double、混型相等也走 double，会把大于 2⁵³ 的相邻整数并到一起；另符号后无数字、空白种类和嵌套 JSON 中整数值浮点文本存在差异。普通地址族、端口和小阈值不受这个精度问题影响。仅在可接受这些类型的字段加精确转换和类型边界语料；不要把风险扩展到所有配置数值。

<a name="f8"></a>

**F8 · 中 · 测试计量口径过时。** [docs/contracts/fw4.md:4–6](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/fw4.md#L4-L6)、32–37 写 68，固定 upstream tests/[0-9]* 实数 31 文件、31 个 Testcase、30 个期望 stdout、12 个期望 stderr（可重叠）；与 packaging/openwrt/owrt-fw4/README.md 的 31 文件相符。[tools/r83_fw4_defaults.sh:131–193](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_fw4_defaults.sh#L131-L193)、216–230 独立检查 9 个中止和 3 个对照，非替代整套。旧文档提到的 r09_fw4_check.py、r09_device_fixtures.py、r92_fw4_probe.py、test_fw4_reload.py 不在本次树；公开证据应附现行入口和绑定 ELF 结果。另旧切换包 [files/owrt-fw4-switch:38–51](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-fw4/files/owrt-fw4-switch#L38-L51)、117–122 单独 gate 在 set -e 下第一个非零可能直接退出，和 enable 内调用的清理、返回码不同；零参数在 set -u 下也先于 usage 失败。给测试包装临时目录加退出清理，分别断言两个命令。此包的 bind mount 不是本版 native 镜像路径。

<a name="f9"></a>

**F9 · 中 · 实验策略中的字节上限不是全局上限。** [offload_policy.rs:41–146](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/offload_policy.rs#L41-L146)、[render.rs:27–66](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/render.rs#L27-L66)、1121–1122、1151、1485–1605。默认关闭，显式禁用优先；有字节条件而无计数支持会退回整套禁用，连独立的本地优先级也会消失。转发标记只在有 flowtable 的路径生成，本地 SYN-ACK 和 DNS 回复独立生成。排除端口和小流字节条件是**两条独立规则、取并集**，不是端口命中后仍受 16 KiB 上限约束；大流开头也可能被提升。不要把 [docs/plans/WED_LATENCY_EXPERIMENT_PLAN.md:84–100](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/plans/WED_LATENCY_EXPERIMENT_PLAN.md#L84-L100) 中的目标当作效果。应在策略和日志里明示优先级组合，逐一测试空、仅端口、仅阈值、组合、无计数和无设备；对照最终 Wi-Fi 队列分类，比较未被标记的交互流 p95、吞吐和 CPU。nft 文本或语法验收不能证明 EDCA 效果，也不应把它归入默认镜像的实测收益。

<a name="f10"></a>

**F10 · 中 · 消除按链扫描与重复渲染，不改一字输出。** [emit.rs:66–91](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/emit.rs#L66-L91) 的集合去重反复线性查找；:243–263 和 [render.rs:937–955](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/render.rs#L937-L955)、1220–1285、1330–1479 按链扫多个总表。在链和规则都多时先尝试保序的链→索引列表，把访问量从链数×规则数降至建表量+实际输出量；小集合保留线性路径。render.rs:344–357、513–525 日志限速重渲染时克隆整条规则；:958–962、1155–1188、1401–1424 还有克隆匹配后改字段。用借用视图、带参数的两次输出和可复用前缀，不要删掉必要的第二条规则。emit.rs:153–196 另有按设备反复读 flags 的机会，可在单次稳定设备视图内缓存，热插拔或读取失败要重验。先按 stock 模板逐字节比含重复项、日志、顺序及正反匹配，再测 1、10、多区下 read、分配、CPU；链很少时建表可能亏。

<a name="f11"></a>

**F11 · 中 · 大集合应流式读取，事务保持整体。** [emit.rs:281–334](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/emit.rs#L281-L334)、[input.rs:224–239](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/input.rs#L224-L239)、[lib.rs:244–293](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/lib.rs#L244-L293)：loadfile 全量读、转换和 join 中间量可与渲染结果并存。用带容量复用的逐行解析直接写入本次输出，按名字索引集合元数据；不要把一个整体加载擅自改为多次提交。核对 [fw4.uc:1861](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/ucode/fw4.uc#L1861) 起的空行、注释、最后一行、失败语义，以及整表内存峰值和首字节耗时。输出若仍占主要部分，再评估与 F1/F2 同时兼容的暂存方式。

<a name="f12"></a>

**F12 · 低 · 设备拓扑与硬件探测。** [render.rs:767–932](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/render.rs#L767-L932)、994、[input.rs:355–374](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/input.rs#L355-L374)：拓扑递归能重复走同一设备，已排序目标还可直接排序去重；JSON 回退另有整数组克隆与进程结果不明确，硬件探测有 shell 路径。先按一代设备视图记忆物理集合并明确缺失、空集合和命令失败，直接 argv 传递，保留 [fw4.uc:454–490](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/ucode/fw4.uc#L454-L490) 的回退顺序。用桥+VLAN 共底层设备、变更期间失效及普通无硬件场景核对最终设备顺序、探测次数和延迟；这个归并不能套用到 F10 的保序集合。另 [zone-mssfix.uc:4–8](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/firewall4/templates/zone-mssfix.uc#L4-L8) 与 render.rs:744–762 的入口日志也称 out，属于继承的诊断歧义，不是安装方向证据。

<a name="f13"></a>

**F13 · 中至高 · 兼容测试会保护上游的历史偏差。** [sections.rs:3131–3424](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/sections.rs#L3131-L3424) 锁定了部分掩码、取反、混合协议和自动推断的原行为。另检查 [parse.rs:800–853](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/parse.rs#L800-L853) 与 sections.rs:1166–1180、1270–1295，对照 [fw4.uc:1253–1300](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/ucode/fw4.uc#L1253-L1300)、2594–2604：跨地址族的分类与输出使用的信息并不总是统一。配置文字、上游打印和运维意图是三个不同的断言。不要默认改变已生效策略；加独立、只读的语义检查，提示需人工确认的范围和族，差分门除文本外还要有目标 nft 验收及预期策略覆盖检查。这里只记录设计风险，不断言线上影响。

<a name="f14"></a>

**F14 · 高潜力 · 热点在展开前。** [sections.rs:1052–1076](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/sections.rs#L1052-L1076)、1532–1557 仅为取 family/types/directions 却按引用规则深拷整个 Ipset，含 :2636–2657 内联 entries；loadfile 外部条目不走此放大路径。若 R 条规则共享 E 条内联元素，每次解析引用都付一次 O(E) 复制，累计 O(R×E)，不是同时驻留 R 份。用注册时的稳定 ID 或小投影视图，统一两处解析和 :1043–1051、1520–1529 的日志规范化。:36–100、662–711、1077–1224、1873–1900、1967–2077、2318–2324 在协议循环中重复切分地址，反复拥有负匹配集合，规则还先累积 emitted 再转最终表示；可先按族划分一次，负组借用，边枚举边写入有序 ID 列表，分隔共享条件和变体。输出笛卡尔积和反射顺序不可擅减。对照 [fw4.uc:2387–2452](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/ucode/fw4.uc#L2387-L2452)、2519–2610、2688–2702、2918–2983，扫内联集合大小及引用数、跨族/双协议/反射，核对警告顺序、状态文件、规则行和提交结果。若复制主导，该段才可能有数量级变化；应同时量小表额外索引和 A53 峰值 RSS。

<a name="f15"></a>

**F15 · 中 · 一个默认名字足以让普通匿名规则成平方增长。** [sections.rs:906–917](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/sections.rs#L906-L917)、1644–1655、2171–2180 在知道是否需要名字之前求 section_id；[parse.rs:407–423](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/parse.rs#L407-L423) → [uci.rs:31–41](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/uci.rs#L31-L41) 每次按名找，再数同类型序号，沿袭 [fw4.uc:1002–1022](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/ucode/fw4.uc#L1002-L1022)。按顺序遍历时生成序号，必要时再分配名字，警告与默认名共用一处。parse.rs:130–238 多轮查找与未知键验证也适合一次索引；每个列表元素为一项就建小 Vec（如 sections.rs:930–947），改为单项/展开两种迭代，别因为标记位存在就改变上游对列表的处理。ubus_rules_of :2854–2914 四次过滤后按类深拷，适合按原顺序预分组借用。验证匿名、命名交替，禁用、无效项和 ubus 插入，分别测 10/100/1000 条的指令、分配与墙钟。state.rs:165–175 字符串标志可用按首次出现顺序编码的枚举，:192–196 无读者的 helper 只有在确定状态兼容边界后才删；parse.rs:1080–1098 的末三项与 fw4.uc:1466–1482 一样重复，安全去重但不是性能项目。

<a name="f16"></a>

**F16 · 低至中 · 配置承诺与失败时序。** [parse.rs:893–954](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/parse.rs#L893-L954) 继承 [fw4.uc:1338–1355](https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/usr/share/ucode/fw4.uc#L1338-L1355) 的 2038 截止和粗略日期检查；[sections.rs:951](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/fw4/src/sections.rs#L951)、1675、2197–2198、2537–2538 等校验某些时间、端口和集合选项后不保留，上游 fw4.uc:2326、2643、3047–3049、3275–3276 及模板也没有相应应用逻辑，状态内容却未必相同。建议按“生效／仅校验／未支持”文档化，对日期边界和时区用固定时间源验证。另 :736–743、769、1963–1967、2958 先记录 abort 再读剩余配置和 auto includes；最终错误与不渲染可相同，但并非上游抛错当刻停止，后续告警、IO 可能不同。对非随包的 helper 与反射配置用只读 mock 比较 stderr、trace 和返回码；把已确认的终止点改成结构化提前返回。:2976–2979 的老夹具使用固定目录且未清理，可统一到 :3090–3127 的隔离模型。

### HTTP 管理前端：先把“快路径”限定到它真的会走的场景

基准为 [uhttpd 373145f7](https://github.com/openwrt/uhttpd/tree/373145f72c884c36a2b16f7f47e74ffae06bd754) 和 [25.12.6 init](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/services/uhttpd/files/uhttpd.init)，本地路径相对 `components/httpd/src/`。镜像按 [packaging/image/native-25.12.6.json:16–22](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/native-25.12.6.json#L16-L22) 替换 /usr/sbin/uhttpd，并非靠旧包切换。默认配方走前台 CGI、/ubus 和 TLS，无内嵌 Lua/ucode。已核 [官方目标包清单](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/openwrt-25.12.6-mediatek-filogic.manifest) SHA-256 `6ad73c1d567dbc713eabd0827c470568401a3e7929504ed7bb2470f19975cf8c` 与同目录发布表相符，列有 px5g-mbedtls 11、libustream-mbedtls、uhttpd-mod-ubus。该清单不是定制镜像的全文件证明。

<a name="h1"></a>

**H1 · 中 · epoll 注册稳定，不代表每次唤醒成本固定。** [main.rs:980–984](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L980-L984)、1019–1115 每轮扫停放表找过期项，再扫一次找最近期限，每个普通 socket 事件还扫整表数正在写的连接，连 TLS 和已在写的也算一遍。P 个停放、E 个就绪时，仅后者就有 E×P 次条目检查（哈希表还受容量影响）。四个待排水槽的限制是**每个 listener**，不是全局四条（[fast.rs:25–45](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/fast.rs#L25-L45)、208–210）。先把数目改为该 listener 独占的计数，在所有写入、切换、关闭、超时、注册失败转换中维护，调试时全表断言；其次合并两遍期限扫描，只有实测值得才上可删除的定时堆/轮。到期与就绪同轮、跨 listener 共享上限、唤醒管道满、重入和短写均须保留。A53 上按 1、4、64、100 连接、稀疏与同批唤醒测 cycles/event、p99 和 CPU/请求。高并发有数量级的**检查次数**空间，不是已测的吞吐倍数。

<a name="h2"></a>

**H2 · 中 · 复用了头对象，却没有消掉 reader 重建。** [docs/reviews/R94_HTTP_FASTPATH.md:7–15](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/R94_HTTP_FASTPATH.md#L7-L15) 写去掉 8 KiB reader；[fast.rs:192–240](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/fast.rs#L192-L240) 对已在 peek 缓冲中的完整头新建 `BufReader<Cursor>`，[http.rs:692–722](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/http.rs#L692-L722)、757–769 的接口要求它，进入解析还需从中取行。eligibility 失败、路径不符等提前返回也不会 recycle 这次取出的头。先将内存输入改为共享 BufRead/切片内核，保留流式解析、回退前不消费与提交后绝不重跑；不依赖标准库默认容量或编译器消除分配。没有必要为每条静态小请求引入复杂 SIMD。按完整小请求、短头、管线、普通 RPC/CGI 回退计分配、memcpy、recv 和指令；降低解析成本不能以更改协议判定为代价。

<a name="h3"></a>

**H3 · 中 · 快路径会占住 listener 而 TLS 又完全吃不到它。** [fast.rs:241–317](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/fast.rs#L241-L317) 先完成路径、元数据、文件读和整包暂存才消费连接；网络非阻塞不等于文件不阻塞。[main.rs:406–431](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L406-L431)、474–510、1233–1279 用大枚举内联 TLS，意味着明文停放槽也按大变体留空间，且 TLS/CGI/RPC 恢复会新建线程；:1528–1580 测试跨两次 run_connection 手传同一个 HeadBuffer，生产 :1262–1267 每个新线程重新创建。[http.rs:744–747](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/http.rs#L744-L747) 的“四个空闲 worker”不是现状。建议先量目标 size_of、inbox/表容量和最冷页读取尾部，再比较紧凑槽+独立 TLS 状态、每轮公平字节预算、有限执行器。TLS 多一跳、小并发增加调度都有成本；不得回到空闲线程和 fd 不能回基线的设计。用冷热混合 LuCI 静态文件、HTTPS 恢复与其他客户同时请求验吞吐、排队、PSS 峰值与关闭后恢复。

<a name="h4"></a>

**H4 · 中 · 容量与监听失败。** [main.rs:169–173](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L169-L173)、287–327、901、1381–1385 的脚本上限为零时，任何 CGI 都等不到许可；C [file.c:766–793](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/file.c#L766-L793)、864–874 同样不能把零当无限，与 -N 0 不同。默认 3 不触发。每条等待线程每 250 ms 重试且持槽锁时 poll，把读半关闭也当放弃；没有总排队时限，条件变量不保证顺序。应在配置层拒绝/诊断无进展值，分离客户端断开判定和公平队列，对普通完整请求写半关闭、排队中断、-t 0、静态并行验证一次执行和服务恢复。另 :989–1008 建 wake 管道、poller 或注册失败会直接返回，绑定列表已就绪不等于服务可用；:1342–1356、1390–1406 已发布 TLS 地址的 listener 也可能未投入运行。增加初始化握手，按真正就绪集合生成重定向，部分失败有诊断、全部失败非零退出。C [listen.c:131–222](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/listen.c#L131-L222) 有 FREEBIND 尝试，Rust :331–377 没有；默认通配监听不靠它。

<a name="h5"></a>

**H5 · 中 · 在 stock init 中能配置的不一定能启动。** [uhttpd.init:125–160](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/services/uhttpd/files/uhttpd.init#L125-L160)、174–221 会按配置传递自定义索引、解释器、alias 和已有 JSON 脚本。[main.c:203–208](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/main.c#L203-L208)、345–373、587–597 与 file.c:71–78、259–272 总在显式索引后追加四个默认名，Rust [main.rs:174–180](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L174-L180)、222–231、261–263 却只在空列表时填充，[files.rs:247–269](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/files.rs#L247-L269) 找不到自定义页时行为不同。应恢复追加次序，按多级目录、显式命中与缺省回退做静态/CGI 差分。main.c:345–366、handler.c:131–152、198–258 的 -H 处理链在 Rust :136–216 缺失，保配置升级带已有脚本会直接失败，不是只少一次重写。另 -Q、Lua/ucode 插件、-d/-m、后台模式、-E 校验及参数组合并非全等；帮助文字 :77–80 还漏了已实现的 -b/-c/-P。建议发布前对实际生效 argv 做兼容预检，未支持的策略不可静默忽略。main.c:220–233、400–403、557–559、utils.c:234–246 和 Rust :82–95、149–155、789–804 的前缀规范化/匹配不完全一致；对非默认配置要求路径路由与访问控制联合回归，不只看进程活着。

<a name="h6"></a>

**H6 · 中 · TLS 输入需限定格式。** [tls.rs:7–72](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/tls.rs#L7-L72) 只喂单张 DER 证书与 DER 私钥，识别失败又读一次同路径、改按 SEC1 解释。[uhttpd.init:50–65](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/services/uhttpd/files/uhttpd.init#L50-L65) 优先 px5g，只有没有它才用 openssl 分支。隔离主机 OpenSSL 3.5.10，用同样 req 的 EC、outform der 参数在匿名管道生成一次性测试材料，只检查封装：证书为 ASN.1 起始字节，私钥为 PEM。不会因指定证书 DER 就自动产生 DER 私钥。tls.rs:82–129 测试另有显式 PKCS#8 转换。**不是默认 px5g 镜像已失败**。对可选生成器、旧证书续期和格式输入做隔离启动+握手门；同一份字节一次解析，拒绝不支持的组合并给可理解的错误。套件选择 :25–64 依赖 Debug 拼写，改为固定协议 ID 到别名表并验证允许清单；先分离握手、恢复和记录加解密的成本，不能把明文测试套在 HTTPS 上。[docs/contracts/httpd.md:91](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/httpd.md#L91) 的 rustls 0.23.43 与当前 [Cargo.lock:125–127](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/Cargo.lock#L125-L127) 的 0.23.47 不一致。

<a name="h7"></a>

**H7 · 中 · 接口只检查可见结果，口令验证不做微优化。** [auth.rs:20–71](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/auth.rs#L20-L71)、73–134 对照 [auth.c:32–133](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/auth.c#L32-L133)、134–210。现有 Debug 隐去凭据，平台封装对共享 crypt 状态串行化；逐条解析系统账号时整份文本重复读，且回退语义不等于 libc 账号数据库。建议用可注入的账号解析器，区分来源、缺失、空与不可用，配置加载时对异常状态给无敏感内容的诊断；校验认证失败、成功和 CGI 表达一致。测试 :140–169 不能证明机器码恒时或并发行为。只用虚拟账号，保持授权边界；不跨请求缓存授权结果。

<a name="h8"></a>

**H8 · 中 · 旧切换包没有兑现同配置和回滚承诺。** [packaging/openwrt/owrt-httpd/files/owrt-httpd.init:25–81](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-httpd/files/owrt-httpd.init#L25-L81) 明显少于上游 init 的参数、证书生成与事件触发，不能将 README 的“exactly”外推。[owrt-httpd-switch:13–49](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-httpd/files/owrt-httpd-switch#L13-L49) 在 set -e 下直接 stop/start，启动命令失败可能在回滚分支前终止；健康判断只看本机一路及 service 中是否有 running。用两项普通监听列表喂 :19 的 sed，实际取最后的带冒号端口而非第一个，20 轮含探测超时也不是 20 s 的硬期限。区分旧包与本版原生替换，补启动失败、部分实例可用、TLS-only 及恢复失败的桩测试，要求全部目标端点及回滚结果可证。

<a name="h9"></a>

**H9 · 中，证据标尺。** [docs/reviews/OPENWRT_25126_HTTPD_20261022.json:2–7](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/OPENWRT_25126_HTTPD_20261022.json#L2-L7)、[docs/reviews/RUST_TLS_HTTPD_DIFFERENTIAL_20261022.json:2–7](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/RUST_TLS_HTTPD_DIFFERENTIAL_20261022.json#L2-L7)、[docs/reviews/RUST_HTTPD_FINAL_DIFFERENTIAL_20261022.json:2–7](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/RUST_HTTPD_FINAL_DIFFERENTIAL_20261022.json#L2-L7) 分别 45/35、48/38、49/39 项总数/精确项，均报告通过，stock 摘要相同，候选摘要依次 69fc2142、61c3dd6b、d2672535，都不是本版 d0c90230。docs/contracts/httpd.md:105–109、125、134–135、144、170 指向的 Python 驱动在本树均缺失。R94_HTTP_FASTPATH.md:102–153 旧诊断 ELF，16 KiB 紧密 c1 CPU C/R89/R94 为 259.5/157.5/120.0 µs，停放 60 ms 档为 290/630/210，jsonrpc_c4 则为 462.8/470.2/470.2，常驻较 R89 +138 KiB；这不是全胜或当前板测。../examples/profile.rs:22–122、191–298、350–444 分开计时与单次操作计数是优点，但 requested_bytes 含 realloc 新请求量，不是峰值，Discard 写入不等于系统调用，预解析 ID 不含完整查找，也未走停放快路径。fast_tests.rs:191–203、276–312 的 mask_date 对整个响应做有损文本和行重组，不能称为任意文件逐字节相同；让它只遮时间字段，原样比较二进制和行尾，并补完整注册、短写、过期路径，不仅是 :389–462 注入的待写状态。

<a name="h10"></a>

**H10 · 高（可变 docroot）· 静态响应不能用“小于等于”代替“等于”。** [files.rs:648–701](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/files.rs#L648-L701)、811–832 在复用时比较 dev/ino/ctime，新开时只记录描述符身份，没在发头前与本次路径快照比对；普通文件发布替换时头与内容可能来自不同版本。[http.rs:952–973](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/http.rs#L952-L973)、1149–1179、1688–1701 的两个拷贝实现都截住增长（优于 [file.c:631–703](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/file.c#L631-L703)），但文件缩短时仍以成功结束。:2729–2751 验增长/短读，不是提前 EOF。建议发送前确认同一文件及版本，有界重查；缺字节则让连接明确结束，禁止沿用。不可变 squashfs 风险较低。用可控文件适配器分别模拟发布、增长和提前结束，验响应、连接寿命及快慢路径一致；不要盲从 C。另 :719–729 与 file.c:314–320 同为秒级、同 inode 同长度重写仍可能旧 ETag；先冻结兼容模式，再评估带版本的显式新策略。

<a name="h11"></a>

**H11 · 低 · 把日期兼容写成显式策略，别留假调用。** [file.c:322–332](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/file.c#L322-L332)、351–477 用带 %Z 的 strptime；核对 [musl 1.2.5](https://musl.libc.org/releases/musl-1.2.5.tar.gz)（a9a118bb…c75e4）src/time/strptime.c:27–161 无该转换，不能把其他 libc 结果套过来。[files.rs:741–780](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/files.rs#L741-L780) 的忽略日期在此基线上有依据，但 `let _ = http::parse_http_date` 不是解析，该函数只被测试真正调用。删伪引用，条件编译或分离到新策略；304 走 ok_headers，412 不走，[docs/contracts/httpd.md:44–47](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/httpd.md#L44-L47) 末句应改。用目标镜像差分 If-Match、If-None-Match、If-Range 和日期组合，验状态及各头是否存在，不凭单独日期单测改合同。

<a name="h12"></a>

**H12 · 中 · 避免每个处理器各自解释 URL。** [main.rs:789–948](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L789-L948) 与 [file.c:877–900](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/file.c#L877-L900)、930–1043 的 alias、前缀处理、错误目标与原 URL 传递顺序不同，尤其非默认复合配置中，不能用独立功能测试推断组合。建议一次生成原始、重写、物理、错误目标的类型化视图，访问控制随处理目标重新判定，守住原始请求语义。对普通 alias、404 页面和 CGI 联合检查路由、状态、错误文字、环境与拒绝结果，默认拓扑和保配置升级分开。

<a name="h13"></a>

**H13 · 低至中价值候选 · 先分辨路径成本，后优化字符串。** [files.rs:136–208](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/files.rs#L136-L208) 最长前缀逐层回退，带多段 PATH_INFO 会多次规范化前缀与 stat；词法分支可一次生成分段边界栈，保留原始后缀和真实路径分支。:272–356 的表与 mimetypes.h 机械提取 58/59 个二元组，忽略大小写、去重后顺序相同；单跳 MIME 还会对普通成功文件做 read_link，不能直接套 [R94_HTTP_FASTPATH.md:98](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/R94_HTTP_FASTPATH.md#L98) 的系统调用数。:892–936 目录项在排序期间各带完整 Metadata，另建路径和行字符串。可只排序原名与类型再按序读取元数据（对照 [file.c:498–599](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/file.c#L498-L599)），复用行暂存，评估目录变化时序、类型未知、符号链接、非 UTF-8 和 URL/HTML 不同转义需求。逐场景数路径调用、指令、峰值及响应字节和分块；默认小目录不值得先写 SIMD 或全局文件缓存。

<a name="h14"></a>

**H14 · 中，证据缺口。** [head_cache_tests.rs:35–164](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/head_cache_tests.rs#L35-L164) 对连接复用、错误、管线和空闲有覆盖，但手工 trim / 重建停放并不证明生产 listener 的容量回落。补真实调度层循环，报告峰值、空闲及关闭后残留，覆盖快路径回退。

<a name="h15"></a>

**H15 · 中 · 列表兼容不等于点查兼容。** [bridge.rs:530–571](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/bridge.rs#L530-L571) 对带目标的 GET 只用 first() 生成签名，尾斜杠空目标还会变为无条件枚举。[ubus.c:303–326](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/ubus.c#L303-L326)、426–437、602–656 遍历每个回调，有目标时展平；[libubus.c:157–196](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus.c#L157-L196) 把空字符串和空指针区分，[ubusd_proto.c:242–273](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_proto.c#L242-L273) 和 [components/ubusd/src/server.rs:588–620](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/server.rs#L588-L620) 对空目标报错，对前缀可给多项。按字节和字段序对照零、一、多项与重名方法，勿用自动去重的 Map 充当测谎器；读列表与精确调用分开，后者不要照搬 C 的模糊归约。另 :387–414、541–557、681–744 连接失败、订阅错误码与 C ubus.c:373–424、1009–1027 存在差异（C 在总线未就绪时启动即退，Rust 懒连接）。明确服务降级契约，补总线晚起、重连和 SSE 清理门。

<a name="h16"></a>

**H16 · 中 · 计时边界不统一。** [main.rs:1365–1375](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L1365-L1375)、[bridge.rs:277–340](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/bridge.rs#L277-L340) 每次普通鉴权调用先目标查找、会话查找、访问检查再调用目标，四段各有新预算，名义 T 会分配 T + T + T/2 + T，另加连接和 HTTP，不能把 T 写成总时限。[components/ubus/src/conn.rs:509–535](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L509-L535) 在 0 时没有请求期限，C [ubus.c:565–599](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/ubus.c#L565-L599) 在异步调用上无条件装定时器，[uloop.c:336–354](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/uloop.c#L336-L354) 的 0 则排在当前时间，并非禁用；CGI 的 0 语义不能直接借用。给 HTTP 整体等待与分段限额分别命名，先保留既有相位、错误归属和远端未知完成态，不重放副作用。慢而正常的桩服务分别延迟四段，验 0、正值、远端 TIMEOUT 与本地到期。:810–967 现有桩只覆盖其中部分。:132–149 关于过期回复积存在 pending 的注释还需按 conn.rs:268–272、569–580 更新：不匹配 DATA/STATUS 已丢弃，和已缓存帧不是一回事。

<a name="h17"></a>

**H17 · 中价值候选 · 别把四轮 IPC 做成四轮字符串热点优化。** 每条普通鉴权 call 的四次同步事务外，[bridge.rs:54–71](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/bridge.rs#L54-L71)、103–149 在取还连接两端做 poll，取时占池锁。:220–236、342–385、613–626 单条已能直接编码，批次仍把编码缓冲再拷入另一 Vec 并逐项 flush；:153–177、387–414、560–572 列表还建整棵 JSON。优先比较同一批内持租约、复用有上限的编码缓冲、以借用字段生成签名；保留逐项回压和断写停止、字节与顺序，连接异常即淘汰。不要缓存访问结论；真要减少往返，另评估由总线提供带注册代次的原子解析与调用，不能单独永久记 ID。测 LuCI 普通列表/批量状态、服务重新注册及慢消费者，数往返、分配、切换、p95 和 PSS。:74–100、[main.rs:965–977](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L965-L977) 可选统计每次线性查、克隆排序重写全文件且漏报写错，不得开着测生产性能，可改周期快照和显式失败标记。[ubus.c:141–147](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/ubus.c#L141-L147) 的每次 1 ms 调度延迟不是需要移植的外部行为。

<a name="h18"></a>

**H18 · 低 · 分清桥接语义和 JSON-RPC 理想语义。** legacy 与直接调用在远端非零状态、空数据、缺省会话处理上有意不同（[bridge.rs:342–385](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/bridge.rs#L342-L385)、416–450、637–661，[ubus.c:461–517](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/ubus.c#L461-L517)、725–753），[docs/contracts/httpd.md:69–84](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/httpd.md#L69-L84) 不宜把枚举值全部写成实际能收到的错误。C ubus.c:935–957 按交付片段解码，Rust 在 [main.rs:810–828](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L810-L828) 收齐后一次按前缀解析，不能仅凭普通单段请求宣布任意分段等价。建议用同一正常 JSON 和尾部空白的不同传输切分做兼容矩阵，固定一次调用，不要复刻依赖网络分片的历史偶然行为。SSE :748–802 每条先构造 JSON 树再编码，按片写完 flush 才回总线；核实慢消费者时的通知应答延迟和退出，优先保留背压及释放，不追求与 C 的单块分界机械相同。

<a name="h19"></a>

**H19 · 中 · CGI 中继把停止原因压成一个出口。** [cgi.rs:299–312](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/cgi.rs#L299-L312)、384–421、445–531 在超时、poll/排水错误、EOF 等均可 break，已有完整头通常落到 finish；:566–673 仅凭已有长度/编码头禁用分块，不核对脚本传输完成。进程半途停止时，未知长度可能看似完整，有长度时也没有可靠的“必须关闭”状态。参照 [proc.c:192–244](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/proc.c#L192-L244)、322–328、[relay.c:151–188](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/relay.c#L151-L188)：保留头前 502、创建/执行失败 500、HEAD 及 CGI 外部环境，**别把上游中途失败仍结束请求当成功合同**。建议独立终态枚举，区分直接子进程完成、允许的 EOF、预算耗尽和转发失败；已发头不再追加错误页，未证实完整则不复用。:890–936 的慢读测试只验耗时，补头后正常、提前退出、超时、空闲、TLS、分批恢复，查响应完整性、子进程与下一请求。:62–66 的 guard 只负责直接子进程，不宣称清理任意后代。

<a name="h20"></a>

**H20 · 低至中价值候选 · CGI 小块解析和生命周期。** [cgi.rs:582–659](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/cgi.rs#L582-L659) 每行从首部 drain 并收集新 Vec，移尾部，再有损转字符串并分别复制键值；同一读块内多行时搬移量是剩余尾长之和。改成滚动偏移、跨块只保存不完整区域、共用一段头和切片范围，保持 64 KiB 仅计头部、逐行顺序、同块正文与差错页。注意 [proc.c:203–225](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/proc.c#L203-L225)、[uhttpd.h:230](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/uhttpd.h#L230) 的状态文字最多 63 字节，utils.c:248–267 的空白规则也不同，单独记录保留或修订。核 :837–884 临界测试外，还要测普通 LuCI 小回复，勿以极端头优化替代 spawn 成本。:300、386–399 即使没有数据也每 50 ms 检查子进程，活跃时每轮 try_wait；比较在目标内核可用时将 pidfd 纳入同轮 poll 和现状，保留后代持管道、-t 0、进程退出与输出同批可见的时序。测 wait/poll 次数、结束延迟、峰值 fd 和短请求 CPU，短任务反可能亏。

<a name="h21"></a>

**H21 · 高 · 把“不要分块”和“不要正文”分成两种决定。** [http.rs:1612–1618](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/http.rs#L1612-L1618)、1674–1702、1726–1736 的普通文件复制检查 HEAD，通用 body 和 error 不检查；[files.rs:892–936](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/files.rs#L892-L936) 目录分支也无统一约束。上游 [utils.c:42–118](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/utils.c#L42-L118)、[client.c:150–167](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/client.c#L150-L167) 和 file.c:498–599 也有类似历史行为，但与 [RFC 9110 §9.3.2](https://www.rfc-editor.org/rfc/rfc9110.html#section-9.3.2)、[RFC 9112 §6.3](https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3) 规定的消息结束点冲突。统一响应计划：禁正文、定长、分块、关闭定界四种模式；已完成头不可再改计划。HEAD 元数据仍以 GET 为准，1xx/204/304 同时守住各自头限制；OPTIONS 与空 412 不应只禁用分块却没有可判断的结束。矩阵覆盖静态/目录/错误/CGI/桥，验状态、头、实际字节和连接寿命。:1581、1595、1660 的 headers_done 是只写未读的字段，可删或真正参与状态检查。

<a name="h22"></a>

**H22 · 中 · 排水预算不是硬上限。** [http.rs:1071–1139](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/http.rs#L1071-L1139) 只在一次 drain_ready 前后完全无进展时查时钟；内层对短写和 Interrupted 连续重试。普通 transport 还可阻塞于单次写（[main.rs:1202–1207](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L1202-L1207)），[cgi.rs:534–560](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/cgi.rs#L534-L560) 另有相同逻辑。:2615–2634 的回归只覆盖首次向量写后的回退。读侧 :308–380、464–477、509–571 的 Budget 在收到超时/中断后才从“现在”算，完成最后一行也不复核时钟；:2284–2355 只限制在较宽时间带。改传同一单调绝对时刻，在每次继续尝试前判定，必要时使用真正非阻塞 transport；区分请求头、空闲、脚本和每个网络窗口预算，保留 TLS 内部待读写。用虚拟时钟和每次都前进一点的正常慢 transport 测确切边界，另测快速小包新增读钟指令。

<a name="h23"></a>

**H23 · 中 · 16 KiB 是阈值而非总内存界。** [http.rs:1180–1248](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/http.rs#L1180-L1248) 整段未发数据先并入 Vec 再排水，TLS 普通路径和明文向量短写回退都可能在原回复外再存大段。:1052–1060、2684–2768 只限制请求结束的保留量。改为有界借用切片游标，短写只推进一次，按真正交付量记账；对照 header + 大列表/批 RPC、大文件直读和 CGI 的不同路径，量在途峰值、分配与 wakeups。只在主导项是搬移时考虑减少拷贝，不要把直读已经省掉的中间缓冲再算一遍。

<a name="h24"></a>

**H24 · 低至中，小改组合。** [http.rs:1414–1526](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/http.rs#L1414-L1526) 每条块大小、块间 CRLF、尾行都 take 走 Vec，Option 还留着永不产生的 None。把行暂存留在解码器内，直接返回长度或分类，保持跨 WouldBlock、EINTR 和总头预算，复用 :2771–2987、3156–3221 的切分测试。:110–140、799–810、1855–1887 可对 CGI 常用头建立小索引、消除重复整段 URL 解码和逐字符 format!，前提是第一次出现顺序、原始值及错误响应可证。:577–666 的 8 字节 SWAR 不跨字节进位，已有相邻两字节穷举；先在 A53 量短头标量、现状与长头 NEON 的阈值，含尾部、冷 I-cache 和分支，不为 SIMD 重写整套协议。:224–260、924–933 继承 [client.c:373–384](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/client.c#L373-L384)、534–562 的旧浏览器关连接规则，现代 Safari 也受影响。它有可观察成本（HTTPS 重连），只能在独立策略和真实浏览器回归下变更。:757–915 与 client.c:216–270、438–567、714–731 的行、非文本字节、连接 token 和错误页语义也不是全等；统一保守判定，保留已有防护，不以复刻上游为目标。

### logd：保留可见的环语义，避免把读操作变成整环搬运

路径相对 `components/logd/src/`；对照 [ubox 6f78fa49 的 log/](https://github.com/openwrt/ubox/tree/6f78fa496bf36c55864a41e353df7d13f04b1077/log) 和 [25.12.6 log.init](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/system/ubox/files/log.init)。启动、降权和重新注册依赖 procd、账号与 ACL；`logread` 仍为 C，[logread.c:246–281](https://github.com/openwrt/ubox/blob/6f78fa496bf36c55864a41e353df7d13f04b1077/log/logread.c#L246-L281)、391–424 需要 STATUS 带 fd 及逐条自描述的 blob，不约束一次 write 几帧、怎么组织索引。:120–220 文件模式还有逐条 fsync，存储慢时别把客户端成本算在 daemon 上。udebug 按 [docs/contracts/logd.md:36–39](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/logd.md#L36-L39) 排除。

<a name="l1"></a>

**L1 · 中 · 断线能恢复，不等于总线晚起也能收日志。** [main.rs:707–761](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/main.rs#L707-L761) 绑定输入后首次连接失败直接退出，:603–656 的离线接收只在此前成功过才有。C [logd.c:260–279](https://github.com/openwrt/ubox/blob/6f78fa496bf36c55864a41e353df7d13f04b1077/log/logd.c#L260-L279) 和 [libubus.c:395–432](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus.c#L395-L432) 初连失败仍在循环中重试；[log.init:33–42](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/system/ubox/files/log.init#L33-L42) 的 respawn 不保留进程内环。即使进入重连，:290–307、635–646 连接和 5 秒注册同步占主循环，1 秒重试节奏不是最大接收停顿。建议统一初始与失联状态机，分片推进注册；区分可重试连接错误和对象冲突，验证总线晚起、延迟注册、首段日志和旧流释放。另应与上游分别明确账号解析不可用时如何守住最小权限，启动门应核实际身份，不只检查 PID/对象。

<a name="l2"></a>

**L2 · 中 · 文档把下限写成上限。** [docs/contracts/logd.md:47–55](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/logd.md#L47-L55) 说 1 MiB/流、4 MiB 合计。[main.rs:120–130](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/main.rs#L120-L130)、234–244、405–419 实为单流 max(1 MiB, 3R)，合计 max(4 MiB, 单流)，R 为配置环字节数；例如 2 MiB 环是 6/6 MiB，:821–832 已有大环测试。直接启动默认 16 KiB、stock init 缺省 64 KiB 都仍适用 1/4 规则。64 个 pipe 若都调到 256 KiB，名义容量共 16 MiB，另有队列 capacity，**不是启动即占这么多**。:421–426 允许调节失败，:883–891 测试却必须成功，:971–1002 又依赖默认管道小于固定批次。分能力探测和强制小管道正确性门，报告有效容量和内核页，明确历史读与实时流是否共用扩大的预算。

<a name="l3"></a>

**L3 · 中 · 非流式读明知不能发送，仍先构造整份回复。** [main.rs:459–490](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/main.rs#L459-L490) 在 reserve_exact、第二次遍历和编码后才检查 [components/ubus/src/msg.rs:7](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/msg.rs#L7) 的 1 MiB 减 16 字节。[frame.rs:33–48](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/frame.rs#L33-L48) 每条表占 96 + pad4(size) 字节，最小记录在环内只占 36 字节。应在第一遍用有界累加，超过即返回同样状态，不发半条 DATA，不丢对象。保留 tools/r83_logd_oversize_read.sh:107–122 的可恢复性检查，再验构造次数与峰值；小环收益有限，大环能消去整个无效回复及一遍全表。

<a name="l4"></a>

**L4 · 高潜力 · 只读最近少数记录不需要两次扫描全部历史。** [ring.rs:177–192](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/ring.rs#L177-L192) 逐个还原再过滤，[main.rs:405–444](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/main.rs#L405-L444)、459–474 分别预估和编码。保留现有 u32 过滤规则，按 ID 回绕分成最多两段单调范围，每段二分定位后只遍历命中项；无需假定 ID 连续，也不增加每条索引。全量查询直接顺序迭代，短环比较分支成本。2 MiB 环即使只按 128 字节槽估算，也有约 1.6 万槽，取最近 100 时有两个数量级的**候选检查数**空间，不是 CPU 加速倍数。对缺省、0、负数、ID 回绕和混合淘汰逐帧验证；A53 上按 R、命中条数测 cycles/read、L1D refill、构造次数及 logread 端到端延迟。

<a name="l5"></a>

**L5 · 低 · 空环和溢出不是可靠的 C 规范。** [syslog.c:49](https://github.com/openwrt/ubox/blob/6f78fa496bf36c55864a41e353df7d13f04b1077/log/syslog.c#L49)、195–218、304–325、328–355 的 current_id 是 signed int，calloc 后首次读取也可能看到零哨兵；Rust 明确为空并以 u32 回绕。[ring.rs:497–528](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/ring.rs#L497-L528) 证明的是自身定义，不是 C 在有符号溢出后仍有相同行为。独立内存模型按 32 字节头、4 字节对齐、两套推进规则复算 ring.rs:415–429 的 35 条和 [tools/r83_logd_ring_wrap.sh:39–53](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_logd_ring_wrap.sh#L39-L53) 的 320 条，末态分别保留 ID 21–34、293–319；中间前缀存在零尺寸哨兵差异，末态相同不证明全过程。模型只记录偏移、大小及 ID，不模拟对象字节，不能代替运行。建议用逻辑有效记录不变量判定，逐前缀验可达性、非重叠与实际输出，不要求复制哨兵和未定义行为。普通 syslog 的字节保留、LOCAL7、时间戳剥离顺序应保留（ring.rs:200–249、syslog.c:146–192）；kmsg 另见 L6。

<a name="l6"></a>

**L6 · 中，风险 · 输入源与字段选择。** [main.rs:493–503](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/main.rs#L493-L503)、528–569 的 1023 输入字节限制在 write 和 datagram，kmsg 却读到换行才交给环，最终只受 arena 限制；未完成行每次从头找换行，读到 EOF/错误没有移出轮询。普通真实内核与可选文件输入要分开验证，不假定板上会发任意长行。保存扫描游标、明确定义超长记录策略和 EOF 状态，测试完整帧能否被不变的 [logread.c:246–263](https://github.com/openwrt/ubox/blob/6f78fa496bf36c55864a41e353df7d13f04b1077/log/logread.c#L246-L263) 消费。另 :373–395 对同名有效字段取最后，:496–499 先按名选再验型，C [logd.c:95–120](https://github.com/openwrt/ubox/blob/6f78fa496bf36c55864a41e353df7d13f04b1077/log/logd.c#L95-L120)、165–188 与 [blobmsg.c:199–233](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/blobmsg.c#L199-L233) 取首个类型正确的同名项。把策略放在公共解析层，并验实际写入次数、ID 与读窗。

<a name="l7"></a>

**L7 · 中价值候选 · 批量、共享和尾延迟。** 不把 [main.rs:8–12](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/main.rs#L8-L12) 的“零分配、每流一写”当绝对承诺。[ring.rs:64–71](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/logd/src/ring.rs#L64-L71)、167–169 的 offsets 会增长，main.rs:339–371 有批缓冲，存在订阅时每条又经 [components/ubus/src/conn.rs:937–951](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L937-L951)、blob.rs:212–221 新建 BlobBuf；:153–174 在部分排水后追加时前移整个余量。建议先复用通知头、以不可变批块和各流游标代替重复排队拷贝，保留逻辑积压按流计费、慢读淘汰、oneshot 完成时点、同一轮事件归属和 STATUS fd；单线程用有界块池，避免慢流钉住大块及额外引用计数。:528–551 的 256 上限是每轮数据报，不是一次系统调用；实测持续突发再比较小批 recvmmsg 和单包，权衡缓存占用与 :331–335 的 4 次空转。按 0/1/8 流、含订阅、慢读、稀疏及突发，测 syscalls/条、p99、丢失、物理页、关闭后回落；frame.rs:115–182 的模板与通用构造器比较很好，但还要保留独立 C 客户端。

<a name="l8"></a>

**L8 · 中（旧包）· 切换时保留 logread 的设计没有落地。** [docs/decisions/0008-replace-logd-with-rust-and-own-ubus-library.md:23–24](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/decisions/0008-replace-logd-with-rust-and-own-ubus-library.md#L23-L24) 要保留文件/远程实例。[packaging/openwrt/owrt-logd/files/owrt-logd-switch:21–40](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-logd/files/owrt-logd-switch#L21-L40) 停整个 log 服务，[owrt-logd.init:20–40](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/openwrt/owrt-logd/files/owrt-logd.init#L20-L40) 只起 daemon；对照 [log.init:44–112](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/system/ubox/files/log.init#L44-L112)，原本已配置的两个输出和挂载触发不在新集合。还有与 H8 相同的提前退出问题。优先复用原 init 并只换程序，验证切换及失败后原有输出继续。packaging/image/native-25.12.6.json:23–27 原位替换不走这条旧路径。

<a name="l9"></a>

**L9 · 证据。** 重算 [docs/reviews/r93-logd-device-baseline.json:31–416](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/r93-logd-device-baseline.json#L31-L416) 的 24 项，按每侧四轮中位，syslog_128 主体 CPU C/R89/235a50bf 为 32.3/8.5/7.2 µs，log_read_100 为 808/420.5/389.5 µs。[R94_LOGD_DEVICE.md:3–27](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/R94_LOGD_DEVICE.md#L3-L27) 的另一候选 08c833fd 是 5.65/121.00 µs，仅两项，原始逐轮样本未入库；与 [r93-logd-span-oracle-screen.json:1714–1741](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/r93-logd-span-oracle-screen.json#L1714-L1741) 的 Oracle 八读者实验不是同一轮，也不是发布 ELF 4ae52b25。docs/contracts/logd.md:43、56、70 与 tools/r93_logd_fixed_corpus.md:1–24 所引完整 Python 驱动/参考目录不在树中。现存 tools/r21_logd_reconnect_check.sh 验已连接后重启而非 L1 冷启动；r25_logd_stream_probe.sh:42–67 按进程名匹配且最后只打印比较结果，不是硬门。r83_logd_ring_wrap.sh:107–134 有写错误与非空保护，但应再断言两侧每个客户端退出码、短窗数量与逐帧时序。

### netifd：把投影正确、状态机正确和内核已生效分开

以下 Rust 相对 components/netifd/，C 基准为 [netifd cbb83a18](https://github.com/openwrt/netifd/tree/cbb83a1857407a28a63dc09412a1f209195914ef)，[package/network/config/netifd/Makefile:30–34](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/netifd/Makefile#L30-L34) 另核编译选项。docs/contracts/netifd.md 记录的是分阶段能力，不是上游支持矩阵；协议文档亦应跟随当前注册面更新。

<a name="n1"></a>

**N1 · 高（验证缺口）· 公开树不能从头跑完整套件，连子集也会被拦。** [tools/netifd_suite.sh:24–77](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/netifd_suite.sh#L24-L77) 的 33 项涉及 27 个不同脚本（r60 占七项），树内只找到 13 个，对应 19 项。缺 r49、r50、r52、r53、r55、renewal_keep、r57、r58、r62、r63、r79、r90、r91、wan_late。预检还需所有程序、两份捕获和独立 ns-exec；R93 注册验证的独立 Python 入口也不在树里。docs/reviews/r93-netifd-registration.json 的 green-interface 候选 70c71046 与发布物 e3c57715 不同。保留全门的 fail-closed，另做只按所选用例检查依赖的开发模式，缺件明确记未跑；提交脱敏合成状态、入口和带程序摘要的结果。tools/netifd_test_ns.sh 涉及内核操作，本轮没有运行。

<a name="n2"></a>

**N2 · 中（证据边界）· 对拍后输出相等，未必说明输入状态是自己复现的。** [examples/devstatus.rs:27–69](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/examples/devstatus.rs#L27-L69) 导入已有设备字段和桥成员；[ifstatus.rs:57–120](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/examples/ifstatus.rs#L57-L120)、165–211 复用列表顺序、状态、设备、错误及 uptime 等，并自行简化 ULA 分配、把静态 DNS 放到 proto_ip。这是对投影的条件验证。应另从同一 UCI、内核初态和协议事件独立启动双方，按时序对照 netlink、resolver、ubus 与 hotplug。[sysprobe.rs:20–106](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/examples/sysprobe.rs#L20-L106)、130–163 的 linkinfo 失败也可能只打印，不能用末行 ok 代替逐项断言。profile.rs:73–160、179–271 的最后一项查找、回环计数器和无线 JSON/blob 对照不含真实 DSA 或重载事件；标明规模与命中分布，不外推整机。

<a name="n3"></a>

**N3 · 正向证据。** [src/clock.rs:7–20](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/clock.rs#L7-L20) 对齐 [system-linux.c:3795](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/system-linux.c#L3795) 的 CLOCK_MONOTONIC，不要求照搬 dummy 时间基准；:27–35 的非倒退检查未覆盖租期、挂起及恢复后的事件顺序。

<a name="n4"></a>

**N4 · 高 · 把项目选择写成 C 的行为，会掩盖迁移时接口集合变化。** [docs/contracts/netifd.md:165](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/netifd.md#L165) 与 [src/config.rs:632–653](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/config.rs#L632-L653) 说 disabled 的 1 和 true 都跳过。[config.c:138–175](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/config.c#L138-L175) 直接比较字符串 1，未走通用布尔转换；在这个基准中 true 不是同义写法。没有 proto 时 Rust 也直接丢段（:1008–1013 已固化，docs/contracts/netifd.md:171 已标为有意偏离）；C 在 [interface.c:850–860](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface.c#L850-L860)、[proto.c:635–654](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto.c#L635-L654) 缺省为 none。另 config.rs:401–426 支持独立 bridge 设备的旧 ifname，不等于 config.c:84–136 的接口内 type bridge 创建。迁移后可能找不到接口或桥。先在镜像适配检查里明确报出受影响的段；不要为复刻 C 静默把标为 true 的禁用接口打开。把有意保留的安全策略与兼容模式分开，按缺省/显式 none、独立/内嵌桥、三种禁用写法核对对象、自动启动、桥成员及回滚。

<a name="n5"></a>

**N5 · 高（非默认写法）· 同一份 UCI 在两条路径得到不同的启动、选路和 DNS 语义。** [config.rs:189–235](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/config.rs#L189-L235)、747–765 把列表拼成标量、允许 yes/on/enabled、其余未识别值归假，用十进制整数读 metric、ip4table、ip6table 等。[uci/blob.c:22–134](https://github.com/openwrt/uci/blob/66127cd76c5d0bd46d5a90302cc6110f53a4e2f8/blob.c#L22-L134) 对标量跳过列表，布尔仅接受四种写法，其他缺省，整数 base 0；[interface.c:858–880](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface.c#L858-L880)、920–931 的 auto/peerdns 缺省真，表名另走系统解析。例如 auto=off 在这里会停而 C 按缺省启动，metric=010 是 10 对 8。:959–974 的单边断言不能裁决兼容。借用 :713–728 的类型感知处理，表名复用 rt.rs；规范化一次供初始、变更检测和脚本投影共享，按缺省、列表、前导零和命名表对拍实际内核路由、resolver 与 reload 事件。另 config.rs:792–796 保留 UCI 默认严格（[components/uci/src/context.rs:78](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/context.rs#L78)、[components/uci/src/parse.rs:772](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/parse.rs#L772)），[config.c:553–578](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/config.c#L553-L578) 明确关闭；不建议无条件改松，先验证可跳过语法错误时的部分加载与旧配置保留。

<a name="n6"></a>

**N6 · 高（有相应配置时）· 打印警告不是迁移成功。** [config.rs:29–38](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/config.rs#L29-L38)、363–385、401–418、863–896 所接受的模型不能表示策略规则、bridge-vlan、独立 802.1q、bond、alias、neighbor 等；[config.c:408–551](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/config.c#L408-L551)、602–675、786–826 还综合 procd 提供的接口/设备和板级数据。[packaging/image/native-25.12.6.json:30–34](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/native-25.12.6.json#L30-L34) 替换的是系统 /sbin/netifd，不是只供测试的独立解析器。优先在升级/保留配置前检测实际使用能力，明确阻止不支持的组合或整体选原程序，不混用两个管理者。以多表、带桥 VLAN 的交换端口、别名和邻居各做一次冷启/重载/删除，从配置、内核和 ubus 三面验；不要把目标样机的简单配置推广到通用固件。

<a name="n7"></a>

**N7 · 中 · 静态设置与动态协议处理分叉。** [config.rs:654–700](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/config.rs#L654-L700) 对 gateway 无条件解析，[main.rs:1940](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L1940) 起处理静态网关；动态侧 :2569 起有地址族前置条件。[proto.c:411–478](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto.c#L411-L478) 要相应地址数非零，且会校验独立 netmask、broadcast、ptpaddr、ip6deprecated、ip6prefix；Rust 对后几项能保留 raw，不代表已应用，main.rs:120–130 的变更名表也不全。config.rs:291–329、928–936 主动拒非连续掩码，[utils.c:80–104](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/utils.c#L80-L104) 用前导一长度，建议保留拒绝但标出偏差。分离语义校验与内核计划，逐族检查无地址/有地址、错误类别、前缀委派和弃用寿命。route valid 另有细节：config.rs:613–619 只警告，interface-ip.c:504–508 与 ubus.c:656–657 设并显示剩余秒数；:1828–1852 的过期扫描只巡 proto_ip，不能推断 C 必然自动删除 config_ip 静态路由。

<a name="n8"></a>

**N8 · 中价值候选 · 同一配置被多次解释和存储。** [config.rs:766–787](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/config.rs#L766-L787) 对所有项复制 raw，对未知项再次线性检索、切词和复制到 extra；实际脚本走 [main.rs:2051](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2051) 的 raw。main.rs:154–184 每个候选名扫描并分配临时 Vec，保留顺序的单份原值加小索引即可；先确认公共 extra 使用方和派生相等语义，避免改变同值重载，保留 :804–826 的脱敏。O(k²) 最坏构造可降到 O(k log k) 或顺序单遍按类型派发；少量选项用线性查找或更好。只测启动/重复 reload 的分配、临时峰值和事件，不计入转发收益。

<a name="n9"></a>

**N9 · 中（验证缺口）· ethtool 布局并没有被所指 ABI 门覆盖。** [ethtool.rs:1–5](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/ethtool.rs#L1-L5)、76–116、155–202 手算 LE 偏移；[tools/check_abi.sh:10–20](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/check_abi.sh#L10-L20) 只编 [tools/testsrc/abi_assert.c:1–166](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/testsrc/abi_assert.c#L1-L166)，查 ifreq 但无 ethtool_link_settings、features 或 rtnl_link_stats64。独立从 Rust 常量、生成表及 [system-linux.c:106–168](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/system-linux.c#L106-L168) 取值，对 Linux 6.12.121 的本地 UAPI 生成 179 条 C 静态断言，gcc -fsyntax-only 通过：23 个计数器偏移、57 个 ARPHRD、79 个模式位、6 个命令、14 个布局/常量。非目标 SDK、非 ioctl 执行。建议这组断言由交叉构建硬门承担，另比对生成文件内容，避免工具把 25.12.5 固定写在新版产物上（tools/owrt-tools/src/generate.rs:141）。

<a name="n10"></a>

**N10 · 低 · 不要把 C 生成器的盲区变成通用硬件限制。** [system-linux.c:3214–3238](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/system-linux.c#L3214-L3238) 的 23 个名字次序与 [ethtool.rs:327–380](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/ethtool.rs#L327-L380) 一致；netdev_types.rs 的 57 项与回退 none 也一致。但本地 UAPI 的 89 个带速率/双工的枚举中，ethtool_modes.rs 只列 79 个。缺的 10 个模式名都含下划线，如 10baseT1S_P2MP 和 100000baseLR_ER_FR，正是 [生成器:38–40](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/make_ethtool_modes_h.sh#L38-L40) 不匹配的类型。不是样机漏报的实证。保留现有 ubus 顺序和 :268–294、486–499 对应 system-linux.c:3045–3085 的历史流控标签；内部用方向清晰的位集，新增能力另有版本化字段或决策记录。对照驱动真实协商与旧客户端，不复刻 C 的取块边界错误，:188–202 的整块尺寸修正合理。

<a name="n11"></a>

**N11 · 高潜力 · 批量设备快照，不缓存活计数。** [main.rs:4708–4722](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L4708-L4722) 已将 23 次文件读取换成一个 RTM_GETLINK 请求，失败降级，值得保留。:4887–4923 的全量查询仍每设备往返一次、克隆名字再线性找设备；[device.rs:405–409](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/device.rs#L405-L409)、657–665 每个 DSA 端口还扫一遍目录查 ifindex。D 个设备、P 个端口最坏 O(PD) 文件查找。尝试全量时一次分段 link dump 建本请求的 ifindex→名字、名字→计数器索引，单查保留旧路径，检测中断/重名/缺属性后回退。:680–699 有序 Vec 先试大规模二分；小表线性更可能划算。main.rs:4738–4749 仅桥需附加排序，可借用其余设备，按 [bridge.c:1088–1142](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/bridge.c#L1088-L1142)、1455 的名字序和隐藏规则，不是 device.rs:606 的“配置顺序”。测系统调用、回复耗时及长尾；用改名、热插拔、同名重建、桥和多端口逐次对照，不能跨请求复用实时值。数量级空间是目录打开次数，不是全路径吞吐。

<a name="n12"></a>

**N12 · 中价值候选 · 有事件时先少做工作，再省字符串。** [main.rs:1295–1352](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L1295-L1352) 的重新扫描对每个已知设备重读整组设置并逐个取 conduit，:3950、3995、6061 等多处触发。[device.rs:175–193](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/device.rs#L175-L193)、222–335 逐文件构路径、动态缓冲、读到 EOF、trim 后再复制；[ethtool.rs:87–150](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/ethtool.rs#L87-L150)、237–258 为三组掩码和各模式名分配，:155–177 每次查整张特性名表。优先同一轮事件按代合并、用已返回的 link 属性，缺省才补查；对外部 sysctl 变更保留全量校准。随后用栈/复用路径和借用切片、预生成带后缀模式字符串，特性索引只在同代设备上复用，不缓存特性值。比较 syscalls/事件、临时字节和 A53 数据缓存缺失；保持 CLOEXEC、字段缺省、原始值恢复、收敛时点和失效恢复。

<a name="n13"></a>

**N13 · 高 · IPv6 ip6hint 未按申请长度对齐。** [interface.c:909–914](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface.c#L909-L914) 先清除低 64−length 位；[config.rs:712](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/config.rs#L712)、[main.rs:3260–3274](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L3260-L3274) 原样传十六进制数。[ip.rs:84–86](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/ip.rs#L84-L86) 假定已移位，:116–136 只对无指定位置的分支对齐，:236–240 直接 OR。正常 /56 内申请 /60，hint=11（十六进制）时，块宽 16 个 /64，C 起点 0x10，Rust 可在 0x11 成功放置；这不是 /60 边界，已报告分配、局部地址及留给相邻接口的空间不再一致。:522–540 仅覆盖已对齐和完全放不下。把合法长度、块大小、规范化起点做成一个构造器；对 /48 到 /64、每种低位余数、排除段、两接口冲突和续租验证对齐、包含、不重叠、首地址及实际路由。保留对越界移位的防护，不照搬 C 对极短前缀的整数假设。

<a name="n14"></a>

**N14 · 中 · 排序键、续租保留键、通知键并不一致。** [interface.rs:91–102](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/interface.rs#L91-L102)、152–178 将自定 flags 当排序权重，未编码地址族，且 MTU/PROTO/METRIC 的相对次序不同于 [interface-ip.h:19–56](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.h#L19-L56)；[interface-ip.c:560–585](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.c#L560-L585) 在同掩码及 metric 下按含族的 flags 倒序。无显式标志的双栈默认路由在 C 是 v6 在前，Rust 的全零 source 短的 v4 在前。[main.rs:2695–2734](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2695-L2734)、2770–2777、5417–5462 用另一套更窄的键决定是否产生更新，遗漏地址的族内序号/offlink 和路由 flags；interface-ip.c:539–550、644–661、830–850 在键变化时记更新。一次仅重排同族双地址的成功续租可漏掉 updated 和相应 ifupdate（main.rs:4686–4697）。分开定义“外部排序/身份键、可复用内核项、内容相等”，测试重排、显式同值 metric、双栈、只换网关、只延长租期，同时比对内核写入与事件。不要反过来让每次续租都重发。

<a name="n15"></a>

**N15 · 高（跨组件）· 配置元数据不能只参与变更检测。** netifd 的接口配置、ubus 状态与 fw4 的接口归属之间存在缺口，尤其是非默认归属的静态接口。检查配置→接口模型→状态→规则输入的全链契约；不得把单个组件能读写该字段视为贯通。补齐初始、重载、撤销及来自协议的同名信息的优先级，以离线合成拓扑核对预期归属；上线前不支持的组合应停止迁移。本项只列防御性结论，不在公开文档展开触发细节。

<a name="n16"></a>

**N16 · 低至中价值候选 · 有序结果不需要逐个堆分配。** [interface.rs:154–178](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/interface.rs#L154-L178) 同前缀/metric/flags/表时，一次比较构造 2 或 4 个 Vec；[main.rs:2600–2633](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2600-L2633)、2695–2712、2858 对同组路由反复线性找键、删、排序和双向比较。先用固定字节/族标签的借用键，按通知次序执行外部动作，用独立的有序索引归并旧新集合，避免为加速而提前改变事件次序及重复项语义。最坏 O(n²) 比较可收至 O(n log n)，小表保留无分配线性路径。interface.rs:315–337 的 IpText 也可扩至 :388–397、427–432、451–469、595–609 的字符串。[ubus.c:517–525](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/ubus.c#L517-L525)、607–616、669–676 每列表读一次时间；Rust 按项读，跨秒可能不同。用受控时钟确认寿命与状态投影，再测 1/4/32/128 路由续租分配、cycles、净 netlink 次数和 p99。

<a name="n17"></a>

**N17 · 低 · 分配算法契约是优先级、间隙与输出序，不是链表。** [ip.rs:48–59](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/ip.rs#L48-L59) 逐个插头可换成 fresh 逆序后一次拼接；:116–137、189–224 复制带名称和 class 的请求、线性找空位并插入。先借用下标存放位置，用预分配 Vec；多接口确有代价再试按块大小的可用区间索引，仍按 [interface-ip.c:1164–1244](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.c#L1164-L1244) 的指定位置优先、长度/权重/名字和失败降级规则。保留 :309–396 的首地址、续租及多回调顺序。小网无理由上复杂分配器。

<a name="n18"></a>

**N18 · 低 · 诊断接口。** [logging.rs:13–65](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/logging.rs#L13-L65) 的 atoi、上限和普通优先级对应 [main.c:65–80](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/main.c#L65-L80)、368–375，但没有 L_CRIT 或 :120–136 的 udebug 路径；配置失败的 [main.rs:531–534](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L531-L534) 是 Warning，级别 0 时没有 C 的关键日志。main.rs:6630–6678 未接受 -d，多个缺参走默认，未知参数返回 2；C main.c:291–307、341–381 返回 usage=1。对脚本应明确支持项，误传路径不能静默改用默认值，测试 stderr/syslog、缺参、退出码和是否启动；lib.rs 与二进制重复编入投影代码时测试计数按用例去重。

<a name="n19"></a>

**N19 · 高 · 改一条静态路由的协议号可能完全不生效，改另一字段又会重装全部。** [config.rs:605–612](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/config.rs#L605-L612) 记录 proto 值和 PROTO 位，[main.rs:686–705](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L686-L705) 用 route_key 判断是否替换；:5402–5415 的十元组含位不含值。两次配置均显式指定不同有效协议号，其余相同，不进 replace_config_routes，状态与 [sys.rs:460](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/sys.rs#L460) 的内核参数仍是旧值。若改网关，:825–840 又删除并重装同接口全部项，不是 docs/contracts/netifd.md:145 所说的仅变化项。[interface-ip.c:842–869](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.c#L842-L869) 把 proto 当非键比较，且失败记 failed；:774–803 的 Rust 初装只置 enabled，原样 reload 未必会重试。改成身份键匹配、内容和失败状态决定动作，按顺序对拍只改 proto、网关、增删、临时失败后原样重载；旁路未改项不应看到删除窗口。保留 C 的 NODEV 特例：:746–767 目前对无接口路由也继承 loopback 的 metric/table，C :526–532 跳过。

<a name="n20"></a>

**N20 · 中 · reload 的拒绝语义已换，注释仍许诺原子保留。** [main.rs:513–552](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L513-L552) 写存在错误则整体拒绝，但 [config.rs:182–186](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/config.rs#L182-L186) 明示 errors 预留，静态地址错误在 :654–700 进 warnings/static_error，:1897–1905 在接口已重设后才失败。[docs/contracts/netifd.md:166–171](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/netifd.md#L166-L171) 的按接口继续更接近当前行为。真正的 package 加载失败走 main.rs:4831–4838 INVALID_ARGUMENT，C [ubus.c:42–51](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/ubus.c#L42-L51) 是 NOT_FOUND。区分“文件读取失败、翻译能力不足、单接口 SETUP 失败、内核部分失败”，按合同分别验旧链路、事件和回复，不把 OK 当所有接口可用。:529 还把接口为空当冷启动，故空配置再次 reload 会绕开 :604–609 的无线更新与清理；独立 initialized 标志更可靠。

<a name="n21"></a>

**N21 · 中 · 设备状态的恢复缺一半。** C [device.c:155–184](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/device.c#L155-L184)、718–768 在首次 claim 时保存原始值，最后 release 恢复管控过的设置。[main.rs:1339](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L1339)、1468–1541、1566–1602 先对配置设备写值，重扫又覆盖 orig_settings，:1183–1207 最后释放只有链路关闭，没有按修改掩码恢复，移除 MTU/队列长度等可能保留旧值。:1149–1160 即使找不到 ifindex 也会走到 enabled；C 至少对未解析的索引失败撤销计数。按 ifindex 和代次存“首次原值、计划值、成功写入掩码”，验证配置项删改、共享设备最后释放、同名换设备、晚到链路和外管无线；不能把前一代的原值写回新设备。mtu6 的已测冷启动结果不能证明所有运行中修改都可跳过。

<a name="n22"></a>

**N22 · 中，风险 · 引用计数可以终止递归，但不会自动解环。** [sys.rs:758–776](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/sys.rs#L758-L776) 和 [main.rs:1108–1148](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L1108-L1148) 对同命名空间互为 iflink 的 veth 会形成 A→B→A，A 首次外部 claim 后计数 2，释放外部持有只降到 1，:1183–1195 不再释放 B，:1058–1080 的未用对象判断又把两者视为有效。[device.c:189–211](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/device.c#L189-L211)、718–764 的上游模式也需检查，不是 DSA 普通父子链的结论。区分父依赖与对等链路、在建边时去环，保留真实父设备启动次序；验正常 veth 反复 up/down 后计数、设备状态和共享 DSA 释放。

<a name="n23"></a>

**N23 · 中（扩展协议）· 公告支持不等于状态机执行。** [proto.rs:172–175](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/proto.rs#L172-L175)、193–194 解析并上报 no_device/init_available；[main.rs:1646–1650](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L1646-L1650)、1755–1789、2067–2086 实际以有设备和可解析的索引作为启动前提。[interface.c:653–669](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface.c#L653-L669)、1142–1164 有无主设备的独立分支。明确拒绝不支持的处理器或履行能力位，验证单独依赖协议回调的接口可达 SETUP、命令参数、状态字段缺省和撤销。docs/contracts/netifd-proto-shell.md 开头的旧阶段描述应与 main.rs:2104–2248 的实际八动作面分版。

<a name="n24"></a>

**N24 · 中价值候选 · 避免重载放大。** [main.rs:529–552](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L529-L552) 先深拷贝旧 Config 再换新，:621–669 又克隆、逐名查找、每次新增重新排序；:1408–1541 两轮设备克隆与逐桥全扫，:1668–1761 逐接口再次全扫。先通过解析后再 move 旧值，仅异步清理的协议保留原始配置；一次有序差分、按需设备增量和定点补查，禁止改变 carrier 被观察的时点（:1772–1779 已记录时序代价）。:304–340 的每次前缀投影跨所有接口找归属，整表查询可建一次临时反向索引，保留接口内排序与全局首地址顺序的区别。小规模先去不必要 clone，再以单桥/多桥、无变化/仅 DNS 变化、载波与重载并发实测 alloc、系统调用及事件顺序，不重写整个 owner loop。

<a name="n25"></a>

**N25 · 高 · 增量续租可能清掉未提及的委派前缀。** [main.rs:2342–2410](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2342-L2410) 为 keep 保留旧 IP 集，却在 :2525–2562 无条件构造新的 delegated 向量，:5702–5747 全量替换当前所有者的前缀，必要时触发下游撤回。C [proto-shell.c:527–560](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto-shell.c#L527-L560)、[interface.c:1238–1249](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface.c#L1238-L1249) 和 interface-ip.c:1770–1792 在已 UP 且有 L3 的 keep 更新不推进旧集合版本，未提及项仍在；而且只有 !keep 分支才读 ifname，和 [docs/contracts/netifd-proto-shell.md:130–134](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/netifd-proto-shell.md#L130-L134)、Rust 不同。按 (上游、网络地址、长度) 合并更新，单独处理全量撤回，保留回调顺序。测试正常双栈 PD 后仅补 DNS、重复某个前缀、同一 ifname 的增量、无 keep 的全撤回，对照 assignment、null route、首地址和 ifupdate。若实际 handler 从不发 keep，只是扩展路径；不能说发布机已丢前缀。

<a name="n26"></a>

**N26 · 高（L3 改变时）· 更新和清理使用的设备身份不一致。** [main.rs:2367–2397](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2367-L2397) 即使 keep 也用通知名或配置主设备，:2684 把新索引传给旧集合清理；:2767–2790 只有 SETUP 完成才更新接口 l3_device，已 UP 时只换 IP 集。旧 L3 仍在且与新 L3 不同，状态、resolver 与清理可能指向不同设备。:2347–2353 还把 address-external 当查找提示后丢弃；[proto-shell.c:530–561](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto-shell.c#L530-L561) 会传给 [proto.c:103–117](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto.c#L103-L117)、480–501，interface-ip.c:713–746、1670 起避免代管外部地址。按 interface.c:1013–1035 的可观察结果，先记录旧代已装项及所有权，再准备切换、清旧、更新所有状态；设备消失/名字复用不能删错代。对拍保留旧链路的切换、同名新索引、外部配置和失败回退，分别看旧新两侧与公开状态。

<a name="n27"></a>

**N27 · 高（设置接口 metric/表时）· 动态路由列表漏了缺省继承。** [main.rs:2593–2599](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2593-L2599) 网关分支应用接口值，但 :2617–2635 从 [proto.rs:1309–1360](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/proto.rs#L1309-L1360) 读 routes/routes6，未走 :241–255 的 set_route_info 就比较、下发；sys_route :6599–6627 回退主表。C [interface-ip.c:325–340](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.c#L325-L340)、526–532 对有设备路由统一补值。另 :916–927 的 IP 重载会再补，导致冷启动、只改 metric、下次续租可能来回切换。先在解析后统一补缺省再算键，分清显式值、自动继承和 NODEV，核对首次、变更、原样续租及撤销的路由表与 netlink 序列。非主表的策略规则与 IPv6 上下游 MTU 传播（C :1037–1066、1674–1766）也需单列能力，不用一条路由安装成功替代选路验证。

<a name="n28"></a>

**N28 · 中，风险 · 生命周期内核副作用并不由 status 唯一决定。** [main.rs:2276–2297](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2276-L2297) 注释明确沿袭 C 在协议撤回时留下部分 IPv6 offlink null route 的行为（[interface-ip.c:702–743](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.c#L702-L743) 到新地址分支才切换 v6），但删除后原地址已不在新集合，后续完整 down 是否还能找到该路由需独立验证。不要把 C 的失误当兼容要求；记录本代所有权，证明没有共享引用后清理。:3024–3058 显式接管子网路由，同样应检查旧值与 metric 更换后的撤回。:3259–3414 还在每次调用重复提交所有父路由和有效地址，先按事件记录实际重复写次数，成功且代次、绝对截止、键与依赖均不变才跳过；保留失败重试、旧父撤回和 :5665–5698 的地址弃用窗口。对拍每一步，不只最终快照。

<a name="n29"></a>

**N29 · 高 · 原接口下线再上线，静态路由可能只存在于状态里。优先修。** [main.rs:746–767](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L746-L767) 生成 enabled=false，:774–803 初次安装后置真。下线时若仍可取得设备索引且撤路由成功，:4456–4482 删除的是克隆列表对应的内核项，:4529–4538 只在两份 IP 集合中重置 proto_ip，原 config_ip.routes 的 enabled 仍为真。若对象和配置路由未重建，再次上线 :1848、1981、2797 的 apply_config_routes 会跳过旧项（:2810–2822 是失去租约后回到 Setup 的路径），[interface.rs:416–424](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/interface.rs#L416-L424) 却仍可显示该路由。C [interface.c:312–315](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface.c#L312-L315)、[interface-ip.c:1634–1652](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.c#L1634-L1652)、1731–1735 同步关闭两份集合。建议分开目标启用、已装代次、上次失败，撤销同步更新实际状态；在同一对象上做正常静态接口 down→up、DHCP 租期丢失再获、设备换代，逐步核对 ubus、内核和事件，不能用重启后成功代替。

<a name="n30"></a>

**N30 · 高（运行时接口）· 动态对象寿命方向相反。** [main.rs:3957–4018](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L3957-L4018) 把动态项塞进普通 cfg，只复用少数字段，同名直接 OK，注册失败前已插入；:621–640 下一次读取不含它的 UCI 当成删除。反过来 :3434–3485、3857–3898 没有动态对象下线后自动移除分支。C [ubus.c:129–164](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/ubus.c#L129-L164)、[interface.c:979–993](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface.c#L979-L993) 让动态对象跨普通 reload，:325–341、369–385 在有效接口下线/失去链路时转 REMOVE。独立运行时表，保留完整参数和参数类型，注册失败回滚；验重复添加、首次注册失败重试、无关 reload、下线及名称重用，逐次查对象列表和脚本参数。

<a name="n31"></a>

**N31 · 中 · 主机依赖查找和落地应分开。** [main.rs:4107–4129](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L4107-L4129)、4219–4291 只看 proto_ip，最长前缀同分取先见，忽略静态路由、显式表筛选、同长显式 metric、点到点对端及 IPv6 offlink 特例。生成的 host route 又写回 proto_ip，成为下一次查询候选及状态项，会随普通租约替换；C [interface-ip.c:186–322](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.c#L186-L322) 使用两份 IP 集并独立保留 host_routes。先纯函数选中实际路由及来源，再用独立生命周期安装；按双上联、静态更具体路由、同长 metric、排除接口、续租和依赖解除核对出接口、内核及状态。接口少时直接迭代，避免 :4226–4237 克隆全名再线性回查、:4278 整集复制。

<a name="n32"></a>

**N32 · 中 · 设备状态不能只改展示。** [main.rs:3901–3923](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L3901-L3923) 的 defer 只写设备标记，:3505–3529、3656–3719 另有基于 ifindex 的可用性视图，未像 [device.h:408–412](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/device.h#L408-L412)、[device.c:917–937](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/device.c#L917-L937)、interface.c:432–448 一样沿状态变化通知接口。相邻的别名和可选扩展行为也不是完整实现。抽一个可用性转换入口，区分物理存在、可见、已声明和可用；合成设备验证 PUSH 后立即读、下次重扫、恢复和重启，检查公开状态、claim、脚本等副作用，不支持的能力应有明确边界。

<a name="n33"></a>

**N33 · 中（时序）· resolver 提交不能只看末态字节。** [main.rs:4383–4429](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L4383-L4429)、5385–5397 的 dns_metric/metric/name、配置优先和链路本地作用域与 [interface-ip.c:1489–1576](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.c#L1489-L1576) 对应；先比较再写省去了 C 每次创建、写入再算 CRC 的成本。问题是 :2775–2779、2799–2800 发事件后才写，C [proto-shell.c:582–589](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto-shell.c#L582-L589) 在 IFPEV_UP 前经 interface-ip.c:1783–1792 提交更新，已 UP 续租时同步观察者可能读到旧文件；初次 setup 则另看 C 对 UP 的过滤。写入/改名失败直接返回，也没有重试标记。验证订阅者与 hotplug 实际读到的版本、mtime、dnsmasq 生效及失败恢复；只合并不可观察的重复渲染，不缓存未成功提交的结果。

<a name="n34"></a>

**N34 · 中 · remove 不是 100 ms 定时器，事件也有缺口。** [main.rs:5061–5074](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L5061-L5074) 只记名字；:5237–5247 没有删除期限；:5358、4026–4060 下次 poll 返回就清理（有流量可立即、空闲通常等约 1 s），也不撤销已排队的 hotplug。对照 [ubus.c:1032–1053](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/ubus.c#L1032-L1053) 和 [interface-event.c:182–207](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-event.c#L182-L207)，应区分协议移除与内部销毁，为前者保存单调截止时间、对象代次，释放时撤队，避免同名替换误用旧事件。:4654–4667 启动失败也不推进后续队列，C :52–61、105–112 会继续。另 :63–72、3830–3851 少了 force_link 且 UP 时首次 carrier 上升的仅通知事件（interface.c:416–422、interface-event.c:121–134、ubus.c:1234–1241）。用虚时钟测到期前后与重入、重名、启动失败、两个对象的通知次数、无多余 hotplug；:4586–4598 可直接借 b.payload() 给 [components/ubus/src/conn.rs:937–949](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L937-L949)，省一份完整快照复制。

<a name="n35"></a>

**N35 · 中／性能候选 · 脚本输出不应靠无关事件唤醒。** [main.rs:2877–2918](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2877-L2918)、5318–5354 只监听总线、netlink、信号，安静时要等兜底时钟，写满管道的长驻脚本不能靠退出唤醒自己。[process.rs:80–93](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/process.rs#L80-L93) 设置非阻塞失败被忽略，:103–160 两条管道先后读到同一份 partial，stdout 半行可能和 stderr 串行拼接，按 4096 字节转码会损坏跨块 UTF-8。C [main.c:194–250](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/main.c#L194-L250) 对单一管道注册可读事件。改用可读就绪、非阻塞设置失败收尾、按原始字节切行后解码，按合同决定同管道或分流；保留每轮预算和退出收尾。每行 drain 前缀会反复挪动余下字节：纯算例一次读满 256 KiB、每行含换行 32 B，8192 次移位的逻辑总长度约 1 GiB，**不是设备流量测量**；一次遍历、一次保留尾部可降到线性。验长驻脚本、交错输出、跨块字符、短行批量、无线截止时间及 ubus p99；:432–480 测试主动轮询，没覆盖 owner 真实唤醒。

<a name="n36"></a>

**N36 · 中 · 无线删除与重加混用了两代。** 以下 wireless*.uc 均指镜像基线 package/network/config/wifi-scripts/files/lib/netifd/，不是 examples。[main.rs:5553–5565](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L5553-L5565)、5579–5583、5603–5631 保留尚未拆完的旧 radio，若完成前同名加回又 push 新对象。:5499–5501、6303–6315、6345–6371 按名字取第一个，旧代 autostart=false、removed_config 未清，有新配置又不删旧项，可能重复报告、无法重启。[wireless.uc:85–108](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/wifi-scripts/files/lib/netifd/wireless.uc#L85-L108) 以名称确保单对象，[wireless-device.uc:378–393](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/wifi-scripts/files/lib/netifd/wireless-device.uc#L378-L393) 的真正更新可取消删除；但原样重加也应专测，不能照抄其早退。:6537–6551 注释称 setup 中 down 自行收敛，与 :6393–6408、6278–6301 不符：若随后收到 up，autostart=false 仍可常驻 Up；上游 :426–438、450–462 也留了未消费的 cancel_setup。建目标态与在途代次，明确取消或有序销毁，验同名删除重建、双 radio 排队、迟到成功及 teardown 重试，逐次检查状态、进程、桥和调用数。

<a name="n37"></a>

**N37 · 中（非默认场景）· 无线投影通过不等于控制面相等。** [wireless.uc:20–51](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/wifi-scripts/files/lib/netifd/wireless.uc#L20-L51)、253–351、362–374、573–579 及 [wireless-device.uc:20–37](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/wifi-scripts/files/lib/netifd/wireless-device.uc#L20-L37)、240–246、327–369、536–550 还涉及 service.get_data 补充、队列完成事件、MLO 和接口启停/重建。[main.rs:5504–5545](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L5504-L5545)、6153–6160、6273–6317 只以本地配置和 handler 回调推进，无对应的 service.event(netifd.wireless.done) 和 MLD 调用。:6063–6107 仅凭桥设置和 AP 判 multicast_to_unicast；上游 wireless-device.uc:46–81、system-linux.c:939–958 允许端口显式覆盖，hairpin 随之变化。按支持范围分级，不把 Wi-Fi 7 扩展说成目标机故障。用普通 AP 显式开关、相同配置更换 bridge ifindex、两个 radio 先后完成、service 提供配置分别对拍调用次序、端口属性、通知、运行中投影；外接能力未支持则明示。不必复制上游动态对象：handler_config 可先做一次类型化结构，直接下发及序列化，避免 :6201–6238 投影到 JSON 文本又解析、深拷贝、再编码和 :6021–6063 每端口全重扫；保留脚本所见字段类型与代次。

<a name="n38"></a>

**N38 · 中（条件风险）· 命令超时和完整性保证并未覆盖所有读取。** [netlink.rs:281–322](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/netlink.rs#L281-L322) 的 ACK 有截止时间，:325–399 的 dump/dump_one 却阻塞 recv，未像 :402–415 一样检测报文截短；:443–460 直接略过尾部残帧。未收到完整终结消息时可能拖住整个 owner，部分行缺失也不能用于删除判定。[main.rs:5143–5171](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L5143-L5171) 溢出后主动重扫很好，但 :5360 只在 POLLIN 读取，孤立错误就绪是否造成自旋需测。共享有截止时间的接收器，区分超时、截短、终止和重试，不发布不完整快照；保留 :505–563 的中断回归，补延迟、丢失终止和纯错误就绪的模拟。性能上 :284、329、403 每次分别新建 32/128/128 KiB 零缓冲，split 又逐条复制，事件路径最后只判断类型；延续 dump_one 的复用思路，用有界借用迭代，按需拥有要跨周期保存的项；在 A53 量事件开销、峰值 RSS、漏事件和重扫次数，勿把申请字节直接当 DRAM 写量。

<a name="n39"></a>

**N39 · 中 · 识别路由种类和把种类编码进内核是两件事。** [system-linux.c:286–323](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/system-linux.c#L286-L323)、3491–3494 接受 failed_policy 和可转换到 0–255 的数值，[rt.rs:102–118](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/rt.rs#L102-L118) 只有字符串子集，多出 unspec。[sys.rs:100](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/sys.rs#L100)、444 虽会编码 12，[config.rs:597–603](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/config.rs#L597-L603) 和 proto.rs:1352–1355 却先丢掉整条路由。按支持内核明确可接受数值，复用表号转换的边界检查，别复制溢出截断；两入口同测普通名字、等价数值和不支持类型，验原始 netlink、返回状态和实际规则。另 rt.rs:71–98、122–151 每个非常用别名重读整个映射文件，可以在同一配置事务中按需共享快照；跨重载必须能看见映射变化。

<a name="n40"></a>

**N40 · 中 · 协议回调的部分成功边界。** [proto.c:390–405](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto.c#L390-L405)、489–509 在 IPv4 解析出错后仍可安装 IPv6，前缀列表失败则停止后续前缀和网关；[proto-shell.c:560–580](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/proto-shell.c#L560-L580) 还会继续独立 routes 和 DNS。[main.rs:2420–2428](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L2420-L2428)、2513–2535、2569–2570 相反，坏地址跳过另一族，坏前缀逐个跳过。应按族/阶段记录有效性与已提交项，分别测试混合双栈、可选字段缺省、独立前缀、网关与 DNS，若改为事务式失败需显式版本约定。[proto.rs:419–466](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/proto.rs#L419-L466) 决策列表还有顺序陷阱：setup 脚本结束、应有 helper 而没有且声明了正 checkup_interval 时，同时返回 Teardown 与 ArmCheckup；main.rs:2985–3014 先撤又重排旧定时器。C proto-shell.c:300–315 按执行后的状态判断。应仅在同代仍 Setup 才挂时间，验证后续重试不误超时；默认设备 handler 未声明此项。:79–133 也可让 JSON 解析器直接返回消耗字节数，去掉恒为零的 used 和第二遍括号扫描；必须保留一个脚本多文档、转义、失败合约，不为冷启动增加复杂 API。

<a name="n41"></a>

**N41 · 高（有既存手工项时）· 启动额外清理与增量重复相反。** C [system-linux.c:1484–1489](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/system-linux.c#L1484-L1489) 虽调用两次 RTM_GETNEIGH，:1422–1433 的 switch 却直接 default return，:1332–1358 也没处理邻居。Rust [main.rs:1011–1024](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L1011-L1024)、[sys.rs:202–211](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/sys.rs#L202-L211)、808–884 对每个已存在、非桥、受管设备额外做两族各普通/代理两次 dump，并实际尝试删除永久或代理邻居；仅凭索引与标志不能证明是自己安装的。链路 down 本身也可能影响内核状态，所以已确认的是请求差异，净删除量待测。不要机械放大 C 的注释；明确所有权、保留外部状态，记录失败和延后重试。另一方面 main.rs:2399–2409、2638–2663 复制 keep 旧集后对成功项直接 push，连续重复能让 [interface.rs:445–448](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/interface.rs#L445-L448) 状态项持续增加；:2306–2324 只按地址和 proxy 判断是否撤旧。C [interface-ip.c:553–558](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/interface-ip.c#L553-L558)、793–828 按地址更新并比较内容。用带地址族的规范键和有序替换，验手工/代管、同值续租、MAC 变更、代理切换与清退；测 dump/ACK 次数、RSS 随续租轮数斜率。保留完整 dump 后再删的原则，不照搬 C 关闭 ACK。

<a name="n42"></a>

**N42 · 中 · 桥参数可显示但未生效。** [bridge.c:1219–1251](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/bridge.c#L1219-L1251) 允许 igmp_snooping 决定默认 querier 后再覆盖，以及显式次数、间隔；[system-linux.c:1520–1557](https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/system-linux.c#L1520-L1557) 还推导成员和启动窗口。[main.rs:1413–1439](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L1413-L1439) 直接绑定两项，[sys.rs:530–571](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/sys.rs#L530-L571)、582–604 有多种默认字段却不编码对应覆盖值，[device.rs:633–640](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/device.rs#L633-L640) 仍会输出。显式关 querier 而保留 snooping 的网络尤其应检查。为可支持项记录“缺省/显式”及单位，验配置→消息→桥实际值→状态，重载删除选项时也查。编码层 :221–226、366–390、465–493 可直接写 octets，Attrs 交出所有权或一次写进请求，减少临时堆对象；保持 LE、对齐、属性顺序和每次错误归属，先测启动与续租分配再决定是否合批。

<a name="n43"></a>

**N43 · 高 · 无线只读视图生命周期不一致。** 状态与校验投影对在途对象的可见集合没有共用约束，动态变更期间有稳定性风险。这项不在公开文档展开触发细节。统一使用同代、可失败的查找；引用具体对象而非独立列表的位置。用离线生命周期模型验证所有读者在任意合法迁移中都返回一致的快照或定义过的错误，不得退出服务。

<a name="n44"></a>

**N44 · 中 · 无变化重载可能重启无线，读取失败可能当成删光。** [docs/contracts/netifd.md:93–95](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/netifd.md#L93-L95) 要求“未变的 radio 完全不动”。[wireless.uc:142–159](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/wifi-scripts/files/lib/netifd/wireless.uc#L142-L159)、181–200、[wireless-device.uc:378–393](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/wifi-scripts/files/lib/netifd/wireless-device.uc#L378-L393) 比较投影后对象，package/network/config/netifd/files/lib/netifd/utils.uc:87–131 对普通对象按键比、对数组按顺序比；[wireless.rs:644–660](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/wireless.rs#L644-L660)、1303–1319 却比较含未知项且保序的原始 Vec，还深拷贝子表。仅重排两个独立 option 或添加 handler 不认识的标注便可能触发 [main.rs:5567–5578](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L5567-L5578)、5625–5632。另一方向，load_config 失败直接给空列表，:5544–5565 无法区别临时错误和合法删除，旧无线可能被停掉。保留上次有效代，区分明确删除，按 schema 一次生成规范视图或借用比较，不要求复制上游对 null 的特殊处理。验重排、未知项、等价布尔、真正列表重排、读取失败/恢复及空文件，数 setup、teardown、断链与分配。:1075–1129 验缓存等价，没验线上协调。

<a name="n45"></a>

**N45 · 低至中 · 发现、校验和事件能力不一致。** [utils.uc:46–71](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/netifd/files/lib/netifd/utils.uc#L46-L71) 只枚举 .sh 并接受每行，[wireless.rs:216–251](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/wireless.rs#L216-L251) 对目录项没有同等筛选却只留首个合法 handler。:643–656 还把原始 option 字节转成有损 UTF-8；需明确是否支持非 UTF-8 的名称和值。:1242–1262、1601–1608 重建 schema、构造 JSON、再解析到 blob，失败变为空回复；按 handler 缓存验证表的 wire bytes、直接写入，复用 :931–1023 的静态与动态分离，测重复查询的构造和内存成本。[ubus.rs:90–125](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/ubus.rs#L90-L125) 的只读 selector 做了逐属性验证，[main.rs:4820–4826](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/main.rs#L4820-L4826)、6519–6534 的命令另用首个字段，空字符串处理也与 [wireless.uc:415–430](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/wifi-scripts/files/lib/netifd/wireless.uc#L415-L430) 不同。按方法验证参数和缺省，区分发现/可调用/实际支持，避免以签名表测试代替。ubus.rs:314–325 注销失败后本地映射已删，需对账再重注册；:367–386 两次 to_vec 可直接借用。复用接口类型是好设计，仍需测连接中断、注册部分失败、端到端通知及普通多 handler 文件。

### odhcpd：委派的所有权应服从当前前缀，而非缓存

基准为 OpenWrt 25.12.6 的 odhcpd `5d7be43f8b9dec0eb47e245cfab81108bb131273`（下称 C，均在 src/；与 docs/contracts/odhcpd-{control,dhcpv6,ra}.md 的 25.12.5 修订相同）。限定 server RA、直连 IA_NA/IA_PD、租约及控制接口。拒绝 NDP 代理、relay/hybrid、主 DHCPv4 等，以及不协商 Reconfigure，是范围设计，不是回归。下列源文件在 `components/odhcpd/src/`。**镜像仍选 stock odhcpd-ipv6only**（[packaging/image/native-25.12.6.json:78–83](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/native-25.12.6.json#L78-L83)），Rust 候选的问题不能等同于该镜像的问题。

<a name="o1"></a>

**O1 · 中 · 共享配置缺省、非法与有效值混淆。** [config.rs:440–503](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/config.rs#L440-L503) 将列表拼标量，扩充真值，其余词均为假，数字按十进制；libuci [blob.c:22–134](https://github.com/openwrt/uci/blob/66127cd76c5d0bd46d5a90302cc6110f53a4e2f8/blob.c#L22-L134) 的类型和进制策略不同，例如默认真项 ra_slaac 写 off 时，C 丢弃该布尔而 Rust 明确关闭。C [config.c:145–196](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/config.c#L145-L196)、307–342、1198–1229、1780–1786 还对部分错误保留默认；Rust 对 UCI pool 传播错误，host 单行跳过。:666–688 反而复刻 C :551–573 先取整再乘、只取首字符单位与回绕，1.5h 实为一小时。把 UCI 转换语义做成共享策略，对不规范写法给兼容诊断，时长先校验完整单位与乘法范围；保留 infinite、60 秒底线和合法整数。对比未知输入、前导零、标量/列表、分数、上下界和同包有效段是否继续。:331–392、412–438 可只投影有用字段，避免无关共享配置先克隆转 JSON 再解析；测重载分配和诊断一致性。

<a name="o2"></a>

**O2 · 中 · 双来源 DNS 配置被覆盖。** C [ubus.c:351–388](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/ubus.c#L351-L388) → [config.c:1356–1441](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/config.c#L1356-L1441) 把 data 的地址和搜索域追加到 UCI，并逐个跳过不可用值。[config.rs:263–302](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/config.rs#L263-L302)、643–663 重置两个表，接受未指定 IPv6 地址；[dhcpv6.rs:115–149](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/dhcpv6.rs#L115-L149)、679–693 优先发显式表。两边均配置、或 data 只有 IPv4 地址时，可丢掉原 IPv6 解析器或改变回退。按来源有序合并，一代快照只应用一次，明确空数组含义，逐项诊断不可通告的地址。对照 DHCPv6、RA、hosts 和重复 dump，不必照抄逐项 realloc。

<a name="o3"></a>

**O3 · 中 · 精确 DUID+IAID 被通配顺序遮住。** C [config.c:1919–1958](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/config.c#L1919-L1958) 先记录通配候选，继续找精确项；[dhcpv6.rs:184–203](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/dhcpv6.rs#L184-L203)、637–645、717–733 返回首个适用项。两条静态项有相同 DUID、不同 MAC 集合，一条不限定 IAID、一条限定时，单纯交换顺序就可能改变名称、租期、分配结果和既有租约去留。C :1824–1891 的键忽略 IAID，也不是应仿制的正确性条件。建独立的 exact、DUID、MAC 索引，定义冲突与更新语义，避免重复线性扫描和每租约复制整条 host，回归排列、add_lease、换网卡、删除与 Decline 隔离。保留 :1609–1641 的无 IAID 迁移。

<a name="o4"></a>

**O4 · 高 · 缩小父池时没有重新检查已分配子网的归属。** C [dhcpv6-ia.c:319–340](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/dhcpv6-ia.c#L319-L340)、472–520 在地址事件更新分配边界并重新安置越界项。[dhcpv6.rs:272–289](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/dhcpv6.rs#L272-L289)、426–485、529–584、874–889 新分配查边界，既有 PD 只要来源长度仍短于子网就直接投影，且用 OR 保留旧子网号。父池空间缩小或对齐改变时，得到非空地址不等于仍被授权；错误投影会体现在路由、回复和续期中。按来源重验完整区间、规范地址和唯一性，必要时整体重排或明确撤销，先 ACK 再发布，不沿用 C 对 M flag 的旧路由清理限制。补上多条合法 PD 并存时的收缩、扩容、迁移与撤销，断言发布项均在父池内且无重叠、路由和零寿命回复对应；:1673–1713 仅同长度换前缀。

<a name="o5"></a>

**O5 · 中 · PD 回滚的清理失败会失去跟踪。** [dhcpv6.rs:392–421](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/dhcpv6.rs#L392-L421)、1026–1034，正常清理失败保留，事务回滚却忽略删除结果并整体换回旧列表。与 [docs/contracts/odhcpd-dhcpv6.md:154–163](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/odhcpd-dhcpv6.md#L154-L163) 不符，内核可能继续保留旧路由。按已 ACK 的操作记录逆序补偿，失败进入独立待删集合并与下一份内核快照对账；补偿也要处理替换旧路由，不仅删新项。将 :1716–1765 的清理失败与 :2263–2280 的回滚用例组合，验证最终收敛且无误删。另有继承风险：C [dhcpv6-ia.c:1203–1215](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/dhcpv6-ia.c#L1203-L1215) 与 Rust :753、828–848、866–874 均只在首配记录 peer；同 DUID/IAID 下游重连后地址变化时，要验证当前下一跳而非仅比较前缀。不要未确认身份便无条件替换路由。

<a name="o6"></a>

**O6 · 中，合同内的历史代价 · 时钟与额度。** C [dhcpv6-ia.c:619–740](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/dhcpv6-ia.c#L619-L740)、Rust [dhcpv6.rs:292–335](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/dhcpv6.rs#L292-L335)、895–918、1644–1671 明确保留无限来源时线上的 43200 秒和内部 5400 秒上限，T1/T2 更短。它是当前兼容合同，不宜直接统一数字；但客户端长睡或未续租时，需验证是否会在仍可用的窗口内复用旧地址。可先观察保留期与实际冲突，再评估独立的不可复用期，代价是池容量和持久化。:488–527 同 C :421–470 保留 DUID 种子和最多 100 次试探，并非无空位的充分证明。优先以等价位图加速探测，保持相同首选、保留段与探测次数；真正改变穷尽策略须显式选择和迁移测试。:1049–1073 验 on-link 复用了发放过滤；C :923–965 不考虑 assignall 的选址偏好。关闭 assignall 的多前缀网络，验分开“属于链路”与“应给本客户分配”。

<a name="o7"></a>

**O7 · 中至高价值，大表优化候选 · 租约事务不必复制全库。** [dhcpv6.rs:40–49](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/dhcpv6.rs#L40-L49)、700–721、989–1000、1035–1042 在有效客户端的 IA 处理中全量 clone_from，两处分支按每次比较克隆池名，加上 :376–421 的线性查重和交叉扫描；Information Request 最终也触发排序/清理。:541–582 每尝试一种长度又收集排序一次已占段；:611–621、717 重读子选项，:1151–1166 每个地址临时 Vec。先用借用比较、一次收集区间、借用 TLV 和直接写目标缓冲，再将主表分成稳定槽位 + 各池有序导出 + 身份/占用索引 + 小事务日志，过期用可校验代数的最小堆。单客户变化从触碰全表趋向于只碰相关 IA 和差量路由；导出仍有全量成本，别承诺端到端同幅收益。风险在回滚、过期、相同值的先后次序、旧槽位复用与小表额外 RSS。用 3、百级及近配额表分别跑续租、纯查询、批量撤路由，比较报文、ubus、文件、触发次数和 ACK 顺序，统计分配/请求、写放大、CPU、p99、峰值 RSS。

<a name="o8"></a>

**O8 · 高 · 把撤销历史当现有网络能力。** [router.rs:133–160](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/router.rs#L133-L160)、189–237、306–324 在现状后追加记忆中的旧 PIO，给它临时 5400 秒，然后先统计有效公网前缀和最长寿命，最后才把旧项线上寿命置零。保留默认路由和 ULA、只丢 GUA 时，旧 GUA 会让 router lifetime 仍为正，RDNSS 也可取自历史。C [router.c:700–743](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/router.c#L700-L743)、804–813、840–879 有同一逻辑，但与 [docs/contracts/odhcpd-ra.md:39](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/odhcpd-ra.md#L39)、57–59 的现状判定不符。正常前缀、撤销集、出口资格三者分开算；保持 DNS 独立回退、显式 ra_default 覆盖。:871–915 同时移走了路由，漏测独立丢前缀；还应覆盖仅历史、有效但 deprecated、显式覆盖后的关闭、仅源特定/非主表默认路由，最后两类先定义策略，不能从存在任一 /0 就推断当前 LAN 可达。[kernel.rs:270–291](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/kernel.rs#L270-L291) 确实保留了表、源和类型，router.rs:165–185 却基本没用。

<a name="o9"></a>

**O9 · 中 · 重新编号不应沿袭 C 的信息缺失。** [RFC 9096 §3.5](https://www.rfc-editor.org/rfc/rfc9096.html#section-3.5) 要求 stale PIO 撤销保留旧 A/L 标记和足够时长。[router.rs:33–49](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/router.rs#L33-L49)、217–240、422–472、495–515 与 C [router.c:606–623](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/router.c#L606-L623)、819–859、[statefiles.c:276–358](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/statefiles.c#L276-L358) 类似，只记地址、长度、撤销时间；更改 ra_slaac/ra_offlink 或缩短策略后，使用新标记/上限而非上次承诺。DHCPv6 一侧 [dhcpv6.rs:855–862](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/dhcpv6.rs#L855-L862)、930–939、1107–1146 也只对 Renew/Rebind 中带回的旧资源显式发零寿命；Request 与重启后缺失的历史不在这里恢复。现有 scoped 合同不能推导出完整 RFC 支持。以向后兼容的版本存最后成功发出的线上键、标记、最长承诺和到期，保留原始地址给 ubus；按条目发送结果提交，不把重启前未送达视作成功。测试改策略、断电恢复、仅重启进程、校时、收到合法旧 Request 和发包失败。持久化有闪存和隐私成本，是否跨冷启动应单独定。

<a name="o10"></a>

**O10 · 中 · RA 的单选项长度正确不等于整包可达。** [router.rs:330–379](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/router.rs#L330-L379)、597–623 与 C [router.c:895–942](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/router.c#L895-L942) 都限制了 RDNSS 数量、DNSSL 单项长度，却未按链路 MTU 分配整包。单 RDNSS 上限已是 2040 B；[RFC 6980 §§2,5](https://www.rfc-editor.org/rfc/rfc6980.html#section-5) 不允许依赖 IPv6 分片传递 RA。多前缀/长域列表检查发送结果，在预算内分多份完整 RA，撤销优先，每份成功才更新各自历史，注意额外空口及间隔。[tests/dns_option_bounds.rs:8–84](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/tests/dns_option_bounds.rs#L8-L84) 验的是 DHCPv6，不是 RA。另 :573–594 正确避免 C :351–375 的短前缀无符号回绕，但 maximum 恰等于 minimum 时仍会额外加 0–499 ms；:831–867 的数组跳过默认 200 秒等号。把下次发送硬上界限定在最短有效期内，补等号和 ±1 边界。

<a name="o11"></a>

**O11 · 中 · 地址可用性策略未接入。** [model.rs:73–79](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/model.rs#L73-L79) 的 usable 只在 [kernel.rs:321](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/kernel.rs#L321) 测试调用。真实入口 kernel.rs:239–267、[dhcpv6.rs:115–149](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/dhcpv6.rs#L115-L149)、240–269、router.rs:133–139 未统一处理 DAD 中/失败：例如可选为本机 DNS，可能先通告不可服务的地址；连通影响取决于快照时序。C [netlink.c:609–618](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/netlink.c#L609-L618)、[odhcpd.c:369–408](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/odhcpd.c#L369-L408) 也不能作为终局。按“本机服务地址、可选前缀、撤销历史”定义不同资格，不要无差别删掉 deprecated 前缀。kernel.rs:174–196 只看全局地址，main.rs:475–486 看不到单纯 link-local 从无到有；:1026–1038（router.rs）仅验无地址不发。加 DAD 完成/失败、启动时迟到、link-local 更换测试，验证首发延迟、来源及 DNS。

<a name="o12"></a>

**O12 · 中 · hosts 的失效键过窄。** [main.rs:379–394](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/main.rs#L379-L394)、637–667 仅看租约或强制写事件；[leases.rs:276–320](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/leases.rs#L276-L320)、489–548 虽组装全量 hosts，却只比较地址和主机名。单改搜索域、目标目录、空池或从未启用变启用，映射不变可长期不更新文件；旧路径也可能留下旧记录。C [statefiles.c:364–378](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/statefiles.c#L364-L378)、472–481、589–659 的摘要条件同样不完整。把“文件内容/位置已变”与“应触发回调”分开，按目录和池跟踪本进程已发布集合，配置变化强制对账；不扫描删除未知文件。映射不变的纯续租应先比较再渲染 hosts，避免克隆每个名称和保留全量文本（实际仅用其键）。测重载、仅域变、更换目录、单点失败、时间变化及 dnsmasq 重读次数。现有 [tests/trigger_lifecycle.rs:165–372](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/tests/trigger_lifecycle.rs#L165-L372) 的进程组回收、合并、失败重试是应保留的改进，另补常驻失败退避与最终停机期间回调是否必须送达。

<a name="o13"></a>

**O13 · 中 · 控制面隔离仍有阻塞盲区。** [control.rs:120–208](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/control.rs#L120-L208)、356–398、530–665 以单 worker、调用许可和连接代隔离 ubus，断线重连、没有定时空转，是优于 C 的地方。网络快照重试有背压，但 Connected/Disconnected 入满队列可以丢；[main.rs:759–839](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/main.rs#L759-L839) 按已观察代号应用快照/调用而非 worker 当前代。断线窗口的延迟 add_lease 是否仍须生效要写进合同，不能只证明旧代回复不发到新连接。更直接的时延风险在主线程：[kernel.rs:91–108](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/kernel.rs#L91-L108) 三次全量 dump 共用 netifd/src/netlink.rs:325–365 的阻塞 recv，不受写路由 ACK 超时保护；leases.rs:323–344、router.rs:478–530 的锁及 sync_all 也同步执行。main.rs:637–668 拷全租约只为判变，:1037–1072 逐轮新建描述符表。先给 dump 独立绝对期限、失败不提交、按变更类合并并复用缓冲，reconcile 返回差量；必要时再引入有界最新快照写盘队列，保序、保证停机 flush。查断连/满队列/慢盘下 RA 偏移、回复 p99、阻塞时长和丢快照数，不能把 1 ms 合并窗口当作写完承诺。

<a name="o14"></a>

**O14 · 低，小项 · 先消除重复工作，再考虑批量 I/O。** [netio.rs:12–82](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/netio.rs#L12-L82) 明确限制 Linux LP64 LE，:204–279 每次尝试准备 8192 B 栈缓冲并拷出 Vec。C [odhcpd.c:423–528](https://github.com/openwrt/odhcpd/blob/5d7be43f8b9dec0eb47e245cfab81108bb131273/src/odhcpd.c#L423-L528) 在同次 drain 复用；这里也可让 [main.rs:842–954](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/main.rs#L842-L954) 持有一次初始化的 scratch，按实际长度借用，保留截断、入接口、hoplimit、控制消息与 32 条公平预算。:391–445 的 CMSG 解析仍要目标 libc 布局交叉验；:488–628 的命名空间测试默认忽略。[control.rs:389–398](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/control.rs#L389-L398)、466–495、main.rs:715–747 可直接借用 blob 或 PIO 视图，避免 JSON 往返；kernel.rs:49–68 的 address_interfaces 集合只写未参与决策。对比短包、空队列、重复 dump 的分配和系统调用，低频 RA 不优先做 SIMD。CLI 还有小差异：C odhcpd.c:109–162 getopt、atoi 与 main.rs:139–169 的整串 parse、单参数匹配不同；检查组合短旗标、无效目录、帮助与返回码，保留更明确的配置失败而非静默读默认。

### platform：集中跨组件承诺，不必集中业务策略

以下路径相对 `components/platform/src/`。这里没有独立 C 服务，基准分别是各调用方、SDK libc 和 Linux UAPI。保留 OwnedFd 与允许过期的数字槽位分离、DAD/peer 特殊值、信号中保 errno、子进程掩码恢复及目标 ABI 约束；不建议把所有裸 fd 硬转成 BorrowedFd。

<a name="p1"></a>

**P1 · 中 · 有限等待遇中断可超过约定上界。** [unix.rs:32–50](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/unix.rs#L32-L50) 每次 EINTR 重用完整 timeout，调用方即便有绝对期限也可能在内部重试耗尽后才返回。见 [netifd/src/netlink.rs:283–307](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/netlink.rs#L283-L307) 的 ACK、[ubus/src/sys.rs:66](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/sys.rs#L66)、255–285（写等待的有限路径已用 poll_once，读侧不同）、httpd/src/cgi.rs:397、552、procd/src/main.rs:574；rpcd/readiness.rs:38–50、104–115 的 poll 兜底吞中断，epoll 却上抛。区分无限、即时、绝对截止三类 API，明确由谁消费中断与取消，剩余时间向上舍入。让虚拟时钟与替代等待器返回多次 EINTR，验证总预算、信号优先级、完成/超时边界及空闲 wakeups，参见 [poll(2)](https://man7.org/linux/man-pages/man2/poll.2.html)。

<a name="p2"></a>

**P2 · 中 · 跨进程资源寿命。** [ipc.rs:69–116](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/ipc.rs#L69-L116) 正确保留单 FD 容量，:131–175 验第二个被关闭；和 C [libubus-io.c:157–206](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus-io.c#L157-L206)、[ubusd_main.c:124–154](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_main.c#L124-L154) 一样，接收本身没有把“归 Rust 管理”与“exec 时关闭”绑定。并发启动辅助进程时，有意移交和意外延寿必须分开审视。默认采用 [recvmsg(2) 的原子 close-on-exec](https://man7.org/linux/man-pages/man2/recvmsg.2.html)，仅指定移交点显式继承；验证正常管道、跨请求清理、子进程终止和 EOF 次序，不改变传输帧。另有历史清理债：[rpcd.rs:51–66](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/rpcd.rs#L51-L66) 与 rpcd C sys.c:456–468 在系统调用失败后仍保留子进程，Rust 用休眠避免了 C 空转但未释放。[rpcd/src/rpcsys.rs:269–293](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/rpcsys.rs#L269-L293) 返回的成功也不代表 fork 成功。用纯 stub 验分派失败、退出和回收，不实际操作系统电源。

<a name="p3"></a>

**P3 · 中 · ABI 检查面与可构建面不完全重合。** [lib.rs:7–32](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/lib.rs#L7-L32) 的主闸只看 OS 和 arch，未全局锁 LP64、字节序；[ipc.rs:9–26](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/ipc.rs#L9-L26) 与 [netifd.rs:78–90](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/netifd.rs#L78-L90) 的布局要求更窄。odhcpd/src/netio.rs:12–82 的条件更接近真实承诺。tools/testsrc/abi_assert.c:33–89、131–149 对 SDK 断言很有价值，但 passwd/group 仅验首成员，identity.rs:5–20、40–110 还写整结构、读 UID/GID/家目录；procd/compatibility.rs:15–26 依赖 regex_t 容量和对齐；procd/watchdog.rs:6–12、46–60 和 netifd.rs:114–180 依赖更多 ioctl 号及布局。收紧目标闸并为 libc 名称、尺寸、对齐、字段、ioctl 参数及大小端建立 C/Rust 双侧断言。AArch64 musl 与 x86_64 glibc 的 epoll 布局不同，不能把 host 的成功当 SDK 证据。C 文件仍标旧路径的地方同步更新。未发现证据表明本目标必然布局错误。

<a name="p4"></a>

**P4 · 低至中 · 信号和唤醒代码重复，行为已分叉。** [netifd/signals.rs:18–60](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/netifd/signals.rs#L18-L60)、[procd/signals.rs:47–123](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/procd/signals.rs#L47-L123)、[rpcd_signals.rs:22–79](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/rpcd_signals.rs#L22-L79)、ubusd_signals.rs:12–73 都做独立唤醒，前两者重复 install 会遗留写端，后两者复用 OnceLock；均有忽略注册失败处。reload_signals.rs:16–22 已传播错误。普通服务一次注册，不把重复构造风险写成持续泄漏。提取非阻塞单字节写、仅 EINTR 重试、保 errno 与注册检查，保留各自的 stop 优先级、最后动作或独立标记；测管道满、注册失败、重复注册、同时多事件和休眠前收到通知。unix.rs:87–91 的 observe_signal 通过瞬时修改全局 disposition 读取，fw4/src/lib.rs:499、input.rs:396 可改真正只读的查询。不要把忽略、重启和继承语义强行统一。

<a name="p5"></a>

**P5 · 低至中，小项及部署前提。** [identity.rs:40–110](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/identity.rs#L40-L110)、153–223 四个 NSS 查询从 1 KiB 开始逐次翻倍，缺失和实际错误合流；可共用有上限的暂存区/结果类型，保留非 UTF-8 的明确策略，测冷启动与频繁短连接，不永久缓存账户。[text.rs:9–21](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/text.rs#L9-L21) 在持锁时接受任意比较闭包，当前 [httpd/src/auth.rs:70](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/auth.rs#L70)、rpcd.rs:27–29 简单，但应缩小接口、禁止回入，单独记录等待而非缓存敏感结果。readiness.rs:16–51 与 rpcd/readiness.rs:54–117 重复了 epoll ABI；rpcd.rs:262–286、rpcd/src/iwinfo/nl80211.rs:778 仍受 select 槽位限制且错误被当作未就绪。用等价 ppoll 并区分超时和错误，保留微秒单位与非阻塞语义。process_owner.rs:127–150、197–203 每次变更都重新校验线程、阻塞和恢复信号，是重要前提，不是可删的三次调用；容器策略拒绝 unshare 时要明确报告。process_owner_test.rs:56–174 验掩码与线程状态，不能证明 procd/process.rs:48–74、87–157 的 atfork、NSS、分配器、持锁和回调前提。未来并发化先把子进程准备留在单线程 owner，避免与全局状态和日志回调交叉。

### procd：先保 PID 1 的时序、子进程和恢复边界

路径默认 `components/procd/src/`；对照 procd 58eb263d。镜像替换 sbin/procd，不能把 init、askfirst、udevtrigger、upgraded 的 C 工具计作已替换。还要分清 PID 1、独立 -h 与非 PID 1 supervisor 三条路径。

<a name="g1"></a>

**G1 · 中 · 入口假设过期，CLI 有多个真相源。** [../platform/entry.rs:10–28](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/platform/entry.rs#L10-L28) 将 WDTFD 所有权前提绑在 1.98.1，[rust-toolchain.toml:6–8](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/rust-toolchain.toml#L6-L8)、组件 [Cargo.toml:5](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/Cargo.toml#L5) 已是 1.100.1。这是证据缺口而非已证实运行时冲突。每次升级复核标准流、信号、栈、args 初始化和继承 FD，并把目标与证据版本挂钩。入口搜 -h，main.rs:2578–2657 又扫描；C [procd.c:93–140](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/procd.c#L93-L140) 先消费 DBGLVL、按 getopt 逐个解析，在 -h 直接进入循环，不先 setsid。Rust -h 会先 setsid 且保留 DBGLVL；缺参、紧连参数、重复项和未知选项也不同。用不打开 FD 的单次解析共享启动决策；测试 argv、环境快照、SID、退出码、交接恰一次。-h 的 50 ms 睡眠见 main.rs:2608–2615；可由事件、回收、最早按钮期限共同唤醒，避免短期 preinit 固定轮询。

<a name="g2"></a>

**G2 · 中 · hotplug 对象集不是可恢复的目录镜像。** [dispatch.rs:89–138](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/dispatch.rs#L89-L138)、209–213、327–369 的初次监听失败、监听失效或事件丢失不会重建监听；重连会重新扫目录但不重新装 watch。C [hotplug-dispatch.c:394–461](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/hotplug-dispatch.c#L394-L461)、483–507 同类遗漏。初扫和增量对非 UTF-8 的处理也不同。监听先行、扫后重放增量，在失效或溢出时重装并按实际集合做差；固定 button、50 ms 间隔、每轮一次登记、超时后换连接的设计应保留。用虚拟事件源测初始目录缺失后出现、目录整体替换、乱序重复、重连期间变化，核对最终对象集、首次通知和失败退避。

<a name="g3"></a>

**G3 · 中 · 每帧上限不是整轮预算，50 ms 不是实际服务间隔。** [dispatch.rs:64–85](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/dispatch.rs#L64-L85)、224–267、289–320 逐次扫描判重、每次读取并保留脚本和环境，按所有到期 jobs 循环；热点在重叠请求，不是单一小环境。C [hotplug-dispatch.c:89–138](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/hotplug-dispatch.c#L89-L138)、183–318 独立定时，fork 失败还会结束该次序列；Rust 应明确失败后是否继续。[main.rs:505–528](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L505-L528)、988–1000 有任务即按 200 ms 轮询而非下一脚本的 50 ms 期限，无额外唤醒时就会更慢。按最早期限睡眠，给每轮 spawn 与队列字节设预算，用首值优先的索引或小集合混合表示；串行顺序、异步 ACK、父环境优先、每次调用的脚本快照不可丢。测单调用脚本间隔、并发调用下 RSS、启动数、等待分位与 watchdog 偏移；小集上线性扫描可能更划算。

<a name="g4"></a>

**G4 · 中至高 · 内核事件的通知与副作用顺序变了。** C [plug/hotplug.c:509–535](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/plug/hotplug.c#L509-L535)、567–591 每次一条，先通知再运行规则，原子动作马上执行，队列空闲时当场启动非原子任务。[hotplug.rs:336–397](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/hotplug.rs#L336-L397)、406–472 先扫到读空并执行规则、启动队列，再由 [main.rs:1003–1031](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L1003-L1031) 串行发整批通知。因此多事件有机会先看到后一个事件的设备副作用；持续活动还会延迟监督，单帧预算不能封住 N 个 notify。不能由 C 推断订阅者一定先运行，但本进程发包相对副作用的先后可验证。另见 :111–122 的有序映射改变键序和重复键、:360–379 同轮多个按钮逆序出队；C 采用各自的期限。把接收、通知提交、同步动作、排队四步按事件保序，限制每轮消息/字节/耗时；每个事件共享一次拥有的变量表，而非各动作 clone，保留 DEVNAME 仅查找时回退、同一按钮在开始执行时取消。以伪设备、假时钟和记录器比较两次相邻事件、多个到期按钮、迟到 console、慢接收端的操作轨迹和最大维护间隔。Rust 让父进程监督迟到的 console 是可保留的有意改进。

<a name="g5"></a>

**G5 · 中 · 固件搬运从流式变成整份占用。** [hotplug.rs:556–594](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/hotplug.rs#L556-L594) 虽有流式注释，实际先整文件读入 Vec，子进程中峰值随文件大小增长，结束写入错误未报告；C [plug/hotplug.c:224–302](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/plug/hotplug.c#L224-L302) 采用 4 KiB 缓冲，但短写处理和失败状态也不宜照搬。改用固定缓冲与完整写，区分源缺失、读失败、数据写失败、结束失败，先按内核契约定义收尾。用内存假文件和记录型 sink 查正常/缺失/短写的顺序及峰值，不接真实设备。类似地 :132–165、169–225、[main.rs:2680–2702](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L2680-L2702) 会因启动时规则不可用而连监听和 coldplug 一并跳过；C 先开监听、事件发生时才读规则。区分规则暂缺与监听失败，提供有界恢复和明确降级；不要复刻 C 在冷插拔 fork 失败后可能不前进的行为。

<a name="g6"></a>

**G6 · 低 · inittab 的历史限制和扫描成本。** [inittab.rs:75–134](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/inittab.rs#L75-L134)、136–162 逐个起点重试并反复分配临时字段，长无匹配行可二次扫描；C [inittab.c:311–371](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/inittab.c#L311-L371) 仅 128 B 的读取缓冲，长行截断不能当需求。保留最左合法匹配、空 id、七参数、首个 sysinit/shutdown 与多 console 选择，用定长字段状态机，明确遇到超长行、坏编码是逐行诊断还是整份失效；测试 127/128 B 分界、空字段、两个 console 和首次/重启 argv。常规设备文件很小，不作为性能重点。

<a name="g7"></a>

**G7 · 中 · 配置等价不等于字符串相等。** [instance.rs:259–294](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/instance.rs#L259-L294)、692–738、777–790 按 facility 原串判重，实际 [main.rs:609–636](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L609-L636)、[sys.rs:220–226](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/sys.rs#L220-L226) 是忽略大小写、未知回 daemon；C [service/instance.c:971–995](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/instance.c#L971-L995)、1427–1437 比有效编号。同一 facility 改写大小写、隐式 daemon 改为显式 daemon 时 Rust 可能多重启或多发信号；反过来，应纳入比较的解析后运行身份不是仅看名称就够。另有缺省 watchdog 频率：C :1622–1666 未配置时从零初始化，Rust instance.rs:232–235 从 30 开始，显式禁用与省略的差异可能少重启。分开保留 ConfigWire、EffectiveConfig 与 Runtime，按生效语义定义变更，表驱动验证 list、PID、日志 facility、信号、文件摘要、接口重建、身份变更和自管 watchdog 的组合。简单可删冗余：Jail 派生相等已比较 mount/setns/raw，:286–288 又重复比较两项；:724–737 按项遍历去重再排序可改排序后 dedup，回归顺序与首值。普通小配置上时间收益应很小。

<a name="g8"></a>

**G8 · 中 · C 的失效状态不应照搬，扩展字段也不能说逐字节一致。** C [service/instance.c:1513–1590](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/instance.c#L1513-L1590) 的 config_move 不转移 valid，也不转移 stdio 策略，:1668–1819 不输出 respawn_count / crash_looped。Rust [instance.rs:300–348](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/instance.rs#L300-L348) 整体移动后恢复运行状态、管道与自管表，:436–451、1331–1358 在发生过重试或停止重试时增加字段。合法修复后应能启动；保留当前运行管道并在下一代兑现 stdio 改动是合理设计。但不合法更新替换原来工作的实例应先约定“拒绝更新并保留旧实例”还是“停用并显式报告”，不能只比较空 list。[docs/contracts/procd.md:101–111](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/procd.md#L101-L111) 补上扩展字段和时机；测配置有效性两方向切换、进程存活、日志代际、崩溃重试及严格客户端兼容。不为 C 的整数转字符串遗留规则牺牲易用性：旧接口保留 instance.rs:738–777、850–875 的解释，新接口明确类型并在生成配置时提示，勿静默重新解释。

<a name="g9"></a>

**G9 · 高优先级防御核验 · 独立于功能等价。** 镜像 packages-25.12.6.txt:133–134（packaging/image/）含进程策略辅助组件；上游 package/system/procd/Makefile:111–112、132–137 按配置构建。安装、配置能被列出、真正由子进程执行三者不能画等号。对照 instance、proc、platform 和实际打包能力，非默认策略分支与身份解析的失败处理需单独收紧；C 的历史降级不是正确性证据。明确必需能力，在无法兑现时拒绝并可诊断。受控 CI 用替身核对所有受支持方案的调用计划、首个错误、最终生效结果与重载后状态，再做独立验收；公开报告不展开敏感触发细节，也不声称验证了设备上的后果。

<a name="g10"></a>

**G10 · 中 · 文件摘要可以直接复用现成流式实现。** [instance.rs:704–716](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/instance.rs#L704-L716) → [sys.rs:380–387](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/sys.rs#L380-L387) 每个路径读入整块，再做兼容摘要，C [service/instance.c:1091–1122](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/instance.c#L1091-L1122) 用 256 B 块。无需回退到小读，也无需引入缓存失效协议：[ubus/src/digest.rs:12–24](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/digest.rs#L12-L24) 已有 8 KiB md5_reader、重试中断、固定内存。保留缺失的约定哨兵，区分中途读错与真正没变；同一批跨实例共享摘要只在明确快照语义后做，不能仅按路径或 mtime 长期缓存。比较同内容替换、原地修改、短读、空文件、不可读恢复、并发生成的 PID/事件与读次数、峰值 RSS、主循环停顿。流式降低峰值而非消除同步阻塞。

<a name="g11"></a>

**G11 · 中 · 逐行头删是日志高峰的优先候选。** [proc.rs:35–87](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/proc.rs#L35-L87) 每次扩到 partial，再对每个换行从头扫描并 drain/collect 一条，既分配，又将余下字节逐次前移；未换行的长记录也多次扫描。对一批 n 条等长短行，移动的后缀总量随 n² 增长（单次 read 4 KiB 限制规模，不等于进程整体二次）。[main.rs:599–638](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L599-L638) 每轮给所有有管道的实例重建 ident 和 facility，[sys.rs:350–358](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/sys.rs#L350-L358) 每行建两个 CString。C :712–748 在同一回调内复用上下文。优先以借用切片切行、只复制跨块尾部、每批至多压紧一次，缓存每代 ident 与 facility；保留原始字节、首 NUL、EOF 尾行、管道预算与日志归属。长行分段边界也要比，不能把 64 KiB 误当 logd 实际接收长度；用密集短行、分片长行、重启交错测写条数、搬运字节、分配、尾延迟。理论上子步骤有数量级空间，若 syslog 调用支配则总收益有限。另：sys.rs:31–99 数值常量表到 Resource 又映一次，可直接使用类型枚举；宽松 sscanf 与严格整串 parse 需选定并测试格式，错误不能只在调用者处消失。

<a name="g12"></a>

**G12 · 中 · -s 未传给总线；非 PID 1 首连失败与掉线恢复不是同一路。** C [procd.c:104–116](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/procd.c#L104-L116)、[ubus.c:34–96](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/ubus.c#L34-L96) 对首连与重连共用路径并退避。[main.rs:1134–1164](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L1134-L1164)、2742–2787 全用 Connection::connect(None)，[ubus/src/conn.rs:194–200](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L194-L200) 取默认路径；非 PID 1 首连失败直接返回，PID 1 连接前固定 50 ms 重试，之后才有至 1 s 的退避。将解析后的地址作为不可变启动参数传到所有连接，核对早期自启 ubusd 的地址约束；用两个隔离假总线、延迟启动与断开重开确认连接和订阅没有串线。保留 Rust 在重连后恢复 watch 的改进；C watch.c:33–63、108–119 仅初次登记不足以保证重连。

<a name="g13"></a>

**G13 · 中至高 · 批量替换的进程副作用顺序不同，单测固化了差异。** C [service/service.c:40–92](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/service.c#L40-L92)、182–192 和 libubox [vlist.c:34–80](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/vlist.c#L34-L80) 按输入顺序逐个 init、add/update、发 instance.update，最后 flush 遗留项；[main.rs:1553–1560](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L1553-L1560)、1635–1697 先装 BTreeMap、先发所有 fresh data，再由 [service.rs:130–144](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/service.rs#L130-L144) 先按旧名字处理删除/更新再按新名字启动。:263–280 的用例期待先停 a 再更 b 再起 c，不能证明上游次序。依赖观察事件、同资源交接或短暂空窗的服务会看到不同结果。输出 list 仍可排序；执行计划要另持声明序列和剩余旧项，单独规定同名重复项、set/add 和 update_start/complete。用无副作用的进程记录器比请求乱序、旧新名交错下发送信号、启动、PID、data、instance.update、running 与 STATUS 的顺序，而非只比最终列表。

<a name="g14"></a>

**G14 · 中 · 触发器和 watch 的生存期没有统一合同。** C [service/instance.c:1334–1346](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/instance.c#L1334-L1346)、1513–1605、1661–1666 在 init 登记后发 data，更新临时实例的 owner 会随 free 移除，释放时先触发旧数据再删规则。[main.rs:713–740](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L713-L740)、1635–1690、1946–1961 先发初始 data 再登记实例规则、释放时先删规则、更新按实例名重绑；新实例自己的规则可能收不到自身初始/结束事件，而配置修改后 Rust 能更及时换规则。C [service/service.c:134–152](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/service.c#L134-L152) 还对服务 data 按原始 blob 判等，Rust main.rs:1605–1625、2458–2505 规范化后判等，换序能少触发。建议规定事件何时对哪一代规则可见，去掉仅由 C 临时对象析构带来的副作用，但要写为有意差异。用旧/新规则各自计数和只改顺序的输入，核对去重前内部轨迹、最终命令次数、外部 notify。

<a name="g15"></a>

**G15 · 中 · 已到期命令可能被复跑的前项抢占。** C [service/trigger.c:86–98](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/trigger.c#L86-L98)、144–188、211–229、297–306 头插规则、定时后入宽度一的队列，复跑加在队尾；libubox [list.h:159–167](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/list.h#L159-L167)、uloop.c:306–323、runqueue.c:148–184、safe_list.c:83–93 证实方向。[trigger.rs:109–139](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/trigger.rs#L109-L139)、156–213 尾插规则；[main.rs:2250–2306](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L2250-L2306) 将需复跑的项留在原槽，选首个已到期项，而非最早到期或最早就绪。A 运行时 B 先到期，A 又需复跑，就可能仍是 A 在前，持续重复时拖慢 B。改为独立的有序延时集合、FIFO ready 和当前执行槽，按完整展开 argv 判重，复跑排尾，保留延长不缩短、宽度一和初始 watch 的屏障。用确定时钟比 A/B/A、相同期限两条规则、屏障内多个到期与执行失败。线性查 pending 仅在深队列变热点时再加索引。

<a name="g16"></a>

**G16 · 中 · 脚本先“算完再执行”改变同一条规则里的因果。** [jsonscript.rs:131–232](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/jsonscript.rs#L131-L232)、395–407 记录命令，但 isdir 求值时就查文件系统；[hotplug.rs:406–470](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/hotplug.rs#L406-L470) 退出解释器才执行。C libubox [json_script.c:353–375](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/json_script.c#L353-L375)、554–579 在解释到命令时回调，[plug/hotplug.c:509–535](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/plug/hotplug.c#L509-L535) 可能当场改变可见目录。用记录型回调分离同步动作和异步队列，模拟路径状态变化检验后一条件、include/return、错误位置与执行轨迹。未知表达式 C :416–425、681–687 还会报错，Rust :306–310 只返回 Err；:226–229、450–458 把非字符串命令参数变作文本，C :522–551 保留类型。要显式拒绝不支持的参数而非凭空生成值。:200、237–408、412–438 另有缓存文件 clone、固定元组 collect、变量复制、百分号分割收集；用不可变共享规则、迭代取前几项，正则按规则生命周期编译一次，保留 POSIX 语义及深度闸。比较冷启动、稳定规则重复匹配、include 变更、错误与堆峰值。

<a name="g17"></a>

**G17 · 中 · service.validate 同选项冲突取值相反。** C [service/validate.c:35–73](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/validate.c#L35-L73) 的全局树按包保留声明次序（libubox [avl.c:242–263](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/avl.c#L242-L263)），同包同类型多个 validator 依次写入对象。按上游 package/libs/libjson-c/Makefile:9–16 的 SHA 核验 [json-c 0.18](https://s3.amazonaws.com/json-c_releases/releases/json-c-0.18-nodoc.tar.gz)；json_object.c:557–597 对已存在项就地换值，OpenWrt 补丁只改构建。[main.rs:2144–2194](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L2144-L2194) 的 emitted 跳过后续项，保留首值。按首次出现位置保存索引，以最后一次写更新值；同一 validator 内重复键的合同反而是 C :142–156 先入为准，main.rs:1528–1534 用 insert 覆盖。测两个服务对同选项声明不同规则、删除后回退、单个重复项、包和类型过滤、verbose 与全局输出次序；不要全局排序选项。索引也消除多次 contains 和分组重扫。

<a name="g18"></a>

**G18 · 中 · 注册签名不会替调用者做策略解析。** [ubus.rs:22–120](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/ubus.rs#L22-L120) 对齐 service 签名；container 主动拒绝是 [docs/contracts/procd.md:249–250](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/procd.md#L249-L250) 已知裁剪，不能承诺容器兼容。C libubox [blobmsg.c:178–235](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/blobmsg.c#L178-L235) 按类型取首个匹配字段，Rust [service.rs:19–38](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/service.rs#L19-L38)、218–252 固定为后者覆盖，甚至后来的类型错误能清前过滤；main.rs:1246–1277、1500–1571、2201–2244 对部分表按名字直接消费。把入站签名转为一次解析的借用视图，在生成变更计划前验证，避免声明、预扫和执行三处漂移。测试空表、合法可选项及类型/重复字段的无副作用解码结果。对 get_data 的名字和类型精确过滤可复用 dump_list 的点查，main.rs:2398–2452 无须全扫和先收集 hits；保留服务级星号数据、空分组不输出、原始类型和排序，比较稀疏命中与全量两端。

<a name="g19"></a>

**G19 · 中 · 退避与重连仍有放大。** [main.rs:1763–1845](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L1763-L1845) 每次一个服务的 watch 集变化都将所有路径克隆、排序，已经订阅但当前不在 pending 的无关路径也会重新 lookup；:1913–1940 检查 id 在 lookup 之后，删除者留下的缓存仅重连清除。:1851–1901、2914–2933 每轮尝试一项是改进，但一项最多两次同步等待，整组期间所有业务请求与新 trigger 仍被挡住。:1134–1164、2834–2859 的首连与重连还串行注册多项；:2879–2912 的离线维护会继续调用持有旧连接的 dispatch。把连接代、对象路径反向引用和待办拆开，仅新增、改 id、未成功、重连需要重新确认，维护就绪队列按绝对期限推进。必须保留仍存活对象的历史订阅、首批尝试结束后才回 STATUS、断连本地 hook 恰一次。:3165–3718 有慢 peer、超时、断线测试；再测两组无关服务反复改配置、延迟重连/失败重试期间实际 LOOKUP 次数、最大维护间隔、队列长度和首通知。

<a name="g20"></a>

**G20 · 中 · 监督时钟与停止意图。** C [service/instance.c:687–709](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/instance.c#L687-L709)、842–884 用启动后与回收时 MONOTONIC 秒字段相减；[main.rs:167–169](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L167-L169)、234–244、348–418 在 spawn 前取时、按毫秒差后整除。阈值附近、慢启动会改变 crash-loop 次数。应优先采用真实经过时间并明定起点，而非复刻恰好跨秒的偶然性。main.rs:2313–2354 与 C [service/service.c:649–687](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/service.c#L649-L687) 同样只比较当前是否有子进程：在等待重生期间明确要求停止，可能因“已停止”跳过而留下旧期限；TERM 宽限期的反向请求亦然。区分 desired/running/queued，定义何时取消和恢复 respawn，测等待重生、宽限期、阈值两侧、retry=0 与 reload_signal。未设置 watchdog 的实例默认查询更直观：C service.c:40–53、1018–1069、instance.c:1439–1466 仅显式配置才设 30，Rust [instance.rs:232–235](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/instance.rs#L232-L235)、main.rs:2069–2120 省略时也回 30；明确缺省后仅改 mode 的起算政策，勿依赖 C 的零期限。

<a name="g21"></a>

**G21 · 中价值，性能候选 · 把事件与期限变成索引，而非每次重扫进程表。** [main.rs:433–528](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L433-L528)、537–597、602–709、1904–1911、2934–3009 分别扫描 watchdog、普通期限、poll 列表、每对管道、每个退出 PID；退出批量 M、实例 N 时反查为 O(MN)，找到后仍继续遍历。wait_fds 容量超过 256 还会下次重建。先在命中时退出，按明确的最早期限睡眠，不把 1 ms trigger、50 ms 脚本折成统一 200 ms；再试 PID→代际化 owner、就绪管道表、可撤销期限堆。不能让 PID/fd 复用误投、丢 orphan、改变退出前最后排空和双期限次序。测 1/32/128 实例、集中退出、稀疏单管道与全量输出，记录指令、缓存未命中、空唤醒与期限偏移；极小实例集保留小表。若镜像常态只有少数服务，先做 G11 而非无条件上 epoll。

<a name="g22"></a>

**G22 · 中 · PID 1 早期阶段缺少退出通道与错误状态。** [main.rs:768–881](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L768-L881)、1033–1054、2685–2787 冷插拔循环与等总线循环都不消费关机意图，直到正常维护；等待连接时也不推进 hotplug 队列，只积存部分回收记录。缺少有效 sysinit/shutdown 行时没有相应 rc 完成回调，也就不会像“有行但无脚本”那样前进。C [state.c:127–186](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/state.c#L127-L186)、223–231、[inittab.c:149–159](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/inittab.c#L149-L159)、288–298 也存在后者前提，不能把有默认文件当作恢复策略。设计显式 early/degraded/ready 阶段，共用只执行必要任务的泵，缺失关键文件报警并走已定义的保守恢复路径。纯模拟总线不 ready、晚到设备、空队列、短行与状态反转，记录状态、回收、日志、看门狗维护；不要为测试驱动真实系统关机。

<a name="g23"></a>

**G23 · 中至高 · 校验脚本等待在 PID 1 同步路径上，失败文本也有可证差别。** [main.rs:1355–1377](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L1355-L1377)、1417–1423 → [sysupgrade.rs:35–95](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/sysupgrade.rs#L35-L95) 读阻塞管道，每 64 B 对全部累计字节重新做 UTF-8 和 JSON 前缀解析，未区分还没读完和确定失败；若对象到末尾才闭合，累计解析可呈二次增长。C [system.c:550–636](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/system.c#L550-L636)、645–695 同步读同样没有总时限，但保留 tokener 增量状态，失败信息还统一添加固定前缀；Rust 在 sysupgrade 返回错误表时少了该前缀，空输出与未完成都不止“底层错误文案不同”。独立 validate 方法本来只回状态。改为受字节/时间预算的非阻塞单任务，复用前缀边界扫描或增量解析，超限或失败要回收且不得推进升级。只用内存脚本输出替身比逐块合法对象、尾随文本、半个 UTF-8、空输出、延期、错误表、维护最大间隔和累计处理字节。

<a name="g24"></a>

**G24 · 高影响条件风险 · 移交前后的失败不是事务。** [main.rs:1452–1496](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L1452-L1496) 在最终交接成功前停服务并同步等待最大宽限；[sysupgrade.rs:131–185](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/sysupgrade.rs#L131-L185) 失败侧恢复的状态并不完整。C [service/service.c:689–715](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/service/service.c#L689-L715) 和 [sysupgrade.c:28–114](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/sysupgrade.c#L28-L114) 也不能作为恢复正确性证明。可把无副作用的资源与选项预检前移，交接参数用单次 exec 专用环境，记录清理的每一步并定义交接失败时监管、控制面、硬件维护如何恢复；不可在临界段任意接入新业务请求。以纯状态机替身逐步返回错误验证无残留、失败可见、重试幂等与服务可达性，不做实际交接。[tools/r75_sysupgrade_probe.sh:122–194](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r75_sysupgrade_probe.sh#L122-L194) 的正常/拒绝样本不是完整回滚证明。

<a name="g25"></a>

**G25 · 中 · watchdog 的请求值不等于已接受参数。** [watchdog.rs:62–113](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/watchdog.rs#L62-L113)、156–205、227–233、[main.rs:1058–1110](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L1058-L1110) 与 C [watchdog.c:90–95](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/watchdog.c#L90-L95)、156–176、[system.c:465–514](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/system.c#L465-L514) 都存在设置结果检查薄弱、变更周期不立即重算下次期限的问题。驱动取整、拒绝变更或维护耗时过长时，当前状态、期望状态和实际允许窗口可能不一致。保留交接和 close 的所有权、退避、状态字段，区分 accepted 与 requested，按已接受窗口调整调度并传播失败。只用模拟驱动和虚拟时钟检验取整、错误、切换、维护抖动；[../tests/process/watchdog.rs:14–98](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/tests/process/watchdog.rs#L14-L98) 验管道、继承和最后关闭；../examples/watchdog_status.rs:30–66、94–104 硬编码模拟请求，实际只验次数、结构大小、状态日志和初始字节，不能证明目标 ioctl 数值或完整次序，改与 SDK 常量和有序轨迹逐项比。

<a name="g26"></a>

**G26 · 低，恢复环境升中 · board 与 info 的平台语义。** C [system.c:49–120](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/system.c#L49-L120)、142–179、878–889 消费 INITRAMFS，区分架构并缓存类型；[sysobj.rs:19–56](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/sysobj.rs#L19-L56)、87–131 没接该启动标记，双层 overlay 时还会报 overlay 而不是省略；CPU 解析固定 ARMv8，不宜由 x86 的 :368–383 字段存在测试推广。C :361–378 的 atoll 与 :214–246 的 atoi_u32 上限差异不影响常规此设备。Meminfo :177–208 的 pread 复用值得保留，但每次 resize 后 truncate 重复清未用空间，初始打开失败后也没有保存恢复的 FD。固定缓冲返回有效区间并重建一次，保留动态值刷新；用不同挂载/CPU/长短读快照验证，测 syscall 与清零成本，不缓存 uptime、主机名或内存值。

<a name="g27"></a>

**G27 · 低至中 · rc 队列。** [rcs.rs:85–136](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/rcs.rs#L85-L136)、145–266 保留启动宽度 1、普通回调宽度 8、running 去重和两阶段停止；C [rcS.c:49–70](https://github.com/openwrt/procd/blob/58eb263d5abe03f8c1280bdfa65a3b052614215d/rcS.c#L49-L70)、131–211 为 glob 与换行消费，Rust 按普通文件/前缀、额外保留 EOF 尾行。默认 S/K 适用，非标准匹配、隐藏项与非 UTF-8 需明定支持范围，脚本名按受约束标识处理，不追求 C 的全部 glob 扩展。每次 pump 全扫待运行任务、移除前项搬移后缀；长队列可用 VecDeque + 固定 active 槽，复用 G11 排空逻辑。:349–520 测了顺序、宽度、取消，补启动失败、尾行、部分写和同时回收下的顺序及峰值。[../tests/process/proc.rs:13–141](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/tests/process/proc.rs#L13-L141) 对固定小输出先等再读，验证环境而非库确实行缓冲；[../tests/process_owner.rs:17–69](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/tests/process_owner.rs#L17-L69) 的线程重新获取测试也不等价于完整设备启动。

### rpcd：有界等待要覆盖整个方法，不只是总线

路径相对 components/rpcd/src。比对 **rpcd d99f703e**，而非较早合同中的 28faf640；LuCI 按镜像 [native-25.12.6.json:107–112](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/native-25.12.6.json#L107-L112) 及 feeds.buildinfo 的 75a306df，iwinfo 为 66bdd1a0 加 OpenWrt 的 100-multi_radio.patch。

<a name="rc1"></a>

**RC1 · 适配边界，中。** [main.rs:137–159](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/main.rs#L137-L159)、426–442 固定九对象，服务与适用插件合并，C [main.c:107–126](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/main.c#L107-L126) → [plugin.c:486–552](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/plugin.c#L486-L552) 会枚举扩展。镜像 [packages-25.12.6.txt:136–142](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/packages-25.12.6.txt#L136-L142) 有原生插件包不代表新增的共享库、可执行或 ucode 插件会动态注册。镜像内置清单是合理优化，不能以 ubus 已列出九对象保证第三方 LuCI 应用可用；安装时做所需对象/方法清单比对并提示，必要时隔离的原版插件宿主只注册缺项，互斥注册、会话 API、重启顺序和二进制/RSS 成本必须另测。主程序选项 :239–271 另有小差：会把未知短选项的下一个参数吃掉，与 C :75–94 循环 getopt 不同。验证无副作用的参数与实际启动配置而非要求兼容所有拼写。

<a name="rc2"></a>

**RC2 · 高影响条件风险 · 回滚时限取决于最长同步占用。** [main.rs:63–72](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/main.rs#L63-L72)、183–222、344–369、444–509：总线 IO、断线维护、连接代隔离已有设计；但调用 LuCI、iwinfo 等同步分支和排空全部完成项期间没有机会执行 maintain。仅嵌套调用即有连接另加 3 s 查找与 30 s 调用预算，:213–219 明说为贴合 C 而阻塞。必须保留的是调用内次序、共享状态可见性与 STATUS，而不是把不相关的会话过期、配置恢复一起延后。先记录每方法占用与期限偏移，外移只读慢操作并限制并发、队列及单轮回复预算；写操作走单一有序提交。保留断线不重放副作用和旧代结果丢弃。用正常慢 helper、同时查询和虚拟回滚时钟对照最大延迟、CPU、在途和丢弃数。

<a name="rc3"></a>

**RC3 · 中至高 · 线程/子进程所有权应统一。** [main.rs:87–135](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/main.rs#L87-L135) 每个 deferred 新线程、Arc/Mutex 恢复槽和无界完成通道；[rc.rs:141–165](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/rc.rs#L141-L165) → [procwait.rs:18–73](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/procwait.rs#L18-L73) 又为一次阻塞 wait 起线程。50 ms 固定 recv 窗口可能在 deadline 后才收到成功，wait 已回收与投递结果之间也没有稳定的子进程句柄；fallback 对 INTR 不重试。main.rs:227–237、357–368 与 delayed.rs:12–69 的 HUP 路径只携带显式 track 的延迟子进程，普通 worker 仍有孩子时 re-exec 会结束 waiter，新代没有该 PID 可 reap。不能把正常总线断开时的代际隔离等同 exec。把绝对期限、子进程句柄（可用则 pidfd）、退出与管道状态交给单一监督者，worker 有界；HUP 明定收尾或接管，避免全局 waitpid 抢别人的状态。用内存假时钟和无害短子进程覆盖截止附近、创建失败、HUP、旧代完成及中断，测线程峰值、栈驻留、唤醒与回收计数。

<a name="rc4"></a>

**RC4 · 中 · rc 的成功语义。** [rc.rs:228–264](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/rc.rs#L228-L264) 在 spawn 失败也返回 OK；C [rc.c:363–393](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/rc.c#L363-L393) 是 fork 失败返回 UNKNOWN_ERROR，已创建后则忽略子进程退出码。两者不宜简单以 exit success 统一，应区分无法启动、启动后退出以及超时，检查 LuCI 如何显示。:168–225 list 两次打开目录，第一次检查不保证第二次结果；改为传递同一个 ReadDir，保留 readdir 次序和超时漏项合同。:97–165 相比 C :122–182、214–260 已避免 skip/non-procd 的无效 fork；不必再造回去。测创建资源不足替身、普通非零退出、跳过探测、延迟探测和单项过滤，记录 fork/clone/open 数。

<a name="rc5"></a>

**RC5 · 低 · 分配计数不是业务平均。** [../examples/profile_support/mod.rs:54–78](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/examples/profile_support/mod.rs#L54-L78) 计时 N 次后只单测下一次分配，realloc 计目标大小而非增长；[session_acl_profile.rs:30–89](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/examples/session_acl_profile.rs#L30-L89) 的 set/grant 已预热，unset/revoke 用 missing。[receive_loop_profile.rs:87–125](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/examples/receive_loop_profile.rs#L87-L125) 主动调用 incoming_if_started，不是 main.rs:457–500 仅 drain 已缓冲帧。保留这些隔离诊断，但另列首次插入、真实撤销、批量与单包、实际连接代，重复取分布并与全 daemon 的 CPU、RSS 和延迟分开；reply.rs:9–80 零额外列表、Blob 保留原分配及 :106–174 的空 DATA 边界是值得保留的正例。

<a name="rc6"></a>

**RC6 · 中，确认 · stat/lstat/list 的数值正确不等于 wire 兼容。** [file.rs:94–133](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/file.rs#L94-L133)、364–409 把所有整数交给 [components/ubus/src/convert.rs:120–126](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/convert.rs#L120-L126) 的有符号 32 位区间推断；C [file.c:639–656](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/file.c#L639-L656)、683–715、731–772 固定 size 为 u64，其余字段 u32。小文件 size 变成 INT32，高位为 1 的 inode 反成 INT64。:885–936 的 JSON 数值断言看不到。用固定宽度编码（含 target），核对当前 HTTP 桥有符号表示与旧客户端：同一小文件、模拟大 inode、时间边界，逐项比较类型/位与 JSON，不得只比最终字符串。

<a name="rc7"></a>

**RC7 · 中 · 文件 IO 与算子。** [file.rs:286–360](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/file.rs#L286-L360)、411–438、781–810 把一次 read 当全量、整文件摘要、递归删除、fsync + 全局 sync 都放在主循环；与 C [file.c:418–597](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/file.c#L418-L597)、778–850 一致不代表有界，普通文件短读仍可能交付部分数据。保留虚拟文件单次读取语义、空文件、原始字节、append、模式、持久化承诺和现有逐项权限；普通可定位文件按最初边界读完或明确失败。阻塞工作按 RC2 切开，变更全局 sync 语义需另立承诺；保留 :319–335、1282–1331 解码后才打开文件的改进，C 是先截断。路径与权限决策应绑定实际操作对象，授权解析失败按拒绝处理；不要把路径字符串缓存当授权缓存。测只读目录/普通文件替身、合法多次短读、不同 fs 的尾延迟和总线可用性。
- [util.rs:9–77](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/util.rs#L9-L77) 对 Base64 每输入字符在 64 项表做 position；相较 libubox [base64.c:203–334](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/base64.c#L203-L334) 的 strchr，Rust 没必要同样线性找字符。先试 256 B 逆表、整组标量直写，尾部保留 padding/未用位检查，明确 C isspace 与 Rust ASCII 空白集合差别（竖向制表）。再决定大块是否值得 NEON；用 0/1/2 字节尾、换行、64 B–上限、真实读写组合测 cycles/B、分支、代码尺寸，不把 sync 掩盖的收益算作 RPC 加速。hex 每字节 format 也可改预分配表写。
- [util.rs:140–208](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/util.rs#L140-L208) 仅缓存相邻 ID，对交替两个所有者的目录仍重复打开解析。优先试每响应 2–4 槽而非长期常驻表，保留缺失与重名优先级，明确响应内快照；测同主/交替/全异 ID，open/read 数与峰值，身份展示缓存不复用在授权决策。

<a name="rc8"></a>

**RC8 · 中 · 子任务“已接受”与“成功”混淆。** [file.rs:595–695](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/file.rs#L595-L695)、726–773 和 C [file.c:917–1024](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/file.c#L917-L1024)、1089–1208、[exec.c:120–206](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/exec.c#L120-L206)；C 的 file 与通用 exec 子进程回调本来就不一样。Rust 保持输出上限、避免把双 EOF 误当退出、丢弃超限并回收值得保留，但 spawn 错误一概 code=127，信号退出映射 0，且注释称零预算立即结束与 [procwait.rs:30–46](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/procwait.rs#L30-L46) 不符。每轮为两个 pollfd 分配 Vec，按剩余毫秒向下取整时可能短时空转；改为栈数组与绝对期限。:1218–1344 覆盖输出与超时，补模拟启动资源错误、退出原因、剩余不足一个 tick、双管交错，比较状态、输出、等待次数、CPU。
- [rpcsys.rs:197–233](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/rpcsys.rs#L197-L233)、242–296 → [delayed.rs:38–69](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/delayed.rs#L38-L69)、[components/platform/src/rpcd.rs:31–65](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/platform/src/rpcd.rs#L31-L65)：跟随 C [sys.c:80–165](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/sys.c#L80-L165)、403–468 把输入写完或安排操作当作成功，不同于确认操作已完成。延迟任务连创建失败也可能给 OK；若系统动作返回，原版忙等，Rust 休眠避免空转但仍不结束。同步 helper 还固定停顿 100 ms。建议明确“受理”状态、创建失败及时报告、退出失败可观察且可回收、父任务有界；只用替身验证，不执行系统变更。

<a name="rc9"></a>

**RC9 · 中 · packagelist 继承 C 搜索还多存一份索引。** [rpcsys.rs:43–60](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/rpcsys.rs#L43-L60)、68–193 一次读全库，再存全部分块描述符，逐包复制字段与名字，逐包扫描 world（可两次）；C [sys.c:168–198](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/sys.c#L168-L198)、330–389 流式但同有 O(包数 × world 项) 与仅按 ABI 长度截名问题，最后一节依赖空行。Rust scan_token 未检查 P:/V: 中的冒号。按约束终止符建立借用的有序/哈希索引，按数据库原顺序增量读取、只对确证后缀剥离；针对历史分块/缺终止空行明确接受政策。半行、带版本限制和 ABI 的合法库、全量/过滤、空 world、上千包看字节结果、峰值、指令与阻塞时间；小库可能不值建表。

<a name="rc10"></a>

**RC10 · 中，确认 · 并发 PTR 请求不总能一一对应。** [rrdns.rs:200–250](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/rrdns.rs#L200-L250)、283–314、347–366 与 [lucirpc.rs:768–806](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/lucirpc.rs#L768-L806)。合法批量中重复地址也消耗一次补位机会；当 limit=1，两个相同地址后还有新地址，第一次回答后只消耗重复项、在途清空，即结束；C LuCI [libs/rpcd-mod-rrdns/src/rrdns.c:122–204](https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/libs/rpcd-mod-rrdns/src/rrdns.c#L122-L204)、236–249、342–362 也如此。去重键还没区分地址族。并发查询若随机编号相同，Rust 的新映射会替换旧映射，C 不允许重复且不检查插入结果（libubox [avl.c:252–257](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/avl.c#L252-L257)）。这影响提示名与地址对应，不是单纯慢查询。按容量循环补齐、按带族地址去重、分配未占用编号并关联问题，保留首次地址顺序、回答顺序内的多 PTR 与总期限；不把 C 的偶然遗漏当合同。用纯内存分配器/解析器、正常批量与重复地址、反序完成、同地址多名和超时测一一对应及覆盖率。
- **性能候选**：:53–107、212–233 每项拼字符串再拆标签、预分配 512 B、打开/读取/关闭随机源，:283–314 每项先设 timeout、peek 再 recv，异常分支又 recv 可能吃掉下一正常消息；:324–340、394–425 解析服务器名在 defer 前，且首批发送在计时前（C 在发送前设定）。用一次批量系统熵、定长缓冲直接写标签、一次接收、限时异步解析和剩余预算。内部 getHostHints 走结构化结果，不必 clone→Blob→字符串→再解析→扫描全部 MAC；建地址反向多值表保留 v4 覆盖、v6 仅补空、回包次序。测 1/10/64/256 项的分配、随机源/套接字 syscall 数、稀疏回复与总截止；不能靠多发查询或降低随机质量换速度。

<a name="rc11"></a>

**RC11 · 中 · 目标是 musl，不是主机 resolver。** [rrdns.rs:112–193](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/rrdns.rs#L112-L193)、237–279、545–555 仿 ns_name_ntop，根名字用点、特殊字符转义；镜像 musl 1.2.5 src/network/ns_parse.c:50–78、104–170 调 dn_expand.c:3–31，根名是空字符串且按原始标签复制。全报文结束与属主名检查语义也不完全等价；应以协议完整性和真实 LuCI 显示为约束，解析完成后统一提交，纯内存对照正常绝对名、根名、合法带特殊字符标签和多 PTR；避免套用 glibc 单测。

<a name="rc12"></a>

**RC12 · 中 · netlink 读侧与地址格式。** [rtnl.rs:51–130](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/rtnl.rs#L51-L130) 遇 NLMSG_ERROR 或长度不完整也返回 Ok(已有项)，未检查 dump 中断，阻塞读无总期限；musl src/network/netlink.c:20–51 区分错误，getifaddrs.c:207–215 丢弃失败列表。连接状态变化时应限次重取完整快照，明确失败与空表。:168–247、279–303 两次独立 socket、各清零 64 KiB、每报复制并分配属性 Vec，逐地址线性找接口；改为单 socket 区分序列、借用属性迭代，ifindex→索引关联并保留顺序。测多段普通 dump、显式失败、接口变化、点对点与别名，核对结果完整性、分配、RSS、系统调用。
- [ip.rs:4–191](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/ip.rs#L4-L191) → [luci.rs:352](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/luci.rs#L352) 为每次地址规范化建多个 Vec 和 format 临时串。IPv4-compatible IPv6（非 mapped）的输出点分规则还不同于 ucode [lib.c:3019–3059](https://github.com/jow-/ucode/blob/85922056ef7abeace3cca3ab28bc1ac2d88e31b1/lib.c#L3019-L3059) → musl inet_ntop.c:18–45；零段并列时 musl 比较字符跨度，也不能假设都按左侧词数。以固定宽度值和直写格式统一，先对比兼容型、映射型、首尾零段、并列与普通双栈，决定采用目标文本或明定规范，仅在真实 conntrack 批次量化。

<a name="rc13"></a>

**RC13 · 高影响条件风险 · 管理写入边界（仅防御建议）。** 复核 rpcd 的 LuCI 方法适配层与上游 ucode 注册、调度逻辑后，不能把类型提示理解成可执行默认值，也不应直接沿用旧脚本的敏感参数处理。高影响操作必须使用明确完整且有权的请求、避免把敏感值放进可观察的命令文本、区分受理与操作结果；在无任何真实副作用的替身中检查不完整请求无提交、诊断脱敏、失败不会报告成功。未做安全触发、外部可达性或利用性验证，公开版不写具体触发细节。

<a name="rc14"></a>

**RC14 · 高影响，条件明确 · 支持矩阵与 LuCI 能力推断脱节。** [luci.rs:768–778](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/luci.rs#L768-L778)、839–855 仍读 apk 中 netifd 年份；镜像清单 stock package 是 2026.02.26~cbb83a18-r2，实际替换 /sbin/netifd（[packaging/image/native-25.12.6.json:30–36](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/native-25.12.6.json#L30-L36)）。[tools/benchmark/isolated.sh:917](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/isolated.sh#L917) 甚至要求 netifd_vrf=true。这与 LuCI [modules/luci-base/root/usr/share/rpcd/ucode/luci:224–245](https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/root/usr/share/rpcd/ucode/luci#L224-L245)、313 的旧判断相符，却不代表新执行层支持。LuCI [modules/luci-mod-network/htdocs/luci-static/resources/tools/network.js:444–465](https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-mod-network/htdocs/luci-static/resources/tools/network.js#L444-L465) 在模块存在时显示 VRF，并无条件列出 8021q/8021ad、macvlan、veth；components/netifd/src/config.rs:409–418 对显式 type 非 bridge 发 warning 后跳过（与隐式设备名不同）。VRF 模块不在当前固定包列表，不能说默认已出现。按实际后端声明能力；不支持的变更在应用前明确拒绝并保留旧状态。测生成配置→注册能力→页面选项→运行态对象一致，不能只比较原版布尔字段。

<a name="rc15"></a>

**RC15 · 高价值候选 · 不重复启动进程来发现相同的构建能力。** [luci.rs:94–109](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/luci.rs#L94-L109)、738–890 与 LuCI 上述脚本 :248–334，两个无线程序均存在时为 13×2 次 system 外加 4 个 popen，即 30 次 shell 启动请求，并非测得 30 次额外 fork 或 30 倍提速。LuCI [modules/luci-base/htdocs/luci-static/resources/luci.js:2596–2614](https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/htdocs/luci-static/resources/luci.js#L2596-L2614) 有会话缓存，不要按页面每次刷新 外推。把稳定二进制属性按文件身份和包变更代缓存，动态模块、文件与配置仍重取；并发首读合并，失败不作永久否定。保留 null/false、排序、dnsmasq/odhcpd 特性文本含义和 RC14 运行时差别。先试直接 exec 固定只读程序避免 shell，再比较冷、热、更新、失败恢复、实际每会话调用次数、前台停顿和私有堆。:577–605 无使用的 TZ 内容与另起 uci 进程同样来自历史接口，可直接查 owrt_uci，验证暂存目录与 active 字段。

<a name="rc16"></a>

**RC16 · 中 · 连接表的峰值和回包上限。** [luci.rs:250–367](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/luci.rs#L250-L367) 整文件 String、协议 Vec 逐流查、逐字段临时串、Json 树再整体转 Blob；LuCI [modules/luci-base/ucode/sys.uc:31–116](https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/ucode/sys.uc#L31-L116) 按行处理，重复协议号后者覆盖，Rust 是首项。对较大正常连接表，先构造全部再遇 [components/ubus/src/msg.rs:7](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/msg.rs#L7)、[conn.rs:1320–1327](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L1320-L1327)、1383–1394 的消息上限，main.rs:170–180 丢发送错误，可能只见成功状态而无 DATA。用按行流式读取、协议号索引、定型双向计数和原顺序扩展字段、预算内直接编码，保留 TIME_WAIT 过滤、首元组、双向合计、协议缺失、合法原字段。超限需显式约定错误，分页是新增 API，不能静默截断或拆老回复。按不同活跃流数测峰值、编码字节、指令、UI 可见结果与超限边界，避免反复全局采集。

<a name="rc17"></a>

**RC17 · 中 · 列表与嵌套调用的乘法。** [luci.rs:173–237](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/luci.rs#L173-L237)、497–532 每脚本重新 glob 整个 rc.d（[glob.rs:60–104](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/glob.rs#L60-L104)），与 LuCI [sys.uc:118–151](https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/ucode/sys.uc#L118-L151) 一样；按一次响应构建 S/K 双索引，保留两位编号、链接目标比对和排序，区分 rc.list 的另一套规则，测 1/32/128 项的目录遍历次数与并发变更。:1241–1253 → [main.rs:63–72](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/main.rs#L63-L72) 对 N 个设备要 N+1 次独立连接、握手、lookup 和调用，上游 LuCI 脚本 :660–682 只 connect 一次；改为每次请求一连接、绝对总预算与有限并发，保留无统计对象略过、设备顺序以及首调用失败 NO_DATA。测少量接口与大量虚拟接口、慢单项、重连、总延迟和 IPC 次数，勿缓存易变计数。

<a name="rc18"></a>

**RC18 · 中，部分仅非目标机型。** [luci.rs:975–1034](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/luci.rs#L975-L1034) 对 speed: 后整个 token 作整数解析，OpenWrt [package/network/config/swconfig/src/cli.c:88–102](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/swconfig/src/cli.c#L88-L102)、143–156 输出如 1000baseT，原 LuCI 脚本 :424–441 只取数字前缀；Rust 可报 0。改为前导数字并覆盖其它格式与真实缺失，目标 DSA 未必走此路径。:1164–1179 缺 mode 时直接当 interface，而原脚本 :569–584 判 Invalid mode，rpcd [ucode.c:269–335](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/ucode.c#L269-L335)、643–725 只注册类型。:1131–1135 与原脚本 :530–534 均在检测完成前先覆盖挂载配置，失败可能留下空或半份；LuCI modules/luci-mod-system/htdocs/luci-static/resources/view/system/mounts.js:21–25、71–76 也未分支处理 false。先在临时结果中校验再原子提交，显示失败，保留成功后的配置格式、所有者与刷新，模拟缺工具/部分输出，不动真实 fstab。

<a name="rc19"></a>

**RC19 · 中 · 四个历史限制从租约文件一路传到界面。** [lucirpc.rs:71–90](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/lucirpc.rs#L71-L90)、264–418、842–879、893–944 与 LuCI [libs/rpcd-mod-luci/src/luci.c:342–365](https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/libs/rpcd-mod-luci/src/luci.c#L342-L365)、475–644、1830–1904、1929–2027 都沿用 511 字节分片、最多 10 地址、整行单一掩码及 32 位绝对时间。[components/odhcpd/src/leases.rs:232–273](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/leases.rs#L232-L273) 逐地址输出长度，时间为宽整数，[components/dnsmasq/src/dhcp/lease.rs:917–942](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/lease.rs#L917-L942) 同样写宽时间。2038 边界后合法的有限期限可能被显示成无限期；多前缀记录也不应把不同长度改成一个。内部保留宽时间、逐项长度、完整逻辑行与总量预算，输出保持 v4=0 与 v6=-1 的无限哨兵差异、首项、DUID/IAID 与剩余秒类型。先比正常双栈、十项边界、混合长度、跨秒、2038 和无限，再把明确纠偏独列，不因 C 也漏掉就通过。
- :227–284、321–329、358–371、663–700、893–908 先试开再重开，逐行索引和有损拥有化、部分重复解析地址；双栈默认重复读配置与所有租约，可能跨两个世代。每请求持有一次配置、时间与文件视图，按需编码，保留文件顺序、fallback、合法字节、首键去重和更新可见性。测改名切换、将到期记录、零/多文件，观察 open/read、分配与墙钟；:87–89 的 i64.clamp(i64::MIN, i64::MAX) 没有效果。

<a name="rc20"></a>

**RC20 · 中 · 提示不是权威绑定。** [lucirpc.rs:579–613](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/lucirpc.rs#L579-L613)、663–759 按优先级建表，却未使用静态 IP 优先级，本机每接口每地址族只留最后一条；原 LuCI C :1495–1506、1584–1658 亦如此。与 [docs/contracts/rpcd-plugins-stage8.md:40–43](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/rpcd-plugins-stage8.md#L40-L43) “保留所有合格地址”之间要明确静态保留、过期租约、本机多地址如何算合格。加载 dhcp 失败时 C :1478–1486 跳过含租约阶段，Rust 还会读 fallback。推荐按来源合并、按二进制 MAC/地址键索引，收集后仅排序一次；保留显示顺序、重复地址优先级和反解析覆盖规则，若扩展地址集合要限制由此增加的 DNS 副作用。固定同一接口双 GUA、双租约、静态地址、配置缺失与多个 MAC 共地址分别比对，不把漏项都算作无线波动。

<a name="rc21"></a>

**RC21 · 高价值候选 · 同一轮 netlink 已有的信息不要再逐项读 sysfs。** [lucirpc.rs:30–45](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/lucirpc.rs#L30-L45)、425–575 对每接口重扫全部地址，仿 C :647–895 再逐个读 10 个统计文件，还有 operstate、mtu、qlen、carrier 等。[rtnl.rs:168–198](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/rtnl.rs#L168-L198) 的 link dump 却仅保留名字与地址。优先从同次 IFLA_STATS64 取十个计数，另取可等价的链路属性，缺项才走旧读法；保留 sysfs 枚举顺序、驱动不支持时字段省略、速率/双工、桥、P2P 与 64 位宽度。字段依据 Linux UAPI include/uapi/linux/if_link.h 的 rtnl_link_stats64、IFLA_STATS64/IFLA_CARRIER_*；需用目标 SDK 复核。若可用，仅统计项便少每接口十次打开和相应读取、关闭，**不是**整个页面快十倍；风险是统计更新时点及内核读法不同。用冻结快照全字段对照，再对真实递增计数比邻近取样区间，测 syscall/接口、CPU 与页面 p95。

<a name="rc22"></a>

**RC22 · 中 · 无线状态先有 DATA 后有 STATUS 时的时序。** [lucirpc.rs:954–1020](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/lucirpc.rs#L954-L1020) 调 [components/ubus/src/conn.rs:489–504](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L489-L504)、563–594、706–718 等最终状态才取第一条 DATA，若 DATA 已来而 STATUS 延迟至超时，则丢掉已到数据。C :86–121、154–194、1098–1190 首帧即处理，后面的状态不撤回结果。用按回调消费首帧的专用请求并明确完成/取消，保留首次有效接口作 phy 来源、删除老 iwinfo、只回复一次，避免保存所有帧再复制。隔离假总线测首帧先到、空、延迟、多帧、设备更名和断线，比较输出、回调时刻与驻留字节。

<a name="rc23"></a>

**RC23 · 中 · 生命周期合同并没有“永久”这个统一语义。** [session.rs:56–58](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/session.rs#L56-L58)、88–109、431–471、537–554、1486–1509、1562–1569 里无定时器的会话运行时不超时，却把剩余秒写为 0 并在解冻时无条件设置即刻到期；余量不到一秒的普通会话也写 0。原版 [session.c:231–233](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/session.c#L231-L233)、279–283、1357–1362 同样如此，不能把升级时的自动退出误判为 Rust 独有回归。建议明定重载后需重新建立或可恢复的边界，默认不扩大有效期；保留 wire 单位，若将来有明确新合同再分离内部类型；用虚拟时钟测无定时器、1 秒两侧、正常续期、重载前后目录与暂存配置。
- freeze 先构造 payload，再包进新缓冲，再 to_vec；文件创建、写入、读回和恢复失败无诊断，就算暂时性读失败也删除，而 C :1241–1262 至少短写会 unlink。直接借用完整帧写入、失败不发布残片、保留无敏感内容的分项失败计数；明确过期清理，不重放陈旧状态。:839–844 创建失败仍 OK 空 DATA 与 C :388–406 相符，应让上层同时核对 DATA。验证模拟存储不足、临时不可读、迁移失败和部分成功。

<a name="rc24"></a>

**RC24 · 中价值候选 · 热查已索引，冷建仍二次。** [session.rs:116–168](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/session.rs#L116-L168)、176–212、226–268、601–640、711–755、853–890，单 scope 的 n 项顺序插入要 n(n−1)/2 次既有项重复检查，另有定位、搬移及前缀、scope 的分配。先借用输入和前缀长度；小表保留线扫，大表批建时按精确对去重保留首次，再按前缀稳定排序，增量定位同键段。只在一次重建事务共享只读配置解析，不跨用户缓存决定。[docs/contracts/rpcd-core.md:9–11](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/rpcd-core.md#L9-L11) 所说的 object 字典序需改成前缀序、同键插入序和相邻同名归组，与 C [session.c:131–147](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/session.c#L131-L147)、188–221、434–488 一致；不能为方便改成无序集合。现有 :1340–1421 覆盖索引查找与线性预期，另比同前缀交错顺序、撤销、动态更新、导出字节、8/9 项分界与多会话下分配、延迟；真实规模不大时不引入重型索引。

<a name="rc25"></a>

**RC25 · 高，确认路径错位，需同名覆盖文件 · “回滚成功”不保证撤销生效配置。** 这是同一包在三层有三个名字的问题，不是把 Rust 改得更像 C 能解决的。
- [components/uci/src/context.rs:9–11](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/context.rs#L9-L11)、75–86 和 [components/uci/src/file.rs:198–214](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/file.rs#L198-L214)、246–252、264–281、333–354 先选运行时覆盖目录，记录 path，向它的实际目标提交。[components/reload-config/src/engine.rs:115](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/reload-config/src/engine.rs#L115)、192–206 也知道两层。但 rpcd 的 uciobj.rs:16–20、1141–1153、1400–1455 快照只取持久层，:1305–1312 回滚也只写持久层。两层同名、不同实际文件时，计时器和手动恢复均可能报告已回滚，运行时层仍是新值。只有覆盖层时可能在制作快照阶段失败。对照 libuci 的 [uci.h:41](https://github.com/openwrt/uci/blob/66127cd76c5d0bd46d5a90302cc6110f53a4e2f8/uci.h#L41)、[file.c:722–756](https://github.com/openwrt/uci/blob/66127cd76c5d0bd46d5a90302cc6110f53a4e2f8/file.c#L722-L756)、917–952 与 rpcd uci.c:1541–1556、1643–1656，也混用了两种语义。当前镜像未确认有这种同名包，不是默认必现。
- 以解析完成的有效目标为快照和提交的共同依据，每包保留层、身份和存在性，写前再验证。运行时覆盖消失/出现不能自动改写另一层；未支持时应在写前明确拒绝。隔离目录分别用仅持久、仅临时、同名异值、指向同一文件、期间切换五组；比有效 get、两个文件字节、草稿、config.change 与实际重新加载结果，不能只看 STATUS。

<a name="rc26"></a>

**RC26 · 中高，确认 · 撤销后丢失可继续编辑的草稿。** 空原文件也是合法的命名包（[components/uci/src/parse.rs:742–747](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/uci/src/parse.rs#L742-L747)、781–790）。首次新增节后 delta 非空，[uciobj.rs:1414–1435](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/uciobj.rs#L1414-L1435) 可成功备份零字节原件。回滚时 :1239–1265、1276–1288 对原件而非原 delta 重用非空筛选，若这批原件全空，仍有效的编辑会话也不恢复草稿，:1305–1332 却清理成功。混入另一非空原件会改变结果。C [uci.c:1492–1517](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/uci.c#L1492-L1517)、1526–1557 同样有这条路径，与 [docs/contracts/rpcd-core.md:101–114](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/rpcd-core.md#L101-L114) 所述目标不同。会话、权限、实际待恢复集合与文件大小需分开判定。比单空包、两个空包、混合、过期会话的手动/自动恢复及第二次编辑，核查草稿和状态，不因兼容老错误而报通过。

<a name="rc27"></a>

**RC27 · 高影响条件风险 · 缺少权威的回滚集合。** [uciobj.rs:23–30](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/uciobj.rs#L23-L30) 没记当批配置名单；:1110–1124、1220–1236、1298–1327、1336–1341、1389–1415、1492–1498 清理忽略错误、枚举忽略单项错误、恢复从目录现状推断名单，只要还能读到至少一个非隐藏项就不触发“无快照”。临时 I/O 失败或上次残留时可能恢复不全或多恢复，且清理唯一副本。C [uci.c:1425–1452](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/uci.c#L1425-L1452)、1520–1579 也不能作正确性标准。按代建独立快照、记录完整集合和元数据、全部验证后置为可提交；修复现有“已发现部分即当全部”，不要把内存期保证夸大为断电事务。
- 还有实际写放大机制。:1156–1205、1301–1321 一项持续失败时每次重试重新 copy、文件 sync、rename、目录 sync **所有**成功项，甚至配置已成功、只剩草稿失败也重写配置。k 个始终可写配置、r 轮重试会多 k×r 次整配置替换尝试，不等于 NAND 实际写入量。每对象记录成功/待同步/失败，按身份验证成功项仍有效，只重试失败层，避免长期故障无界频率重写；保留“所有恢复后才通知”以及外部并发变动不被静默覆盖。临时文件系统替身逐步模拟目录枚举、单项、目录同步失败与恢复，核对调用序列、事件、重试次数、有效配置和残留；再在目标 overlay 量化写量。
- :1442–1455 第二包 commit 失败不会立即撤销已提交的第一包；开启保护时等计时器，未开启时没有自动回滚。:1356–1399 待确认批次与后续应用请求的交互应明确区分**结束保护**和提交新草稿，不是同一操作。[main.rs:310–341](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/main.rs#L310-L341)、357–369 总线重连保留内存状态，显式重载却不移交 Apply 和待发通知，符合 [docs/contracts/rpcd-core.md:93–120](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/rpcd-core.md#L93-L120) 的有限范围。应明确在 UI 和调用者中区分部分提交、确认与新应用；优先在保护期推迟主动重载或先安全终结。在第 2/3 项失败、断线、重连、确认、主动重载分别记录文件、草稿、deadline 和通知。

<a name="rc28"></a>

**RC28 · 中 · RPC 变化列表与过滤。** [uciobj.rs:312–325](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/uciobj.rs#L312-L325) 保留 get/state 值字节，:891–914 的 changes 却把非 UTF-8 值变成替换字符，:241–258 的输入仅收 UTF-8。C [uci.c:355–392](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/uci.c#L355-L392)、1200–1234 按字节；涉及配置原始值，区分 UBUS wire、JSON 展示、写回及排序数值，内部用字节/借用格式，一处明确拒绝或转换，不用展示串覆盖原值。:285–310 按每个节重新解析匹配表、分配比较串、扫描每个选项，:666–684、776–788 复制所有名字才按命中处理。先把类型/匹配编译成按请求借用的小表，再仅保留命中标识；不能改成所有键均须存在（C :462–510），也不能改变 :785–796 最后一次删除结果决定整批保存的历史语义而不单独评估。测空表、部分缺键、重复键、列表、首末节倒序、非 UTF-8、.index、节名冲突，在少量和大包下比较分配和指令。
- :951–998 无 config 的 changes 列全库后逐包导入，沿用 C :1274–1312；若大部分没有草稿，先检查当前会话相应 delta 是否确实可跳，再复用已有基础文件缓存，避免反向暴露已滤包；需明确是否保留锁等待、会话续期、竞态和读取错误处理。:357–390 整包预估不是无代价，保留其 64 KiB 预留上限，比较无估计、最近尺寸提示、精算三种路径的峰值和 CPU。

<a name="rc29"></a>

**RC29 · 中，确认偏差，仅特定驱动 · 比对 iwinfo 要纳入发行版补丁。** [docs/contracts/rpcd-plugins-stage8.md:4](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/rpcd-plugins-stage8.md#L4) 指向老基线。实际 [iwinfo](https://github.com/openwrt/iwinfo/tree/66bdd1a071895d91babc9b9228bb84626bbce226) 加 [100-multi_radio.patch](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/utils/iwinfo/patches/100-multi_radio.patch#L1399-L1498) 按 VIF mask 选择 radio 配置；wifi-scripts 的 [mac80211.sh:1116](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/wifi-scripts/files/lib/netifd/wireless/mac80211.sh#L1116)、1123–1126、1173 有后缀，[hostap/common.uc:104–107](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/config/wifi-scripts/files/usr/share/hostap/common.uc#L104-L107) 填 mask。[iwinfo/nl80211.rs:51](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/nl80211.rs#L51)、423–425、668–709、757–773 只读无后缀配置。影响同 PHY 多 radio 的 AP 状态、SSID、频率回退、模式判定；两个独立 PHY 不等于此条件。按实际 VIF→radio 映射选择文件，保留无 mask 路径和确切多位规则，合成多组接口快照与固定配置，对照 wire 及打开的文件，不从双频 AX 成绩外推。
- 独立检查：在内存逐 hunk 核对上下文并重建该补丁后的 api/nl80211.h；对 :18–197 的 163 个十进制 NL80211 常量生成 C11 静态断言，gcc 语法检查 160 个相符，差异仅 ATTR_MAX 326→333、FREQUENCY_ATTR_MAX 27→33、BSS_MAX 22→24。替换这三个期望并加 VIF_RADIO_MASK=333 断言后全通过。旧上限不代表已有字段全部错；仅升上限也不恢复逻辑。tables.rs 的 247 个 ISO 码/名称对和 8 组字符串表按顺序对 iwinfo_lib.c 相符。

<a name="rc30"></a>

**RC30 · 高影响条件风险 · 主动扫描不应归入只读验证。** docs/contracts/rpcd-plugins-stage8.md:69–71 应拆开。iwinfo/nl80211.rs 的扫描与 iwinfo_utils 对应路径和 C 后端一样，可能触发无线状态变化，不保证所有中途退出都还原；不是简单读缓存。默认验证只用固定快照；主动操作单列授权和维护窗口，明确对象归属，只恢复本次成功改变且仍属于本次的状态，确保所有退出路径执行清理并汇报失败。用模拟状态机逐阶段注入普通 I/O 失败、取消、重命名，与成功路径比较初末状态、事件和结果；本次未操作无线设备。

<a name="rc31"></a>

**RC31 · 高影响风险 · 慢无线查询牵连管理面定时器。** [main.rs:206–208](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/main.rs#L206-L208) 同步分派。[iwinfo/netlink.rs:364–454](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/netlink.rs#L364-L454) 的阻塞接收和错误路径、[iwinfo/nl80211.rs:496–516](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/nl80211.rs#L496-L516)、852–878、2381–2403、2545–2618 的事件等待没有统一总期限；单次 256 ms 或空轮次数不等于请求上限，订阅时序、缺少接口关联与中断 dump 还会导致丢失、误配或部分结果。utils.rs:977–984 的 250 ms 也不包含建连和 lookup。对照 [iwinfo_nl80211.c:485–514](https://github.com/openwrt/iwinfo/blob/66bdd1a071895d91babc9b9228bb84626bbce226/iwinfo_nl80211.c#L485-L514)、621–669、2864–2883、2945–3100，[libnl-tiny](https://github.com/openwrt/libnl-tiny/blob/40493a655d8caa2ccf5206dde1e733abe2920432/nl.c#L389-L680)；不必保持无限等待。
- 共享单调时限，从同步循环转入有界 worker 或异步状态机，按 radio 合并相同的读，不合并有副作用的请求；事件先订阅、隔离 socket、校验来源/接口，错误和中断 dump 明确标为未完成。[lucirpc.rs:1047](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/lucirpc.rs#L1047) 与主环并发可能使用同名本地端点（[nl80211.rs:787–823](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/nl80211.rs#L787-L823)），应按调用独立管理；[netlink.rs:323–338](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/netlink.rs#L323-L338)、utils.rs:150–180 优先原子 CLOEXEC。iwinfoobj.rs:455–464 的提前返回同 C [iwinfo.c:591–599](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/iwinfo.c#L591-L599) 未走统一收尾，线程内缓存并非每次永久泄漏，仍宜用作用域守卫。假总线/内核回放正常乱序、并发视图、断开和超时，检查相同请求至多一次回复、线程和 FD 上限、回滚超时偏移，别仅测无线页吞吐。

<a name="rc32"></a>

**RC32 · 高价值候选 · 把同接口十余次往返变成一次快照。** [iwinfoobj.rs:191–266](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfoobj.rs#L191-L266)、642–712 已经合并 signal_snapshot、modelists 和 hardware_info，很值得继续。以单接口、数据源稳定、非纯 AD 的正常 AP，扫描缓存缺 SSID 但 hostapd 有 ssid/ax、模式和取数成功为例：
- 按源码计 GET_INTERFACE 请求调用点，bssid、mode、channel、center1/2、frequency、txpower、noise 取频率共 8；SSID 后备时再取 mode 至少 1；encryption 的两个后端各判 mode 为 2；htmode 取宽度及两次查文件前判 mode 为 3。合计至少 **14→1 个同类请求**的结构机会，不是整次 RPC 提速 14 倍。见 [nl80211.rs:695–709](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/nl80211.rs#L695-L709)、757–773、852–858、1086–1128、1149–1187、1218–1324、1496–1512、1713–1752、2992–3027；普通非 PHY 名还反复走 :341–364、631–665 → [utils.rs:907–934](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/utils.rs#L907-L934) 新 UCI 上下文，C [iwinfo_utils.c:618–652](https://github.com/openwrt/iwinfo/blob/66bdd1a071895d91babc9b9228bb84626bbce226/iwinfo_utils.c#L618-L652) 有复用。
- 按请求惰性解析目标、UCI 与文件一次，分开“未取、取不到、值为 0”，按字段保留来源优先级、缺省、原始字节、数组序和首次有效接口语义。无线变化时统一代次，不能把失败、漫游前状态或授权决定存成长期缓存。Mesh 路径 [utils.rs:940–984](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/utils.rs#L940-L984) 可直接挑 blob 字段，免构造全部 JSON；多接口再按代共享。先用固定驱动/配置/控制口回放对照完整回复，再模拟接口变更、部分字段缺失及超时。目标板测生产 info 和整页多接口刷新，逐类数实际 send/recv、open/stat、分配、延迟及主环最长停顿。
- **已有 bench 不能替代这组数**。[iwinfoobj.rs:714–773](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfoobj.rs#L714-L773) 的 total 包含打印、额外 assoclist，且把生产已合并的 3 类又拆开；[iwinfo/netlink.rs:460–466](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/netlink.rs#L460-L466) 计入口调用不是全量真实发送，族解析也未纳入，非测量版本仍更新共享原子。保留诊断分项，另测真正入口和序列化，计数编译可关或线程内累积。

<a name="rc33"></a>

**RC33 · 低至中价值，可叠加 · 少做不需要的表和复制。** [netlink.rs:246–276](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/netlink.rs#L246-L276) 和 [nl80211.rs:423–425](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/nl80211.rs#L423-L425) 每顶层解析先建 327 槽，嵌套又按上限建表、顺序搜 policy；投影所需属性或用紧凑索引，保留 raw flags、长度检查、重复最后值与错误状态，核对 libnl-tiny [attr.c:446–536](https://github.com/openwrt/libnl-tiny/blob/40493a655d8caa2ccf5206dde1e733abe2920432/attr.c#L446-L536)。[utils.rs:107–131](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/utils.rs#L107-L131)、583–594 先收集所有片段再 find，改借用惰性迭代，保留分块/首匹配。:669–761 在 PCI/USB、FDT 都缺失的末级回退整分区 read_to_end；不是常态。按 4 KiB 步长有界倒序读窗口，保留 magic 优先级、端序和遇读错语义，权衡峰值与小读次数，不恢复 C 的 MAP_LOCKED。
- [iwinfoobj.rs:555–584](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfoobj.rs#L555-L584) 先由 [nl80211.rs:2811–2819](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/nl80211.rs#L2811-L2819) 从同一静态表生成唯一的 247 项，再逐项从头找回，精确 **30,628 次逻辑键比较→247 项顺序输出**，还有每次 active 两个临时 Vec。直接借用表、按两字节比较，:47–51 用已有字节 API；:530–553 与 nl80211.rs:2132–2156 重算 mW，仅需按偏移后值算一次，保留 [utils.rs:1005–1019](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/utils.rs#L1005-L1019) 所锁定的舍入。C rpcd [iwinfo.c:756–833](https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/iwinfo.c#L756-L833) 双表适配多后端的理由在此不成立。静态比较次数不是实测周期；对照所有国家、无当前国家、偏移正负的完整字节，测 A53 冷热命令的指令、分配与业务调用比例。

<a name="rc34"></a>

**RC34 · 中，沿袭的可观察限制 · 兼容输出不等于物理值。**
- [nl80211.rs:1326–1448](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfo/nl80211.rs#L1326-L1448)、1768–1774、3615–3668 的汇总只读 16 位 BITRATE 且转有符号，超过 32767 个 100 kb/s 单位可变负，只有 32 位字段时缺失，和逐站显示不一致。逐个算整数平均还会随顺序变；现有从聚合结构起步的测试管不到解码。对照 C :1634–1736、2144–2152。优先 32 位，宽累加最后一次取整；这是输出变更，先对两种字段、同集合换序、缺值和高档位验证，保留旧字段或显式迁移。
- :2101–2156、[iwinfoobj.rs:493–527](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/iwinfoobj.rs#L493-L527) 按信道号非 MHz 选功率和活跃频率，同号跨频段会混。无匹配功率的回调把 -1 哨兵转为 u8 的 255，非真实上限；C :2529–2614 同源。:518–585 的 7115 MHz→233，反向 a/131–137 却拒绝 233；70200 能算信道却无 band。:2850–2978 多 band 的能力收集还受覆盖顺序影响。以频率+频段建键，明确未知和异构能力归并，回放倒序多 band、无功率属性、频率/信道往返边界。这里是展示数据，不据此改变无线控制。
- :718–750、1086–1111 复刻的行分块容不下某些 32 字节 SSID 的完整 printf 编码加前后缀，:2482–2618 对密集环境的结果也有单缓冲上限。内部完整按字节读取逻辑行，输出边界处明确长度、截断和兼容规则。[docs/contracts/rpcd-plugins-stage8.md:57–63](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/rpcd-plugins-stage8.md#L57-L63) 对随机 flags 不跟随、历史 HT 映射不作实际带宽解读，这两点合理。用固定、合法、不同编码长度和多条记录比较，不用两次实时扫描的瞬时差异作为结论。

### ubus 共享客户端：不把整数、字节与一条消息混为一层

本节相对 components/ubus/src；参照 [libubox](https://github.com/openwrt/libubox/tree/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d)、[ubus](https://github.com/openwrt/ubus/tree/24864e7840b3a02a9ef76284a373f6b2f00b8a9b) 及 OpenWrt 的 json-c 0.18；不是要把现有安全切片、直接写 JSON 和批量整数格式化退回老实现。

<a name="b1"></a>

**B1 · 中，确认 · blob 能写出、却不能由同库完整读回的字节键。** [blob.rs:408–411](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/blob.rs#L408-L411)、308–319 专门允许字节名，[rpcd/src/session.rs:236](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/session.rs#L236) 的对象就是使用方；:39–55、111–113 却对字段名强制 UTF-8，filter_map 直接消失。[convert.rs:20–30](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/convert.rs#L20-L30)、35–71 及 httpd/src/bridge.rs:356–384 的直写路与树路都受影响。C [blobmsg.c:35–87](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/blobmsg.c#L35-L87)、[blobmsg_json.c:175–229](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/blobmsg_json.c#L175-L229)、233–246 不做这种文本验证。显示少一项不等于实际存储少一项。提供同时支持原始名字及显式文本视图的迭代，明确哪层允许非 UTF-8，JSON 文本层如需拒绝就明确报错，不用有歧义的替换串。比较普通与非 UTF-8 文件名在构建、读取、转储、直写和展示中的字节与数量。convert.rs:171–209 两条 Rust 路径互证不能发现共用解析器偏差。
- 边界校验不要散落在调用者。[blob.rs:240–263](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/blob.rs#L240-L263)、308–319、387–397 的名字与长度需先检查可表示性，区分协议宽度和 [msg.rs:7](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/msg.rs#L7) 传输上限；解析区分“迭代结束、部分字段不可解、整条不可用”，明确按层选重复项（[blob.c:235–280](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/blob.c#L235-L280) 最后，[blobmsg.c:178–235](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/blobmsg.c#L178-L235) 第一匹配），不要把错误一律投影为默认值。给严格命令和兼容展示不同类型接口。对照尺寸边界、普通重复键、字段顺序、合法嵌套与失败原子性。
- **小而普遍的搬移**：[blob.rs:443–445](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/blob.rs#L443-L445) 为移走头部对有内容的缓冲做前缀 drain。rpcd 的 UCI、无线等已能做较大回复。保留完整 owner + payload range，或直接把 head 留给 framing，用借用切片直发；避免给众多小回复堆叠多一层分配。检查热路径确有 memmove 再量化，按实际 payload 分布比较分配、复制字节与 p99。保留 :231–237 有界复用，跨请求不要把一次峰值变成常驻。

<a name="b2"></a>

**B2 · 中 · 数字和解析方言偏差。** [json.rs:461–480](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/json.rs#L461-L480) 整数不合 i64 直接转浮点，[convert.rs:120–130](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/convert.rs#L120-L130) 再变 DOUBLE。对于 i64 正上界和 u64 上界之间的合法整数，C json_tokener.c:1050–1107 取 uint64，[blobmsg_json.c:65–72](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/blobmsg_json.c#L65-L72) 经 json_object.c:801–818 饱和为 INT64_MAX 并发 INT64。两边都不是原数。建议先分保存原始整数与目标 ABI 转换，需兼容时仅在边界按 C 投影，不能无说明改类型或丢精度；严格 API 可显式拒绝。比较观测到的数字、UBUS 类型和回复 ID。
- httpd 的 C [ubus.c:946](https://github.com/openwrt/uhttpd/blob/373145f72c884c36a2b16f7f47e74ffae06bd754/ubus.c#L946)、987 用默认 tokener，json_tokener.h:92、json_tokener.c:407–478、1143–1151、1199–1204、1263–1271 和 Rust [json.rs:239–267](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/json.rs#L239-L267)、313–400 的默认嵌套界、单双引号和扩展数字不一致，Rust 另有 [convert.rs:7–17](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/convert.rs#L7-L17) 的容器界，根/叶计数口径也不同。json.rs:424–441 高代理后跟普通 Unicode 转义会多消耗下一个字符，C :766–815 替换高代理后继续处理。把严格 JSON、历史配置语法、只取前缀分别列约定；不建议仅为相似而放宽所有入口。以既有合法文档、转码缺损和 C 兼容夹具对照完整文档/分段、读写后值和报错位置。非有限浮点的原版输出不是合法 JSON，不应用作通用格式。

<a name="b3"></a>

**B3 · 中价值候选 · 宽对象的瓶颈可能在去重，而非转义。** [json.rs:353–397](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/json.rs#L353-L397) 每插入 k 个不同名字段做 k(k−1)/2 次逻辑键比较，还有 :20–25 的线性 get。小表保留紧凑顺序，大表按阈值临时索引到槽位，避免再复制整个键，抗碰撞且保留首次位置、末值覆盖，不能改变 blob 原始重复序。核对重复键后的序列化和下游值；按实际宽度/键长对照指令、分配、缓存缺失与峰值，不盲上哈希表。
- :57–60 有效 UTF-8 也从临时 Vec 再复制到 String；:79–83、143–168 DOUBLE 先拼科学计数再按需重新格式化及复制，可复用栈/调用者缓冲，必须保持 %.17g 舍入和指数形式。:114–139、183–233 已有两位十进制和 8 字节 SWAR；只有长无转义串主导时再比 16 B NEON，保留短串标量、尾部安全与 :505–599 等价校验。分别测普通短键、密集转义、长连续段及端到端 LuCI 负载，别从长串微测外推。

<a name="b4"></a>

**B4 · 小至中，低风险候选 · 摘要常量不应是每个实例的状态。** [digest.rs:26–43](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/digest.rs#L26-L43)、87–122 的 64 个常量以 sin 和浮点运行表达式初始化，逻辑上每实例多 256 B，是否已经被目标 LLVM 消掉需看发布反汇编。可用固定只读 [u32;64]，减少潜在 libm 依赖、初始计算及栈，配合 G10 流式读；不要替换对外摘要算法，也不要用于认证。单流块和轮之间有真依赖，先看标量展开的 I-cache 代价，非多独立流不优先 SIMD。
- 独立静态校验：对比 libubox md5.c 四轮 STEP 的 64 组三元组（消息块下标、常量和移位），用表达式按轮重算全相符。[digest.rs:162–176](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/digest.rs#L162-L176) 的 14 个分块预期值也用 Python hashlib 逐个复算通过；这不是跑过 Rust 实现。再测当前 :129–219、[rpcd/src/file.rs:357](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/file.rs#L357) 与 procd 文件变化，分空/小/大文件测启动、堆栈、吞吐和二进制增量。

<a name="b5"></a>

**B5 · 高优先级，确认 · 服务端所称“完整帧总预算”大帧会重新起表。** [docs/contracts/ubus-client.md:29–36](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/ubus-client.md#L29-L36)、[conn.rs:303–358](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L303-L358) 从第一次需要等候固定 rx_deadline；:411–448 超过读前缓冲后，余下正文另算 server_deadline，未继承原值。若先等头、后等大正文，等待合计可接近两份预算。显式有 deadline 的 request_until/HELLO 不走这个重置错误。[sys.rs:35–63](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/sys.rs#L35-L63)、104–151 发送也是首次 WouldBlock 才起算，不是绝对经过时间。[libubus-io.c:52–118](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus-io.c#L52-L118)、158–222 原版等待更松，不能据此判定满足 Rust 自己的合同。
- 保持一个帧时钟，跨紧凑、扩容、转所有权及短读不中断；明确约束是等待还是端到端，改用 checked_add。:439–448 大正文出错还没到 :452 的 FD 领取和 reset，:240–248 只 shutdown；对比 :320–325 和 :980–984，错误返回时释放时机不统一，不等于跨 drop 永久泄漏。共用一次失败清理，测试略小/等于/略大于 4096 的正常分段、一次等待、两阶段等待、取消与普通 I/O 错，量主环喂狗/回滚抖动、错误时立即和 drop 后 FD。现有 :2447–2482 只测短接收及大**发送**，:1682–1752 是另一条显式 deadline 的通知路径。

<a name="b6"></a>

**B6 · 中高 · “可读”不是“整帧可用”。** [conn.rs:1107–1137](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L1107-L1137) 的 next_incoming(0) 只为首字节做零等待，随后阻塞完成；[httpd/src/bridge.rs:708–782](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/bridge.rs#L708-L782) 建立 SSE 后这样排空，没有给这条连接设 server_io_timeout，分段时可能长期不回外部 poll 处理 HTTP 端断开；[procd/src/main.rs:2995](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L2995) 有总线预算但仍可能拖慢循环。改用 :1140–1210 的增量接口加外部半帧期限、每轮公平预算和断开优先级，保留已有消息顺序及 FD。测试两端错开关闭、分段与持续正常事件并行，量连接回收时间，不能用一次空 socket 的立即返回证明非阻塞。
- 增量接口本身有不同成本。[dnsmasq/src/ubus_service.rs:145–179](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/ubus_service.rs#L145-L179)、[odhcpd/src/control.rs:563–575](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/control.rs#L563-L575) 用它；:1171–1180 将 rx 扩到整帧，:433–451 大帧又分配并复制整 blob，:1249–1293 再 clone DATA；:292–297 只重置位置，大 rx 可常驻。:3036–3087 的容量断言测的是另一 API。分离定长读前缓冲和可转移的单帧接收状态，大帧以 owner+range 交付，小 DATA/大信封仍只取小片，必要时缩容；保持 :2390–2444 的跨轮不等、先到 FD 保活、下一帧不丢。两套 API 都测大→连续小的驻留、复制字节与尾延迟。

<a name="b7"></a>

**B7 · 中高，资源风险 · 单帧有界不等于请求有界。** [conn.rs:490–504](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L490-L504)、563–604 同步等待期间按整帧累积 DATA 和非匹配的其他消息，没有总量/条数预算；保留的调用还带 FD。:1024、1078–1089 通知队列已有双上限，两者不同。典型等待点是 [netifd/src/ubus.rs:374](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/src/ubus.rs#L374)、[rpcd/src/uciobj.rs:1002–1010](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/uciobj.rs#L1002-L1010)、odhcpd/src/control.rs:389–395。[libubus.c:77–150](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus.c#L77-L150) 旧 pending 副本不保留 FD；[libubus-req.c:24–50](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus-req.c#L24-L50)、368–394 能边到边处理 DATA。不要恢复丢 FD 的旧逻辑。
- 统一计数和有界高水位，按服务选择流式归约、退避、明确失败和重连，不能悄悄丢某次调用或把部分列表当成功。HTTP 要等最终 STATUS 再决定响应，不能提前发。分别测正常大对象列表、同步等待中交叉调用、通知、慢消费者、超时后迟到和恢复，记录消息数、总字节、FD、公平性和内存峰值。通知追踪的代理+16 槽是 [libubus.h:29](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus.h#L29)、[libubus-req.c:439–474](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus-req.c#L439-L474) 的历史上限，不能解释成任意规模所有订阅者都已响应。

<a name="b8"></a>

**B8 · 中高，确认 · 数据没发出去，调用者却收到成功。** [conn.rs:1320–1329](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L1320-L1329)、1383–1394 在 DATA 超出单帧上限时仍单独发原 STATUS，:3352–3372 甚至锁定了本地 Err、对端 0。[rpcd/src/main.rs:170–180](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/main.rs#L170-L180) 丢弃该 Err，多段也忽略逐项错误；例如大型整包查询，[uciobj.rs:358–390](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/rpcd/src/uciobj.rs#L358-L390) 的 64 KiB 只是预留提示。httpd/src/bridge.rs:342–384 可据此回成功空结果。不是所有服务都有此问题：logd/src/main.rs:475–489 已回非成功，netifd/src/main.rs:80–89 则可能没有终态。C [libubus-req.c:199–230](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus-req.c#L199-L230) 的独立发送和代理丢连接也不是可靠交付的标准。
- 先核实际编码长度，可本地拒绝时确保仅一个非成功终态；已经写了半帧就关闭而非补帧。只有契约允许且消费端正确合并时才分段；不能拆开容器。跨服务对照正好容纳、超界、子项失败、no_reply 和写中断，检查双端观察、连接复用、错误码和下一请求。无须在真实总线上做压力测试才能修正状态机。

<a name="b9"></a>

**B9 · 中 · 排队和时间身份。** [conn.rs:481–487](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L481-L487) 的 16 位序号跳过零，:523–534、569–580 在干净超时后复用连接，仅靠 seq、peer、类型配对。若同目标有跨整个环的迟到回复，有把它当新调用的理论窗口。C [libubus.h:169](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus.h#L169)、[libubus-req.c:55–66](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus-req.c#L55-L66)、412–437 也用有限宽度（不同的是会用 0）。不改线格式，标记未结清号直到迟到终态，接近耗尽时只在可控的重连边界换代，保持订阅与待回滚事务。用假时钟和缩小的逻辑环模型验证交错与换代，不把它列为现网故障。
- [readiness.rs:109–130](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/readiness.rs#L109-L130) 在 EINTR 后重用整个相对 timeout，fallback :202–214 同 P1。有限等待改绝对截止，保留负值等待；HTTP [main.rs:1085](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/main.rs#L1085)、[odhcpd/src/control.rs:655](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/odhcpd/src/control.rs#L655)、ubusd/src/main.rs:131 分别测定时唤醒。:23–36 并非所有 Linux 都用 epoll；:173–188 fallback 改 interest 忽略新 token，与 Linux 不同，现有目标同 token 无实际影响。connect.rs:72–109 将 errno 写成整数字面，若扩架构改用 rustix 符号。保留 :167–360 针对 Linux backlog 和分段 HELLO 的测试；C [libubus-io.c:430–459](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus-io.c#L430-L459) 还验证 local ID 非保留值，conn.rs:216–221 只核类型，建议补握手不变量。

<a name="b10"></a>

**B10 · 中 · 注册、查找和对象身份不对称。** [conn.rs:785–792](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L785-L792)、836–842 支持非文本路径，[dnsmasq/src/ubus_service.rs:112–117](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/ubus_service.rs#L112-L117) 使用；:610–674、678–702 lookup 要求 UTF-8，列表会略去这些对象。C [libubus.c:157–228](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus.c#L157-L228) 的列表要求 ID、路径、类型，标量取末个 ID，不要求路径完全一致；Rust 取首个路径匹配，:2080–2137 明确锁定。保留精确查找可取，不建议让通配查询决定具体写目标；增字节查找与有损展示分层，验证不合法文本但合法字节、零/多匹配及最终错误。
- :823–856 的匿名注册也发空 SIGNATURE，C [libubus-obj.c:216–248](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus-obj.c#L216-L248) 无名对象不发；:762–771 删除只看 STATUS，C :251–290 还要求得到 ID 确认。匿名类型的额外登记成本看 broker 分支，不应只比调用返回。核对常规 subscriber、同名对象反复创建释放、同类 type_id 复用及断线恢复后对象表和消息。频道、自动订阅和 libubus-acl.c 的客户端 API 并非 [lib.rs:1–4](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/lib.rs#L1-L4) 声明的完整替换范围。

<a name="b11"></a>

**B11 · 中价值候选 · 保留已经做对的合并，去掉双向的剩余搬移。** [conn.rs:1320–1388](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L1320-L1388) 已能借用 DATA 并合发 STATUS，反向 :114–140 大帧虽保留分配却仍挪整段，:24–34 再拼接，:678–702 lookup 列表再拷签名。:706–756 三份近似构造，:898 先复制一遍；C [libubus.c:270–280](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus.c#L270-L280) 为共享全局缓冲需要第二份，Rust 局部借用没此要求。以 request_with_data 的借用/转移为内核，把“只取状态、首项、逐项、保留多帧”分开，减少重复尾移；HTTP 已有 [bridge.rs:259–275](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/httpd/src/bridge.rs#L259-L275) 单 DATA 借用。发请求可仿 reply_data 做固定头+借用参数+padding 的向量写。核对 [libubus-io.c:34–50](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus-io.c#L34-L50) 的外层类型、同帧同 ID 与跨帧的区别，保留最终错误、半帧关闭和 SCM_RIGHTS 只随首段发送；大小包分开测真实 sendmsg/recvmsg、复制和分配，不以指针相等代替零复制。
- **诊断小项**：[blob.rs:197–202](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/blob.rs#L197-L202)、465–470 已隐藏正文，[conn.rs:15–60](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L15-L60)、[msg.rs:118–123](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/msg.rs#L118-L123) 和 blob.rs:16–20、129–134 的派生 Debug 仍会带原始数据。这是接口风险，不推断当前日志有敏感内容。改为长度、状态、类型及必要 ID，测试所有嵌套 Debug 不回显占位值。

### ubusd：成功的含义、通知扇出与并发公平

本节相对 components/ubusd/src，C 为同一 [ubus 提交](https://github.com/openwrt/ubus/tree/24864e7840b3a02a9ef76284a373f6b2f00b8a9b)。不能把“与原版都丢”当成“交付成功”，也不必放弃现有的顺序和分段优化。

<a name="ub1"></a>

**UB1 · 高优先级，确认状态机 · 成功回复可能少了主体，代理是 B8 以外的第二道边界。** [client.rs:12–17](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/client.rs#L12-L17)、64–66、182–220、226–263、325–342，[server.rs:246–293](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/server.rs#L246-L293)、298–318。发不完且等待队列余量不够，enqueue 不报告拒绝，两种 bool 发送都无 false 分支。一个较大的 DATA 不能排进队时，较小的成功 STATUS 仍可能排进去。已完成注册时这会丢对应 ID，接收者只见成功码并不代表知道注册结果。队列按含头剩余字节记账，而线格式上限只约束 blob，单条也要核对。[ubusd.c:143–190](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd.c#L143-L190)、[docs/contracts/ubusd.md:70–85](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/ubusd.md#L70-L85) 解释了历史行为。client.rs:986–1027 只证合并与分开发同样处理容量，并非完整交付。不是文档已更正的“旧 offset 污染下一帧”猜测。
- 将结果显式分为已送、排队、拒绝及致命错误；有回复的本地操作先留足 DATA 和终态预算再提交，不够就挂起或明确失败。中继与已生效的操作不能伪造可安全重试的失败，不能完成的部分帧要关闭并标为结果未决，重连后核对实际对象。保持 no_reply、通知约定、监视镜像顺序、SCM_RIGHTS 恰一次以及 ADD 事件先于回复、REMOVE 事件夹在回复间。保留 :517–577、715–741 的有界 LOOKUP 续传，尤其是按路径而非 C [ubusd_proto.c:189–285](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_proto.c#L189-L285) 的悬置对象指针。用假发送器覆盖直写、暂缓、短写、队列转移与失败，检查完整帧、调用终值、提交状态、释放和恢复；不要把镜像当作接收回执。
- :198–219、275–315、346–382 在短写后仍拷整 blob，即使稍后会拒收，且首次发送已有进展的 FD 仍可能留到整条出队。先判预算，借用输入只留未写尾，已有 owner 时比较移交整块与复制尾部；首字节成功转移后尽早放本地副本，保留失败重试前的所有权。测慢消费者的活 FD、分配、剩余字节和实际持有字节。不要给快路径添加共享引用成本。

<a name="ub2"></a>

**UB2 · 高价值规模候选 · 保持“新对象先访问”不要求在向量头插。** [server.rs:150–160](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/server.rs#L150-L160)、445–451、482–513，[obj.rs:237–267](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/obj.rs#L237-L267)。一个连接连续注册 n 个对象，头插需移动 n(n−1)/2 个旧 ID；整体断开先 clone，再对缩小的 owner 列表共检查 n(n+1)/2 次。每次还扫当时全部事件模式，即便该对象没注册模式。订阅的两侧向量也有头插、克隆、找位、前移。[ubusd_obj.c:162–224](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_obj.c#L162-L224) 的双向链在已知边时常数摘除，但无需照搬指针和逐项分配。
- 先尾插、逆序迭代，整表断开 take 后逐个 pop；普通单删用逆向找位。稀疏模式加按对象的有无标识；大图才值得带代际的槽位与双向边索引。保持重复订阅的次数及最近一次先撤、首末 ACTIVE 转换、逐对象清模式时刻、未删除对象仍应收到的事件、ACL 查询顺序。不能 swap_remove，也不能预先删光所有模式。小表可能紧凑线扫更好。以相同注册、订阅、单删及断线脚本对照两端事件序列、引用计数和残留表，按规模和扇出分桶测搬移、内存与旁路调用 p99。
- B10 的匿名空签名确实进入 [server.rs:374–426](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/server.rs#L374-L426)、452–457 与 [obj.rs:130–157](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/obj.rs#L130-L157) 的类型表，返回额外 OBJTYPE，删除也有额外工作。空签名与**没有**签名是不同线语义，不能在代理统一合并。只在调用者确定不需要类型时按 C 匿名对象路径省略，比较订阅、删除回应和表大小。

<a name="ub3"></a>

**UB3 · 中高价值候选 · 事件已经只编码一次，通知和监视还没有用足这条经验。** [server.rs:966–1015](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/server.rs#L966-L1015)、1576–1608 与 [ubusd_proto.c:358–401](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_proto.c#L358-L401) 每个接收者重建通知；Rust 还复制方法、订阅向量、凭据及成品。:1454–1491 监视取 ID 快照后为每项从头查序号，m 个唯一监视者 m(m+1)/2 次比较，再逐个 clone 整个镜像；[ubusd_monitor.c:76–103](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_monitor.c#L76-L103) 只遍历一次。
- 分借注册表和客户端，按 :1215–1407 事件路径延迟且单次编码通知，显式记录 OBJID 槽位（NO_REPLY 可在前，不能硬套 :1613 的偏移）。监视直接迭代可变条目并借用同一 payload，只有排队才持有。余下是必要的逐连接发送，不能把 O(k·正文) 的组装省掉说成端到端 O(1)。保留订阅者状态在前、每项序号、同连接重复接收、镜像及队列独立性。基于 :2134–2383、2553–2681 镜像顺序和复用测试加 NOTIFY 对照，分别测单/多接收者、带/不带监视、排队比率和每消息复制。
- **更直接的调用契约错误**：[ubus/src/conn.rs:878–904](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubus/src/conn.rs#L878-L904) 声称 None 匹配所有，实际省略 pattern，[server.rs:1095–1129](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/server.rs#L1095-L1129) 定为 INVALID_ARGUMENT。C [libubus.c:247–280](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/libubus.c#L247-L280) 配 [ubusd_event.c:56–97](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_event.c#L56-L97) 亦然。[procd/src/main.rs:1157](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/procd/src/main.rs#L1157)、2845 和 odhcpd/src/control.rs:368 传 Some，不是这两个现网监听已失效。将 API 改为必须明确选择模式，或先定义 None 并在客户端显式编码全匹配，保持 ACL；对照省略、明确指定、受限监听及事件次数，不能悄悄扩大现有订阅。

<a name="ub4"></a>

**UB4 · 中，风险 · 让出事件循环与恢复输出兴趣都应有保证。** [main.rs:145–202](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/main.rs#L145-L202) 修改监听集合失败不记录也不安排重试；若无新事件触发，积压写可能不再被唤醒，反向失败可能多次空转。:215–319 只有瞬态 accept 失败有次数预算，成功不断或单连接持续读满时没有明确轮次上限。C [ubusd_main.c:60–236](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_main.c#L60-L236) 的排空策略也不是公平性保证。[server.rs:174–190](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/server.rs#L174-L190)、212–243、609–610、709–710、737 与 main.rs:175–181 还会反复收集并查询同一 ID；:1365–1407 的直写无变化不入表值得推广。
- 先对 interest 失败有限重试或有序摘除，记录状态，避免摘除产生的其他待写通知遗失；每客户端一个脏标志，只在需变更时入表。对 accept、帧、字节和大结果遍历设轮预算，保留同连接顺序并显式再调度用户缓冲中的完整帧。[client.rs:385–422](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/client.rs#L385-L422) 的 end_read 假定仅余残帧，不能在任意帧间直接调用，否则 FD 归属不再有保证。测试用假 poller、交错完整消息、信号、半关闭与延迟可写，量待机 CPU、旁路延迟与吞吐。残帧每轮复制出来再搬回，若实测分段多，考虑有上限的临时块池；保留 :625–666 的空闲不持有读前缓冲目标。
- **启动差异**：[main.rs:45–66](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/main.rs#L45-L66) 使用文本参数且仅支持分开的参数，[sys.rs:47–80](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/sys.rs#L47-L80) 先有文件副作用再检查路径，backlog 写死 64；C [ubusd_main.c:337–365](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_main.c#L337-L365)、libubox [usock.c:55–71](https://github.com/openwrt/libubox/blob/7dd127841e82eb1cfb61185da37dde7b9bd9ba6d/usock.c#L55-L71) 与 musl 1.2.5 include/sys/socket.h:328 的请求值为 128，实际仍受内核约束。使用字节路径并先验证，限定只清理预期的陈旧 socket；决定兼容 getopt 的紧凑写法与父目录策略，按启动并发和连接重试开销选 backlog，验证普通冷启动、密集重连及无效参数无副作用。sys.rs:20–44 的带密钥计数不是身份凭据；保留独立所有权裁决和活跃 ID 冲突重试。

<a name="ub5"></a>

**UB5 · 中，取决于 ACL 与对象规模 · 缓存结构，不缓存过期许可。** [server.rs:625–710](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/server.rs#L625-L710) 先按未过滤签名估算 16 KiB 批次，再编码到 scratch 再复制；:766–800 每个方法都走 [acl.rs:59–104](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/acl.rs#L59-L104)（非特权路径），又从头扫规则、组和方法。:1141–1150、1240–1259 事件模式也从头开始，字典序较后的无匹配事件可能扫到底。与 C [ubusd_proto.c:160–187](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_proto.c#L160-L187)、[ubusd_event.c:146–191](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_event.c#L146-L191) 相似不是性能理由。路径共享 Rc 和现有 BTree 范围续传值得保留，没理由为单线程引入锁。
- 类型预存签名填充长度和紧凑方法偏移，符合批量条件时直接编码进带检查的尾部。按对象每次查询只投影一次有效权限，重载或跨轮恢复重新判定；模式多才改用按前缀的有序桶或压缩前缀树，保持同键注册序、精确与部分共存、单对象去重以及 :1215–1225、2408–2457 的回卷清标记。差分 :2766–3081 的原始字节序、类型缺失、因权限过滤为空、恢复时删改、镜像和流水线；测小表开销、前后缀分布、有效方法比、分配及指令。
- 冷路径：[acl.rs:107–123](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/acl.rs#L107-L123)、239–286 克隆身份并二次复制方法、私有表，[server.rs:1410–1450](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/server.rs#L1410-L1450) 再临时收集。按文件共享身份、构造器按值移动、迭代私有表并直接写字段即可，测重载峰值及查询输出。**治理**：acl.rs:125–170、198–237、[sys.rs:126–141](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/sys.rs#L126-L141) 对目录、文件或身份信息不完整的处理与干净的有意撤销不能混为一谈，C [ubusd_acl.c:181–223](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_acl.c#L181-L223)、534–593 的惯例也不是充分约束。建议对同一打开对象校验并读取，字节级提取所需组信息，明确区分未解析身份、加载失败和成功的新快照，保证无意外授权，记录代际与失败数；用模拟身份和配置快照检查重载通知、撤销、拒绝和恢复。

<a name="ub6"></a>

**UB6 · 高优先级，确认基准错测 · notify 模式甚至没有在测通知投递。** [components/ubusd/examples/bench.rs:66–106](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/examples/bench.rs#L66-L106)、154–181，[tools/r39_inner.sh:12–32](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r39_inner.sh#L12-L32) 和 [tools/r82_bench_full.sh:96–108](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r82_bench_full.sh#L96-L108)。注册 bench.target 的是 serve 连接，另一个计时进程查 ID 后发 NOTIFY；server.rs:966–983 与 C [ubusd_proto.c:358–380](https://github.com/openwrt/ubus/blob/24864e7840b3a02a9ef76284a373f6b2f00b8a9b/ubusd_proto.c#L358-L380) 均要求该对象归属发送连接。计时端的 ubus/src/conn.rs:937–950 只做发送，不消费拒绝状态；也没有订阅者。这里测到的是发送侧和拒绝路径的混合，不能当作正常扇出、接收吞吐或端到端延迟，也会影响包含此阶段的总 CPU 数。仅质疑该指标，不外推到其他轮次或数据平面的测量。
- 改由 owner 发，独立订阅者用序号和总量确认投递，拆开提交、代理消耗和到达时间。另列无订阅与拒绝成本；invoke 验返回码与正文，lookup_all 核对数量，独立核每项失败、并发完成率与样本数。微秒整数截断会向下取整，短耗时的相对误差可能很大，保留原始纳秒分布。[r39_inner.sh:26–57](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r39_inner.sh#L26-L57)、[r39_ubusd_bench.sh:20–35](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r39_ubusd_bench.sh#L20-L35) 的超时与退出码不严格，[r82_bench_full.sh:40–48](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r82_bench_full.sh#L40-L48)、121–174 对失败命令也计时，:195–197 嵌套 shell 复用 i，不能直接把标签当次数。:28–38 的宽范围清理不应跑在共用机器或在线路由；只回收该次隔离任务持有的进程，并检查每阶段前置条件与进程身份。原生镜像也不能靠 /rom 路径就判定 C 基线。
- 证据边界：同目录 [profile.rs:118–211](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/examples/profile.rs#L118-L211) 逐帧核对的背压夹具比只看首答强，但 :225–308 是 socketpair、含复制与排空，不含完整 poller，且期待值有的来源于同一实现。[event_memory.rs:45–56](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/examples/event_memory.rs#L45-L56)、154–190 统计含输入 clone，[heap_support/mod.rs:12–57](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/examples/heap_support/mod.rs#L12-L57) 与 registry_memory.rs:18–61 计请求堆，realloc 只记净变动，不是 RSS 或复制峰值；method_memory.rs 与 registration_memory.rs:21–117 可共享夹具并保留凭据差别。fuzz.rs:105–146 观察的是首帧类别及部分状态，不等于全响应；:270–276 两个不同名称实际用了同一个方法。wireprobe.rs:419–607、665–722、990–1052 已分别核对删除顺序、完整续传、三项常用 FD 帧约定与三项另列的读前约定，不能压成“全部等价”。

<a name="dns"></a>

## 4. dnsmasq 的协议、调度与数据结构

### DNS 转发 · 不是“关掉新功能就与 C 完全相同”

本节省略前缀 components/dnsmasq/src/dns/。对照 [dnsmasq 2.93 原包](https://thekelleys.org.uk/dnsmasq/dnsmasq-2.93.tar.gz) 的 src/ 行号；[OpenWrt 200 补丁](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/services/dnsmasq/patches/200-ubus_dns.patch) 在 forward.c 改的是 doctor 条件，未改变下面的选择/回包顺序。C forward.c:420–437、471–507、1255–1274 对首次/周期探测、多发、重试和全 REFUSED 有各自语义；TCP :2105–2182 的超时、旧连接 EOF 仅重连一次与 UDP 重试分离。Rust 将这些责任拆到 forward.rs、forward_service.rs、upstream.rs 和 tcp_exchange.rs；保留单 owner 和每连接快照，别将独立测试 helper [upstream.rs:128–184](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/upstream.rs#L128-L184) 当生产 TCP 实现。

<a name="d1"></a>

**D1 · 中 · 确认 C 顺序差异，关闭容错也存在。** C forward.c:1226–1243 先更新 last_server 再做 ignore-address；Rust [daemon.rs:1416–1425](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L1416-L1425)、[upstream.rs:2016–2031](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/upstream.rs#L2016-L2031) 先忽略，[forward_service.rs:346–352](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/forward_service.rs#L346-L352) 才会更新偏好。前提是明确设了 ignore-address、合法 NOERROR 命中，且没有另一条答复立即覆盖偏好。当前请求两边都可继续等，但下一次非严格选路或新 TCP 快照（daemon.rs:624–630）可能不同。用两个正常应答源和一项配置策略，在首个应答被过滤后、第二个应答前比下一条请求发往何处；若这是有意不提升被忽略的服务器，保留 Rust 行为并记录兼容决策。不能简单提前整个 complete_reply，因为它还会消费计数和释放套接字。

<a name="d2"></a>

**D2 · 中 · 确认索引维护缺口，实机触发率未知。** [source_sockets.rs:123–125](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/source_sockets.rs#L123-L125) 定义持久源，[upstream.rs:1184–1225](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/upstream.rs#L1184-L1225) 建立服务器到 token 的映射。:1427–1440 终止失效 socket 时删除实体但没清对应的持久索引；下次使用时 :1322–1393 仍假设实体存在。普通一次接收错误不会走终止路径，不应把它描述成普遍故障。集中退役逻辑，按 token 一并移除所有映射；失去固定绑定时保持绑定语义，重新建立失败就明确返回。扩展 :3777–3817 已有的内存错误桩，覆盖固定源、共享源和下一次正常请求，不要破坏 :2470–2515 的“仍存活服务器复用旧绑定”。

<a name="d3"></a>

**D3 · 高 · 状态机缺口已确认；持续空转待在隔离环境计量。** [upstream.rs:1024–1055](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/upstream.rs#L1024-L1055) 以最早 hedge/retry 为唤醒点；:1567–1634 到期以后，若组不再存在，直接 continue，旧闹钟不清；[forward_service.rs:357–379](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/forward_service.rs#L357-L379) 中缺组的 fast retry 也没有推进。不是所有重载都会如此：真正被移除的服务器会取消事务；环路排除等只改变路由组而保留在途交易的路径（[daemon.rs:753–801](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L753-L801)、forward.rs:602–623、upstream.rs:2833–2862）才需重点测。还要求已安排补发、没有及时新答复。生产 ForwardTable 不按测试的固定时限强制释放（:1064–1097、2865–2931）。因此 ../main.rs:4472–4482、4661–4668 有可能反复得到已过期的唤醒时间。建议在取出到期事件时先消费该次闹钟，只让可执行计划重排；组恢复前暂停相应 retry，同时保留原应答接收资格。假钟测试“可路由→仅保留旧请求→恢复或正常回收”，逐步断言下一次截止严格向前、没有额外发送、延迟应答仍可达。

<a name="d4"></a>

**D4 · 中 · 已证实健康记账取决于调度分支。** [forward.rs:573–593](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/forward.rs#L573-L593) 中同一 SERVFAIL，在单发时是 Retry，而周期广播时可以是 Deliver。[upstream.rs:2029–2095](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/upstream.rs#L2029-L2095) 只在前者记失败，后者会 record_udp_success 并清连续失败；Wait 分支里已答 REFUSED 的服务器没有加入 answered_servers，若整个事务后来过期，:2181–2193 仍会记一次未答。另:1640–1683 一整轮 hedge 发送不成功，会给候选地址记失败，:1749–1755 表明原因也可能仅是本机没拿到发送 socket。不能把“可交付的最后一个包”“上游可达”“有效解析”和“本地资源可用”当成一个指标。将判定与 C 的客户端交付动作分开，保留 NXDOMAIN 正常语义；按单发、广播、对冲，交叉 NOERROR/NXDOMAIN/SERVFAIL/REFUSED、无响应、本地 I/O 失败，核对每地址记录恰好一次，关闭模式不写健康表。

<a name="d5"></a>

**D5 · 中 · 确认行为边界，是否调整取决于产品契约。** [resilience.rs:320–359](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/resilience.rs#L320-L359)、417–480 的半开租期只给排序首位；[upstream.rs:1455–1501](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/upstream.rs#L1455-L1501) 可以把整个“健康”组广播，且全开时有降级，:1531–1564 对重试允许回退。TCP 是只读排序，[daemon.rs:579–623](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L579-L623)、tcp_upstream.rs:189–208 保留全部备选并尊重 strict-order。不是跨所有通道强制暂停、不并行的熔断器。resilience.rs:586–632 测到的是单候选租期和有健康备选时的排序，不是所有实际发送。另因 :324–326 指数只移位至 4，自定义冷却的有效上限是 min(配置上限, 16×基础值)，默认 30 s 起、300 s 封顶不受影响。把“全不可用允许降级、何时算探测、是否允许同时探测”写进决策，若要强制单探针则按实际将发往的地址申请租期。用两个同时过冷却的地址与一个健康地址核验普通、周期广播及两个并发 TCP 快照。

<a name="d6"></a>

**D6 · 低至中 · 确认重复工作，绝对收益待测。** 热路径有三项较可量化：
- [forward.rs:573–597](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/forward.rs#L573-L597)、680–694 会先排一次带 socket 的 Completed，finish 又排一次（常为空）。[upstream.rs:2127–2132](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/upstream.rs#L2127-L2132) 在 consume 之前已移除 transaction，:2169–2206 每条 release 都 release_owner，外面再一次。故这一条正常完成路径中，:1411–1425 的全 socket retain 会进入三次，另有逐 token 的 remove。对“已完成并马上 finish”的路径批量去重或合并清理，不删独立 API 的提前释放语义。逐个验证共享、固定、溢出、探测引用、取消与丢弃最后一个引用。
- 容错打开时 :2066–2111 即将删除的 tx 仍先向 answered_servers 插入并 clone attempts；:1268–1277 为找空池位反复遍历全表，:1306–1321 用 Vec 收集兼容引用只为长度和最后一项。先分借 health 与 transaction、只读遍历；用单遍计数与最后匹配，保留原轮转顺序。只有池高水位确实常见时才值得引入空位索引。
- [routing.rs:201–281](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/routing.rs#L201-L281) 搜现有规则桶和旧组均为线性查找，批量重建最坏二次；:417–428、466–480 每 TCP 连接克隆、排序再收回 HashMap，[tcp_upstream.rs:189–208](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/tcp_upstream.rs#L189-L208) 反复 position/remove。路由条目少时不必为渐近阶数换复杂结构；先测常用配置与较大合法规则集。若快照明显，优先 Arc 共享只读规则、连接单独持有顺序及 socket。不要跨重载共享活动连接。

三项分别统计每个完成事务的遍历次数、分配及字节、系统调用、CPU 和延迟分位；实验分命中/未命中、容错开/关、单请求/并发以及正常/降级，不把算法计数换算成未测的毫秒或百分比。

<a name="d7"></a>

**D7 · 中 · 确认重复工作，收益待测。** 已有拥有所有权的上游包（[upstream.rs:2127–2132](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/upstream.rs#L2127-L2132)）。[daemon.rs:1582–1593](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L1582-L1593)、1619 与 [reply.rs:364–395](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/reply.rs#L364-L395) 先复制完整包一次。:1711–1775 对每个正常接收者又 clone、prepare_udp_reply 中 to_vec、limit_udp_reply 在无需截断时再 to_vec（reply.rs:409–425）。仅计这段、单收件人、不截断就是 4 次整包逻辑拷贝，不是 4 次实测堆分配，更不代表命中路径。先让 limit 的未截断分支直接交出 Vec，prepare 接受所有权或原地转换；末位复用原包。再考虑 C forward.c:1442–1450 的一次策略、多次投影：仅在证明大小写、别名改写、签名/OPT、缓存提交、日志顺序均不变后才上移共有策略，不能让 doctor 等副作用重复。reply.rs:24–111 与 :120–253 两套“先验证、后搬移”重复；可共享压缩指针重定位，保留 ANY 特例。普通应答、混合上限/大小写多收件人和无需回包刷新分别测分配、复制字节与尾延迟。

<a name="d8"></a>

**D8 · 低 · 确认发送顺序和额外日志差异。** C forward.c:1471–1492、1495–1529 第一遍发完整包，第二遍发本地截短包；额外日志 duplicate 位于“是否放得下”判断以外。[daemon.rs:1483–1553](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L1483-L1553)、[../main.rs:6048–6051](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L6048-L6051) 依收件人次序入队并发送；小上限接收者可能先得到截短包。:1507–1516 日志在非上游 TC 且本地截短时漏记该额外接收者；../main.rs:5925–5942、6040–6043 先发日志再发响应。这是程序调用顺序而非保证网络抵达次序。以两种普通 EDNS 上限的合并请求正反顺序，比较每个 ID、大小写、TC 及日志序列；要求严格相容则分两批输出并按 C 记录，非严格则标明差异。

<a name="d9"></a>

**D9 · 低 · 辅助 API 分歧，非主程序回归。** [service.rs:118–175](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/service.rs#L118-L175) 要求逐帧交付；:543–556 阻塞 helper 却先聚合整次 read，后继帧解码错误会吞掉同批已完成的前帧。[../main.rs:3233](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L3233) 正确使用 push_frame。统一用逐帧循环，扩展 :650–658 从解码单元到阻塞 helper 的边界测试。[daemon.rs:987–1020](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L987-L1020) 的简化 handle_udp 也不像 :1157–1172、1229–1235 返回命中前标记预取；生产 ../main.rs:5563–5602、5890–5928、6006–6026 分快慢两路消费标记。勿用简化 helper 给生产预取覆盖背书。

### DNS 缓存 · 命中结果相同不等于状态相同

C cache.c:453–490、642–690、714–840、843–916，Rust [cache.rs:99–116](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/cache.rs#L99-L116)、816–820、907–1056、1187–1258。最大再最小 TTL、零 TTL、过期与“已陈旧”的边界、先淘汰后提交、失败后下一次 start_insert 才清 pending、CNAME 重用目标槽的代际、无效别名丢弃和计数都是重要约束。TCP 快照缓存并非整体零拷贝：cache.rs:293–329 共享 64 项内容块和 64 个名称分片，克隆 slots、reverse_chain、pending 及两组 Arc 根。:1240–1254 还独立复制转移记录（C 则通过管道）；分别计量 accept、第一次写分离和提交，不应只测热读。

<a name="d10"></a>

**D10 · 低至中 · 确认回收范围不同，实际影响与哈希布局有关。** C cache.c:518–525、541–605、1190–1246 的正向插入和查询清同一桶中其他已过期/失效项；[cache.rs:948–995](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/cache.rs#L948-L995)、1341–1379 只访问同名索引，空槽尚存时没有全局回收。例：长名称配额已用尽但其中一个已过期，仍有普通空槽；另一长名在 C 同桶时可释放前一个名额，在 Rust :1029–1032 可提前失败，影响后续命中/上游数。C config.h:46、cache.c:181、787–802 与本实现均以 75 字节和容量十分之一为界。优先为长名配额压力补独立到期检查，或明确接受不同清理时机；涉及差分保证时在 C 桩中观察真实桶，比较同桶、异桶、同名三组及计数，不能假设两个程序有相同哈希。

<a name="d11"></a>

**D11 · 中 · 预取范围和成本边界。** [cache_engine.rs:147–232](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/cache_engine.rs#L147-L232) 的原地路径限定原始 0x0100、单问题、无附加记录的未过滤新鲜 A/AAAA，只写 flags、ANCOUNT 和尾部记录，因此 [../main.rs:5587–5594](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L5587-L5594) 还原前两处后截回原长是有依据的。普通路径 [daemon.rs:1163–1170](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L1163-L1170) 即使配置关闭也再次求当前时间作为标记函数实参（展开后是否保留需看构建），启用后 cache.rs:862–884 分配规范化名字并再次查索引。只检查初始名称，别名长 TTL 而末端即将过期时不触发；按地址存的反查和通常的 NX 标记也不在常规类型匹配里。:171–178 最短提前 1 秒，所以 2 秒 TTL 在剩 1 秒时就可能预取；高频重复查询还受转发合并影响。这里确认的是代码范围，不等于应预取负答案或每次都会额外发包。用短 TTL、别名分层 TTL、负答、PTR 和真实热门/冷门分布分别核对触发、合并、实际发送、命中 CPU 与刷新成本；让已选 RRset 带出标记和同一次 now，先决定是否需要覆盖链末端。

<a name="d12"></a>

**D12 · 中 · 确认复杂度，未证实是当前设备瓶颈。** [cache.rs:1405–1422](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/cache.rs#L1405-L1422) 每次反查复制整条 reverse_chain；:1449–1458 每次删除（含普通正向）都 retain 反查链。因此同轮回收 n 条、反向项有 r 条，维护成本可达 O(nr)，还不含桶扫描。:1003–1015 即使正向逐出也会克隆仅反向比较才用的 data；:1680–1714 IPv6 逆向名每半字节 format 再 collect/join。先跳过正向删除的反链维护和不需要的数据克隆；批量移除时稳定保序并在单处更新索引，不能改变 PTR 次序与 LRU。:1372–1377 分配槽号向量，[cache_name_index.rs:81–95](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/cache_name_index.rs#L81-L95) 每个匹配再两次 position 加区间轮转，大 RRset 最坏二次。单项与新鲜双栈对已有特判，不建议给每个普通域名加常驻索引。实测小/大 RRset、PTR 比例、批量过期、持有 TCP 快照时首写分配与父子隔离；保留 :154–175 混合类型轮转顺序测试。

<a name="d13"></a>

**D13 · 低 · 确认 TCP 对上游单侧 CD 的策略更保守。** UDP C forward.c:1368–1369 在恢复前检查原答 CD。TCP :2593–2597、2633–2651、2705–2718 的该检查在 DNSSEC 验证编译及选项内，随后先恢复请求 CD 再进入 rfc1035.c:1135–1141。当前无验证镜像中，普通可缓存请求 CD=0 而上游答 CD=1 时，Rust [tcp_service.rs:682–726](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/tcp_service.rs#L682-L726)、[cache.rs:63–75](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/cache.rs#L63-L75) 则取 ExtractOnly；:803–810 已将它写为预期。不是客户端 flags 错误；差别在下一次命中和父缓存导入。保留保守策略并记录有意差异，四种 CD 组合分 TCP/UDP 比对是否提交、是否转移、是否只发生前序移除。

<a name="d14"></a>

**D14 · 低 · 诊断覆盖不足。** C forward.c:766–776 在上游 NOERROR 且未声明递归时警告并依日志选项去重；[reply.rs:384–391](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/reply.rs#L384-L391) 直接置 RA，未找到对应诊断。C rfc1035.c:894–900 对 ANY 及同 owner 不同类型逐项记录，:1079–1089 对 ANY 的 NX 也记；[cache_engine.rs:1488–1518](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/cache_engine.rs#L1488-L1518)、1593–1612 没有这两类对应分支。下一步用正常权威/递归回答、混合记录和 ANY 负答核对日志数和去重，勿改正常线包。另 :2124–2148 用展开后至少 24 字节筛 SOA，C :575–639 按两名称加 20 字节判断；极短根名组合需单独确认，属低置信边界而非一般负缓存失效。

<a name="d15"></a>

**D15 · 中 · 确认动态别名的陈旧位丢失。** 前提：允许 stale，动态缓存 CNAME 尚新，链尾 A/AAAA 已陈旧但仍保留，且对应类型被过滤。C rfc1035.c:2036–2068 先计陈旧再过滤。[cache_engine.rs:795–797](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/cache_engine.rs#L795-L797) 只计别名，:1051–1055 过滤直接返回，排在 :1065–1067 终端陈旧判断前。故仍可能返回相同的 CNAME 和过滤 EDE，却不会走 [daemon.rs:2129](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L2129)、[../main.rs:5967–5988](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L5967-L5988) 的 stale 刷新。将所选终端 RRset 的陈旧聚合放在过滤前，不要把无关类型或已过保留期的项计入。现有 daemon.rs:3507–3589 是配置别名，daemon_cache_tests.rs:1139–1191 是未过滤动态别名；daemon_stale_tests.rs:20–35、132–135 甚至明确排除过滤。交叉这两组用例，在到期恰好、后一秒、保留期截止分别断言 CNAME、EDE、陈旧位和一次无重复回包的刷新。另 :70–72 关于产品拒绝 max-ttl 的注释已旧：../main.rs:965 设置它，:7706–7724 拒绝的是 local probe。

### 文件重载与单一事件循环

<a name="d16"></a>

**D16 · 中至高 · 确认等待集与消费条件不对称，CPU 待测。** [../main.rs:3822–3882](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L3822-L3882) 主动把 hosts、接口、DHCP 排在 DNS 文件之前，但 :4383–4388、4410、4663–4668 在这些工作等待时仍可以把 DNS 监视 fd 加入 poll；[files_runtime.rs:308–327](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/files_runtime.rs#L308-L327) 还在有待完成的外部域名解析时注册监视 fd，而 :469–530 先返回，不到 :532–540 的读取。若已有待消费的目录事件，水平触发的可读状态可持续唤醒，直到前置工作结束。这与 runnable=false 并不矛盾。:856–910、1090–1138 对等待 FIFO 的测试主要看 runnable，并不验证另一 fd 同时就绪时的 owner 等待。建议让“此轮能消费”同时约束注册和分发，或先限量收集事件、延后发布；不能屏蔽正在等待的工作自己的 fd。用假等待器记录解析延迟、普通目录变化并存时的 poll 次数、无进展轮次和发布顺序。

<a name="d17"></a>

**D17 · 低至中 · 同源局限及容量边界。** [hostsdir.rs:71–107](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/hostsdir.rs#L71-L107)、164–232 首次同步遍历目录，文件名到 uid 映射在删除后仍保留；:194–212 一旦尝试监视就不重试。[filewatch.rs:326–355](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/filewatch.rs#L326-L355) 不对监视丢失或队列溢出的无名事件做重建。C inotify.c:174–188、220–253、299–337 有类似边界，不是 Rust 独有回归。以固定名称覆盖的配置风险低，长期滚动文件名、整目录替换时，要检查内存、重载后增量更新是否恢复。优先记录计数和限频警告，再评估带代际的重扫/回收，不能破坏删除再建的稳定 uid、重复声明顺序。另 [hostsdir_runtime.rs:92–109](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/hostsdir_runtime.rs#L92-L109)、141–152 对记录表分配失败会撤销暂存，但域后缀复制失败在 :100–101 变成 None；与“不完整不替换”的目标存在缝隙，用分配错误桩区分未配置后缀与复制失败。files_runtime.rs:156–195 每轮最多读 4096 字节，不等于整条长行的解析、所有行分组（:638–655）和发布也有单轮预算。

EDNS 的配置顺序值得保留成明确决策：[edns_policy.rs:332–453](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/edns_policy.rs#L332-L453)、510–537 与 C edns0.c:353–407、522–575 对多个可选配置的组合有后项重新赋值语义，不能把它解读为所有限制简单取交集。涉及来源相关应答时应用隔离测试分别检查查缓存、合并和写回决策；兼容性与更保守的本地策略分开审批。

### 本地 DNS · “冻结 Rust 行为”与“对齐上游”不是同一证明

<a name="d18"></a>

**D18 · 中 · 确认答案集合差异，已有测试反而固定了它。** C rfc1035.c:1794–1804 把 dns-rr 放入答案；:1956–1961、2011、2102–2109 在没有接口归属和地址缓存时仍调用 domain.c:25–149 的合成函数，不检查原始 RR 是否已输出。[local.rs:1504–1508](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/local.rs#L1504-L1508)、1723–1736 则在 rows 已有同类型时跳过。:2471–2529 的现有例子中，静态原始地址为 .99、由名字合成为 .7；按上述 C 路径应有两项，Rust 测试只要第一项。无须更改任何生产配置即可拿已有普通测试语料对照 exact C，交叉 A/AAAA/ANY、实际 hosts 命中与否。要兼容就用“是否有正式的同族地址来源”而非“已经输出过什么类型”作为合成条件；若选择覆盖语义应写入兼容差异表。

<a name="d19"></a>

**D19 · 低 · 确认少见类型和日志不同。** C dns-protocol.h:103、rfc1035.c:2203–2204 对 IN MAILB(253) 本地 NXDOMAIN；Rust [../config/rrtypes.rs:114](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/rrtypes.rs#L114) 有符号名，[local.rs:445–526](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/local.rs#L445-L526)、1449–1644 没有该终止条件。未配置命中时可能转发。又如 C :1858–1868 对同名显式 PTR 只记一条标签，:2005–2008 对接口无此族有负日志；local.rs:1520–1535 逐个记 PTR，:1670–1677 空列表则直接继续。以普通测试域空配置、双 PTR、单栈接口分别比较 RCODE/AA、上游调用和查询日志。先按镜像范围决定是否需要保留已过时类型，再补对照断言。

<a name="d20"></a>

**D20 · 中 · 确认元数据与代际边界。** C cache.c:468–489、rfc1035.c:1581–1603、1686–1701、1883–1889、2038–2044 的 TTL 窄化与 stale 标志分开。[lease_names.rs:37–58](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/lease_names.rs#L37-L58)、837–867 明确保留陈旧一秒的 DHCP TTL 线值 u32::MAX，不能据此推断客户端会缓存几代人；普通清租约还会缩小触发窗口。真正差别在 [local.rs:1565–1579](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/local.rs#L1565-L1579)、1679–1687、677：直达 DHCP 正反向没有把过期但可用的状态传入 cached.stale。更一般地，新的本地正答带旧 NX 的 SOA 时 :614–650 也没合并该负项的陈旧位，[daemon.rs:2096–2107](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L2096-L2107) 直接按新鲜本地答返回。现有 local_negative_tests.rs:108–155 在 100 插入、110 查询，TTL 600，缺陈旧交叉。用父/子两个代际、允许 stale、正答出现前后分别比较到期点及后一秒的线包、日志和后续刷新；只聚合 C 实际访问项的状态，不擅自改变 DHCP TTL。

<a name="d21"></a>

**D21 · 中 · 确认遍历界限不一致，用户可见性待验证。** C rfc1035.c:1641、1685–1739 采用 254 次遍历再走 :1966 枚举。[local.rs:1273–1364](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/local.rs#L1273-L1364) 可发 254 跳，而 :4053–4072 预览只循环 10 次，第 10 次若仍是别名就不检查终点；:1023–1039 的粘性过期只到 100 次。[../config/records.rs:415–459](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/records.rs#L415-L459) 只拒环，不拒长链。[../main.rs:5865–5888](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L5865-L5888)、daemon.rs:1899–1945 预览因此可能漏掉直接由多级配置到达的接口，仍使用旧快照；普通短链不受这个边界影响。用 9/10/11 跳指向有变动接口、99/100/101 跳指向在时间回拨前已查过的过期租约，验证调用次数与回拨后的可见性；统一游标的跳数/终端约束，保留预览不旋转不删项的性质。

<a name="d22"></a>

**D22 · 中 · 与 C 共有限制，局部失败发布须明确。** [interface_collect.rs:119–146](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/interface_collect.rs#L119-L146)、225–277 有 3 秒截止及 ENOBUFS 从 IPv6 重新开始，但不检查 dump 中断标志或 DONE 携带的完成状态；C netlink.c:200–225 同样直接返回。[../main.rs:5227–5230](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L5227-L5230)、5267–5297 刻意在后段失败时仍发布地址前缀及域数据，但只有无错才更换监听接口元数据。不要把它当成原子替换；检查因普通网络重配而中断时的代际、首轮失败后的下次重试、DHCP 域与 DNS/TFTP 选路一致性。建议显式标记不完整、记录原因并在预算内重取，先核准是否保留 C 的前缀发布语义。:304–307 每地址再次取接口名和标记；[interface_records.rs:136–155](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/interface_records.rs#L136-L155) 每项搜重再头插，同一规则多地址可达二次。按同一快照内的 ifindex 缓存只读元数据、尾插后反转须保持首个标志和 C 的输出顺序。

优化优先顺序：[local.rs:1894–1915](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/local.rs#L1894-L1915) 每次先生成匹配分数、排序，再按不同分数全表重扫，:1999–2006 会为非全局模式生成转义名称；:2058–2082 重建 dotted 及 parent_labels。先把同一请求的两种名称表示和父 labels 各算一次，不把二进制标签当分隔符；再与 routing.rs 共用只读规则桶。:413–459、553–607、1742–1872 对 TXT/raw 等先整批克隆、后组包，512 字节放不下也会完成前期工作。可先借用 RDATA、固定大小地址内联；不能因为已知会 TC 就跳过轮转、日志和附加查找（:3759–3797）。:899–928 通过 owner+type+target 反查第一条偏移，而 C :2158–2185、2348–2368 使用各自记录的偏移；同名同目标多个 SRV 轮转后压缩指针可能不同但解码相同，比较字节级相容性时需单列。另 [loop_detect.rs:40–43](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/loop_detect.rs#L40-L43) 在重载时按每个 uid 搜规则，可复用同一轮活动 ID 集合；C loop.c:22–48、80–108 的“探测时清环路标记，回流时禁用”仍须保留。

<a name="d23"></a>

**D23 · 低至中 · 未命中多次解析。** [daemon.rs:487–511](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/daemon.rs#L487-L511)、1157–1175 在已有问题对象时另行解析、读时钟并查存在性，[query_policy.rs:49–68](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/query_policy.rs#L49-L68) 第三次解析并构造 dotted，即使两个开关均关闭，或只是普通多标签公网查询，后续都用不上 cached_name。[tcp_service.rs:499–517](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/tcp_service.rs#L499-L517) 也在策略前后重复解析。将只读 question、同一 now 和惰性存在性查询带入，保留 TCP 最后游标与原问题、UDP 的原始问题及错误先后。process.rs:61–74、393–418 每地址、每条非空域异常规则重复规范化并构造两组标签向量；应先验证无分配的按标签比较等价。:202–226、325–379 与 cache_engine.rs 的地址扫描不是可随手删除的副本，合并前须保护原始 RCODE、doctor 先后、缓存前缀副作用、按收件人 EDNS 上限和失败处理。以策略全关、OpenWrt 常规策略、多项本地域三个配置记录单个正常未命中的解析次数、分配与端到端 CPU。

### dnsmasq 主程序与多个事件源

本段文件以 components/dnsmasq/src/ 为根。不建议为解决队列问题把单 owner 改成“每包一个线程”。现在的实际关系是 [main.rs:623–825](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L623-L825) 先分发配置，:902–1157 建立监听快照、信号、DNS 与 DHCP 接口，:1162–1444 完成绑定、降权和通知，:1718–1757 进入服务；:1754–2040 处理重载/地址再 step 和 wait；:5047–5149 对 UDP 有整轮 16 包预算、TCP 每监听一次接入每客户八步、DHCP/PXE 每次新鲜快照，最后推进邻居和 TFTP。DHCP 等待段 :6613–6830 另组等待集，:7163–7276 暂取出 provider 所在对象，借出计数和 MAC 快照，故不能在等待回调里随意重新借它。C dnsmasq.c:1940–1991 则依次看 TCP 导入、上游和监听，第一个可处理动作后就返回；不能从单一请求对齐推论跨源交错也相同。建议按“等待意图→可处理事件→发布”拆模块，保留顺序和已有同唤醒面向因果的测试。

<a name="d24"></a>

**D24 · 中至高 · 确认等待集包含活 TCP 的日志事件，而分发可跳过。** 非 debug 接入取得独立日志上下文（[main.rs:6324–6333](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L6324-L6333)、[logging.rs:213–254](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/logging.rs#L213-L254)），主等待和 DHCP 期间均加入日志 fd/重试时钟（:4350–4364、4487–4495、6647–6659、6702–6713）。但 :6372–6412 对尚有 DNS 工作的连接仅按网络/MAC/连接期限放行，:6573–6594 才检查日志就绪。普通场景是连接仍保持打开、暂时没有下一个请求，FIFO 日志等待读端或积压后恢复可写。若仅日志计时已到或 fd 就绪，它不能被消费；过期绝对时钟或水平就绪会再次唤醒，可能拖累整个服务，持续时间与实际 CPU 未测。logging.rs:535–549 的重试仅在 flush 时前移。:10047–10131 测的是网络已经结束；:10233–10241 手动赋网络读写就绪。为仍活着的连接补只推进日志的独立分支，严禁以此伪造网络就绪。两个等待集各验证一次“活连接空闲、日志恢复、无新包”，要求消息可达、下一次等待可阻塞且 DNS 游标不动。

<a name="d25"></a>

**D25 · 中 · 确认 HUP 后常驻慢调度。** Linux 生产入口 [main.rs:1412–1417](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L1412-L1417)、1547–1553 安装 DnsFiles。:3536–3539、3566–3577 的全重载走 scan_hosts_dirs(true)，通过 :4016–4026 的前置条件后，即使没有目录文件，:4031 仍给 hosts_full_reload 赋值；:4048–4052 或 :4298–4316 发布后不复位。除 :3369 初值外，赋值点只有 :4031，传 false 的 :3957 属于首次加载。:4912–4914、4996–5004 此后拒绝单 UDP 唤醒捷径。这不禁用 :5522–5566 的原地 DNS 命中，也并非每种配置本来都能进捷径（helper、邻居工作、活连接等另有限制）。在无需目录工作、正常完成和失败/取消三条出口消费一次该意图，优先把它放入进行中的 bulk 状态，不要丢掉 :4308 的 DHCP 重载分支。复用 :9060–9115 的真实入口，比较 HUP 前后恢复空闲时是否重新允许捷径、热命中 CPU 与等待次数；单测不能只手工置位。

<a name="d26"></a>

**D26 · 中 · 等待集重复和过期闹钟。** [main.rs:4335–4339](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L4335-L4339)、4410、4627–4637 对同一个忙碌接口采集器两次 append，同一事件可同时被 :4676–4681 算成文件和网络就绪。去掉第二次注册但保留 deadline/runnable；:8108–8137 应数槽位而非只看最终完成。:4469–4471 总挂起 EDNS 排队截止，但 :5740–5748 在接口采集中连过期项也不能取；:4638–4639 仅屏蔽 runnable。先开始 MAC 等待、后开始接口采集，若前者先到期，下一次等待仍可能反复为零。反向地，:6613–6787 的 DHCP 临时等待没有同样的各条 EDNS deadline。已就绪的尾部每轮最多处理 32 条，:5754 的 Vec::remove 在 256 条全就绪时逻辑上移动 255+…+1=32,640 个队列元素（并非复制各包内容）；可用保序分区或环形队列，保留未就绪项可被越过的语义。用两组交叉假时钟和每个 fd 唯一性断言，而非只测 :8579–8622 的纯队列。

<a name="d27"></a>

**D27 · 中 · 确认调度偏置，实载程度待测。** [main.rs:5087–5113](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L5087-L5113) 每轮从索引 0 开始，前一监听总有足够普通请求时可用完 16，后面持续就绪的 UDP 监听整轮都不会被服务。TCP 接入仍单独检查，不能写成“所有服务都被饿死”。C dnsmasq.c:1986–1991 也有固定次序偏置；Rust 批处理改变粒度。需兼容时记录差别；若面向公平，在保留总预算下轮换起点或先给每个就绪监听小份额。用两个正常监听同时回放高、低频合法流并交换顺序，比较每监听最长服务间隔、丢弃和队列、TCP/DHCP 等待与总吞吐。

<a name="d28"></a>

**D28 · 低 · 确认第 100 条 TCP 陈旧命中的后台刷新丢失。** C config.h:20、forward.c:2455–2458、2489、2771–2785 只在要读下一条时检查 100 条上限，刷新轮跳过。[main.rs:3240](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L3240)、3071–3076、3152–3165 写完第 100 条先返回，没取 stale_query。答复已送达，差别是后续缓存。把上限放到下一次下游读之前，保留刷新后只关一次连接；在 :10134 的测试基础上对比第 99/100 条，确认没有第 101 次读取、仍只一次刷新。

<a name="d29"></a>

**D29 · 中 · TCP 健康信号顺序。** [dns/tcp_exchange.rs:100–116](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/tcp_exchange.rs#L100-L116)、155–158、191–197 和 [dns/tcp_upstream.rs:263–287](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/tcp_upstream.rs#L263-L287) 把失败入 Vec，把匹配答复放一个 Option；[main.rs:3108–3261](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L3108-L3261) 单轮可以推进多个帧，:6500–6519 轮末先全部失败再至多一次成功。若上一帧刚完成、缓冲的下一帧也立即完成或失败，先后关系或成功样本会丢失。即使单帧，传输完成也非有效解析成功，且本机绑定失败会计到远端。保留 C 的连接重用，另用按序观测值区分传输/解析/本地失败；对已有连接、不同组和同组两个正常流水帧做脚本化 I/O，对比逐帧处理与同轮推进后的状态。:113 在 Pick 时重设起点，不能说所有先前服务器的等待都计给最终地址。

<a name="d30"></a>

**D30 · 中（诊断专用） · 确认观测器改变被测对象。** [main.rs:2512](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L2512)、2579–2580、2603–2664 在 m6b-diagnostics 且设路径时保存每个等待样本，约每半秒在 owner 内重写全部历史，逐项写 File、sync_all、rename。内存 O(累计等待次数)，固定事件率、固定快照频率下累计序列化量随运行时间二次增长；错误还通过 :4730–4738 的 ? 结束主循环。:4884 明确关掉单 UDP 捷径；:3307 是真实共享分配，:5439–5446 的“分配数”则是首次访问索引 0 时手记，未访问它就漏记，动态删除还会改变下标。不能用此模式直接证明产品快捷路径开销。[docs/dnsmasq/audits/M6B_TRACE_CONTRACT.md:7](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/dnsmasq/audits/M6B_TRACE_CONTRACT.md#L7) 已要求正式窗口与诊断分开，这点正确。诊断改为定长桶和区间增量、按稳定 token 归档，记录溢出，单独记录探针对照成本。

<a name="d31"></a>

**D31 · 中 · 有界重载的边界。** [main.rs:3402–3483](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L3402-L3483) 在普通轮里同步进入 :7789–7949，对 /etc/hosts 和 addn-hosts 整文件 open、read、目录枚举、排序；:3580–3593 的 16 轮预处理上限及 4096B 分段并不覆盖它们。:9176–9229 大文件是 resolv，:9288–9331 是 hostsdir。普通较大附加表或慢存储下，DNS、DHCP 和 TFTP 均可能等；C 传统同步行为不是此处的异步依据。按文件种类单独测重载期间健康查询 p99 与最长空档，若要继续有界化，应保留文件顺序、临时逆查表、同唤醒小输入先发布、租约再仲裁。另 [dns/hostsdir_runtime.rs:155–191](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/hostsdir_runtime.rs#L155-L191) 明确有意把非暂时 read 错误当 EOF，保留前缀（C cache.c:1453–1536）；但 :165 的 poll 错误也被 main.rs:4182 用 unwrap_or(true) 当成完成，此时不会补最后半行，:4099–4104、4132–4138 返回 0 混合同步失败与确实无删除，:4236 仍能记已读；普通 hosts 后缀 :7841–7844 也有 D17 的缺省/分配失败混淆。用读错误桩区分失败回滚、兼容性前缀发布与真正成功。

低风险维护项：[main.rs:6048–6080](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L6048-L6080) 与 :6127–6156 都在按 token 找监听、dump 并发送；:5967–6037 对陈旧刷新与预取有近乎同形的提交及日志，差别在计数及提前返回；:2880–2891 的 queue_answer 仍带两个未用参数。建议先抽“发送一批”和“提交并取事件”，保留原借用结束点和计数顺序。:7315–7400 开启 script-arp 后另建列表并零时 poll，:4759–4766 每个 fd 遍历所有就绪行，:4406–4410 已复用主 Vec，故不能断言所有轮都新分配。优先量化多监听、带脚本与 DHCP 等待中的重复 syscall，再决定是否缓存就绪位。

<a name="d32"></a>

**D32 · 中 · 测试路径与真实入口。** [main_hosts_initial_hup_tests.rs:8–41](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main_hosts_initial_hup_tests.rs#L8-L41)、102–106 将首读换成受控 reader 后直接调 reload_data，确实验证了被迫中断时的准入，却不是实际 HUP。[main.rs:2012–2018](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L2012-L2018)、3616–3642、4434 要等 hosts/DNS/DHCP 文件和接口工作结束才消费挂起信号；等待时 :3664–3670 还禁止 DHCP 包。正常慢源下可能长期等待，并不立即取消。应补一项隔离进程测试，从信号计数经真实门控到 EOF 和下一轮发布，分别验证首载与运行期、挂起时 DHCP 与 DNS 的差别。另 [main_tftp_admission_tests.rs:116–142](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main_tftp_admission_tests.rs#L116-L142) 是 ignored 测试，网络别名变动早于 :7–10 的隔离环境断言；main_udp_acl_tests.rs:204–220 是先检查再变动。把外部副作用之前的环境检查和独立命名空间验证提成共用 fixture，测试结束 RAII 清理，禁止在宿主直接运行。

### 选配的抓包、脚本与 IPC

<a name="d33"></a>

**D33 · 低至中 · PCAP。** [dump.rs:63–159](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dump.rs#L63-L159) 对已有文件逐条 read_exact+seek，和 C dump.c:46–93 一样启动开销随记录数增长；:193–223 的 256 项队列、:243–280 单次 16 KiB 预算是相对 C :287–300 的非阻塞取舍。满队列会记错并跳过；发生部分写后再遇硬错则直接丢尾继续下一条，余下 PCAP 可能无法对齐；[main.rs:2043–2110](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L2043-L2110) 只排空脚本和日志，未排空 dump。应单独统计丢记录和残缺尾，常规文件无法完成半条就停写并报告，FIFO 退出要有界且显式告知未写条数。:205–216、297–343 在包、伪首部和整条记录间三次放入载荷，可一次分配最终记录并分段累加校验；先验 IPv4/IPv6、奇偶长度、续写计数、慢消费与退出，不把关着的诊断开销归给常规转发。

<a name="d34"></a>

**D34 · 中至高 · 确认 helper 死亡后的状态不收口。** 运行 helper 与恢复租约的临时 helper 已分离（[main.rs:1056](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L1056)、1364–1366；[startup/lease_init.rs:25](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/startup/lease_init.rs#L25)、115–126）。运行路径通常没有 helper_init；若未发 Ready 即无错误通知地退出，[helper/process.rs:348–364](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/helper/process.rs#L348-L364)、412–420 只报告 Reaped，main.rs:7011–7031 仅在有 helper_init 时把它当启动失败，:7081 只写 stderr。后台启动父进程还在等 :1718 或 :2036 的 Ready。另一种情况是正常运行后退出；:5140–5144、7137–7138 每轮进 :7087–7093，不摘掉已经回收的 helper，dhcp/daemon.rs:498–503 和 dhcp/lease.rs:687–691 便反复清所有租约上下文，存活租约多时每轮线性扫描，:4931 还阻断快捷调度。helper/process_tests.rs:329–349 只测 helper 对象本身。把“未就绪即结束”转换为明确启动结果；进入终态时只清一次并移除对象，不默认重启，保留 C 的降级语义。分别用生命周期桩模拟 Ready 前后结束，断言启动父进程收到结果、存储遍历仅一次、DNS/DHCP 可用。

<a name="d35"></a>

**D35 · 中 · 回压、永久错误和重复工作。** [main.rs:6833–6863](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L6833-L6863)、6885–6926 将可入队且有事件安排在 now；编码返回 Err 时和暂满一样保留原事件，而且只写 stderr，不改变 can_enqueue。若合法配置组合超过内部可编码范围或持续分配失败，会立即重试同一事件，挡住后来工作；这是确定的错误分支，不表示默认流量已触发。区分临时回压、带退避的资源错误和终止性错误，并记录受限丢弃计数。[helper.rs:108](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/helper.rs#L108)、121–148 深复制回调快照；[helper/wire.rs:110](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/helper/wire.rs#L110)、239 和 helper/process.rs:596 在普通租约上分别构造一次完整 invocation，总共三次，其中两次丢弃；wire.rs:301–305 再复制负载成帧。保留双端校验和单一固定命令，合并子进程校验与生成、父端只做轻量约束和一次带前缀编码。helper/packet.rs:36–55、61–67 重找中继项、每选项字符串化、反向逐项去重，C rfc2131.c:1619–1669 也有类似扫描；小标签集不值得无条件建 HashSet。比较序列化字节数、队列事件顺序、分配与跟随 DNS 延迟，不能把去掉历史快照算作优化。

<a name="d36"></a>

**D36 · 中 · 确认脚本交接边界不同。** C dnsmasq.c:1179–1191 平时按租约、ARP、TFTP 排队；:1722–1733 TERM 只排已装入的帧和租约变化。[main.rs:2044–2085](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L2044-L2085)、7099–7133 清 ARP 却继续吸取 TFTP 完成事件；慢脚本下退出边界和回调数不同。[helper/wire.rs:4–7](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/helper/wire.rs#L4-L7)、309–322 给 ARP 补齐 104B，租约和 TFTP 是变长格式，不能把 ARP 容量对齐外推到混合负载。明确以 C 或“全部完成项必须回调”为契约，加入三类同时积压的 TERM 序列对照。另 C helper.c:504–520 管道创建失败跳过单次，Rust [helper/process.rs:603–605](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/helper/process.rs#L603-L605)、695–705 的创建/复制错误退出整个工作进程；分开不可恢复的 IPC 与单次脚本资源错误，并按 D34 处理。脚本名称解析也应在配置层确定为显式路径，不依赖环境；比对 config/dhcp.rs:593–595、helper/process.rs:675–682 与 C helper.c:672–678。

### hosts 的混合索引

<a name="d37"></a>

**D37 · 中 · 确认先父后子再增量删除有别。** C cache.c:1854–1911 对新真名删除旧空节点；对其父域，只要已有同类正向记录（不一定是空节点）就不再建。Rust [hosts.rs:1159–1174](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/hosts.rs#L1159-L1174) 删除真名对应的空节点，但建上级时只查 non_terminals，不查 forward。先在源一放 a.test，再在源二放 b.a.test，最后增量移除源一（cache.c:493–515；hosts.rs:1413–1502），C 没有单独建立 a.test 空节点，Rust :1505–1516 仍会认定存在。这会影响 [dns/local.rs:1610–1627](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/local.rs#L1610-L1627) 的自动 MX 及 :2121–2123 的本地存在性。:2500–2527 原测试是反向顺序。加上同类真记录判断，按两个顺序、同名多源、租约另组、增量与全量分别比对；不应改成删除时一律重建父域，C 并非如此。

<a name="d38"></a>

**D38 · 中至高 · 确认按目录文件反复复制前缀。** [main.rs:4081–4105](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L4081-L4105) 在整批加载时每个来源都用 try_replace_source_with_leases，[hosts.rs:1292](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/hosts.rs#L1292)、1219–1257 深复制已累计记录、源路径、正逆索引、祖先、排序页和尚在用的临时链。若 F 个文件各 k 条不同名称、初有 B 条，光重新复制 Host 条数即 F·B+k·F·(F−1)/2，另有元数据；例 100 个各 100 条且 B=0 为 495,000 次已有 Host 复制，不是实测耗时。:1331、1413–1421 又扫已存项。外层在单一失败时丢掉整批，故可把尚未发布的 staged 直接 move 进可失败的就地追加器，失败即整批弃用，不必按文件再做完整事务。运行期增量 :4122–4140 则必须保留旧代，且持有租约时 :1136–1140、477–495 每个新增地址找第一条反查可能扫描所有桶。可先给只读第一反查做共享索引，保留轮转改变 PTR 顺序的反例 :1841–1866。固定总记录，改变文件数、租约数、重复地址率和 TCP 持有代数，观察最长 owner 停顿、分配与 RSS；C cache.c:1345–1350 明确区分两种装载模式。

<a name="d39"></a>

**D39 · 低至中 · COW 不是常数接入。** [hosts.rs:124–138](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/hosts.rs#L124-L138)、408–413、952–963 是共享记录加逐页 snapshot；64 个链接一页，64 位下纯链接 512 B/页。第一次接入可能为所有 Owned 页另建 Arc，之后每次仍生成两个页向量并对每页增加引用，写时才另拷内容。:2295–2327 测的是子查询后 next 私页 ≤4，既没测 heads，也非函数名所说恰一页。:1528–1567 构造答案，无分配后备时返回空列表；有多个结果再 :667–703 重建桶向量、多次旋转并两遍比对，:533–584 与 :607–638 还有重复的定位逻辑。先考虑共用纯定位器和单条答案内联，再测共享页表或无额外桶数组的稳定重排；不能跨组改顺序，也不要把含进程地址的 :183–200 哈希固定成跨进程同一常量。C cache.c:302–342 及实际 PTR 轮转都依赖这些顺序。

### 接口、监听与 I/O

<a name="d40"></a>

**D40 · 中至高 · 确认 relay 绕开保留的地址采集器。** DHCP 本地服务经 [main.rs:7196–7209](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L7196-L7209) → [dhcp/daemon.rs:960–982](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L960-L982) → [interfaces_ipv4.rs:43–109](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/interfaces_ipv4.rs#L43-L109)、126–214，保留 fd，按包刷新，最多三步；C netlink.c:167–260 复用 netlinkfd。relay-only 从 main.rs:7166–7182 直接进监听，dhcp/relay.rs:478–515 的转发请求调用 interfaces.rs:73–108 的 getifaddrs 加 interfaces_broadcast.rs:76–149 的新阻塞 netlink fd；混合模式还会在前一份准备好之后重复采集。2 秒是单次接收超时，不是整轮上限，且两个源采样时刻不同。每行再查一次名称、按地址线性找广播，慢存储不是唯一阻塞源。应让两种模式使用同一个已保留采集器，同时保留原包、主地址与别名/桥选择的先后。把 interfaces_ipv4.rs:691–752 的无额外 fd 测试扩展到 relay-only 和混合模式，另测被动延迟一轮时并发 DNS 仍推进。

<a name="d41"></a>

**D41 · 中 · 代际失败与预算。** 上述三步数的是 send 或整份 datagram；后者还需要 PEEK+实际接收、逐项解码，:235–252 每个不同 index 查询两次并线性找缓存；:212 取走 rows 后下包可能重分配。:109–121 硬错复位；[main.rs:7196–7209](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L7196-L7209) 出错时不消费原包，长期存在的错误遇到持续就绪可立即再试，等不到 DONE 也无代码内总期限（:653–682 是测试封顶）。应测断续地址变化、正常部分结果和持续平台错误，保留“半代不发布”，为重试加退避和可观察的放弃策略，再考虑回收 rows 容量。启动侧 [interfaces.rs:110–153](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/interfaces.rs#L110-L153) 用两个来源拼 DAD，procfs 不可用时 NotFound 当没有 tentative；这不同于运行时控制消息，也需验证刚获地址的场景。

<a name="d42"></a>

**D42 · 中 · 确认客户端 UDP 发送失败静默。** [main.rs:5581](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L5581)、5956、6072、6149 都忽略结果；[listeners.rs:493–501](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/listeners.rs#L493-L501) → [net.rs:490–496](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/net.rs#L490-L496)、590–607 只重试 Interrupted，其他立即返回。C forward.c:96–108 → util.c:718–749 还对 WouldBlock 作有界重试，除 EINVAL 外记错。Rust 侧普通拥塞时客户端可能等重试，而已完成的缓存、日志或 PCAP 不代表成功送达。不要照搬 C 在 owner 内睡眠；至少加分路径发送失败计数与限频日志，若补重试则小容量、短期限、按原 token 失效，无须重复 DNS 副作用。对缓存命中、普通本地、合并上游答复各测一次暂不可写再恢复。低优先差异：C network.c:954–961 在头文件支持时尝试 TCP_FASTOPEN；listeners.rs:514–540 保留 backlog 32 却无此尝试。net.rs:425–426、569–570 的 UDP 不像 TCP :150–160 或 C :984–1009 那样协商历史 IPv6 pktinfo ABI；能解析旧控制头不等于能在旧内核上启用。不要未经目标条件验证就为古旧兼容性增加热路径。

<a name="d43"></a>

**D43 · 中 · 确认日志 FIFO 无读端可阻塞退出。** [logging.rs:760–779](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/logging.rs#L760-L779)、535–549 允许没有读端时先启动，每 100ms 再开。:729–734 每次 finish 都先置 connection_good，再因等待读端而保留队列；:941–985 已断言此时 false。[main.rs:2087–2109](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L2087-L2109) 先发退出记录再每 2ms 轮询直到 true，无读端意味着可以一直不到 pid 清理；连接结束后 :6565–6602 也可能长期占据客户槽。C log.c:133–134、457–474 在入口本就可能阻塞，不能拿“C 完成已连接队列”证明这个 Rust 专有的 WaitingFile 状态正确。区分未建立、建立后回压、持久错误，设显式退出策略和丢弃计数，用从未接入读端、短暂延迟读、连接中断三种场景测试。常规文件的非阻塞标志也不能证明写入不会等待存储。

低风险日志成本：[logging/query.rs:105–131](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/logging/query.rs#L105-L131)、257–391 的事件先拥有名字和参数，后按过滤构造多个临时副本、数字字符串和最终 Vec，[logging.rs:457–495](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/logging.rs#L457-L495) 随后每条再申请 1024B；C log.c:91–98、156–162 复用记录。保留日志来源、TCP 独立 fd 生命周期、PID 防重放和旧路径字节，先向一个有限记录缓冲直接拼接，区分 debug 回显与主记录截断规则，按关/开/仅失败三组实测分配、调用和队列溢出。[logging/startup.rs:133–249](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/logging/startup.rs#L133-L249) 对应 C network.c:1627–1677，30/8 和末尾 count−1 看似奇怪但不宜自行改掉。

### 邻居、启动与后台化

<a name="d44"></a>

**D44 · 中 · 确认刷新额外搬移与空转。** 仅 [main.rs:1488–1496](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L1488-L1496) 的三种 MAC/脚本功能需要。[neighbors.rs:289–336](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/neighbors.rs#L289-L336) 和 C arp.c:47–103 都逐条线性匹配，Rust 另有逐条 try_reserve_exact、头插与中间删除。空表加入 N 个不同实体，仅头插搬动 N(N−1)/2 个记录对象，尚未算匹配与重分配；:336–380 还为每个等待者找首项、重数空项、淘汰。:381–383 无脚本时已清 New，main.rs:7403–7411 缺 helper 时还会每轮再次全扫 :174–180。主循环 :5138 与 :5144 可各进一次 :7415，:409–425 的负项清理、32 KiB 局部数组与 16 datagram 预算按调用而非共享整轮（实际清零须看产物）。:6852 只问可用性却通过 :137–158 克隆 MAC，:6895 再克隆。先跳过无状态变化的清理、加只读谓词、用反向追加的新项与一次稳定压缩合并，仍保留旧链次序、重复地址匹配与分配失败行为；按 1/100/1000 项、轮换比例和脚本积压测停顿、搬移与回调顺序。

<a name="d45"></a>

**D45 · 中 · 边界选择，不追求盲目一致。** C tftp.c:454–484 先查以太租约，再按 IP 取非空邻居。[neighbors.rs:213–236](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/neighbors.rs#L213-L236) 的 TFTP 按地址和接口、恰六字节；EDNS :242–289 按地址。多接口或非标准链路可选择不同根目录，应保留确定的接口约束并写进兼容性矩阵。C arp.c:156–181 与 :289–311 都把未递送 New 重标、二次命中转 Found；若回压跨越下次快照，添加回调可能消失，删除也可能没有配对添加。:798 附近先排空才刷新，需另测相同快照跨两次刷新且队列占满的情形，并明确要状态合并还是变更日志。

<a name="d46"></a>

**D46 · 中/低 · 确认启动协议错误边界与死分支。** [startup/daemonize.rs:106–136](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/startup/daemonize.rs#L106-L136)、186–202 在整头读错、负长度或通用错误帧正文不完整时由 parent_report 返回 0；写端仅重试 EINTR。:269–270 明确测试不足一头当成功，C dnsmasq.c:626、1464–1491 也把无头当成功；但 C 有完整错误头时即使缺字符串仍分派错误。保留正常关闭与类型化错误的 errno 回退，区分读错误和普通 EOF，至少已获通用错误码时别改判成功。通用帧最大 4096 B、单写者，正常空管道不应频繁短写，按低概率故障看待。用内部 reader 桩测无帧、短帧与分配错误。[platform/src/process.rs:171–224](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/platform/src/process.rs#L171-L224) 中父进程自己退出，故 startup/daemonize.rs:30–69 只返回 false 或错误，结构体 failure_bytes 从未赋 Some；[main.rs:1303](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L1303)、1306–1317 是失效的旧出口，真实原始路径在 :198–221 的 parent_report。删除死状态，保留字节级路径测试。

另一路冗余：启动恢复走 [main.rs:1054–1099](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L1054-L1099) → [startup/lease_init.rs:14–127](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/startup/lease_init.rs#L14-L127)；常驻 helper 在 :1364–1366 只调 Helper::start（[helper/process.rs:81–92](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/helper/process.rs#L81-L92)、190–194，init_capacity=None）。故生产 :3375–3378 不会打开第二条恢复，:6934–7016 的大段 Init* 逻辑主要支撑旧入口和测试，且两套退出文本不同。分离初始化和运行期通知类型或共用一次解释器，保留 Ready/credential 错误与 :8724–8750 的状态测试。startup/cli.rs:7–11 的 0.1.0 与 Cargo.toml 一致但手工耦合；resilience 由 main.rs:969–990 的独立文件/环境载入，不是漏解析 C 风格开关。

### TFTP

原版 tftp.c 的 SHA256 为 a6971bf4ce77c0ca4c7ebf0194a2ee9c2ad702b1b8a882d46de87c6c6f5e63f3，与 [docs/dnsmasq/TFTP_SOURCE_MAP.md:4](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/dnsmasq/TFTP_SOURCE_MAP.md#L4) 相同。RRQ 数值、固定 OACK 次序、32 位 tsize、二进制末尾空块、窗口上限、ACK 回绕前先维护高位、文件描述符身份复用都能配对。路径按 Unix 字节，前缀检查比 C 更严格是有记录的选择，不应倒退，部署仍须专用目录和最小权限。历史阶段报告的“脚本未接”已过时，当前链是 [main.rs:7472–7575](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L7472-L7575) → [tftp_listener.rs:395–451](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/tftp_listener.rs#L395-L451) → tftp_runtime.rs → :725–766 → main.rs:6912–6925。

<a name="d47"></a>

**D47 · 中 · 地址作用域是一部分身份。** 与上游 TFTP 的客户端名称投影相比，tftp_policy.rs 和 tftp_service.rs 的路径选择视图与诊断视图并非始终同一标识。影响非默认的名称映射，可能选错目录；这不是对可达性或设备后果的断言。保持完整网络身份直到实际投影，用正常的离线测试目录检查多接口场景，按合同验证选根次序、诊断和拒绝行为。

<a name="d48"></a>

**D48 · 中 · 确认短读语义和超时归类差异。** [tftp_runtime.rs:1011–1033](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/tftp_runtime.rs#L1011-L1033) 单次 read_at 后短读即报文件变化；C tftp.c:984–991 → util.c:760–812 会继续读未完成部分并重试 EINTR。对正常短读可能过早终止，改成按 offset 继续、遇 0 才 EOF，区分暂时失败与文件变化。用 FileReader 桩返回两段数据、一次 Interrupted、提前结束三组，保留 :1289–1353 窗口内错误顺序。另 :1383–1399 直接从首发推进到 122s，即判未确认短首块也是成功；C :503–514 首发不递增 block，:678–684 若完全未跑过重发轮次，此时 get_block 仍有数据，判超时。Rust :784–805、991–995 已记录 final_block，:595–613 直接按它成功，影响 :7533–7547 对共享 UDP 保存态的模拟和完成脚本。正常每 250ms 推进后一般已重发，差异只在严重跳时/长停顿，勿泛化为所有丢末 ACK。记录首发和重发阶段，分组比较事件。

<a name="d49"></a>

**D49 · 中 · 确认退役遗留、并发与回调顺序有别。** [tftp_listener.rs:291–313](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/tftp_listener.rs#L291-L313)、517–526 给有路由的已退役地址保留 socket，并未限单端口；:446–449、735–748 清最后一路后没有再清 server，直到另一次接口同步才可能释放。关闭动态地址时有活跃传输、随后接口稳定，可长期留 fd；单端口 :367–380 仍排入轮询。应仅保留续传需要的 socket，路由收尾后再次清理，测试退役→末 ACK 后 fd 回到基线再绑定。C dnsmasq.c:1866–1883 每轮按活跃数决定监听集合，tftp.c:634–642 遍历所有就绪监听；Rust :356–365、538–557 独立检查每次准入，且完成队列也占容量。C :747–749、1033–1040 完成项后进先出，Rust :348–354、739 先入先出。单轮同时完成时，C 反向遍历再反向入队可能恰好相同，但跨轮积压可以相反。Rust 有界背压值得保留，写清是有意差异，用双栈同轮请求与慢脚本多轮完成作判据。

<a name="d50"></a>

**D50 · 中至高 · 确认每 ACK 可触发全表嵌套扫描。** [tftp_runtime.rs:375–412](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/tftp_runtime.rs#L375-L412)、474–486、515–534、581–631 在每次数据报和 tick 后 prune_files，F 个在用文件分别在 A 条活跃项里找引用，最坏 O(F·A) 每报，A=F 且各一份引用时恰 A(A+1)/2 次 file 比较。tick 还逐 ID 线性回查，listener :448–449 对每条 route 再查；发送 :955–995 每块又多次按同一 ID 线性取。C tftp.c:588–596 新请求查一次，:831–842 释放看计数。保留稠密顺序与可失败预留，先用槽位引用计数在退出/替换路径递减，活跃引用一次取得，统一清理。按同文件群发/各不同文件、窗口 1/32、稀疏 ACK 测每包扫描与 DNS P99。单端口 :552–563 每次复制 peer 表再取下标，[tftp_listener.rs:685–692](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/tftp_listener.rs#L685-L692) 对 ACK 也构造请求策略，在按 IP 选根时连 metadata 都会重做；C :247–270 对已有 ACK 提前返回。将已有传输分发放在握手策略生成前，仍保留接口准入。

<a name="d51"></a>

**D51 · 中 · 确认在关闭抓包时仍有额外系统调用。** [tftp_listener.rs:546–552](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/tftp_listener.rs#L546-L552)、711–716、786–790、808–811 先取 local_addr，再进 [dump.rs:161–191](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dump.rs#L161-L191) 看门；[net.rs:435–437](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/net.rs#L435-L437) 没有缓存，C dump.c:95–115 先看掩码。诊断取址失败还会提前返回，main.rs:7522、7551 只消费 Ok，TransportError 亦无 log_event（tftp_runtime.rs:234–283）。:435–444 即使一个 fd 就绪仍遍历所有传输去非阻塞接收；C tftp.c:634–647 先 poll_check。先门控抓包、缓存固定本地地址，诊断失败不阻断传输，传递就绪集合与时钟到期分离。另 :793–798、917–924 的 write_ack 已写两字节头却又分配重装一次；:1011–1055 读入整块 raw、文本再读写整块 output，最后复制入 packet，发送窗口以 Vec 同时持有各包。生产用 tftp.rs:229 的线性扩展，:259 的原位混合算法在本树无调用；docs/dnsmasq/REPORT.md:257–264 的核级结果不可移作整机。先让二进制直接读到带 4B 头的最终缓冲，文本要差分后才能切，分别量低密/高密和携带跨块 LF；I/O 和内存交通比直接写 SIMD 更值得先测。

### UBus、分配与跨进程测试

<a name="d52"></a>

**D52 · 中 · 确认主机格式被固化成目标契约。** [ubus_service.rs:349–379](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/ubus_service.rs#L349-L379)、480–513 把非 mapped 的 IPv4-compatible AAAA（例如 ::c000:201）固定输出为带点尾的 ::192.0.2.1，并在测试中锁定；[docs/dnsmasq/UBUS_CONTRACT_PHASE.md:128–133](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/dnsmasq/UBUS_CONTRACT_PHASE.md#L128-L133) 明确比的是构建主机。OpenWrt [200-ubus_dns.patch:105–113](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/network/services/dnsmasq/patches/200-ubus_dns.patch#L105-L113) 调 inet_ntop。[目标配方](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/toolchain/musl/common.mk#L10-L17) 对 [musl 1.2.5 源包](https://sources.openwrt.org/musl-1.2.5.tar.gz) 的 SHA256 a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4 已实核：src/network/inet_ntop.c:18–46 只有 mapped 的 80 个零位加 ffff 才用点尾；该配方补丁未改此文件。目标应发 ::c000:201，文本匹配订阅者有差异，非普通 AAAA 通断问题。按目标格式策略收敛到 [platform/src/libc_format.rs:85–111](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/platform/src/libc_format.rs#L85-L111) 的既有边界；分别比对主机和目标普通、compatible、mapped 与等长零串，不抹掉 docs/dnsmasq/PACKAGE_405B7C1_RESULT.md:68–90 的历史目标差异。

<a name="d53"></a>

**D53 · 中 · 串行等待不等于包级 100ms 上限。** [main.rs:5915–5918](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L5915-L5918)、6105–6108 → [dns/doctor.rs:67–116](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/doctor.rs#L67-L116) → [ubus_service.rs:210–242](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/ubus_service.rs#L210-L242)，开启 .dns 订阅时按每个符合条件的 Answer/Additional 项重置 100ms，和 200 补丁 :256–273 一致；K 项预算相加，另有处理积压的时间。components/ubus/src/conn.rs:1024–1088 将通知期无关帧限制为 128 条及总字节上限，不能说此队列无界。但处理这些帧会重新进 process_one，且 main.rs:450–473 平时也一直读到不可读才让出，每次回复可能另有写等待。订阅状态日志只在该外层收到 Ok(true) 时取，doctor 内已消费的通知可能到下个新事件才打印。:372–384 在任何断开时先写“重连失败”，:412–430 才真正重连，成功也可能见到误报。先限普通 drain 的条数和时长、在统一出口转移 notices，分开断开与重连结果；保留逐记录同步、最后一次适用 DATA、生效顺序和 TCP 不通知。以健康、短暂忙、断开重注册三组比较另一个普通查询最长等待、订阅日志和 metrics 的提交前后值。

测试强项与盲区：[tests/hosts_allocations.rs:16–93](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/tests/hosts_allocations.rs#L16-L93) 为独立二进制、线程局部的单次/持续失败；:478–575、714–828、830–960、1013–1096 在多个索引、PTR、持有旧代、有限和无限租约上有实质不变量。:155–179 将部分读取失败和 EOF 同视非分配失败，不能据此推出发布是完整文件；:382–405 是两次 clone、非实际 owner 退出与回滚；:965–1009 的阈值为 128B，不是精确只打 512B 页，单次失败用预期值代替数组第二项，后面仍有真实追加检查。建议在真实 owner 投入两源普通配置，跟踪旧代、下一次成功和最长停顿。[tests/startup_logging.rs:14–24](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/tests/startup_logging.rs#L14-L24)、46–65 取端口后释放再起进程，平行测试有抢占窗口；只对确证端口冲突重试。独立 process fixtures [tests/process_forks.rs:24–133](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/tests/process_forks.rs#L24-L133) 对拒绝、恢复、信号掩码与 fd 有检查，必须用声明的 process-test-support 与独立入口，不能只看普通单测总数。

### 平台边界、单线程与观察夹具

<a name="d54"></a>

**D54 · 中 · 确认信号计数不保存跨类次序。** 平台层 [components/dnsmasq/platform/src/signals.rs:33–118](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/platform/src/signals.rs#L33-L118)；处理器保存 errno、原子递增、写同一个唤醒字节，避免在处理器里分配是对的。[main.rs:1753](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L1753)、2011–2019、5057–5070、4810–4829 按各自门控消费 HUP、重开、ALRM、dump，TERM 甚至可先离开循环；C dnsmasq.c:1391–1419、1564–1610、1686、1715 尝试把已送达的事件按序写管道并逐项处理。若先 dump 后重开，两者同轮已挂起，输出可能落到新日志。只承诺“每类已送达次数”还是跨类顺序需要明确，不能承诺内核标准信号不会合并。若要求有序，用带类型的有界唤醒队列并显式定义满时回退；用同步屏障比较两个顺序的日志和重载结果。另 C :96–105 设 flags=0；main.rs:926 安装得更晚且用 signal，musl 1.2.5 src/signal/signal.c:4–9 用 SA_RESTART。[poll.rs:47–54](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/platform/src/poll.rs#L47-L54) 还在 EINTR 后重用相对超时，:4650–4667 无唤醒管道时的 100ms 回退并非硬上界；改为按单调绝对时刻重算并重读标志，不向正常空闲路径加周期定时器。

<a name="d55"></a>

**D55 · 中 · 测试与产物的失败合同不同。** [platform/entry.rs:15–19](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/platform/entry.rs#L15-L19) → [register.rs:3–28](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/platform/register.rs#L3-L28) 固定注册，[platform/src/process_fork.rs:188–266](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/platform/src/process_fork.rs#L188-L266) 每次再核验、切开父 hook、关继承 fd、进入独立子图；:289–315 依赖 Linux close_range。若平台不支持就退码 5，无命名空间内额外后备，D34 必须覆盖。platform/tests/panic_hook.rs:22–74 验证 unwinding 时转换为 5；components/dnsmasq/Cargo.toml:32、packaging/openwrt/owrt-dnsmasq/Makefile:92 选择 abort，故 catch_unwind 不是量产恢复机制。分开测普通子进程退出、信号终止和测试态 unwind，父端不能靠收到最后一帧才结束。static PIE 下 main.rs:120–130 → platform/src/startup_relro.rs:37–106 要求唯一非空段和实际页边界，配方 :97 限定 4096；这是受支持平台的收窄，不是跨页大小通用承诺。LP64 消息结构 components/dnsmasq/platform/src/lib.rs:37–51、81–98 和 datagram.rs:20–91 对照 musl include/sys/socket.h:21–52，单 iovec/40B 控制区在目标 ABI 上成立；改为批量接口时应重做布局验证，不要扩大手工常量的适用范围。

<a name="d56"></a>

**D56 · 低 · 夹具的覆盖边界。** fuzz/fuzz_targets 仅静态读，未执行。config_line 覆盖词法和两类 apply，不含完整加载器；[dns_local_answer.rs:11–16](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/fuzz/fuzz_targets/dns_local_answer.rs#L11-L16)、87–110 截至 128 行、16 个名称、三档大小，且共享 hosts 轮转；dns_wire 和 dhcp_packet 只探若干入口，tftp_packet 不接文件或 listener。不能拿这五个入口代替产品服务回归。[src/bin/dhcp_reply_probe.rs:8–19](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/bin/dhcp_reply_probe.rs#L8-L19) 的 as_chunks 只取完整对，忘记检查尾半字节；:40 把所有非 1 当否，:88–94 每字节 print。让普通离线差分夹具严格校验记录、整行写出，并把 fixture 错误与两端行为不符分开计数。其余六个小入口是 tools/dnsmasq 的 include!，不另算一份实现；构建配方 :98 指定生产二进制。

### 配置、文件与派发

<a name="d57"></a>

**D57 · 中 · 引号语义不统一。** 对配置文件中带双引号的 dhcp-proxy IPv4 和 shared-network 地址，C option.c:618–659、5500–5531 先隐藏引号内数字、点等，:4705–4716、3709–3745 直接交给 inet_pton 等；Rust [config/dhcp_network.rs:116–180](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_network.rs#L116-L180) 先解码，标准格式的引号内 IPv4 由拒绝变接受；bridge 名与别名也应与 :3673–3705 对照。不能给所有指令全局改：dhcp-range 的 [config/dhcp.rs:517–549](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp.rs#L517-L549)、1096–1104 有意用编码值，而 auth-server 的 [config/auth.rs:35–65](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/auth.rs#L35-L65) 与 :2451–2487 都解码。按指令写显式“词法/值”表，以同一内容走文件、参数、双层 include，对照接受、有效地址和接口解析；若有意扩展就注明。:144–152 先设 proxy_enabled 再逐项验证，库调用报错后仍可见半成品，但 main.rs:635–664 失败退出，不应夸大为已加载的运行故障。fuzz_targets/config_line.rs:8–14 所述无 I/O 也不严谨，dhcp.rs:600–602、dhcp_network.rs:67–69、163–166 可查询当地接口索引；单测应注入接口表。

<a name="d58"></a>

**D58 · 中 · 静态确认门控与说明脱节，未证明有具体合法选择器遭放宽。** [config/dhcp_host.rs:6–8](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_host.rs#L6-L8) 的 unsupported 恒假，[config/dhcp_host_files.rs:71–75](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_host_files.rs#L71-L75)、332–338 仅靠这个分支产生会令 ready 失败的 Unsupported，[dhcp/files_runtime.rs:141–162](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/files_runtime.rs#L141-L162) 统一报 Line。dhcp/daemon.rs:1483–1488、1525–1529、1555–1564 的暂停承诺与手动置位测试 :4602 不能证明生产可触达。清点仍不支持的有效语法，存在则让解析器直接回传分类并测试真实加载、拒绝及恢复，不存在则移除失效承诺。另：dhcp_host.rs:97–126 租期检查与 dhcp.rs:284–316 的环绕策略不同，C option.c:4224–4231、3992–3997 的有符号算术越界不是应机械复制的契约；限定可表示租期并分别测上下界。dhcp.rs:91–96 对启动字段设 255 字节上限，C :4347–4386 解析没有同样检查，应明确区分可表示性和语法。dhcp_host.rs:160 重复 IP 诊断缺地址，对照 C :4143–4151 补可定位信息。

<a name="d59"></a>

**D59 · 中 · 批量加载的二次成本，可有数量级空间但不是实测。** [config/dhcp.rs:381–388](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp.rs#L381-L388)、552–572 和 [dhcp/files_runtime.rs:110–124](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/files_runtime.rs#L110-L124)、148–151 每条在 Vec 头部插入，N 条仅搬迁就 N(N−1)/2 个已有元素，B 条基表再多 B·N，[config/dhcp_host.rs:160](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_host.rs#L160) 又线性查重。C 链首插入不搬移，线性查重却同样慢，不必照抄。按声明顺序 push、结束只逆转新段，分离只读基表和增量 IP 集，保留第一条错误、有效覆盖顺序、tag-if 正序及同分优先级。config/dhcp_host_files.rs:155–188、194–285 每步按 ID 重找当前位置，目录子项再按字节路径线性查找和挪末；与 C option.c:5738–5840 都保留历史项。大量轮换时用代际标记、路径索引和顺序槽，别擅自丢失显式重复路径、literal slash、重新出现的文件或 C-locale 次序。代价为小表额外索引和峰值双份内存，优先把纯 option 批量路径改成线性；用 8/128/2048 条普通配置、重名、目录轮换和重载时 DNS 并发，差分实际应答/日志/脚本顺序，实机量移动字节、峰值 RSS 与单轮最大停顿。

<a name="d60"></a>

**D60 · 中 · 选项解析成功不保证最终字段相同。** [config/dhcp_options.rs:519–524](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_options.rs#L519-L524)、588–617 允许 server-ip-address (255) 多个地址，[dhcp/runtime.rs:1271–1278](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/runtime.rs#L1271-L1278) 只在恰为四字节时写 next_server。C rfc2131.c:2678–2727 未命中 dhcp-boot 时取第一项。普通非 PXE、非租约查询且配置两个地址，Rust 静默忽略，启动目标可能不同。兼容方式取第一项并诊断多余配置，或显式拒绝，测试单项、多项、命中 boot 的 siaddr。另 C option.c:1618–1625 先删形似数值宽度的后缀，再在 :1661–1663、1950–1955 按文本处理；Rust :493–524、620 保留原值。例如未引号的 domain-name 值 1b，C 会变成 1。这里更建议保留完整名称并列为有意差异，差分读取最终 option 15，不追求复制字符串破坏。

<a name="d61"></a>

**D61 · 中 · 不宜把 C 存储别名当成协议。** [config/dhcp_options.rs:190–214](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_options.rs#L190-L214)、237–274、864–885 特意固化 C option.c:1540–1549、1697–1702 与 rfc2131.c:442–463 的企业类和掩码历史行为；普通十六进制选择器的配置身份会丢失。且 [dhcp/packet.rs:323–339](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/packet.rs#L323-L339) 与 C :1976–2010 都只取首个合条件项，不是 [RFC 3925 §3](https://www.rfc-editor.org/rfc/rfc3925#section-3) 对多实例的逻辑串接。建议兼容模式保留旧结果并给配置迁移提示，新语义分别保存身份和模式、按企业数据范围判定，多段消费用借用分片或仅多实例时临时合并；不把旧规则静默切换。用两个正常企业、多实例、文本与十六进制等价值，分别对照 C 与协议预期的标签、地址和脚本。类似地 :386–395、625–672 与 C :1805–1876、1960–1964 限制单项长度，不实现 [RFC 3361 §3.1](https://www.rfc-editor.org/rfc/rfc3361#section-3.1) 长 SIP 名称列表拆分及 [RFC 3397 §3](https://www.rfc-editor.org/rfc/rfc3397#section-3) 跨段聚合编码；这是功能边界，不代表当前短列表坏了。

<a name="d62"></a>

**D62 · 中 · 每包继承了链表式的反复查重。** [config/dhcp_options.rs:683–755](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_options.rs#L683-L755) 复刻 dhcp-common.c:150–219 多轮扫描；有上下文时每个候选、无条件默认项、最终去重都可能遍历整表，N 个不同无条件项单是默认阶段就会查 N² 次（N≤可用代码数）。同码大量混合项也会为后段得主反复找位置。必须保留请求标签优先、追加 context 后否定重算、PXE 三态、重复告警次数与次序、输出的声明逆序；可先做每阶段资格布尔判定，再用每码 2 位的未见/已选有条件/无条件状态与最终顺序遍历代替内层扫描。分配在小表可能比扫描贵，栈上四个 u64 一张位图，另测空表、3/32/128 项及大量同码；未消去标签匹配开销。:20–44、386 仅求长度也序列化，[dhcp/runtime.rs:1290–1317](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/runtime.rs#L1290-L1317) 对常用字段再序列化判空、定时器又复制四字节。加入无分配 wire_len/is_empty 和借用 raw，按需写出，区分空字符串的尾零、未给值、255B、地址替换和空间不足，计每次 Offer 的分配数、周期与峰栈。

<a name="d63"></a>

**D63 · 中 · 标签集合相同，脚本次序仍不同。** 一条 tag-if 依次设两个新标签时，C option.c:4242–4297 逆序建 set，dhcp-common.c:120–126 再头插，最终保持同一条规则内的声明顺序；rfc2131.c:1647–1660 与 dhcp-common.c:265–287 按链打印。[config/dhcp_tags.rs:128–159](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_tags.rs#L128-L159) 正序追加，[dhcp/daemon.rs:2383–2396](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L2383-L2396)、2616–2625 和 [helper/packet.rs:59–68](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/helper/packet.rs#L59-L68) 反序输出，两个标签颠倒。普通 ACK 新租约、开启日志或脚本即可观察；不同规则之间仍要保持后生效的排前。生成时取反向 set 迭代，差分多条、重复、否定、跨规则依赖、最终日志与环境字符串。:342–359 只测包含关系不足。另 :257–285 对每条 User 规则重做校验并复制标准计数字符串，daemon.rs:2015–2031、2978–2991 还分别扫描同一包；C rfc2131.c:490–525 只整形一次。可在第一条需要时构建一次借用/归一化视图，不要在 dhcp-match 前覆盖原字节，脚本与原始转发不共享可变存储。按 0/1/32 条规则量分配和指令数，空规则不得多付费。

<a name="d64"></a>

**D64 · 中 · 域规则中两个来自 C 的非直觉约束。** [config/dns.rs:858–873](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dns.rs#L858-L873)、922–950 对不带斜杠的 IPv6 单地址或显式区间，无条件匹配所有 IPv6；C option.c:2638、2742–2749、domain.c:267–278、util.c:524–536 的零前缀同样如此。expand-hosts 下 [main.rs:7834–7845](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L7834-L7845)、[dns/hostsdir_runtime.rs:93–102](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/hostsdir_runtime.rs#L93-L102) 可给区间外主机构造非预期后缀。相反，IPv4 斜杠 0 在 :825–830、config/domains.rs:49–54 固化成只匹配单地址，C :2655 不能作为跨架构规范。兼容档应警告并建议单地址明确 /128；严格档用无符号闭区间和显式零前缀分支，区分地址、前缀、接口三种来源。对照两族边界内外、重叠声明、PTR 与默认域，别只比 --test。若配置很多，将接口标签在快照发布时预标准化，规则按族筛选但保留最新声明优先，不擅改成最长前缀优先。

<a name="d65"></a>

**D65 · 中 · 主机名展开的兼容边界与成本。** 对 server=/#/ 加解析为多地址的上游名，C option.c:3116–3144 首轮判非空后原地将 # 置空，下一地址再次读取同一字段会打上仅无点域标记。[config/dns.rs:457–495](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dns.rs#L457-L495)、[config/dns_endpoints.rs:82–122](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dns_endpoints.rs#L82-L122) 始终使用原始的全域规则；建议保留 Rust 的稳定语义，用双地址桩比较带点和不带点的实际候选。反向指令 :69–82 则特意让首个子域使用全部地址，后续只用最后一个，且 :107–115 不做同族过滤；C option.c:1199–1215、1288–1305 的迭代器生命周期不是可靠协议。明确多变体的兼容策略与不适配源地址时的诊断，不靠重放 C 非定义行为验收。

热度为重载而非每包：[dns/files_runtime.rs:501–518](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/files_runtime.rs#L501-L518) 每条含主机名的指令分别起一次工作进程；[config/dns_endpoints.rs:69–122](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dns_endpoints.rs#L69-L122) 先建配对表、再克隆每条完整规则，[config/dns_lookup.rs:162–236](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dns_lookup.rs#L162-L236) 序列化域下标与地址、父端再克隆原规则。:88–142 的每轮 4096B 只限制读，最后一轮解码和分配并未分段。config/dns_lookup_process_tests.rs:4–18、55–69 对上界只断言已读字节。先流式输出地址与域下标、按固定行数解码，保留先前已成功的行、错误顺序、取消后回收；若反复 fork 实测主导，再考虑一批重载一个短命只读工作进程，按原次序逐条解析并保留超时、退出隔离、解析环境变化语义。实机分开量纯数字、同名多域、多地址、撤销、最长 owner 轮和 RSS，不能把常驻 worker 或全局缓存默认当免费。

<a name="d66"></a>

**D66 · 中至高 · 精确身份与匹配规则的合并语义。** config/ethers.rs 与 config/dhcp_host.rs 两层的身份判据和上游 dhcp.c 并不完全相同，配置源联合生效或重载时可能改变匹配集合。统一明确的精确匹配谓词，保留合并优先级，以离线策略模型核对重复加载后的条目、匹配集合、脚本与历史。仅记防御结论，不展开触发细节。另 [config/ethers.rs:150–185](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/ethers.rs#L150-L185)、333–384 和 [dhcp/daemon.rs:1105–1118](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L1105-L1118) 把坏行、地址、名称、重名折叠为同一条诊断，非暂时读错归 EOF；C :977–1024、1081–1083 还按类报告并记录读取数。把类别和完成计数随草稿一起提交，不要在失败时宣称整表完成。

<a name="d67"></a>

**D67 · 中 · D59 的另一半是多次整表实体化。** [config/ethers.rs:64–110](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/ethers.rs#L64-L110)、190–217、245–276 → [dhcp/daemon.rs:1009](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L1009)、1122–1150、1172–1185 → [dhcp/files_runtime.rs:110–124](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/files_runtime.rs#L110-L124)；完整重载从克隆基表、再拷贝供解析，经过生存行克隆、ethers 草稿全量 clone，再把主机重建到 config。ethers 每行还分别扫描名称/IP、MAC，并可能双 Vec 头插；C dhcp.c:998–1049 的线性查找无需继承。分离稳定配置行、域推断与租约策略，索引指向带代号的行，优先保留记录先后及旧行到新行的身份映射；单独索引精确客户 ID、精确 MAC 和折叠名，通配只有进入最后一阶段才算分。config/dhcp.rs:676–725 可先按有标签/回退、再按选择器类别从有序候选中找，必须保留前导零客户 ID、同分首项、子网资格。代价是重载维护、短时两代与小表常数；用动态目录反复追加再 HUP、纯小家用表和 1K 静态表分别测停顿、每次 Discover 固定表访问次数和峰值私有页。

<a name="d68"></a>

**D68 · 低至中 · 配置词法与目标 libc 边界。** [config/logging.rs:45–57](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/logging.rs#L45-L57)、77–80 解码整段，C option.c:2279–2296、3459–3474 按尚未还原的值比；文件写 log-facility="local0" 或 log-queries="extra" 会分别改变接受和日志字段。配置文件名和日志的特殊值 “-” 在 [config/loader.rs:423–428](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/loader.rs#L423-L428)、[logging.rs:705](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/logging.rs#L705)、762、main.rs:1354 按 Path 判等，可能把带尾分隔符的目录式写法当 stdin 或 stderr；C option.c:5654、log.c:75 精确比原字节。特殊标记先按 OsStr 原字节判等，保留真实文件路径，测普通横杠、同名目录、引号与未引号、参数与文件。musl 1.2.5 src/misc/getopt_long.c:33–50 会先排列跳过的非选项，C option.c:6040–6051 再读 argv[2]，故 dhcp --help 也可走 DHCP 帮助，loader.rs:306–311 看的是原序。:110–124 的同值缩写宽容虽是 GNU 语义，当前 195 项枚举未发现能触发的唯一同值别名冲突。:875–891 的忽略差分只看退出成功，不比较帮助内容，且前置参数使 argc 不再为 3。

<a name="d69"></a>

**D69 · 低至中 · 配置处理可更轻且更可证。** [config/loader.rs:342](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/loader.rs#L342) → [main.rs:649–657](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L649-L657) 的串联 apply，再经 config/{[scalar.rs:134](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/scalar.rs#L134),dns.rs:614,edns.rs:103,tftp.rs:165,dhcp.rs:342,ubus.rs:16} 各进 mod.rs:265–280 二分和参数校验，末端指令一行可走七次。mod.rs:100–142 切分复制两边、再 trim；dhcp.rs:115–140、dhcp_options.rs:297–368、dhcp_pxe.rs:161–174 连续多标签时尾部重复复制。改为内部单次校验后的有类型路由和借用切片游标，明确语义解码点，兼容对外独立 apply 的校验。保留 include 先后、按设备和 inode 去重、首个 -C 延后、覆盖来源、错误行号、引号、空值和首个报错。已有改进值得保留：:496–528 的目录排序替代 C :2174–2184 插入排序，mod.rs:190–263 一次扫描替代 :5502–5534 重复移动。以小配置、多标签和大量声明测启动时间、分配与 ELF；不要归为每包收益。:395–404 开启成功后非暂时读错仍可能按 EOF 接受前缀；和历史语义分开给出诊断或严格加载选项。

<a name="d70"></a>

**D70 · 低 · 元数据核验。** 独立提取 C option.c 的长名、参数类型、ID，和 [config/options.rs:7–201](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/options.rs#L7-L201)、docs/dnsmasq/options.json 逐项核对，195/195 相符；后两者重复/可用标志亦相符（169/26，重复项 86、布尔 60、每来源一次 49）。option.c 的 SHA256 bdcd4c532b66560fb2b197470fe7ebbfe387d4ab3cd5372932591ce260e30bed 与 JSON 相符。但 options.rs:1 指向本提交未跟踪的生成脚本，JSON :2–18 的 OpenWrt 基线不是本次镜像，127 条 rust 字段仍为仅元数据。不要把它当现状覆盖表。[main.rs:636–647](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L636-L647) 把 log-malloc 与编译关闭的功能并列，C dnsmasq.c:862–863、util.c:952–972 实有消费；按 [docs/dnsmasq/M5_BEHAVIOR_DIFFERENCES.md:5](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/dnsmasq/M5_BEHAVIOR_DIFFERENCES.md#L5) 这是约定的仅接受选项，不建议恢复全局分配钩子。补可复现生成或小型 CI 校验，分列语法、构建能力、实际消费与批准差异。

<a name="d71"></a>

**D71 · 低 · 配置数值的边界政策不一致。** [config/records.rs:83–92](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/records.rs#L83-L92)、194–216 给带显式 TTL 的 CNAME 存 Some(u32::MAX)，[dns/local.rs:1280–1291](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/local.rs#L1280-L1291) 因此不回退；同一映像上 C dnsmasq.h:413–417、option.c:4975–5015、6154–6159 的 int 变成 -1 时继承 local-ttl，Rust [config/dns.rs:567–577](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dns.rs#L567-L577) 的 host-record 也已处理哨兵。仅限超出普通有符号 TTL 的目标约定，勿当作所有 C 平台定义；用不同非零本地 TTL 分别比有效字段和线上结果。另 config/scalar.rs:66–127、138–216 对 cache-size/local-ttl 与其余 TTL 存在拒绝/低位回绕两种路径，:302–319 甚至固定超大 min-cache-ttl 变无符号最大值和 stale 变无限。records.rs:111–165、226–275、514–540 保留 TXT/RR 长度低位和 CAA 标签长度回绕，且 truncate 不释放原容量。不要复制不可表示的输入来证明正确；按字段明确正常范围、历史接受与严格拒绝，升级前给诊断。名称、TTL、长度边界及真实序列化要逐项看，不靠退出值。

<a name="d72"></a>

**D72 · 中 · CNAME 最终图检查变快但配置入口与热查仍是全扫。** [config/records.rs:415–452](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/records.rs#L415-L452) 用索引和三态迭代取代 C option.c:6162–6186 是正确方向，但 :203–216 仍像 :5003–5009 一样逐项查重，L 个不同别名 L(L−1)/2 次候选检查，索引检查完即弃；[dns/local.rs:1280–1291](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/local.rs#L1280-L1291) 每跳又查全部，[main.rs:713–720](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L713-L720) 在报错上再跑一次图。构建阶段保留折叠别名→有序 ID，冻结后重用，返回首个环根；须支持大小写保留、前向引用、同一行多个别名、先报重复及不与动态缓存混淆。用 0/10/1000+ 项、命中首末/未命中和短链，验实际 UDP/TCP、日志和错误次序，测内存常驻增长与比较次数。MX/SRV 的 records.rs:295–332、397–409 同样头插、克隆全序、删除移动；dns/local.rs:901–929、1773–1819 在 ANY 可克隆三次，Additional 又逐项重做 wire_name 与匹配。先用短作用域借用遍历消除快照克隆，后用按 owner 的顺序索引和发出记录的 ID，必须保留 SRV 全局移尾、截断、去重、Additional 在轮转之后及 TCP 子代隔离；别先上并行锁。

<a name="d73"></a>

**D73 · 低至中 · 配置验证的先后与复现性。** [main.rs:679–726](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L679-L726)、793–820 先 hostname、domain=#，再 finalize 的 CNAME 环检查，正式启动还更早解析身份和端口；C option.c:6147–6187、6214–6258 先查环。两个错误并存时有无额外 I/O、首个诊断和退出码可能变，用普通互斥配置与无 search 的独立测试文件对照。[docs/dnsmasq/OPENWRT_CONTRACT.md:91–93](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/dnsmasq/OPENWRT_CONTRACT.md#L91-L93) 的 19 条状态比较是历史证据。[config/state_probe.rs:1–27](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/state_probe.rs#L1-L27) 仅自行声明 config/hosts，现有 loader.rs:524、dhcp_options.rs:237、dhcp_pxe.rs:5 还引用 crate::sorting 和 crate::dhcp，在当前入口中缺失；Cargo.toml:20–44 亦未挂作独立 target。应让驱动引用真实 lib，恢复 fixture 与独立只读 C driver，别把 :75–149 的排序归一扩展到影响 PTR/轮转的字段。另已独立提取 cache.c:43–140 与 config/rrtypes.rs:30–127 的 97 组名称/值、dhcp-common.c:641–720 与 config/dhcp_options.rs:75–155 的 79 组名称/值，连顺序均一致，不等于所有编码语义已覆盖。

<a name="d74"></a>

**D74 · 中 · 合成域也继承了 D64。** [config/synth_domain.rs:100–117](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/synth_domain.rs#L100-L117)、177–194、358–375 明确把 IPv6 显式范围外地址视作匹配；普通正向、存在性与反向分别走 :159–172、201–268、272–300。另 :120–134、284–295 对非索引 IPv4 的带点前缀保留点，只把地址点改短横，C domain.c:169–176 将前缀的点也改了，未必能反查回原名。要定义兼容范围和可逆性；以带点/单标签前缀、重叠区间、区间外与边界名作正反双向矩阵。继续拒绝无法编码的 PTR，不要依赖兜底根名。若真有大量合成 PTR，IPv6 八次 format 加 join、IPv4 to_string 再 replace 及最终 Name 验证可用单缓冲按位写、验证一次，保留四位小写与 DNS 标签长度，优先量每问分配数与 p99，低流量默认不改。

<a name="d75"></a>

**D75 · 低 · TFTP 容量策略只是估算。** [config/tftp.rs:264–277](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/tftp.rs#L264-L277)、434–438 继承 C dnsmasq.c:1061–1086 猜测，减去常驻预算后为负反而回到 5，单端口余量 0–19 却给负数。[tftp_listener.rs:82–83](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/tftp_listener.rs#L82-L83) 算了两次同一估值，编译可能消去，勿计实际开销。区分启动警告、允许监听与实际文件/传输准入，按真实常驻与新增文件 fd 保留水位，低限额用独立合法测试程序比共享与异文件，不在热路径扫 /proc。另带引号的 tftp-unique-root="mac"（config/tftp.rs:199–204 对 C option.c:3663–3670）先解码差异同 D57。[config/ubus.rs:19–38](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/ubus.rs#L19-L38) 将未给值、缺席、显式空区分，到 main.rs:337、1296 在激活时拒绝空对象名，宜保留该差异。

### DHCPv4：按时序核对状态，而非只比应答包

此节相对 components/dnsmasq/src/dhcp/；C 仍是 2.93。如无另说，收益均未量。

<a name="d76"></a>

**D76 · 中 · 过期和配置判定次序不一致。** C dhcp.c:366–377 先清过期，再调用 rfc2131.c:388–409、1753–1785，无应答也做维护。[daemon.rs:1887–1907](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L1887-L1907) 在无范围时直接返回，不会进 [runtime.rs:386–405](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/runtime.rs#L386-L405) 的清理；后者单独测试 :3209 不能覆盖外层。更具体地，daemon.rs:1958–1971、2215–2234 在清理前为 INFORM 选名称，第一次按客户查询有到期过滤，后一次按地址没有，且重复租约中先挑最新再过滤并不等于先过滤。到期与入包同轮且定时器尚未处理时，可能把旧名带到 reply_names :3436–3451。[state.rs:1146–1163](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/state.rs#L1146-L1163) 的 ACK 事件另取名，正常无租约、无客户名但静态 PTR 命中时，线上配置和事件即可相异。提早到网络准入后单点 prune，所有退出带出删除事件；一次确定有效身份、地址和最终名给 wire/日志/ubus，保留 BOOTP、PXE、leasequery 独立分支。用注入时钟覆盖到期前/当时/后一秒、静态 PTR、不同地址同身份、无范围，逐项核对辅助脚本、写盘、DNS、事件和实际选项。

<a name="d77"></a>

**D77 · 中 · 路由器地址判定沿袭了 C 的不一致。** [allocation.rs:52–79](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/allocation.rs#L52-L79) 对动态分配排除整个链的路由器；[state.rs:346–372](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/state.rs#L346-L372)、594–608 对静态候选只问当前链首。C rfc2131.c:1320–1325、1499–1505 看似遍历 tmp，实际每次取 context，故并非 Rust 漏翻循环。多范围、多地址及共享网段时，先校验所有有效本地/中继地址与静态绑定冲突，给明确诊断，不可悄悄把错误配置改作另一个地址。另 [context.rs:211–222](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/context.rs#L211-L222) 静默改变猜测掩码，:93–100 只核对起点；C dhcp.c:572–588 有跨界诊断，rfc2131.c:308–316 同时检查起止。以双网段、次地址优先、地址增删和共享范围换序验证实际 OFFER/NAK 和警告。不要无条件缓存上次选中的 router/local：动态掩码、首次入链、跨包持久值、后回调更新广播均影响结果。

<a name="d78"></a>

**D78 · 中 · 地址池查找可跳过确定占用的段。** [allocation.rs:113–177](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/allocation.rs#L113-L177)、[state.rs:620–678](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/state.rs#L620-L678)、843–859 每候选遍历所有路由器、查 BTreeMap、线性查 reserved；[daemon.rs:1429–1469](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L1429-L1469) 推断静态名时每个结果还扫全表。对 R 个范围、L 个租约、H 个预留、P 个候选，后两次查找在短路允许时可达 O(P·(R+log L+H))，推断最坏 O(H²)。比 C dhcp.c:825–922 已有按地址索引及 greatest_address，仍可在配置代维护静态地址集合，密集小池另按块记录不可用位，在原起点跨字找第一候选，大而稀疏时回退有序索引。绝不能把 OFFER 当已租用，重叠池、历史重复租约需要计数，保留 SDBM、绕回、历史 .0/.255 规则、连续模式、探测缓存和 epoch；第二遍也会重试有标签的池，不能简单删掉。模拟 /24 与 /20 的疏密表，固定探测结果，逐步比候选、探测、DECLINE 和应答，再在 A53 看每候选 cycles、热页与延迟；真实 ICMP 等待可能完全盖过 CPU 收益。

<a name="d79"></a>

**D79 · 中 · 选择器到租约策略的转换应保持类型信息。** 主机配置能区分精确匹配和有模式的条件，但进入租约状态时两者没有始终分开；涉及组合规则与租约交接时，不能把“可选中配置”直接等同于“允许接续原租约”。让交接只消费配置阶段明确验证的身份集合。以策略层属性测试验证条件匹配不会扩张精确集合，核对已有多网卡场景及脚本身份。此项仅列防御建议，不公开触发细节。

<a name="d80"></a>

**D80 · 中 · 一个请求被多层重复展开。** [daemon.rs:965–997](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L965-L997)、1826–1914、1950–2062、2191–2272、2563–2583，[context.rs:137–156](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/context.rs#L137-L156)、248–270，[state.rs:204–212](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/state.rs#L204-L212)、268–273，lease.rs:410–430。每包新接口代虽避免陈旧结果，但每个范围的标签已深拷贝又随 range 克隆；两次 client_hostname_full 之外 OFFER 可再读一次；客户身份和最新有效租约在外层、事务内及提交后分别重建和查询。先用单包借用视图存有序范围 ID、掩码和标签引用，epoch 单独回写；事务返回实际 LeaseId，避免重复扫描及同地址历史记录二次选错。接口代若改事件驱动，要求地址变化、有损 netlink 通知、重载、桥映射和二级地址优先均可重同步。以 :3909–3938 的「不能把上一包快照借给下一包」作迁移门槛，测 DORA、续租突发的 dump/ioctl、分配、CPU 和同时 DNS 的 p99。减少副本不需要改监听或引进线程。

<a name="d81"></a>

**D81 · 中 · DHCP 文件也有 D17 的监视寿命问题，但发布规则不同。** [filewatch.rs:103–145](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/filewatch.rs#L103-L145)、154–220 和 [files_runtime.rs:639–740](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/files_runtime.rs#L639-L740)：重命名后即使重载也只是从新路径读，旧 inode 继续触发，已有测试明确固定；与 inotify.c:220–234、351–375 相似。DHCP 行不像 DNS hostsdir 按 uid 替换，修改是追加、删除不撤销；不能以“自动修复监视”为由不加区分地做全量替换。先记录丢事件/失效和增量条目增长，按产品决定仅在显式重载时重新绑定，明确存量行寿命。files_runtime.rs:166–209、347–378 把 I/O 错误当 EOF，:439–451 的纯选项事件也克隆全部主机，[daemon.rs:1134–1143](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L1134-L1143) 每次还移动旧选项。切开只读基表与追加层、对选项直接绕过主机，保留错误、重复声明和先后次序。4 KiB/轮不是整代上限；持有 FIFO 的写者未结束时 DHCP 包和过期维护均等（daemon.rs:1618–1622、3791–3861、3941–3978），须暴露等待时长而不是擅自超时发布半表。测目录轮换、长持有后正常关闭、纯选项连续改写，给出实际重载延迟、积压和有效规则。

<a name="d82"></a>

**D82 · 中 · 一个包触发两批删除时，辅助脚本次序反了。** C dhcp.c:372–377 先清过期，随后 rfc2131.c:1271–1285 例如再处理 RELEASE；lease.c:625–643、1237–1278 每批压到旧表头，后删除的这批先派发。Rust [runtime.rs:389](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/runtime.rs#L389)、503–516、528–536 却把定向删除接到过期项之后；[daemon.rs:2601–2603](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L2601-L2603) 只提交一个合批，[lease.rs:133–158](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/lease.rs#L133-L158) 保留了合并后的顺序。单独只测 prune 或只测 RELEASE 会漏。保存批界、后批在前、批内仍按旧→新，每项先 old-name 再 delete；错误出口也要移交已经发生的删除。用假时钟让一项到期的同一处理轮正常 RELEASE 另一项，叠加有旧名、慢 helper、原已有积压，比较完整回调序列与 DNS 发布。

<a name="d83"></a>

**D83 · 中 · 日志和脚本里的身份有多个来源。** [state.rs:1164–1167](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/state.rs#L1164-L1167) 在 INFORM 更新接口，[lease.rs:650–656](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/lease.rs#L650-L656) 只更改索引并触发 changed，[daemon.rs:2607–2639](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L2607-L2639) 只在 ACK/BOOTP 刷新 helper_context；:506–529、../helper.rs:108–146 用之前的名字。C helper.c:809–812 则在排队时用最后接口索引反查，接口变更后可能得到另一名称或空。且 Rust lease.rs:712–719 只要存在就更新中继地址，C rfc2131.c:1596–1608 限 do_classes。明确把“队列冻结时的接口名”和“上一次有类别数据的中继”分开处理；跨接口 INFORM、续租、中继切换和改名后比较环境。另未见 C lease.c:1067–1068 的域不符诊断和 rfc2131.c:1539–1541 的多网卡接续日志；错误可见性应列入契约，不能只比包。

<a name="d84"></a>

**D84 · 中 · 明确具有数量级空间的是表级工作。** [lease.rs:144–201](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/lease.rs#L144-L201)、680–684 所有活跃租约重发且无旧名时，每弹出一项要两次全表 max；N 条回调至少检查 2N² 个表项（不含判空），不等于端到端耗时。[lease_file.rs:199–219](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/lease_file.rs#L199-L219) 扩展行倒序找同地址，lease.rs:586–616、841–905 逐行恢复命名查冲突，同样可二次。保留现有 expiry 与组合键的优点；给脚本待办按旧名/更改分别维护 sequence 有序索引，变化时合并标志并在删租约时摘除；配置代重发可直接顺序遍历。恢复时仅临时保留“地址→最后记录”和短名/FQDN 折叠索引，完整区分后出现重复地址、恢复前后 FQDN 范围和权威优先。用 4、150、1024 条、删除插队、HUP、禁续租通知和只读模式比完整脚本与 DNS；A53 上量候选访问、峰值内存及启动时间，先排除 fork/exec 主导。低风险小改：lease.rs:312–330 已有 range 命中却再树查一次，直接返引用；lease_file.rs:288 已拥有 hostname 可移动；lease.rs:914–916 的“待整合扩展行”注释已过期。

<a name="d85"></a>

**D85 · 中 · 一次普通续租可能触发三次全量排序和同步写。** [lease.rs:545–560](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/lease.rs#L545-L560)、908–956、[persistence.rs:42–64](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/persistence.rs#L42-L64)、148–170、277–332：有效到期改变，文件可写，DNS 开启且已连接时，五列、扩展行（即使全无）和 DNS 代各构造新 Vec 并按序排一次，再全代替换。C lease.c:299–303、377–412 本身也重写和 fsync，但没有这三次排序。一次制作有序借用视图，在丢脏位前分阶段使用；再考虑按分配序列的稠密 ID 表、只派发变更名。保留写前 truncate、刷写错误顺序、同 inode、扩展段、DNS 发布相对于发送的顺序及失败独立重试。现有流式十六进制和单到期键比格式化/累积过期堆好。掉电或介质耗尽造成空/半文件窗口属沿袭设计；不宜直接换 rename（:356–381 明确同 inode），如需崩溃恢复先就 rpcd/LuCI 一致读和持有 fd 定义另一模式。分别在固件默认位置和持久后端测写放大、同步耗时和同期 DNS 尾延迟，禁止用延迟提交掩盖语义变化。

<a name="d86"></a>

**D86 · 中至高 · 多条 split relay 时第二份应答路径可能不可用，现有单测反而固定了旧行为。** [relay.rs:123–180](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/relay.rs#L123-L180)、198–208、729–744 与 C rfc2131.c:3077–3081、3139–3171 都只在首次构造追加区时改变发送长度；后续规则复用内容却重置了长度。仓库现有普通双上游夹具断言首份 267、次份 244 字节；原尾部填充不足时，第二台拿不到完整中继信息。:220–257 的返回路径又依赖这些信息；这不是对吞吐的假设，而是已确认的长度错误。每条规则独立确定发送区间、分别保留普通和 split 视图，不恢复未初始化或截断的旧行为。升级前在隔离正常双上游夹具记录每一份可解码字段和返回接口，而非只比 C 的长度。

<a name="d87"></a>

**D87 · 中 · 区分转发这一跳与原来是否广播。** [relay.rs:163–178](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/relay.rs#L163-L178) 写入 1 字节 flags，[service.rs:663](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/service.rs#L663)、764 → [runtime.rs:385](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/runtime.rs#L385) → request.rs:80–93 以当前包目的地分类，未消费这条原信息，影响中继续租/重绑的忽略或 NAK 选择。C rfc2131.c:207–209 的入口要求至少 4 字节且读取的是外部选项而非找到的子项，不宜照搬。[RFC 5010 §3、§5](https://www.rfc-editor.org/rfc/rfc5010.html#section-5) 允许服务器选择是否用它作决策，故记为能力边界而非一律判协议错误。先明确定义受信中继与兼容模式，再测原单播/广播、缺省和扩展、已有与缺失租约的完整矩阵。客户端侧按原接口回复、记录真实目的地和不额外建立事务表仍应保留。

<a name="d88"></a>

**D88 · 中 · 探测与延迟的超时后备仍依赖“空闲”。** [probe.rs:142–159](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/probe.rs#L142-L159)、291–326、[reply_delay.rs:11–38](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/reply_delay.rs#L11-L38)、[../main.rs:6629–6635](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L6629-L6635)、6782–6829；C dnsmasq.c:2424–2505 也有类似假设。整秒墙钟回拨同时持续有就绪、提前到期或中断时，空闲轮数不涨，无法把 12 次 × 250 ms 理解为最大等待。当前还重建 poll 向量，DNS/TFTP 会推进而其他 DHCP 和信号推迟。按原墙钟和空闲规则加一道独立单调上限，区分超时和确认占用，不要把调度错误当可用；复用专属 fd 草稿，继续禁止重入已借用的 DHCP 状态。六槽缓存和最后过期槽替换（:54–101）已比照抄链表好，别改成大型 LRU。用虚拟时钟持续有工作、回拨、无工作、停止、所有者报错，比较等待和冲突状态；实机量并发 DNS p99 与探测等待，不把三秒级网络等待当校验和算子瓶颈。

<a name="d89"></a>

**D89 · 中 · 选项解析从“每问重扫”改为“一个请求一张小表”。** [packet.rs:266–289](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/packet.rs#L266-L289)、323–345、371–409、458–477 的未命中还会重扫主区找 overload，requests 每次再扫 PRL；[relay.rs:283–327](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/relay.rs#L283-L327) 重复 TLV 遍历。C rfc2131.c:1976–2024 这套规则应保留查找结果，不需保留查找次数。优先记录热点码的偏移与长度、PRL 的 256 位成员表和原始有序视图；同码多次出现时按不同最小长度回退，保留主区→file→sname、每区 END、缺席与显式空列表的区别。勿把中继不透明 BOOTP 路径改成强制本地解析。对短包与多 DHCP 规则各测查找字节、指令、栈峰值与三种区域的输出，避免每包清大索引。另 [logging.rs:54–64](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/logging.rs#L54-L64)、191–225、229–245 逐字节/字段格式化再 join 可共用 daemon.rs:3578–3596 的单缓冲方式；:289–307 的请求列表日志未像 packet.rs:458–464 及 C :2644–2655 在 END 停止。message_counters.rs:8 指 PXE 未接入已落后于 daemon.rs:672、782。

<a name="d90"></a>

**D90 · 低至中 · 租约查询不是普通应答的简单子集。** [lease_query.rs:162–261](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/lease_query.rs#L162-L261) 开头重复清同一后段，:415–493 重复 [daemon.rs:2897–3078](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L2897-L3078) 的来源、身份、租约与上下文查找；后者 :2830–2878 自写远端选择，未像 [context.rs:74–158](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/context.rs#L74-L158) 处理共享网段，且后面的已知主机判断仍用 ingress_contexts。C rfc2131.c:280–385、546–562、1097–1165 是先按原请求重选后再用全部范围查租约。共享/远端网段、依赖 known 的过滤应做差分。时间字段另有明确边界：:474–493 经 lease.rs:968–970 饱和，C :1199–1216 是整数相减再转 unsigned，超过 u32 的有限恢复时间可能不同于 INFORM 的 difftime；不推广到正常租期。共用环境判定和不可变选中记录，单独保留身份、计时、常规和中继尾项的顺序及 overload 策略，以有效来源的 Active/Unknown/Unassigned、空与非空 PRL、长租期和静态配置验证。

<a name="d91"></a>

**D91 · 中至高 · 续租和 INFORM 的地址及端口相同，走的路却可能不同。** [runtime.rs:78–90](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/runtime.rs#L78-L90)、1724–1773，[../net.rs:532–547](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/net.rs#L532-L547)：已设置 ciaddr 的直连回复也强制 ingress ifindex。C dhcp.c:385–387、397–445 在这一支不指定出口，仅未配置客户端分支写 IP_PKTINFO。普通单口看不出；非对称路由、桥或多接口下可能出错。保留源端口信任条件、PXE 优先、中继哨兵恢复及未配置客户端的 ARP/接口分支，对已配置直连默认走路由表。用隔离多网卡对照源/目的、控制消息、真实出口与发送失败，不能只看 :2674–2715 的目标套接字。另 :2785–2811 的源端口零回退测试不代表实网，../net.rs:466–468 已统一丢弃；选择接受策略要在协议入口分开。

<a name="d92"></a>

**D92 · 中 · 排队被当成已发送，最终发送失败没有原诊断。** [service.rs:213–234](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/service.rs#L213-L234)、516–560、[runtime.rs:891–906](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/runtime.rs#L891-L906)、1116–1137 与 [../main.rs:7278–7294](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/main.rs#L7278-L7294)：初次 EAGAIN/EINTR 即让上层记录 Sent，后续重试耗尽和直接硬错都没交日志，主循环在结果中只查 ARP 错误。C dhcp.c:465–466、521–529 有明确日志。不能拿 ACK 计数或 dump 作发送成功率。保留有界单槽与事务不回滚，拆开已构建、已接管、内核接收、永久失败，用同一轻量结果通知，失败保留接口、目的和分类；显式规定停止时如何交代待发包。用现有 :1083–1161 的测试替身验证首错后成功、硬错、预算耗尽、关闭和双监听。一个槽阻挡两个口读取但仍订阅可读（:456–483），每次重试前还要经主循环接口代（:7146–7254）；应先按可写事件刷新、明示阻塞期间的读兴趣，避免空转和重复 netlink。不要根据 runtime.rs:1632–1648 推断生产路径每包 sleep。

<a name="d93"></a>

**D93 · 中 · 延迟起点和接收上限要分开看。** C dhcp.c:178–180、rfc2131.c:3037–3057 用内核收包时间（失败回退），[daemon.rs:1778](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/daemon.rs#L1778)、2174–2177、2485–2488 从处理开始计，已有排队或接口重取时可能多等；携带入站时间并测试积压、整秒边界和回退。C dhcp-common.c:39–79 对入站扩容，rfc2131.c:135–152 限制的是回复；[service.rs:287–319](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/service.rs#L287-L319)、407–424、568、844–849、[packet.rs:9](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/packet.rs#L9) 与 ../net.rs:462–464 在不开 PXE/relay 时把 16 KiB 回复上限也用于入站，dispatch 的 65,507 能力并不总能用到。两者不应共用名字或测试。若要求覆盖大 UDP 入站，按监听器复用预留，衡量增加的常驻页与动态二次收包的取舍；用正常声明长度与填充、分别启停扩展监听比对接收和回复。

<a name="d94"></a>

**D94 · 中 · 配置通过不代表会有响应。** [../config/dhcp_options.rs:115–136](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_options.rs#L115-L136)、303–325 数字码与命名码约束不一；显式配置与服务器必须生成的字段重复，若被请求或强制选中，[runtime.rs:1261–1317](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/runtime.rs#L1261-L1317)、1021–1060 → [reply.rs:281–285](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/reply.rs#L281-L285)、587–627 整包报错，发生在 daemon.rs:2649–2653 已维护租约之后。包含 Rapid Commit 被同时自动和手工声明的情况。C rfc2131.c:2871–2897 不排除这些码，也不值得照抄重复发。加载时诊断不合法的裸保留项，合法但条件冲突的项以事务内单一来源决定，保留嵌套子码；比对选项缺省/显式、强制、快速提交开关、实际报文与已落盘状态。另 :2919–2930 在 60 实际装入后才换 vendor 匹配，Rust :1365–1381、1442–1512 依据待发项；容量不足时厂商子项和回显也须跟着最终写入结果。单 UEFI 的普通分支只省菜单，和 C :2394–2415、2939–2944 一致，不要套代理分支的地址改写。

<a name="d95"></a>

**D95 · 低 · 超长有限租期继承了整数绕回。** [../config/dhcp.rs:284–315](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp.rs#L284-L315)、[request.rs:99–102](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/request.rs#L99-L102)、[reply.rs:448–460](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/reply.rs#L448-L460) 与 C rfc2131.c:2751–2774 都保留 32 位乘法。纯算术核对：7300d，未请求更短、无覆盖无 fuzz，默认 T2 从数学上的 551,880,000 秒变成 15,009,088 秒，T1 随之被压到 T2−1。不是一般家庭默认问题。兼容模式告警，修订模式先以 u64 算比率再限幅，独立保留无限期特例；测试乘法边界前后与 T1/T2 覆盖、续租扰动。

<a name="d96"></a>

**D96 · 中 · DHCP 规则编译比优化单个拷贝更有价值。** [../config/dhcp_options.rs:683–744](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/config/dhcp_options.rs#L683-L744) 多轮查找已选码和去重，[runtime.rs:1320–1364](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dhcp/runtime.rs#L1320-L1364) 每个外层又扫全表，C rfc2131.c:2976–3032 也这样做。用 256 位集合与按原顺序的分组索引、每代预编译常量，消除常见的规则数平方项；仍须在合入 context 标签后撤销被否定项、保留优先级、重复警告和 PC98 的特别判定（:1929–1975）。:1305–1316 对常用字段为判空又构造一次 bytes，:1335–1359 企业选项超长仍先全量收集，:1805–1809 的 ≤14B 地址再随事件深复制；借用原值、预检长度、定长内联、将生产路径事件简化为 D92 结果。[../net.rs:445–451](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/net.rs#L445-L451) 已启用广播，:80–83 每次仍设；仅对保证初始化的 socket 去掉。service.rs:386–403、../main.rs:5014 每轮重绑与 C dnsmasq.c:1136–1143 相同，可考虑事件失效加兜底复查，不能失去删除再创建和启动警告语义。分别测空闲、DNS 高负载带 DHCP、规则阶梯、分配与系统调用。字段游标直接写和 255 字节满块不额外加 END（:1547–1554）是合理的 Rust 改进。

<a name="bench"></a>

## 5. 测量系统也是被审对象

路径以下默认相对 tools/benchmark/。基准要同时证明**做的是同一件事、做完了、计量边界一致**。二进制、设备、内核、夹具、运行人群、CPU 频率/亲和、冷暖、丢样和验收门有任一不同，都不要用一个百分比拼起来。

<a name="t1"></a>

**T1 · 高，确认验收强弱不等。** [src/main.rs:55–65](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/main.rs#L55-L65)、818–868、1100–1122、1228–1231：对象是子集、数组是前缀；空表、空数组能通过许多检查。[isolated.sh:1010–1037](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/isolated.sh#L1010-L1037)、1098–1105 的 log_read_100 接受一条空对象，interface dump 可以为空；[live.sh:40–66](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/live.sh#L40-L66)、124–152 的部分调用同样没有验规模。lookup 普通模式只验目标，rpc-wire 后续逐次比对 DATA 和 FD 的确更强，但首答仍是同侧子集，不是独立的正确性判据。syslog 只等末尾标记，不能证明中间未丢；且 main.rs:271–288、1428–1468 即使零预热也调用 finish，全新空夹具没有该轮标记，可能错拒，现用 100 次预热不触发。不要据此推翻已另做逐条比对的结果。
- 保留动态系统的子集可用性检查，独立增加强校验档。仿照 :517–618 的 lookup-fixture、rpc-fixture 验全序列、签名、状态、类型、字节与 FD，稳定夹具验完整行数和按序标记；动态字段单列白名单，夹窗口并在环境变化时作废。[isolated.sh:803–839](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/isolated.sh#L803-L839) 非矩阵也应等所有填充对象完成注册。给零预热、条数不符、部分完成、状态不符、额外回复各一项负控。先报有效样本率再报速度。
- [src/fw4_output.rs:20–48](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/fw4_output.rs#L20-L48) 去掉每项首尾空白后重拼，超出 [README.md:185–195](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/README.md#L185-L195) 所称只变顺序。[live.sh:82–102](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/live.sh#L82-L102) 前后夹对照、保留执行证据；isolated.sh:1088–1096 走按字节 exec，强弱方向不同。tests/fw4_cli.rs 的 CLI 验证可再加只变分隔空白、含重复项和非成员的例子。契约明确是只许重排还是还允许规范空白，单独比对原始输出、stderr 和内核结果。不要默认 /rom 等于 C，原生镜像须另验二进制及依赖来源。
- [isolated.sh:307](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/isolated.sh#L307)、428–446、1398–1423 的 netifd 选择器不像 :22–28 的 fw4 那样拒绝未知/重复取值，完成标记不能证明所选工作负载执行过。[live.sh:158–162](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/live.sh#L158-L162) 清理在完成标记后。输出“预期集合＝实际完成集合、无缺失重复且清理成功”再发完成；[README.md:44](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/README.md#L44)、287、307 仍指向本提交没有的 Python 入口，需给出当前等价命令或标为历史。

<a name="t2"></a>

**T2 · 高，隔离是前提，不是工具自己保证的属性。** reload 测量会实际改写夹具树；[isolated.sh:112–166](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/isolated.sh#L112-L166)、1196–1259 与 [ns_exec.c:24–67](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/ns_exec.c#L24-L67) 的正式路径建立独立视图，但底层工具单独启动时未证明根和可写挂载属于本次一次性夹具。只在一次性系统上运行，入口先校验夹具身份和非空预期清单，拒绝复用外部路径；以只读哨兵、临时根、独立日志验证拒绝先于写入。这里是静态安全边界检查，未操作在线系统。isolated.sh:1224–1226 不能依赖 set -e 配合 ! cmp 来保证两代不同：相同也不会中止，读错也可能被当成不同。显式区分 0/1/其他，任一步异常要让该轮失效。

<a name="t3"></a>

**T3 · 中，确认故障记录不等于回复已送达。** [src/reload_fault.rs:68](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/reload_fault.rs#L68)、96–126、146–158 用文本换行计计划偏移，名称若有换行即漂移，读取异常不应退化成默认成功；[src/reload_exec.rs:59–64](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/reload_exec.rs#L59-L64) 在实际回复前记录。:385–389 成功摘要的零超时不是每次都受内层截止时间约束的证据；外层保护另见 [isolated.sh:1417](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/isolated.sh#L1417)。改以权威长度记录和显式序号推进、区分“收到/计划/写出/对端确认”，每轮单调截止时间和输出连接总量；用不同名称字节与正常断连检查重试后状态。src/event_evidence.rs:31–65、94–194 保留重复行、选择性归一化 uptime 是优点；按长度切片假设只追加、有 1 MiB 限额，要核对文件身份和轮换，区分留档与进入断言的字段。src/exec_journal.rs:81–158 仅严格档强验 stderr；带原始字节的证据留私域。

<a name="t4"></a>

**T4 · 中，统计口径。** [src/main.rs:127–132](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/main.rs#L127-L132)、207–258、262–455 的总耗时含验证与 finish，单操作延迟多不含验证，:1055–1081 的注册监听又含排空检查；进程 CPU 含线程不等于子树，PID 列表可重复，读取自己的 fd 目录会含采样句柄，meminfo 的部分计数也不是 KiB。按角色去重、核 start ticks、分开计数与容量；报告“操作、对端完成、整轮验证”三条时间。[isolated.sh:439–480](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/isolated.sh#L439-L480)、754–771 的四客户端外窗含各自预热，整除舍尾，无共同起跑门。不要汇总重叠窗口里同一个守护进程的 CPU；用实际完成总量，另报预热和启动成本。[README.md:91–98](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/README.md#L91-L98) 已有说明；live.sh:119–152 混合轮次另算。isolated.sh:620–745 的事件轮含轮询和外部断言，不能当作单次事件提交延迟。
- [examples/monitor_memory.rs:116–136](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/examples/monitor_memory.rs#L116-L136)、156–199、204–339 以十份镜像和 FD 核对稳态，但 VmHWM 是进程累计高水位。[examples/netifd_renewal_cpu.rs:129–254](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/examples/netifd_renewal_cpu.rs#L129-L254) 校验状态和进程、校准后交替测量，1 ms 静置不保证下游完成；[netifd_renewal_instance.sh:13–20](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/netifd_renewal_instance.sh#L13-L20)、62–90、117–124 的简化 hotplug 不能代表现场。补排空屏障、启动滞后上限、子树 CPU 和新进程峰值。
- [src/registration_perf.rs:122–226](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/registration_perf.rs#L122-L226) 与 [registration_phase.rs:143–190](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/registration_phase.rs#L143-L190)、236–302、315–365 对亲和、单线程、预触和确认各有约束；应同查进程出生时间、总截止时间与计数器启停区间。探针自身有成本，墙钟减线程 CPU 不是纯调度时间。src/affinity.rs 是线程绑核；[child_cpu.rs:12–60](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/child_cpu.rs#L12-L60)、81–118 绑定 musl/LP64 布局，cpu_clock.rs:13–60、78–118 的调度相关断言不宜跨平台套用。每个 ABI 静态验布局，时钟用无竞争的计数差与范围验证。
- [src/main.rs:620–770](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/main.rs#L620-L770) 的环回 HTTP 配置了 QUICKACK/NODELAY，不能外推 WLAN；统一三种分帧在 4 MiB 正好等于边界时的判定。:1239–1356 的 paced 模式在所有线程就绪前若起线程失败，展开 panic 的构建里已启动者可能永久等屏障；[Cargo.toml:16–20](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/Cargo.toml#L16-L20) 的 release 直接中止；改成可撤销的起跑信号，按实际就绪数、错过时隙与响应数验收。resident 的 FD 回收检查应保留。

<a name="t5"></a>

**T5 · 中，确认复现入口漂移。** [build-monitor-memory.sh:7–22](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/build-monitor-memory.sh#L7-L22) 创建全新输出目录，Cargo 交给 fork 管理缓存后仍从该新目录下的 target 取 ELF；脚本既没让构建器写那里也没解析实际输出。[build-r132-registration-perf.sh:11–18](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/build-r132-registration-perf.sh#L11-L18)、[build-r137-registration-phase.sh:11–19](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/build-r137-registration-phase.sh#L11-L19) 则硬指定 target-dir，且未见同类 fork 身份检查，和 docs/RUST_GUIDELINES.md:97–104 不合。不要据此推断过去归档的二进制错误。新构建按 package、target triple、example/bin、feature 从 Cargo 的 compiler-artifact 记录取唯一 executable，签名验证、拷贝、留存来源，分开复现历史冻结件。CI 用互不相干的新目录、干净与预热共享缓存各跑两次，验证错误产物/重复匹配均拒绝。C 侧 build-register-libubus.sh:3–29 的仅链接库不能代替实际被加载的镜像库，验动态加载身份和头文件版本。

<a name="t6"></a>

**T6 · 高，历史设备计时不能用作现版验收。** [tools/bench_device_side_by_side.sh:12–17](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/bench_device_side_by_side.sh#L12-L17)、33–47 与 [tools/bench_swap_windows.sh:10–22](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/bench_swap_windows.sh#L10-L22)、45–56 把单项错误藏在循环/管道里，缺时间行也可能输出零；默认双方共享可变输入，配置副作用与中断恢复未独立证明。只作历史脚本，勿直接在线执行。对照需独立可丢弃状态、完全相同初值、独立恢复守护、先验输出/副作用/身份，后验成功数。不以命令名或路径猜来源。
- [stack_cycle_selftest.sh:4–6](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/stack_cycle_selftest.sh#L4-L6) 的并列预检、[isolated.sh:1224–1226](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/isolated.sh#L1224-L1226) 的反转比较都不能依赖 errexit。我在 sh、bash、dash 用纯布尔和相同空文件的比较分别替代运行，三者都继续执行下一句；不是在目标 ash 上重放，也未运行设备脚本。每个先决条件写显式退出。[stack_cycle.sh:18–33](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/stack_cycle.sh#L18-L33) 在准备后才挂清理，:48–69 只存服务删除结果；stack_cycle_selftest.sh:42–45 的空结果断言应合并到实际完成门。stack_config_cycle.c:45–72 等配置到达真实 callback 比只量 ACK 好，但含 5 ms 轮询与触发器等待，子命令本身另需超时；stack_probe.init:12–18 是读回最新值，不证明触发源唯一。
- [owned_group.sh:29–63](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/owned_group.sh#L29-L63)、84–105 有启动时间、命令、收据和取消复核，比裸 PID 安全；取消与发布交错仍可能留下 active.group，清理应认代、幂等，只在自有隔离环境模拟中止。脚本按空格切 /proc stat 时要对带空格 comm 一样正确。[file_pages.sh:25–49](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/file_pages.sh#L25-L49) 的管道上游失读可能被末端成功掩盖；没有逐进程采全就不能宣布全量。[file_residency.c:19–38](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/file_residency.c#L19-L38) 只量缓存驻留、按设备和 inode 去重；reference_cache_advice.c:17–25 的 advice 不证明回收。exec_resource.c:24–42 的 wait4 峰值不是并发 RSS 之和，exec_task_counts.c:58–116 的任务计数不是自然时延。

<a name="t7"></a>

**T7 · 证据分层，勿把不同探针拼成一个覆盖率。** [register_libubus.c:128–159](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/register_libubus.c#L128-L159) 核签名是在计时前；[register_libubus_latency.c:150–189](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/register_libubus_latency.c#L150-L189) 前后都核、单次含时钟开销，不能直接和无时钟批量 CPU 合并。[user_event_libubus.c:133–183](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/user_event_libubus.c#L133-L183)、218–238、257–312 检查固定字段和总次数，不查每个 handler 的唯一性或序号，且预热后清掉 bad；未匹配时只即时排空。event_memory_libubus.c:145–200 严格比字节和目标，另有监听端屏障，重复版验至一万，均非延迟数据。r131_event_stress_libubus.c:60–109、126–147 校验序号、归属和镜像；慢侧只量提交，received 含后续恢复，不可套用为 n 次均已投递。保留冻结调用器，另列语义强校验与单调总期限。
- [odhcpd_device_ab.sh:65–91](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/odhcpd_device_ab.sh#L65-L91)、136–173、181–191、231–256 把校准、正式、smoke 分开，收尾核身份、三条 NA、通知和重启；[odhcpd_device_probe.c:237–303](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/odhcpd_device_probe.c#L237-L303)、392–423、440–482 是本地空桥，更新计时包含 helper 启动、投递和至少 1 ms 静置，RA 是出站观察，不是客户端收到。只验证首个匹配项和非零寿命；16 轮反复建租/续租覆盖 3 个客户端，PD 为 0，不等于 16 个独立样本或 PD 性能。[odhcpd_device_provider.uc:18–36](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/odhcpd_device_provider.uc#L18-L36) 更新合成 DNS，lease trigger 是空操作。强校验另比全部地址/前缀、寿命窗口、文件和脚本完成，独立 veth 功能、真实并发负载与本地计时分列。默认固定候选 SHA，不能当作自动测到最新编译。

<a name="t8"></a>

**T8 · 中，确认源级适配器漂移，不等同于产品构建失败。** 以下相对 tools/dnsmasq/，对照 components/dnsmasq/src/。[reverse_cache_probe.rs:35–59](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/reverse_cache_probe.rs#L35-L59) 与 [reverse_cache_state_probe.rs:11–34](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/reverse_cache_state_probe.rs#L11-L34) 需要额外生成步骤。即使补齐标记，照原注释直接追加到本版仍缺 [cache_engine.rs:42–48](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/src/dns/cache_engine.rs#L42-L48) 的 filter_rr 和 :109–118 的测试态参数，cache.rs:244–260、297–324 的 Slot 已无 entry，next 也不是 Option&lt;usize&gt;。m6b_resource_main.rs:23–45、70–85 也要迁移：main.rs:2844–2849 的 TcpWriteFrame 不再是可直接问 capacity 的 Vec（dns/service.rs:49–85），:2382–2389 的 poll 类型来自 dnsmasq_platform，现同布局不代表永远相同；:2406–2413 的待准入和文件暂存未进入原排空条件。typed_transfer_inflight 是常量，不是观测。该伴随程序自己也标明不用于正式验收。
- 建独立非发布诊断 target，复用产品只读投影而非复制字段，历史注入片段按 SHA 连同生成器和预期作归档；每次 CI 验生成计数、编译、对已知正负样本跑完整副作用对照。原注释提及的 reverse_cache_rust_gate.py、local_answer_diff.py 和 [tools/ubus_depth_check.rs:1](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/ubus_depth_check.rs#L1) 的脚本不在这次树内，不能据脚本名算当前覆盖。[m6b_resource_roots.rs:158–180](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/m6b_resource_roots.rs#L158-L180)、195–239 的记录不额外持 Arc，有利于不扰动 COW；[m6b_resource_meter.rs:25–45](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/m6b_resource_meter.rs#L25-L45)、90–95、167–239 则是进程全局计数，观察域不是线程局部。多线程测试会误归因、多个原子也非单次一致快照。单进程独占计数、禁并行，记录实际采样时间和扰动成本；单独报真实 RSS、请求字节、峰值与释放滞留。

<a name="t9"></a>

**T9 · 中，筛选实验不代表 TCP 端到端。** [tcp_snapshot_screen.rs:37–45](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/tcp_snapshot_screen.rs#L37-L45)、70–126，chunk、inline16、one_index 三个同名变体。先克隆整组再逐份查一次，将分离计时配对相加，并非同一请求从建立连接到应答的墙钟，CPU 还含选择和断言。未开启 allocation_tracking 时 stats 返回全零，而运行时 allocation 参数单独决定组数；可生成看似零分配的结果。取 [cache_expiry_screen.rs:260–294](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/cache_expiry_screen.rs#L260-L294) 的编译/运行模式断言，拒绝未知模式；未测字段应缺省。快照分位用向上取整，注册延迟用四舍五入，先统一原始分布再比较。前者含 20 份并存、单 A/AAAA、静止时钟；增加真实短连接、长连接、混合 TTL/别名/反查/写时分离、父代重载和多次命中。[hosts_rotation_alloc.rs:88–105](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/hosts_rotation_alloc.rs#L88-L105) 采的是替换后的净驻留，不含短暂同时存活两代；:110–133 的恢复检查有价值。单项索引、短字节内联和分块不是白得，先测密度、实际槽大小、首写页和分支率，再决定是否保留。四个重复驱动未来共享夹具和采样，不改历史冻结件。

<a name="t10"></a>

**T10 · 中，确认观察盲区。** [local_answer_probe.rs:78–101](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/local_answer_probe.rs#L78-L101) 的未拥有、输入不合法、处理错误都可报 NONE，[tcp_upstream_probe.rs:24–31](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/tcp_upstream_probe.rs#L24-L31) 同样把路由未选与交换失败合并。[dhcp_message_metrics_probe.rs:23–30](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/dhcp_message_metrics_probe.rs#L23-L30) 单独开放原语，非守护进程功能承诺；dhcp_events_probe.rs:46–87 不使用输入时间，dhcp_state_probe.rs:48–84 才是外喂时钟；dhcp_persistence_probe.rs:20–69、154–188 的发送是标记、流为模拟，dhcp_event_order_probe.rs:107–159 则真读写夹具并验证失败发送位置。ubus_service_probe.rs:57–88、112–120、139–177 是合成计数，read_line 的用户态预读与只轮询 fd 组合还可能滞留第二条命令。按非拥有/丢弃/错误分类，增独立状态通道和冻结时钟；同一批多命令、逐命令交替、依次断开，逐条比对完整回复和文件、计数、通知顺序。测试隔离环境变量不是隔离本身，网络与发布类探针只走有独立命名空间和空夹具的外层。

<a name="t11"></a>

**T11 · 中，确认用例适配器会缩窄域。** 以下均相对 tools/dnsmasq/。[cache_reverse_transfer_driver.c:41–48](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/cache_reverse_transfer_driver.c#L41-L48) 可追加两族多个地址，而 [cache_reverse_transfer_probe.rs:70–75](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/cache_reverse_transfer_probe.rs#L70-L75) 每次替换、仅 v4。[cache_metrics_driver.c:41–68](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/cache_metrics_driver.c#L41-L68) 的数值域比 cache_metrics_probe.rs:70–76 的 u8 宽；lease_cache_driver.c 还接受 S/R/V/X/E/P/W 等另一端不识别的指令。lease_metrics_driver.c:70–80 的 R 返回 read_leases 结果（lease.c:23–42、166–172），只余单个字段时返回 0；lease_metrics_probe.rs:52–56 丢掉 clean_end，总说 1，虽产品解析器在 dhcp/lease_file.rs:183–198 区分。cache_answer_driver.c:32–45 对部分命令未及时刷出，逐条握手模式可能等不到。用共同语法生成操作和预期状态、交集以外显式跳过并报分母，单独测多地址、跨族、更新、正常停机前写入未完成、命令逐行/批量和收尾。不是据适配器差异判产品有错。
- [cache_partial_eof_driver.c:165–188](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/cache_partial_eof_driver.c#L165-L188)、[cache_transfer_driver.c:145–170](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/cache_transfer_driver.c#L145-L170)、[lease_metrics_driver.c:30–80](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/lease_metrics_driver.c#L30-L80) 等把调用放在 assert 中，若构建定义 NDEBUG，测试甚至不执行部分操作。建议测试目标拒绝此宏，再改成总执行、失败明确退出。logging_id_wrap.c:12–17 对最小有符号值取负在标准 C 下无可移植定义。docs/dnsmasq/M5_LOGGING_CLOSEOUT_AUDIT.md:24 已正确限定为 SDK 代码对照。应保留特定发布物的可见文本，以定义明确的无符号模型另验；不要求 Rust 机械模仿 C 的未定义行为。

<a name="t12"></a>

**T12 · 中，确认零值和漏采混用。** [daily_usage_probe.c:44–63](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/daily_usage_probe.c#L44-L63)、111–122、146–156 的自身采样只读 stat，observer 的 RSS、匿名页、线程、FD 可全为零，且成本不含自己的输出。[device_perf_resource_probe.c:82–124](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/device_perf_resource_probe.c#L82-L124)、194–222 已将不全 PSS 置空，但其余缺项仍可当零；轮询拼接存活与已回收子进程非原子，有退出/新建误差。[device_perf_lifecycle.c:220–253](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/device_perf_lifecycle.c#L220-L253)、281–301 的 tick 若后读缺项或回退，无符号差会夸大；重启墙钟和新进程 CPU、HUP 前置操作各有不同起点。联合保存时间区间、进程身份、采集完整位、原始值，起止身份不同或低于计时分辨率单列，不算 0；用固定进程树、正常子进程进退与只读 proc 夹具交叉核计，发布采样器自身的频率/成本曲线。
- [device_perf_case.sh:120–163](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/device_perf_case.sh#L120-L163) 写 SHA 不等于比对，观测器晚于客户启动、失败可被忽略，window 还受 [device_perf_resource_probe.c:272–282](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/device_perf_resource_probe.c#L272-L282) 限制；COMPLETE 仅是流程走完。[device_perf_guard.c:145–164](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/device_perf_guard.c#L145-L164) 路由判断缺前缀约束，:210–240、444–464 的探活不足以验内容，保留身份和期限检查。device_selfexec_lifecycle.c:320–360、464–513、568–612 的命名空间、真实 I/O、回调和内存交叉观察更强，但至少一次与恰一次须按对应事件契约分别验，固定静默窗不是排空证明。加观测器就绪屏障、共同单调时点、逐段退出码和超时剔除、SHA 硬门、按工作量验实效；空观测、观测器提前退出和全部通过三种夹具先验证门本身。

<a name="t13"></a>

**T13 · 历史流程，中；设备切换相关建议按高优先级防护。** [build_deploy_probe.sh:10](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/build_deploy_probe.sh#L10)、[oracle_build.sh:76–86](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/oracle_build.sh#L76-L86) 的 25.12.5 SDK 不能直接替代 25.12.6 验收。oracle_build.sh:121–138、162–220 的局部指纹不含 ubus 依赖的 platform；应锁全依赖路径、补丁、特性、目标和编译器，按验证后的身份选产物。[dhcp_listener_smoke.sh:8–13](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/dhcp_listener_smoke.sh#L8-L13) 过滤目标现存（dhcp/service.rs:1276），仍需 --locked、工具链与运行数硬检查。run_isolated.sh:6–11 和 device_perf_netns.c:26–68 解决部分网络隔离，不保证文件系统和宿主服务隔离。safe_v022_startup_case.sh:35、64–72 的多个检查不是可靠硬门（同 T6 的短路语义），前后哈希需要外部比对。配套 group 状态也需跨退出清理。
- 旧 deploy/ 两套切换流程的状态发布、身份确认、回退后可用性和自动判定强度不同。切换命令成功不代表候选正在服役；本地健康检查不等同于真实客户效果。建议只维护一份状态机，其他改只读迁移说明；外层独占、快照可核、失败默认停止、恢复后二次验状态，敏感状态不写常规日志。在纯夹具中测各阶段的中断与恢复，设备验证另走专门授权。此处不给现场操作步骤，不据此判断现版原生镜像有相同问题。

<a name="t14"></a>

**T14 · 中，确认 mixed 不是独立抽样。** [m6a_loadgen.c:221–243](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/m6a_loadgen.c#L221-L243)、529–546，取 s=递增序号；miss 当 s%5=4；mix 从 (s%bank)%20 选类型；脚本 [predeploy_resource_window.sh:101–108](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/predeploy_resource_window.sh#L101-L108)、[predeploy_resource_retention.sh:167–171](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/predeploy_resource_retention.sh#L167-L171) 用 bank=100 或 800。两者都是 20 倍数，于是每个完整的 20 请求周期中，四次 miss 的类型槽恰为 **4、9、14、19**，始终是 A、A、AAAA、TXT，**没有一条 CNAME**。用独立枚举验证 bank=800、seed=1/2/3，每 800 序号都是 80/40/0/40（A/AAAA/CNAME/TXT）。改变种子只平移起点。另外 20% 的 bank 索引在 mixed 模式只用于 miss，不是 800 个热名字。device_perf_case.sh:125–137 的 aaaa30 同理：每 10 次的两次 miss 是 A 和 AAAA 各一次，并非 70/30。这里是**发生器的意图分组**，服务器真实命中还看容量、TTL、预热与上游计数。
- 若历史目标是固定轨迹，原结果仍描述这条轨迹。保留旧档，加独立置换的类型、名字和 miss 表，逐格报实际数、缓存状态及上游实收，另按真实负载存在的相关性加轨迹档。以真实域基数、冷暖、轮转和饱和分层，比较旧与新工作负载下的结论是否翻转，别把测试方差当软件收益。

<a name="t15"></a>

**T15 · 中，确认时钟和错误域。** [m6a_loadgen.c:295–334](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/m6a_loadgen.c#L295-L334)、538–600 在单循环中同步重连后才切非阻塞，首个成功 send 又重置 sent_at；TCP 成功延迟不含建连，其他客户端可能一起积压。sent 在实际发送前加，poll 错误分支也用于非 TCP，可能关闭 UDP 后不重连。DHCP :380–412 在记录时间前抽样并格式化，DNS :345–368 在此之前取时。:602–630 退出成功只代表工具完整输出，不是零错答。[m6a_upstream.c:17–31](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/m6a_upstream.c#L17-L31)、151–208 的待发 UDP 和 TCP 各有限额，delay_queue_dropped、epoch、生成/发送差必须入门。保持每笔状态与原始轨迹；给建连独立计时、首发/收包/处理完成时间、丢槽、过期与收尾同一口径，分别验证零延迟基线、正常轮换、迟到与未就绪。闭环上限不作开放负载吞吐承诺。

<a name="t16"></a>

**T16 · 低，分母和代表性。** [query_shape_stats.c:68–129](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/query_shape_stats.c#L68-L129)、535–552、612–651 的 ad_cd 表示两者至少一个而非交集；局部地址取启动快照，整分钟末尾可多一空桶。少量丢样和键表溢出不必导致非零退出码；估算时按有效时长、损失和地址代次给区间，配对仅是同固定窗共现。消息重复解析两次再提名字，改一次校验同时汇总 total/bin，保持原分母、窗口和不留原始键；低流量先不改。离线解析器测试覆盖全 flags 与 2048 槽溢出，未采集实际流量。
- [predeploy_resource_probe.c:160–212](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/predeploy_resource_probe.c#L160-L212) 的回退枚举在每个节点扫进程表，多进程时观测成本约节点数乘全机进程数；可一次取父子映射再按 starttime 复核并保留消失标记。配套 window/retention 的启动保护不是持续沙箱，清理范围和诊断输出应严格限于自有夹具、按需脱敏，设备上不以路径约定替代独占。[tcp_caller_driver.c:4](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/tcp_caller_driver.c#L4) 还依赖本树未附的生成片段，:48 等逐条同步要注意刷出；[tcp_writeback_subscriber.c:105–111](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/tcp_writeback_subscriber.c#L105-L111) 和 ubus_contract_client.c:206–221 的 ready/退出码不代替 JSON status 校验。

**本次新验证。** 在独立工作区将 OpenWrt 的 100、200 两补丁依次应用到已核的 2.93 副本，使用对应 ubus 和 libubox 头。x86_64 GCC 14.2.0，`-fsyntax-only -Wall -Wextra -Werror -DHAVE_UBUS -DHAVE_POLL_H -DNO_DHCP6 -DNO_AUTH -DNO_IPSET -DNO_ID`，tools/dnsmasq/ 下 35 个 C 文件中 30 个语法检查通过；不含 predeploy_loopback_bind、recheck_syscall_observer、deploy_probe、device_perf_guard（设备/诊断边界）和 tcp_caller_driver（缺生成件）。只有 query_shape_stats.c 用 `-std=c11 -O2 -Wall -Wextra -Werror -DQUERY_SHAPE_TEST` 实际运行了独立离线单测，通过。非 SDK、未链接运行其余程序、非产品差分，更非目标性能数据。

### 采集与发布不是一个门

以下路径相对 tools/owrt-tools/src/bench/。

<a name="t17"></a>

**T17 · 中，确认 fw4 可采不可重放。** [run_candidate.rs:889–929](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/run_candidate.rs#L889-L929)、2131–2147、2271–2280 接受子集、计数、预热、夹具，[tools/benchmark/isolated.sh:773–776](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/isolated.sh#L773-L776)、1090–1096、1385 按选择执行但 meta 仍记原 iterations。[candidate.rs:1596–1614](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/candidate.rs#L1596-L1614)、1690–1732、1738–1761、2125–2199 却总取 analyze.rs:22–26 的 print+check，期望 max(iterations/100,1)。只选 check 时会缺 print；改变 count 会被错拒；warmup 与 fixture 也未在这里按设置复核。不是产品 fw4 的错误。把计划编译成单一带版本的“每个 lane 的有效计数、预热、夹具哈希”表，采集、分析、测试共用；默认档、只选一种、自定义计数与不同预热均做 mock 采集→分析往返。无计划的历史数据单列。held_connections 同理应像 RPC 诊断那样定向分流，而不是缺常规 HTTP 文件时才失败。

<a name="t18"></a>

**T18 · 中，确认强门与弱门并存。** [analyze.rs:105–159](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/analyze.rs#L105-L159) 的原始延迟重算和 process start 检查、[candidate.rs:105–235](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/candidate.rs#L105-L235) 的 native-ten 身份、:393–460 的子树原始计数、:571–827 的 reload 逐次落盘和 :1400–1530 的事件日志值得保留。但旧 analyze.rs:532–580 仅逐条核已有身份，不保证 CLI 完整；:896–904 只数最终 9 项；:703–803 对 TLS 序列只验长度等，未像 native 重算各分位。:543–545 统一替换 timeout 和 expires 会把静态超时配置也抹去；:809–820、967–973 的 --partial 在没有两轮可比时也置三个相等标记为真。含义应是未知。先解析字段、仅归一化已证明动态的值。逐份比必选集合、动态角色去重、缺失不替零；用少一 CLI、重复角色、无窗口、只改静态超时、分位不一致的离线夹具做负控。

<a name="t19"></a>

**T19 · 高，确认归档与分析没有持续绑定。** [run_candidate.rs:1751–1779](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/run_candidate.rs#L1751-L1779)、1951–2030 在下载/恢复时验了清单列出的文件（不等于验证集合相等），[candidate.rs:1910–1964](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/candidate.rs#L1910-L1964)、2113–2117、2125–2199 则从解包目录读数、另给归档文件算哈希；两者之间不再验同一性。:1844–1886 核均衡，未从计划反算重复数和顺序；:2125、2189 根据每轮自己的 meta 计数，不保证侧间等长。[candidate_tests.rs:230–317](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/candidate_tests.rs#L230-L317)、662–760 用模拟占位归档也能走到 eligible，符合当前单测意图，但正说明边界。分析时从已核档案新解包、严格比完整清单，冻结并重建每轮计划、绑定工具和核验结果；让增删文件、错配归档、修改重复数和同侧自洽但不同长的样本必须失效。这里是证据链缺口，不是推断历史人工作假。

<a name="t20"></a>

**T20 · 高，发布最小化。** candidate.rs 的多基线分析在生成最终摘要时会把额外来源元数据整体送入结果，不宜默认可公开。诊断材料和公开摘要用两套明确类型，后者限枚举、经校验的数字和摘要；额外键一律拒收。以虚构隐私标记覆盖所有嵌套层和失败日志，发布前整包扫描。本次未见证实际凭据外泄，不展示私有值。

<a name="t21"></a>

**T21 · 中，确认“可验收”不等于“快”。** [candidate.rs:1111–1248](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/candidate.rs#L1111-L1248)、1299–1340、2235–2329、2380–2469，c4 的服务端 CPU 按含预热的外窗算，客户端除实测数，吞吐分子不含预热但时间包含。标题若只展示 subject_own，可能遗漏 CGI 等回收子进程；依赖及调用者也会转移成本。样本量为一时 [stats.rs:225–240](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/stats.rs#L225-L240) 还把 stdev 记 0。给不确定性单列状态；按列写清分母，主表并示 own、tree、依赖、客户端、量化界和内存；对顺序、温度和启动状态按块配对分析，再报重复校准的噪声。:1764–1776 是中位数之比，不是逐对改善中位数，宜同时给两者和原轮次。测试保留并行只计一次，补 own 降但 tree 升的对照。preparation/validation 不可藏入 exec 延迟，用户视角仍应另报完整 envelope。

<a name="t22"></a>

**T22 · 低，冻结格式不是保留旧实现的理由。** [run_candidate.rs:711–723](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/run_candidate.rs#L711-L723)、1112–1131 接受额外基线但未预限 18 个；[mt.rs:105–108](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/mt.rs#L105-L108) 对超过 21 个总体 assert，且 schedule_order 到 run_candidate.rs:1456 才执行。提前拒绝，保留 Python 同序种子金样。[json.rs:161–217](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/json.rs#L161-L217) 的 Procs 是 Vec 顺扫建表，重复 PID 可覆盖；在并行样本也拒绝重复键，小规模不必上哈希。stats.rs:83–97、152–219 先转 f64 再比较或求差，超过 2⁵³ 的整数并不保证 Python 语义；常规请求时延远小于此，不宜把精度风险说成实机偏差。固定旧格式的可接受域，整数时钟先验范围再差分，空值/布尔用强类型，不能让字符串假值充当成功（json.rs:56–65，candidate.rs:679–683、1511–1516）。测试加入超限、重复、缺项与按域截断。

### WED：一次“通过”究竟证明了什么

路径以下均为 tools/owrt-tools/src/wed_profile.rs。契约见 [docs/plans/WED_LATENCY_EXPERIMENT_PLAN.md:43–57](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/plans/WED_LATENCY_EXPERIMENT_PLAN.md#L43-L57)、92–97、143–155、173–177。以下检查工具，不推断旧实验实际用了哪些字段，更不据此推翻人工观察。

<a name="t23"></a>

**T23 · 高，确认前沿选错坐标。** [wed_profile.rs:322–401](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/wed_profile.rs#L322-L401) 先检查 RPM 与 BE 门槛没有错；但 :403–421 Pareto 比 CPU/GiB、吞吐和 LAN TCP p95，没有用 RPM 和未标记 BE，且无视某策略本身就提高 SYN 优先级。**纯构造说明，不是测量**：基线 20 CPU s/GiB、500 Mbit/s、1000 RPM、BE 25 ms；两个候选同 5 和 500，其他门都过，A 的 LAN/BE/RPM 是 5/26/960，B 是 10/20/1050。工具留下 A；登记目标应留下 B。:581–637 缺字段的候选可静默消失，全失败时仍从失败集中选前沿，同测量值不同名会回指首名。:427–449 的计数浮点转整数可吞异常、:331–366 的零基线部分视为不降；:656–704 合并目录同名键会依赖枚举顺序覆盖，正常退出表示产出报告，不表示过门。用带 ID 的完整样本，校验正值、无符号整数、必填标志、重复键及场景，对齐等速和饱和两个窗、基线噪声、SER/重置及单双客户；失败前沿只能标诊断，合格前沿可空。上述例子、缺样、同值、重复键顺序交换、全拒绝都应锁定。

<a name="t24"></a>

**T24 · 高，确认“双向”判据不足。** [wed_profile.rs:209–275](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/wed_profile.rs#L209-L275) 允许空或子串筛选，只要求两个不同条目都增长，不验证是同一流的互逆方向；两个同向独立条目也能计为二。:560–576 的 telemetry 与 :395、427–449 的输入布尔未绑定。OpenWrt target/linux/generic/kernel-6.12 固定 6.12.112，[驱动格式](https://github.com/gregkh/linux/blob/7aba70ab2e8d8ab3cd45abcaa15e1119a00dc42a/drivers/net/ethernet/mediatek/mtk_ppe_debugfs.c#L103-L164) 给元组、字段、包字节数，并非 :749–767 夹具里的 WDMA0/GDM1 文本；目标树 [generic/pending-6.12/736-04-net-ethernet-mediatek-fix-ppe-flow-accounting-for-L2.patch:299–310](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/target/linux/generic/pending-6.12/736-04-net-ethernet-mediatek-fix-ppe-flow-accounting-for-L2.patch#L299-L310) 换记账调用，没补这些标签。按格式版本解析，绑定同窗口、同一匿名流、协议/地址族和转换前后两方向，分别核增长，区分歧义、计数器重置和失败；用合法双向、同向不同流、槽复用和少一侧脱敏夹具回归。可顺带以键索引替换全表两两匹配；离线分析非设备热路径。

<a name="t25"></a>

**T25 · 中，确认直接拿原始文本有缺口。** [wed_profile.rs:113–150](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/wed_profile.rs#L113-L150)、515–550、734–746 假设 free/total/used 等键值；[Linux txinfo](https://github.com/gregkh/linux/blob/7aba70ab2e8d8ab3cd45abcaa15e1119a00dc42a/drivers/net/ethernet/mediatek/mtk_wed_debugfs.c#L92-L153) 及同文件 :51–54、614–625 输出寄存器名和十六进制值，没有直接的上述占用量。未提供额外转换时不能由空结果推定队列空。[mt7915](https://github.com/openwrt/mt76/blob/39c960c3ada558b4c2e7915772483d3731573d09/mt7915/debugfs.c#L839-L868) 全局 queued 为十六进制、STA 各 AC 行为十进制；:158–176 只取十进制前缀和单行最大，不能当每站合计峰值（按此规则，同站 2、17 取 17 而不是 19）。先分站/AC/全局，再各按单位汇总，缺失和无负载分别测；保留转换版本和脱敏真实格式样本。

<a name="t26"></a>

**T26 · 低，跨平台复用才突出。** [wed_profile.rs:16–73](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/wed_profile.rs#L16-L73) 的总和把 guest 时间重复计入，时钟固定 100，缺 CPU 行或负差需单独无效化。[guest 同步计入 user](https://github.com/gregkh/linux/blob/7aba70ab2e8d8ab3cd45abcaa15e1119a00dc42a/kernel/sched/cputime.c#L143-L158) 且 [proc 分列输出](https://github.com/gregkh/linux/blob/7aba70ab2e8d8ab3cd45abcaa15e1119a00dc42a/fs/proc/stat.c#L105-L136)，可统一为 [bench/analyze.rs:394](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools/src/bench/analyze.rs#L394) 的前八项及采集端 CLK_TCK。用 guest 非零、CPU 热插拔和不同 Hz 夹具测试；未证明本机型受实际影响。

<a name="t27"></a>

**T27 · 中，探针自身可影响判定。** [tools/dad_timing_probe.sh:4–11](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dad_timing_probe.sh#L4-L11)、30–46、55–63 用进程命令行包含客户端名来认启动，父脚本自身命令行也可能出现这个词，观察时间又先于采样。不能据此推导客户端已启动或 DAD 永不失败。以 netifd 真实 fork 记录或带父 PID、命名空间和起始时刻的专用进程标识为锚；同硬件多次正常启动，保存单调时钟、删失样本和观察间隔。未执行设备探针。

### 设备链：HW1–HW3

<a name="hw1"></a>

**HW1 · 条件风险，中。** [原始 dma.c:1073–1094](https://github.com/openwrt/mt76/blob/39c960c3ada558b4c2e7915772483d3731573d09/dma.c#L1073-L1094)，套上游补丁后 :1101–1124，每轮处理 RX 后、判断预算和 napi_complete **之前** 就调 mt76_rx_poll_complete，不等于一次 NAPI 周期只调用一次。对照补后 mac80211.c:919–948、1522–1593 及 [packaging/kernel/mt76/patches/910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch:60–78](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/kernel/mt76/patches/910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch#L60-L78)，活动 WED/NPU 分支遍历非空 PHY，在排已有队列前提交未完聚合头。改善稀疏流停留时间的机制明确；跨普通批次的合法聚合也可能被拆分，不等于都真是孤项。必须保留交付顺序、原校验和稀疏流延迟上界；不同 RRO 版本分开，特别核 0117-wifi-mt76-fix-RX-data-queuing-of-RRO-3.0.patch 改过的队列选择。目标机上用正常稀疏、等速、饱和业务对照自然跨预算边界的聚合完成、丢弃、顺序、CPU 和尾延迟；未断言实丢。空轮也扫 PHY，只有 profile 显著才试每队列 pending 位图，新增写入、跨核一致性与生命周期风险可能高于常量短扫。

<a name="hw2"></a>

**HW2 · 既有设备证据，组合收益。** [docs/platform/mt7981b/optimization-opportunities.md:452–455](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/platform/mt7981b/optimization-opportunities.md#L452-L455)、465–469 和 [docs/releases/v0.4.0.md:53–80](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/releases/v0.4.0.md#L53-L80)：相同设备饱和下，SFO + Phase A 对 HFO + WED + 修补 + P1l，CPU s/GiB 21.52 → 3.09（重算 −85.6%），BE/BK 的 p95 分别 15 → 7.9、21.5 → 9.1 ms；410 Mbit/s 等速 21.91 → 4.11，BE 10.7 → 7.0 ms。代价约 34 MiB，版本文档取整。不是裸原版对单补丁，也不是 Rust 自身加速；保持其他项、换 stock EDCA，饱和相应为 3.33 / 15.4 / 29.5。networkQuality 的少量 RPM 重算中位数为 572.5（4）、604（4）、783（3，stock EDCA + fix），范围重叠，不足以推稳定排名。分流类记录吞吐和 p95，固定频段、同用户数、IRQ、GRO、温度和背景业务，配对交错重测。[packaging/image/mt7981b/mt7981b-datapath-tune.init:11–18](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/image/mt7981b/mt7981b-datapath-tune.init#L11-L18)、22–39、100–140 有双频按信道筛选，但同目录 50-mt7981b-datapath-tune.hotplug:9–14 先排除双频；跨板移植时路径不等价。无 AP/无 IRQ 的成功要区分“不适用”和“已调整”，停止时恢复实际前值而非恒定预设；假 sysfs 验晚到 AP、重复启停与读写失败。

<a name="hw3"></a>

**HW3 · 低，试验分支。** [packaging/kernel/mt76/patches/900-wifi-mt76-mt7915-tunable-wed-red-watermark.patch:20–44](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/packaging/kernel/mt76/patches/900-wifi-mt76-mt7915-tunable-wed-red-watermark.patch#L20-L44)、70–94、144–160、177–202、225–249、263–267 暴露缓存请求值，不是硬件读回。[mcu.c](https://github.com/openwrt/mt76/blob/39c960c3ada558b4c2e7915772483d3731573d09/mt7915/mcu.c#L2342-L2387) 经 [发送层](https://github.com/openwrt/mt76/blob/39c960c3ada558b4c2e7915772483d3731573d09/mcu.c#L97-L109) 不等待结果，回置旧值的结果亦未完整确认。保留整组参数校验，分请求、确认、未知三态；假 MCU 逐段返回失败并确认状态标记与试验样本隔离。不是量产镜像默认项。

### 历史 ubusd 验证链：能证明什么

<a name="t33"></a>

**T33 · 中，确认多个口径。** [tools/r101_libubus_paired_cpu.sh:32–67](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r101_libubus_paired_cpu.sh#L32-L67) 是 10 个串行四元组；r105、r106 与 r112_user_event_{paired,loaded}.sh 的每种事件仅两组，通道次序固定，64 个空闲连接不是 64 个活跃请求流。[r100_event_epoch.sh:14–24](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r100_event_epoch.sh#L14-L24)、[r113_ubusd_fd_boundary.sh:28–56](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r113_ubusd_fd_boundary.sh#L28-L56) 与 r115_ubusd_fd_boundary.sh:28–52 把不同历史状态作控制，预期退出码和测试数不能横用；取命名用例和逐项见证，而非依赖测试总数或单独以 Shell 否定命令作硬断言。r128_ubusd_registration.sh:4–20 导出 normalized 标志但直接启动；r130_ubusd_registration.sh:37–55、62–100、113–148 才记录了实际 daemon/调用者/provider 的约束。复验要带 ELFs、库、运行时实际 CPU 亲和及干扰记录，轮换通道顺序并补 A/A、普通并发。

<a name="t34"></a>

**T34 · 中，确认历史 c1/c4 校验强度不同。** [tools/r126_ubusd_matrix.sh:8–9](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r126_ubusd_matrix.sh#L8-L9)、100–101 将其限定为 ubusd，:403–695 大量其他组件分支在本脚本不会正常选中；保留历史字节，不再复制新脚本。:194–215、348–382 的 invoke 用 rpc-fixture，invoke_c4 由 rpc_four 直调普通 rpc。按本树 [tools/benchmark/src/main.rs:581–617](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/benchmark/src/main.rs#L581-L617)、818–868，前者要求一份完整字节及 FD 状态，后者转 JSON 查子集；两者都在请求计时后验证，但影响客户端 CPU、间隔与共享窗口。lookup-fixture :517–578 的完整、稳定 ID 检查也不能从“看见一次目标”替代。[docs/reviews/r127-ubusd-matrix-results.json:5263–5269](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/r127-ubusd-matrix-results.json#L5263-L5269)、5282–5299 已撤回 caller 绑核表述，脚本 SHA-256 匹配 fd9ba22c…；未反推当年 ELF 的全部行为。复测使四客户端和单客户端共享同一验证方式，保留独立整组前后计数，另列 T21 口径，别用一段重叠窗口或四次求和代替。

<a name="t35"></a>

**T35 · 中，确认内存证据回退。** [r112_rx_memory.sh:16–52](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r112_rx_memory.sh#L16-L52)、74–96 对同一份 status 取值留档，检查线程、状态、静态身份和断开；[r129_ubusd_connection_memory.sh:17–22](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r129_ubusd_connection_memory.sh#L17-L22)、33–57 又回到 r104 的重复读取和缺值转零，可能与留档不符。[r124_event_memory.sh:71–108](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r124_event_memory.sh#L71-L108)、136–184 和 r131_event_memory_plateau.sh:68–105、156–184 的多时点、同进程身份、断开对照更强，但“5 秒”含首轮采集开销，按实际 uptime 核算；还要报峰值、缺失率、分配器保留和内核 socket 分账。r110 的 requested heap 不是 RSS。r131_fanout_memory.sh:10–36、132–165 切换各大小时重启，不能回答同进程大后转小；另试真实混合尺寸序列、同连接复用、快慢消费者，检查回落、FD 和后续响应。r131_ubusd_event_batch.sh:48–75 记录若干 after 摘要但并非都在脚本内比较，勿只看 COMPLETE；将采样器与身份约束抽成一个有版本的公共模块，留档历史而非改写原始证据。

<a name="validation"></a>

## 6. 验证矩阵与历史证据

### 验证矩阵

**读取、执行、差分、性能、部署五个维度不能互相代替。** 下表计 Rust 全文；非 Rust 见后面的 S 表，每个文件继承所在组的限制。既有 host-tests 记录来自原审计提交的 x86_64-unknown-linux-gnu 日志，D 是默认 feature 的 all-targets，F 为追加 all-features，doc 为另有 doctest 命令，+19 为另有 19 条定向 ignored 命令，另两条只列名。共 48 条 `cargo test`，不是 48 个用例，更不是 48 次板测。常规 host 测试、检查、格式及 benchmark 自检成功，未用 job 概览猜逐个用例的通过数；不存在把某个文件归入 D 就代表它每个分支都执行过的含义。fuzz 只见检查和格式，未运行。工具链的第二组版本不匹配负控，日志明确因没有第二套而跳过。

| 范围 | 已全文读：文件 / 行 | 原 CI | 本次主要复核（另见对应条目） | 未充分验证 |
| --- | ---: | --- | --- | --- |
| `components/dnsmasq/fuzz` | 5 / 185 | 仅检查/格式 | D56、T28：格式、清单、源入口 | 只做静态核查；不执行生成式输入 |
| `components/dnsmasq/platform` | 17 / 1,895 | D+doc | D34、D46、D54–55：入口与平台所有权对照 | 真实跨进程与 ABI；需目标环境 |
| `components/dnsmasq` | 161 / 109,046 | D+F+doc+19 | D1–96、R20、R35–36：选项/类型表、启动配置桩、训练回执与归档、算量 | 完整 C 差分、留出负载、板上时序；部分历史驱动缺失 |
| `components/fw4` | 16 / 10,408 | D+doc | F1–16：上游用例计数、脚本摘要、既有数据复算 | nft 内核与实际重载；不能只看打印 |
| `components/httpd` | 11 / 10,064 | D | H1–24：目标 libc、HTTP 规范、旧差分清单及脚本解析 | 真实 TLS、CGI、短写与连接生命周期 |
| `components/logd` | 3 / 1,808 | D | L1–9：历史设备 24 项重算 | 并发流的交付、峰值与真实内核日志 |
| `components/netifd` | 22 / 18,521 | D | N1–45：本地 UAPI、静态断言、历史判据反核 | 完整套件缺脚本；实物 DSA、无线和路由未跑 |
| `components/odhcpd` | 12 / 9,757 | D+doc | O1–14：上游 RA/DHCPv6、相关主机 C 语法门 | 地址换代、网络时钟与内核回执 |
| `components/platform` | 23 / 3,159 | D+doc | P1–5：平台、ABI、信号及资源寿命对照 | 全目标 SDK、Miri、所有进程边界未独立重验 |
| `components/procd` | 25 / 11,724 | D+F+doc | G1–27：主机常量、watchdog 桩、日志分行模型 | PID 1、真实驱动、启动与交接 |
| `components/reload-config` | 7 / 1,475 | D | C1–2、T53：11 份规范化事件夹具模型 | 现场锁、脚本、投递与持久化时序 |
| `components/rpcd` | 36 / 18,540 | D | RC1–34：LuCI、iwinfo、UAPI 和表值核对 | 完整插件路径、实物无线与多会话时序 |
| `components/ubus` | 10 / 6,452 | D+doc | B1–11：线协议、摘要常量/向量复算、JSON 模型 | 混合 C 客户端、传递与压力下完整性 |
| `components/ubusd` | 16 / 8,520 | D | UB1–6、T51–52：旧基准与样本重算、对象关系、扇出路径 | 正确归属的通知实测、慢消费者与新版本并发 |
| `components/uci` | 20 / 6,105 | D+doc | C3–6：匿名节哈希模型、库和 CLI 语义 | 混合进程竞争与目标 overlay 回滚 |
| `tools/其余` | 45 / 5,183 | 不单列 | T8–16、T50：探针逐件静态对照、生成依赖 | 非统一构建域；旧入口及额外产物不全 |
| `tools/benchmark` | 15 / 4,610 | D+F | T1–7、T17–22：基准方法、C 语法、历史配对重算 | 未发负载；需受控目标与有效性回执 |
| `tools/owrt-tools` | 27 / 23,982 | D | R5–19、T17–26：发布证据、依赖图与分析流程反核 | 未重新制造镜像或上机；不验证远端状态 |
| `docs` | 2 / 211 | 不单列 | T51、L、D：两份旧程序对照当前实现 | 历史证据非发布程序；未执行 |

各行均未在本轮独立执行 Rust、跑完整产品差分、做 A53 性能或部署验收。限制分别是项目要求的构建环境、部分外部夹具与目标系统依赖、本次不含硬件操作或部署授权；不把缺测当失败或通过。对非 Rust：S000–013 是 CI/入口/归档恢复；S014–045、S121、S124–125、S241–242 含工具链、锁和测试材料；S046–070 为历史补丁；S071–120 为镜像、内核和旧包；余下为工具、测试和维护。各组都逐件静态读；语法、桩、构建输入与回执验证限下述明列项。内核补丁未编译加载，旧开关、部署、设备、试验、恢复和监测脚本均未对系统执行。

### 复核的方法与可重复性

- 按 docs/RUST_GUIDELINES.md 的固定 [Microsoft 19723b30](https://github.com/microsoft/rust-guidelines/tree/19723b30aadf1854fef6a56c2da2395dc03255c1) 从每个指南源文件按官方生成顺序重组，得到 136,201 B，SHA-256 `e69533b0541a5d185ad9d8304f5eb5cf4b033135b7046f89c499b6126dced3b6`，分段读 1–469、470–1080、1081–1140、1141–1764、1765–2530、2531–3529。在线当前文本已变化，不混用。按项目约束保留 SDK 的分包、musl、目标基线、单线程时序和兼容错误码，不建议为形式合规而换分配器、异步框架或改协议。
- [原提交 host-tests](https://github.com/WenliangCao/owrt-rs/actions/runs/47666876817/job/146136762469) 的 job 与各步骤成功。日志中 48 条以 `+ cargo test` 开头的命令覆盖 14 个组件入口、owrt-tools、benchmark；这是命令数，不是测试数。[release-image](https://github.com/WenliangCao/owrt-rs/actions/runs/47666886499/job/146136793670) 构建和发布均成功；其中专项筛选 49 passed / 1 ignored / 114 filtered out，忽略项是需要提取原版 rootfs 的 substitution 测试，不等于整镜像 verify 被跳过。正式标签只见一次 release-image 成功；另两次候选实查见 R34。
- 此次在隔离 x86_64 Linux 做了 `make check-tools`、`make -n ci-image`，按 Makefile 对 tools/benchmark/ 下的 stack_config_cycle.c、ns_exec.c、socket_constants.c 运行 `cc -Wall -Wextra -Werror -fsyntax-only`（第一项另加 `-std=c11`），语法通过。并核算源码/资产元数据、执行上述内存桩实验。未连接真实设备、变更服务、发包、构建或部署固件。按仓库要求，Rust 构建/测试限指定主机或 CI；本文查阅既有 CI，未把非指定机器上的模拟当作真机性能、C/Rust 差分、Miri 或资格验收。

- **中，复验入口缺失。** [docs/contracts/rpcd-core.md:91](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/contracts/rpcd-core.md#L91)、114、122 引用的三份 Python 工具均不在固定树内。[docs/reviews/RUST_REVIEW_INPUTS_20261022.json:1547](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/RUST_REVIEW_INPUTS_20261022.json#L1547)、1567、1640 和 [RUST_REVIEW_RPCD_VALIDATION_20261022.json:63–80](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/RUST_REVIEW_RPCD_VALIDATION_20261022.json#L63-L80) 留有旧 hash/执行记录，不能充当可直接重跑的现行入口。建议改指现行等价覆盖或固定历史提交，在名称相似但覆盖不同的地方列差异。

- **低，检查范围。** 额外语法门：221 份跟踪的 Shell（按后缀和 shebang）中 212 份 sh -n、9 份 bash -n 均过；[Makefile:61–66](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/Makefile#L61-L66) 的路径模式只覆盖其中 164。另有 17 个内嵌 Python 片段通过语法编译，并非所有动态生成脚本。sh -n 并不验证 BusyBox 功能、命令可用性、实际返回码和时序。建议按固定文件清单逐项做匹配解释器的语法检查，并在最小目标 Shell 配置下对照常用命令的实际语义。
- 主机编译比对 14 项 RLIMIT 通过。netlink 初跑缺 RTN_FAILED_POLICY；对独立头文件副本仅套用目标 [670](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/target/linux/generic/pending-6.12/670-ipv6-allow-rejecting-with-source-address-failed-policy.patch#L50) 与 [671](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/target/linux/generic/pending-6.12/671-net-provide-defines-for-_POLICY_FAILED-until-all-cod.patch#L46) 中 rtnetlink.h 的变更后，106/106 匹配。不是 Rust 常量错，也不是全套 SDK gate；和 N9 的布局检查分开。

- **低，文档维护。** 树级辅助校验：1,511 份 JSON（101,225,294 B）均可由 Python JSON 解析，使用键对回调未见重复键，按字节 SHA-256 去重仍 1,511。语法过不等于事实或 schema 正确；历史输出不替代当前执行。1,095 份 Markdown 中逐行提取简单相对内联链接，3,173 个候选有 395 个按当前文件夹拼接后找不到，涉及 156 份；含归档、代码示例等误报可能，不作 395 个独立缺陷。给现行文档加严格 link check，旧材料优先指向生成时版本。

<a name="t28"></a>

**T28 · 低，静态夹具缺口。** [components/dnsmasq/fuzz/Cargo.toml:13–47](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/dnsmasq/fuzz/Cargo.toml#L13-L47) 声明五个入口，[tools/dnsmasq/oracle_build.sh:28–49](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/oracle_build.sh#L28-L49) 只构建三项。随树 dhcp_packet/seed 与 dns_wire/seed 是 1,322 / 87 B 的转义文本，前者还混入另一文件的补丁标记；并没有相应独立 config_line/seed。对应入口按字节接收，不能把这些当已验证的成功解析样本。仅核格式、路径和清单，不解码、不运行或扩展生成式测试。用普通正向单元夹具、文件格式校验和预期业务字段断言补证。
- R20、R21 使用 [OpenWrt BusyBox 配方](https://github.com/openwrt/openwrt/blob/981c978eff636fc7d81f0ed17b00e2a6317c949a/package/utils/busybox/Makefile#L5-L14) 对应的 1.37.0 原包（SHA-256 匹配），主机编译的最小 ash，启用 Shell 算术、bash 兼容和 echo 参数；配方补丁未改 shell/ash.c。用临时目录、仅所需函数、模拟 UCI/服务/同步和正常配置顺序对照，不是目标 BusyBox 完整配置，更不是启动真机。

<a name="t29"></a>

**T29 · 中，观测面有成本。** [tools/odhcpd_latency_floor.c:31–50](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/odhcpd_latency_floor.c#L31-L50)、59–91 的起点在 exec 前，包含一次标志写闭和 exec，不含 chroot 设置；UDP 回声对照不能替代 RA/DHCPv6 端到端时延。[odhcpd_packet_capture.c:1–5](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/odhcpd_packet_capture.c#L1-L5)、88–165 只覆盖直连头形式，有截断、丢包和额度状态；内核接收时间、单调处理时间、PCAP 微秒表示不能直接相减。每条又全量格式化并刷新两份输出，慢消费者会影响证据，原始数据不得公开。按需保留私有原始流，离线派生脱敏摘要，比较开/关观察器的延迟与掉样，输出失败或提前停止不能算完整窗口。上述两份 C 均通过主机 cc -O2 -Wall -Wextra -Werror -fsyntax-only，未采包或发包。

<a name="t30"></a>

**T30 · 中，主机行为对照。** [tools/procd_watchdog_check.c:10–40](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/procd_watchdog_check.c#L10-L40) 仅接本进程的 socketpair、定时器及 ioctl 桩，编入固定上游原 watchdog.c，实见 init=20 set=20；17 的请求经模拟取整后回有效值。支持 G25 中区分请求与接受值的必要性，没证明失败分支、真实硬件或 Rust 实现。[tools/owrt-tools.sh:8–16](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/owrt-tools.sh#L8-L16) 用假的命令输出单个 executable 记录后退出 1，仅取 --path，外层仍打印路径并退出 0。构建若在产生目标之后才失败就误报；用生产者状态与明确的最终成功事件同时判断，测无记录、跨目标多记录和末尾出错。不主张实际 CI 曾出现此序列。

<a name="t31"></a>

**T31 · 中，观察者自身会改变启动与证据。** [tools/power_test.init:3–10](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/power_test.init#L3-L10) 在启动守卫前同步归档；[power_capture.sh:11–34](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/power_capture.sh#L11-L34)、37–58 用目录/空间准入、每次快照前检查并同步，每一轮会生成临时与追加两笔，非硬上限。[power_archive.sh:12–31](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/power_archive.sh#L12-L31) 的压缩后再验与持久化有价值，但初次双解压、逐文件多次全局 sync 让启动时延随历史数据增长。把守卫启动与归档解耦，批量落盘前保留可恢复的来源和校验记录；兼顾掉电与闪存写入，量原始写字节、块写入和 S01 延迟，断点重入保持内容和摘要清单幂等。power_archive_selftest.sh:16–57 覆盖中断和异内容，不覆盖同一条摘要写后中断。

<a name="t32"></a>

**T32 · 中，证据退出码。** [power_recorder.c:119–125](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/power_recorder.c#L119-L125)、166–192、203–240 枚举配额丢弃，但轮询失败、刷新失败或被动停止最终仍可返回 0；写包未逐项确认，重绑前关闭旧 socket 不累计丢包，最后计数并非全窗口。包观测过滤也不等价于完备线端记录。[power_snapshot.sh:15–37](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/power_snapshot.sh#L15-L37) 最后一行不保证逐项采集成功。保持时间基与文件兼容，增加独立状态和完整性清单；hex 每字节格式化改成按块查表写，格式化前先核预期长度。用假 I/O 覆盖磁盘空间不足、重绑、正常停止、写失败、退出时还有缓冲；验证回放字节和每类计数、按同一持久度比 CPU。只做了 C 语法检查，没有访问报文或设备。

<a name="t36"></a>

**T36 · 中，历史工具仅能按设计读。** [tools/r21_logd_reconnect_check.sh:31–55](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r21_logd_reconnect_check.sh#L31-L55) 断言三段日志各一次，[r22_ubus_clients_reconnect.sh:28–45](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r22_ubus_clients_reconnect.sh#L28-L45) 的超时与若干调用则仅打印，末尾可正常退出，前者等待轮次亦非秒表。后者的进程隔离及失败回收弱于当前基准框架。[r25_logd_stream_probe.sh:20–30](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r25_logd_stream_probe.sh#L20-L30)、36–67 跨命名空间按命令行取首个匹配，未用可验证的 pid 身份；模拟器宿主 syscall 和 guest 业务调用不可等同，进程挂接不宜在共享主机运行。只在一次性受控空间保留证据：锁定代际、查每个真正可调用对象、内容和顺序、主机计数与业务帧分栏，断开前、中、后各有成功断言，缺任一则失败。这里没实际重启或跟踪服务。

<a name="t37"></a>

**T37 · 中，确认历史差分可把双失败判为一致。** [tools/r46_netlink_diff.sh:35–60](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r46_netlink_diff.sh#L35-L60)、141–153 先忽略两个生产者的状态再比较；隔离提取归一化和判定，两个桩均写同一行普通“夹具不可用”并返回 1，实际报 identical kernel state、1 行、退出 0。该实验无网络操作。先要求两侧成功、完整分段和正向字段见证，再按允许的时钟误差和索引映射比对；不能把不同寿命都改成 Lsec。补双失败、单侧缺段、数值差超界和事件不同但末态相同。这里只是 iproute2 对照，不等价于 netifd 服务重载。

<a name="t38"></a>

**T38 · 中，旧编排入口不是自动验收。** [tools/r36_build_helpers.sh:9–32](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r36_build_helpers.sh#L9-L32) 记录编译器和输入输出，但 SDK 候选取首个，r36_inner.sh 的部分缺件可跳过，需要外层核定辅助件与必测项；无独立 PID 边界的清理不适合共享主机，未运行。[r37_ubusd_reconnect.sh:45–75](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r37_ubusd_reconnect.sh#L45-L75)、[r38_ubusd_package_check.sh:30–65](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r38_ubusd_package_check.sh#L30-L65)、76–80 允许收集失败后输出报告，后者用 PID 存活重复论证身份且没查 R23 的外部状态。r40_inner.sh:10–31、r40_lookup_scaling.sh:19–33 先固定次序再固定两档，宽度与传输字节同变，无法单独归因每对象分配。r43_vm.sh:19–31、49–63 和 r44_overlay_switch.sh:17–39、48–91 是 25.12.5 armsr，不是本机型或本版；后一份写三次实四次，覆盖回原件不等于删除上层，输出没有逐步断言。固定盘文件也不能并跑。统一单次目录、身份清单、终态完整性和有限退出；分别插入缺程序、缺启动回执、同路径不同 ELF、无数据，必须显式无效。不要拿模拟机结论证明实机可恢复。

<a name="t39"></a>

**T39 · 中，确认类型误判。** [tools/r47_devstatus_diff.sh:105–153](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r47_devstatus_diff.sh#L105-L153)、[r48_ifstatus_diff.sh:161–218](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r48_ifstatus_diff.sh#L161-L218) 校验顺序有价值，但仅提取内嵌 Python，用内存中的同名 lo/loopback，up 一边为 true、另一边为 1，两个比较器均报 identical。Python 值相等不等于 JSON/UBUS 类型相同。[components/netifd/examples/devstatus.rs:30–63](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/netifd/examples/devstatus.rs#L30-L63)、ifstatus.rs:90–131、168–190 还从参考复制设备与桥成员、状态、顺序及错误等：能验投影，不是独立来源。先核字段类型、出现次数和必要数量，再比值，独立检验 live state；单跑要独占空输出目录，采集失败不能吃上一次结果。

<a name="t40"></a>

**T40 · 中，确认部分副作用未见证。** [r51_event_diff.sh:98–110](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r51_event_diff.sh#L98-L110) 每个接口实际一个 down/up 循环，:190–202、231–249 的启动排序及订阅仅比事件和名称，不是完整载荷。[r54_reload_diff.sh:15–84](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r54_reload_diff.sh#L15-L84) 实为全静态，:160–180、203–212 的脚本标记亦能让空热插拔轨迹非空，:256–282 的跨阶段 uptime 断言则是应保留的正向见证。[r56_dhcpv6_diff.sh:170–186](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r56_dhcpv6_diff.sh#L170-L186)、223–240 的等待文件还有第二行，单行“30s”模式不会命中（Shell 常量对照已验）；仍有后续地址检查，不能说无地址就能通过。:244–252、276–283、311–320 对更新、寿命和空通道另有盲区，所指 r55 不在树中（N1）。分开记录“最终成功”“限时成功”和“受时钟影响的字段”，比较每种通道至少一次有效预期、顺序、完整载荷与时间关系；保留原始脱敏流，不能以全局替换后的文件复查原数据。

<a name="t41"></a>

**T41 · 中，确认无线状态子判据有互相掩盖。** [r59_wireless_diff.sh:148–195](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r59_wireless_diff.sh#L148-L195)、223–231 明确只比无硬件的配置投影，不验广播能力。[r60_wireless_handler_diff.sh:106–136](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r60_wireless_handler_diff.sh#L106-L136)、229–245、291–317 严查首个 setup，最终状态解析失败却降级为文本前缀；仅抽状态比较器，双方同为“no status captured”或同为 {} 都返回 0。这不是整套通过的实测。要求两侧都有指定两台无线设备、必需状态位和本场景转移，各自满足后再比较，保留 setup 以外的 payload。[r61_badconfig_diff.sh:83–117](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r61_badconfig_diff.sh#L83-L117)、128–150 有参考启动和路由正向断言；r64_lateport_diff.sh:71–90、125–135 只有两个迟到端口都创建之后的最终断言，还要在第一个端口加入后就核成员、接口、地址和热插拔先后，不能靠最终收敛推断。

<a name="t42"></a>

**T42 · 中，确认负对照仍有可补处。** [r65_procd_diff.sh:104–130](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r65_procd_diff.sh#L104-L130)、163–229、1080–1175 有独立 readiness、预期、PID 关系与用例数量下界，[r65_selftest.sh:28–107](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r65_selftest.sh#L28-L107) 会核失败原因，值得复用。但 :430–443 共用同一 initd.txt，后两次未像 fired.txt 那样核条数；:824–837 目标两次实判至少两次；:919–932 把全部通知排序会抹掉同实例因果。按实例、代次和触发原因核偏序，无关实例才允许交换；时序加事件屏障和超时。有序必测用例清单替换总数阈值，逐项核效果次数和 PID 关系方向。r70/ 三份脚本是观察，不是自判；r65_inj_stale.diff 指向历史输入，不能当已跑的现行自测。

<a name="t43"></a>

**T43 · 中，PID 1 及交接证据。** [r71_pid1_probe.sh:160–215](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r71_pid1_probe.sh#L160-L215)、[r72_tty_probe.sh:43–74](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r72_tty_probe.sh#L43-L74)、[r75_sysupgrade_probe.sh:225–303](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r75_sysupgrade_probe.sh#L225-L303) 的部分退出码只记日志，且允许重用输出目录、收集失败时仍查旧文件。TTY 仅候选；r72_hotplug_daemon_probe.sh:59–75 核环境，不证明节点创建。r75 用独立观察者核根、文件身份和标志值得保留，但成功路径 PID 文本没锚定，单独常量检验 pid: 12 也满足 :270 搜索。每轮新目录、完整状态摘要、按字段精确解析，区分设计中的观察期结束与超时，核同一代进程交接前后身份。普通文件并不模拟驱动。未运行 PID 1、特权或交接脚本。

<a name="t44"></a>

**T44 · 中，r83 网络、日志与 fw4。** [tools/r83_config_diff.sh:205–229](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_config_diff.sh#L205-L229)、257–280 有地址、租约与路由断言，但两次 PID 都未取到仍可能判“同一进程”，热插拔计数排序后看不见次序。[r83_lifecycle_diff.sh:141–158](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_lifecycle_diff.sh#L141-L158)、165–205、227–237 只独立核 C 的初始正常状态；后续双方都卡住并不证明超时/退出路径正确。r83_logd_oversize_read.sh 的诊断状态未硬判，异常退出原因也未单独核；[r83_logd_ring_wrap.sh:45–56](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_logd_ring_wrap.sh#L45-L56)、109–134 有整环非空和混合顺序见证，却还需写入回执、短读计数及独立读者内容断言。以每次身份、真实期限、预期状态、收尾及至少一条内容正确的记录做前提。参考 r83_fw4_defaults.sh:133–193、216–230 分别约束九项拒绝与三项正向，不把上游异常栈本身移植成 Rust panic。

<a name="t45"></a>

**T45 · 中，证实 procd 压力夹具测错条件。** [tools/r83_procd_r81.sh:212–225](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_procd_r81.sh#L212-L225) 的 [Python 管道](https://docs.python.org/3.12/library/os.html#os.pipe)读端默认不能跨 exec。仅将这段 Python 的目标设为写一个字节的 Python 子进程，3.12.16 实得 EPIPE，特意保留读端的对照才是预期 EAGAIN。不是实测控制台堵塞。应在独立监测进程持有读端，子进程先回报目标 errno 和就绪，再对比日志进展及退出；:236–257、346–354 等待过期也写 rc-done，应改读实际结束事件。涉及主机可见事件的部分未运行。[r83_rpcd_defer.sh:53–85](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_rpcd_defer.sh#L53-L85)、113–128 并发段未要求两次结果有效及耗时下界，快速失败也可能通过该项。[r83_rpcd_bytes.sh:17–40](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_rpcd_bytes.sh#L17-L40) 和 r83_ubusd_inner.sh:27–54、79–97 直查字节/线级状态比 CLI 更可靠；与 r83_ubusd_acl.sh:42–59 都要独立检查预期语义、事件数与结束码，不能只比较两侧摘要。

<a name="t46"></a>

**T46 · 中，r83 UCI 与无线。** [tools/r83_uci_findings.sh:39–42](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_uci_findings.sh#L39-L42)、91–95、139–146、177–180、200–206 记录的是整条 Shell 命令状态，后缀打印、循环、自增和管线能掩盖 uci 的退出码；对照 6 个空白字符，仅跑同形 printf 观察字节，012 生成 a[1]，换行在命令替换时丢失。:216–246、256–313 保留原始输出、单独限定 rename 差异值得沿用；但 chroot 非零只警告，没像开头所写比较 /tmp/.uci，且要先隔离挂载空间。每一步独立记录被测状态与字节，用含结尾哨兵的整体字符串创建输入，核所有期望 ID 及三棵树；不在公共报告保留设备配置。[r83_wireless_deadline.sh:65–80](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r83_wireless_deadline.sh#L65-L80)、96–114、121–150 有通道序列、终态和超时上下界，优于单纯对比；但起算时钟从拉起进程而非 handler 注册开始，暂停或校时影响归因，关停轮询的反向命令也不是硬失败。分开单调测量启动、执行与回收，计数并核子进程所有权，关停后仍存活直接判失败。

<a name="t47"></a>

**T47 · 中，r95–99 计量边界。** [tools/r95_ubusd_pilot.sh:23–45](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r95_ubusd_pilot.sh#L23-L45)、[r95_ubusd_recheck.sh:41–83](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r95_ubusd_recheck.sh#L41-L83)、[r97_ubusd_recheck.sh:41–67](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/r97_ubusd_recheck.sh#L41-L67)、r98_query_recheck.sh:41–84 有对象集前后断言，不能代替每次完整响应（tools/benchmark/src/main.rs:1100–1124，只要求看到目标），同有 T4 窗口问题。r97_registration.sh:25–34 和 r97_registration_recheck.sh:25–34 的小签名复核不能取代首轮，r98_registration_watch.sh:25–34 含匹配事件验证，勿与纯注册混排。r99_registration_paired_cpu.sh:26–60 是两个服务同核驻留、同一时刻只有一侧被请求，十组交替 ABBA/BAAB，每段 2,000 预热；优于只比较 r99_registration_cpu.sh 单组，但不是 40 次独立冷启动。按四段一组做配对差与区间、加同版对照和重启分层、记录温度与实际频率，别把其他核的客户端开销算入服务。r95 的双 profile 脚本和 r96–r98 的三个 memory 脚本是单独探针，不能变成发布 ELF 的 RSS、吞吐或时延结论。将仅命名、迭代、核和场景不同的编排抽入版本化工作负载表，旧哈希原样存档。

<a name="t48"></a>

**T48 · 中，历史子断言。** r97_ubusd_method_acl.sh 与 r98_ubusd_events.sh 的部分否定检查没有显式失败分支。BusyBox 主机 ash 单测常量 `set -eu; ! true; echo advanced` 仍前进并退出 0。字节比较等其他断言仍有效，不能说整组必然误通过。逐项用明确的正反期望、生产者状态与行数限定；用合成判定结果查每一项失败是否都阻断完成标记。没有运行实服务或访问控制探针。

<a name="t49"></a>

**T49 · 中，历史设备批次。** [tools/run_v023_device_ab.sh:29–63](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/run_v023_device_ab.sh#L29-L63)、85–106、109–127 有进程出生代际、隔离、启动身份与 netifd 共同起跑；但两个完成标记的组合仍有隐式 Shell 退出问题（R25），watchdog 只做一种信号，不能证明所有工作都在 600 秒内被回收。fw4 前六次为校准，余八次为 ABBA/BAAB，不能把 14 次当成独立正式样本。让每轮目录成对完成、隔离身份与总状态均为显式必要条件，超限独立判废，单列失联和未完整回收，不以健康端余下样本补齐。

<a name="t50"></a>

**T50 · 低至中，测试辅助程序。** [tools/testsrc/asuser.c:9–16](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/testsrc/asuser.c#L9-L16) 应由外部见证确认实际运行身份；busprobe.c 是历史特制探针，保持离线封存，将传输是否完整和业务结论分列。[netifd_socket_probe.c:28–59](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/testsrc/netifd_socket_probe.c#L28-L59)、71–100 可用 pidfd 绑定主体，但枚举时描述符可变化，部分行不是原子快照；查目录结束错误与时间边界，套接字选项不等于已占内核内存。[r92_iwinfo_flags.c:13–39](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/testsrc/r92_iwinfo_flags.c#L13-L39) 是历史头文件的预置对照，非当前库运行证据。r95_guard.c:29–56 在等待返回到清除标识之间的异步信号与归属仍应序列化，保留父进程生存核对。tools/ubus_depth_check.c:8–19 不自行核结果内容或分配完整性。五份普通辅助程序（不含 busprobe）以主机 cc、项目匹配的上游头路径、-Wall -Wextra -Werror -fsyntax-only 通过；不等于用目标补丁头交叉链接、执行或验证这些条件。

<a name="t51"></a>

**T51 · 历史方案不是当前实现。** 逐读 docs/reviews/r95–r114 的 25 个 .patch（5,141 行）。如 r105–r108 是可轮换备用缓冲、阈值、特化和内联变体；[r110a-decision.json:1–8](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/r110a-decision.json#L1-L8) 已拒绝当轮共享栈方案，[r114-results-summary.json:1–39](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/r114-results-summary.json#L1-L39) 的局部借入改进也没有过 C 目标。现有 [components/ubusd/src/main.rs:107](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/components/ubusd/src/main.rs#L107)、client.rs:385–539 是 4 KiB 共享栈、预读、短帧借用、长帧自持和不完整尾重建的组合，并非 r113 的严格前缀方案；obj.rs:18–83、201–210 是共享路径与持有 Vec 的方法，不是 r97 试验的 Box 组合。server.rs:194–275、625–710、1215–1407、2443–2457 保留定长栈回复、有序借用范围、16 KiB 预估、事件懒编码和代次回卷处理。不要重新把已实施项算成新收益，也不可用一个被否决的旧组合否决另一种所有权设计。后续只在固定其余变项、重过 UB1–5 契约后比较 CPU、映像、常驻和背压。

<a name="t52"></a>

**T52 · 中，确认历史四客户端的统计含义。** 独立校验 r127-ubusd-matrix-plan.json 摘要及同目录 [r127-ubusd-matrix-results.json:18–139](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/reviews/r127-ubusd-matrix-results.json#L18-L139)、141–5262 的 16 窗 × 10 通道。按每四窗 C/R/R/C 计算两候选窗均值除以两对照窗均值减一，再取四组中位；40 个均值差与 10 个中位值无偏差。80 个四客户端行的四种时间字段全部匹配**各客户端该字段的中位数**，不是合池 mean 或 p99。例如 lookup_c4 的均值指标是 −10.34%，若四客户端等权算术平均后再同法配对则为 −12.12%；全列 128 对象四客户端原口径 −59.58%，不是现版本全项目加速。另按同法看 invoke_c4 的客户端 p99 中位数，最后一组反而 +83.98%（:4264–4270、4584–4590、4904–4910、5224–5230），不等于请求总体 p99 或持续回退。:5263–5269 已限制解释。建议冻结聚合函数和权重，额外保留可合并直方图、慢客户端、失败及运行条件；无 A/A 与区间，别从 4 组推断因果。

<a name="t53"></a>

**T53 · 中，旧契约仍有信息，入口却已漂移。** [tests/reference/config-change-dispatch/README.md:7–27](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tests/reference/config-change-dispatch/README.md#L7-L27) 的检查工具已不在固定树内。独立按规范化 token 模型：会话覆盖持久值、含点名查显式元组否则空、只比较旧表，11/11 的新基线及事件相符。c11 表明含点名也可能非空；这不验证真实配置转义、失败原子性或 IPC。tests/reference/httpd/r92-deviations.json 的 22 项有明确处置，是按项差异，不是无条件豁免。在源码、工作流和现有脚本中未查到这些清单的显式路径引用；不排除等价测试或外部执行。建议恢复一份可运行入口，再核 id、期望响应、连接状态及容许变更，过期理由单列，不自动放宽。

<a name="t54"></a>

**T54 · 中，计划 ≠ 现行可执行门。** 对 tools/dnsmasq/ 下 34 份 JSON 核了结构和适用范围。[m5_final_families.draft.json:1–16](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/m5_final_families.draft.json#L1-L16)、5417–5425 自述 not-executed；逐步解析 44 族 68 步，39 个清单内部 ID 均唯一，直接通过参数引用的八份场景共 323 个 ID 连顺序也一致。但每一步都依赖当前树缺失的 Python 文件，共 34 个不同文件，[docs/dnsmasq/M5_FINAL_VALIDATION.md:6–20](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/docs/dnsmasq/M5_FINAL_VALIDATION.md#L6-L20)、48–57 的总入口也不在。不能因此抹掉历史提交的执行，也不能用完整计划给当前 ELF 签字。给每个保留族建旧提交、替代入口、断言差异和最后通过的产物哈希索引，CI 至少静态查引用闭合。[m6b_perf_guard.final.json:1–8](https://github.com/WenliangCao/owrt-rs/blob/0779ba252728b38761843698ed1c226c7aa588bb/tools/dnsmasq/m6b_perf_guard.final.json#L1-L8)、13–110 的 SHA 与 docs/dnsmasq/M6B_REPORT.md:330–336 一致；五轮 max 加余量再进位可重得 0 → 10 ms、4,880 → 6,144 KiB，UDP 1 ms 是固定门。它是历史 889fe4f5 上的低成本保护线，不是 v0.4.1 的统计或实机结论。

<a name="ledger"></a>

## 7. 逐文件覆盖清单

固定快照 `0779ba252728b38761843698ed1c226c7aa588bb`。以下每项第一行是 ID、Git 路径、行数、实际全文阅读状态、规则组（仅 Rust）与该文件的审查结论、边界或保留理由；下一行是完整文件的 SHA-256。行数按原始内容计，含注释与空行。**全读**指从第一行到末行，分段长文件也算一次；不是覆盖率工具的行覆盖，不能据此声称没有遗漏或通过全部规则。模块名旁的数字指正文；“测试覆盖/断言”指文件中的实际代码，不代表本次运行。历史代码按原路径区分，`include!` 的调用者和被引文件也各自登记，不能再加成相互独立的实现。

- **A**：473 份 `.rs`，251,645 行，含独立工具、测试、示例、模糊测试目标、构建入口和文档内程序。规则 ID 据 docs/RUST_GUIDELINES.md:28–95、128–146 映射如下。通用底线适用于所有文件；附加字母标出重点复查维度，不是用关键词推断是否违规。
- **E**：错误、职责和静态约束，`M-PANIC-IS-STOP`、`M-PANIC-ON-BUG`、`M-SIMPLE-ABSTRACTIONS`、`M-STATIC-VERIFICATION`。**U**：平台边界与调用前提，`M-UNSOUND`、`M-UNSAFE`、`M-UNSAFE-IMPLIES-UB`、`M-FFI-TRANSLATES`；含明确禁止 unsafe 的边界和构建胶水，不等于使用了 unsafe。
- **V**：验证和可替换性，`M-TAUTOLOGICAL-TESTS`、`M-MOCKABLE-SYSCALLS`、`M-INTEGRATION-TESTS`、`M-TEST-UTIL`。**M**：数据与时序成本，`M-HOTPATH`、`M-MEM-REUSE`、`M-INITIAL-CAPACITY`、`M-THROUGHPUT`。**I**：接口与类型，`M-RUST-SHAPED`、`M-STRONG-TYPES`、`M-CANONICAL-DOCS`、`M-MODULE-DOCS`。保留现有包边界、目标、分配器与兼容错误类型的理由见 R19 和硬件分析；仅在能重新验证配方、外部调用者和目标指标后重开，不提倡批量改名。
- **S**：其余 375 份程序、脚本、补丁、配方、依赖锁、测试种子以及直接相关的非 JSON 输入，45,322 行。合计 **848 份 / 296,967 行**。集合与其余 2,627 份文件互斥。后者是 1,511 JSON、1,095 Markdown、10 TXT、1 LOG、5 SVG、2 PNG 和 3 PDF；按树清点，JSON 全部解析，Markdown 链接做辅助扫描，相关合同、决策、清单、配置和证据按正文另核。历史叙述、原始结果和图表未逐行逐幅复审，不冒充程序全读。外部八个冻结训练源码另见 R35，不重复计入。仓库外其余依赖、生成/二进制物、完整系统/固件的验证边界见第 1、6 节。

**清单核对。** 在固定提交用 `git ls-files -z` 取原始路径顺序。从中排除以 `.md .txt .json .log .svg .pdf .png` 之一结尾的路径，但保留 `packaging/image/packages-` 开头的包选择文件。对余下每个文件，以 UTF-8 拼成一行：原路径、制表符、十进制行数、制表符、文件原始字节的 SHA-256（64 个小写十六进制字符）、换行。行数是 LF 的个数，非空且末尾无 LF 时再加一。下列两组按同一路径顺序重排所得 848 行的 SHA-256 为 `1ecd22afab399ad759562cc6954906453eb27ed634695ceee5e92aab0f7f2486`，和直接从检出树重算的一致。该校验只证明清单、长度和版本身份，不是内容正确性的自动证明。

<details>
<summary>A000–A028 / dnsmasq · 测试入口、平台与独立驱动（29 文件，2,201 行）</summary>

```text
A000 components/dnsmasq/fuzz/fuzz_targets/config_line.rs · 19 行全读 · EV · 只读：配置词法与 apply 边界 D56
     28cc1df6f9a614364773772a9ce4f18ea6d2004ae2ae8219364f23116dd05aaf
A001 components/dnsmasq/fuzz/fuzz_targets/dhcp_packet.rs · 15 行全读 · EVM · 只读：DHCP 元数据访问边界 D56
     e5a69ff7db71fa2d569344da6a470ad8519cc308910ec72d8cd5ef5b8f1c235e
A002 components/dnsmasq/fuzz/fuzz_targets/dns_local_answer.rs · 111 行全读 · EVM · 只读：多配置本地回复有限覆盖 D56
     6561a6cbf941441f5b167e07c397b6c56c04b47b409ff3dfa7225647b1ed9077
A003 components/dnsmasq/fuzz/fuzz_targets/dns_wire.rs · 9 行全读 · EV · 只读：Wire 和 OPT 入口 D56
     f9f32da9a17b01f964b7782bf0802de9f11eded82e55cd7e808b0fe6e94d261d
A004 components/dnsmasq/fuzz/fuzz_targets/tftp_packet.rs · 31 行全读 · EVM · 只读：TFTP 纯状态入口 D56
     1ad412411a7cf7151ff2f582c5983878eacae376bdfe68eb8d70bb9f4953c056
A005 components/dnsmasq/platform/entry.rs · 19 行全读 · EUI · 生产与独立测试注册链 D55
     0999b52ec1b3044e957af996d128b17a2dcd007d34ff65f6df5e9addf8002394
A006 components/dnsmasq/platform/register.rs · 28 行全读 · EU · 固定 worker 初始化 D55
     57c70a80adcd40d8c8065e3aa283444a37d775dd83c479c6fb2641a2bd1fb701
A007 components/dnsmasq/platform/src/datagram.rs · 103 行全读 · EUVMI · LP64 sendmsg/recvmsg 与长度裁剪 D55
     092b673743cb96fddd27a0cf80be8245fc559c2a42e327b1a22ae505d3b91099
A008 components/dnsmasq/platform/src/interfaces.rs · 245 行全读 · EUVI · ifreq、接口名、getifaddrs 所有权 D40–41
     5eefb4f1a1c86f078af3ed2e5764226ee312777594f999fe46d6cd829c9c37a3
A009 components/dnsmasq/platform/src/lib.rs · 107 行全读 · EUVMI · FFI 布局、条件编译范围 D55
     aa6cd3db9a0a15e8db47a50c4dc8f86a33b43794c190186c639eacf1a08d43e5
A010 components/dnsmasq/platform/src/libc_format.rs · 132 行全读 · EUMI · 原 libc 的 errno、时间、地址输出 D47、D52
     cd20917676c27c86786370ff3608c87b650f2aa20ed37e49e663d2a934b51b97
A011 components/dnsmasq/platform/src/limits.rs · 17 行全读 · EUI · sysconf 的有符号上限与 DNS socket 池
     a5b33fc9cb63efc49ae96d76cb9a9eb702acfe47d5c88b90d628e0381bbbf774
A012 components/dnsmasq/platform/src/poll.rs · 80 行全读 · EUVMI · poll 快照、EINTR 处理 D54
     c102c4935916986e48629cde858643f9bc3e11beb123955dc35b7c8a72dd7041
A013 components/dnsmasq/platform/src/process.rs · 225 行全读 · EUMI · 凭据、用户组查找、后台父退出 D46
     fe8312b165cfbf8a3c8699a5cc8cb8a147d7393896ad4f36669ca941db564507
A014 components/dnsmasq/platform/src/process_fork.rs · 341 行全读 · EUVMI · 单线程前提、屏蔽信号、worker 终止 D34、D55
     385f21298562e528e608e865cf165cf20a4672c0ecde990273b9f43a4d63db4f
A015 components/dnsmasq/platform/src/resolver.rs · 108 行全读 · EUMI · libc 地址顺序保留、链表释放
     8f07c6534396a3a0efdb5ff49fc843bc41774b521979150c9b75a45c8a0c9324
A016 components/dnsmasq/platform/src/signals.rs · 152 行全读 · EUMI · 原子计数和唤醒约束 D54
     2f5b96af52a44986249b1e95dad3a189f3ebc98656977fc8a5f12ab24194feda
A017 components/dnsmasq/platform/src/socket_options.rs · 123 行全读 · EUMI · 设备、路由、pktinfo 选项 D42
     8d8a60ea8ca9d3a5aaa2b5b168c2c1759d5bca5fae2ce490085b4a612ae45240
A018 components/dnsmasq/platform/src/startup_relro.rs · 107 行全读 · EUI · 静态 PIE 的布局和启动检查 D55
     e76be627718748e13d2621ceb0ccc1de7fa5dcc9380f182395e468f6ab363289
A019 components/dnsmasq/platform/tests/panic_hook.rs · 79 行全读 · EUVM · 父 hook 保留与测试态 panic D55
     c4a9df5e4da56021f7e7c29149a5692e90f390bbdb674de98df83ada1049525b
A020 components/dnsmasq/platform/tests/process_forks.rs · 16 行全读 · EUV · 单线程专用测试入口 D53、D55
     218ece20468bf59150db7657983a344a91233dcecc2ed8dcabdd2ef392ba786f
A021 components/dnsmasq/platform/tests/process_owner.rs · 13 行全读 · EUV · 复用主 owner 的独立测试 D53
     97432416829f17216fd4208e9a91fb58c5b1c8cb0e60b6dc578a75ece4d98a76
A022 components/dnsmasq/src/bin/dhcp_event_order_probe.rs · 7 行全读 · EV · 事件顺序 include! 外壳 D56
     4d26c4837353910a0cf9b4b49ec9cfa4c17a16e7e7f78bb21ecffd0bc3320e4a
A023 components/dnsmasq/src/bin/dhcp_events_probe.rs · 7 行全读 · EV · 事件生产 include! 外壳 D56
     9fb950f0cda0c885c9bb28334e17bb0ab350d93dccef14d24e9067f41b83374a
A024 components/dnsmasq/src/bin/dhcp_message_metrics_probe.rs · 2 行全读 · EV · 消息计数 include! 外壳 D56
     1f343f2362da7f11d72d88ed1ac966c9c83f399ce7550b3eab0f1ccf4bc1f969
A025 components/dnsmasq/src/bin/dhcp_reply_probe.rs · 98 行全读 · EVM · 回复编码夹具、输入严格性与输出开销 D56
     98dcc9408815f2ab627574dd7c9f273ab6e035b6c46288705f18fadff0133f2c
A026 components/dnsmasq/src/bin/lease_names_probe.rs · 2 行全读 · EV · 租约名 include! 外壳 D56
     f9390b3fe82b2084e895db9e1ba5593b1e405f57a42666242d483a34324e0283
A027 components/dnsmasq/src/bin/local_answer_probe.rs · 3 行全读 · EV · 本地回答 include! 外壳 D56
     d19c50dfa413727847313673ec2531479060b654ee884af58a3d38e736b947b4
A028 components/dnsmasq/src/bin/udp_query_probe.rs · 2 行全读 · EV · UDP 查询 include! 外壳 D56
     1cd1bbe1a215baa09c9219c601cfc07c9dcfd2dd86c52a60d4a97b224b00697b
```

</details>

<details>
<summary>A029–A059 / dnsmasq · 配置（31 文件，11,599 行）</summary>

```text
A029 components/dnsmasq/src/config/auth.rs · 97 行全读 · EMI · 权威主机名与接口拆分对照 C，D57
     8405ff39ffb305cdedbd08f1ae463be56d3321e5c9a106ea4e764a27fb90bfcb
A030 components/dnsmasq/src/config/dhcp.rs · 1146 行全读 · EVMI · 范围、租期、boot 及筛选次序 D57–59
     6c55ccb39c1c4d956917d841cdfa6e720b89144db24948107d8b4a1bcd89355e
A031 components/dnsmasq/src/config/dhcp_device.rs · 116 行全读 · EVI · 设备匹配对照 dhcp-common.c:558–595 双族/实体
     573d0dd2d5c23b487329c715c110fee7d5203d56bdf58cffc3ae8378158230fe
A032 components/dnsmasq/src/config/dhcp_host.rs · 263 行全读 · EVMI · 主机选择器与重复检查 D58–59
     e5ba5431a13affbb48e682e3440b1035437982b4883560b674a0252194a79536
A033 components/dnsmasq/src/config/dhcp_host_files.rs · 463 行全读 · EVMI · 文件轮换排序与状态门控 D58–59
     6c8c0fff79d258daaededa0ec949a54b57a487e1434ae26e9f59238e3b3bdfa0
A034 components/dnsmasq/src/config/dhcp_network.rs · 318 行全读 · EVMI · 共享网络与代理的值层级 D57
     3754e4d2951e632d097a68e77ebfaef9fa9f581b9c6adb5da3c72ede31b5d0cb
A035 components/dnsmasq/src/config/dhcp_options.rs · 953 行全读 · EUVMI · 编码、企业类和过滤优先级 D60–62
     3db989f55496d2ae1272145d4c509aba1179a138db9eb7003347168cb6af6c45
A036 components/dnsmasq/src/config/dhcp_pxe.rs · 263 行全读 · EVMI · PXE 保声明顺序、分配 ID，空值/过长显式拒绝
     c1cfa6d0d45269b53723fedffcecdc1e9883e4d15d29ccf49f93dcfbedbde67b
A037 components/dnsmasq/src/config/dhcp_relay.rs · 186 行全读 · EVMI · 普通/分离中继、端口默认和回绕，对照 option.c:4644–4658、4731–4807
     38891c5d050a72acc9d5e8f5b982d6703e11ac26eb3c81a767f27890fdd34368
A038 components/dnsmasq/src/config/dhcp_tags.rs · 392 行全读 · EVMI · 标签脚本顺序和分类归一 D63
     7fb2ecec21a58b15e4fa1d879cf8b74b2ce8d41b67510824660c16225499c3a4
A039 components/dnsmasq/src/config/dns.rs · 1407 行全读 · EUVMI · 域规则与端点展开 D64–65，忽略差分仅比接受
     8553d97f3b1af15f2998e8c9027db24e457f8e5746a0bc771539520da30d23a7
A040 components/dnsmasq/src/config/dns_endpoints.rs · 196 行全读 · EVMI · 多域、同族、部分成功 D65
     4eb046cbfd1465eddd1676d173960896fff8a886f602bbbda9e5c0930fd81902
A041 components/dnsmasq/src/config/dns_lookup.rs · 265 行全读 · EVMI · 子进程状态与末段解码预算 D65
     c53071240c420416b60dba891b3328e4ffd9238500d19c23c5697ac6e492fbe7
A042 components/dnsmasq/src/config/dns_lookup_process_tests.rs · 70 行全读 · EVM · 大结果测试只断言读字节 D65
     01204f9853f61841d498ff107ea2b909588aaaa9798e440ad49e39b5c436eada
A043 components/dnsmasq/src/config/domains.rs · 220 行全读 · EUVMI · 前缀与接口匹配 D64，search 首 token/部分读取
     b2ac6d23cc25276dfbdbffde188bd2290ca64b68dcf16d09e55d19c4db4a8a9b
A044 components/dnsmasq/src/config/dump.rs · 128 行全读 · EVI · 转义与 LP64 base-zero 掩码对照 option.c:2374–2380
     dc6cd827fd0d3a958f4b9e6655a68edd3ebca3c7eadcb6b608384fcef8eed081
A045 components/dnsmasq/src/config/edns.rs · 236 行全读 · EVMI · EDNS 累加/位置和掩码窄化，注意超范围不是协议要求
     5e9708c5f6d3f7bfb371be2200388e9133bec5f65858d4bf5ea58eef24f5bda3
A046 components/dnsmasq/src/config/ethers.rs · 583 行全读 · EVMI · 动态 ethers 合并、诊断和表复制 D66–67
     522908bfe7d9c1c48bb1813db00c62ec6136d0e5acae1507d5d15d6f010e519e
A047 components/dnsmasq/src/config/interface_records.rs · 141 行全读 · EVMI · 接口顺序、原型优先与忽略尾字段，对照 option.c:4906–4969
     a983ea953d7bf22490f50acc5a8e362d6f93c9f63ecbaf5b6b2759e293a71bd9
A048 components/dnsmasq/src/config/loader.rs · 899 行全读 · EVMI · 包含关系、加载错误、帮助和重复派发 D68–69
     817bfefbb3ca901052c3631d7ae6d58f9894e90c2458492c0510dd21674ee4ea
A049 components/dnsmasq/src/config/logging.rs · 204 行全读 · EVI · 设施与引号 D68，签名环绕有测试
     6503db9d5925761df96b956dab6672bcdb39bf232f11c986970468bb26ff981d
A050 components/dnsmasq/src/config/mod.rs · 513 行全读 · EVMI · 字节词法和来源约束 D69–70
     9325772941cadd9b50f07a728ab6fb138ca40f261e38d840e91b3c572c8e98d8
A051 components/dnsmasq/src/config/options.rs · 202 行全读 · EMI · 生成表195条核验 D70，非运行覆盖
     40cb983503eede7840b8125414798a56cae81614a930c4e041a575ecd668cdfb
A052 components/dnsmasq/src/config/records.rs · 764 行全读 · EVMI · CNAME TTL 和索引复用、邮件全序 D71–73
     7d1fdd3db3f31645301c033d1f2f1ee311fe00a99d059633964cd54c8a19b141
A053 components/dnsmasq/src/config/rrtypes.rs · 128 行全读 · EM · 独立核表97/97，D73
     4beb7498145eac6aec139185574c171275b74a74149182956b08323d2f7f6cdd
A054 components/dnsmasq/src/config/scalar.rs · 345 行全读 · EVMI · 默认值、范围和有符号策略 D71
     6b2aa5f389f6558893b12e8bf3717c10d3ea28b71ce33cac06978ddccb4dc60a
A055 components/dnsmasq/src/config/script_arp.rs · 20 行全读 · EI · 无参 ARP 位，外层先验参数
     ac01a84b32de86dd7136d7c08612d6419bb484a140beb573d740b7c19ad08c30
A056 components/dnsmasq/src/config/state_probe.rs · 150 行全读 · EVM · 历史独立驱动链接边界 D73
     50eb02410e62b96bd0d5ba193a6fbe1165a09d1e767fdc3e1993efe57390d832
A057 components/dnsmasq/src/config/synth_domain.rs · 376 行全读 · EVMI · 合成域范围与带点前缀 D74
     4aa266efac8f74d413f7110fa952acab680cc993ed01704beea0190c2bb328e0
A058 components/dnsmasq/src/config/tftp.rs · 515 行全读 · EVMI · 根优先级、掩码与预算 D75、D49
     1552ca002df7aa3c313c79e863e01f9deb3540f5b8fb1816d714dc63b0de078a
A059 components/dnsmasq/src/config/ubus.rs · 40 行全读 · EMI · 默认名/缺席/空名的激活语义 D75
     36f3878accd923989f9f1b0c76bc8edf7f43e21c2b9ad2fc1a95fb9319d6f038
```

</details>

<details>
<summary>A060–A082 / dnsmasq · DHCPv4（23 文件，21,798 行）</summary>

```text
A060 components/dnsmasq/src/dhcp/allocation.rs · 304 行全读 · EVMI · D77–78 双遍、冲突 epoch 和有序位图
     705360c84b87531c52859608d45220689cd5fb9d7463c7a5ee8042d9baa6225a
A061 components/dnsmasq/src/dhcp/context.rs · 514 行全读 · EVMI · D77、D80 掩码、优先次地址、广播和范围索引
     0c47e67c969750e3a886b40f3728e2537e4263209dce5f9915b1399dd979cea7
A062 components/dnsmasq/src/dhcp/daemon.rs · 4697 行全读 · EVMI · D66–67、D76–80 准入/过期/选名、脚本、数据代、PXE 与租约查询
     374adfc2df7e88e2ad8566db9c94169c3378bcbbd2abe2fcd547fa2a2de1c481
A063 components/dnsmasq/src/dhcp/files_runtime.rs · 878 行全读 · EVMI · D59、D67、D81 主机/选项代与 FIFO
     d7ca6b86f10b61b0f7312baee5bcb9e34dcb40bb717f328574a608ae54d7ce70
A064 components/dnsmasq/src/dhcp/filewatch.rs · 252 行全读 · EVMI · D81 inode 寿命、追加不撤销、监听丢失
     e88efb2d48597c59609fcfa8019a88cbcf00ec70e25b63784a1709d03f37d42a
A065 components/dnsmasq/src/dhcp/interface_admission.rs · 245 行全读 · EVM · 按 network.c:112–154、dhcp.c:343–363、541–552 对照主次地址及排除顺序
     3f993ae940a388c51ba1604f9e4e87f485fca3571dfa8b95fceb135397a59a0c
A066 components/dnsmasq/src/dhcp/lease.rs · 1676 行全读 · EVMI · D76、D80、D82–85 身份、到期、FQDN、脚本排序与重写索引
     2b4cd3877605fc4cd4ff7f6d725ed9f4cd2bde970be71c669fa5e23d8d754c71
A067 components/dnsmasq/src/dhcp/lease_file.rs · 498 行全读 · EVMI · D84–85 scanf 宽度、恢复与警告流/扩展行索引
     d55bcfd324b33baa9c3b3afbee3ab17c9e5ffb78cdfc8deeec9a34ab22d94452
A068 components/dnsmasq/src/dhcp/lease_query.rs · 750 行全读 · EVMI · D90 查询、扩展时间、分区序列化
     3f326dbfde5aff61aab012014f9a35f9efe8689f185e771d0f4453fa082e203d
A069 components/dnsmasq/src/dhcp/logging.rs · 395 行全读 · EVMI · D89 日志、格式与静默门
     ca43bca5a60eb6fae9610190f14dec290537bdad9346dd902c014236ef16d290
A070 components/dnsmasq/src/dhcp/message_counters.rs · 42 行全读 · EMI · D89 累积计数与定义漂移
     e8a0beab47e9a42d028d17802a68cb45081c98a90710f526da7c2250fea8af01
A071 components/dnsmasq/src/dhcp/mod.rs · 41 行全读 · EMI · Linux/64 与可移植模块分界
     f356460e5f194ce789d27e6ebbaee2852a06f7fe299609b6117347478e1c600b
A072 components/dnsmasq/src/dhcp/packet.rs · 860 行全读 · EVMI · D89 BOOTP 与 DHCP 借用 TLV、字段重复扫描
     d759abf3a1f0591af75c270ff37c91f3a998fceb58b2b3694b467cf08a180b3f
A073 components/dnsmasq/src/dhcp/persistence.rs · 480 行全读 · EVMI · D85 inode/刷写失败与定时重试、同步 DNS 发布
     1b4d0a0e4a2766af1645fa84015aec15f56a77d01f4d3755d4939fdce55ff33a
A074 components/dnsmasq/src/dhcp/probe.rs · 604 行全读 · EVMI · D88 六槽、ICMP、退避与等待
     f4bf28dc9f2c72541ba8e41c6147a19b71eecbb74cd18df717ef4a88dd7d5fe3
A075 components/dnsmasq/src/dhcp/pxe.rs · 710 行全读 · EVMI · 对照 rfc2131.c:877–1055、2394–2557 的菜单、UEFI 例外、boot-item
     d53ea0708f676942876a25f4e4d64ec33056b73c63caf1f239233a5632a487d8
A076 components/dnsmasq/src/dhcp/relay.rs · 758 行全读 · EVMI · D40、D86–87 双上游、接口和转发状态
     c47c2a50b5a1f6c9012ead77392e1e32106c6a1c2374284391e0b1df08854fba
A077 components/dnsmasq/src/dhcp/reply.rs · 1491 行全读 · EVMI · 游标写、overload、boot、NAK、T1/2：D94–95
     94409e0b39b121340b0fffb5cb84100cdcc1298629b48ccd63e33f144165feb2
A078 components/dnsmasq/src/dhcp/reply_delay.rs · 73 行全读 · EVMI · D88 整秒与空闲预算
     85d53a4540b9301ccf663b9dda9fadedfc2175dda1b3e547cd81c7160442175a
A079 components/dnsmasq/src/dhcp/request.rs · 191 行全读 · EVMI · D87 请求三态、租期截断和硬件 ID
     c414cc72cdc60955de2ced43ee54fae515d9e5afbdf8303fecaf5256bc37651f
A080 components/dnsmasq/src/dhcp/runtime.rs · 3554 行全读 · EVMI · 决策→提交→写包→ARP/发；D82、87、91–96
     0bed1af6346ef3dfa502a0d2b52ddc69a8f54eb31e8736fdf6c0ff1ffb73b6c8
A081 components/dnsmasq/src/dhcp/service.rs · 1454 行全读 · EVMI · 双监听、绑定、待发队列与调度：D92–93、96
     5b5eaf42e172ad98115d7f96ca7158aa39361664ce974d729ff0a09c6153b0b3
A082 components/dnsmasq/src/dhcp/state.rs · 1331 行全读 · EVMI · D76–79 各消息、rapid、NAK、回调及交接。重放需连同外层
     b0b9547c6bff050d3c21c64ce789d25ea5f97ea786349312b44dbe8b664fbf2b
```

</details>

<details>
<summary>A083–A135 / dnsmasq · DNS（53 文件，42,519 行）</summary>

```text
A083 components/dnsmasq/src/dns/cache.rs · 1788 行全读 · EVMI · D10–12：COW 块、LRU、代际 id、发布与转移；核对 C 扫描与配额
     9c28f28cb1075e30b9df5c70ee131b6de3486f74dcaefd304a4a76a68f968989
A084 components/dnsmasq/src/dns/cache_engine.rs · 3229 行全读 · EVMI · D11–14：缓存原地快路/通路、提取及 SOA、CNAME、EDNS、PTR
     7193062e3b85fb8361ba75db44457a95dd22295a173cb45b4ac4a11c1e34e1af
A085 components/dnsmasq/src/dns/cache_name_index.rs · 175 行全读 · EVM · D12：共享 many 的变更隔离，轮转成本可降
     d35df651a11ceffac933336ef5927f85800ab21d27b45c490f85efacba181249
A086 components/dnsmasq/src/dns/cache_plain_udp_tests.rs · 868 行全读 · EVM · 比较快慢路径字节、淘汰轨迹及回退无副作用；未覆盖预取真实发送
     b883281e9310f9c92ac97b3ea5448848932fd614c735ac95e04a99c208f142ce
A087 components/dnsmasq/src/dns/cache_reply.rs · 135 行全读 · EMI · 正记录、CNAME、负 SOA 分写；泛型检索后二次过滤
     f77a58ce7ad27e43ff71ac59f3c2d2f156c19f1810b4250cb5553c087ce5e94d
A088 components/dnsmasq/src/dns/cache_reply_tests.rs · 179 行全读 · EVM · TTL、过期、写满时保留完整 RR；上层再清空
     37f27bf522c6c05024b02d75f0816d9e3342d8795f4644ac6789c443b934d311
A089 components/dnsmasq/src/dns/cache_tests.rs · 1831 行全读 · EVM · 快照、引用代际、TTL、双栈 hint、压力强制扫描对照；无跨名同 C 桶配额对照
     36ea80fcfd4d4655443c7a893e536031d5e379b01ab6c1751fc26bdf4b66a14b
A090 components/dnsmasq/src/dns/cache_transfer_tests.rs · 365 行全读 · EVM · 已读含 #[ignore] 独立 C 驱动，转移动作和空提交/中止有分测
     79051d1ca2612695c596fddbac1ae65063373b03b514d9ef819832b1acae9d48
A091 components/dnsmasq/src/dns/daemon.rs · 3589 行全读 · EVMI · D1/3/7–10：先过滤，回包共用阶段与逐收件人阶段，缓存及回环测试
     b921d2f697f87fb63d4a7b8e86e34863baba3172c606fd907fb9d2f04b02736c
A092 components/dnsmasq/src/dns/daemon_cache_tests.rs · 1785 行全读 · EVM · D15：已测动态别名末端过期但未交叉过滤；含独立 C 忽略用例
     894450ddf7b5f2159bd013a5e93f81ef26a72d4542d034e43e9516241019ab88
A093 components/dnsmasq/src/dns/daemon_dump.rs · 343 行全读 · EVMI · SIGUSR1 分组汇总、scope、来源、记录格式；输出顺序不承诺哈希一致
     08f19a944d4a640fb1e614d2ad3f55373e3279596b92a409629cc681edecb569
A094 components/dnsmasq/src/dns/daemon_lease_cache_tests.rs · 168 行全读 · EVM · 忽略的冻结时钟租约发布驱动，辅助查询不同于生产 owner
     ef727982c1c997760067ddc41b2dc01e11aeea2f53a386c5aab3196ea9a58f1b
A095 components/dnsmasq/src/dns/daemon_policy_tests.rs · 307 行全读 · EVM · 当前主机表、合并收件人、拒绝及计数；混合上限实际分发待补
     8b0f6daafc2976cdc9666de4f7fb01c091c95812a361179798b654c3f44d1c77
A096 components/dnsmasq/src/dns/daemon_poll_tests.rs · 402 行全读 · EVM · 真实回环 fast-retry 与受控完成/失败交错、doctor 先于提交
     de3e3c7dc34f2ced4265e0e1aac56bc249bff965a7fae0a0c57ad8fef53aa61f
A097 components/dnsmasq/src/dns/daemon_route_resend_tests.rs · 203 行全读 · EVM · 重发 scratch 和在途事务分离，检查 cached 与 deferred
     8cbdd7c0957cad2765927bfb9c2b7ff2380051dd428093472caeb2fdfe8a1bad
A098 components/dnsmasq/src/dns/daemon_stale_tests.rs · 141 行全读 · EVM · D15：忽略驱动排除过滤；max-ttl 范围注释已旧
     c3c772459ea70b40ad2b7357b1dfa8cc0278d018128f5be16ffcdb34aff851d8
A099 components/dnsmasq/src/dns/doctor.rs · 270 行全读 · EVMI · 通知后改写，Answer→Additional；保留更严格边界及前序效果
     19a85b10556766b0881b853a51c08fefc12057c7e2c77648713288da8350b8b4
A100 components/dnsmasq/src/dns/edns_policy.rs · 627 行全读 · EVMI · 选项顺序、撤换、非末 OPT、签名保护；ECS 重设缓存资格与 C 一致
     dbc099b1b084cd021e097baec22ce5172466ac940179af448419fe3c1a7487ea
A101 components/dnsmasq/src/dns/files.rs · 468 行全读 · EVMI · 解析 resolv、来源槽复用，按域线性查找/移除
     55ffe6d6f93f2471335283ab3844a0aebd05aea435afd72957a7dc90d8eb15df
A102 components/dnsmasq/src/dns/files_process_tests.rs · 64 行全读 · EVM · 进程门：多行展开、部分错误、反向来源
     3ddc953c9d7fb0f65a154924d8ca23300b0a7f127651335b8cd8378227fc4266
A103 components/dnsmasq/src/dns/files_runtime.rs · 1138 行全读 · EVMI · D16：分片读、初始屏障与发布，等待时仍订阅
     39fee8253552c6b6143322e750861ae45ae080f108c48de12e4f2a750fcb0d79
A104 components/dnsmasq/src/dns/filewatch.rs · 554 行全读 · EVMI · D16–17：监视目录/路由与地址分流、事件消耗
     45f3f7858f38f7e61f6b06eb94fcbc088df249b7fce923a864430b6421a2d33c
A105 components/dnsmasq/src/dns/forward.rs · 982 行全读 · EMI · 槽位重用和发送计数保持，完成释放与终结合并需保留两阶段 API
     1f2fd016833eea32b86cab251f7eed40fcbc5ac1d280f16ec46862b9fefff2ea
A106 components/dnsmasq/src/dns/forward_service.rs · 930 行全读 · EVMI · 忽略应答与服务器偏好的顺序见 D1，EDNS key 别退回仅域名
     a660b576c3d5815fb9a87bc0533ebf0601c88076f80c3846b2a80d3a738f825b
A107 components/dnsmasq/src/dns/forward_tests.rs · 621 行全读 · EVM · 覆盖 slot 重用、32 位计时回绕及二次释放约定
     dd4b19e398619f052e8e186ef5a61fc08e976d62845a743cc50588eafed63df1
A108 components/dnsmasq/src/dns/hostsdir.rs · 269 行全读 · EVMI · D17：常驻文件名到 uid、首轮同步遍历与重订阅
     a1e41c5ac7228a97af35a924e34f2b12e1ea9763bc4c18dea85f8728eaa419b6
A109 components/dnsmasq/src/dns/hostsdir_runtime.rs · 280 行全读 · EVMI · D17：分块解析/行边界，低内存时域扩展可能静默丢失
     ff6bf269312e9d9778ecfe0c9abc5bfaa376d076949ce95989f6b7247797e519
A110 components/dnsmasq/src/dns/interface_collect.rs · 369 行全读 · EMI · D22 IPv6→IPv4 两段快照、ENOBUFS、DONE 与发布边界
     60e4ff0fd20cb9c481a672ff5621e82ed6a2185fb7ab616a94d19ded239c1738
A111 components/dnsmasq/src/dns/interface_records.rs · 284 行全读 · EVMI · D22 接口地址去重、逆序、本地化与仅反查
     04a6a18dfa5b503d9465d1ec4012451818f9c5f91bb59217f828a99fe7c58ea3
A112 components/dnsmasq/src/dns/lease_names.rs · 902 行全读 · EVMI · D20 DHCP 发布优先级、代际、保留源与窄化
     cc5dc2226f6b281a9b6ed399b68be808380a0a1f2124ee9a2635cec4904fb902
A113 components/dnsmasq/src/dns/local.rs · 4072 行全读 · EVMI · D18–D21 本地所有权、合成、MX/SRV 附加和别名游标
     5af38511fa57b740a02f28b9394b6f08819d56b5d7b390d22781f2c5efe28731
A114 components/dnsmasq/src/dns/local_negative_tests.rs · 425 行全读 · EVM · D20 正答负 SOA 共存、RD/DO、溢出，缺过期组合
     a0ad32a1bc9d8f69ad98d7681ee6d1ddb1b2dd0eb179323a70ae450af81ab549
A115 components/dnsmasq/src/dns/loop_detect.rs · 172 行全读 · EVMI · D3 探测 UID、文件重载与环路禁用，重建可降阶
     25cb0883b4fdab3ae363880c98e7a6e30a0861de366b6d78d82957285dc40db4
A116 components/dnsmasq/src/dns/mod.rs · 35 行全读 · EMI · 模块可见性、Linux/64 与测试编译条件
     7fae3c006cd4d49f0f277f6371cc4ca15991db84f4c467f5a80897138f68a10e
A117 components/dnsmasq/src/dns/process.rs · 968 行全读 · EVMI · D1/D23 原始 RCODE、doctor、过滤和提交顺序，避免重复解码
     a9271ad0a641b18a6422aab130b93b77f596c4e249fb499a1ab47876296b2912
A118 components/dnsmasq/src/dns/query_policy.rs · 286 行全读 · EVMI · D19/D23 只在域/反查策略需要时查缓存，保留 TCP 游标
     3e8f1bf6a56922279407f68eb214870412f17ad491e65e89279535b35cf76e74
A119 components/dnsmasq/src/dns/reply.rs · 635 行全读 · EVMI · D7/8：独立校验压缩指针后平移，包络/截短重拷贝
     1cc6fe0a3652468cc6d51c097425c7c20552e027e4d54e71b5db4e4d3477cdb4
A120 components/dnsmasq/src/dns/resilience.rs · 751 行全读 · EVMI · UDP/TCP 分表合理，半开租约不覆盖广播或降级
     d4e35f1042471b0960d7db9483a680de9b53a1b278a553af30ab6e1ba058f2de
A121 components/dnsmasq/src/dns/resilience_integration_tests.rs · 888 行全读 · EVM · 有真实回环查询，但计量用例忽略且固定时间门槛受调度干扰
     8f0db9a716ed4155c67fd6e5bada144750a23bc61a9775a26b6af59de15c6234
A122 components/dnsmasq/src/dns/routing.rs · 1057 行全读 · EVMI · 域名优先级覆盖，快照克隆成本依规则数变化
     db032e5c613d3a55dd6cf0282029ebc28eebd7660d5921531fe3000d8e6d52dd
A123 components/dnsmasq/src/dns/service.rs · 1112 行全读 · EVMI · 生产用单帧增量解码，独立阻塞包装器须保留已读帧
     a4d7aa14ed42cc2982b70d91bd013fba3c4306df1e4a0ecc3b5c161e6b9f6b0c
A124 components/dnsmasq/src/dns/source_sockets.rs · 346 行全读 · EVMI · Linux 原子创建 flags，保持接口索引与绑定失败诊断
     5bb2608ab2692448014c971512856a732e6b679be3bbbb8e1d45359c4962b189
A125 components/dnsmasq/src/dns/tcp_connect.rs · 62 行全读 · E · 所有权转移清晰，建立后需独立检查 SO_ERROR
     9e93d3f285fa235e1e6e1b7cbfc4dd6d2092542e87e33f46507ec985af397567
A126 components/dnsmasq/src/dns/tcp_exchange.rs · 292 行全读 · EM · 64 步让出与一次重连明确，单次超时不代表查询总上界
     b3d6a7c98718dce172304df63550724752fdaad76d843816142b243c4cad8a12
A127 components/dnsmasq/src/dns/tcp_service.rs · 1180 行全读 · EVMI · 区分本地与上游答案，sink 在过滤前，启动时可复用请求所有权
     9f759943372dad95db34c247089c44682af52fac2e8fb6887d17306282c8eff7
A128 components/dnsmasq/src/dns/tcp_upstream.rs · 372 行全读 · EMI · 严格顺序保留，排序及成功地址可避免重复查找
     a7e6bcae7a2f47f962e93d29db99f74e2a7866e4b6ca893a5a549e73470018e5
A129 components/dnsmasq/src/dns/tcp_upstream_tests.rs · 409 行全读 · EVM · 真实分片与复用回归应保留，短墙钟时限易受调度干扰
     1608d29968328c4f6e3af738e65a1416243511fe86bdba8b7b8047b26e68deb7
A130 components/dnsmasq/src/dns/udp_query.rs · 248 行全读 · EVMI · 错误应答按 UDP 的 OPT/签名顺序单独实现
     94b75bd399e864021fb13d26c358745f8d8303868fbe3ef2e876457a6eaa532d
A131 components/dnsmasq/src/dns/upstream.rs · 3931 行全读 · EVMI · 固定源生命周期、对冲闹钟、健康计分、重复回收见 D2–D6
     df2d5e35f90f0c8c469feccdd24687d544aa9b538de89dde5a3085cd50607b91
A132 components/dnsmasq/src/dns/upstream_owner_wake_tests.rs · 311 行全读 · EVM · 覆盖零 fd 完成和计时重发，还需缺组时钟推进
     3f5b40ed2e853fb9413834853aebf96bd8a169a1c9c7176dce931d93e2964770
A133 components/dnsmasq/src/dns/upstream_route_resend_tests.rs · 364 行全读 · EVM · 保留仅最近一次成功发送可重放且不计新转发
     22c82e8290873dfe753269cc5a6e14099babaddf0573873bfc316d32c55767d6
A134 components/dnsmasq/src/dns/wire.rs · 914 行全读 · EMI · 跳过与解码有意不同，单一 walk_name 与借用记录合理
     88b88ba2d13690b0bfcc57ec9f09993784a6c8ad56788cdd16686665daec894a
A135 components/dnsmasq/src/dns/wire_tests.rs · 423 行全读 · EVM · 独立字节金样、跨片与复写原子性断言值得保留
     5400ac3aeb6f37c5b9564f8cd43fe0318bf18a323fe0ec895cb29c927869f743
```

</details>

<details>
<summary>A136–A182 / dnsmasq · 主程序、辅助进程、TFTP 与集成（47 文件，33,009 行）</summary>

```text
A136 components/dnsmasq/src/dump.rs · 412 行全读 · EVMI · PCAP 队列、校验和、启动重数与退出尾部 D33
     8343bea2ca070ddade1c29a58fc3da52f33a7366cb39c693228a3656721c5fc3
A137 components/dnsmasq/src/helper.rs · 652 行全读 · EVMI · 回调名、环境顺序与租约快照，重复具体化 D35
     2ecd4002129561ca0498940b902133b09c3d0a395eb7ccf989600724fb24d207
A138 components/dnsmasq/src/helper/packet.rs · 126 行全读 · EVMI · 设备字段、请求选项、标签反序去重与 user class 对照 D35
     50d10ea430daaa10a0fc865c892bb898f13fa4614d90b8eddcfbda752724f02f
A139 components/dnsmasq/src/helper/process.rs · 827 行全读 · EVMI · 单槽命令、输出合流及临时/运行 helper 的终态 D34–36
     b14fe4675235bc1431403cb8287ca084827871d3d80e3af42cfce5c8d4f3102a
A140 components/dnsmasq/src/helper/process_tests.rs · 379 行全读 · EVM · 进程级回压和交接，不足以证明 owner 回收 D34
     9b92dc4da46b3483ba1e858a7479e26992cc922afaac47aad52d4c248f9816ca
A141 components/dnsmasq/src/helper/wire.rs · 417 行全读 · EVM · 双端语义校验、初始化字段及仅 ARP 帧补齐 D35–36
     be985aeed10c230b61cbcb00cd8e320626abe4164cb8762511835f227990adba
A142 components/dnsmasq/src/hosts.rs · 2660 行全读 · EVMI · 真实父域先后次序、加载前缀复制、分代 COW 与多 PTR 轮转 D37–39
     c1bb07c1dae8af38126a7eeb19ae150bbba86dd86de3cd96745bf581a9298483
A143 components/dnsmasq/src/interfaces.rs · 196 行全读 · EVMI · 接口标识/主地址、别名、DAD 与旧快照来源 D40/41
     68119ead054169c20de50fdce975fb5269c35eb6ff5de4c1afbad3b74b485f1e
A144 components/dnsmasq/src/interfaces_broadcast.rs · 197 行全读 · EVM · 只取显式广播，relay 阻塞源 D40
     1277b1f39d16cfc0944e56773b17b256a9fb45c826e71ab002603eb1947390f7
A145 components/dnsmasq/src/interfaces_ipv4.rs · 752 行全读 · EVMI · 保留 fd、按代旗标和分段预算，异常恢复 D41
     2394bae15853ef4ed07ed498d4c455067c864b1bd26d31db2140e6c18fe03a6e
A146 components/dnsmasq/src/lib.rs · 45 行全读 · EUI · 禁 unsafe 与平台 cfg 隔离，Linux64 才有完整服务
     ce767c124c5a4ba4bc507ee4e99e6ea62f9aa77dd9465abd057cbb31ab85df88
A147 components/dnsmasq/src/listeners.rs · 928 行全读 · EVMI · 对照 network.c:112–232、501–528 的名称/地址/别名，监听和发送 D42
     3141925b6a52918da4ee317e67a7e96d828e4e9de81a078ab0a67f09728c9990
A148 components/dnsmasq/src/logging.rs · 1196 行全读 · EVMI · 文件、回显、syslog 重连、FIFO 与 TCP 上下文 D24/43
     313688e4e74872009225e90e81c417caf73b984582d923632d2f7182390725ea
A149 components/dnsmasq/src/logging/address.rs · 2 行全读 · EI · libc 地址渲染薄转发
     c340104a6c274b15a4398337f42c2a602b04bb91876870858757a9ffd5d19150
A150 components/dnsmasq/src/logging/query.rs · 599 行全读 · EVMI · 来源、过滤、协议号与 TXT 前缀，分配成本 D43
     66382d8eb7bf51dc76384e3617f7520c937db05478aa7365d1a264711cf91b2a
A151 components/dnsmasq/src/logging/startup.rs · 269 行全读 · EMI · 启动顺序、服务器截断与计数遵循 C D43
     bac5619389108bf806a9335a2c8f72178adde1f7fd26647e932c167f1ecb03f1
A152 components/dnsmasq/src/main.rs · 10598 行全读 · EUVMI · D16/D20–D31 单 owner、双等待、HUP、信号、各协议准入与快照、日志及内嵌测试
     f627e431d0a69a40221e1ebf651cea657385c80db52f96dfdd9479c92bf704d6
A153 components/dnsmasq/src/main_hosts_initial_hup_tests.rs · 162 行全读 · EVM · 替换扫描 reader 再直接 reload_data，没走生产 HUP 门控 D32
     025cd64d2da0eb7466db195d7e031df4d2f362ff85569d2f44e25dc71c9368b3
A154 components/dnsmasq/src/main_hostsdir_init_tests.rs · 964 行全读 · EVM · 初代 hosts、租约与 helper 门控和可见性，监视目录刻意拆开 D16，手置重载位未覆盖 D25
     70c424c14f7b28026c65590b0f2805fb15c5cb5efbffa72dd92e785f256c3a3f
A155 components/dnsmasq/src/main_neighbor_tail_tests.rs · 255 行全读 · EVM · 真实邻居通知驱动 TCP/UDP/TFTP，验证不伪造下游就绪
     e874f2661dbae09b399f8e7260ad904401c878317d089fd70f5f09cac1307902
A156 components/dnsmasq/src/main_newaddress_tests.rs · 213 行全读 · EVM · 普通 NEWADDR 不抢先更新，DAD/动态地址与真实接入继续
     301ba8b94638bef8dafbcf8082cc834c7809dee1c71332e4478daa43c49a9e8a
A157 components/dnsmasq/src/main_route_resend_tests.rs · 424 行全读 · EVM · 路由重发、失效、空读与缓存缓冲复用，计数和同唤醒顺序
     74e4bab34203aed7f0dea1bbb721c825007fa32c8f1460a3dbce5b4eaafa560f
A158 components/dnsmasq/src/main_stale_refresh_log_tests.rs · 182 行全读 · EVM · 过期 UDP 刷新先记日志，迟到答复不二次写回
     d2406e1c6de8ad8ad87a75080bf1302234f06a44998983e92ba03fd54b23739c
A159 components/dnsmasq/src/main_tcp_import_local_tests.rs · 154 行全读 · EVM · 子缓存提交按父级当前租约/hosts 代际裁决
     a495c200b18eaf3cc75390fe306a2071814280e2745a6d491ff77c298d7220ef
A160 components/dnsmasq/src/main_tftp_admission_tests.rs · 172 行全读 · EVM · 真实接口采集续接 RRQ，ignored 别名测试先副作用再检查隔离 D32
     98b56635cf9bb82f9c987c9134dee629d2325d9fefe07c20aa0b21048bc64e73
A161 components/dnsmasq/src/main_udp_acl_tests.rs · 272 行全读 · EVM · UDP live ingress、静态 IPv4、别名与回环原包续接
     e1997e08ff64561e6c54ba823653f72dca23a459717de4dc03092684f6d5e273
A162 components/dnsmasq/src/main_udp_dispatch_tests.rs · 471 行全读 · EVM · 对比快捷/原调度、16 包与两监听各一包，未压前监听或实际重载 D25/27
     025eddc9aeb5d4721a8d4bec2f11f934b38770f043947e90fae8414825318949
A163 components/dnsmasq/src/metrics.rs · 134 行全读 · EVMI · 30 项次序、u32 回绕与 HUP 分窗，actve 确系 C metrics.c:48
     c4770247b2bd1ab345b289aa5e845e67e47b9134043e0417dd9c4829a7645032
A164 components/dnsmasq/src/neighbors.rs · 883 行全读 · EVMI · EDNS/TFTP/ARP 三类 MAC 查询、事件顺序和刷新成本 D44–45
     98424f41f979b23a9dc4ec9ca88cd97b99c7fbbc30b9b47cab913145081672a8
A165 components/dnsmasq/src/net.rs · 801 行全读 · EVMI · Linux 数据报边界，双栈 scope、静态 pktinfo 与错因处理 D42
     922a829826e3288d0800dbb900fb9fb958a32314586da4d1d03769ac4a91fd73
A166 components/dnsmasq/src/sorting.rs · 129 行全读 · EVMI · 索引排序后置换稳定，8B/项附加，不应挪进每包热路径
     4d7ee2eb9cceb659495f46bf2dbb4221a438ce7fa8b82d2eafeb923b353a1ee6
A167 components/dnsmasq/src/startup.rs · 435 行全读 · EVMI · 身份能力、PID 文件及清理、流重定向 D46
     03a27ab445692cebb481f40b35649091c6fbd3c2b60fd50e6b0e60c1b40c278e
A168 components/dnsmasq/src/startup/cli.rs · 282 行全读 · EMI · C 帮助和版本静态文本、能力口径 D46
     74cb7a008e65ae20be77658550efe8decf5acb0d7da2ce26a82f73315edc0c61
A169 components/dnsmasq/src/startup/daemonize.rs · 305 行全读 · EVMI · 管道握手与父进程失败字节 D34、D46
     d4606d8d8a4b889f46a3745b1b01a436bce6195556e1cf8ece8036e64b34ea65
A170 components/dnsmasq/src/startup/lease_init.rs · 153 行全读 · EMI · 只读租约生产者与异步通知的另一份解释 D46
     8e9bfd5be5f5f72ccf17b4995ff1af6db5902e5a14183d47468e24afd019327b
A171 components/dnsmasq/src/tftp.rs · 591 行全读 · EVMI · RRQ/OACK、换行转换、ACK 和超时 D48、D51
     7d3290c8961809de9bec6ffb9475ab24aa03e20ea49518ca89d5b699f87bcf93
A172 components/dnsmasq/src/tftp_listener.rs · 1234 行全读 · EVMI · 监听生命周期、TID、路由、完成队列 D49–51
     936ed57995a59d2483d5c5c58a9693f70b2e5f456cc34ceb2dc4f90a6206b56e
A173 components/dnsmasq/src/tftp_policy.rs · 285 行全读 · EVMI · 接口准入、作用域、MTU、目录策略 D47、D50
     2128e7f4b5a5ebcfbbc7a3484cfe3b35e8ddf163586f3c31f309eeb1d1abd8e3
A174 components/dnsmasq/src/tftp_runtime.rs · 1852 行全读 · EVMI · 传输、读文件、共享槽位、超时测试 D48–51
     1e3926dd10d856057b6c04bee2f9d20f5a03693519a380174fe92d08152914ca
A175 components/dnsmasq/src/tftp_service.rs · 337 行全读 · EVMI · 路径、模式权限、客户端表示和准入 D47、D49
     d42e5df856996f79c47c510603ba6564359e34c86a284b04f0dd84dbdf1bc104
A176 components/dnsmasq/src/ubus_service.rs · 513 行全读 · EVMI · 双对象、订阅、通知和目标 libc 差异 D52–53
     b325ca4263bc15359a143dbd71d9e3e3336fd0eedcce2a11dd08cbe8b9361df7
A177 components/dnsmasq/tests/dns_contracts.rs · 179 行全读 · EVM · 回复 TTL、resolver 链接路径、文件消失
     d1e1d3a956c044aa71f6264ccfe78c124751beb57e4b309b5c26c9edb16f8f11
A178 components/dnsmasq/tests/hosts_allocations.rs · 1096 行全读 · EUVM · 全局分配器夹具、运行时注入边界 D37–39、D53
     7408ce82c23b048f9e1250be642422e33287a2bde075a9eb3f8398f8e02818d3
A179 components/dnsmasq/tests/process_forks.rs · 134 行全读 · EUVMI · 拒绝并发 fork 后恢复、FD/mask/children D53
     61be2a43f7c3193108482677c6de2b5dd2b37c00e798babd29c99f8baded3e54
A180 components/dnsmasq/tests/process_owner.rs · 15 行全读 · EUVI · 复用主程序专用进程测试入口 D53
     fcd2e8ad69c476f030d01756777b579ff421cf91259cba10b626c222ed09e044
A181 components/dnsmasq/tests/startup_logging.rs · 103 行全读 · EVM · 日志启动错误和非 UTF-8 原文、端口重用时序 D53
     4137d8a6526a1636870cf389ca484f654fc8cde0f17bc638fa2ddfa5b57836c8
A182 components/dnsmasq/tests/support/mod.rs · 24 行全读 · EVI · 测试目录命名与清理，仅辅助
     ffe1f121d761f3177ec2885328cc9224fd699ae2962e43a7c0cb584a0869cf7d
```

</details>

<details>
<summary>A183–A198 / fw4（16 文件，10,408 行）</summary>

```text
A183 components/fw4/build.rs · 16 行全读 · EU · musl 链接参数仅 Linux；F1 入口
     a17deb59027f7738283bb647df9a330e473e082f7c0b393729523982d88e9d5b
A184 components/fw4/platform/entry.rs · 23 行全读 · EUI · libc main 与 ProcessOwner，非 UTF-8 有损
     dcc55263937da3a790ec0967149f1e93eac63f96eeaf6b53730e4b8396fa8a30
A185 components/fw4/src/emit.rs · 381 行全读 · EVMI · 集合去重、按链输出、loadfile：F10–11
     80b9339367ac290756bbcc65fc34805263bda04b391f9ec37a02c9973f3796b0
A186 components/fw4/src/flowtable.rs · 202 行全读 · EVMI · 直查、超时、回退与端序：F3
     b257e59956f449134be1b4866761bbc407250541dee6759ff36154f3f4207a28
A187 components/fw4/src/input.rs · 478 行全读 · EVMI · real/mock、ubus、文件和子进程：F4–5
     fd6188e1b42eed9ad64347e9bef96cdd288105a1fdf87890035c636b76eb545d
A188 components/fw4/src/ip.rs · 371 行全读 · EVMI · IPv4/6、掩码兼容与重复：F6
     661f889fb19041ef6f824f3d358fc783a43c6f25cc1e56a3774afd801a1ea46a
A189 components/fw4/src/lib.rs · 614 行全读 · EUMI · CLI、状态、锁、退出码、安装路径：F1–5
     2acd90b4fd52c9a4c00d0f5719f359e0d6c323153fbb225b2a388be14b077697
A190 components/fw4/src/offload_policy.rs · 337 行全读 · EVMI · 触发条件与策略组合门：F9
     fc8be95b9872a1fc29d96809330dd779439010fa9c7767dded87d62b53e70623
A191 components/fw4/src/parse.rs · 1379 行全读 · EVMI · 类型、取反、时间与省略值：F6–7、F13–16
     fcf1352a5a27bd4fe5715c7effc4dd59a14906f4ef57e5cf80f79b1f1f6849ca
A192 components/fw4/src/reload.rs · 370 行全读 · EVMI · 有效规则复用和证书边界：F2–3
     da76670dab7428a4cf4e7efe89e99885c33bcbed8fb6aad9bbc18c33127d699e
A193 components/fw4/src/render.rs · 1605 行全读 · EVMI · 模板逐段比对，链扫描与拓扑：F9–12
     44e853cb438ef9119f5d464395c774e0008556293e3d89b89dc5edde6bad20d0
A194 components/fw4/src/sections.rs · 3424 行全读 · EVMI · 完整加载、展开和反射；上游特例并非规范：F13–16
     529dbeac770db455332be12c39c6cc3c3a94f5ea4fb6c06b96b02dc0abf55651
A195 components/fw4/src/state.rs · 392 行全读 · EMI · F14 状态投影；:386–390 保留小表顺序查找
     f576e2e98848be41fee9b62d456eb6a7e38c46acf9cf2793a8f423272e46afda
A196 components/fw4/src/statefile.rs · 285 行全读 · EMI · 保存与读取副本、状态范围：F5
     ca07938ac812012ccb7e26c812a2413232e0b224c1951845b814205fda0a4cb5
A197 components/fw4/src/uci.rs · 192 行全读 · EVMI · 真实 UCI 与 mock 的所有权：F5
     464367bba782c239f1b33c60661c97f40a4e8bea35fec706651ba37ea278c3d8
A198 components/fw4/src/val.rs · 339 行全读 · EVMI · ucode 值转换与松比较：F7
     d7b9a79cf06b3227847507a9af02a060b3df01ad8189b90e2ef33d98c3e9f1ee
```

</details>

<details>
<summary>A199–A212 / httpd、logd（14 文件，11,872 行）</summary>

```text
A199 components/httpd/examples/profile.rs · 444 行全读 · EUVM · 分段计数与真实请求不同：H9
     486f1b7d53f1aca43dad2d276c5760312eb2d99433417c67de94d6a2ac3fac9a
A200 components/httpd/src/auth.rs · 169 行全读 · EVMI · 认证状态、平台串行化、诊断脱敏：H7
     2bb8301fa20d56dd5937a1f18e26dc3a4e2a2ab905d226546abebb702712d494
A201 components/httpd/src/bridge.rs · 1187 行全读 · EVMI · 列表多结果、超时、IPC 与批次：H15–18
     99c9386a1603b14bbeabbbf839cd32d2d4f5afe1d25de3a2a477ed917c58fb97
A202 components/httpd/src/cgi.rs · 1126 行全读 · EVMI · 脚本执行、并发 I/O、中继及退出：H4、H19–20
     44e4a06778d0abc28303b9bf48a5faf5d0ca61ac3aa023a0caa66ed32f5055af
A203 components/httpd/src/fast.rs · 373 行全读 · EVMI · 停放、peek/commit、短写与交还：H1–3
     da4c96587af2fa6a891d1a5b63e45c73f3028a41c93c04fa3fb81d5aabf66903
A204 components/httpd/src/fast_tests.rs · 462 行全读 · EVM · 条件、鉴权、回退与字节对照：H9
     f74216737633b25001086805ed3b78c3132bbfdae9b3c9a9b1db577f188b2c9c
A205 components/httpd/src/files.rs · 936 行全读 · EVMI · 静态、目录、元数据复用及预条件：H5、H10–13
     0e44fc1745d9bca699ff51204597219260bbfd1401c98a85349c4ba8ae526706
A206 components/httpd/src/head_cache_tests.rs · 164 行全读 · EVM · 头部缓存回归：H2–3、H14
     e1ebb60c17ac3612be40e8ae28f5efb56114c9dc8651886da6cb21afb6becafe
A207 components/httpd/src/http.rs · 3226 行全读 · EVMI · 读写、帧、SWAR 与回归：H10–11、H21–24
     7ee7fc8b74d332d1703347aab9d017ba614b89e197ec28325d1ff232a9afaaf1
A208 components/httpd/src/main.rs · 1832 行全读 · EUVM · 配置、容量、调度及 CGI 路由：H1–5
     e38144e48ca9dfe50e2d3d311a75475708b87ae1c156ac6bc6aeba0824245f51
A209 components/httpd/src/tls.rs · 145 行全读 · EMI · 格式、套件与合成握手：H6
     0f2ef5be8fab56245578f9dcb6e39ce9c0ae64e4295eea734231299f1b08ea9a
A210 components/logd/src/frame.rs · 182 行全读 · EVMI · 帧长与模板字节合同：L3、L7
     af7e139325f5f9e052b69a33f13d2e36ae53e6a482c32d17a350a84ed5680443
A211 components/logd/src/main.rs · 1049 行全读 · EUVM · 输入、流预算、重连、降权：L1–3、L6–9
     b38402b8e8bd4ce11e9b5aeff3107000f5b86d7bc9047ca96affbb916af71a6e
A212 components/logd/src/ring.rs · 577 行全读 · EVMI · 环语义、窗口和规范化：L4–7
     30ad829797cbba2b107dacb107f8aec9f5fd7b8f6e69d20d1149bec9f8310aff
```

</details>

<details>
<summary>A213–A234 / netifd（22 文件，18,521 行）</summary>

```text
A213 components/netifd/examples/devstatus.rs · 96 行全读 · EVM · 导入设备/成员字段，条件投影 N2
     7089121a9b14a0cf2759c187bd030df3a4529e23efd4fe7e0ac4fe91cbdb87c8
A214 components/netifd/examples/ifstatus.rs · 224 行全读 · EVM · 状态采自对侧，ULA/DNS 近似 N2
     a3862c4dfefff640f91769a453097c8eca0985e058a66b966221217c9190d059
A215 components/netifd/examples/profile.rs · 271 行全读 · EVM · 投影与末项微基准 N2
     ed4d0d3878a21c824f9f7b4f3196f672ca640c13daabf86e1dd1cc0cdf261511
A216 components/netifd/examples/sysprobe.rs · 169 行全读 · EV · 内核探针未执行，判据 N2
     42e25862318859b38e32aa8e6f4e826fbfba8a8c38069d64ee1fe693df6ca92a
A217 components/netifd/src/clock.rs · 35 行全读 · EVMI · 单调时钟对齐 N3
     05fbbe703850b23ee26b49e8072062c2233f9ef209398a8abf6d7d8300e9f9c9
A218 components/netifd/src/config.rs · 1122 行全读 · EVMI · 类型转换、首装/重载与兼容边界 N4–8
     a78d04b6f72f4e912b879fb25e5598c6cc1fbbe86d851e41160115a62eec0355
A219 components/netifd/src/device.rs · 946 行全读 · EVMI · 设置读放大、DSA 名字与桥投影 N11–12
     000d2d379e0d55f43013d23f249ec891f9993d6321c04b930522014b1b83a859
A220 components/netifd/src/ethtool.rs · 546 行全读 · EVMI · 生成/ABI、协商标签与快照 N9–12
     4facaf2cb7bdf9f8fcdd582c6132485ff04b4c6a56d12e525c916be1a92684ab
A221 components/netifd/src/ethtool_modes.rs · 86 行全读 · EI · 生成模式 79 位、名称盲区 N9–10
     f0b01c2f91c7628a932ad10dcf8e2afcc3ffa7c5484f9949c288ad6254e001a9
A222 components/netifd/src/interface.rs · 980 行全读 · EVMI · 路由键、寿命、状态投影 N14–16
     61b54dbb509343489faece224bdf2b1ea3c2a49ed7fdeaa01dee768dac9c1ec1
A223 components/netifd/src/ip.rs · 602 行全读 · EVMI · 首选位置对齐和分配顺序 N13、17
     03abc0882e388e8afbf6dc349b2ed431739ba946c638a7ff48b971daed78190c
A224 components/netifd/src/lib.rs · 18 行全读 · EUI · 投影库与主程序共源 N18
     6bce55c31b793ffa991a912d94dc1395400fead11d5e4a472fefedd5766157e6
A225 components/netifd/src/logging.rs · 95 行全读 · EVMI · 级别、渠道和错误可见性 N18
     2fa949b1eced7c18026f7355c15fd94d9e5b0d35f7394014a0ac42f3494581e6
A226 components/netifd/src/main.rs · 6849 行全读 · EUVMI · owner 生命周期、状态/内核双账、PD、脚本及无线队列 N19–38
     f1fe3f4f4322be2473ce3099c0c49b0694b59647c1433006ca859b07128cf664
A227 components/netifd/src/netdev_types.rs · 66 行全读 · EI · 生成 57 项与回退一致 N9–10
     17a2265e44b97874b04edf7383ba9e5db3ebdbb6047096de07d61ea5b786fe8a
A228 components/netifd/src/netlink.rs · 686 行全读 · EVMI · 命令 ACK 与 dump 完整性、事件重扫 N38
     b4ec795b1c67e202a5c3188403e8d6f6fcb7ddc3e040396090b6156c89089e51
A229 components/netifd/src/process.rs · 497 行全读 · EVMI · 退出不阻塞，读唤醒/多流分行代价 N35
     9f9e916a8a009137e18c9cfaf2f3342df432732ec40c5f37b8f2d5efedbb0fda
A230 components/netifd/src/proto.rs · 1721 行全读 · EVMI · 脚本投影、任务状态与租约 N23–27/39–41
     5d8f7fd4a811436da3f5f26acb895b110bd12260d665d48e474067a21bc05c9f
A231 components/netifd/src/rt.rs · 151 行全读 · EI · 类型子集与别名读取 N39
     e1e7c04ee8d86ad749233b55c0e4498b15e230a3aba38ece4a45d67379b9dd75
A232 components/netifd/src/sys.rs · 1298 行全读 · EVMI · 内核属性、邻居和桥设置 N21–22/28/39–42
     585373b2a7bb2fe90858147075b3858101ebc99e463cc7de6b8d627be85fcdfa
A233 components/netifd/src/ubus.rs · 455 行全读 · EVMI · 共享接口类型、wire selector 与命令面 N34/43–45
     b854a910a24ea50a4f394d7b2abfb913a107602a56294ea039e06bc5dcbd880d
A234 components/netifd/src/wireless.rs · 1608 行全读 · EVMI · 投影缓存正确性、重载等价关系 N36–37/43–45
     bc9511761357d45907eb6064ab02659836682cda7280bca74acdb3d2c15fd881
```

</details>

<details>
<summary>A235–A246 / odhcpd（12 文件，9,757 行）</summary>

```text
A235 components/odhcpd/src/config.rs · 1055 行全读 · EVMI · O1–3；共享配置、netifd 覆盖、运行时 host 入口。
     f1feaee6a1ed60e09f9aa7ba1e8fba3c837e507e13617b25aa8c22a57c0c9a66
A236 components/odhcpd/src/control.rs · 1270 行全读 · EVMI · O13 独立有界 worker，会话分代、唤醒与重连
     28bcceac69e8f1eb3d32fc61e5f0275e01988b32b7d172d1f66b4265bff4c715
A237 components/odhcpd/src/dhcpv6.rs · 2308 行全读 · EVMI · O3–7；IA 事务、租期下界、路由与补偿，含单测。
     282791bb7d4db482c3d58994881a92d0cf1a9f75c046a667b1a0d0ea56bd9be0
A238 components/odhcpd/src/kernel.rs · 410 行全读 · EVMI · O8、11、13；分离 ACK/event，dump 为阻塞。
     a5e1905c1ad0cbdbf079b4932cdbc9272a7ec87b5554718fa80a39d5314de806
A239 components/odhcpd/src/leases.rs · 718 行全读 · EVMI · O7、12–13；文件与触发器边界。
     acaf6bc2469384c55d42f11bfa5c62ba984c4a97a0ecd15c526d6f7e3bc3ec7b
A240 components/odhcpd/src/lib.rs · 12 行全读 · EUI · 库入口，限制 unsafe lint。
     a3dd58d12af9dd8d0388e4883b2d56f1a9722f36d91fe11060911a5a5c36e121
A241 components/odhcpd/src/main.rs · 1577 行全读 · EUVM · O3、8、11–14；候选配置、重连、超时、服务协调。
     fcbbe578dbfb748968d2d26b3aae2c685245fe8175a0c77374af64d3d7322722
A242 components/odhcpd/src/model.rs · 127 行全读 · EMI · O11；地址、掩码与寿命建模。
     84d8833c38f704461f9e1f18227a8ba8a3aecc333caf5dd5fef8f7ffbb2df878
A243 components/odhcpd/src/netio.rs · 628 行全读 · EUVMI · O14；收发、ABI 防线、控制消息。
     b3c51ea62197bb6c3ff393be346e9aae28c5cfcec1a06015d713c13e5526bb09
A244 components/odhcpd/src/router.rs · 1196 行全读 · EVMI · O8–11；RA 现状/历史、间隔与 PIO。
     de6bcfee441d6638c791d7bc5622368c23c8e013d70fbfc9ebbb3be63cabe146
A245 components/odhcpd/tests/dns_option_bounds.rs · 84 行全读 · EVM · O10；仅 DHCPv6 长度。
     3744c9259e6cde414628e2a8459420a5c93d5f4d8d28ba9e9220b19535eaadf9
A246 components/odhcpd/tests/trigger_lifecycle.rs · 372 行全读 · EVM · O12；合并、切换、回收、重试正向覆盖。
     d800616226b24c9d6f66aa02a23aec2e0950b427e7851364e2cc1d703ec10709
```

</details>

<details>
<summary>A247–A269 / platform（23 文件，3,159 行）</summary>

```text
A247 components/platform/src/directory.rs · 99 行全读 · EUVMI · P3；借用 readdir，检查 errno。
     338333d5da83e30289808337f1540f05ac0e7feb5234804a763ccecc5b7d2c5d
A248 components/platform/src/httpd.rs · 73 行全读 · EUI · P3；负 fd、超时舍入、Fast Open。
     52014d9b012da124359e488c390a81563821c56c75dbf444ce57da4c860fb757
A249 components/platform/src/identity.rs · 223 行全读 · EUMI · P3、P5；NSS 结构与进程凭据。
     e02fa07087aa261004e2e6bd04e12eb7d8a836cf9e03e57a9fdf263884a06cc5
A250 components/platform/src/ipc.rs · 175 行全读 · EUVMI · P2；单 FD 传递和截断回收。
     823b2fe77e179369d5cfb49d278807d13ecf490c7d6e13e7881658ff39fa433d
A251 components/platform/src/lib.rs · 54 行全读 · EUI · P3 平台 cfg 闸与 API 暴露范围
     0307388083edc099cfc8b926bbb725a30a6291c13b0a62af6e273f3b1dca54ef
A252 components/platform/src/netifd.rs · 202 行全读 · EUVI · P3、N9；ifreq、固定 ioctl、日志。
     7898450e2811609814c6030f49f89e759067715305065ceeeaef32eed7638760
A253 components/platform/src/netifd/signals.rs · 86 行全读 · EUVMI · P4；退出与 SIGCHLD 管道。
     b836e1b41bdbd47645364920d66c35f177a43cba8d619ba41b669f56e3689d3e
A254 components/platform/src/procd.rs · 6 行全读 · EIU · 入口聚合，无业务策略。
     b7309412d3c1a1c2b6964017976820f44567dfa200459e872df1cd1a46c657fa
A255 components/platform/src/procd/compatibility.rs · 140 行全读 · EUMI · P3、P5；POSIX regex、时区与日志身份。
     c577219bda9112bd8d7c36eaa11b03bffb1d62576b9459d461c458784271140e
A256 components/platform/src/procd/process.rs · 336 行全读 · EUMI · P5；fork 条件、组与终端、exec。
     c57b6743d8eb769da115ec8ba0697cd878e22719760d1f4fe59cf6b296aae853
A257 components/platform/src/procd/signals.rs · 168 行全读 · EUMI · P4；PID 1 及 SIGCHLD。
     922cd1a45986722be825666e05ef426cde8c098002bdd4670145c036cc17762c
A258 components/platform/src/procd/watchdog.rs · 61 行全读 · EUI · P3；预启动移交、ioctl。
     54886d4eb04d441fbd3523becd24007eec413b229bc4f26121addbeab70363f6
A259 components/platform/src/process_owner.rs · 239 行全读 · EUMI · P5；单线程边界。
     ecd8041cc4d25fbc7524aace269f7c221c0d24d2d47c3e35290861ef58c03ccb
A260 components/platform/src/process_owner_test.rs · 174 行全读 · EUM · P5；独立运行器验证掩码。
     871dda657f2447af9b8136800ff9afd2b181956532e387a15e8db0e4711b28f7
A261 components/platform/src/readiness.rs · 51 行全读 · EUVI · P3、P5；epoll 控制。
     91b9ff4bdd0a506041de41083e13d2551a8ddbb670a88e022d7a2c0583bb2304
A262 components/platform/src/reload_signals.rs · 73 行全读 · EUVMI · P4；锁存与独立子进程测试。
     7a201611762deea02c3a9bb77549ea269231d4ec2c28cbf525834622c09eb2b4
A263 components/platform/src/rpcd.rs · 286 行全读 · EUMI · P2、P5；延迟进程、网络等待。
     28a510c4493209f0b61a4449f7975ffba3f813d01d7a55f5dafdc69cacf63588
A264 components/platform/src/rpcd/readiness.rs · 152 行全读 · EUVMI · P1、P5；epoll 和 poll 兜底。
     583ce5d931392d6c9d3dcd810b4687bf6cd2a37264cd6493393a166b9b7fa928
A265 components/platform/src/rpcd_signals.rs · 157 行全读 · EUVMI · P4；末动作和 SIGCHLD。
     9a4fe86d585e0cd8b5177a0bb3f7eb44a8692a7c171016ccc90136922108f046
A266 components/platform/src/text.rs · 21 行全读 · EUI · P5；全局 libc 缓冲保护。
     6c94ce661309fbfcbe2d608d83218c0a53bac809ff8816eee20347b4cc89197d
A267 components/platform/src/ubusd.rs · 56 行全读 · EUVMI · P4；零 PID、唤醒。
     861ccc56d049326cc43aafc66cd6b6a20d6ecbd9fd39f94595a713c1e3b88720
A268 components/platform/src/ubusd_signals.rs · 148 行全读 · EUVMI · P4；reload/stop 互不覆盖。
     6f8aac7478b5f1db0681ea4001ff075d297b0a5ed7157f5834e01f4e1d83464c
A269 components/platform/src/unix.rs · 179 行全读 · EUMI · P1、P4；等待、信号、errno、描述符。
     469f736cbd22e84bb742f8573e0c86595bc3772a10cd243e82d67b8a7858edb7
```

</details>

<details>
<summary>A270–A301 / procd、reload-config（32 文件，13,199 行）</summary>

```text
A270 components/procd/examples/notifier.rs · 49 行全读 · EUVM · 通知前后固定等待，不能覆盖首次 STATUS 时序
     fc205f6850fc959a389acc75e401d9bda718e8c16ce29ef0f29b800433bf31f0
A271 components/procd/examples/profile.rs · 188 行全读 · EVM · 合成列表编码与命中/未命中，不能代表监督端到端
     3018049d71ef0aa763f87d91c3a237500e66546a9fc4210ec05b2813218cbc96
A272 components/procd/examples/ptyhold.rs · 67 行全读 · EUVM · PTY banner 忽略写错，超时无失败标记
     d015cbc94a7d1f8fd1199d980134dcf4cbe833c06f302fc8355114f4e99a1c5b
A273 components/procd/examples/watchdog_status.rs · 105 行全读 · EUVMI · 仅检查 ioctl 列表长度，非 ABI/次序证明
     e906cf94bab3b9b306cbbe2bb6f1db213ca4dfc1fe58a3fdd4e4b28115dba63b
A274 components/procd/platform/entry.rs · 49 行全读 · EUM · G1 启动前提、重复 CLI 扫描
     ba7421a4d4903dbd688e1940bc0ba0f73acb3a759b0a158396eff1fe9ef18994
A275 components/procd/platform/process_owner.rs · 110 行全读 · EU · 继承槽位与进程 owner 测试适配，不是实际 PID1
     69f4bdca0279ed4732c4d7b435729bc090a4c117bb0a0269e0c017b9d1eb1349
A276 components/procd/src/dispatch.rs · 667 行全读 · EVMI · G2–3 目录一致性、脚本调度
     5914185e49205e8484f85a8dd21e592d60f0bd7122691d46d93456aa192626ba
A277 components/procd/src/hotplug.rs · 764 行全读 · EVMI · G4–5 通知顺序、按钮、冷插拔与搬运
     06aa506473c6090ddfe3f8a0bf872ce98879980400dadb2355076267562f8354
A278 components/procd/src/inittab.rs · 238 行全读 · EVMI · G6 左端匹配、上限、控制台
     6fdd83018eee8fda866ce2e191923f563fee06dbc7f982830d0d88d60a8cde92
A279 components/procd/src/instance.rs · 1501 行全读 · EVMI · G7–10 解析快照、配置热更新、dump 扩展、身份与摘要
     91468b351df0e9af6856b83d39126aa10a48b2e0f9ab0a13163dd836d6bf488b
A280 components/procd/src/jsonscript.rs · 739 行全读 · EVMI · G16 解释与同步动作时序、缓存和临时 Vec
     f1949e0141c0f7f636057a5a74d3c48f4dd5d1107ae9db81a50c5b8a65e5ad4d
A281 components/procd/src/main.rs · 3718 行全读 · EUVMI · G12–22 PID1、watch、代际、读写路径与计时
     91af130da1e4603c88c9cd81cec786bc8bc04abefc580bbd6341ef7505683da6
A282 components/procd/src/proc.rs · 467 行全读 · EVMI · G9、G11 子进程计划、管道生命周期、分行成本
     07eee2069666a7fd7b3783d370ab695ec304c41c2953dfbe4daec8f658b3537e
A283 components/procd/src/rcs.rs · 522 行全读 · EVMI · G27 两队列、顺序、末行、回收
     9777b031264881b25fe9d565240c1c4227c2bc6d12102597eb9a8bee90f8090d
A284 components/procd/src/service.rs · 294 行全读 · EVMI · G13、G17–18 执行序与展示排序分离
     95fa2c0d7f0e54f7d65089c99de7f24f81d22e08c96acb546034e0ca3b62f67b
A285 components/procd/src/startup.rs · 30 行全读 · EI · G1、G5 固定回调和继承值解析
     1f4439a8ea73f0600c6e380dc5ee7cfbaf4085b17a641df003a18d01fcdf6991
A286 components/procd/src/sys.rs · 561 行全读 · EVMI · G7、G10–11 日志、文件摘要、rlimit 与 ABI
     34759740481346a5f4bdb6be5ed90eb22aa33e520b78772e274b22bf1aa9f5ea
A287 components/procd/src/sysobj.rs · 384 行全读 · EVMI · G26 board/initramfs 与 meminfo
     ac1fdf81074ffc14388522fab879476316e4fa6ca21ae75b381b0f57fe0cecb5
A288 components/procd/src/sysupgrade.rs · 218 行全读 · EVMI · G23–24 脚本等待、移交失败状态
     c99219e398c9e624a29e6875ea7ddb0801d0ce644e11bc6187ed9e32f57558e5
A289 components/procd/src/trigger.rs · 303 行全读 · EVMI · G14–15 FIFO、复跑和到期优先
     113defd24ce061e3c08b80d5b6babfa0d0d74d1a136b6579c72847363f36a351
A290 components/procd/src/ubus.rs · 164 行全读 · EI · G18 签名≠可用性，container 明确裁剪
     18e99afb41c23eb4ca8c8d0009fd12c7c215da30553486c3e9449cb4c2f1fe39
A291 components/procd/src/watchdog.rs · 278 行全读 · EVMI · G25 驱动接受值、下次期限
     ebf9640799c1f97e2df25ec10a834f4ca0968282035d6a7851b07811f1dfd827
A292 components/procd/tests/process/proc.rs · 141 行全读 · EUVM · G27 会话/掩码及小输出预载
     010afe8f4ad89ccc45a04768de22a2e69d13990573968265a56fb09a14ce9ca2
A293 components/procd/tests/process/watchdog.rs · 98 行全读 · EUVM · G25 用管道验 exec 继承，不验证真实驱动
     b682e9f8b9f2960bf8ce47f18f38ce70dc02c7dfc3110137e68982648d04207d
A294 components/procd/tests/process_owner.rs · 69 行全读 · EUV · G27 owner 新线程拒绝与恢复
     6ff25136494b17359d5ec14fc29d02fedc5f9436071a8406ca69c6d9431847be
A295 components/reload-config/src/engine.rs · 908 行全读 · EVMI · 基线排序、原子提交与投递预算分离，根路径见 C1
     e331b09104f3fe275f072ddd8e598e9485b0ea6fc16fb196a69377874622b49a
A296 components/reload-config/src/json.rs · 46 行全读 · EVMI · 字节转义仅供 trace，更新误导性 payload 注释
     fe0052b8c92239930f1f33ea2cc9cab59b82801dfe99805927391777786d7eec
A297 components/reload-config/src/main.rs · 114 行全读 · EU · 区分 EX_DELIVERY 与取消，明示 root 只重定位部分资源
     4abd49f5d4d67c7797cd4023bbb00a78eb04a30eca980903128f52364f180424
A298 components/reload-config/src/md5.rs · 128 行全读 · EVMI · RFC1321 与填充边界向量，限兼容摘要
     2fba978f9d3dc9f7f5daf89a67a426cc55e6bbfaa8b087098191a5c259ccaf99
A299 components/reload-config/src/syslog.rs · 120 行全读 · EVMI · 非阻塞诊断保留，累积扫描见 C2
     84807a7db1172fe01338bf1e8780319f30ea46ec0165f3fd09d6e307f63e9566
A300 components/reload-config/src/trace.rs · 104 行全读 · EVI · 逐段写 changed_entries 与 syslog 缓冲相乘
     1395184c21aab00440188cb3931c01a5623ee6f6d96e7e6ea1d319886cbc1ab2
A301 components/reload-config/src/unix.rs · 55 行全读 · EVMI · 锁冲突每 10ms 查询取消，不是全轮截止时间
     e3c6f0ae1aacdd0b7e95bc1ca45e2f51674ffcaae03b22b6b0b726381cfb3c87
```

</details>

<details>
<summary>A302–A337 / rpcd（36 文件，18,540 行）</summary>

```text
A302 components/rpcd/examples/file_profile.rs · 112 行全读 · EVMI · 本机 stat/list，含文件系统不含 IPC；过滤路径仍有预检
     53e1aad98c591d07fccd310ed328028d0551200131e1560c5db55ec4190288a1
A303 components/rpcd/examples/luci_profile.rs · 71 行全读 · EVMI · LuCI 函数与编码分测，getFeatures 需显式过滤
     d444a06542615267a6af882252bfa693385f96bbea291ef555c97ac5685c1215
A304 components/rpcd/examples/lucirpc_profile.rs · 75 行全读 · EVMI · 仅 getHostHints 含真实解析，不含 deferred
     9be0f3fe1d93984d1e95528b71bf633b957ddb80bd7f0db6e2d5dbdf56f06515
A305 components/rpcd/examples/output_lifecycle.rs · 32 行全读 · EUVM · 输出关闭≠退出；固定 30s 生命周期夹具
     63faa577cdb54af464febb8e0db8c3735c01d702d656b5c3ba1559208b11b948
A306 components/rpcd/examples/profile_support/mod.rs · 78 行全读 · EUVMI · 计时后仅取一次分配样本，非 RSS
     072c26ae6d474f5c211338d49b06a905b3a40c876e05734f3ddca6b95763b550
A307 components/rpcd/examples/raw_bytes.rs · 112 行全读 · EVM · 隔离文件名、内容、argv 字节与授权对照，未执行
     94d383c6a83fad853ee76ab4ee975be9bdf7aa7e2f76abec483edb6757985bb9
A308 components/rpcd/examples/readiness_profile.rs · 117 行全读 · EUVM · 两 fd 稳态 wall vs ping-pong 线程 CPU，指标不可混
     19860fed3696ff4ad2b3aaf4d2a8b499aa46274dcad3c7a1818e88f8c535a5c4
A309 components/rpcd/examples/receive_loop_profile.rs · 154 行全读 · EUVM · 固定帧批次，探测策略不等价于主循环
     7a0f00767507e2e12fe7c795d239e1f7e8c8514cc701e05a063f8fe9576e9a7c
A310 components/rpcd/examples/rpc_profile.rs · 210 行全读 · EVMI · ACL、期限、身份及 IPC 分段，固定两个永久会话起步
     4b68b6bb871b19140b08c532db5a298f2752e819a7bc8b6f72c295e35fec5881
A311 components/rpcd/examples/session_acl_profile.rs · 162 行全读 · EVMI · RC5 预置键、重复 grant 及缺失项撤销，不测首次
     2d5d0cb0287950ecb6057cf9357981e42e9806682017c0ab0684dc0ef57af001
A312 components/rpcd/examples/uci_profile.rs · 87 行全读 · EVM · 读缓存冷热与交替双包，单位是一对
     b8aaf81a7b022c2da1404e39fe56d58d50468931f980c5d454e2c0e9d0501e22
A313 components/rpcd/examples/uci_reply_profile.rs · 99 行全读 · EVMI · 本地 get/configs 加编码，不含总线
     d63d7dd82cfe038baa53a49c5faaa9dde4bead1aeceed2f3a447f3fa9d8a119e
A314 components/rpcd/src/delayed.rs · 70 行全读 · EMI · RC3 HUP 仅携带延迟任务 PID，负值被丢弃
     48f6dd258c9441cc1245961a075ba561ca9eaa1c6dcd90ad47883f785940047d
A315 components/rpcd/src/file.rs · 1344 行全读 · EVMI · RC6–8 文件元数据线宽、同步 IO、exec 生命周期
     5f9c4e191bab12e9f6aef64821306a3426c162d576eb49e7c8933ed39180b7c4
A316 components/rpcd/src/glob.rs · 143 行全读 · EVMI · 字面/前缀快路，复杂模式委托目标 libc，glob 文件名有损
     66e69647fe346bd85695b51cbdabac83e7ed5f7b3919d93005df949d4a5646ac
A317 components/rpcd/src/ip.rs · 191 行全读 · EMI · RC12 IPv6 规范化按 glibc，目标为 musl
     ea4a28ebbe9c1a47b3274a49c9b8e33dbe67acca0d88804bf11dd057a85396ff
A318 components/rpcd/src/iwinfo/mod.rs · 372 行全读 · EVI · 后端编排及 ABI 投影 RC29、31
     5b53314247bf21dc405c1962cae516edc6b52afbfad1156d5436fc44faf6e16e
A319 components/rpcd/src/iwinfo/netlink.rs · 523 行全读 · EVMI · 解析、阻塞与计数 RC31–33
     5cc90f46f96d3974b284519e398786ee948ca86b65393ce443455bb1fb02d91a
A320 components/rpcd/src/iwinfo/nl80211.rs · 3708 行全读 · EVMI · 无线采集、驱动与模式回退 RC29–34
     499d815e6171f24e43e5b0d3ddb15692cfe11c0182758dc23d42d2a91400639d
A321 components/rpcd/src/iwinfo/sys.rs · 68 行全读 · EMI · Ifreq 布局与标志调用 RC30
     10a2a8f090505eff780f103b47d7e812747782d5424ef05727b3334dc6bbc5e0
A322 components/rpcd/src/iwinfo/tables.rs · 353 行全读 · EVI · 8 组表与 247 码序核对 RC29
     09b7c22aeb92e55904ad4195f2309354eeb917b3a4aed6958fb3887133cc2e4c
A323 components/rpcd/src/iwinfo/utils.rs · 1182 行全读 · EVMI · 硬件库、MTD、RSN、UCI、总线 RC31–34
     a27a07687fb0e195f0f9d958bccde37f38e62f8f540ab76f4d2d168cd2a00928
A324 components/rpcd/src/iwinfoobj.rs · 773 行全读 · EMI · RPC 渲染与非等价基准 RC32–34
     bf045104a382a1b6769dcbf4edf508b19c7ea3c7b1407625d7f8a4b043ade739
A325 components/rpcd/src/luci.rs · 1329 行全读 · EVMI · RC13–18 21 个方法，VRF 能力、脚本、连接表、版本与时间
     cbbeda4f9367d20c30bd48a71cf2658ec890f42b6f44a3aa33baa2cbfa804adb
A326 components/rpcd/src/lucirpc.rs · 1130 行全读 · EVMI · RC19–22 6 个方法，租约/地址/设备快照与无线状态
     3abf0e384b810be2d0a8f4c40ddc31919572d1284bd3c68c6adedbd125178dab
A327 components/rpcd/src/main.rs · 618 行全读 · EUVMI · RC1–4 九对象同步与 deferred、离线维护及重连代
     fee7541682fb2a6ebdc406ad944fe401dd2bde9ba9f5ffd636d0bb1846dd6967
A328 components/rpcd/src/procwait.rs · 73 行全读 · EI · RC3 双线程 50ms 超时，回收与 kill 的竞态
     fc277fd7c6a53a97c2e36ec82449982c0de08c2a67d22226987da04d010155f5
A329 components/rpcd/src/rc.rs · 268 行全读 · EMI · RC4 运行脚本、重复开目录、spawn 错误
     c74fa62b234ea881d1995da6d04aa47095327987140a35308bf397b7d432f8ed
A330 components/rpcd/src/readiness.rs · 2 行全读 · EI · 复用平台层，非独立事件循环
     ca6ea68b9ba27023ef612ae9facf7ddd4d6458e726c11d04a41aa8d66cb711fa
A331 components/rpcd/src/reply.rs · 174 行全读 · EVMI · 保留空 DATA 与无 DATA，单包借用存储
     62eddecb3813c81e7a42814a46f8cb74dd2203bf91a466a002aef5c89c9f1279
A332 components/rpcd/src/rpcsys.rs · 339 行全读 · EVMI · RC8–9 包列表及同步/延迟操作，接受与执行须分开
     a237b258bb65cc55a09b81d41a471527fa0c93e2ed9b92ad699b7b0cdf579b5b
A333 components/rpcd/src/rrdns.rs · 555 行全读 · EVMI · RC10–11 并发槽位、重复地址、DNS 解析与匹配
     1e49c15778b85364f379dd7fb12e2cd6f407f6f67a752a89227dd935ef7cb4fb
A334 components/rpcd/src/rtnl.rs · 319 行全读 · EVMI · RC12 错误被视作完成，逐条复制关联
     005f0bd43f1e0c7455b1743695db2e0db0ec9dc3e1ab6bb10209dbe46c835b08
A335 components/rpcd/src/session.rs · 1643 行全读 · EVMI · 会话定时、目录迁移、ACL 建表和查找、会话数据、登录、解冻测试；RC23–24
     7cdbfcafb42b13f2fa41d2ff5c8567aca2894c7d3c2bfc7e6e4127b1b655f0ab
A336 components/rpcd/src/uciobj.rs · 1686 行全读 · EVMI · UCI RPC 读写、Apply/恢复重试、事件、草稿隔离、功耗与时限；C3–5、RC2、RC25–28
     ac143a2b81c69beb7084ed743bbb0d3b4274013d211d509bbd8d839b241182c1
A337 components/rpcd/src/util.rs · 368 行全读 · EVMI · RC7 Base64 反查、身份双单槽、路径及摘要
     038abcab9b5fbe21f8012b151be974a6471e33a01144230ed93ea0dc4ff2376c
```

</details>

<details>
<summary>A338–A363 / ubus、ubusd（26 文件，14,972 行）</summary>

```text
A338 components/ubus/src/blob.rs · 636 行全读 · EVMI · blob 原始键、长度分层、去头搬移 B1
     caaac032a0c67cc18a288fdda21b2b05c6a2fed5584ac572027c8e2d354f6e61
A339 components/ubus/src/conn.rs · 3372 行全读 · EVMI · 请求、帧化、FD、生命周期、合写、反压 B5–11
     f259a0a00dd1387b5edc200b84f28d220158dc2dcfd4f2f280c5ba9dfb23e4a8
A340 components/ubus/src/connect.rs · 360 行全读 · EVM · 接入总预算及 errno B9
     11f84f840e2c1944d215796c87d1a70626838b033caf2ad39a9b9f6e3fab4d0b
A341 components/ubus/src/convert.rs · 308 行全读 · EVMI · 直写与树的共用偏差 B1–2
     074488af98c4046a665a3a4acd7443fd7286e3e122a8a0b5131a0925d35248ff
A342 components/ubus/src/digest.rs · 219 行全读 · EVMI · 摘要布局与 64 轮、14 预期独立核 B4
     58130610b32fdeeb06101665984a976bd940a378158d52cee995f5e70cca849d
A343 components/ubus/src/json.rs · 666 行全读 · EVMI · JSON 方言、去重与 SWAR B2–3
     35f05157da1ae8849a2aa9f7ca662f1d5b0619bbcfb9d7003f5ed3b84169b177
A344 components/ubus/src/lib.rs · 25 行全读 · EUI · Linux 阻塞 API 非完整 libubus B10
     c9c7cab80f58eb4bb737f243223e7318f42dab699a59ca7895c2b666008b7c60
A345 components/ubus/src/msg.rs · 146 行全读 · EMI · 版本、常量与消息字段 B1、B9、B11
     d84a4fc05818ecf06611cbd69362b5b26031b12e51b65739712d1318635d0b64
A346 components/ubus/src/readiness.rs · 296 行全读 · EVMI · epoll/fallback 期限、token B9
     ae5e87940bf3d865da87b88bd8ff163e4925a3eddf607b4c4e20bdc518d5c569
A347 components/ubus/src/sys.rs · 424 行全读 · EVMI · 多片写、附件所有权与期限 B5–7
     5c9ad140bd20802a928edcb53aaf0fc7cac6b35bd9cf8018cf060ab6977fea80
A348 components/ubusd/examples/bench.rs · 181 行全读 · EVM · UB6 notify 非属主，不是端到端测量
     5a48b38dc300d13e12187f3a7e1a6a63fdda02bdbb99584a0f953c13ea0763a0
A349 components/ubusd/examples/connection_memory.rs · 71 行全读 · EVM · 内联与装箱请求堆分账，不含活动负载
     5142980b0ca99b45f0d8f3c14aaa79f4596b4bbcb50c3cf0152613ea3ecd7946
A350 components/ubusd/examples/event_memory.rs · 198 行全读 · EUVM · UB6 输入副本、队列和同连接多监听
     b1e8e6c73650cbee1f22582c23f4cf09d91a801588f5b82ca19398ec0da7ccfe
A351 components/ubusd/examples/fuzz.rs · 306 行全读 · EVM · UB6 首答口径、场景标签重复；只读
     b9c495dd2105853a54aef624c3f4f4e6170cfdd207050d078047956317ab536b
A352 components/ubusd/examples/heap_support/mod.rs · 76 行全读 · EUVMI · UB6 realloc 净额不是实际峰值
     274fa01f894976705b7a88c6bd2d28d39b7eb833f287ed4a1ab3e44379dd43e2
A353 components/ubusd/examples/method_memory.rs · 117 行全读 · EVM · 方法签名持有量，不含对端真实负载
     04d7f7f91984e055f6a2cc34b4f26e8202e0bb5ac60277d0da80365192951ecb
A354 components/ubusd/examples/profile.rs · 309 行全读 · EUVM · UB6 背压逐帧、局部基准边界
     7337e373fdef41a40d6cf267c61ac04d2f573a2ba962a302cf707261f951f8fe
A355 components/ubusd/examples/registration_memory.rs · 117 行全读 · EVM · 与方法夹具重复，具名凭据另计
     6c0f160ba5cf4b0ebaa1bc63194e9ba3db01936497ff386a369d05ea37e54e19
A356 components/ubusd/examples/registry_memory.rs · 114 行全读 · EUVM · 路径 Rc 销毁后有效，共享类型局部占用
     291ea436ca041f6717411e2c424209c9cad5388fd81c50cb71dbe58e0d55e4c3
A357 components/ubusd/examples/wireprobe.rs · 1084 行全读 · EVM · UB6 分段、事件及监视；常规与另约定 FD
     9a90242062c3d0a390fead18e09643223f235bb3268031a0af01af67d7371010
A358 components/ubusd/src/acl.rs · 524 行全读 · EVMI · UB5 凭据、规则投影与重载；顺序及未知身份
     db0f5fe786585718246a889c9db803aa735abe2f75b700cda4bd1522bcdb6db6
A359 components/ubusd/src/client.rs · 1279 行全读 · EVMI · UB1/4 队列、残帧和 FD 一次性；未认定旧 offset 猜测
     c2f32ed7995c03eed327333865136a46adf7b23ffcef91bb754843a1a86e9991
A360 components/ubusd/src/main.rs · 319 行全读 · EUMI · UB4 poller 恢复、成功路径公平性、启动参数
     88006513c1fdc9ae44ca29bec5f30a8b73aa4e5dd4f8a49e17f0987d73e4393c
A361 components/ubusd/src/obj.rs · 407 行全读 · EVMI · UB2 共享路径和双向边；保序去平方
     decf0baf0867fe377554720e6a67505d6907b8fd0918e3220049ce2c4b038351
A362 components/ubusd/src/server.rs · 3255 行全读 · EVMI · UB1–5 组合响应、续传、通知、去重与监视
     a4e47918ecc0dbda64f9b4ae9ca1b69305a27a7e3ffd6bb69f3cfe62dd61a658
A363 components/ubusd/src/sys.rs · 163 行全读 · EMI · UB4/5 路径和组处理，ID 非认证
     8c04fc82d02f831c4e5693fe8b259bbb3e09aa2e73a972bcd6359bef9d16f2b4
```

</details>

<details>
<summary>A364–A383 / uci（20 文件，6,105 行）</summary>

```text
A364 components/uci/build.rs · 16 行全读 · EU · 静态 musl 的 getauxval 链接顺序需保留
     a17deb59027f7738283bb647df9a330e473e082f7c0b393729523982d88e9d5b
A365 components/uci/platform/entry.rs · 21 行全读 · EUI · libc 入口按字节传参，C ABI 隔离
     5e992fc80aa27d4d57219101fbde51bbc3dc269550be8412bff1796d098f238a
A366 components/uci/src/cli.rs · 709 行全读 · EUMI · GET 不必深拷贝列表，错误码需与 C 分层
     2e653d0ecbd85a100da483f6837a3f24a636a39156559f244bb4c485ec2a093c
A367 components/uci/src/context.rs · 196 行全读 · EMI · 锁与读共享协作截止，不承诺中断内核阻塞
     754f149ad0ac13c3ddd99d5526d9ab9bdbdbc2de9ed3eef555ad3f7e6089a57f
A368 components/uci/src/delta.rs · 424 行全读 · EMI · 见 C3，revert 写故障与 save 重试不等价
     f8bdba947488a34005da1bcaf97c4ae8d1d939b576845cffe891b08dd5269c6c
A369 components/uci/src/error.rs · 47 行全读 · EI · 错误值拓展仅限显式预算
     6663d39e9316e5edb283fb1be8f2c47db96328730ea6ca993b74bc6d86a68cec
A370 components/uci/src/export.rs · 98 行全读 · EMI · 流式转义避免每个字段分配
     d54089ee2b648564b184b1ff95b0d2e70848f107aa06f4675fa04df4355a6c5f
A371 components/uci/src/file.rs · 492 行全读 · EVMI · 见 C4，核对 rename 后 inode 与等待者
     6c85ab09855597cf6da44edf283d355fdcf292372624f2dd11773b19e1f21876
A372 components/uci/src/lib.rs · 31 行全读 · EUMI · 现有公开重导出按项目例外保留
     b993f0f78a2402682690e0d9fed839af8d4bffc590244de5064035bd7c1ab7f1
A373 components/uci/src/model.rs · 337 行全读 · EVMI · 15 字节内联，Bytes 与 Delta 的 Debug 隐去原值
     4cddb9ae187052ce871715a14f802b0b1efdc5ccdaed4125617c8032eea57123
A374 components/uci/src/ops.rs · 858 行全读 · EVMI · 索引型 Ptr 仅在本次模型未重排时复用
     0d4ab316f7b9543546634fb831e7137a67b71952272b1d6b8f530a4689d91540
A375 components/uci/src/parse.rs · 1140 行全读 · EVMI · 字面量快慢路有交叉验证，同进程错误信息追加需明确兼容边界
     a6fd1785ae0134104f10426a5557d68a62436b4c615784f0670c25451881f443
A376 components/uci/src/read_cache.rs · 349 行全读 · EVMI · 严格模式比名称、flags 和原始字节；回收后不复用调用者的旧草稿
     36f062e3e69d52fd5b28e033d3f0e9cf63de060a19136165469b57aa7073d37d
A377 components/uci/src/show.rs · 200 行全读 · EVMI · 保留扩展索引与查无结果时输出为空，按区段转义可减写调用
     561ab180320aca87a00d3fc94e75644965695e6489ecdc2131997179fcdf3ae6
A378 components/uci/src/sys.rs · 74 行全读 · EMI · flock 保留 ENOSYS 语义，临时文件依靠排他创建
     0f3f2420f37bc46385509f808f3224214963da22d04969058099b0778d01be13
A379 components/uci/tests/commit_failure.rs · 45 行全读 · EVM · 覆盖 staging 失败，不代表覆盖追加失败或并发替换
     73824c4ea045f4c99f8a2877698ecaf37139780a61b630d79d55707483d1e886
A380 components/uci/tests/config_listing.rs · 93 行全读 · EVM · 区分零匹配与全排除，覆盖链接及目录变动
     65210080ba1f40101658c0313dfdaa5cba3640a881c349729a3fcec201774e9d
A381 components/uci/tests/io_budget.rs · 168 行全读 · EVM · 测试共享截止/取消，持锁释放顺序可改同步屏障
     9a5309608e3226040841c86353b9e6639f8490ffe4be382741aa69f389539739
A382 components/uci/tests/libuci_fidelity.rs · 560 行全读 · EVM · 25.12.5 设备样本与当前上游版本一致，不是重跑 25.12.6
     69a90cf5f4a5bf02ba24a307edf6101d28a0b573da79ca92d3e1b4af8d7f7d93
A383 components/uci/tests/read_cache_files.rs · 247 行全读 · EVM · 等长改写、覆盖文件和会话隔离均有用例
     e30971086066db62c78caa7b6b3d31797a2bad1ee92789b307a0a8edb3095837
```

</details>

<details>
<summary>A384–A402 / 文档内程序、audit 与 benchmark（19 文件，4,927 行）</summary>

```text
A384 docs/dnsmasq/audits/20261014/fix7/source/wire_probe.rs · 90 行全读 · EV · 历史替换 wire 路径，现行 dns/wire.rs:823–832 有边界
     2dccb5be30d10110dc8a9c5106df3ab47785fd9736d6fb48fd791cec3add2f84
A385 docs/reviews/r92-independent-evidence/logd_poll_index.rs · 121 行全读 · EUVM · 历史 poll 索引，现行 logd main:218–233、664–674 有更新
     c226dee9e2ee68862887729c6006d4585f530d994528cedf068ac095d93ac5fe
A386 tools/audit/r81_httpd_tests.rs · 63 行全读 · EV · 历史 HTTP 夹具，现行 http.rs:3019–3045 与 cgi.rs:949–975 另验
     9dd52c4c52c45698da03beea08518c43d71625f00134dd8bfeedc97711130a91
A387 tools/audit/r81_process_termination.rs · 43 行全读 · EV · 历史终止测试，现行 netifd/process.rs:192–207 不阻塞
     8690d7f9846debda78e1b9b4e4ce5c463383ad0a33bccb3d8993945b4f517863
A388 tools/benchmark/examples/monitor_memory.rs · 340 行全读 · EVM · T4 镜像、FD 与累计峰值
     dbbd292e8250f83b9a4ee717e397cb748109bff65f9a5229ef18d6656973587b
A389 tools/benchmark/examples/netifd_renewal_cpu.rs · 277 行全读 · EUVM · T4 校准、交替与下游排空
     f7de8b26901a716926a2b5558471bda223a49ad9f9207db2381ea6cc2894805f
A390 tools/benchmark/src/affinity.rs · 80 行全读 · EUVMI · T4 线程亲和回读
     b00bb84aa4e82d4cde4869152dfc723cf57408ff13d5a31a05d2dbac27a1ee21
A391 tools/benchmark/src/child_cpu.rs · 118 行全读 · EUVI · T4 子进程 CPU 和 LP64
     44971757d482e781ffc5bdc4f775d9047bd5c00a5ba4f34356c9851eeabad107
A392 tools/benchmark/src/cpu_clock.rs · 119 行全读 · EUVI · T4 时钟与校准抖动
     27f4e87d20c4cf0ee6446f541e7bf3be9dd9e22a70a68cc32a7bf701c6bffd6a
A393 tools/benchmark/src/event_evidence.rs · 221 行全读 · EVMI · T3 事件后缀、归一化和重复项
     815f1792752abe9608f8339e9acf765caaac02cb0ebaf2fe2a22c84a7ca8ba25
A394 tools/benchmark/src/exec_journal.rs · 253 行全读 · EVMI · T3 严格与留档口径
     5ebd976f971d0b1854baa388e641efeeae2dddc661362628eb147c71bd84b356
A395 tools/benchmark/src/fw4_output.rs · 89 行全读 · EVMI · T1 排序兼有空白归一化
     e04460db604b221fa18c356ac41ab0deba0de490e88301ca4229a5470fc27b77
A396 tools/benchmark/src/main.rs · 1609 行全读 · EUVM · T1/T4 校验强弱和计量窗口
     b86352be7024c708c02d0d0eabdb69e5823e17397b81934d04da87267d3deb71
A397 tools/benchmark/src/registration_perf.rs · 291 行全读 · EUVMI · T4 ACK 与计数窗口
     24246f5e250f86cbf00f1938ed9186dc935f5a7f332b7c2719c9db1d37484c5b
A398 tools/benchmark/src/registration_phase.rs · 366 行全读 · EUVMI · T4 线程和插桩时钟
     8bb5b385bf8681dfe4707e2492a30d3ac788c519e6e6bd627de8ee98487b47fb
A399 tools/benchmark/src/reload_exec.rs · 416 行全读 · EVMI · T2/T3 隔离与回复
     529ee6b3423cc630da84584e0d1d00f827bbd56108d3faa745b25aa592e93c16
A400 tools/benchmark/src/reload_fault.rs · 162 行全读 · EVMI · T3 用文本换行定位故障计划，有边界
     1588c268093bdb4ea61e1ff4fc6872ea55ce939862d4f0e855fab4ff4479568d
A401 tools/benchmark/tests/fw4_cli.rs · 160 行全读 · EVM · T1 CLI 对照与归一化
     3fdf2eeb015b6b5d5b35dd3097dc38c7d8ca5d7acf8bb13bd3d26cae634b7464
A402 tools/benchmark/tests/isolated_gates.rs · 109 行全读 · EVM · T1 选择与门禁负控
     b2d58874ef786d923d7c444f731b4978a5c4a7d1aea125826b2260c13f88e718
```

</details>

<details>
<summary>A403–A443 / dnsmasq 辅助探针（41 文件，5,014 行）</summary>

```text
A403 tools/dnsmasq/cache_expiry_screen.rs · 332 行全读 · EUVMI · T9 过期预热、摘要、分配分档
     a0fa9c10011ff6d3d097d940f050a33b5b1aa0b10e9ec1f9bfcf23e50af57f60
A404 tools/dnsmasq/cache_metrics_probe.rs · 140 行全读 · EVM · 同版双入口，C 预期另需驱动
     40c69f6e466e14cde9eb87f084c55e1de05d717767efcd511c157aec7020a4b2
A405 tools/dnsmasq/cache_reverse_transfer_probe.rs · 139 行全读 · EVM · 实际事务、父子视图、计数，忽略测试
     e1a9dd7243f1b05e3e695c3e7c6fbc0bba8db2c622c754211740f5a066c13e57
A406 tools/dnsmasq/dhcp_arp_probe.rs · 167 行全读 · EVM · ARP 编码和重试，网络路径需隔离
     d33b9081d86d1b10436e2ac7f1234c732b248d107daa1df52fa9183d6f4dc5df
A407 tools/dnsmasq/dhcp_destination_probe.rs · 79 行全读 · EVM · 离线回复目的，无发包
     4700ae3bb8867644f65b5986e40f313e3b9c70f975a3fc66e0648abedc675c19
A408 tools/dnsmasq/dhcp_event_order_probe.rs · 162 行全读 · EVM · T10 真实夹具文件与发送失败顺序
     bec1f055168c9c30c011af14b80587115b75ee543131c076e814834a77c0244c
A409 tools/dnsmasq/dhcp_events_probe.rs · 90 行全读 · EVM · T10 事件投影未冻结时钟
     a7e3e03663fe05d7b4e169d291a5b3eb06c0ef4a3f110dc7d6466ff8905cca8e
A410 tools/dnsmasq/dhcp_icmp_probe.rs · 107 行全读 · EVM · ICMP 缓存及隔离取消
     482be0041e84f8dec84c9be03fe687103ac5188b9ff07753785d8b4f90936020
A411 tools/dnsmasq/dhcp_message_metrics_probe.rs · 182 行全读 · EVM · T10 状态计数非守护全路径
     b02f53ad84372296c7332c2c85648c5ba33db4f7bdd3b6579ea0c822eb954766
A412 tools/dnsmasq/dhcp_persistence_probe.rs · 209 行全读 · EVM · T10 模拟 I/O 和发布
     040b851a739285cb7e6b3a8be4da28331e8f72e4a9b09b5ffdd6435b3f8bafc8
A413 tools/dnsmasq/dhcp_probe.rs · 369 行全读 · EVM · 离线 PXE、租约、选项、脚本
     e8789069da6aef3f06674206648cd91b447826a0d93c875cb1bfecd1e53d2bef
A414 tools/dnsmasq/dhcp_state_probe.rs · 270 行全读 · EVM · T10 独立时间及租约，固定策略
     1a6bc3007363e3536f0baef1b8b5330bbfe338707fd4d41b6f04060766c3ec87
A415 tools/dnsmasq/doctor_packet_probe.rs · 64 行全读 · EVM · 静态改写、回调、停止原因分流
     6a7c4ef3b1a56ad6f04ba1d7303d3c46bb2f4c30fb49af8879f745ca98dddfef
A416 tools/dnsmasq/hosts_line_boundary_probe.rs · 47 行全读 · EVM · 同种子行重哈希负控
     8ed39194fc917c5e046406efd11626cf9e242761f4c25d3aeca5d2f01cce34d5
A417 tools/dnsmasq/hosts_rotation_alloc.rs · 139 行全读 · EUVM · T9 轮换净驻留与恢复
     2d7aaaa9a758bcca7e931b19b452d99ad0395a66424ba4577a82b121fa67ef28
A418 tools/dnsmasq/lease_cache_probe.rs · 108 行全读 · EVM · 前向发布阻挡，记录缩减
     ed74138bc69b92fe5bae5eae053da58b42406ae267d51c5d64d25e77adadc5d4
A419 tools/dnsmasq/lease_metrics_probe.rs · 76 行全读 · EVM · 分配/回收/恢复计数
     301461b39c1e8ba747f30c13f6448fec61ee4c626cb2658b9974bc9f86a58f3a
A420 tools/dnsmasq/lease_names_probe.rs · 172 行全读 · EVM · 批量重放、时钟、无动态缓存
     e2690cca4ebbe0a02b867db266cfedddb2d24ac193b75f94cba2dd9c81a05ba2
A421 tools/dnsmasq/local_answer_probe.rs · 119 行全读 · EVM · T10 NONE 混合
     af3611192b412106cc7d1ae479de036d220bf68330caa147a0502a720f6e745e
A422 tools/dnsmasq/m6b_resource_main.rs · 103 行全读 · EVM · T8 排空与帧 API 漂移
     130103f3ffc68901207db5c027b7256540aee09371809b001a98b6d53a2878e7
A423 tools/dnsmasq/m6b_resource_meter.rs · 240 行全读 · EUVMI · T8 全局计数、分配失败
     7a645fe664d92d85fce2355b26821dcf8dd5480c69880fb51401274017761603
A424 tools/dnsmasq/m6b_resource_roots.rs · 246 行全读 · EVMI · T8 无持有根快照
     34be8bb63f8a2d4702b60f35e9a766e9c4da5b3701bf8a1c3d96c1f6ed953fcd
A425 tools/dnsmasq/m6b_reverse_order_rust.rs · 69 行全读 · EVM · 副本 LRU、哈希与反查链
     a99d12d53603fb88909006a58143a8d1652e1a237744b7fb8d15ffc87e367a97
A426 tools/dnsmasq/reverse_cache_probe.rs · 72 行全读 · EVMI · T8 生成标记和参数
     c07122be0d059e1e9c2d7a8f8344e4d14611192bff06f70527fc2c903efd32fd
A427 tools/dnsmasq/reverse_cache_state_probe.rs · 38 行全读 · EVM · T8 Slot 形状
     5ef1378274af7d61fac45a88d4df4d22f77b7be9d563e73a19c667b54b2de711
A428 tools/dnsmasq/tcp_connect_probe.rs · 98 行全读 · EVM · 取消与截止时间，依赖环境
     628055f33290ea6fa7a4bfc9f7eada6262a29d0141c115f76c88404be63bbd62
A429 tools/dnsmasq/tcp_snapshot_chunk_screen.rs · 120 行全读 · EVM · T9 分块快照组测，构造和命中分段
     7844d55e956d3a1d7b757574c47474a7ead6512e9fb0649b588fc10bad7a1af1
A430 tools/dnsmasq/tcp_snapshot_chunk_screen.slots.rs · 66 行全读 · EVM · T9 32 槽可写分离
     3a8e5cacda6ab4c4570c9691a34f998a48f885d1d5697c441e3caa81ce4fd233
A431 tools/dnsmasq/tcp_snapshot_inline16_screen.payload.rs · 82 行全读 · EVM · T9 长度门与双释放序
     dbeb70156053ffba4963b28b5dc0502e38360f99a82d2bce6549eaac2741fe90
A432 tools/dnsmasq/tcp_snapshot_inline16_screen.rdata.rs · 39 行全读 · EVMI · T9 16 内联与堆
     62182ec2d9f55663593d954217d459ca3629e70e48953013b598fa3c13053ea3
A433 tools/dnsmasq/tcp_snapshot_inline16_screen.rs · 125 行全读 · EVM · T9 内联快照组测，另量对象密度
     60c3da6edddfe534c34b5f005f887a1df4b2366d761fbced14376e591a797db2
A434 tools/dnsmasq/tcp_snapshot_one_index_screen.checks.rs · 71 行全读 · EVMI · T9 访问顺序及保留副本
     26eaa866a09ef99f3b1699925ade92813ba0cbd47ddf86c9fbb265fe5ce79392
A435 tools/dnsmasq/tcp_snapshot_one_index_screen.index.rs · 82 行全读 · EVM · T9 单项和多项切换
     0782108ea2cd3a6885522dfa707b7f9941100068a94b27ae2f64346d9210a93d
A436 tools/dnsmasq/tcp_snapshot_one_index_screen.payload.rs · 16 行全读 · EVM · T9 索引释放平衡
     1cf79332efa95b18cddb822ca19f755d558c3bca6bceb54739040ea8462c162d
A437 tools/dnsmasq/tcp_snapshot_one_index_screen.rs · 122 行全读 · EVM · T9 索引组测，非端到端延迟
     d5bdea6173a906f39d59bb5f3efd84a00448f33d9fe2a2571dd07d5bdc3a7e3f
A438 tools/dnsmasq/tcp_snapshot_screen.rs · 130 行全读 · EVM · T9 顶层 COW 合成延迟
     59909dd61eae492e8d95472e8ceea71f91e03977b3ff61657d2a743e74fc3dfc
A439 tools/dnsmasq/tcp_upstream_probe.rs · 34 行全读 · EVM · T10 路由与交换错误合并
     f61fef4b8ef4e600ef5b20adbc89d428051109955c162b757ae0b28c00c28c18
A440 tools/dnsmasq/tftp_listener_probe.rs · 54 行全读 · EVM · 隔离 TFTP 轮询与 stdin 停止
     fbee06374351d79b26a93befd5da2d554518ad0032f613dacb0c314b70dcc66a
A441 tools/dnsmasq/ubus_publish_probe.rs · 20 行全读 · EVM · 仅覆盖隔离注册与持有，不代替掉线恢复
     ac8c3ec3875445eb2ff9274e7c6453dc9fb322df402007a0ce46367db836f052
A442 tools/dnsmasq/ubus_service_probe.rs · 183 行全读 · EVM · T10 合成指标和 stdin 预读
     0f7d718f804de8dfb1673014079ea962145cf61303ff4aecb45378dfb3c518c5
A443 tools/dnsmasq/udp_query_probe.rs · 33 行全读 · EVM · UDP 接受与表满投影
     56c15b6198fa41540989f91abf238f354353cd8317733b23a9b7cf21135e13ea
```

</details>

<details>
<summary>A444–A472 / owrt-tools 与独立检查（29 文件，24,045 行）</summary>

```text
A444 tools/owrt-tools/src/bench/analyze.rs · 986 行全读 · EVMI · TLS/核验范围 T18
     13be4bbd12fa6099b00a55df1fced05db52f63e165b07349dfe3fd23be7c7bca
A445 tools/owrt-tools/src/bench/candidate.rs · 2505 行全读 · EVMI · 可复验与口径 T17–22
     6222b61d7565e08565ee3b23f5671430df3c618d83b7b50aa3d4c49d50dce5f9
A446 tools/owrt-tools/src/bench/candidate_tests.rs · 802 行全读 · EVM · 负控与模拟档 T19
     9377564f9565adc7c3093b59ad101b4d224de6ea9991bf2e88372211e8af13ee
A447 tools/owrt-tools/src/bench/json.rs · 225 行全读 · EVMI · PID 及类型 T22
     60c7253ed7b7068c788e79ca4304082b6e357f5b059dd8f45f1c2b8aba9143d8
A448 tools/owrt-tools/src/bench/mod.rs · 10 行全读 · EVI · T17 接口边界分开采集与分析，冻结计划应共用
     dbc526a9b635c66bfd11ef5f4328332638b727e41ff861aeaf48025aa7312e31
A449 tools/owrt-tools/src/bench/mt.rs · 187 行全读 · EVMI · 随机序列前置 T22
     bab0c606b55dc1a078ae08276edde9a0840e43e7a14cb2604b4ed963ad6e19ad
A450 tools/owrt-tools/src/bench/run_candidate.rs · 2331 行全读 · EUVMI · 计划/身份/发布 T17–20
     e5ecdf9596d319f43cf42a5e4dc7fdc0178914681890bef6a9d740de51e29d98
A451 tools/owrt-tools/src/bench/run_candidate_tests.rs · 375 行全读 · EVM · T19 保留模拟失败轨迹，另需产物身份
     16be69d1728eedab5b25be8711c1bb33a0ad7b198b8c0778a92ba5e197bbc221
A452 tools/owrt-tools/src/bench/stats.rs · 310 行全读 · EVMI · 精度与 n=1 T21/22
     ee3a68a99c920fc767de5be3324930df9bde476d213c51032283ad515d536d74
A453 tools/owrt-tools/src/cargo_build.rs · 232 行全读 · EVMIU · 工具链身份、复用键 R5
     5a5c9ec9acb5412e047c5c288dd9de5cefebf497a7939c9cb3e9b9a07c61b8f6
A454 tools/owrt-tools/src/core_manifest.rs · 94 行全读 · EVMI · 归档摘要与目标声明 R5
     f56f91e842b41002c824bd299ee051abe64f0ff9f3d6d396712a71ceba24d6d0
A455 tools/owrt-tools/src/device.rs · 2054 行全读 · EVMI · 设备验收口径、采样、备份 R12–14
     6f3f644fd3275a5de177d9e0f559aa4fb0777ce345777e7c3b6769c1e3fb3d67
A456 tools/owrt-tools/src/device/tests.rs · 1146 行全读 · EUVM · 模拟只走部分链 R12–14
     d41144843ab385ee409a8a5183a59ae8094640d9a632137dd47d3d7ee8e33801
A457 tools/owrt-tools/src/dnsmasq_ci.rs · 2235 行全读 · EVMI · PGO 重建和诊断分离 R15
     daa4003f8160aee7aeeaef676d588ee96d14a7b56c24ab3ee51c299585ba9699
A458 tools/owrt-tools/src/dnsmasq_package.rs · 2058 行全读 · EVMI · SDK 核验与独立包边界 R15
     da72612d465d29a3df19a6edef020bf9fc5d54bc9a32f1a029c49bad0a8041ca
A459 tools/owrt-tools/src/generate.rs · 299 行全读 · EVMI · 生成表、缺失分支 R8
     ac0f13cc93a3027d757289e3dee95a060762fc296ea05f2ab7b19db3b280296a
A460 tools/owrt-tools/src/history.rs · 66 行全读 · EVMI · 历史对象映射唯一性
     904e953e181aedda2a2188b34e9b70f55de6d01428b4faa2335a38b9c54c01d2
A461 tools/owrt-tools/src/main.rs · 132 行全读 · EV · 入口与工具别名，json-field 非串亦可输出
     d6d2ba1fb324ae29b06c1226902728c4882dea31d19af53274c9b4d7f04faada
A462 tools/owrt-tools/src/native_check.rs · 839 行全读 · EUVMI · 现版夹具缺内核所有者 R9，模拟迁移 R10
     4fa8807bcd0171d74fd034c1e810f3bbe3588e451de0920089f1339edf659cf4
A463 tools/owrt-tools/src/native_image.rs · 2740 行全读 · EUVMI · 安装/文件核验不对称 R9–11，校验表 R2
     97b31c1aaabd00272f4cb11337e20eabedfd9b163f54c74a1c28ce0e90613836
A464 tools/owrt-tools/src/native_release.rs · 505 行全读 · EVMI · 旧 Rust9 清单边界 R11
     01469a777e9f30e0176036d2e6dae9ebf876fc3a57b217689df0a591d62c2a6a
A465 tools/owrt-tools/src/pgo_wrappers.rs · 619 行全读 · EVMI · 编译/产物双回执 R11
     f43dcfa1ab763d180e94f3aae3469ab9c2603d9f3e00811d9356848d79aa2baf
A466 tools/owrt-tools/src/rust_check.rs · 694 行全读 · EUVMI · 工具链/unsafe/命名空间门 R7
     3ee9b047f9b15a9c9277fc60b1e92847ce06feaff4a0713f153dc1cdb6f11f3c
A467 tools/owrt-tools/src/util.rs · 1112 行全读 · EUVMI · 临时对象、子进程 I/O R6
     61ac87f6980fda0a4d1b50e430b46ef49d42a66b22e0674da535566974878b43
A468 tools/owrt-tools/src/warnings.rs · 207 行全读 · EVMI · 缺日志零警告 R7
     b3236f2b6def8c8eb3564c1605a15c61e46389da8ec1d873984b36466d4f8498
A469 tools/owrt-tools/src/wed_profile.rs · 844 行全读 · EVMI · 测量格式和决策 T23–26
     500e3e50834117b2f313db541fe521f1a156a9a20f764177e39cc710118fa1df
A470 tools/owrt-tools/tests/scripts.rs · 375 行全读 · EVM · 假构建只验证打包 R5
     a092f195cecd6ad903fdf9e14b95f8fe1bdca82a0e6cc2cf7e73509b9881d1e9
A471 tools/platform_gstrings_probe.rs · 25 行全读 · EUVM · Linux 平台回归契约，未执行
     f8a32a0a383852a0f709599c0ca15c05cacec9eb0b77f87bfbbecbd397ebb2c1
A472 tools/ubus_depth_check.rs · 38 行全读 · EVM · T8 树与直写投影，原驱动缺
     cda9c48628863d1803f90529ab0226745e13ed0ae4bc7b1abbe6ec97056498ff
```

</details>

<details>
<summary>S000–S013 / 工作流、入口与归档恢复（14 文件，808 行）</summary>

```text
S000 .github/workflows/ci.yml · 54 行全读 · host-tests 触发及缓存 R16
     9bf0897c06db590055d65cf40a80523804be21e2fb3b05fd40c7cebc813e780f
S001 .github/workflows/dnsmasq-pgo-candidate.yml · 111 行全读 · PGO 工作流 R15
     e6028c3d5bf8721aeef9c183d9b0892580c01a4a9f8c91565d4630687c822971
S002 .github/workflows/mt76-wed-kmod.yml · 34 行全读 · WED 单模块验证 R16
     5b96be759ee52c2da3ceaad619d2809939bd206e1b396db429a71368e1d2c413
S003 .github/workflows/release-image.yml · 177 行全读 · 发布工件、上传 R1–2
     b2f0db36a31e7de7e3afe569a9dba77630ed4de1e8bc6f3ac687e8ca3315636e
S004 .gitignore · 25 行全读 · 私有目录、生成件排除
     cc2cc94dd47ed3b3dbf89fd2aa465557c6db7057ccdca3b1021eb3ea93845156
S005 Makefile · 92 行全读 · 本地入口缺内核步骤 R1
     f84491d65daefe3a3642cc039a38e05df3d43b29a9dc3a6e494f63d26247cc12
S006 archive/h1-physical-recovery/patches-h1-3a/0001-mediatek-nmbm-read-only-recovery-mode.patch · 272 行全读 · R18 离线原对象与适用性核对。
     e4e2051510864c6fdd18ff0db6b3aa792b75398d9fd1ca51e0b7bf1eeed9454e
S007 archive/h1-physical-recovery/patches-h1-3a/recovery-overlay/etc/init.d/bootcount · 8 行全读 · 只记录回执，禁改启动计数。
     8885cf1df3ea8724a41dbddbe7bd14e5f534de56ace06631634fd78c7bcd07e7
S008 archive/h1-physical-recovery/patches-h1-3a/recovery-overlay/etc/init.d/done · 8 行全读 · 阻止覆盖层收尾。
     c12ef41bc3b2dcba6753d8844be456fb5dae39d268d91669c46e724b1009e1bf
S009 archive/h1-physical-recovery/patches-h1-3a/recovery-overlay/etc/init.d/ubihealthd · 9 行全读 · 不启动持久健康扫描。
     ef0c9cb8d5d08f5db8a73598f9d8534ce0d4cfc45516491a2847ea96c752e5b6
S010 archive/h1-physical-recovery/patches-h1-3a/recovery-overlay/etc/uci-defaults/ubihealthd · 4 行全读 · 不注册健康扫描默认项。
     6d4021868f566c89c2fb4f2328d34f3983c22acd3b7a9fe679097fe0652bb4cb
S011 archive/h1-physical-recovery/patches-h1-3a/recovery-overlay/lib/preinit/07_trigger_fip_scrubbing · 3 行全读 · 不注册读取触发钩子。
     ee91d8a8e4531acdc2c14ae25d1696374d41ededaeb254ed216dd19910fe57e0
S012 archive/h1-physical-recovery/patches-h1-3a/recovery-overlay/lib/preinit/80_mount_root · 3 行全读 · 不注册持久挂载。
     cdb85e48bd14be15bf2a07594678b8f480d14252aed96f922c9b44ccdb1caab5
S013 archive/h1-physical-recovery/patches-h1-3a/recovery.config · 8 行全读 · 仅 RAM 候选，非发布配置。
     570242ff4fba6485b8a12b15834a38a52f3413ec4f680f58d13306aa256b39d2
```

</details>

<details>
<summary>S014–S045 / 组件构建、锁图与语料（32 文件，1,954 行）</summary>

```text
S014 components/dnsmasq/Cargo.lock · 91 行全读 · R19 审 DNS 锁图。
     051b72b989162908e57a193d4749c6cfb638d276cc9630a7989483ccd43812d1
S015 components/dnsmasq/Cargo.toml · 45 行全读 · R19 入口和测试 feature。
     fa5f41caedcaf8a0dc10ba559b784dfca3a2ddf5f785c70573a61218c48aba78
S016 components/dnsmasq/fuzz/Cargo.lock · 172 行全读 · R19 外部驱动与生成依赖。
     77ea5ba66498564ebf01d0af1e01563fba9aa6d0d443cc249ff6a1b50c8cb408
S017 components/dnsmasq/fuzz/Cargo.toml · 47 行全读 · R19 五个离线测试入口，未执行。
     db488a9edd27655ad3f93a11e70476debbaf9545f27676f07293087a5f3ee7c9
S018 components/dnsmasq/fuzz/corpus/dhcp_packet/seed · 2 行全读 · T28 转义文本混入另一文件标记，未执行。
     824ba58133a7691ce652e09c3321df6606c960bbcc460ba2008cfe9b7df9af4f
S019 components/dnsmasq/fuzz/corpus/dns_wire/seed · 1 行全读 · T28 转义文本，未执行。
     3d38382c95da6b05c57df4ebd32783f5380c7106893bc35f5eff588587b36791
S020 components/dnsmasq/platform/Cargo.lock · 74 行全读 · R19 平台子包锁。
     ea28a10076b7260427dd95cfb980a6421ac79ff38fed3ccf24ea3391b77bb627
S021 components/dnsmasq/platform/Cargo.toml · 13 行全读 · 父包持有进程测试。
     74e791aad1fc044375c91883ec792b14a40375aa7c09b10a524faa86a7d1936f
S022 components/fw4/Cargo.lock · 92 行全读 · R19 解析 UCI 与状态 IPC 锁。
     cb0fddc4d0b1155f50d75cf36f14af376882aaefcac7949fc1702d7bed55f193
S023 components/fw4/Cargo.toml · 25 行全读 · 单独入口与 release O3。
     14db04bae89a85912d6f239e3b0c1d33ff0ad693f86e4966c2f20f64c8eab087
S024 components/httpd/Cargo.lock · 274 行全读 · R19 rustls 0.23.47 / ring。
     9258819d8c0fab86c6526d95afb5839349fb84bfb4fa0578fc4dde061cbbf372
S025 components/httpd/Cargo.toml · 25 行全读 · 锁版本与 semver 下限不同。
     ddfcfce55f0500879f67a7fd546f3652d2e1bcdc105397b025a67b369cb6e518
S026 components/logd/Cargo.lock · 83 行全读 · R19 共享平台和 IPC。
     910d1179941b2a637480eee6ac55ac3f083d6a7bad197b6f16405330b81ebc26
S027 components/logd/Cargo.toml · 24 行全读 · 守护进程入口与 release。
     2832bbcc5ac87724ed13f2465e61604a120324eb299f85ce4147662c2a5a9fb2
S028 components/netifd/Cargo.lock · 92 行全读 · R19 网络依赖闭包。
     8e76645c779ff2560b64ea05f5f0c9a233c3bd1aeb48a0a3ec4e60c3b553172a
S029 components/netifd/Cargo.toml · 30 行全读 · bin 跑测试，lib 关 test。
     24082d9fa8d9fcd0be32f2d48955563f9e61482b919bb813391afe73306a93e9
S030 components/odhcpd/Cargo.lock · 103 行全读 · R19 额外链接 netifd。
     c818453826aea8f6c56990c9e44982d4d02f31cce92f001d7bde377c6f0a3e73
S031 components/odhcpd/Cargo.toml · 26 行全读 · RA/DHCPv6 服务端。
     b56269b4d08596eb5f4590024f71896f4e15e106edafe13942270cbeef0f880a
S032 components/platform/Cargo.lock · 66 行全读 · R19 基础依赖闭包。
     1502a656d5b801ca5a77fe934e09524aace1644774a37e66403010b8b606e8e6
S033 components/platform/Cargo.toml · 15 行全读 · rustix 功能合集及进程测试。
     9af5fe712a63f3bb3d616b09d8d987f075d17ef4b4b5c5ab64d17b1f91336ce7
S034 components/procd/Cargo.lock · 83 行全读 · R19 进程与事件平台锁。
     f2eee3ad0163ff27f3a2a34e5944e37e3269c51f34071b09533459a85573beea
S035 components/procd/Cargo.toml · 39 行全读 · 库入口、专用二进制与测试。
     014e01aa0ac1e39fe0b2b5319a1fd6914807b3a4fccf69a16a6abb94f89d1b80
S036 components/reload-config/Cargo.lock · 92 行全读 · R19 UCI/IPC 平台图。
     af7c6a3ca2000ec5117c3564f416f814d706c9b9fa6b9dbbe4040a4b719d1d25
S037 components/reload-config/Cargo.toml · 25 行全读 · release 优先体积取 s。
     2b90054d5a06f1c3578ba7cf35f396eb8eb548c74c16d205106e0c809ac064f5
S038 components/rpcd/Cargo.lock · 92 行全读 · R19 会话配置与 IPC 图。
     74976da5b719bb4205e4af2b0f16ec0eef6d35e951273347e4499d02aec52eef
S039 components/rpcd/Cargo.toml · 25 行全读 · 描述低估核心职责。
     e682a446f5b44e8459b9b0274e0069fdfb0c048203354408620207588907de40
S040 components/ubus/Cargo.lock · 74 行全读 · R19 客户端底层图。
     0bade62627597d44899f8725bf2fd5b33b851ca2b6930b0f3951ba662538d162
S041 components/ubus/Cargo.toml · 16 行全读 · B 系列共享 IPC 库入口。
     051b66657d40f5d7a43911068c375d1c647b758c5d8e44f852be11150d64915d
S042 components/ubusd/Cargo.lock · 83 行全读 · R19 broker 与协议依赖。
     61ca8995b61476f08ba42ab9f75322f6e8550ec4d7a107c7bef7006cc2b71246
S043 components/ubusd/Cargo.toml · 24 行全读 · UB 系列独立守护进程入口。
     4350008b01400b226365553d090e38cac25baf7823aa27d1939f97f7affc3b72
S044 components/uci/Cargo.lock · 74 行全读 · R19 配置库依赖。
     9ce14016ec3138bae6d48dcd14445e5338a3b2f67ab7e44d8cc31a1434fe67d9
S045 components/uci/Cargo.toml · 27 行全读 · 平台入口 + lib。
     4e8bc6f5f69e76657b3b9f6726312f2d19a30b84f1e878a707c5f378cf060df9
```

</details>

<details>
<summary>S046–S070 / 历史试验补丁（25 文件，5,141 行）</summary>

```text
S046 docs/reviews/r100-event-epoch-fix.patch · 59 行全读 · T51 清理代次。
     83a94cc7d21c4177c2230b6a3318e9eb199f57d89a2056f825e3f639107c7a41
S047 docs/reviews/r100-event-epoch-repro.patch · 44 行全读 · T51 卷回夹具。
     59381fafc2d700094c7ad07946ea6f6dbcdf6828af6691b74d25ba55aeca2376
S048 docs/reviews/r100-registration-stack.patch · 374 行全读 · T51 栈回复与事件借用。
     02efd019665d0c040effaa1705258ef10fac1c44b0261a3dd4ae32b5db8e1949
S049 docs/reviews/r105-rx-spare.patch · 282 行全读 · T51 共享备用块。
     cabb730c2f1b84aca3d2d73f6b141ac55635cb7bd6395eb823283b39b6e597eb
S050 docs/reviews/r106-rx-threshold.patch · 297 行全读 · T51 八连接阈值。
     1c415afb04eebe0551b0cd02f28b99fa0307ab8f2088ef8488a0352b945c97fb
S051 docs/reviews/r107-rx-threshold-specialized.patch · 302 行全读 · T51 常量特化。
     5515ab3c27975bd82cf32d83989a47a4c09f3bbbd2e71028f5ec93b240305cf8
S052 docs/reviews/r108-rx-inline.patch · 300 行全读 · T51 强制内联变体。
     42a20b813aebc6180e2d6ceba46e236d89b9aa2adcff55789a558150dddac731
S053 docs/reviews/r110a-stack-rx.patch · 425 行全读 · T51 读轮次共享栈。
     9fe36641bc9fa7550cdc7a2c154de028e5a3773fac86aff5633ab62754c78b5c
S054 docs/reviews/r111-rx-lookup.patch · 30 行全读 · T51 派发后重查。
     db72996f4e90375ca925aba2842cecc8e136c1d9950f32f2c53cbb1ede07f656
S055 docs/reviews/r113-fd-boundary.patch · 362 行全读 · T51 前缀边界变体。
     fd74c19854dc991d1ef5ed90d03637af9d02ecae79af11b4a3e1cb86bf071fab
S056 docs/reviews/r114-borrowed-dispatch.patch · 299 行全读 · T51 借入与延后持有。
     fd7056559f5e09f97ae87e9c8a39e7e888c4b0a6a149ab208e7294e2c931dccc
S057 docs/reviews/r95-ubusd-4k.patch · 148 行全读 · T51 分块变体。
     ab77b56df1369d2cd3783863f6c7d17c6fffea5e82701a860a149a80e818cc0a
S058 docs/reviews/r95-ubusd-range.patch · 249 行全读 · T51 有序查找。
     9f21c53877407b568dc660fe95f8837ac2c57c6474f45a4609e7b7832744edb5
S059 docs/reviews/r96-ubusd-path.patch · 66 行全读 · T51 共用路径。
     41d2af97aeb0fec44fd670e81d2a11bd8419ff2e472fdca36875de7985cef28b
S060 docs/reviews/r97-method-storage-fixtures.patch · 120 行全读 · T51 请求堆夹具。
     d4bf3cb2deebf10838b8506331bde14790d29811e88189d8623c19fd44a5544c
S061 docs/reviews/r97-method-storage.patch · 157 行全读 · T51 方法字节。
     d1ab48bc011e9c191613662b9577a4a3f8daf0a27b5f2f2c698eb03f663a7b6e
S062 docs/reviews/r97-reference-client-clock.patch · 170 行全读 · T51 进程时钟。
     2fd71951a6dd5e5a8f9152657fc92cd9c03b0a4d8728445fe7bf8ade5b4f797c
S063 docs/reviews/r97-registration-client.patch · 48 行全读 · T51 注册周期。
     5847f7f3a873485a5740a86c58075ab4b79252e76320ef18409edbf52d25b12b
S064 docs/reviews/r98-event-borrow.patch · 205 行全读 · T51 单次编码借用。
     7a38ca1adfd8cdcbcea167e905102f98e49b6dd7be7ea5615f6eef90698f27a6
S065 docs/reviews/r98-event-client.patch · 84 行全读 · T51 事件排空。
     5569a4fe5182eb553447455ffab4bbd0c3fedd351d975baec2283908076aceb8
S066 docs/reviews/r98-event-lazy.patch · 176 行全读 · T51 首次匹配再编码。
     76545973751ab69b996a9502c22a0c1d2fd2e7059faae4850f0054d17bbdb41c
S067 docs/reviews/r99-cpu-client.patch · 108 行全读 · T51 配对窗口。
     e1ef2e2e11baa7fbd36c572fcf54c036bca5694ee530b655041b5adac0d83406
S068 docs/reviews/r99-registration-events.patch · 335 行全读 · T51 注册及事件。
     e2f347f14b678b715311d5c4e87f0858d142c58eec56addedc3c1bbf70020311
S069 docs/reviews/r99-registration-reuse.patch · 139 行全读 · T51 组装复用。
     801ff1c1fafc5f3e202e06172dbcdcfdd179ea46ddc128c51a12da32241c76fa
S070 docs/reviews/r99-registration-stack.patch · 362 行全读 · T51 固定头栈回复。
     4715513075da9780884d3f365efc77971101f303cee811d71aa56e696310e823
```

</details>

<details>
<summary>S071–S120 / 镜像、内核和包切换（50 文件，5,010 行）</summary>

```text
S071 packaging/image/05-owrt-native · 19 行全读 · 首次迁移边界 R10
     3b542ca1ae40c0a9a79618bad124487043312610bbcd8c253ed6c729abb84b5d
S072 packaging/image/06-owrt-log-settings · 22 行全读 · R21 首迁与错误标志。
     2aab0ad7c9628afcc905c00566eec5212b202cd140c86f0d521ef0ce1c9eba88
S073 packaging/image/mt7981b/07-owrt-s4 · 6 行全读 · R3 默认网络基线，非自定义覆盖。
     c45dbc07c543eb651a538b3919e4d02317f7239171601aef68b0f2c6a2e23386
S074 packaging/image/mt7981b/08-owrt-dnsmasq-resilience · 10 行全读 · R4 DNS 配置幂等与失败
     4a6a146a4c86719928eef95d38e70193631b9a4b6f13068ed0682932509900b7
S075 packaging/image/mt7981b/50-mt7981b-datapath-tune.hotplug · 16 行全读 · HW2 双频适用性与 init 不同。
     82e9f0ab7f665b0bdd99ecb6055ecf59921d3f12146809b22268dacd63cdb097
S076 packaging/image/mt7981b/mt7981b-datapath-tune.init · 140 行全读 · MT7981B 启动/热插调谐
     5554949921f74cbc8997adae0247ed9c926fe8d7bcdd7f491ec5a50779224058
S077 packaging/image/mt7981b/owrt-dnsmasq-resilience.conf · 5 行全读 · R4 默认容错配置，挂载后才可读。
     78fc77c640942b95b279749eb3679f3f104adb24132095497b5a024d6ce67de3
S078 packaging/image/mt7981b/owrt-mt7981b.keep · 3 行全读 · R35 兼容升级的保留项。
     8e5851ae84c30db2181fd81c164b1111882c36cf0a5b37611c301ede588abec2
S079 packaging/image/mt7981b/owrt-s4.conf · 9 行全读 · R3 业务策略默认值与启动链接分开。
     925e2f4b63fefa63cb57e8b58f9c645973450f575c54a880d5ef5c9709727c3a
S080 packaging/image/mt7981b/owrt-s4.init · 272 行全读 · R3 模块载入和验证
     70e853edfb782cf63a379d8c5a49835d0f99f1d38e2e52865c773ad7a7339dd6
S081 packaging/image/owrt-log-settings.keep · 1 行全读 · R21 日志标志被持久化。
     343206895b3d5618c9389ff70f1a6779b38c6ce952ec9d1346d3c980d69f8e9b
S082 packaging/image/owrt-recover-c · 77 行全读 · 整套预校验、逐个替换 R10
     96d6677abebc2a14012f1ab43f885cf614c96f73bcc189005674bfbda0d81abc
S083 packaging/image/packages-25.12.5.txt · 170 行全读 · R17 旧中间包名清单。
     9540f2cd55a0b97a002857f2ec70385180d5bf175f099bc8a6293f8a2e76c73a
S084 packaging/image/packages-25.12.6.txt · 170 行全读 · R17 与旧版包名相同，非最终版本表。
     9540f2cd55a0b97a002857f2ec70385180d5bf175f099bc8a6293f8a2e76c73a
S085 packaging/kernel/mt76/patches/900-wifi-mt76-mt7915-tunable-wed-red-watermark.patch · 293 行全读 · R16/HW3 试验门、水位缓存非回读。
     d7c26b4f41b4b9af26463515834ea499c2a0ab526fe24fff80e86c6fad0aadee
S086 packaging/kernel/mt76/patches/910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch · 78 行全读 · R16/HW1 正式补丁，逐轮冲刷与预算边界。
     6ae329272cdfef623f402386a0e31da429df886430b90020e04c397c167d4d9c
S087 packaging/openwrt/owrt-dnsmasq/Makefile · 128 行全读 · R15 直接编译与冻结 ELF 双路径。
     9341761969c4791139928fc4a9ddb5eda376c93ae2ff5ffb756265f59cdf284b
S088 packaging/openwrt/owrt-dnsmasq/files/50-dnsmasq-migrate-ipset.sh · 32 行全读 · 上游迁移对更新结果处理弱。
     6affb223dd5a143f9d7f2a5b1284e16a851731d706b71e5dd016f2c010a702f2
S089 packaging/openwrt/owrt-dnsmasq/files/50-dnsmasq-migrate-resolv-conf-auto.sh · 8 行全读 · 保留相同上游迁移语义。
     8e373e9c7f4e2684a694b1aa0443dc81e47eebb124d9040cb7c2fbd22fad71d4
S090 packaging/openwrt/owrt-dnsmasq/files/dhcp-script.sh · 62 行全读 · 环境到热插拔事件映射。
     62c292e28a1d595b5eff38fcc26170ac9c7036b9631362accaa5983a4e37cf26
S091 packaging/openwrt/owrt-dnsmasq/files/dhcp.conf · 37 行全读 · 设备默认 DHCPv4 和缓存。
     a3ab720d8cd674dced9d6c22963a900e700480d9e666285c52c0cf0a418ba5bb
S092 packaging/openwrt/owrt-dnsmasq/files/dhcpbogushostname.conf · 8 行全读 · 保留上游主机名筛选。
     a9fec9132087a29e864e5cd22ec849e8d7f65056ecbaa2f5e4a021626ea46f85
S093 packaging/openwrt/owrt-dnsmasq/files/dnsmasq.conf · 37 行全读 · 注释示例，不计默认输入。
     1e6ab19c1ae5e70d609ac7b6246541d52042e4dee1892f825266507ef52d7dfd
S094 packaging/openwrt/owrt-dnsmasq/files/dnsmasq.init · 1407 行全读 · R20 上游两处差异与继承问题。
     70fb3c6bd057c6981503138b91292182f07c9a0d5aa1aaf0454c34af4ca746f0
S095 packaging/openwrt/owrt-dnsmasq/files/dnsmasqsec.hotplug · 12 行全读 · 时间信号联动。
     ad2b44ee9161d2f2e16c0500cc66e5722d460be524f03c3454781532a779007b
S096 packaging/openwrt/owrt-dnsmasq/files/rfc6761.conf · 11 行全读 · 特殊域不转发。
     0a12cf2bca81cb16a86829502cf94bdd3cba110e73ce6a49990e775a480d768a
S097 packaging/openwrt/owrt-dnsmasq/static-pie-linker.sh · 63 行全读 · R15 静态 PIE 入参和对象身份约束。
     f447d0d45932248069d8287c681b7c6aba01a757a96911e6f8d3197d032aa9d3
S098 packaging/openwrt/owrt-fw4/Makefile · 108 行全读 · R24 锁构建与升级条件。
     9eba59cb63ea800349715e2f6a5c51305ad157ae8102aca71746ed9ad59b4031
S099 packaging/openwrt/owrt-fw4/files/owrt-fw4-switch · 124 行全读 · R24 渲染门、撤销归属。
     b593079900c0c95d05b62cf7ebd4bc3591264028cd4d87e212847d4cd0bf22b5
S100 packaging/openwrt/owrt-fw4/files/owrt-fw4.init · 16 行全读 · 启动序号 S18 早于主服务。
     26fcba28ee4a8bb69413e9e2b7fa20ecf00b37dcc72be6b3c6c17b8ee0393c4a
S101 packaging/openwrt/owrt-httpd/Makefile · 102 行全读 · R24 TLS 构建和升级。
     da4b8fcd766b8d030ce716bc506dd7136156a6e3a737fccf4286a58206980dde
S102 packaging/openwrt/owrt-httpd/files/owrt-httpd-switch · 107 行全读 · R22 检查端口、回退。
     fc5b5839c3307d8bb987c48c7c2e297c8420528e4bb649d375fd9232caab4c70
S103 packaging/openwrt/owrt-httpd/files/owrt-httpd.init · 82 行全读 · R22 参数并非等价。
     d52302c9236543f8b4287883f4afb0561e92ce257a9bdde51963935b96ff2aa2
S104 packaging/openwrt/owrt-logd/Makefile · 98 行全读 · R24 升级与卸载。
     91a407aec44b8b1c8d43588ed3bb4c7747aa52e2c2bfe8001141c1853ccc1af7
S105 packaging/openwrt/owrt-logd/files/owrt-logd-switch · 97 行全读 · R22 上线、等待和回退。
     e068d9166d5653ec6d560a2e7366cf92aa695edab120c05574690aea793d4d07
S106 packaging/openwrt/owrt-logd/files/owrt-logd.init · 40 行全读 · R22 漏继承 logread 服务。
     12101ff68e5a96526e7ba45f298d8582de7cabc7b9f131bb61554b74a17e540e
S107 packaging/openwrt/owrt-reload-config/Makefile · 107 行全读 · R24 安装重命名和钩子。
     8af26c9fb3c1397ccb032bf1b5de092a0317b0b7015b64a8371480854056d7bf
S108 packaging/openwrt/owrt-reload-config/files/owrt-reload-config-switch · 105 行全读 · R24 恢复前确认自身挂载。
     6a9be25c735ea554a63acd396e4b54e4db03c71f0b7fa58e220697d723ab9061
S109 packaging/openwrt/owrt-reload-config/files/owrt-reload-config.init · 17 行全读 · 启动序号 S11 保留首次原版调用。
     d84c4caffa1537726f635b48979718d7f8748c2c279398b50a09a325bcbd51af
S110 packaging/openwrt/owrt-rpcd/Makefile · 111 行全读 · R22/R24 九类对象与启动项。
     8234245bff8d9f99018f2abe2e73ae340a33fed82e6a311b63120a41f81dd4ab
S111 packaging/openwrt/owrt-rpcd/files/owrt-rpcd-switch · 127 行全读 · R22 等待与持久化不原子。
     e1ec940ad043757ebcfbd1dbaf654f9fccf370c03d694f889773b288c46642ec
S112 packaging/openwrt/owrt-rpcd/files/owrt-rpcd.init · 33 行全读 · R22 启动看两种标志。
     685108834bdeb8622cd311f2c58b2be7eac6158354bc9389c40a0f33712d4341
S113 packaging/openwrt/owrt-switch/Makefile · 40 行全读 · R22 文案仍五项。
     c2580acfdd2323b0305651d60337bbf4d617d191ac733e7bc0ce7b4db6ff34d3
S114 packaging/openwrt/owrt-switch/files/owrt-switch · 75 行全读 · R22 实六项、失败聚合。
     27809953f0a0b4ebdb86fba8e34d7fd53abb40a657f81a6cafdad1195d9d95c7
S115 packaging/openwrt/owrt-ubusd/Makefile · 87 行全读 · R23/R24 不对运行总线做安装切换。
     eebe27eab213e23289ce3d95f0877807a701039fd3ac621d59d46cb0b58975c7
S116 packaging/openwrt/owrt-ubusd/files/owrt-ubusd-boot-switch · 78 行全读 · R23 下一次启动与原件假设。
     b0e58f8b33538c961ea2585cce7e3f26aa2c5a777482d7746294fca2f6e6552e
S117 packaging/openwrt/owrt-ubusd/files/owrt-ubusd-verify · 101 行全读 · R23 服务状态隔离。
     25eb49b2d99e021404a0e824e05d7d941adae92a8d2f2848480fc963aa449499
S118 packaging/openwrt/owrt-uci/Makefile · 105 行全读 · R24 首装/升级分支。
     2e94b1d41a35d5e187a427db56e4612e083c3537ae2f40cc93737915ceaadf94
S119 packaging/openwrt/owrt-uci/files/owrt-uci-switch · 136 行全读 · R24 目录摘要不足。
     f8ced182be3c095b182deefee80e0e8e828f0bb66db8e2ea31c3fa72fbc71bba
S120 packaging/openwrt/owrt-uci/files/owrt-uci.init · 18 行全读 · 启动序号 S00 和 preinit 区分。
     736ee9a244e0c909cd49e71635524d9cc51e4af8b516d8f7e26e1650bf37e3e7
```

</details>

<details>
<summary>S121–S174 / 工具链、基准与 CI（54 文件，6,099 行）</summary>

```text
S121 rust-toolchain.toml · 11 行全读 · 1.100.1，aarch64 musl
     1ee1f6ec17057258f9ce195afcfe87a4ae1672a1bc3906e7306e9cc5976a6ca6
S122 tools/bench_device_side_by_side.sh · 52 行全读 · T6 共享初态与丢失败
     44c4ce0c9e2ffd1d28cfe4a34a74bfc346e0d8e8473dee2d9954078cbc0028ff
S123 tools/bench_swap_windows.sh · 56 行全读 · T6 切窗与恢复
     621b4928336a5c370edd8f70e94180113e2231f75859169bab47ee4ef83fa972
S124 tools/benchmark/Cargo.lock · 81 行全读 · 锁文件依赖含本地 platform/ubus
     ab3295215a12e5d093663ed86fc8ea1395516e964456be346a25937c48f492dc
S125 tools/benchmark/Cargo.toml · 20 行全读 · 独立工具，release panic abort
     b3e1241371187d2babaa6aab8749c27e4c6d4a7c71123ca3b01a656703186757
S126 tools/benchmark/build-idle-clients.sh · 13 行全读 · 新目录与 SDK
     c24a0ea8791aaaf9c9582cc07a03d63d8ec9bd6572f88f6867939fa41be8c4b6
S127 tools/benchmark/build-monitor-memory.sh · 22 行全读 · T5 复制路径
     1323fd4f0d5118efa8fe949616cb936aa107b2078687e6da0eab330cdde77b0d
S128 tools/benchmark/build-r131-event-memory-repeat.sh · 18 行全读 · 重复事件独立编译
     13059d0b4df11f558c6dabc113b4a1b7b541eb217e740574641f557cc3cfd269
S129 tools/benchmark/build-r131-event-stress-libubus.sh · 17 行全读 · 压力工具链接与身份
     9d8c585c72d9190f573079d2393d20fa06472ad9763208ad69d63945255858e8
S130 tools/benchmark/build-r131-fanout-memory.sh · 16 行全读 · 8 handler 特化
     9074f6829e6d3821ca30ec52a6e941f65fad96768bd3ed93fbe5ee0a67c5627e
S131 tools/benchmark/build-r132-registration-perf.sh · 18 行全读 · T5 target-dir
     d68ea081a2750c36fdb71696100a6a656f566630c1d0cdb0d54750137f0cb3be
S132 tools/benchmark/build-r137-registration-phase.sh · 19 行全读 · T5 target-dir
     1ccc09f777550111329080beb5982a8610f32caf1cf0f97b4c3495fead9c8db0
S133 tools/benchmark/build-register-libubus-latency.sh · 17 行全读 · 延迟独立链接
     8dbe192210e6c6793c84c81a542d9f0f55cebe03ff665ef07290e9f3cf2dcc3b
S134 tools/benchmark/build-register-libubus.sh · 29 行全读 · T5 只链接库
     eb914b73ec5ed6894b4883bd894fbc4cc2475f1467b6487813928ff929e69263
S135 tools/benchmark/build-user-event-latency-libubus.sh · 27 行全读 · 单次计时特化
     cb6ef0907fc875b15591cd28860f37cb85ac21637cd56fe08ba155073d99ec6f
S136 tools/benchmark/build-user-event-libubus.sh · 29 行全读 · perf-control 特化
     31aa519831d87d53a55fb2c9c8b8189b5526681e6981828d0b085342bbb55d85
S137 tools/benchmark/event_memory_libubus.c · 281 行全读 · T7 字节、回调和屏障
     6a1aa1e5296c5fb4998e8118726931ef39af41eb33563161a6c54eaad304ec86
S138 tools/benchmark/exec_resource.c · 44 行全读 · T6 wait4 口径
     8d558b976ff0d2532f55f540d7d75b140dcaccbb053aa3eaa59f7833e8a332db
S139 tools/benchmark/exec_task_counts.c · 122 行全读 · T6 进程树计数
     44eb1f93aab6b580a7fb0a8bf801207c59b0e1e54e6c7861c12b91d9a5f3ef25
S140 tools/benchmark/file_pages.sh · 49 行全读 · T6 页采集与管道
     0f5c68695c64ad67d804b6dea94ce9bd7bf3e6128273f5a18b4c0e6171c86c63
S141 tools/benchmark/file_residency.c · 42 行全读 · T6 mincore
     75745825706ecee14daf731f5c83d6feba73183bc3a0f6d333c65ed6139204ab
S142 tools/benchmark/idle_clients.c · 107 行全读 · 原始 HELLO/PING 验证，保持期不再查
     35548dccba4e41653f0c6674ec9d56db196bd014053a6c0af20bfabae22431ae
S143 tools/benchmark/isolated.sh · 1423 行全读 · T1–4 基准选择、验证、隔离、统计
     1b91816976dcbfedad6323c9d482eb2f8398a0ae2e34f22be875824d2bdcfff1
S144 tools/benchmark/live.sh · 162 行全读 · T1/T4 在线夹窗与取样
     969a6fbacc096349a2cb4c3f9d61fd56d90394014144ede03d5daab63ac35a12
S145 tools/benchmark/netifd_renewal_instance.sh · 154 行全读 · T4 续租夹具范围
     0f32961f16c2c141e8099fc0a3d2380dca5f238082fc210dd19c4fccdde121cf
S146 tools/benchmark/ns_exec.c · 67 行全读 · T2 私有挂载与根
     05eecba76e7e245a68cd7fd80f5474a0b5bcca7df58cc4c1d492354c5a8c25a3
S147 tools/benchmark/odhcpd_device_ab.sh · 256 行全读 · T7 空桥与计划
     e9a5adb754777fde6c19911ada8315edf557d51f94f636be9a01ac5d72b31ac7
S148 tools/benchmark/odhcpd_device_lease_trigger.sh · 6 行全读 · T7 空租约回调
     5cf87cba3396efba1b3e5fbb7a68dc0e10682aed693050cdb40228b6d25a6997
S149 tools/benchmark/odhcpd_device_probe.c · 576 行全读 · T7 CPU、时延与租约边界
     5e82583b033019e3ddb77925b08ddb1bd64d04ad76df8af6d9000bd96087b31c
S150 tools/benchmark/odhcpd_device_provider.uc · 36 行全读 · T7 合成 DNS 更新
     61e82dda4ff61bc4f19ce12343c7556dfc57bf97398b4e35d2caca623fdf8290
S151 tools/benchmark/odhcpd_device_update.sh · 10 行全读 · T7 序号和订阅
     5f7901c68dc029eb9793bebee2cfafeb85d033c0a519c8fa0e585d631796597f
S152 tools/benchmark/owned_group.sh · 106 行全读 · T6 取消和收据
     df96e3c9a51daa61cbc26fa37849e358ff7d4a3a2937b8abae557391a4d2c805
S153 tools/benchmark/r131_event_memory_repeat_libubus.c · 62 行全读 · T7 驻留重复档
     83fd3d3fee0dcb42466af6c9b9202dffa837334356b687fb092416396a121a5c
S154 tools/benchmark/r131_event_stress_libubus.c · 149 行全读 · T7 慢侧时窗
     d2a1e7a37ef4cc901537b75b35deb602a3d7ae8c25d8af86ca68b9e37ee58c64
S155 tools/benchmark/reference_cache_advice.c · 27 行全读 · T6 advice 非回收证据
     d62b79d411c20369cf6dff773517ef4f215416651d70f5a8f8a68b6f05892e20
S156 tools/benchmark/register_libubus.c · 171 行全读 · T7 签名前置
     fe9f92aa07bf1049663a763617dd69747b8d63cf328d548ad1955ff291c909a6
S157 tools/benchmark/register_libubus_latency.c · 227 行全读 · T7 同时钟和首尾校验
     050625a50cf2ab2bf8bd1ec09c478f63946c350b87cdf48b7f47103dda1584ab
S158 tools/benchmark/socket_constants.c · 8 行全读 · QUICKACK 和整数 ABI
     6224a8ac355e7f17324acf077e021e291abd83e3241061dd5e22f7a72006dc57
S159 tools/benchmark/stack_config_cycle.c · 73 行全读 · T6 真实到达轮询
     d53815dfa61972916587c24dd992446b5c15ad8a7cca6f88ff3eb737d77b997c
S160 tools/benchmark/stack_cycle.sh · 69 行全读 · T6 恢复与验收
     da1ee9e759c56121d67262ed86c1788ccd6cd42483da2a4959d53e479e28f842
S161 tools/benchmark/stack_cycle_selftest.sh · 64 行全读 · T6 前置门与清理
     6de44e5e716701e65e42f026f640b4a54b91a51309be10e7744a874ad6c4ed1f
S162 tools/benchmark/stack_probe.init · 18 行全读 · T6 回调时间语义
     2c228208c0f85af86005a47b8d36b9d9def997fd07010c4beb34d2b17d3dffe0
S163 tools/benchmark/user_event_libubus.c · 356 行全读 · T7 处理器覆盖与预热
     bf320dfe23e05cdfd5451e737ead7729ee276416a9f240fca45e614045f5087f
S164 tools/build_mt76_wed_kmod.sh · 109 行全读 · 900 实验组误当 910 发布验证风险 R16
     a92e83916fac77cb17bb9d297c43e9bf1607c90cc97d7c92eb5773c645ac6d49
S165 tools/cargo.sh · 18 行全读 · fork 标记与 RUSTC 路径
     aee717a80cf24afc7c9af6e491a9123c5d969bc2cdcf49377291cc00ff26afc6
S166 tools/check_abi.sh · 22 行全读 · SDK 结构静态断言 N9
     ae342d22a297116a260456fa7d93784eaf8ec9e4f6df6ceeb16b81258642ea4f
S167 tools/check_mt76_wed_patch.sh · 96 行全读 · 相对补丁目录可跳过 R16
     67f2ef3af69aa9e71baf616e420447eba88b117db4999a7dd5236fd4a0dfeb07
S168 tools/check_netlink_consts.sh · 77 行全读 · UAPI 数值过滤 R16
     08f804064fad9d85dc47fc63b3c83c19b4efcf5a4e5edee53ee960982a3f7652
S169 tools/check_rlimit_consts.sh · 41 行全读 · RLIMIT 静态断言 R16
     89635d9f3c694179ea7f4f9634083e1be464a1283962b59dee5c235e85c3ab62
S170 tools/ci_build_core.sh · 66 行全读 · 固定构建槽缺并发边界 R5
     a7d5a0a583f6a991c071ee5efbcb78666afd958594c7b762cdf68031ff6b19f6
S171 tools/ci_build_image.sh · 341 行全读 · 早期镜像制作、重复构建 R17
     685bfe6e52a71a442701b8bf854b34ba464381923c2ef4621a57eec5ce38371e
S172 tools/ci_build_mt76.sh · 81 行全读 · 当前 mt76 实际编译 R1 / R16
     a7a87da5e2abfb999de00e74da90edb6503073b9d6fe52d3ab335d610f678e5e
S173 tools/ci_integrate_image.sh · 71 行全读 · 最终镜像从 stock 离线组装 R1 / R17
     5aabf9b566e7d50281e32fe9b633347b477f490ab2c5b05ff9b3149eae0d167c
S174 tools/dad_timing_probe.sh · 67 行全读 · DAD 时钟和父 shell 观察偏差 T27
     cfa4c8ff709ee83c4a549beafe5316c1ef7e967b687028c8c07dea53b3ffdd0d
```

</details>

<details>
<summary>S175–S222 / dnsmasq 驱动与旧工具（48 文件，8,120 行）</summary>

```text
S175 tools/dnsmasq/build_deploy_probe.sh · 35 行全读 · 旧 SDK 目标 T13
     08478502247f6dac6d13e8962637022300173497b919c595925e2e77ea0b24fc
S176 tools/dnsmasq/build_reference.sh · 29 行全读 · C 选项与外部身份 T13
     3044f4c84b0ea70cf8553c0dc5208ccbd6e3b9fa9a541197f28fccb0f5a3f138
S177 tools/dnsmasq/cache_answer_driver.c · 89 行全读 · 逐行 flush T11
     2066f1d536b2e25a8bc9659819c8d932bf51192a04b0cb844595fe08a9e980f8
S178 tools/dnsmasq/cache_metrics_driver.c · 69 行全读 · 值域交集 T11
     8063b9afa4c4512418158a1d272616cbeeb14205a389dc638932f35933cf37a0
S179 tools/dnsmasq/cache_partial_eof_driver.c · 193 行全读 · 断言副作用 T11
     94588a0e49a987430f934ffcf3643bcbcc4399623a77517dee6aba6bf1f83cc7
S180 tools/dnsmasq/cache_reverse_order_driver.c · 171 行全读 · 哈希混合仅限对照
     d94b7b204d7e91197d2dd064fb2021c877599b65fef8f9a56d3f1758f4cd7544
S181 tools/dnsmasq/cache_reverse_transfer_driver.c · 107 行全读 · 跨族追加 T11
     3360c37032f61933ac7b6516ec60374eea2973aeb2b37582b0e67e64651601e0
S182 tools/dnsmasq/cache_transfer_driver.c · 179 行全读 · 断言与进程 T11
     578e5db1b31e262de14f02af1ebb26c79e0f9bb70099858f0868924698e20d2d
S183 tools/dnsmasq/daily_usage_probe.c · 189 行全读 · 自测盲区 T12
     90ab0df8706dc8bd43c53853e07cb3c2825b2cc88c8ae880d654827ba64dbe2a
S184 tools/dnsmasq/deploy/dnsmasq-deploy · 518 行全读 · 历史切换身份/回退 T13
     83e8f1a3312e7583b319fc179af6795efae7354ffad5093ad881bd4639f6aef1
S185 tools/dnsmasq/deploy/dnsmasq-deploy-lock-init · 4 行全读 · 占用提示非仲裁 T13
     4947f6dab222031a9169fe9cd777e0408f00f6842e5d98d92af64118cdb28ad7
S186 tools/dnsmasq/deploy/dnsmasq-trial · 177 行全读 · 早期试验另一路 T13
     dfa94d52cb132a181d78b8a0471b49868d9d3dd8bf9f79b00839edbd649f8b74
S187 tools/dnsmasq/deploy_probe.c · 282 行全读 · 本地探活边界 T13
     75d150ff323208a2b1a60c18a09423fd6b046efe653134bce01be1fe20de30bc
S188 tools/dnsmasq/device_perf_case.sh · 164 行全读 · 观测器就绪 T12
     ea03817cd9381ce2f4a919b59b4b5c8456ab06e559a9de4d70ee3c383f88738f
S189 tools/dnsmasq/device_perf_guard.c · 493 行全读 · 路由与探活 T12
     81d7cd6cfa2cf16c8d769d75eff114489e19c8980f770176002343a329607e7a
S190 tools/dnsmasq/device_perf_lifecycle.c · 313 行全读 · 时间窗/计数 T12
     91d55183b1be257c2c87bd2618b6da9a4e72a7ce996f509dd7645f0c41378be4
S191 tools/dnsmasq/device_perf_netns.c · 73 行全读 · 隔离域 T13
     9d61cf294038710f8492a2fc9266997c8d66ade5f4def17e6163f2d6795654d4
S192 tools/dnsmasq/device_perf_resource_probe.c · 282 行全读 · 树采样 T12
     3ff3c4aa5e7a0fbea7c2c51c69c504c3c42066d4839eee716a1e76dd84b803ea
S193 tools/dnsmasq/device_selfexec_lifecycle.c · 624 行全读 · 回调计数 T12
     c46ee8b99ec0f6503e2eb108198e2b8620eda15fe1d1e3ed71eedb352bd6902c
S194 tools/dnsmasq/dhcp_events_driver.c · 19 行全读 · 包装非交付
     e518590741c5f61f589ac70dbd2e135a571e1857d26a42a7558ba023db7e993f
S195 tools/dnsmasq/dhcp_listener_smoke.sh · 13 行全读 · 锁和运行数 T13
     d2fd291ea2097322c704cb3dbb4bb7cbb2ded6b1bdef0508619a273ea3792ad5
S196 tools/dnsmasq/dhcp_message_metrics_driver.c · 90 行全读 · prune 与 wire 分流
     3e53af6c2df15bad8f0f50db088163256a9a7e58812e1ccdb588effc3857409c
S197 tools/dnsmasq/doctor_packet_driver.c · 113 行全读 · 合成事件非完整 ubus
     987be08a5ffc89648f5ca084aa5d8aa9c218887496a4f26d467831017a0fa7fb
S198 tools/dnsmasq/hosts_generation_inventory.c · 33 行全读 · 主机代次计数
     4cca35173d5964b1137bd940b28cdc43f11b6a1d19db5c11ed034e74b67d2cca
S199 tools/dnsmasq/lease_cache_driver.c · 116 行全读 · 命令交集 T11
     5e166e5704ae7b551092cfbeaf4297a13c0a8f112a0929146c9b78aa9efdec84
S200 tools/dnsmasq/lease_clock_driver.c · 4 行全读 · 代用时钟
     211e2fb70e8f75a45e6ea480cd9477f3f50492082b48786ea7b91eb984b3f1af
S201 tools/dnsmasq/lease_metrics_driver.c · 92 行全读 · 恢复标志 T11
     35c71788443c2a6c8e021106953d74720068788046caa30af85f6a20a795e9b8
S202 tools/dnsmasq/lease_names_driver.c · 104 行全读 · 租约名状态对照
     c14781b13d4fe07a045f834934e636c02fa90eae7196da20b755f68e360421fe
S203 tools/dnsmasq/local_answer_driver.c · 126 行全读 · 局域回答非全栈
     cc6a66d9467ede21665945efde1c728a1642ad396f0c7464c0a094199dd526e3
S204 tools/dnsmasq/logging_id_wrap.c · 18 行全读 · 有符号边界 T11
     64ab86dcd621b31c44c6a2dca2d7fb494b1b60cd482a2fd9e81a45cf0c1cf783
S205 tools/dnsmasq/m6a_loadgen.c · 630 行全读 · 序号耦合和计时 T14/15
     f932f729166f9e9f8dfc75c062d123b4d80de41f38b7261276c764c7ac0ee4c4
S206 tools/dnsmasq/m6a_upstream.c · 217 行全读 · 相位与待发上限 T15
     09fd1d28603053bb3255f288d3ffeee84da4da6aca348711f9d0e2e9a94968ee
S207 tools/dnsmasq/net_abi.c · 35 行全读 · 网络 ABI 常量
     e4344fc6283c7a4d41e96a0ee1d36618b1464d478b9257280aa85779f47ca464
S208 tools/dnsmasq/oracle_build.sh · 226 行全读 · 局部指纹 T13
     9fbba6e86c2a3c92c6159c3e294b4bb5bc1b6b7b8985d6d91402a0ff29b41b55
S209 tools/dnsmasq/predeploy_loopback_bind.c · 232 行全读 · 仅启动保护 T16
     f41b15785435773ccaa57c5d84b52d387ee19349ba83e49d534c5c48a800e009
S210 tools/dnsmasq/predeploy_resource_probe.c · 247 行全读 · 树遍历扰动 T16
     129e38a02b15e91fa0d1be6e170a429c161918c13c1ce2af65c371ceee171978
S211 tools/dnsmasq/predeploy_resource_retention.sh · 188 行全读 · 组复用/分布 T14
     712ac6e6b161800e5edf7b98a8b0c8497bdf1c720717c9a6e4938b20737e5d4b
S212 tools/dnsmasq/predeploy_resource_window.sh · 120 行全读 · 单窗/分布 T14
     2a0e7eef9e4ac1c1462b8aef94851c06a24ab559e4ed1a305d03f17edfda4c5d
S213 tools/dnsmasq/query_shape_stats.c · 655 行全读 · 离线解析器通过 T16
     68c4f4b9755cb4c01d97a3d530f2d8bccf1e747a456c7010acea88c66d733100
S214 tools/dnsmasq/recheck_syscall_observer.c · 144 行全读 · 夹具限定与输出 T16
     74f4879b9cdc1b9603d92edaa509a3bbee57b6ced19446f7fa055349defdc814
S215 tools/dnsmasq/reverse_cache_driver.c · 113 行全读 · 旧反查基线 T8
     18a004b826b119cb160bbec182cbffee9c545f5f6b9fff9d6a46fe8c1f88b298
S216 tools/dnsmasq/run_isolated.sh · 11 行全读 · 文件系统隔离 T13
     d89bd1a16e51f87eaf852b8abde479be7b6ee8a654ca3329c2789a462dde2311
S217 tools/dnsmasq/safe_v022_startup_case.sh · 72 行全读 · 启动门 T13
     16006566c149ae3b45d823c19e4cb5a090d143415da3dbd2e65727ce44ff012d
S218 tools/dnsmasq/safe_v022_startup_group.sh · 21 行全读 · 活跃组 T13
     35ae25ce2e5b71e866d91e286a6dfc357b44c9de1934ea12e5786b7628dbe1cd
S219 tools/dnsmasq/tcp_caller_driver.c · 77 行全读 · 缺生成片段 T16
     1e366cefe31dc436793299ba5f8209ecdca58bdde380ec979933e7b9b39b0619
S220 tools/dnsmasq/tcp_upstream_oracle.c · 76 行全读 · 合并失败为 NONE T10
     bf04423ce8d41cf692a3f99f89e018a46ea2d943fe186d8d06faac0a5425b773
S221 tools/dnsmasq/tcp_writeback_subscriber.c · 115 行全读 · 就绪不代表成功 T16
     a48d507c5f216adc300ebc6852768b043d564d98a7f0aab7b6ccd9602af3bc2f
S222 tools/dnsmasq/ubus_contract_client.c · 222 行全读 · JSON 状态 T16
     007792f12929ba95a041460a760e0ca43273394c53721427fe8b3862b5ac9da5
```

</details>

<details>
<summary>S223–S258 / 部署试验、恢复和记录（36 文件，4,505 行）</summary>

```text
S223 tools/final_window_device.sh · 38 行全读 · R27 旧五件、管线退出值。
     e3b1719d074ee8051572ee9de27c9a5e3686b7b44f75dbeb7e96f9ca5c493c39
S224 tools/h1_4_shadow_device.sh · 270 行全读 · R27 影子 CLI 已不代表直接 IPC。
     cfe8bc2754f37fbd644f74c456728aa1ebb5350a9a441cd6a358473852e420e0
S225 tools/h1_5_disabled_install_device.sh · 274 行全读 · R27 预检与清理所有权。
     69ea54de29232d0f626d9ad9258b428e6362c7d92888721b25d77f2d7c2a1b69
S226 tools/install_cargo.sh · 20 行全读 · 固定 x86_64 资产摘要及 PATH。
     8bd217d11f4338fc118a76bc93c992b5aba0d702eba9ae8e0d2c405e2db707b2
S227 tools/mt7915_kmod_trial_guard.sh · 241 行全读 · R25 旧模块守卫。
     20fedeb0472b08caab4d920e164af938a7f650d81c0cd9ae798f20135a5908ab
S228 tools/mt7981b/deploy-datapath-combo.sh · 402 行全读 · R26 部分回退。
     014451dd0c616933c5995093a9aca6a7bbce8f565c833fb704322134be4d1ffb
S229 tools/mt7981b/rollback-datapath-combo.sh · 145 行全读 · R26 固定预设并非状态快照。
     a8b1ace9aad6815d4cd86a0bbfe264f9225904249b06a97a34ad02bd07dd1533
S230 tools/native_trial.init · 6 行全读 · 启动序号 S01 后台启动非就绪。
     9c081b6a0e13c19ae613bbd854964a6f055b0b514a179ce945101bfee2098ae1
S231 tools/native_trial_guard.sh · 199 行全读 · R13 确认与恢复窗口。
     a1085ab43f1f6ae6cc472e903c6bb8894ee790bdbab4b0ec588874b22a6952c6
S232 tools/netifd_suite.sh · 123 行全读 · N 系列差分套件范围
     03a734eddf38d8bfd30898c6dc5256a38c5b354327ba642aebe8794cc349e92e
S233 tools/netifd_test_ns.sh · 20 行全读 · N 测试命名空间
     430f301218fdff14236f1016f1c79a272b51766f992bb0d7214b55ef8d87fa2b
S234 tools/odhcpd_latency_floor.c · 108 行全读 · T29 exec 起点和回声参考。
     a09e6906122bf0ddba57e0e83d32196547d6c1ffbcaf8b30197079952c854d11
S235 tools/odhcpd_packet_capture.c · 166 行全读 · T29 时间基、丢包与观测成本。
     53432067898b284743b9c7079eb7be2717c0b52219f53d5c535494f3171ede1f
S236 tools/odhcpd_trial.sh · 304 行全读 · R25 临时试验结果与还原分开。
     a9afbc067db37299f61a961d2181b781fbff91e3e9b0b5512451b8e9e2f29527
S237 tools/offload_runtime_guard.sh · 177 行全读 · R25 流表声明不证命中。
     4ff25291349f085dfd1a08a4dfcac9314c824e381b26a2b52eb82035670f209a
S238 tools/offload_trial.init · 6 行全读 · 早启动守卫。
     f15cfc63c9d77b63848b36cfc1c788aada4cd45507c4628f7e595de1d8047b0e
S239 tools/offload_trial_guard.sh · 161 行全读 · R25 条件检查与恢复记录。
     165ff1639b240b42f871e19bfab66dbc4759d81f6bf39bd65c2d6ec53217590c
S240 tools/owrt-tools.sh · 18 行全读 · 宿主隔离构建管线。
     3ce96f5290ccef06ba7dae52bfbd8086ede97ec63c41237bba53e7e927366c9f
S241 tools/owrt-tools/Cargo.lock · 456 行全读 · R19 工具锁 52 项。
     91768266b01ef8c85b4ccbb629b24980a051f09a031f8020746f3729bbd21d26
S242 tools/owrt-tools/Cargo.toml · 17 行全读 · R19 host-only 缺省 release。
     135487b8f161633ba190fee9e2b31a5616e73418ad4a88981abf613a84e94b32
S243 tools/p33_switch.sh · 68 行全读 · R28 单独 procd 冷切换。
     7ebc94cdae35174c3fc2b6104ab6cf9485026b60fe63402161bc4245e9c02715
S244 tools/p5_switch.sh · 65 行全读 · R28 单独 ubusd 冷切换。
     ebaca0f59a0e67d6b9c0f4114417f4ace3fbdfed4a959b3492126c0ac48586cb
S245 tools/p6_switch.sh · 135 行全读 · R28 超时、就绪与确认语义。
     b952cb5d940afbcae61ad51ed578f004a7f357f5dfd0afc9c7110b7827510d67
S246 tools/p6_switch_selftest.sh · 92 行全读 · R28 缩时分支测试。
     5aef129d64af3d5c460241b20cb3d543ad1d52103ab22706cf9f7924d4ae719d
S247 tools/power_archive.sh · 33 行全读 · T31 归档重验和同步。
     6e42002e79790c432f37ac9f0fb2554e2996d0a7550f1fd5c32b101d2a1119cf
S248 tools/power_archive_selftest.sh · 57 行全读 · T31 中断和内容对照。
     8ab7f84580e3bb05565d981257cdfe9cdf8de3e897dc9cd909c6e217981267f7
S249 tools/power_capture.sh · 62 行全读 · T31 准入不是硬限。
     e2c8d68d8c9871aa8ac96f3836f816642fa47747c8c56cd33060299b4093149e
S250 tools/power_guard.sh · 116 行全读 · R28 历史健康/恢复边界。
     db4916dd3c09bdd77a0eed7988a9d0cdd489b5627d9aa1236a6ef0bceb38ae14
S251 tools/power_guard_selftest.sh · 131 行全读 · R28 状态而非真实健康。
     332ff26d102dbcb249f60eb3ef3750521974b273ee8b23ab907f0a30ae6c3ca7
S252 tools/power_recorder.c · 259 行全读 · T32 监听和退出状态。
     59f22a2472592fc14b756d48fa383632295caf911fd66ace4ca7dff09c2b3e54
S253 tools/power_snapshot.sh · 37 行全读 · T32 快照字段失败。
     4679498836185fa234e50695a35e2195a04f6e83d50619fb30acfd3f2e078c47
S254 tools/power_test.init · 10 行全读 · T31 守卫前同步归档。
     f08da402c22e8fa0f88feb39739a660811ce8074cd40da063d44da94f8511b2f
S255 tools/procd_watchdog_check.c · 41 行全读 · G25/T30 主机桩 init 和 set 实读均为 20。
     878b61800f5f9731045c12e89232e0e6eac3ec0fd8fc0360ef429c92198bf2e4
S256 tools/r05_go_live_device.sh · 85 行全读 · R29 包切换和 canary 未汇总失败。
     a87fda7d2f9c2a4f3beae3931df4bce76531a7dc7c78ca91829c5159b6e87485
S257 tools/r09_go_live_device.sh · 80 行全读 · R29 r1 观测不是闸。
     903fc6c3815663eaa501edee216751a6b34893cf73400cecc29ef7ebdb40af5f
S258 tools/r09b_go_live_device.sh · 83 行全读 · R29 r2 先动旧版本。
     d8555897d1d3670614d587e702da67981a90db4bc7b41a412f0ab6a11a6af12f
```

</details>

<details>
<summary>S259–S304 / 历史设备、服务与 IPC 测试（46 文件，4,202 行）</summary>

```text
S259 tools/r100_event_epoch.sh · 24 行全读 · T33 历史精确计数断言。
     d761705e15b0e1b8a6d2f328a4b088de386341d023a3a3c7e4843b1f665dfd55
S260 tools/r101_libubus_paired_cpu.sh · 67 行全读 · T33 十组配对非并发。
     c1f2777c815053193bc44ee7c8ed107513604b511d9d66d6a94724907ad8d8b8
S261 tools/r101_libubus_registration_smoke.sh · 33 行全读 · T33 三方 smoke 不判性能。
     26aab4b3b133a040d88ee2cb671e5be736195bb6db93609e8670e0889e40503f
S262 tools/r103_user_event.sh · 50 行全读 · T33 单组用户事件。
     0bf1e4c12bf54517295acc44d64bcad897a07638883434b0bc1a79c640fc2026
S263 tools/r104_rx_memory.sh · 66 行全读 · T33 CSV 与留档非同快照。
     c44fa239322636bad6c404ade985ec566cdbd875f67974277368538cb00c7d56
S264 tools/r105_user_event_paired.sh · 70 行全读 · T33 每场景两组配对。
     f83ba518bade26044f542c920a30e6c2e473972517eb6737a8bb512f998b67dc
S265 tools/r106_user_event_loaded.sh · 70 行全读 · T33 空闲连接对照。
     14aba00e14d06f80dae80701125f053fe0a5233f5ba6cf626970464fd67d83d8
S266 tools/r110_connection_memory.sh · 13 行全读 · T33 请求堆非 RSS。
     1c53a569d54c3704a26565567a1c77d7423f6748ea22295a9f8bb196d2d8584c
S267 tools/r112_rx_memory.sh · 107 行全读 · T33 增强身份核验。
     43c3ec29f5e1d338a28b56c3e3ca148d91b09cd60c6f7e1350eeeaef6be089c3
S268 tools/r112_user_event_loaded.sh · 73 行全读 · T33 统一 argv、空闲负载。
     e97b26948f020af98e8dfc18ea527661d4a3a088053f95f905b52c38736025ac
S269 tools/r112_user_event_paired.sh · 73 行全读 · T33 统一 argv、同序配对。
     e17cddfae0009990b6d00083d833c5dcccd1d2400a79fc8f24807cba5e77a9f1
S270 tools/r113_ubusd_fd_boundary.sh · 56 行全读 · T33 旧异常对照与见证。
     bc5a15243980e827d1b5b927fb23ee4903bd5e1a7d399792b3d2d128ab2527c1
S271 tools/r115_ubusd_fd_boundary.sh · 52 行全读 · T33 新前后版均要求相同。
     a7625c0164f7daac05127f1ac0dfaaacebb07f7988017596ab927f4f1d571891
S272 tools/r124_event_memory.sh · 195 行全读 · T35 事件前后同快照。
     14a17f00158d523c489abaa865ddd34a56ec0ff936222329a4336d43094be340
S273 tools/r126_ubusd_matrix.sh · 735 行全读 · T34 四客户端调用口径。
     fd9ba22cb8b4ec0522bb657f98c4fdaa602fd7341ca989f580f75c07370b85ca
S274 tools/r128_ubusd_registration.sh · 36 行全读 · T33 标记≠绑核。
     8429a90afdddd8310e59a8a26bb93a6ad5b949edff32df6e09ff9d1c78950abb
S275 tools/r129_ubusd_connection_memory.sh · 68 行全读 · T35 快照口径回退。
     13535e390e15ed5939fc54bf2221d8573d0be8081e468ca119a7f54b68285a77
S276 tools/r130_ubusd_registration.sh · 152 行全读 · T33 实际运行身份。
     da6761be5e00d82ef27f720d1e2d61a2d5f56c66740b3b783d68afc9887567f3
S277 tools/r131_event_memory_plateau.sh · 194 行全读 · T35 多时点非峰值。
     8912fadddc0c91ce76f77876942950181ca0b0615543dc4d085e641385883fe3
S278 tools/r131_fanout_memory.sh · 195 行全读 · T35 逐尺寸重启。
     d93ce8cfc39f97e26feac608844b1814d02eb478bb181b53fd33457a1da405fd
S279 tools/r131_ubusd_event_batch.sh · 75 行全读 · T35 身份前后记录。
     0721689f132f02ce50a04a181029d96a42c6052e4f138ce1b0cda5c96d987cfc
S280 tools/r131_ubusd_event_stress.sh · 69 行全读 · T35 分组与慢客户端约束。
     8a11da1895f061cf4b7a37eb5d5c7bc2308697d69d65f6a1ff94b378fe3a3dc5
S281 tools/r13_go_live_device.sh · 83 行全读 · R29 插件切换探针。
     78a37c73ec445b1d21f4089524fc257a90a2be73dcef62f0f90936b9fb6dde87
S282 tools/r14_go_live_device.sh · 87 行全读 · R29 旧 HTTP 并行生命周期。
     079928a074f1a5efed36f968ac03a666539e107006df4a1e3798153ced076942
S283 tools/r14_http_probe.sh · 19 行全读 · R29 状态输出不保证信任。
     6da795eff973cb2a49d9e48f90b52910015eb844899b58e8bd341f60fa098c49
S284 tools/r15_go_live_device.sh · 83 行全读 · R29 日志轮转观测。
     30439631169ef02740e9e4936c631661e55d2bed0790b743073b06a86ff32be1
S285 tools/r16_go_live_device.sh · 84 行全读 · R29 双包回退范围。
     e8f8b0157dff757c0341337a932124965f7c716d592adad68cb2c0da728892a0
S286 tools/r17_go_live_device.sh · 138 行全读 · R29 只读前提不稳。
     e8b39ee8fc2d2cb95b413f1f34cf2c6dec89330379b397d7c4d43ed3939503d9
S287 tools/r20_go_live_device.sh · 133 行全读 · R29 调用可有清理副作用。
     803903d1c7d4df1f668a182fa45956ee5071071501311451e450efebe98c022d
S288 tools/r21_logd_reconnect_check.sh · 63 行全读 · T36 三阶段 marker。
     dae48481b5a3c8515803877dbfea85ad711b7522f1b3a61b734d95bc142abd33
S289 tools/r22_ubus_clients_reconnect.sh · 52 行全读 · T36 打印非断言。
     dea20b08ad3f802684b20b5d50ff25e049657b90042ff6d245258fb07514f4e3
S290 tools/r23_reboot_gate.sh · 50 行全读 · R29 前后相同不足。
     dbd7ab1e0cccca041d88d6a28b1501f8989a5bde7cb78a22ec1386ba5c7f74b8
S291 tools/r25_logd_stream_probe.sh · 67 行全读 · T36 guest/host 区分。
     fd1ad77a4b5a508102320b54cdca0595a7c568c83b0f45e0e66316718d8289dc
S292 tools/r36_build_helpers.sh · 33 行全读 · T38 固定身份但 SDK 首选。
     ad68dfda334e77ebc0981dac8929fec7535549496fea5a6a7ad28f97b7c8d88f
S293 tools/r36_inner.sh · 263 行全读 · T38 可跳过，历史只读。
     9dff56b9a5f7ed9ece46329f5e59d3f07675ed97cd8a3dc5f66738d0ef213684
S294 tools/r37_ubusd_reconnect.sh · 76 行全读 · T36/T38 重连观察。
     3659f972537fd48d165b0bb80d1f013a0fd32031e9df69a986ec1bf1c38d290e
S295 tools/r38_ubusd_package_check.sh · 80 行全读 · R23/T38 忽略外部状态。
     cf398ce3ffaa056aaf9e2d6c47217da0f9fb74771989558c6d7cda0dc6010447
S296 tools/r39_inner.sh · 57 行全读 · UB6 notify 与 guard 统计
     8425e167a918937ee24ec3abb2b66951cdfaceb41db328bcd145372fea112002
S297 tools/r39_ubusd_bench.sh · 35 行全读 · UB6 失败传播
     32188d0d2a71b2e1051a43367dd7df2436ae4e3ba83d4d23d3715ce185fd9b64
S298 tools/r40_inner.sh · 31 行全读 · T38 重复不等于交错。
     04eee56ee1b92581836b143f3264d339053699459c4cce9116adced8a8f09110
S299 tools/r40_lookup_scaling.sh · 33 行全读 · T38 不能单独归因分配。
     c6a026055122960c40ac4353e1b884f6df21ea120c3fefa038a501229825e4ff
S300 tools/r41_inner.sh · 49 行全读 · T38 诊断不执行。
     825929bd82a3988c451d23ffd603cd3e1f905b70e8169d3376920da12eabcf77
S301 tools/r42_inner.sh · 25 行全读 · T38 归档诊断不执行。
     be8b12e8563d5e82d43343f5fd583e71465d404e76bb67aa713cc5e2fe95b1d7
S302 tools/r43_inner_baseline.sh · 34 行全读 · T38 路径和字串非强身份。
     18f5faf7a119d7b57d02cdd862e75f99675fd46d993cc90d41bc313b96eb3102
S303 tools/r43_vm.sh · 63 行全读 · T38 armsr PID1 旧版。
     ef5e43f290a9062f3910fa0260a813792b64e66353a0d5b990c022332dee1f27
S304 tools/r44_overlay_switch.sh · 91 行全读 · T38 覆盖还原与删除不同。
     2996dac85d34965f366aaf8083e89af02a64597647c374733382319969783892
```

</details>

<details>
<summary>S305–S340 / 差分、生命周期与切换（36 文件，7,233 行）</summary>

```text
S305 tools/r46_netlink_diff.sh · 153 行全读 · T37 双失败实见假通过。
     0509cb33be051f0a46b871adfbb1288d47e864b097059b4b6836c45b084f62ed
S306 tools/r47_devstatus_diff.sh · 153 行全读 · T39 状态投影、类型误判。
     96e0b25113320beae130744e4b75c2ae56e18f1f649d1ce316da8b8d2edeec28
S307 tools/r48_ifstatus_diff.sh · 218 行全读 · T39 接口投影、类型误判。
     b24cebe9030b76587e06a1d6e12bd25b99483cfba949d86605efa89aea5e6235
S308 tools/r51_event_diff.sh · 249 行全读 · T40 多通道顺序与负载。
     4b9d33eb5923459111f4a7dd238905135e56d9f1507712de42a7ead2d80f181b
S309 tools/r54_reload_diff.sh · 283 行全读 · T40 静态 reload 与 uptime。
     73c6882b2022d5bb3c6bd166060860a9e38dfde2eff67a3d22801cadb5e524cc
S310 tools/r56_dhcpv6_diff.sh · 324 行全读 · T40 多行等待判定。
     0d5205b684698142a3ea1fc566d3d403b98211e5f2514fd30932f1e485205f66
S311 tools/r59_wireless_diff.sh · 231 行全读 · T41 仅配置投影。
     1a1173c3587717469e999481dce91d575e02403d289f9ae0f481c6c941006aaf
S312 tools/r60_wireless_handler_diff.sh · 317 行全读 · T41 双侧状态文本缺口。
     9ece5b2005e7a01a1ac54ec2d9993b9d835aead9fba6aaf5125abd9133c7ad2d
S313 tools/r61_badconfig_diff.sh · 152 行全读 · T41 初态和路由见证。
     b2ce0c7e4551f379445c1f6f99256eec66580c8fbccb5fae09bb0098e0c47758
S314 tools/r64_lateport_diff.sh · 140 行全读 · T41 缺中间成员状态。
     969288921f87ecae15f94e35825f1c1aafe32181fc126a302175a8bfc1c9cade
S315 tools/r65_procd_diff.sh · 1175 行全读 · T42 部分正向断言不足。
     9843c1c3510a339d37cf9e927675f23ea393259a4d2d4900fe09483e31df0b32
S316 tools/r65_selftest.sh · 107 行全读 · T42 失败原因和截断注入。
     d080b91b93f4e2c1256aa7d372579f3e7beea6dccd24306cc9baa044c721dffd
S317 tools/r70/halting_probe.sh · 93 行全读 · T42 停止窗口观察。
     3a78c200abf263db4e6573421ce4dfb7984940c89531219760d46263ca6b8b62
S318 tools/r70/r65_inj_stale.diff · 44 行全读 · T42 历史脚本差异。
     afdecbad5552305e4025f99bfd4e65b0a73674c41e1454382d0956c728b5c968
S319 tools/r70/reconnect_probe.sh · 98 行全读 · T42 watch 断线观察。
     68598d30766921341f92eb29580852b20a2152429b0c5cc48ec5d66dd0e50896
S320 tools/r70/signal_probe.sh · 82 行全读 · T42 信号观察。
     08de0c3d04bfee0fdfe248b0866719b00673f687b125b00a56abc61d4b2a9d60
S321 tools/r71_pid1_probe.sh · 218 行全读 · T43 PID1 终态证据。
     91996c085fe4de0c43854b8072cc8a36ca56a8e8573838da5a7d18d57cb4834f
S322 tools/r72_hotplug_daemon_probe.sh · 77 行全读 · T43 net 事件非节点。
     93c85f449fa43e3179344ded8d4b314d32d70cf20e5c26439bbf6f51a91b987c
S323 tools/r72_tty_probe.sh · 74 行全读 · T43 仅候选 PTY。
     64e530eddf2b85c4040615346ba71629fae648884dcf1175c69d2fef3d866598
S324 tools/r75_sysupgrade_probe.sh · 304 行全读 · T43 交接和失败分支。
     765c6b7841aaaaa0d5038a19e6e95c19f52b65fc34ee81be6ed4100f5857d189
S325 tools/r82_bench_full.sh · 202 行全读 · UB6 notify、基准有效性及回收范围
     34538de6d6a504413ecb95f556a506e2ae44fb4a31fdd5a7510fce8c1bc4f8e5
S326 tools/r83_config_diff.sh · 280 行全读 · T44 设备与续租 PID 见证。
     75d5f43f8626036e8856f92f5aa10005d435ec273406333f1b370a33ed7b8a6b
S327 tools/r83_fw4_defaults.sh · 230 行全读 · T44 固定退出与正向控制。
     99075bf5124a33917649b192738946249423829d11ac9c349143040daf8fd0b3
S328 tools/r83_lifecycle_diff.sh · 237 行全读 · T44 启动态以外的断言不足。
     7a09e0c88a143403ebb9cbf0672700fb2c83235c18034d1fb9d4a80f94908b26
S329 tools/r83_logd_oversize_read.sh · 122 行全读 · T44 诊断状态断言。
     6f082cf200e16b0745dc4fa4bbeb1c4ece1e08e3567561fc56ed9a3277f03a87
S330 tools/r83_logd_ring_wrap.sh · 134 行全读 · T44 短查与 stream 见证。
     4d070baecf80594371842f43a7c2aad19ec26b54640c0c23120e07bebb99f6bb
S331 tools/r83_procd_r81.sh · 359 行全读 · T45 观察栈影响隔离。
     f54b26a7ce45d3657e412cea49f558e3728188657907531774fb3cfb3bd902f2
S332 tools/r83_rpcd_bytes.sh · 41 行全读 · T45 独立字节探针。
     91e97d37b51bae5b631484eb064ada9378c9ca6c221cc81070fdd60be42c0ebb
S333 tools/r83_rpcd_defer.sh · 131 行全读 · T45 并发时间未核双成功。
     dd8b021c1f0ef3bda27e6d4bf978e8231eb99f699512390b6d90672a71c705c2
S334 tools/r83_ubusd_acl.sh · 63 行全读 · T45 双侧终态不足。
     47ad8fea559302292067952317d7daa27f72a4fd89fc06a792d58a65edd3fe16
S335 tools/r83_ubusd_inner.sh · 97 行全读 · T45 线级与 CLI 分开。
     36eeef772d87d512a5046a8cd5800eac874f6fd4313c31c219b9f9e6093cb93d
S336 tools/r83_uci_findings.sh · 317 行全读 · T46 字节和退出码不等价。
     f8d8d657a7866c97521664a586b02fb91e3f7c66d21f294c6206a9f83ad0c47a
S337 tools/r83_wireless_deadline.sh · 151 行全读 · T46 期限起点及关停断言。
     08ec9d434b630e5e6709cd6ea33bac1492cdc022d954ebb1aed508f4aed37b62
S338 tools/r84_stack_switch.sh · 192 行全读 · R28 文件原子非整套事务。
     454212dd5219856e31dd74c7b1257fb19a05cf0bcd761230760d8ef32be4a3d7
S339 tools/r84_switch_selftest.sh · 94 行全读 · R28 仅无安装脚本分支。
     4576a9ff380389d051e5ebb9ceffc90edddc3c9375320e7d4f7018bafdc4ba45
S340 tools/r92_apk_upgrade_selftest.sh · 91 行全读 · R24 同版 APK 不跑脚本的替换边界。
     53b230e592bf7394c107671db095e39d68b3571d0d5b156f43f45b493e33ce66
```

</details>

<details>
<summary>S341–S374 / 历史基准、平台辅助与可选维护（34 文件，2,250 行）</summary>

```text
S341 tools/r95_ubusd_backpressure_profile.sh · 11 行全读 · T47 局部套接字。
     98e13e8b131a0828deac90f61a6ffaad8ecf45185ec6b709f689775e5b3249a9
S342 tools/r95_ubusd_pilot.sh · 46 行全读 · T47 128 项表。
     1c95ff25472880fc707c11dd84d8eb3d5a455f2cc6197425746a8e61809747b5
S343 tools/r95_ubusd_profile.sh · 11 行全读 · T47 仅派发。
     19916cbabca23ad16b127e9b7dea08dfd9b6930700a21afb4744450062c2ccea
S344 tools/r95_ubusd_recheck.sh · 84 行全读 · T47 低成本复查。
     25ed19e0d5d0f7f908012d9c37e107fd8ca384bc1d0abf5d8dc6e6a5f2e505f9
S345 tools/r96_registry_memory.sh · 11 行全读 · T47 仅堆申请。
     9b729f3ab1f1884908209ad65d7d490581bbd3ddd348ae445d2f6f224175d913
S346 tools/r97_method_memory.sh · 11 行全读 · T47 仅方法堆。
     57d5d027e7ee2b8947b108f93638dbe65be8565946b58e5af40e34c0e4728851
S347 tools/r97_registration.sh · 35 行全读 · T47 四种签名。
     f9bcc61bf093e730aa60a1b00034d4039b56114b9224a7174417d5907f65f935
S348 tools/r97_registration_recheck.sh · 35 行全读 · T47 小签名。
     526d7f544d9e72c593b4286f34bc07d49c139376bee71b60c5f9bd0c75d022e3
S349 tools/r97_ubusd_method_acl.sh · 38 行全读 · T48 否定断言。
     702492373d7742a2f8837c173520a9d0e9188d7f2a75b7a5d68c12b1707298d9
S350 tools/r97_ubusd_recheck.sh · 68 行全读 · T47 多客户窗。
     cb5ef47b00497e5e459fad07ce56ca6915cdd83f98dfb4a306181049b1e03d9e
S351 tools/r98_event_memory.sh · 11 行全读 · T47 仅事件堆。
     d02ea9823cfc70582fe89149dc3bbd325cecb694321dd84ef1ac7cd925e62689
S352 tools/r98_query_recheck.sh · 85 行全读 · T47 前缀及多客户。
     af61e0081fa2c707feea1c1c40d4676c1d5d441f574acfd141924efea6bcf86c
S353 tools/r98_registration_watch.sh · 35 行全读 · T47 事件注册。
     4ee639c001f47ed42b81a00c7f38eecedcf4fd0226ebff710ff3bf84740b04c6
S354 tools/r98_ubusd_events.sh · 38 行全读 · T48 否定断言。
     1a8d48e431cb3b96f0326dc703ffb6f80c53af8acb3dfa606c0aacbdf5dcf93d
S355 tools/r99_registration_cpu.sh · 42 行全读 · T47 绑核基线。
     10004130cdde826d4882291b19945c974172ea2490228d4d9d2bf40840da5669
S356 tools/r99_registration_paired_cpu.sh · 61 行全读 · T47 10 组配对。
     027432889e5f14c95b4440e038d458614170ccbd5902e1d5c7122fb836afb331
S357 tools/release.sh · 100 行全读 · R30 旧七包配方。
     341b01547b0a38b95d564702596842c60f844f3682cbabdb78fb47552d8e59e9
S358 tools/restore_all_stock.sh · 253 行全读 · R30 限 25.12.5。
     8949560aa9034eb9c402574f311a3c0bdde402940fc7b4056ac0c3a8f9f362b0
S359 tools/run_v023_device_ab.sh · 127 行全读 · T49 分组与判废。
     ee3076b4f88d0fd2099a6b866f3c18d906a400c4f7f60f342e9228005124ba8d
S360 tools/stack_trial_guard.sh · 73 行全读 · R30 独立租约。
     b4520f0713ac560d416711c52a17875491184053ad269d556f32a30b485ecf4f
S361 tools/stack_trial_guard_selftest.sh · 68 行全读 · R30 失效状态演练。
     dcb5e55811a758229edff4385ade95a773db77392cc5f9329bbf88da7daee4cb
S362 tools/testsrc/abi_assert.c · 166 行全读 · N9 静态 ABI 覆盖
     cf375a2416e85174c51e6c9278a6c12f525c18b9551f2bf5ccca24634e345684
S363 tools/testsrc/asuser.c · 17 行全读 · T50 身份见证。
     8f9a9255b9dc7beacd4a487b55a8eba2d507608564765d957e6e0dab48c3264d
S364 tools/testsrc/busprobe.c · 136 行全读 · T50 历史测试，未执行。
     72291df6cb210f4ceceda2ff6ae1cd05a5b71cd492679aae72dba5bf1d95407c
S365 tools/testsrc/netifd_socket_probe.c · 101 行全读 · T50 非原子枚举。
     b57fd39abd6f9184f9242360364f021b53e51c5c67e32ebb62f155eb38c9a8f5
S366 tools/testsrc/r92_iwinfo_flags.c · 45 行全读 · T50 历史 IW ABI。
     06dcbe15049f2294cee69a069eaa12bb30ebe8163ed31fa66d78670e4f5df06d
S367 tools/testsrc/r95_guard.c · 57 行全读 · T50 生命周期。
     c81c62e3adbfac31f9e0aa136e83891c8ab38b9e2a265a14b1c39ddc1ffa0c9e
S368 tools/toolchain_identity.sh · 106 行全读 · R31 声明不等于实际构建。
     7fb2c9079da92e90146af4d7b11626f8be01e5bb195e0c115f153d0ad841d490
S369 tools/toolchain_negative_test.sh · 71 行全读 · R31 两项跳过及副作用。
     f590a8fa801c89a504e58706180ef6dbe09bc7690b25371dd99063c1b1466248
S370 tools/ubus_depth_check.c · 24 行全读 · T50 结果见证。
     cebfe76760e61ffd89223cf8abeb0395ea7b533410b0d4fff6a01d5bae336fcd
S371 tools/wan6_observation_guard.sh · 121 行全读 · R32 状态转移与恢复。
     e19408bf164c212e7b678537afa25ef0134cb3bbabe72f1fd00744efef88965d
S372 tools/warp-failover/install.sh · 38 行全读 · R33 事务与还原。
     58ab7ad877eaa6f6bf3c366ee39baeb24f4701f026780c3cda615f8090900124
S373 tools/warp-failover/warp-failover · 109 行全读 · R33 真假就绪及开销。
     7d98c8f84facf81adee5951b492e28ba34b2ba5c6783592391910f1befc210eb
S374 tools/warp-failover/warp-failover.init · 16 行全读 · R33 服务清理。
     294126c1e9d190630dff49f3baf0aa77fbf91ff81e0bd712b7174dbcd970fd0f
```

</details>
