# 0079. 状态首页的升级偏好不属于轮询快照

**默认关闭的隔离候选。** 接 [值守式升级](0078-luci-attended-overview.md)、
[状态页](0052-luci-status.md)。[原版差分和验证边界](../reviews/luci-upgrade-notice/README.md)。

## 责任和触发顺序

H、V 的 status/index.js 动态装入 11_upgrades.js；每次快照都有 load 和
render，oneshot 只调用一次。它读的不是“构建服务自动搜索”，而是命名段
attendedsysupgrade.client.login_check_for_upgrades。若套用构建页的
get_first、版本比较、站点 URL 或 5 秒轮询，就会改错段、漏报更新或重复联网。

- [CGI 偏好](../../components/luci/src/overview/upgrades.rs)只在完整页面、
  不在 poll=1 输出一次性模板。缺包、读失败、命名段不符或关闭时不主动访问。
  未设置时只有可写会话得到询问；关闭对话框不作选择。启用时浏览器直接读取
  固定下载站的公开元数据，不发送包列表、板名、会话或来源页面。目标架构
  出现在第二个 URL，用户仍须知晓会发生网络请求。
- [浏览器](../../components/luci/browser/src/attended/notice.rs)与构建页共享有界
  HTTPS 传输，不共享版本算法。对三段数字版本逐项比较，rc 排在正式版之前；
  优先找 old stable、stable、release candidate 中首个比当前新的版本。
  只查这个版本的 profiles，匹配同名、supported_devices 或唯一 generic。
  不能用在旧通道未支持时私自换另一个通道。报告内容作为文本放入固定模板。
  点击关闭、60 秒到期或网络失败都不重试；本地状态轮询照常。
- 偏好与 DHCP 预留共用状态页的并发编辑门和会话变更审阅器。
  仅接受令牌加一个操作；偏好只允许未设置→开、未设置→关和已开→停。
  先检查菜单与实际 UCI 权限，在本地写锁内重读、写命名选项、回读并展示
  真实日志。不自动 commit、apply；一次不确定的写入不能重放。
  这是同一 CGI 的串行化，不保证和所有外部 UCI 写入者全局互斥。

## 差异和退出条件

- 无权写时不诱导选择；即使已有提醒也不允许该会话停止其他人的检查。
  与原版直接发起写请求不同。错位的旧对话框、混合操作和重复表单键被拒绝。
  仅支持上述数字版本、固定来源和 4 MiB 内的 JSON，不跟随重定向。
  到期删除、主动关闭的渐隐细节未做逐帧等价验证。
- 该入口不再装入 11_upgrades.js、uci.js 或 ucode 分发器。仍依赖本机
  UCI、rpcd ACL、Bootstrap 和翻译，启用时依赖下载服务。默认值脚本、
  平台更新器和真实网络可用性未被替代，不能从系统删除其依赖。
- 仍不切换默认系统。回退时整套撤回 CGI、Wasm 和绑定，检查会话变更后再恢复原站。
