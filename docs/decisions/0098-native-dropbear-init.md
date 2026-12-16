# 0098 由服务描述符接管 S19/K50 Dropbear，不接管认证

状态：仅隔离候选。延续 [0050](0050-native-init.md) 与
[0096](0096-native-network-init.md)，不默认安装，不替用户改监听器。
[原版窗口、反例与复跑条件](../reviews/native-dropbear-init/README.md)。

## 谁负责什么

* 启动链走 `/etc/rc.d/S19dropbear`，关机走 `K50dropbear`。rc、LuCI、
  操作员与 procd 的配置/接口订阅走 `/etc/init.d/dropbear`。保留可扫描的
  START/STOP/USE_PROCD 元数据、原脚本散列、同一把服务锁和原始调用路径。
  状态读也需等待锁。订阅命令始终指向 init.d 路径，不把别名写回触发器。
* 服务入口从 UCI 一次读入身份、监听范围、转发限制、超时及公告选项。
  set/add 直接发 procd 原生声明，含 19 项校验规则、命令参数、按端口的
  mDNS 和 respawn。配置中的字符串是单个参数，不由初始化器解释。
  procd 继续监管进程。密钥格式、算法与协议仍归 Dropbear。
* 监听策略只有不限定、绑定当前 L3 设备和按地址监听三类。DirectInterface
  只取第一项并压过 Interface；后者在 boot 等待事件，非 boot 时按原顺序
  取 IPv4、IPv6 和前缀分配的本地地址，重复值也占最多十个槽位。每次
  声明至多读一份 netifd 快照，没有接口约束时不查询。触发器按启用的
  配置独立去重排序，未解析或校验未通过的条目仍可由后续事件修复。
  `Port '0022'` 的参数与公告名保留拼写，公告端口是数字 22。
* 服务锁内检查三类默认身份，缺失项才生成。生成器只接收明确的
  argv，标准流接空设备；同一文件系统上的私有目录中复验、同步后
  逐个重命名。失败文件不发布，不递归清除遗留目录。允许部分算法
  不可用，至少需要一个可用默认或已核实的自定义身份。authorized_keys
  只是权限检查对象，允许空文件，不是主机身份。
* 旧格式仅在仍对应同一份无待提交更改的原文件、全部匹配条目已通过
  验证、且没有同段新旧值冲突时尝试迁移。在 UCI 文件锁内对照解析前后
  的完整配置，保留其他字节；先独占发布并同步 `.before-upgrade`，
  再替换配置。已有备份、别名、含糊的多行文本或超过一次 ubus 消息
  上限的额外解析均跳过自动修改。不会用全包 commit 顺便提交用户草稿。
  这不是跨文件原子事务，断电可能只留下备份，需人工核对；不支持
  同时有不遵循 UCI 文件锁的特权写入者。
* stop 是 service.delete，restart 先删后建，reload 重新声明。shutdown
  与 killclients 是不同的显式操作；后者保护调用方整条祖先链和主进程。
  只认匹配程序文件与服务 applet 的进程；用 pidfd，不以裸 PID 兜底。
  没有匹配服务时，shutdown 返回 1，killclients 返回 0。

## 有意差异及撤销判据

| 情形 | 原版实测或源码约定 | 候选、影响与检查 |
|---|---|---|
| Interface 未解析 | 两根都注册裸端口 | 不启动该实例但保留订阅；管理面可暂时不可达，不扩大监听范围。见 binding_never_invents_a_wildcard_after_boot |
| 全部显式身份失效、标量 keyfile | 两根都可不带 -r 注册 | 无有效显式身份则跳过；单个标量按一个受验证项处理。不替用户切到默认身份。见 configured_identities_do_not_fall_back_to_defaults |
| 大写限制布尔值及端口 0 | 大写 OFF/NO/FALSE 在两根都未发相应限制；端口 0 进入声明 | 不接受不能完整转换的访问限制、多值布尔、零/越界端口及超出 u32 的计数。见 preserve_numeric_spelling_without_relaxing_credentials |
| 身份路径、文件所有权 | 脚本会尝试改所有者/权限 | 拒绝非 root 文件、链接、不可信父目录。只修复托管文件及目录内已验证自定义身份；目录外须已为 0600。见 untrusted_paths_are_not_repaired 与 stale_staging_area_survives_partial_output |
| 旧配置、诊断 | sed 可重写注释、替换旧备份；警告可能带路径 | 仅无歧义时改写，临时文件和备份私有；保留失败提示，不输出身份内容或命令。见 legacy 模块两例 |
| 活动会话 | killall / pidof 与命令行子串、PID 文件 | 守护进程按程序 inode 与 argv[0] 区分；killclients 仅选可确认的服务子进程。孤儿、重定向程序名、无法读取或识别者可能保留，pidfd 不可用不降级。见 processes 模块两例；真实进程树仍是阻断项 |

## 依赖账本

* **替换**：一个固定版本的脚本正文；S19/K50 仍是原有两条链接。
* **本路径绕过，尚待运行哨兵验证**：rc.common、procd.sh、network.sh、
  jshn、ubus CLI、validate_data、文本/文件辅助命令和按进程名发送信号的工具。
* **保留**：procd、ubusd、netifd、Dropbear 与 dropbearkey、UCI 文件、
  公告消费者及服务本身启动的会话环境。不新增依赖包或常驻进程。
  其他脚本、登录会话的 Shell 仍在，不能据此删除系统解释器。

仅以全新离线根选用候选入口及配套 ELF。撤回时丢弃整个根，
不把候选改过的配置/身份带回原根。任何绑定放宽、无意的身份变化、
会话误伤、无法恢复或端到端不可达，均阻止切换。
