# 从迁移前 main 到 .7：22 个用户态构建物到底变了什么

对照对象不是发布版本号：左侧是[精确旧 main 的完整固件](https://github.com/WenliangCao/owrt-rs/actions/runs/50810429569)，右侧是 [bd7c1b97 的两个独立源构建](https://github.com/WenliangCao/owrt-rs/actions/runs/50844606545)。右侧两次实际输出（21 个 AArch64 ELF 和 1 个原始 Wasm）逐文件内容完全相同。该轮没有通过**整固件**门槛，不能用用户态一致代替它。另附[原始逐项大小、SHA、构建选项和旧固件实际路径](native-programs.tsv)、[复查程序](native-programs.py)。

* **13 个完整 ELF 与旧 main 逐字节相同**：fstools、fw4、fwtool、logd、odhcp6c、odhcpd、reload-config、system、ubusd、uci、uclient-fetch、udhcpc、ujail。这不表示所连接的守护进程、系统 CA、内核或配置没有变化，跨进程实验仍是独立门槛。
* **1 个仅工具链标识改变**：entropy-rs 的文件大小不变（450,712 B），全部文件只有 13 字节不同，均在不装载的 ELF `.comment`。两段 `PT_LOAD` 描述符和全部装载字节完全相同。实际字段是 `OpenWrt GCC 14.3.0 r33311-981c978eff` → `OpenWrt GCC 14.3.0 r33553-be3d18fc70`。不归因为算法或运行时变化。
* **7 个 ELF 的装载字节改变**：dnsmasq（DHCP 名称/通知规则及冻结的 .7 PGO）；httpd（每客户端 CGI 上限、chunk 扩展、ubus list 和正常证书输入）；netifd（无线设备解析、发射功率、天线和新 handler 边界）；owrt-init（bridge 配置迁移、uhttpd 参数和脚本指纹）；procd（热插拔事件和环境）；rpcd（无线扫描和 LuCI 特性）；luci-rs（发行资源以及无线编辑规则）。细项、为何采纳及未覆盖模式见[迁移账本](../openwrt-25.12.7-audit.md)。5 个改动 ELF 的文件与旧版本恰好同长，不能把“长度相同”当成“执行内容相同”。
* **1 个 Wasm 也改变**：LuCI 浏览器端按真实选中信道处理无线编辑。两份新原始 Wasm 均为 2,880,871 B。旧版本保留了原始 Wasm 的 SHA，而其完整镜像内的 `/www/luci-static/rs/luci_bg.wasm` 是经 wasm-bindgen 转换后的文件（2,043,893 B，SHA `fbafaa5128cb9f630364f8521d16f470674ca8d5dda53e5f74b5dde0c1a71ef3`），不拿这个数倒推旧原始 Wasm 大小。

21 个不同 ELF 只各计一次：20,134,160 → 20,162,832 B，差额 **28,672 B**（httpd +20,480；netifd +8,192）。这是未压缩文件大小，既不等于镜像差额，也不等于运行时内存。按 SHA 查找旧系统实际常规文件，包括真实多入口/硬链接；不从文件名推断二进制身份。对所有 ELF 比较完整文件以及程序装载段，未访问任何设备。
