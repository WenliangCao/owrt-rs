# LuCI 路由、邻居、策略规则：两种输出，六张表

[设计](../../decisions/0057-luci-routes.md) · [矩阵](matrix.csv)
· [提示层](tooltip.csv) · [手机](screens/stock-routes-root-en-1-1-native-4.png)
· [中文 IPv4](screens/v041-routesj-root-zh-0-0-native-4.png)
· [中文 IPv6](screens/v041-routesj-root-zh-0-1-native-6.png)

独立实验，不更改镜像。基于 `e6aee294b7f53f434e8c7f51be4a4fc26ce5968b`。
受测 components/luci tree `4256cb48ccecccd95285af656f28c88635cb4a39`。
H 是官方 OpenWrt 25.12.6 AX3000T，V 是 owrt-rs v0.4.1；
[输入、SDK 和构建命令](../native-luci/README.md)、
[访客与状态数据](../luci-status/README.md)。非发布 Linux CI，host、
Filogic SDK + 用户态 QEMU 各 25/25，浏览器状态单元 9/9、暂存 2/2、
fmt 和 Clippy -D warnings。并非 GitHub CI 跑了所有实验。

| 对象 | SHA-256 |
|---|---|
| H/V 上游 routes.js | 77925cf78b0e62498c80db11b93ded519f0bdd96972956a853a6f14e3ce9f72d |
| H/V 上游 routesj.js | b4409423c21fc423dc5705eec090b00edeff8a7f760a65ca69ac0235a3576858 |
| ARM64 CGI 790,704 B | e30ee049e8c97726e6f76129e77737ba6b6cf76eec9d57e118ac9c61b35b0965 |
| Wasm 301,589 B | 315c70173ba3863ad47692b48767938eb3438d7d545f3f1c7599caf2cfccee78 |
| 生成的绑定 37,700 B | 01b2087c877c0dd194ddeb1c11dcd2431869424f08f97851d922501830782ac9 |

## 固定输入，不把页面空壳当作证据

仅在无 NIC、无磁盘的 ARM64 一次性客体内用合成身份和配置。预置 lo 的
loopback 和名为 uplink2 的静态接口，地址 192.0.2.10/24、2001:db8:1::10/64，
网关各为同前缀的 .1 和 ::1，metric 11。运行 ubusd、rpcd、netifd；
从 network.interface dump 得到同一组标签输入。用仅有 luci-base 读权限
的 viewer、再用有完整权限的合成用户各登录。两根、两页均拒绝 viewer
(403)，完整用户得到 200。首次切换 JSON 测试提供者时，上游沿用旧菜单
缓存导致 404；复核按每种菜单新建根或先撤去旧索引，不能只改文件后
就假设显示的功能相同。

1. [十二种 argv 的返回数据](../../../components/luci/examples/routes-lab/ip.json)
   按命令逐项提供：文本用换行连接，JSON 序列化数组，空场景以非零
   code、无 stdout 返回。原版在浏览器侧固定 file.exec 返回，候选由客体
   内的固定提供者经真实 rpcd 读取。两侧使用客体的 CGI 页、相同的主题、
   菜单、翻译和网络数据。仅供这轮渲染的 ip-full 标识不是实装证明。
2. Chromium 156.0.8078.79，隔离 origin，禁用外部请求、service worker，
   DPR=1，1366×768 与 390×844 触屏、明暗、IPv4/IPv6。英文覆盖
   有/无记录；V 再测有记录中文。等表格和字体就绪、结束有限动画后
   截全页。每种先重复原版，比对原版自身的 RGB、布局、标题、文字和初始
   状态，再看候选。矩阵 32 H + 48 V：68,898,852 个 RGB 像素、11,352
   个元素框，变化数均 0，标题和文字也相同。三张样图各与原版 PNG
   逐字节一致，故仅存一份。
