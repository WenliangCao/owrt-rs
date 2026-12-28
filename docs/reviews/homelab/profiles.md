# 隔离客机的可选公开合成配置

[`profiles.py`](../../../tools/luci-homelab/profiles.py) 提供显式选择的测试配置，
[`guest.py`](../../../tools/luci-homelab/guest.py) 与 [`routes.py`](../../../tools/luci-homelab/routes.py)
在公开 v0.4.1 用户空间启动的一次性
AArch64 QEMU 客机中核验页面。它们不是产品配置，不进入默认镜像，也不表示物理
AX3000T 已启用相应服务或设备。

## 边界

- profile 不修改 ACL、rpcd 权限、菜单依赖、已安装软件、产品源码或内核能力。
- profile 不提供 iwinfo、luci-rpc、hostapd、mac80211 或 wpa_supplicant 的合成成功应答。
- 公开客机没有持久盘、没有外部网络，只能经受限回环转发访问。
- 每个报告只保存状态、控件、文案、导航和选定的视图字段，不保存 Cookie、令牌、输入值或凭据。
- 所有 profile 都必须由命令行显式选择。默认捕获不加载它们。

## 可用 profile

| 名称 | 内容 | 能证明什么 | 不能证明什么 |
|---|---|---|---|
| `asu-config` | 按公开 `/etc/uci-defaults/50-attendedsysupgrade` 写入 server/client UCI，URL 使用保留域名 `https://asu.invalid` | ASU 两个页面在 UCI 条件满足后可达，原控件保留 | 没有联系升级服务，不证明联网构建、上传或刷写 |
| `wireless-offline` | 两个禁用的公开 mac80211 `wifi-device`、两个禁用接口和标准 kmodloader 黑名单 | 离线无线概览、信道页的配置投影及无 PHY 状态 | 不证明存在 radio PHY、驱动、固件、扫描、关联或射频发射 |

`wireless-offline` 的 UCI 内容是两个禁用的 `radio0` 2.4 GHz HE20 和 `radio1`
5 GHz HE80 配置，以及两个禁用的 AP/STA 接口。QEMU 内核始终没有 radio PHY，
也没有用测试插件替换 `iwinfo` 或 `luci-rpc`。

### guest.py 如何采纳 profile

`guest.py` 从最后一个 `--overlay` 向前检查。第一个包含
`etc/config/wireless` 或 `etc/modules.conf` 的 overlay 决定优先级。两个文件必须是
该同一 overlay 内的普通文件，`etc/modules.conf` 必须逐字节等于下面的黑名单，
否则无线配置保持为空：

```text
# Opt-in luci-homelab offline wireless profile.
blacklist cfg80211
blacklist mac80211
```

这允许把 `profiles.py` 单独生成的 `asu`、`wireless` 目录作为多个 `--overlay`
组合，也防止一个 overlay 的无线配置意外搭配另一个 overlay 的缺失或错误黑名单。
符号链接、目录、超过 64 KiB、包含 NUL 或拆分到不同 overlay 的配置都会回退为空无线。
`routes.py` 不再复制或改写启动器源码。

### 为什么黑名单不是模拟硬件

初次试验仅添加无线 UCI 后，公开 root 自带的 Filogic `cfg80211.ko` 被装进不匹配的
`armsr` QEMU 内核，PID `modprobe` 在启动完成后触发内核页错误并 panic。
profile 因而通过公开的 `/etc/modules.conf` 标准机制禁用 `cfg80211` 和 `mac80211`。
这是阻止不兼容模块加载，不添加模块、PHY、固件或成功 RPC。之后页面在真实无 PHY
状态下返回 200。

## 一键核验

在 oracle 的 `~/luci-hl-d56e61794` 下执行。默认基线报告
`route-lab/baseline.json` 已保存；重新生成时先运行基线再运行 `ui03`。

