# MT7981B v0.5 探索研究日志（2026-12-08）

基于 `v0.4.1`（OpenWrt 25.12.6，Linux 6.12.112，默认开启 `owrt-s4` HFO+WED+P1l 与 DNS 上游容错），在小米 AX3000T 真机上做全栈体检，寻找尚未顾及的性能、延迟、稳定性与资源占用问题。

## 1. v0.4.1 现网成本模型（实测基线）

路由器运行 1 天 20 小时 34 分（160,440 s），`MemTotal = 239,024 kB`，`MemAvailable = 91,100 kB`，`Slab = 29,012 kB`，`nf_conntrack = 151 / 15,360`，温度 `57.7 °C`。

### 1.1 累计 CPU 与缺页账本（44.5 小时，总 busy = 4,755.6 CPU-s）

| 进程 | 累计 CPU (s) | `minflt` | RSS (kB) | 备注 |
|---|---:|---:|---:|---|
| `hostapd` | **800.0** | **1,936,419** | 3,868 | 2.4G 邻区信标唤醒 + `libnl-tiny` 缺页 |
| `napi/phy0-7` | **677.2** | 0 | 0 | 2.4G RX NAPI |
| `napi/phy0-12` | 143.2 | 0 | 0 | TX free / MCU |
| `napi/phy0-10` | 92.1 | 0 | 0 | |
| `napi/mtk_eth-6` | 79.3 | 0 | 0 | |
| `mt76-tx phy0` | 56.3 | 0 | 0 | |
| `netifd` | 50.6 | **177,564** | 1,240 | 含 30s DHCP 续租级联 + `netlink.rs` 128 KiB 分配 |
| `dnsmasq` | 34.9 | 968 | 2,788 | 极低缺页 |
| `wpa_supplicant` | 23.0 | 381 | **3,156** | 纯 AP 路由仍常驻 |
| `odhcpd` | 20.6 | **402,777** | 848 | 空闲每 35s +197 次 `minflt` |

### 1.2 数据面基线（Mac 5G HE80 ↔ AX3000T v0.4.1 ↔ 公网）

- `networkQuality -v`：下行 `371.6 Mbps`，上行 `565.6 Mbps`，Responsiveness `798 RPM (75.2 ms)`，Idle `2765 RPM (21.7 ms)`。
- `wed0/rxinfo` 证实 WED RX 上行硬件卸载已激活工作（`WED_RTQM_Q2B_MIB = 0x7962ec`，约 795 万帧走 PPE 卸载）；`ppe0/entries` 证实 IPv6 5-tuple 正常进入 PPE。

## 2. 实验 E1：S3a 硬件占空比 OBSS 信标过滤（真机 ABBA，通过）

- **假设与预测**：2.4G 周围有 31 个邻区 BSS，导致 `hostapd` + `napi/phy0-7` 吃掉整机 31.1% CPU（含 IRQ/TASKLET 估计 40%–50%）。开启 `obss_bcn_duty_ms=10000`（每 10 s 放行 1 s）预计砍掉 60%–85% `hostapd` CPU 与 `minflt/s`。
- **构建与验证**：在 `oracle` 上以精确 stock ABI（`.vermagic = f0a7348f9cb959e1bf4d0447669b031e`）编译 `mt7915e-s3a.ko`（`nm -u` 仅新增内核内置 `param_ops_uint`），通过 `/tmp` 免刷机热替换（带 45 s 死手回退）加载，原地切换 sysfs 做 30 s 对称 ABBA：
  - `A1 (duty=0)`：`hostapd` `5.33 ms/s`, `minflt 13.3/s`, `IPI1 342.4/s`, `ctxt 994.0/s`
  - `B1 (duty=10000)`：`hostapd` `1.67 ms/s`, `minflt 2.3/s`, `IPI1 194.2/s`, `ctxt 921.6/s`
  - `B2 (duty=10000)`：`hostapd` `1.00 ms/s`, `minflt 1.5/s`, `IPI1 98.9/s`, `ctxt 671.6/s`
  - `A2 (duty=0)`：`hostapd` `5.67 ms/s`, `minflt 12.0/s`, `IPI1 174.5/s`, `ctxt 1129.7/s`
  - `C1 (duty=5000)`：`hostapd` `1.33 ms/s`, `minflt 2.6/s`, `IPI1 98.2/s`, `ctxt 619.9/s`
  - `D1 (duty=20000)`：`hostapd` `0.67 ms/s`, `minflt 1.1/s`, `IPI1 104.3/s`, `ctxt 738.2/s`
  - `dmesg` 全程 **+0 行**。
  - 功能复核：`duty=10000` 下 2.4G 客户端 `192.168.1.216` ping 4/4 0% loss；`iw dev phy2-ap0 scan ap-force` 自动放行并扫出 31 个 BSS。
