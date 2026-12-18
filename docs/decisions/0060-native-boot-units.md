# 0060. 启停顺序不是常驻服务状态

**状态：隔离候选。** 扩展 [0059](0059-native-led.md)。
[按根复核结果、限制和撤回](../reviews/native-boot-units/README.md)。

## 字段所有权

一份调度同时决定受信脚本描述、允许的启动别名和可管理的链接。
`START=00` 是有效的早期启动；只有 `STOP=90` 不能补一个假 START。
S00/K90 sysfixtime、S11 sysctl、K90 umount 与 S96 led 都是一次性操作，
不用 USE_PROCD、service.set、jshn 或 rc.common。仅 LED 继续使用状态锁。
尤其不能按默认的 stop→start 解释 umount 的 restart/reload：上游明确
把它们做成无操作。仅 stop 和 shutdown 会 sync，再移交既有的
`/bin/umount -a -d -r`，不把挂载策略和卸载错误藏在服务状态机里。

## 时钟与内核

* 时钟入口保留 UTC hwclock 的方向、路径、顺序和 logger 接口。首次
  开机先尝试 RTC，再从 /etc 普通文件计算秒级下限，不跟踪符号链接。
  无 RTC 时 start/stop 仍返回 1。boot 没有需要纠正的时间时返回 0；
  需要前拨而没有 RTC 时仍可完成前拨但返回 1。LuCI 的 setLocaltime
  随后执行 restart，要求先写 RTC 再读，不能替换成 boot。
* 两个有意差异：按完整路径读取时间戳，空白字符不会造成拆词；
  前拨失败时不再调用 RTC 保存，也不伪报成功。后者以防错误的旧时间
  被持久化。前者可能导致早于预期的时间推进，特别是打包时误放未来
  文件；没有推断这些时间可信或实现 NTP。复制文件元数据仍需谨慎。
* 启动参数只把已知默认值直接写入现存的 procfs 节点。先按内存界限
  设定，再设 IPv6 默认值，最后枚举当时的接口（包括第二次 default）。
  保留普通 BusyBox sysctl 作为 -e -p 文件语法的唯一解释者；不用
  自造另一套含点号的接口名、转义和未知键处理规则。按原次序处理
  /etc/sysctl.d 和最后的 /etc/sysctl.conf；缺最后一项时即使前面
  成功仍返回 1。并非保证每个内核键都被接受；诊断文字不是逐字承诺。
* 仍需 BusyBox 的实际 date、hwclock、logger、sysctl 和 umount
  工具。去掉的是解释器和命令间的胶水，不是这几个 C applet。设备树、
  硬件时钟、挂载策略、真实的写回或断电恢复均未由此替换。
