# 0096 让 S19 和 S20 只负责服务编排

状态：隔离候选，**默认关闭**。在 [0060 的候选](0060-native-boot-units.md)
之上增加两个服务入口，不把防火墙状态、无线设备或网络接口搬进服务管理器。
[原版提取、反例和未完成的验收](../reviews/native-network-init/README.md)。

## 边界

* `procd → /etc/rc.d/S19firewall → owrt-init → /sbin/fw4`。fw4 仍选用
  该根原有的后端，H 为脚本，V 为 ELF。S19 不拥有进程实例，但必须同时订阅
  `config.change(package=firewall)` 与 `service.data.update(name=firewall)`。
  boot 做一次安静启动；start 不安静。即使 fw4 失败，仍需发布修复订阅。
  reload、restart 只执行各自的 fw4 动作并传回结果；不能用 stop+start
  代替 restart，不能在 reload 时丢失已有订阅。
* `S20network → owrt-init → service.set → /sbin/netifd`。沿用共享的
  UCI 读取、验证描述及原生 ubus 编码。一个实例、一个 watch、两个订阅；
  只在支持 IPv6 时增加 route6 和 rule6。core 限制由独立的内核开关决定。
  配置重载直接交给 network.reload，不重建进程。全停读取运行中的 ubus
  对象，不能用 UCI 段落或设备清单代替。stop 在 Wi-Fi 入口可执行时先
  通知 network.wireless.down，再逐接口 down；K90network 只做后者。
  两者都留一秒给处理程序，K90 不删除服务。
* 两份入口都沿用 procd 的同名锁；状态读也在锁内。离线暂存不碰运行中
  系统的锁。服务描述符保留 START/STOP、USE_PROCD、真实的启动别名与
  /etc/init.d 下的触发器路径。只接管校验过的公共根。
* 原版会 source 目标相关的交换机和无线脚本。在已固定的两个根中，
  `lib/network/config.sh` 不覆盖 setup_switch，`lib/wifi/` 无 .sh。
  暂存发现额外钩子、已改的处理程序或非预期 ifdown 别名时直接拒绝；
  不把“没有观察到”外推到其他机型或后装扩展。不支持在暂存后再叠加新钩子。

## 依赖账本

| 边界 | 结论 |
|---|---|
| 两个新描述符 | 替换两份 init.d 脚本正文，不改变 rc.d 选择，沿用同一 ELF |
| 此路径的 rc.common、procd.sh、jshn、validate_data、ubus CLI、wifi/ifdown 子进程 | 源码中绕过；仍需运行时哨兵反证 |
| procd、ubusd、netifd、fw4 及其各自的依赖 | 保留；无线入口的可执行位仍是策略输入 |
| 其余调用方使用的 Shell、ucode 与辅助程序 | 不删除；不是整机去解释器证明 |

不用额外常驻进程、第二份规则缓存、Shell 拼接或回退解释器。替换与撤回
都是离线组合操作：先验证不可变原根，输出全新目录；只在一次性根中选用
两个描述符与配套解释器。撤回时丢弃整个一次性根。不能以旧版解释器
解释新版描述符，不能以注册成功替代首个 TCP 可用和持续连通性的验收。
