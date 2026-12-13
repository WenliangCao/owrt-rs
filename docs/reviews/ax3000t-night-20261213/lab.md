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
