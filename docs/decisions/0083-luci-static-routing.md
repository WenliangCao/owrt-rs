# 0083. 静态路由和策略规则是同一份有序配置，不是四份独立表格

**仅隔离候选**，接续 [0082](0082-luci-diagnostics.md)。[验收记录](../reviews/luci-static-routing/README.md)。

## 入口与边界

admin/network/routes 编辑当前 rpcd 会话中的 network；不要与只读的
admin/status/routes 混淆。[Rust CGI](../../components/luci/src/system/routing.rs)
解析配置一次，按 UCI 索引展示 route、route6、rule、rule6 四张表。
netifd 与 luci-rpc 仅补充选择器和设备状态，配置中已存在但未启动的接口仍可选。
这个选择器允许 loopback，不改变其他页面的默认过滤。别名来自会话获准读取的
/etc/iproute2/rt_tables，只有恰好两列且编号为正数的行进入列表；未匹配时
仍可输入自定义值。浏览器不再加载 LuCI 的 network、form、uci 和 widgets 模块。

[Wasm](../../components/luci/browser/src/system/routing.rs) 负责选项卡、校验、输入
和交互，不能指定包名、任意列、全包顺序或执行命令。编辑基线包括整个包的
分区名、类型、顺序及四类对象的内容，但不包括其他分区的选项。只交付表单所需
的列和 SHA-256 摘要，不返回整个 network。摘要是陈旧检测，不是认证或跨进程锁。
请求需要登录、可写路由、POST、会话令牌、严格字段数、无重复键、network 写入权，
以及计划真正需要的每一种 UCI 方法权限。

## 在原版客机中分开的三个行为

1. 表格中的 Disable 勾选和弹窗不是同一个保存范围。先改行勾选，再编辑该行
   Metric 并保存：原版只提交弹窗字段，勾选不进入 journal。验证失败时保留弹窗、
   当前输入与原地提示，不能用独立错误对话框取代它。
2. Clone 读取勾选前的已存行，复制未知选项但不复制分区元数据，原行随后才写入
   新的 Disable。本例没有同步删除选项，匿名副本紧跟源行。
   同次删除选项时例外见 [0084](0084-luci-ipsets.md)。共享 Journal 向 rpcd
   要到真实 ID 后再组装顺序；移动只能以同类型的行作为锚点，不能丢掉不可见分区。
3. 单独保存 Metric 不得把 target 和 netmask 改写成 CIDR。只有显示值改变才删除
   netmask 并写入新 target。IPv4/IPv6 的主机前缀、网关、源地址、端口区间
   和前缀抑制由 CGI 与 Wasm 使用[同一校验](../../components/luci/src/system/check/routing.rs)。

## 明确差异与余留

拒绝跨族目标、伪造接口、未知的新动作、控制字符、重复或额外字段、非整数协议号和
非整数抑制长度。原 JS 的 range 与数值转换能放过小数；不把这些值交给 netifd。
旧的未知动作或暂不可见接口可在无关编辑中原样保留。候选 GET/POST 以外的普通表单
方法返回 405。没有为了兼容而为请求提供可选的脚本或任意 ubus 转发。

保存只写当前会话，Save & Apply 继续使用已有审查、确认和回滚流程。先校验完整计划，
再改会话；中途 RPC 失败可能留下部分暂存，不承诺原子事务，不自动 apply。
用户态变化与内核路由、实际转发和连通性是不同的证据，本次没有执行后者。
展示使用原站 Bootstrap、图标和翻译，仍保留未迁移页面的资源及生成的 Wasm 绑定。
本变更不宣称整站或整个系统已去除 JS、Lua、ucode，也不改默认镜像。
