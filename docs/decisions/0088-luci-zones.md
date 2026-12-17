# 0088：防火墙区域作为有向关系编辑，而不是多组独立表格

## 问题

`zone` 的名称是其他节的引用，UCI 节名却是编辑、删除和排序的身份。一个新网络
可能还不存在于 network 包。混淆名字、节身份和显示位置，既会改错行，也会在
已有 network 节上覆盖数据。另一个容易忽视的契约：页面的默认策略、已保存的
默认策略和未提交的表格草稿是三个不同的值。

## 决策

[区域快照和编辑计划](../../components/luci/src/system/fw/zones.rs) 从会话可见的 UCI 行、
网络和能力生成表格与弹窗。读集版本包含 defaults、zone、forwarding、rule、redirect、
可选网络名和卸载能力。设备、助手等动态项重新读，助手选择按提交时的名单检查。
版本不是授权：服务端独立校验会话、写权限、动作、完整字段、类型、唯一名称、
转发两端、重排锚点和依赖项。默认策略与卸载模式为枚举，不把未选状态直接当作
UCI 值。日志的 filter/mangle 按位合并；旧 syn_flood 与新 synflood_protect
共用显示语义，只在写入时归一。

先计算变化再调用 rpcd。改名和删除仅追踪原版已识别的 rule、redirect、forwarding
的 src/dest。双向转发是两条有向边；增删单边不改动另一边，也不清空其他节的扩展。
原版不追踪 nat、reflection_zone 和任意字符串，不能顺手改写。若引入不存在的
网络，先用 [日志准备](../../components/luci/src/system/rows.rs) 检查 firewall 所需方法，
另验 network 写入与 uci.add，再读取 network 并拒绝任何已占用同名节。
只允许创建具名 interface，proto 固定 none。已有网络引用不索取该写权限。
rpcd 没有跨包原子提交，首个 RPC 之后失败仍可能留下部分暂存改动；不自动重发，
也不撤销其他页面的变更。

[浏览器弹窗](../../components/luci/browser/src/system/dialog.rs) 区分表格保存和单行保存。
同一次响应返回新读回的表格和变更摘要，保留页面初始默认值、表格事件与同一编辑器。
模板重建不依赖临时浏览器存储。错误浮层及列表输入的按键顺序用原版交互判断。

## 依赖和验证

该页不再加载 zones.js 或原版表单、网络、firewall.js 运行逻辑。保留共用主题、
翻译、自动生成的 Wasm 绑定、ubus、rpcd、UCI 与外部网络服务；不接管 fw4
规则生成和下发。只在隔离环境验证，不改镜像默认入口。见
[复核记录及反例](../reviews/luci-zones/README.md)。
