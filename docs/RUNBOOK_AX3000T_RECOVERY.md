# AX3000T 救援手册（离线可用）

适用：Xiaomi AX3000T（RD03，MT7981B，AN8855，原厂小米 bootloader），已刷入本项目的集成镜像
（`/usr/share/owrt-control-plane/release.json` 的 `layout` 为 `native-eleven`）。
当前发布版 **v0.6.0 / OpenWrt 25.12.6**，更新于 2026-12-18。
v0.5 起 `owrt-recover-c` 拒绝 `native-full` 布局。v0.6.0 只换了内核（Rust PPE/FE），首选回退是保留配置刷回 v0.5.0，再不行刷回 v0.4.1。

写给断网时独自操作的人。每一级都比上一级更重，**先试轻的**。
标有“未演练”的步骤由脚本源码和设备事实推出，没有在这台路由器上实际走过。

旧的 stock + overlay 分层部署（v0.1 以前）已经没有了，它的步骤见 `v0.4.1` 标签里的本文件。

## 0. 先记住的五件事

1. **reset 键**：运行时短按 = 重启，长按 5 秒以上 = 恢复出厂。开机瞬间按住 = 小米 TFTP 救援。不要随手按。
2. **mesh 键**：运行时没有作用；开机过程中按 = 进入 OpenWrt failsafe。救援用它。
3. **灯**：黄灯闪 = 正在启动；蓝灯 = 启动完成；黄灯闪得明显更快 = 已进入 failsafe。
4. **failsafe 只有 `lan4` 口通**，地址 192.168.1.1，没有 Wi-Fi，也没有 DHCP。电脑有线口手动设为
   192.168.1.2/24，上网改用手机热点。
5. **`/rom` 里是 Rust 版，不是 C 原件。** C 原件在 `/usr/libexec/owrt-stock/`。
   **不要执行 `apk del owrt-control-plane`**：它会连 `/sbin/procd` 和恢复材料一起删掉，下次无法启动。

## 1. SSH 还通：先关掉可疑的功能

```sh
ssh root@192.168.1.1
cat /usr/share/owrt-control-plane/release.json | head -20
logread | tail -100
dmesg | tail -50
```

按现象选择，每一项都能单独撤回：

| 现象 | 操作 | 影响 |
|---|---|---|
| 无线卡顿、断流，转发异常，内核报 mt76/WED 错误 | `/etc/init.d/owrt-s4 off` | 关闭硬件卸载和 AP 发包参数，回到软件转发。会重载无线模块，**Wi-Fi 短暂中断**；撤回用 `on` |
| DNS 异常 | 把 `/etc/owrt-dnsmasq-resilience.conf` 的 `enabled` 改为 `0`，再 `/etc/init.d/dnsmasq restart` | 关闭上游容错 |
| 只有 IPv6 异常，IPv4 正常 | `uci delete network.wan6.ra_holdoff`，`uci commit network`，`ubus call network reload` | 撤回 2026-12-13 加的 RA 限频，IPv6 断开几秒。多半是上游问题，先看[清单](UPSTREAM_KNOWN_ISSUES.md) |
| 运行多日后可用内存低于 70 MB | 先别重启，按[排查步骤](reviews/ax3000t-field/RESULTS.md)记录后再处理 | 原因未查明；重启能恢复，但会清掉现场 |
| 某个服务没起 | `/etc/init.d/<服务> restart`，服务名为 `log` `rpcd` `network` `uhttpd` `dnsmasq` `odhcpd` `firewall` | `network` 会断网；**不要在线重启 ubusd**，需要时重启整机 |

在带有关闭重试的脚本上，若 `off` 返回非零或 `owrt-s4 status` 显示 `S4 off pending`，
先暂停依赖这次关闭的升级或回退。检查 `uci changes wireless`、`uci changes firewall` 和
`/var/run/uci/` 下对应的覆盖文件，保留其他人的修改。解决冲突并核实当前配置后重新执行
`/etc/init.d/owrt-s4 off`，确认命令成功、待办提示消失，再检查现场状态。

