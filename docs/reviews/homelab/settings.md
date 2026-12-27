# 网关设置与导航验收

[目录清单](settings.json) 将 24 个截图状态名映射到真实路径。另有一个目录状态。
适用环境为 aarch64 OpenWrt 隔离客机，原版和实验版均带 asu-config 与 wireless-offline。
本记录仅验证导航、选中项和表单返回，不为各页写操作背书。

## ui30 复测步骤

1. 在 Codex 内置浏览器用 1440×900、390×844 两个视口打开 HomeLab 演示站和客机，
   设备像素比 2，按 CSS 像素导出。分别设浅色和深色。目录回到顶部，保留安全警告。
   演示站实访 WAN、LAN、DNS、防火墙、端口转发、对外暴露、定时任务、系统、VPN 和
   SQM。客机没有后两项，不能映射成可用服务。WAN 与 LAN 接口由同一页管理，原
   DHCP 页面另列。安全策略、状态和系统管理仍有独立入口。
2. 桌面从设置侧栏点开每条路径，手机先按返回再点。等待页面控件和淡入稳定，软件包和
   nftables 要等载入提示消失。记录页面路径、选中链接、栏位视口坐标和隐藏面板总高度。
   侧栏搜索 DNS 在该客机只返回自定义 DNS。无匹配时显示空状态，清空可恢复，方向键
   选取 WAN。手机改动主机名但不提交，进入目录又回到当前页，编辑值仍在。打开搜索
   再关闭，焦点回到搜索。切换接口、设备和全局网络选项后，未选面板高度之和从 60px
   降至 0。网络标题与右侧工具之间有 6px 间隙。仓库公钥选项右端从 470px 移入
   374px 的边界以内，实测约 371px。首组标题 y=76px，首行高 57px，组距 20px。
3. 每张图旁存同名 JSON，按 visual.py 的布局字段填写。navigation.current 是选中项
   href。back、title、tools、side、selected、strip 和 active 是 getBoundingClientRect
   的左上右下坐标，分别表示返回、标题、工具栏、菜单滚动容器、选中行、路由选项栏及
   当前项。不可见时为 null。truncated 记录标题的 scroll 尺寸是否超出 client 尺寸
   1px 以上，inactiveHeight 累加未选中的 section 面板高度。路由页面必须提供这些测量。

使用忽略目录内的原始输入复查。最后一个命令有差异时返回 1。

```sh
p=private/homelab
v=tools/luci-homelab/visual.py
python3 -B "$v" audit "$p/shots" --prefix ui30 --manifest docs/reviews/homelab/settings.json --out "$p/diffs/ui30/audit"
python3 -B "$v" batch "$p/shots" "$p/shots" --mapping "$p/diffs/ui30/mapping.json" --require-state --out "$p/diffs/ui30/recheck"
```

100 张主截图均通过布局审计。与 live27 和手机回到顶部的 live28 对照，目录、7 个子页、
桌面 3 个过滤状态与手机搜索共 40 组未遮罩整屏差分，全部非零。除原菜单项数量、
未设密码警告、实时数据和演示标记等内容差别，搜索面板、表单布局、图标和操作区仍
有明显差距。加载帧和没有同类参考页的额外控件不计为像素通过。截图与诊断仅留本地。

oracle 上 232 个 CGI、84 个浏览器逻辑、3 个打包测试通过，另有 1 个 CGI 导出测试
默认忽略。42 条路径与 d56e61794 相比无新增合同失败，其中 37 条返回 200，5 条受
依赖或硬件限制。只读、父节点隐藏、缺插件和额外插件用 Rust 菜单测试验证。未在
实机更改配置或验证物理无线能力。
