# 0019：镜像改用完整 wpad-mbedtls 以支持 802.11k/v（2026-11-29）

## 背景

stock 25.12.6 镜像带的是 `wpad-basic-mbedtls`（hostapd-common r6）。对两个二进制做字符串比对：

| 配置项 | wpad-basic-mbedtls r6 | wpad-mbedtls r7 |
|---|---|---|
| `rrm_neighbor_report` / `rrm_beacon_report`（802.11k） | 有 | 有 |
| `bss_transition` / `wnm_sleep_mode`（802.11v） | **无** | 有 |

basic 已经支持 802.11k，但不支持 802.11v。`/etc/config/wireless` 里的 `bss_transition` 和 `wnm_sleep_mode` 会经 `lib/netifd/hostapd.sh` / `usr/share/ucode/wifi/ap.uc` 写进 hostapd 配置，basic 二进制不认这两个选项。

当前 feed 只有 r7。r6→r7 只差上游 cf2cae90（usteer link-measurement 日志降噪）；beacon-request 越界修复在 r6 里已经有了。wpad-mbedtls r7 除了依赖 `hostapd-common=…-r7`，其余依赖与 basic 相同，stock 里都有。

## 决策

在 spec 里新增 `stock_package_substitution`：删掉 `wpad-basic-mbedtls`，换装 `wpad-mbedtls` 和 `hostapd-common` 的 r7 官方包，两个包都按 URL + SHA-256 钉死。

- `native-image fetch` 下载这两个包并校验 SHA-256。
- `native-image substitute` 在 native APK 装完之后，在 `assembled-rootfs` 上执行 `apk del`，再执行 `apk add --allow-untrusted`，全程 `--no-scripts`。
- `native-image verify` 的检查：
  - 包集合按替换调整；
  - 两个新包拥有的每个文件，都与 `apk extract` 解出的 pinned APK 逐字节相同，模式和属主也相同；
  - 旧包独有的文件已全部删除；
  - 其余 stock 文件仍要求不变；
  - `S19wpad` 启动链接仍在；
  - 替换记录写进 `release.json` 和发布 manifest。

## 信任模型

OpenWrt 25.12 不给单个 APK 签名，只签名滚动更新的 `packages.adb` 索引。spec 里的 SHA-256 就是信任锚，这与 stock 镜像本身的处理方式相同。

2026-11-29 做过一次核验：用签名索引（packages.adb sha256 `dcdedee5b11c3875d5e348b7e27a553c1cc2b9d1500740bf932d96fe87903f08`）在不加 `--allow-untrusted` 的情况下安装这两个 pinned 包，得到的 rootfs 与 `--allow-untrusted` 安装的结果逐字节相同（只有 world 约束写法不同）。

## 后果

- 新增 `/etc/config/radius`、`/etc/init.d/radius`、`/usr/sbin/hostapd-radius`。因为装包时 `--no-scripts`，radius 服务不会被启用。
- `owrt-recover-c` 不回退 wpad：它是上游 C 程序，不在 Rust 组件范围内。
- 风险：feed 出 r8 后，downloads.openwrt.org 上的 r7 会消失，`fetch` 会因此失败。为此，`verify` 把这两个 APK 一起放进输出目录和 `apk_sha256`：打标签发布时，它们会作为 `*.apk` 资产上传，也会进入 `build-inputs-and-packages.tar.gz`。r7 下架后，把 spec 的 `url` 改指向这些资产即可重建。
- world 里两个包是按哈希钉住的文件安装（和 native 包本身相同）。设备上执行 `apk upgrade` 不会自动把它们换成 feed 的新版本。
- 已知审计边界（之前就存在，不是本次引入）：base 里没有的新路径，只有声明的组件、集成文件和替换包拥有的文件会被检查；不属于任何包的残留文件不会被发现。
- 802.11k/v 的实际启用（`ieee80211k`、`bss_transition` 等 wireless 选项）属于设备配置，不在镜像里。
