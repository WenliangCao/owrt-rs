# 0078. 值守式升级：构建与安装分属两条权限边界

**状态：默认关闭的隔离候选，未接管升级。** 承接 [配置](0077-luci-attended-config.md)
和[本地升级](0076-luci-flash.md)。[可复核记录](../reviews/luci-attended-overview/README.md)。

## 为什么不把 ASU 客户端搬到路由器里

原入口把浏览器当成构建服务的客户端。路由器给出本机版本、配置和包清单，
**没有**替用户访问任意 URL 的职责。新增一个转发 RPC 会改变请求来自哪台
机器、用谁的网络与凭据、谁持有固件，也会把一份大文件搬过两次。

1. [CGI](../../components/luci/src/system/attended.rs)从本次会话读 system.board、
   rpc-sys.packagelist、EFI 状态和 UCI。保留首个 server/client 的读法，
   owut.rootfs_size 仍按段名读。把本地展示信息与给构建端的字段分开。
   不把整份 UCI 或 rpcd 会话放进外发请求。
2. [浏览器状态机](../../components/luci/browser/src/attended.rs)区分关闭、
   等待、选择、可安装、诊断、通知。只有“搜索”向提供方查版本；“请求”
   才提交构建。版本选择和按 revision 串联的包变更是[纯计算](../../components/luci/browser/src/attended/model.rs)。
   沿用[动态列表](../../components/luci/browser/src/system/widgets.rs)，
   包括最后一项未敲回车的输入。生成的 JS 只有 Wasm 绑定，不调用原应用或表单引擎。
3. [构建](../../components/luci/browser/src/attended/build.rs)每个提供方一次 POST；
   202 之后只按有效回执 GET。镜像站最多并行三个；离开本轮后忽略晚回包，
   不保证撤销已经发给对方的工作。仅在双方有可比较的 unsigned SHA-256
   且相等时显示一致。镜像站的结果不能替换主站选择的文件。
4. [传输](../../components/luci/browser/src/attended/transport.rs)只允许不同源
   的 HTTPS 服务，链接允许基路径，不含账号、片段或查询参数；不携带 Cookie、
   Referer，不跟随重定向。元数据和映像分别按解码后字节计，前者限 4 MiB，
   后者限进入页面时的临时分区可用量。响应流不在 Wasm 里拼接整份固件；
   浏览器仍要持有下载内容。API/文件超时分别为 30/300 秒。
5. [安装](../../components/luci/browser/src/attended/install.rs)另需明确点击，
   固定同源入口。复用本地上传协议：A、32 字节令牌、64 位十六进制摘要、
   固件内容。[接收端](../../components/luci/src/flash/upload.rs)检查当前权限、
   空间并流式计算摘要，校验错误在发布临时文件前返回。成功后复用当前会话
   的一次性票据，以及确认时对文件身份、内容、平台策略、备份和试运行的复核。
   只有 keep 变化，不提供强制或跳过检查。在本地提交后只探测原站。

## 有意收窄、尚未替代的职责

- 不兼容 HTTP、依赖重定向或凭据的自建站。非法 ticket、目录、错误 target、
  不匹配的文件系统或镜像类型、异常阶段、非十六进制摘要均不能开启安装。
  校验供应方自己给的摘要不等于验证发布者签名或证明镜像可信。
- 原页面对某些只读会话也显示可安装。本页无相应权限时提前禁用。原链
  经 cgi-upload 和 rpc-sys.upgrade_start；候选最终走本地升级策略与受限
  file.exec，不按延迟路径名交接。只获 ASU 角色不等于获本地升级权限。
  失败提示、限额、并发时序、重连和权限不足路径不是无差别复刻。
- 依赖账本：本页不再需要原 overview.js、LuCI ucode 控制器、浏览器直调
  ubus 或旧上传入口；保留菜单、ACL、翻译、Bootstrap、rpcd、配置和原平台
  验证/升级程序。rpc-sys.packagelist 的原实现仍是依赖。状态首页通知、
  默认脚本、owut 与其他调用方尚未迁移，不能据此从系统删除包。
- 不更改镜像、默认路由或安装选择器。交付或撤回时 CGI 和 Wasm/绑定需成套，
  不在仍有已提交的升级操作时替换入口。真实提供方、签名、刷写及硬件可靠性另验。