3. 两个页签复测。桌面英文有数据的两种输出还逐表逐列双向排序，再切回
   IPv6 刷新。状态比对包括全部表格文字、排序标志、类、标题、提示属性和
   页签；一次交互序列只计在 IPv4 行。364/364 一致。另对 H 英文、
   V 中文桌面 JSON 当前活动面板的一共 20 个入口逐个鼠标悬停、移出；
   与两次原版对照的文本、位置、尺寸、类、可见和消失状态均一致。
   Tooltip 摘要取文本的 SHA-256 前 16 位。不能使用仅检查 table:visible
   的选择器：它还会选中隐藏面板中的内容。
4. 反例：先前把空协议当成空字符串排序，且为表分配持久化 ID，交互
   轨迹不一致。修复后序列化 DOM 相同，英文 JSON 双页仍差 746/230 个
   像素。对原版单独合并相邻文本节点可重现；只拆出 # 仍差 392/218。
   按原来的属性片段分别转义、保留文本边界才归零。不能从 HTML 相同
   推论实际排版相同。

## 不经过固定输出再测

[动态结果](live.csv) 独立于上面的视觉矩阵。H/V × BusyBox、
ip-full、ip-tiny × 原版/候选共 12 个新 ARM64 RAM 客体。Chromium
请求通过限于本客体的串行转接进本机 uhttpd；静态资源只从对应的根
和暂存目录读取。登录、重定向、会话、rpcd、network.interface dump、
六条 file.exec 和 /sbin/ip 均走实际路径。V 候选根还排除旧 LuCI JS、
ucode 解释器、ucode 插件和旧处理器；H 的 rpcd 仍有上游依赖。这一轮
没有替换 ip 输出。原版 H 登录前曾报 UCI 权限错误，未把登录前控制台
列作无差异指标。

* 默认原根用 BusyBox 的 routes。JSON 用
  [官方 25.12.6 base](https://downloads.openwrt.org/releases/25.12.6/packages/aarch64_cortex-a53/base/)
  的 packages.adb（SHA-256
  `39620834f5f15793fc4ebee8d1d47b99492558ada9fbfa34fa38cb6df7a45e1c`），
  ip-full 或 ip-tiny 各 6.18.0-r2，以及 libelf1 0.192-r1、libbpf1
  1.6.2-r1。单独的 APK 文件不能用原根密钥直接 verify，故不允许
  无信任安装。客体用原密钥 apk --no-network verify 校验 packages.adb，
  将该本地索引作为唯一仓库，按包名离线安装；禁止安装脚本。两个根
  都需在**客体内**把 /sbin/ip 从 BusyBox 链接切到对应的
  /usr/libexec/ip-full 或 ip-tiny，先实测 -4/-6 -j rule show。
  这是提供者对照，不测试系统安装脚本或 alternatives 自动选择。
* 登录后读取所有单元格，点击 IPv6，再 IPv4，分别点击当前页三表
  第一可排序列。每根三种实现的初始及排序后快照 12/12 全等；每快照
  六表。BusyBox 的两族路由为 2/1 行，两个 JSON 提供者为 8/3 行；
  两族邻居表都是空提示行。CSV 行数包含提示行，摘要为六表文字数组
  的 UTF-8 JSON（逗号后有空格，不转义非 ASCII）前 16 位 SHA-256。
  并非真实 Wi-Fi 邻居、ufpd 厂商识别或任意扩展规则的证据。

压缩口径沿用 0051 的整根定时戳
SquashFS（若只检出此分支：xz、262144 字节块、单线程、无 xattr、
all-root、mkfs-time=all-time=1、nopad）。保留上游未删的资源，
暂存 CGI 与 syslog-wrapper 硬链接同一 inode。仅覆盖五个文件，**不加
ip 软件包**；两次压缩各自哈希一致。上批→本批 H 5,482,994→5,495,858 B，
V 10,713,032→10,725,896 B，均增加 12,864 B。未测设备 CPU、内存、
网络、存储写入或首屏性能；没有速度结论。

撤回只丢弃一次性客体，重新使用原根。另经授权且具备恢复通道后在
实验同板，按实际提供者比较只读的路由、规则、邻居、接口映射与
账号权限，重载标签并在自然租约变化后复测；若未授权者可读、邻居
或路由误归属、接口变化后刷新仍错误或其他页面不可达，则拒绝替换。
不要在日用 WAN 注入配置或从本分支直接启动产品。