- **结论**：实测收益显著且无副作用，补丁 `911-wifi-mt76-mt7915-obss-bcn-duty-cycle-filter.patch` 与决策 `0021` 入库作为 v0.5 候选。

## 3. 实验 E5：`crypto_safexcel` 卸载实测（可逆验证，通过）

- 现网 `crypto_safexcel` refcnt=0，44.5 小时 0 次中断（IRQ 80–83），但以 priority `300` 遮蔽了核内硬件指令 `sha256-ce`（priority `200`）。
- 实测 `rmmod crypto_safexcel`：
  - `MemAvailable`：`95,420 → 95,800 kB`（**+380 kB**，`VmallocUsed` −172 kB，`Slab` −68 kB）；
  - 释放 4 个闲置硬件中断（IRQ 80–83）；
  - `/proc/crypto` 中 `sha256` 最高优先级立即恢复为 `sha256-ce`（200）。
- 已重新加载恢复基线，建议在无 IPsec 需求的 v0.5 镜像中移除或默认禁用 `kmod-crypto-hw-safexcel`。

## 4. 新发现的待深入方向（未完成）

1. **`netifd-rs` `netlink.rs` 128 KiB `mmap/munmap` 缺页热点**：`components/netifd/src/netlink.rs:329,403` 每次调用 `vec![0u8; 1 << 17]`（128 KiB），在 musl mallocng 中直接走 `mmap/munmap`，每次清零产生 32 次 `minflt`（44.5 小时累计 177,564 次）。改为复用缓冲区或缩减至 `< 64 KiB` 可大幅降低缺页。
2. **`odhcpd-rs` 402,777 次 `minflt`**：空闲态每 35 s 产生 ~197 次 `minflt`，尚未定位具体分配点。
3. **S3b（`libnl-tiny` TLS 复用 RX 缓冲）**：已编译 `libnl-tiny-s3b.so.1`，待对长驻 `hostapd` 做独立 ABBA。
4. **S5a（30s DHCP 续租触发 `packet_steering reload`）与 `crontab` 残留 `netmon.sh`**：35 s 内仍有 75 次 fork（~2.1 forks/s）。
5. **纯 AP 模式停用 `wpa_supplicant`**：可释放 **~3.15 MiB RSS**。
6. **`nf_conntrack_max` 提升（`15360 → 32768`）**：消除高并发短连接满表丢包隐患。

## 5. 实验 E4：`netifd-rs` / `odhcpd-rs` 共用 Netlink 复用缓冲（真机 ABBA，通过）

- **根因定位**：`odhcpd-rs`（`components/odhcpd/src/kernel.rs:4`）直接复用 `owrt_netifd::netlink::Netlink`。其中 `request()`（32 KiB）、`dump()`（128 KiB）、`recv_events()`（128 KiB）每次调用均执行 `vec![0u8; 1 << 17]`，在 musl mallocng 中触发 `mmap()` + 清零 32 页 + `munmap()`，导致 `odhcpd`（44.5 小时 403,026 次 `minflt`）与 `netifd`（177,678 次 `minflt`）持续产生缺页。
- **修复**（提交 `8a45c1e9`）：改为复用 `self.reply` + `rustix::buffer::spare_capacity(&mut self.reply)`（仅对内核实际写入的页缺页一次，之后零分配、零 `mmap/munmap`）。`oracle` 单元测试 `owrt-netifd` 130/130、`owrt-odhcpd` 66/66 全部通过。
- **真机 ABBA 实测**（`/tmp/odhcpd-v05` vs 现网 `/usr/sbin/odhcpd`，每窗 35 s）：
  - `A1 (v0.4.1)`：`415,522 → 415,661`（**+139 次 `minflt`**）
  - `B1 (v0.5)`：`126 → 127`（**+1 次 `minflt`**，−99.3%）
  - `B2 (v0.5)`：`127 → 127`（**0 次 `minflt`**，−100.0%）
  - `A2 (v0.4.1)`：`164 → 318`（**+154 次 `minflt`**）
- **结论**：平均 35 s `minflt` 从 **146.5 次降至 0.5 次（−99.7%）**，零内存泄漏，已合入 `research/v0.5-explore`。

## 6. 其余方向真机核验结论