```sh
PYTHONDONTWRITEBYTECODE=1 python3 tools/luci-homelab/routes.py \
  --guest tools/luci-homelab/guest.py --work route-lab \
  --fixtures components/luci/examples/status-lab \
  --overlay baseline --port 18087 \
  --report route-lab/baseline.json

PYTHONDONTWRITEBYTECODE=1 python3 tools/luci-homelab/routes.py \
  --guest tools/luci-homelab/guest.py --work route-lab \
  --fixtures components/luci/examples/status-lab \
  --overlay ui03 --port 18087 \
  --report route-lab/ui03.json \
  --compare route-lab/baseline.json
```

单独生成两个可组合的 profile overlay：

```sh
PYTHONDONTWRITEBYTECODE=1 python3 tools/luci-homelab/profiles.py \
  --materialize asu-config --out lab/asu
PYTHONDONTWRITEBYTECODE=1 python3 tools/luci-homelab/profiles.py \
  --materialize wireless-offline --out lab/wireless
```

直接使用多 overlay 的启动器接口：

```sh
python3 tools/luci-homelab/guest.py restart \
  --work lab --fixtures components/luci/examples/status-lab \
  --port 18080 --overlay ui03 --overlay lab/asu --overlay lab/wireless
```

联合基线与候选的只读语义对照：

```sh
PYTHONDONTWRITEBYTECODE=1 python3 tools/luci-homelab/routes.py \
  --guest tools/luci-homelab/guest.py --work route-lab \
  --fixtures components/luci/examples/status-lab \
  --overlay baseline --overlay route-lab/asu --overlay route-lab/wireless \
  --port 18087 --report route-lab/profile-combined-baseline.json

PYTHONDONTWRITEBYTECODE=1 python3 tools/luci-homelab/routes.py \
  --guest tools/luci-homelab/guest.py --work route-lab \
  --fixtures components/luci/examples/status-lab \
  --overlay ui03 --overlay route-lab/asu --overlay route-lab/wireless \
  --port 18087 --report route-lab/profile-combined-ui03.json \
  --compare route-lab/profile-combined-baseline.json
```

查看配置：

```sh
PYTHONDONTWRITEBYTECODE=1 python3 tools/luci-homelab/profiles.py --list
```

`routes.py --profile` 仍可将一个或多个 profile 临时合并到一个 overlay 后调用
`guest.py`，该组合也走同一采纳规则。

## 实测结果

公开基线为 v0.4.1，候选为 `ui03`，两者均运行无盘、无外部网络、无 radio PHY 的
QEMU 客机。报告位于 `~/luci-hl-d56e61794/route-lab/`。

| 场景 | HTTP 200 | 可见菜单动作 | 账本路由可见 | 导航目标 |
|---|---:|---:|---:|---:|
| 默认 baseline / ui03 | 33 / 42 | 42 | 33 | 31 |
| `asu-config` + `wireless-offline` baseline / ui03 | 37 / 42 | 45 | 36 | 36 |

默认基线与 `ui03` 比较通过，仅概览多出 9 个交互控件。
两个 profile 联合的基线与 `ui03` 比较也通过，无缺失控件、导航或视图字段。

| 路由 | baseline | ui03 | 控件 | 视图字段 |
|---|---:|---:|---:|---:|
| `admin/network/wireless` | 200 | 200 | 17 / 17 | 39 / 39 |
| `admin/status/channel_analysis` | 200 | 200 | 2 / 2 | 1 / 1 |
| `admin/system/attendedsysupgrade/overview` | 200 | 200 | 4 / 4 | 0 / 0 |
| `admin/system/attendedsysupgrade/configuration` | 200 | 200 | 19 / 19 | 7 / 7 |

`channel_analysis` 的实际 `data-channel` 投影为两个配置设备：
`radio0` 2 GHz、`radio1` 5 GHz。`wireless` 的实际字段包含
`data-wireless`、`data-sid=radio0`、`radio1`、`default_radio0`、`default_radio1`，
两侧逐项相同。这是 UCI 配置投影，不是 PHY 或扫描结果。

两个 profile 联合后仍保留 5 条 404，均为缺依赖或硬件：

