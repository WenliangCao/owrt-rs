# 0021. MT7915 硬件占空比 OBSS 信标过滤（S3a）

- **状态**：补丁有效，未接入镜像；真机只做过短时 ABBA（每窗 30 秒）
- **日期**：2026-12-08
- **补丁**：`packaging/kernel/mt76/patches/911-wifi-mt76-mt7915-obss-bcn-duty-cycle-filter.patch`

## 背景与实测问题

在小米 AX3000T（MT7981B，OpenWrt 25.12.6，v0.4.1，默认开启 HFO+WED）上，数据面高载 CPU 已被硬件卸载降低 78%–88%，但日常/空闲态（44.5 小时累计，160,440 s）CPU 账本显示：

- `hostapd` 累计消耗 **800.0 CPU-s**（utime 406.8 s + stime 393.2 s），产生 **1,936,419 次 `minflt`**（12.1 次/秒）；
- `napi/phy0-7`（2.4 GHz RX NAPI）累计消耗 **677.2 CPU-s**；
- 两者合计 **1,477.2 CPU-s**，占整机 44.5 小时总 busy（4,755.6 CPU-s）的 **31.1%**（不含硬中断与 tasklet）；
- 空闲实时速率：`IRQ 74 (mt7915e)` 约 227–446 次/秒，`TASKLET` 约 465–898 次/秒，`IPI1` 约 175–342 次/秒。

根因是 2.4 GHz 周围存在约 **31 个邻区 BSS**，而 `mt7915e` 的硬件寄存器 `MT_WF_RFCR` 未设置 `MT_WF_RFCR_DROP_OTHER_BEACON`，导致所有邻区信标全部经 DMA 送入主机 `napi/phy0-7` 并经 `nl80211` 送往 `hostapd`。

## 决策

在 `mt7915e` 增加 `obss_bcn_duty_ms` 模块参数（`0644`，默认 `0` 关闭，运行期可调，有效范围 `2000–30000` ms）：

1. 仅在纯 AP 模式且未处于 `IEEE80211_CONF_MONITOR`、`FIF_BCN_PRBRESP_PROMISC`（扫描/ACS）、`FIF_OTHER_BSS` 状态时生效；
2. 每个周期前 `1000 ms` 保持关闭 `MT_WF_RFCR_DROP_OTHER_BEACON`，保证 `mac80211` HE BSS Color 碰撞检测和 `hostapd` OLBC（60 s 老化）每周期收到约 9–10 帧邻区信标；其余时间置位硬件丢弃；
3. 触发扫描（如 `iw dev <2g> scan`）或切换非 AP 模式时立即自动放行。

## 真机 ABBA 实测证据

在精确 stock ABI（`.vermagic = f0a7348f9cb959e1bf4d0447669b031e`）下编译 `mt7915e-s3a.ko`，通过纯内存 `/tmp` 免刷机热替换加载（`wed_enable=1`），原地切换 sysfs `obss_bcn_duty_ms` 进行 30 秒对称 ABBA：

| 窗口 | `obss_bcn_duty_ms` | `hostapd` CPU | `hostapd` `minflt/s` | `IPI1/s` | `ctxt/s` |
|---|---:|---:|---:|---:|---:|
| A1 | `0` | `5.33 ms/s` | `13.3 /s` | `342.4 /s` | `994.0 /s` |
| B1 | `10000` | `1.67 ms/s` | `2.3 /s` | `194.2 /s` | `921.6 /s` |
| B2 | `10000` | `1.00 ms/s` | `1.5 /s` | `98.9 /s` | `671.6 /s` |
| A2 | `0` | `5.67 ms/s` | `12.0 /s` | `174.5 /s` | `1129.7 /s` |
| C1 | `5000` | `1.33 ms/s` | `2.6 /s` | `98.2 /s` | `619.9 /s` |
| D1 | `20000` | `0.67 ms/s` | `1.1 /s` | `104.3 /s` | `738.2 /s` |

- `obss_bcn_duty_ms=10000`（90% 过滤）对比 `0`：`hostapd` CPU **−75.8%**（5.50 → 1.33 ms/s），`minflt/s` **−85.0%**（12.65 → 1.90 /s），`IPI1/s` **−43% ~ −60%**，`dmesg` 全程 **+0 行**。
- 功能验证：开启 `10000` 期间，2.4 GHz 客户端 `192.168.1.216` `ping` 4/4 0% 丢包；`iw dev phy2-ap0 scan ap-force` 自动放行并扫出 31 个邻区 BSS。

## 兼容性与风险

- 默认值 `0` 不改变任何寄存器写入。唯一差别是驱动向 `mac80211` 声明支持 `FIF_BCN_PRBRESP_PROMISC`，扫描放行靠它判断；
- 参数对每个纯 AP 的 phy 都生效，不只 2.4 GHz；5 GHz 没有单独测过；
- 证据限于 30 秒窗口、一个 2.4 GHz 客户端和一次扫描。长时间运行、多客户端漫游、OLBC 与 BSS Color 的实际触发都没有测过；
- 仅在纯 AP 且非扫描/监听态生效，保留 OLBC 与 BSS Color 保护；
- 建议日常默认值取 `10000`（每 10 秒放行 1 秒）。
