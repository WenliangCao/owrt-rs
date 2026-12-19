# 与 C 原版的对照测试

对外行为以镜像里的 C 程序为准。下面两个入口把 C 和 Rust 放进同样的环境、给同样的输入，逐项比较。
它们需要原版 rootfs 和 root，所以不在 CI 里跑；改动组件行为后、以及每次发布前，在 aarch64 Linux 构建机上跑一遍。不接触路由器。

| 入口 | 覆盖 | 用时 |
|---|---|---|
| `tools/c_differential.py` | 除 dnsmasq 外的十个组件，共 13 项 | 约 30 分钟（netifd 约 17 分钟，procd 约 7 分钟） |
| `tools/dnsmasq/c_cache_diff.py` | dnsmasq 的缓存：应答、过期应答、与本地租约共存、父子进程间传输 | 约 1 分钟 |

dnsmasq 的其他路径（选项解析、DHCP、TFTP、真实监听）目前没有能直接运行的 C 对照，由 Rust 测试和 [合同](contracts) 约束。

## 十个组件

```bash
sudo python3 tools/c_differential.py --inputs <输入目录> --out <新目录>
```

后面可以加名字只跑几项，例如 `uci rpcd-core`。每项输出一行结论，日志在输出目录。退出码：0 全部通过，1 有失败，2 输入不合格、没有运行。

| 名字 | 比较什么 |
|---|---|
| `uci` | 193 条命令的输出、退出码和写入的文件 |
| `fw4` | firewall4 自带的 31 个用例 |
| `logd` | 环形缓冲、`logread` 的各种过滤、ubus 接口 |
| `httpd` | 61 个请求：静态文件、CGI、鉴权、ubus 桥接 |
| `rpcd-core` | `session`、`uci`、`rc` 对象的 283 步；已接受的差异见[决策 0033](decisions/0033-recovery-after-partial-publication.md) |
| `rpcd-plugins` | `rpc-sys`、`network.rrdns`、`iwinfo`、`luci-rpc` 的 77 步 |
| `rpcd-luci` | 同一系统状态下 `luci-rpc` 的 11 个回复 |
| `ubusd`、`ubusd-user` | 同一串客户端操作，守护进程分别以 root 和 `ubus` 身份运行 |
| `reload-config` | 11 个正常场景和 17 个故障场景 |
| `procd` | 服务管理的全部 ubus 操作；已接受的差异见[决策 0024](decisions/0024-procd-service-list-respawn-fields.md) |
| `odhcpd` | 79 个 DHCPv6/RA 回复；已接受的差异见[决策 0023](decisions/0023-odhcpd-observable-differences.md) |
| `netifd` | `tools/netifd_suite.sh` 的 34 项，包括真实内核状态 |

`--prove-red` 给每项换上一个故意改错的 Rust 程序，要求它报错。改动对照脚本后要跑一次，否则“全部通过”可能只是什么都没比。

### 输入目录

| 名字 | 内容 |
|---|---|
| `rootfs/` | 原版 OpenWrt 25.12.6 的根文件系统，保留属主。程序会按 `packaging/image/native-25.12.6.json` 核对其中的 C 程序 |
| `bin/` | 待测的 Rust 程序，文件名同 `native-25.12.6.json` 里的 `binary`。可以直接取自发布镜像 |
| `examples/` | `sysprobe`、`devstatus`、`ifstatus`（netifd）、`notifier`（procd）、`owrt-benchmark` |
| `firewall4/` | firewall4 源码，检出 `b6e51575`，即 25.12.6 所用版本；较新的版本会有 35 个用例对不上 |
| `network`、`wireless` | 路由器的 `/etc/config/network` 和 `/etc/config/wireless`，**先去掉密码和密钥** |

`examples/` 里的程序在构建机上这样编译（再对 procd 的 `notifier` 和 `tools/benchmark` 照做）：

```bash
CC_aarch64_unknown_linux_musl=gcc cargo build --release --locked --target aarch64-unknown-linux-musl --manifest-path components/netifd/Cargo.toml --examples
```

## dnsmasq 缓存

C 一侧由未改动的 `cache.c`、`rfc1035.c` 编成，需要先构建一次参考目标文件：取 dnsmasq 2.93，打上 OpenWrt 25.12.6 的两个补丁，
再准备该版本所用的 libubox（`7dd12784`）和 ubus（`24864e78`）源码。

```bash
sh tools/dnsmasq/build_reference.sh <dnsmasq 源码> <libubox 源码> <ubus 源码> <参考目录>
```

```bash
python3 tools/dnsmasq/c_cache_diff.py --reference <参考目录> --out <新目录>
```

脚本会核对 C 源码的哈希。共 2,636 步。有两处 C 自己每次运行的结果都不同：同一地址多个反向记录的顺序，
以及一个租约改名后被复用的别名目标。这两处只要求 Rust 给出 C 也会给出的结果，并在输出里单独计数。

## 镜像软件包替换

`tools/image_substitution_test.sh <rootfs> <APK 目录>` 运行 `native_image.rs` 里被忽略的那个测试：
把固定版本的 wpad、hostapd、ethtool 装进原版 rootfs，确认校验能发现被改动的文件。
APK 取自发布页 `openwrt-25.12.6-apk-inputs-20261206`。
