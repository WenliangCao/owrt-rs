# 0044：保留独立监督进程，按需选择原生 ujail

状态：可选，默认关闭。**不是路由器启用许可，也不改动默认镜像。**

## 为什么是独立入口

固定 `545fb9bab4b39e5c90b9c37329215b68ca81a27f`（已含 #32–34）和 AX3000T
v0.4.1 的 `procd-ujail 2026.03.13~58eb263d-r1`。生产入口仍是
`/sbin/ujail`；上游的 `JAIL_SUPPORT`、`SECCOMP_SUPPORT` 有效。
`CMakeLists.txt:102–122` 划分两件事：监督器链接 jail/cgroups、
cgroups-bpf、elf、fs、capabilities、netifd、seccomp-oci；另一个包提供
`libpreload-seccomp.so` 和跟踪工具。这个版本没有 Landlock 策略输入、
实现或构建开关。不新增一套隐含策略，遇到未知限制就拒绝。

- 共享代码：沿用 `platform` 的单线程进程所有权、身份查询、信号、文件名
  匹配和 `rustix`，`ubus` 的有期限调用、blob、传输和 JSON，`uci` 的
  直接加载/导出。`parse_unique` 是显式选择，旧 JSON 调用者不改。
  只给需要同步随消息送 FD 的路径增加一次借用；接收和超时归原连接。
  内核模块读取的是节，动态装载需要 PT_LOAD 和 PT_DYNAMIC，二者
  不能用一个节表读取器代替；发布版 ELF 已有被去掉节表的实例。
- 不共享进程：PID 1 继续只负责既有的服务计划和重启。每次启动有独立
  supervisor、载荷和可选的阶段 hook。不要把切换 namespace、凭据、
  signal mask 或运行特权 hook 的工作塞进 procd；也不引入常驻代理。
- 不共享产品 ELF：同工具链实验里合并入口比重编两份 ELF 的根文件系统
  少 218,280 字节，但会修改 PID 1 的可执行文件、首段分发、审计和恢复
  单元。这个对照只量体积，不是经过 PID 1 验收的产品。单独 ELF 会复制
  静态运行时和部分 UCI、ubus、platform 实现。即使拿掉旧 ujail，
  完整根文件系统仍明显增大，**不以性能、内存或空间收益为理由切换**。
- 不共享授权：网络接口的策略仍由主机 UCI、procd、netifd 及 ubus
  对端决定；没有对端支持就拒绝。不代替管理员选择 bind、设备、
  凭据、过滤器、控制器或信任哪些 hook。保留 procd-seccomp 和 utrace。

#23 的调用者清单、#24 的噪声控制、#25 的内核边界和 #26 的设备门槛
分开算；#27 的 ELF 实物与源码固定用于校验，#28 的窄接口复用于 ubus。
沿用 #29–31 的明确回退、#32 的逐消费者核账、#33 的离线 APK 防下载
及进程边界、#34 的共享能力而不共享状态。不把这些 PR 的收益累加给本项。

## 必须接受或在启用前解除的差异

下表标记的是**原生模式**，不是对 C 路径打补丁。用例名可直接在
[验证记录](../reviews/ujail/)和 `tools/ujail` 中核对。

| 调用方与差异 | 取舍、检查和代价 |
|---|---|
| 所有服务；启动失败 | 已进入 ujail 后，即使没带 `-E` 也不重试无隔离命令、不在失败后切换 C。无策略、未知字段、重复 JSON 键、冲突策略、权限和必需资源错误都是启动错误。`no-policy/bad-*/miss-required/no-bus`。保留 `-r/-w` 缺源可选和 `-D` 缺套接字可选；不把限制施加失败当成文件缺失。 |
| `-S` 外部策略及 OCI | 在最终 exec 之前直接安装内核过滤器，包含静态 ELF；不依赖 preload，强制 no-new-privs。不为兼容性自动加 syscall。原先只在加载器之后生效的策略现在必须允许执行及必要的装载工作；老策略可能需由所有者迁移。只接受可表达的本机调用、动作和标志。`seccomp/static-filter/bad-filter` 与 64 位比较解释器差分；本镜像三类 init 脚本都没有传 `-S`。 |
| `-C/-U/-G`、OCI user | 未知用户、非法/冲突能力或映射失败不降级。为避免普通 root exec 恢复已明确去掉的位，bounding 与显式 permitted/effective 取交；不为满足 ambient 扩权。部分或不相等的能力集合可能更窄。真实 wpad、ntpd 五组掩码及 UID/GID 探针、`bad-user/bad-caps/conflicting-caps/map_exploration`。 |
| 根、bind、设备 | `-R/-T/-O` 即使单独指定也要求新 mount namespace。只在独立 tmpfs 创建设备；不能创建用户 namespace 的隐式设备时不引入宿主设备。只读外部根在准备阶段即只读，槽位须存在；不在宿主 bind 下创建缺失目标，不沿符号链接创建目标，不撤销源的已有安全位。发生歧义就拒绝。`extroot/relative/lower-unchanged/files/repeat-layer/device-control`。 |
| 加入 namespace、资源和 sysctl | 同类只能有一个来源；`-j PID:mount` 一并固定目标根和工作目录。OCI 显式根需要新 mount namespace。只接受本实现支持的独立 namespace sysctl 和 cgroup v2 资源，拒绝复用他人叶子；swap 由 memory+swap 上限扣除内存上限。显式设备策略优先于 OpenWrt 的默认例外。`joined-root/cgroup-owner/device-control`、资源转换和 sysctl 单元测试。 |
| OCI bundle 和 hooks | 要求可解析的 1.0 系列 bundle，无冲突的权限来源。上游警告并忽略的非空 `prestart` 这里明确拒绝；执行其余五阶段。hook 的失败或超时不能授权继续启动；poststop 失败记错，不覆盖已回收的状态。`oci-hooks/hookfail/timeout/cancel-setup/noexec-hook`。 |
| 监督、PID 文件及错误输出 | `-P` 在目标目录用 `O_TMPFILE` 写完才 `linkat` 独占发布；不支持时拒绝启动。保留目录和文件两个 FD，正常收尾按设备号、inode 和内容核对后清理；与 C 的覆盖和残留不同。需管理员独占目录，掉电或 SIGKILL 后检查遗留。转发通常的异步信号；处理阶段内的取消优先终止，不转发同步异常。帮助、诊断和部分失败退出码不逐字仿 C；保留成功、子进程状态、信号编号和关键错误。`busy-pid/preserve/pidfile-*/pid-quota-*/pid-retry-*/wait-owner/ready-*/ignore-TERM`。 |
| 容器网络、控制台 | 真实对端失败或缺失时，不执行载荷代替成功。`unavailable-console/unavailable-net` 和网络 VM 验证请求、两个真实 namespace FD、PTY、配置重载与停止。当前镜像的两个 Rust 服务端未实现这些容器方法，测试对端不是它们的替代实现。 |

## 决策门槛

只有显式选择的离线测试包引入原生路径。保留可验证、独立的原版副本；
绝不靠删掉 `/sbin/ujail` 回退。启用前先核对
[调用与安全合同](../contracts/ujail.md)、[包和回退](../../packaging/ujail/)
以及[验证和未完成的硬件项](../reviews/ujail/)。
未通过独立安全审查、签名/恢复和目标机门槛时保留默认 C。
