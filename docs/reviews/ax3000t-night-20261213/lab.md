# 隔离复跑

在 oracle 上取固定 M 的 git archive 到新空目录 src，在其内用 sh 执行本分支的 night_build.sh。以下从 src 的父目录执行，T 指向本分支 tools/ax3000t-field，IMAGE 是已核实的干净 V 发布根绝对路径。仅在专用构建机执行。禁用真实网卡、真实总线、内核日志、设备看门狗和日用配置，PID 2 执行脚本，非真实开机。必须有独立授权才能移到设备。

```sh
set -eu
mkdir -p lab/root lab/bin
cp bin/ubusd-rs bin/logd-rs bin/uci-rs lab/bin/
cp events/netifd-rs lab/bin/events
cp "$T/night_inside.sh" lab/inside.sh
cp "$T/night_lab.sh" lab/
gcc -Os -static -s -Wall -Wextra -Werror src/tools/benchmark/ns_exec.c -o lab/ns
gcc -Os -static -s -Wall -Wextra -Werror "$T/night_limit.c" -o lab/limit
cd lab
for pair in 'check V' 'uci V' 'uci M' 'log V' 'log M' 'wan M' 'wan E'; do
  set -- $pair
  sudo -n strace -f -e trace=execve -o "$1$2.trace" ./limit 20 ./ns /bin/sh night_lab.sh "$IMAGE" "$PWD" "$1" "$2" >"$1$2" 2>&1
done
python3 "$T/night_extract.py" wanM wanE
```

追加复跑用 `sh tools/ax3000t-field/night_s4.sh "$LAB/bin"` 从本仓库导出脚本。oracle 在含 lab 的目录执行 `sh "$T/night_frozen.sh" "$REPO"`，并分别 `git archive` 77bd3de0 和 f8b886f8 的 `components/{netifd,platform,ubus,uci} rust-toolchain.toml`，gzip 存为完整 SHA 加 `.tgz`，执行 `sh "$T/night_pair.sh"`。复制 bin 中其他研究程序至 lab/bin。以相同 gcc 参数编译 night_meter.c 为 meter、night_dns.c 为 ask 和 question。原 question 用 4dbdbc5f 版。上面循环增加 `s4 V/M`、`client V/H/A`、`wan T`、`meter V/M`、`chain V/H/M`、`pair V/M`、`reload V/M`、`web V/M`、`bus V/M`，每种变体单独一次，limit 改为 25。client M 仅为主机原版 v6 无对端失败观察，禁移至路由器。V/M 对应的具体身份以各场景的进程 SHA 为准。A53 的 J2 由 `python3 -IB tools/ax3000t-field/night_blocks.py --approved "$PRIVATE_CONTROLLER"` 调用，控制器依赖本地授权和恢复核验，入参为窗名、meter、版本，每窗执行上述隔离命令，前后均需通过 night_gate 与客户端检查。离线复算无此依赖。

K2 仅 oracle，外层需 iproute2、unshare、nsenter。按上面相同命令以 25 秒限额运行 `lease V/H/E/V`（四个独立进程树）。D4 用 `names V/H/M`，E2 用 `dual M/E`。均按前述 gcc 参数编译 night_names.c 为 lab/bin/names。names 的 lookup 五列为序号、是否 PTR、是否 EDNS、是否含合成名称 first、耗时微秒。K2 的 lookup 固定查询合成上游。原始文本只留私有目录。

K3 仅 oracle，`lease6 V/H/E/V` 分别为 C、只换 Rust、只换回调、C。每轮独立 25 秒限额，服务端为 V odhcpd -u，原版 ubus 客户端和研究总线，两个网络共享临时文件系统。control 先 H V，再将 `sudo -n ./limit` 换成 `sudo -n env NO_KERNEL_RA=1 ./limit` 做 H V 和 rep 的 VHHV HVVH。state6 三列为全局地址数、ubus 地址数、默认路由数，采样 2/6/10 秒。link6 为链路本地地址数与 up。route6 为协议和 metric，BusyBox 未显示协议时记 unspecified。K2a 在 `lease` 前缀用 `sudo -n env NATURAL=1 ./limit 45`，再用 `sudo -n env NATURAL=1 RENEW_WAIT=64 timeout -k 2 85`，后接相同的 `./ns` 及参数。四次顺序同 K2。长窗只用于 oracle。退出码仅表示夹具退出，逐项核对输出。

K3b 按 rep 的八轮顺序，`sudo -n env NO_KERNEL_RA=1 WAIT_LINK=1 ./limit 25`，callback6 三个计数依次对应 ADDRESSES、RA_ADDRESSES、RA_ROUTES。K4 同 K2a 长窗，依次 V H B E V，B 为 H 客户端和 E 回调。
