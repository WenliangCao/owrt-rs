# K6 双服务器自然重绑（Oracle）

模型。K4 实发 120 s，BusyBox 1.37.0-r6 按余量折半，首次单播约 60 s，`-T 2` 未答后约 91 s 广播，重绑后的首次续租约第 151 s。旧客户端只在收到 OFFER 时记服务器，决定 0038 规定重绑 ACK 更新归属。预计 A 首租、B 重绑、两端重新在线后，原版向 A 续租和释放，#29 向 B。#30 不应改变选择。用 DNS 答案、默认路由及两端 ACK/RELEASE 验证，任何错误地址、重复 Discover、错误交付、丢失续租或回收残留均反证。时间只用于区分 60/90/150 秒阶段，读取单调时钟，采样间距约 1 秒，不作性能评判。

取舍。单服务器续租约 70 秒，K4 已做。双服务器约 170 秒，比信号强制续租约 5 秒多验证两次自然计时和实际目的端。先做首轮 V，验证夹具后按 V H E B V，V 为原版，H 只换 v4，E 只换两份回调，B 两项均换。每次外层限 200 秒，私有 PID、挂载、网络，原始输出仅私存。生产环境无变更。

追加核验。首轮首租通过。下一批在两端隔离网络只读计数 DHCP 广播和发往各服务端的单播，区分广播重绑与下一次单播。预期 DISCOVER+SELECT 两个广播，重绑一广播，续租和释放各一单播。加 `strace` 核对脚本及回退，避免将 shebang 身份代替路径证明。

K6b 在 B 已 ACK、A 重新可用、下次自然续租之前主动正常停止客户端。先取两端计数，再发 TERM 使 `-R` 生效。若只凭客户端撤销判定就会漏掉服务端残留。预期 V/E 使 B 的租约仍有一行，H/B 使 B 恢复空表。若 B 仍有残留或错误投递，撤回 #29 的归属修复判断。约 105 秒一轮。

K6c。K6b 首次 V 的 B 租约表仍有一行。为区分展示滞后与真实占用，在旧客户端退出、停止 A、确认单地址池只由 B 服务后，引入另一对私有 veth，固定 BusyBox 作为第二客户端，最多发 2 个 DISCOVER。预计 V 后 2 次无 ACK，H 后首次可成功。成本约 110 秒一组。之前 execve 跟踪有不完整行，分进程跟踪复核 #30，不从缺失行推断少调一次。

K6d 反例。在 K6c 同样时刻改为只保留 A 对外服务。如果两端没有共享租约，A 尚未到期时，H 释放 B 可能使 A 仍有残留，而 V 正好释放 A。预计重复结果反向，应用侧限于 B 继续服务的条件。保持不同客户端、单地址池、2 个 DISCOVER 与 200 秒上界。分别检查 A 和 B 两侧租约表，验证该风险是否真实。

K6e 选择器与还原。K6a–d 通过显式路径启动客户端，还不能证明 netifd 会按 PATH 选择。使用发布镜像内的 `update_alternatives` 和原装 `proto/dhcp.sh`，私有 tmpfs 放替代项文件及候选。不在路由器安装，不触及宿主根。保持 netifd 不重启，V→H→V 三次实际应答，选装与撤销当场 `/proc` 进程应不变，down 后 pidfile、地址、路由和 DNS 应清空，下一次 up 应换 ELF。原回调和 #30 并行分组验证，单次上限 80 秒、各 3 次租约，预计约 15 秒。若 netifd 不切换、服务端未释放或下一次收不到 ACK，按下游失败留样。

K6f。K6e 下行 9/9 清场，但 9/9 撤销回调也打印错误。先单独换到发布版 netifd，查原版是否同样拒绝 teardown 通知。再改为仍在线时主动 renew、随后 USR2，保持同一个受托管客户端，检查撤销、下降、续租、租约清空，最后接口 down。若两种回调均只在 teardown 窗口被拒，不能把这个错误计为 #30 引入，若在工作态也拒绝需重判。每个客户端加一次主动续租，其他上限不变。

## 观察与修正

**保留 #29 选装，默认关闭。** K4 单服务器中看不出的价值在于 [决定 0038](../../decisions/0038-udhcpc-native.md) 的归属修复。不能由正确归属推出全网地址池更快复用。#30 不影响以下目的端选择，当前没有按 CPU 计的新增收益。所有样本来自 Oracle 的 ARM64 Linux 内核，未在家庭网制造协议故障。

K6a–d 用原版 BusyBox 或 #29、固定 M 的 `wan-events` netifd、研究 ubusd、V 的 DNS/DHCP 服务端。合成 night 协议先建立接口，另起一个客户端调用真实回调。两台 dnsmasq 各有独立的租约表，单地址池相同，故意不做高可用同步。首租后停止 A 进程，网桥和两个接口仍在，不模拟物理断链。21/21 次重绑后只剩一个预期地址，ubus 地址、默认路由、resolver 与 DNS 实答都指向预期结果。首轮 V 无包计数，追加的 20 次均有 A 两次未答单播和两端多一包广播，只有 B 新增一个 ACK。没有第二次 Discover。退出后 21/21 次客户端退出码和地址、默认路由、DNS 残留数均为零。

