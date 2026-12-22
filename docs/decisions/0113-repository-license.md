# 0113：仓库许可证改为 GPL-2.0-only（2026-12-22）

## 状态

生效。`components/httpd`、`components/uclient`（含 `shared`）及其打包元数据暂未改，见下文“待定”。

## 决策

仓库默认许可证为 GPL-2.0-only，全文见根目录 [`LICENSE`](../../LICENSE)。各 crate 的 `license` 字段、
自写文件的 SPDX 头和 apk/OpenWrt 包元数据随之改为 `GPL-2.0-only`。全部提交只有一位作者，可以改许可。

## 例外

- **`components/luci`（含 `browser`）保持 Apache-2.0。** 其中直接使用了 LuCI 的模板、文案目录和样式规则，
  这些是 Apache-2.0 授权，FSF 认为 Apache-2.0 与 GPLv2 不兼容，不能并入 GPL-2.0-only 的作品。
  它是独立程序（CGI/WASM），与其他组件仅是聚合分发。
- **第三方文件保留原许可**：`entropy` 内置的 jitterentropy（BSD-3-Clause，crate 字段为
  `GPL-2.0-only AND BSD-3-Clause`），`uclient` 中保留的 ISC 声明，mt76 等上游补丁沿用被改文件的 SPDX，
  `manifests/` 中的上游元数据原样保留。
- **dnsmasq**：上游为 GPL-2.0-only OR GPL-3.0-only，此处选 GPL-2.0-only；`--version` 输出按上游原文保留，属于兼容行为。

## 待定

`httpd`、`uclient` 和 `owrt-http-suite`（也产出原生 cgi-io）静态链接 `ring 0.17.14`，其许可为
`Apache-2.0 AND ISC`。GPL-2.0-only 二进制与 Apache-2.0 代码静态链接后分发，按 FSF 的解释不兼容。
这三处需要另定：GPL-2.0-or-later（合并后的二进制按 GPLv3 分发）、GPL-2.0-only 加链接例外，或保持
`MIT OR Apache-2.0`。定之前保持原样。

整机聚合包的许可串（[`native_image.rs`](../../tools/owrt-tools/src/native_image.rs) 的基础项和
[`25.12.7/assemble.sh`](../../tools/release/25.12.7/assemble.sh) 的 `license:`）同时包含这三处和 luci，随上面一起改。

## 影响的调用方和行为

只改许可声明和包元数据（apk `L`/`license` 字段、OpenWrt `PKG_LICENSE`），不改代码和运行行为。
重新打包后 apk 元数据与旧版本不同，属预期。