`owrt-s4 off` 以后，替换过的 `mt76.ko` 仍在，但补丁代码只在 WED 或 NPU 启用时才起作用。

## 2. 控制面程序本身有问题：换回 C 版

```sh
owrt-recover-c      # 看到 “All 11 C programs … staged” 才算成功
reboot
```

- 先校验全部原件，再替换 11 个程序和 dnsmasq 的 init、ACL，共 13 个文件。它不重启，也不改用户配置。
- **不恢复**内核模块 `mt76.ko`、完整版 wpad、硬件卸载和 Wi-Fi 调优。怀疑这些时先执行第 1 节的 `owrt-s4 off`。
- 校验失败就停下，保留现场，改走第 4 节。
- 中途断电可以重跑。

## 3. SSH 不通、蓝灯不亮：进入 failsafe（未演练）

1. 拔电源，网线接 `lan4`，电脑有线口设 192.168.1.2/24。
2. 插电。黄灯开始闪的 4 秒内**连按 mesh 键几次**（不是 reset）。黄灯变快闪即成功；错过就断电重来。
3. 登录（failsafe 使用临时主机密钥，root 无密码）：

   ```sh
   ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null root@192.168.1.1
   ```

4. 挂载可写分区，再选一种修复：

   ```sh
   mount_root
   /etc/init.d/owrt-s4 off --no-apply   # 只改配置，下次启动生效
   owrt-recover-c                       # 怀疑控制面程序时再执行
   sync; reboot -f
   ```

限制：按键事件由 `procd -h` 处理，而它现在是 Rust 版。如果连按 mesh 键始终进不去，
可能就是 procd 或更早的启动阶段坏了，直接走第 6 节。

## 4. 刷回上一个版本

