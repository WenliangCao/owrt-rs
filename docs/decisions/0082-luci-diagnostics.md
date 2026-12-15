# 0082. LuCI 网络诊断复用执行权限，不重复装载整个网络模型

**仅隔离候选。** 基于 [0081](0081-luci-software.md)。
[测试与边界](../reviews/luci-diagnostics/README.md)。

## 一次操作，两个权限条件

H 和 V 的 admin/network/diagnostics 要求 luci-mod-network-diagnostics。
它准许文件执行，但不授予 cgi-io.exec。这不是冗余检查：只读账号可以
看到诊断页，仍不能执行；另外授予 luci-mod-network-config 的读权限时，
不需要后者的写权限即可执行。是否展示与是否执行不得合成一个布尔值。

[CGI](../../components/luci/src/diagnostics.rs) 读取当前会话的 luci.diag，
没有配置时使用 openwrt.org，IPv6 依原版的 file.stat 结果展示。原 JS 的
两个 stat 用 || 连接，但第一个返回 Promise，第二个从不调用。仅在 /usr/bin
保留对应文件时仍是单按钮，本批有独立对照。原版在两个目标镜像上没有
rpctimeout，IPv4 路由跟踪采用其缺省上限 20。

请求必须经当前路由、会话和 POST 令牌检查。只允许五个确定操作和一个目标，
[同进程交接](../../components/luci/src/direct.rs) 给 cgi-exec 复核 ACL，
返回 stdout 和 stderr。不给浏览器会话号，不接受命令字符串、选项或路径。
收窄为单个 ASCII 主机名、IPv4 或 IPv6，可有界面作用域；不接受原始国际域名、
空白、前置选项或网络范围。不放开异常输入来复刻原命令行的全部解释行为。

## 不增加请求队列

[浏览器](../../components/luci/browser/src/diagnostics.rs) 以 XHR 进度回显
已解码文本，不解释为 HTML。一条请求占用唯一输出框，全部操作禁用，
只有触发者显示等待；完成或请求失败都解锁，不自动重试。族切换、菜单开合
和真正执行是[三个事件](../../components/luci/browser/src/changes.rs)，
复用 Apply 的已有控件，不让菜单选择产生写操作。

H/V 都没有 arp-scan。原版即便不显示其按钮，也会为它装载 network.getDevices
及无线、协议和主机信息。此页不再请求这些数据或装载 diagnostics.js、
network.js、fs.js。保留设备自带工具、cgi-io、rpcd、UCI、样式与翻译；
其他页面仍在使用原资源，不从镜像移除。增装第三方扫描工具后的扩展界面
不在这次交付内，不声称支持。撤回时排空在途请求，整组撤回候选 ELF、
生成绑定和 Wasm，恢复原页面；无需恢复配置或权限更改。
