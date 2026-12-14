# K6g 设备换代和实际重连

K6e 在原设备上主动 down/up，无法覆盖同名设备换代。仍在 Oracle 私有网络内，由一个稳定网桥提供服务，每次删除合成客户端口后，等待 4 秒再以同一随机生成的本地硬件地址重建一次。避免把地址池耗尽误认为重连失败。切换选择器时不操作旧进程，预计 netifd 收到删除通知后主动清空地址、路由及 DNS，在新设备上拉起新的客户端，BusyBox→#29→BusyBox。原装 netifd、固定 M 与 M 加 #30 三组。每次 80 秒上限，1 秒采样，每次重建后 8 个核验机会。任一旧进程存活、没有重拉、新旧 ifindex 一致、租约切换错误或 DNS 不通，都保留为反证。区分主动 up 和自动恢复。只验证功能，不能外推实际链路接入时间。

K6h 只去掉 delete 与 add 之间的主动等待，保持同名、同 MAC、相同 netifd 和选择器顺序。用 strace 分进程绝对时间核对旧进程退出与新 exec，不把 1 秒抽样当作全程无重叠。预期新设备自动恢复，新 PID 晚于旧 PID 退出，最终只有一次 RELEASE。若出现两个进程并存、漏启动、接口空窗超限或 DNS 不通则保留原始记录，与 K6g 对比。每次仍限 80 秒。

## 结果

[数据](rebind-link.json)两轮各以 V、E、S、V 排列，字母含义同 [K6e](rebind.md)。每组两次实际移除及同名重建，只有最后一次主动 down。没有手动 up。8 组共 16 次重建都换了 ifindex，保留硬件地址并恢复 DNS 实答、默认路由及 ubus 地址。每组三次观察旧进程、选择器和新进程的身份都符合 BusyBox→#29→BusyBox。K6g 等待期间，8/8 次旧进程、pidfile、默认路由及 DNS 均已消失，接口 down，服务端仍有一行租约。K6h 以 `strace -ff -ttt` 的时间戳核对 12 次成功 exec 至正常退出区间，8 次相邻更替均未见重叠。早期 K6g 使用无时间戳版本，只断言新建前旧进程已退出。

**链路丢失时，清空本地状态不能保证远端回收。** 16 次删除均未见 RELEASE 到达，单地址池仍可被同一设备再用，没有模拟另一硬件地址接入。8/8 组最后的正常 down 都有一个 RELEASE，服务端租约表、客户端地址、默认路由和 DNS 清空，进程和 pidfile 已消失。24 次撤销仍有 K6e 的拒绝，E 有 6 次。仅能支持保留选装，不足以支持换默认值。Oracle 上查本组启动器、租约客户端、试验对端及 veth 建立程序，残余进程数为零。首轮 rebind10 误读未挂载的私有 sysfs，rc=1，未启动客户端。改为读取映像内私有挂载后，rebind11、12 均 rc=0。

`absent` 记录阶段、旧 PID 存在、pidfile 存在、默认路由数、DNS 数、服务端租约数和 up 值。`replaced` 在确认新接口和旧进程后记下阶段名。`lifetimes` 依次为完整区间数、相邻重叠数、非正区间数。其他字段同 [K6](rebind.md)。柏林时间为 UTC 加一小时。与 K6 共用 `python3 -IB tools/ax3000t-field/night_rebind.py` 复算。重跑在同一 Oracle 隔离台架执行以下命令，当前脚本也会在慢组补记区间。

```sh
set -eu
umask 077
out=$(mktemp -d)
sh "$T/night_rebind_select.sh" "$LAB" "$IMAGE" V-link E-link S-link V-link V-quick E-quick S-quick V-quick >"$out/log" 2>&1
echo 0 >"$out/exit"
python3 -IB "$T/night_rebind.py" --extract "$out/summary.json" "$out/log"
```
