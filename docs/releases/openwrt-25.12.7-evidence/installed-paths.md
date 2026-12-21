# 原版组件是否真正进入源码镜像？

不是只比包名。对 [bd7c1b97 的两次真实源构建](https://github.com/WenliangCao/owrt-rs/actions/runs/50844606545) 的 **Rust 用户态接管前** 的整套原版程序，与 AX3000T 官方 25.12.6、25.12.7 实际发布的 SquashFS 各自比较。输入镜像的 SHA 在 [构建记录](firmware-receipts.md)。[两个源构建的逐路径数据](source-bd7-paths.tsv.gz) 经独立计算完全相同，压缩证据 SHA-256 `366b81f58673272b20421badcd1173ee8817c6722491417b9710c50324ebebc9`。离线运行 [脚本](installed-paths.py)，依次提供已展开的官方 .6、官方 .7、源根和新输出路径，即可复查。只以 APK 登记的 bin/etc/lib/sbin/usr/www 文件（含包清单）为分母，每条记录原有类型、权限、内容或符号链接目标；不跟随链接读取宿主机文件。不包括未登记生成文件、设备、目录时间、APK DB 或整个镜像的外层包装。

| 1,066 个路径的实际情况 | 数量 |
| --- | ---: |
| 三者类型/权限/内容全部相同 | 881 |
| 源根与官方 .7 相同、与官方 .6 不同 | 152 |
| 源根与官方 .6 相同却偏离官方 .7 | 0 |
| 官方 .7 与源根都有，但与官方 .7 不相同 | 7 |
| 源根独有 | 24 |
| 官方 .7 独有 | 2 |

152 项中 **96** 个在相同路径已有旧版内容，**56** 个 .6 没有这个路径（包括内核目录名由 6.12.112 变为 6.12.122）；不能把后者说成 56 种算法更新。两端都有的 1,040 个路径中，1,033 个与官方 .7 完全相同。新增 24 个来自预期的完整版 wpad、ethtool、4 个中文翻译及相应安装/清单文件。消失的 2 个是被替代的 wpad-basic-mbedtls 的 .list/.rusers，未丢失官方服务程序。

7 个源根差异逐项解释：

- `distfeeds.list`：源码阶段只有内核 feed 的 ABI 路径不同。实际生产的 native 布局移除这条上游不存在的定制 ABI feed，保留 7 条原版用户态 feed 和发行验证密钥。不能声称官方通用 kmod 可直接装在定制内核上。
- `usr/sbin/wpad`：明确选择完整的 `wpad-mbedtls`，而非较小的官方 `wpad-basic-mbedtls`，校验同版 hostapd-common；选项独有的 RADIUS 配置/程序也计在上面的 24 项。
- `mt76.ko`、`mt76-connac-lib.ko`、`mt7915e.ko`：真实产品已有 Rust WED 接口。三个模块的原始模块依赖名称与 .7 官方相同，所需普通 6.12.122 模块版本也相同；并未据此断言通用模块可替换。mt76 的导出名称中两个换为项目 WED 变体，另增一个 WED DMA 回收入口；另两者的外部导出名集合不变。
- `nf_conntrack.ko`：官方 155,256 B / 源构建 152,240 B，106 / 102 个导出名；`nf_nat.ko`：43,464 / 41,856 B，24 / 23 个。缺少的五个均为 `nf_conntrack_ovs.o` / `nf_nat_ovs.o` 接口（nf_ct_add_helper、nf_ct_handle_fragments、nf_ct_helper、nf_ct_skb_network_trim、nf_ct_nat）。实际 Kconfig/Makefile 对应 Open vSwitch / TC act_ct 的可选选择。官方与定制的两模块声明相同的依赖；**已装 55 个模块都不导入这五项**。官方 .6 和 .7 都导出这五项；实际发布的旧项目 v0.6.0 也不导出它们，这不是本次迁移新删掉的接口。需要可选 OVS/act_ct 的不同配置仍须同源重编，不能把“预装模块没有消费者”外推成所有第三方模块兼容。

5 个差异模块之外的 50/55 个 .ko 在相同路径逐字节、权限与类型匹配官方 .7。另对刚刚产出的 21 个 Rust AArch64 用户态 ELF 读实际 program/dynamic headers：21/21 均无 PT_INTERP 或直接 DT_NEEDED；Wasm 不算 ELF。静态没有直接动态库依赖**不代替** IPC、动态加载、设备调用、进程协作或启动验证。此前完整系统试验、四套系统的实测对照、真机缺口分列在 [验收记录](firmware-receipts.md)。
