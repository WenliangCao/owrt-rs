# 12 月 14 日增量复核

固定 O 为 25.12.6 的三个原程序配发布根，V 为 0779ba252728b38761843698ed1c226c7aa588bb，M 为 6254af6a83417186080ee5703ff1077645548ad6，N 为 aa7cd38a452de9c5e2530d6ffd92957add0d7fe1。合并 #38 后 676fdd97beb3741021db43d72cb1ac01957c5adc 仅在 components 下新增 fwtool，组合使用 N 加该提交的 fwtool。#41 为单独的 68d69e79662bc651459797f0511e18706818504b，分叉点 N，未与 #38 同编。

| 批次和环境 | 变更及前态 | 实测和撤回 | 证据 |
|---|---|---|---|
| R1 Oracle | O O H B R D N S V O N N O V N N V，每次全新私有根，H/B/R 单换 HTTP/总线/RPC，D 换前二，S 用共享 HTTP | 17 × 16 个成功回复，17 次写后主动关闭，随后请求成功。回 O 仍相同 | [逐请求微秒、ticks、匿名页和三进程身份](r1/windows.json) |
| R1 A53 | O O O N，前两长窗保护失败，后两短窗 | 36 个回复的 24 键值均与 Oracle 一致。隔离退出，原服务一直在用。V、单换和 S 因低余量无同板新窗 | [事件](r1/events.csv)及[末轮制品](r1/artifacts.csv) |
| R2 Oracle | 候选 procd、ubusd、rpcd、共享 HTTP、UCI 常驻或按需，按校验、模块、CGI、下载、ujail、fwtool 顺序从六个原入口加入 | 按校验、CGI、ujail、模块、下载、fwtool 顺序还原。每一步重跑校验、UCI、模块查询、CGI 错误路径、下载、元数据和 LuCI 版本，全部恢复。无整机接管 | [身份](r2/identity)及[状态](r2/steps.txt) |
| R3 Oracle | N 的测试构建和发布解释器 | 128 组配置含 4 组拒绝，64 组能力覆盖。未激活生产无线 | [测试回执](r2/wifi.txt) |
| R4 Oracle | #41 默认无特性及 shared-uci | 两次各 10 项。未把新 platform 与其他组件集成 | [回执](r2/entropy.txt) |

R1 两个环境均只换进程，根内其他依赖沿用发布版。普通和短窗每侧分别 8 和 1 问，间隔的 null 表示发出后关闭。匿名页是三个进程的前后三个读数，包含已回收子进程 CPU 的 ticks 与进程启动标记配对，不能分解取消开销。私有目录生命周期计入 events 的秒数。第一次未记录窗后内存，后续优先列保护检查前的独立资源读数。无真实接管、无线重载或重启。原 83 窗保持独立。

R2 先两次因上限 45 秒拒绝了 90 秒参数，两次因临时设备目录权限失败，随后错误属主被拒绝。P6 完成基本组，P7 加入续传和监督启动，单列 P7。两个名称各 13 次取 6 字节及 1 MiB，逐字节比较。另四次从 300 KiB 续传。程序内部调用 sync，仅限 Oracle。R3 另跑 HTTP、UCI、uclient、ujail、fwtool 的 locked all-features 测试，共 241 次通过，1 忽略，见[计数](r2/tests.txt)。R4 首次工具链过旧，第二次沙箱缺 cc 链接，修正后成功。

## 复核入口

从证据树执行 `python3 -IB tools/ax3000t-field/night_verify.py`。校验清单覆盖增量和旧断言，复算无需网络。R1 需要原始目录时可用 `night_r1.py --extract` 加私有根路径重新生成。该入口会改写 windows.json。仅离线核算无需运行它。

复跑依赖 Oracle AArch64、发布根、相同版本的原件、工具链和隔离启动器。使用 huacnlee/cargo 每次先验证版本，构建 locked release aarch64-unknown-linux-musl，UCI 启用 validation,kmodloader，netifd 启用 wireless-native,wan-events，HTTP 共享版来自 uclient/shared。N 的各程序放在源码同级 bin，套件放在 suite/httpd-rs。R1 由 night_lab.sh 的场景白名单增加 management 及上述变体，night_inside.sh 在隔离检查后转到 night_manage.sh，配套 night_request.c，短窗加 short。禁止直接对生产端口运行。R2 用 night_assemble.py 传入源码、发布根、未使用输出目录，预建 lab/root，运行 `lab/limit 45 lab/ns /bin/sh combo.sh prepare "$IMAGE" "$ASSEMBLY"`，combo.sh 即 night_combo.sh。R3 从 N 运行 `sh "$TOOLS/night_wifi.sh" "$IMAGE" "$OUT"`，R4 从单独导出的 PR components 目录的上一级运行 `sh "$TOOLS/night_entropy.sh"`。无在线部署入口，未形成性能结论。
