# 上游源码索引

[架构和覆盖](architecture.md) · [实验证据](evidence.md) · [复现主流程](reproduce.md)

行号指**解包后的相对路径、打发行补丁前**。从 [OpenWrt 981c978eff/package](https://github.com/openwrt/openwrt/tree/981c978eff/package) 的各自 Makefile 取 PKG_HASH 或 PKG_MIRROR_HASH，核对 [OpenWrt 源码镜像](https://sources.openwrt.org/) 的 11 个基包。[逐包路径、文件名、SHA-256](data/upstream.csv) 给出全部输入。读取这些代码用来解释机制，**不把基础源码当作 V 精确二进制**。例如 O 的 hostapd-common 为 r6，V 为 r7，基础版虽同 ca266cc2，wpad 变体、配置和补丁仍有别。内核工具目录中的不同 pin 也不是整套 V 源码身份。发布物字节和目标调用轨迹优先。

|包|入口与可复核的判断|为什么影响取舍|
|---|---|---|
|BusyBox 1.37.0|`networking/udhcp/dhcpc.c:466–574,1775–1792`，构造环境、调用/等待脚本及续租时钟|R4 可动外侧数据变换，不改变租约时间或原客户端重试。大量 applet 共享入口。|
|odhcp6c 10a52220|`src/odhcp6c.c:677–753,967–981,1244–1250`，先调用 script_call 再触发 ubus 事件；`src/script.c:444–571` 的状态、延迟、合并、终止/恢复、fork 和事件环境；`src/ubus.c:173,539–681,990–999` 的 get_state、states_to_blob、has_subscribers|R6 应从脚本接口开始。状态通知只有订阅者才生成，不能假设与已延迟的脚本同一时刻且顺序相同。V ELF 及连接依赖与 ubus 入口一致，未在设备上订阅。|
|netifd cbb83a18|`proto-shell.c:504,623,781–800` 分派更新与执行命令|只作为调用契约对照；V 用 Rust，客户端、事件脚本和内核并未合并为单一进程。|
|libubox 7dd12784|`jshn.c:189–300,401–426`，环境变量已有 AVL 索引，再构造 json-c 对象|“把 getenv 变哈希”没有消除环境、序列化和进程切换。|
|ubus 24864e78|`cli.c:161–169` 将 JSON 参数再转为 blob、查找对象并 invoke|优先在受控调用者直接发符合合同的 blob，保留通用 CLI、ubusd 和权限边界。|
|libnl-tiny 40493a65|`nl.c:388–455,500–529,665–679`，接收缓冲、探测和截断重试；`msg.c:378–386` 复制|N 的 C 侧可减少热分配但要保留变长、多段、凭据和持有期；不能把 GETLINK 压测计给每次无线唤醒。|
|hostapd ca266cc2|`src/drivers/driver_nl80211.c:881–914` 收管理事件，`src/ap/drv_callbacks.c:2572,2657` 分派，`src/ap/ieee802_11.c:6343–6360,6686` 进 handle_beacon、ap_list_process_beacon|W 在产生管理工作前解决，而不是把相同事件改用 Rust 再解析。邻居状态有消费者。|
|mt76 39c960c3|`mt7915/mt7915.h:19` 的 watchdog HZ/10，与 D [拟议变更](https://github.com/WenliangCao/owrt-rs/blob/282b7048b9cad732e0ee973d0d840699ac850768/packaging/kernel/mt76/patches/911-wifi-mt76-mt7915-obss-bcn-duty-cycle-filter.patch) 对读|名义开窗时间不是调度保证；V 的模块覆盖身份见架构页。|
|ucode 85922056|`main.c:122,143,565`，VM 初始化、编译、执行|每次新建解释器有固定成本；P 的 PID 扫描与解释器开销要分开量。|
|firewall4 b6e51575|`root/usr/share/ucode/fw4.uc:578,725–772,1986`，状态、加载和 zone|供恢复/对照，不能拿此 ucode 路径当 V 正常 fw4 请求路径。|
|ppp 2.5.2|`pppd/main.c:829,1915` 脚本执行边界，配合 V `/lib/netifd/proto/ppp.sh` 和三个 ppp 事件脚本|PPP 状态转换和身份协商是独立工作负载，不从 DHCP 的消息率估收益。|

可选复核（仓库根执行，Python 3，无需构建或安装）。只读取公开输入，任何一项不匹配即停；不运行上游程序。

```sh
python3 -I - <<'PY'
import csv, hashlib, re, subprocess
def get(url):
    return subprocess.check_output(['curl','-fsSL','--retry','2','--max-time','90',url])
with open('docs/reviews/rewrite-discovery/data/upstream.csv') as f:
    rows = list(csv.DictReader(f))
assert len(rows) == 11
for row in rows:
    recipe = get('https://raw.githubusercontent.com/openwrt/openwrt/981c978eff/package/'+row['recipe']+'/Makefile')
    pin = re.search(rb'^PKG_(?:MIRROR_)?HASH:=(.*)',recipe,re.M)[1].strip().decode()
    data = get('https://sources.openwrt.org/'+row['archive'])
    assert hashlib.sha256(data).hexdigest() == pin == row['sha256']
    print(row['archive'],'ok')
PY
```