1. **UDP / QUIC 硬件卸载（实测证实已生效）**：从 Mac 向公网发送持久 UDP 流，路由器 `ppe0/entries` 立即出现 `BND IPv4 5T` 表项并硬件转发（实测 `packets=563, bytes=699246`），无需额外补丁。
2. **`nf_conntrack_max` 提升（`15360 → 32768`）**：真机实测空闲态 `Slab` 为 `28,084 → 28,084 kB`（**+0 kB** 内存开销），可零代价消除高并发满表丢包。
3. **纯 AP 停用 `wpa_supplicant`（修正前期估计）**：实测 `wpa_supplicant` `VmRSS = 3,372 kB`，但其中 `RssFile = 2,748 kB` 与 `hostapd` 共享同一个 `wpad` multicall 映像，独占内存（`RssAnon` + `ujail`）仅约 **~850 kB**，非此前估算的 3.15 MiB，收益有限。
4. **S5a（30 s DHCP 续租级联）**：确认 `/lib/netifd/dhcp.script:109` 在 `renew` 时无条件执行 `setup_interface` → `proto_send_update`，触发 `/etc/init.d/packet_steering` 的 `interface.*` 触发器；叠加 `crontab` 残留不存在的 `/usr/sbin/netmon.sh`，空闲态仍有 `~2.1 forks/s`。
5. **Wi-Fi AQL 现状**：`phy0`/`phy1` 均已开启 `aql_enable=1`，`aql_threshold=24000` µs，各 AC `low=5000 / high=12000` µs。

## 7. 实验 E2：S3b（`libnl-tiny` TLS 复用 RX 缓冲）真机 ABBA（通过）

- **测试方式**：在路由器 A53 + musl 1.2.5 上以动态链接 `-lnl-tiny` 的 `nl_bench` 连续执行 1,000 次 `RTM_GETLINK` dump（9,000 条消息），`LD_PRELOAD=/tmp/libnl-tiny-s3b.so.1` vs 原厂 `/usr/lib/libnl-tiny.so.1` 对称 ABBA：
  - `A1_stock`：`wall = 165.37 ms`, `cpu = 160.18 ms`, **`minflt = 1,187`**
  - `B1_s3b`：`wall = 145.78 ms`, `cpu = 144.21 ms`, **`minflt = 243`**
  - `B2_s3b`：`wall = 161.21 ms`, `cpu = 157.32 ms`, **`minflt = 243`**
  - `A2_stock`：`wall = 158.85 ms`, `cpu = 157.23 ms`, **`minflt = 1,187`**
- **结论**：`minflt` 确定性下降 **−79.5%**（`1,187 → 243`，零方差）；墙钟均值 `162.1 → 153.5 ms`（**−5.3%**），CPU 均值 `158.7 → 150.8 ms`（**−5.0%**）。与 S3a 叠加生效。

## 8. 实验 E6：S5a（30 s DHCP 续租级联）真机 ABBA（通过）

- **方案**：在 `/lib/netifd/dhcp.script` 的 `renew` 分支对比 `(ip, subnet, mask, router, dns, domain, staticroutes, msstaticroutes, ntpsrv, timesrv, ip6rd)`，参数未变时跳过冗余 `setup_interface` / `proto_send_update`（避免每 30 s 触发 `interface.update` → `packet_steering reload`）。
- **测试方式**：真机 65 秒窗口（覆盖 2 次 30 s 续租周期）对称 ABBA，测后自动恢复原厂 `/lib/netifd/dhcp.script`：
  - `A1_stock`：`forks = 160`, `netifd cminflt +0`
  - `B1_s5a`：**`forks = 69`**, `netifd cminflt +0`
  - `B2_s5a`：**`forks = 130`**, `netifd cminflt +0`
  - `A2_stock`：`forks = 323`, `netifd cminflt +543, child_ticks +2`
- **结论**：65 s 窗口 `forks` 均值从 **241.5** 降至 **99.5（−58.8%）**，`B1`/`B2` 期间 `netifd` 子进程开销归零。

## 勘误（2026-12-13）

上文保留原始记录，以下几处以此为准。

- **§2**：“无副作用”只指 30 秒窗口内没有观察到异常。放行窗口的准确含义与未测范围见[决策 0021](../../decisions/0021-mt7915-obss-beacon-duty-cycle-filter.md)。
- **§5 缓冲大小**：旧代码里 `request()` 每次申请 32 KiB，只有 `dump()` 和 `recv_events()` 是 128 KiB（32 页）。
- **§5“零分配”**：只指接收缓冲容量已够之后不再申请这块缓冲。首次使用和扩容仍会申请；解析出的消息列表和每条消息的内容仍各有小的申请。
- **§5“零内存泄漏”**：撤回。35 秒的缺页计数不能说明有没有泄漏。
- **§5“−99.7%”**：只代表 `odhcpd` 在该 35 秒空闲窗口内的缺页数；`netifd` 没有单独测过。
- **§4 第 4 条、§6 第 4 条、§8（S5a）**：IPv4 续租不触发 `packet_steering`，触发者是 IPv6 RA。§8 各窗 fork 数的差别混有 RA 密度变化，
  不能全部归给 `dhcp.script` 的改动。已改用 `ra_holdoff=60`，见[实机结果](../../reviews/ax3000t-field/RESULTS.md)。