- `admin/status/routesj` 缺 `ip-tiny` / `ip-full` 路径。
- `admin/status/iptables` 要求 nft 缺席且存在 iptables，公开 ROM 正好相反。
- `admin/network/switch` 缺 `swconfig` 和 `@switch`。
- `admin/system/mounts` 缺 `/sbin/block`。
- `admin/system/leds` 在 QEMU 中没有 `/sys/class/leds`。

`LED`、`swconfig`、`ip-tiny` 等不添加 profile。它们需要真实已安装软件、设备权限或
硬件，不能用空壳文件、伪造 PHY 或改写菜单依赖来制造成功。

## 实际分派的页面

用当前脚本在两侧都指定 `--profile asu-config --profile wireless-offline`，
重新采集 d56e61794 与 59fe13b32。两侧 42 条路径中，36 条显示对应页面，
5 条缺依赖或硬件，另 1 条返回 HTTP 200 并显示其他页面。对照通过。
在 [0089](../../decisions/0089-luci-custom.md) 规定的 fw4 环境下，
访问 admin/network/firewall/custom 会显示 admin/network/firewall/zones。
桌面和手机均显示区域页标题、选中项和表格，未出现自定义规则编辑器。
这只验证了回退。需要具备 fw3 依赖的独立环境才能验证该编辑器。

脚本从 body 的 data-page 反查登记路径，保留路径名内的连字符。成功响应若缺少
唯一、已知的页面标识，或两侧页面标识不一致，即使控件相同也会报告失败。
旧基线文件没有该字段时，比较结果将列出 baseline_without_page_identity，
应重新生成基线再判断页面分派。用例见[路由测试](../../../tools/luci-homelab/test_routes.py)。

## 单独验证 JSON 路由提供者

guest.py 的 run、restart 与 routes.py 可显式加 `--ip-tiny-repo build_dir/base`。
这个选项独立于配置 profile，默认关闭。只在 oracle 的一次性客机中使用。

~~~sh
mkdir -p build_dir/base
base=https://downloads.openwrt.org/releases/25.12.6/packages/aarch64_cortex-a53/base
for name in packages.adb ip-tiny-6.18.0-r2.apk; do
  curl -fsSL "$base/$name" -o "build_dir/base/$name" || exit 1
done
sha256sum build_dir/base/*
~~~

在第一次解析菜单前，用原根的 apk 和密钥验证 packages.adb，只从该离线索引按包名
安装指定版本，禁用安装脚本，显式将 /sbin/ip 指向 /usr/libexec/ip-tiny。检查两个
地址族的 JSON 规则后启动服务。工具不提供 ip 输出，也不修改原根、菜单或 ACL。
这一过程不检验安装脚本和 alternatives 机制。索引会更新，比较两版时使用同一份。
脚本在报告中记录索引摘要，索引或提供者不一致时拒绝比较，JSON 页未命中也会失败。

本次两轮 d56e61794 的菜单、分派和 HTTP 状态一致，routes 为 404，routesj 为 200。
默认提供者下状态对调。对照工具还要求候选导航直接覆盖可见菜单叶子，旧版自身不满足
这一新增要求。索引 SHA-256 为
784bd2cf0a8f65033421dcfb69b8ffd14119e147125829c2b3085d794921be2e，包为
57bb04438e112c1bca0b46f6837b4955d1c73ee1a429915a8d70aa750c688f65。

## 剩余限制

这些结果覆盖公开合成配置下的离线页面、实际 CGI 菜单与真实无 PHY 状态。
它们不覆盖 active radio、扫描、关联、hostapd、WPA 握手、信道观测或射频操作。
这些路径仍需真实 AX3000T 或单独、明确标注的模拟测试环境。浏览器视觉与交互仍由
独立浏览器验证完成，本工具只比较服务端 DOM 契约。

首次联合运行 `ui03` 时，25 秒登录 smoke 窗口在 TCG 高负载下超时，随后同一 guest
连续三次 smoke 成功。测试启动器现按 `--timeout` 边界给登录 smoke 最多 60 秒，
并重新完成上述联合对照。