SSH 或 failsafe 可用时，这是最干净的整体回退。镜像在电脑的 `private/images/`，也可从
[GitHub Releases](https://github.com/WenliangCao/owrt-rs/releases) 下载。

| 版本 | 本地路径 | SHA-256 |
|---|---|---|
| v0.6.0（当前） | `v0.6.0/owrt-0.6.0-openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin` | `3cfca10ee024f20bf0df16afa7722fe8f3f0ff33a25bdf97e79985e64d47b99c` |
| v0.5.0（首选回退） | `v0.5.0/owrt-0.5.0-openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin` | `195d49a324d089919535373194193ebecec6b10ca2792f38075a144bf7615b9e` |
| v0.4.1 | `v0.4.1/openwrt-25.12.6-native-eleven-v0.4.1-ax3000t-squashfs-sysupgrade.bin` | `e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38` |
| v0.4.0 | `v0.4.0/openwrt-25.12.6-native-eleven-v0.4.0-ax3000t-squashfs-sysupgrade.bin` | `ef7c173ee9b3e2cd76d769056124d7207366328809e6d1b4a81448a0066c77ef` |
| v0.3.3（无内核改动） | `rollback-v0.3.3/openwrt-25.12.6-native-eleven-v0.3.3-ax3000t-squashfs-sysupgrade.bin` | `5b4e7511b228f97b477b875ebfca4c93117e84e450d5c0f5178725e8bab3b151` |

```sh
# 电脑上：先核对哈希，再上传
shasum -a 256 <镜像>
scp -O <镜像> root@192.168.1.1:/tmp/fw.bin
# 路由器上
sha256sum /tmp/fw.bin
sysupgrade -T /tmp/fw.bin && sysupgrade /tmp/fw.bin    # 保留配置
```

- **刷回 v0.3.3 之前必须先执行 `/etc/init.d/owrt-s4 off`。** 保留的配置会继续打开 WED，
  而 v0.3.3 没有 mt76 修复，上行建连会变慢到 80–100 ms 甚至 1 秒。
- `/tmp` 只有约 117 MiB，而且和运行中的程序共用内存；上传前确认 `df /tmp` 还有 40 MiB 以上。
- 刷写过程中不要断电。回退镜像的刷写没有逐版演练过，但与日常升级是同一条 `sysupgrade` 路径。

## 5. 恢复出厂，再导入配置备份

在 SSH 或 failsafe（先 `mount_root`）中：

```sh
firstboot -y
reboot -f
```

结果是**当前镜像的出厂状态**：仍是 Rust 版，硬件卸载默认开启，并不会变回官方 OpenWrt。
重启后地址为 192.168.1.1，没有密码，Wi-Fi 关闭，需要插网线。再导入备份：

```sh
scp -O private/router-config-latest/config-backup-*.tar.gz root@192.168.1.1:/tmp/cfg.tar.gz
ssh root@192.168.1.1 'sysupgrade -r /tmp/cfg.tar.gz && reboot'
```

要永久回到官方 OpenWrt，用官方 25.12.6 `sysupgrade` 镜像走第 4 节的流程，加 `-n` 不保留配置。

## 6. 完全不启动：小米 TFTP 原厂救援（最后手段，未演练）

原厂 bootloader **不会自动切到另一个槽位**：OpenWrt 的分区布局占用了两个槽位，槽位 1 里没有可启动的系统。
因此内核启动不了时只能走这里。后果是设备回到**小米原厂固件 1.0.47**，OpenWrt 需要重新安装，
耗时数小时，不用拆机。

材料：`private/images/stock-rd03/miwifi_rd03_firmware_ef0ee_1.0.47.bin`，SHA-256
`77bf35b27b6ec29fbfe2c3f4280618cd70bade5e9998d407b634ce8a12825cc6`。

原理：开机时按住 reset 约 8–10 秒，bootloader 以 192.168.31.1 起 TFTP 客户端，向 192.168.31.100
请求按服务器 IP 十六进制命名的文件，校验小米签名后刷入并重启。macOS/Linux 用 dnsmasq 提供 DHCP + TFTP：

```sh
mkdir -p /tmp/tftp && cp miwifi_rd03_firmware_ef0ee_1.0.47.bin /tmp/tftp/C0A81F64.img
# 电脑有线口设 192.168.31.100/24；网线接路由器 LAN 口；拔掉 WAN 口
sudo dnsmasq --no-daemon --interface=<有线口名> --bind-dynamic \
  --dhcp-range=192.168.31.20,192.168.31.200,5m \
  --enable-tftp --tftp-root=/tmp/tftp --tftp-no-blocksize --port=0 --log-dhcp
```

拔电 → 按住 reset 插电 → 黄灯开始闪后松手 → 看日志里请求的文件名（不是 `C0A81F64.img` 就按日志改名重来）
→ 传完等几分钟，灯转蓝即完成。之后按 OpenWrt 提交 `f11e6e221ea1` 的说明重新安装。

## 7. 不要做

- 不拆机、不接 UART、不执行 `fw_setenv`。
- 不写 BL2、FIP、Nvram、Factory 分区。
- 没有用户明确要求，不刷写镜像；停电风险大时不刷。

## 8. 离线材料（2026-12-13 核对）

| 内容 | 位置 | 状态 |
|---|---|---|
| 路由器配置 | `private/router-config-latest/`，v0.6.0，2026-12-18，含 `ra_holdoff=60`、WED 关 | 有，哈希已核对 |
| v0.6.0、v0.5.0、v0.4.1、v0.4.0、v0.3.3 镜像 | `private/images/` | 有，哈希已核对 |
| 小米原厂固件 | `private/images/stock-rd03/` | 有，哈希已核对 |
| **Factory 分区（无线校准）**及 BL2、Nvram、Bdata、FIP | `private/router-mtd-backup-20261213/` | 有，2026-12-13 只读转储，与设备上的哈希一致 |

Factory 分区的校准数据无法从任何镜像补回。上面各级操作都不写这个分区。
这份转储只在本机一处，丢失后只要设备还能登录，就应重新做一份。每次刷机后更新本表和第 4 节。