| [逐轮数据](rebind.json) | BusyBox，原回调 V 或仅换回调 E | #29，原回调 H 或同时换回调 B |
|---|---|---|
| K6a 有包计数，A 恢复后下一次自然续租、DNS 与释放 | 3/3 回 A | 2/2 留 B |
| K6b–d B 重绑后、下次续租前退出 | 9/9 释放 A，B 留一行 | 6/6 释放 B，B 清空 |
| K6c 只留 B，换第二客户端 | 3/3 两次 Discover 均无 ACK | 2/2 首次成功 |
| K6d 反向只留 A，原租期未到 | 3/3 首次成功 | 2/2 两次 Discover 均无 ACK |

区别来自客户端。原版 BusyBox `networking/udhcp/dhcpc.c` 收到 OFFER 后保存 server ID，重绑成功后下一轮仍发给旧端。看本地清场会漏掉两张租约表的差别。查 B 租约表也会漏掉 K6d 反例。第二客户端用另一对隔离 veth 与固定 BusyBox，`-n -t 2 -T 2`，只验拿到租约，未用第二客户端发布 DNS。原租期结束后能否再领未测，不将短暂失配写成永久耗尽。实网是否存在该双服务器拓扑未知。

K6e/f 换成发布根的真实 `proto/dhcp.sh`，由 netifd 托管启动。8 组分别为 V E V S 和 S-active V-active E-active S-active。S 固定发布 netifd，其余固定 M 的 `wan-events`。除 E 外均保留原回调。每一组先运行 BusyBox，只添加选择器，再启用 #29，撤销选择器后再启动原版。两次换链时核对旧 PID 和进程映像，只有下一次启动才改变。24/24 次由 netifd 直接托管，真实执行 `/sbin/udhcpc`，`/proc` 散列、ACK、实际 DNS 和服务端租约均符合预期。每次接口 down 后 pidfile 及进程消失、租约及网络状态清零。12 次额外 `renew` 收到 ACK，12 次 USR2 撤销时客户端仍存活。全过程使用私有文件系统和真实选择器函数，模拟包内容，未安装 APK、未演练设备切换。没有在同一接口运行两个租约客户端。

**撤销成功不代表每次通知都成功。** 24/24 次 `down` 时，脚本侧看到 18 次 `notify_proto` 拒绝，E 看到 6 次 `DHCP publication failed`。主动 USR2 后即已清空，直到后续 down 才报错，RELEASE 计数不再增加。符合 `components/netifd/src/main.rs` 的 `notify_proto` 在 `closing()` 时拒绝 action 0。发布版 netifd 也有此现象。E 两组观测到回调路径执行 9+15 次，显式 shell 再执行 0 次。以上统计包括撤销拒绝，不能全算确认成功。未测确认超时。K6a、b 早期 `strace -f` 交织，完整行只覆盖 4–5 或 3–4 次，保留原值。K6c–f 改用 `-ff`，K6c、d 均 4 次，K6e、f 各 9 和 15 次。K6d 有一次拼接脚本空分支导致预检 `sh -n` 退出 2，未进入实验，原始失败留在 rebind06，修正后另开 rebind07。

## 复核和复跑

在工作树内用 `python3 -IB tools/ax3000t-field/night_rebind.py` 逐行核对时长、身份、路径、服务端日志计数、目的端、接续客户端、选择器及撤销拒绝。`sample` 为秒数及 A/B 的 ACK、Discover、Release 三对累计数。`link` 是 A 单播、广播、B 单播、广播的累计输入计数。`resolved` 是在地址、路由、DNS 与解析均校验通过后输出的目标端。`active` 和 `probe` 末列为 B、可选 A 的租约行数。`probe` 前七列为第二客户端退出码与三对事件。`steps` 在阶段名后列 ACK、Release、地址、默认路由、nameserver、租约数，`refusals` 记录出现时已输出的阶段数。`execs` 列客户端、回调路径、回调显式转 shell 次数。所有 UTC 时间加一小时为当地柏林时间。

重跑按 [lab](lab.md) 在专用 Oracle Linux ARM64 主机准备 `LAB`、`IMAGE`、`T` 绝对路径。还需 `bin/udhcpc-rs` 复制入 `LAB/bin`，`nft`、iproute2、util-linux、strace、sudo。`ns` 及根必须经过核验，仅在独立实验环境执行。示例重跑全部主要对照，耗时约 45 分钟。输出目录只留私有，回放数据按上面顺序排列。第一轮重跑也用完整计数，早期 `-stop`、`-pool` 重跑会多附 A 行数。

```sh
set -eu
umask 077
out=$(mktemp -d)
{
  sh "$T/night_rebind.sh" "$LAB" "$IMAGE" V V H E B V
  for end in stop pool old; do
    sh "$T/night_rebind.sh" "$LAB" "$IMAGE" "V-$end" "H-$end" "E-$end" "B-$end" "V-$end"
  done
  sh "$T/night_rebind_select.sh" "$LAB" "$IMAGE" V E V S S-active V-active E-active S-active
} >"$out/log" 2>&1
echo 0 >"$out/exit"
python3 -IB "$T/night_rebind.py" --extract "$out/summary.json" "$out/log"
```

补充 [K6g/h 同名设备换代和自动重连](rebind-link.md)。
