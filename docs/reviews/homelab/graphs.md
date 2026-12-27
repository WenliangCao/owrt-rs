# 实时监控实验记录

[行为决定 0113](../../decisions/0113-luci-graph-presentation.md) · [页面账本](ledger.json)

## 验证范围

* oracle 上运行两个 crate 的 fmt、测试和锁定发布构建。230 个 CGI 测试、81 个
  浏览器逻辑测试、3 个暂存测试通过。另一个写出 HTML 的忽略测试单独执行通过。
  ui11 使用 [asu-config 与 wireless-offline](profiles.md) 启动隔离 QEMU，基线和候选
  均可访问 37/42 页，45 个可见菜单动作，未发现丢失的旧控件。其后在图表实验中调整
  页签宽度、恢复位置、缺少 SSID 的标题、可见面板和短历史绘制，不能外推到实机。
* Codex 内置浏览器，桌面 1440×900、手机 390×844，DPR 2，JPEG 每 CSS 像素 1 像素。
  使用显式视口截图范围，尺寸以解码结果为准。lab13 中 1393px 宽的导出已排除，
  lab14 重拍。下表是与 HomeLab 在线演示的未遮罩全屏差异像素。候选用英文固定输入，
  演示用中文动态数据。菜单、字体、模板内容和数据不同，不能换算成静态组件匹配率。

| 页面和参考 | 桌面浅 | 桌面深 | 手机浅 | 手机深 |
|---|---:|---:|---:|---:|
| 负载与概览 | 443752 | 570707 | 238989 | 252059 |
| 带宽与端口趋势 | 451587 | 599141 | 247765 | 262133 |
| 无线与射频 | 347496 | 511836 | 198337 | 228530 |
| 连接与实时连接 | 394420 | 519373 | 205608 | 227208 |

16 组严格差分均失败，未检测到超宽、数值裁切或控制台错误。保留 LuCI 的独立
负载页、协议计数图、接口名、二进制速率、DNS 操作和授权页签。未提供参考的
六口机箱、2.5G 速率、代理策略或断开连接控制。参考无线频谱和接口历史口径不同。
这批没有测量实际触屏手势、后台文档切换、无线硬件、物理吞吐和功耗。

## 可复核的状态

1. ui11 真实客机上切换负载、带宽、无线与连接。没有无线接口时不显示图表或刷新按钮。
   桌面已去重，手机页签可点击区域为 84×32 CSS px。空表文字与表头不再重叠。
   对 eth0 按 End、左箭头。桌面最大索引 64 到 85，手机 58 到 81，手机下界 0 到 11，
   两端索引分别保持 63、57，焦点和上下行读数不变。检查悬停、暂停及恢复，密码警告保留。
2. lab11 至 lab14 用下方公开输入。普通连接表 6 行，输入 UDP 后下一拍 2 行。启用解析
   先显示等待，再出现已知名称和服务，关闭后回到数值地址。单独列表失败时仍能读图，
   通信错误时保留上一幅图并显示错误。改回正常后恢复 6 行。加载中暂停，延迟响应
   不能使带宽选择器出现，恢复后出现一个可访问的选择器。
3. 逐一选择 br-lan、lan2、lan10、普通无线和 mesh，确认乱序响应没有交换计数。
   切换无线面板，检查信号、噪声和 PHY 速率。长 SSID 页签内容和点击面均为 156.97px。
   未选中面板不参与焦点导航。重新载入第五个带宽接口后，手机选中项左右边界为
   277.77 和 373.85，位于 16 到 374 的标签栏内。one 只含基线，不显示速率，
   zero 显示 0 bit/s。检查 full 窗口与短序列左侧留白。

## 复现

在 oracle 独立工作树使用已有的 [客机和暂存目录](profiles.md)。build_dir/candidate
为已暂存的镜像覆盖层，build_dir/guest/rom-v041 为公开根文件系统。图表实验将
Cargo 测试生成的真实页面与暂存的 CSS、WASM、绑定一并加载，只对本机环回提供
公开的确定性 RPC 响应。这个实验不能证明会话授权、CGI 延迟或真实硬件行为。

~~~sh
set -eu
mkdir -p build_dir/cases
cargo -V | grep -F huacnlee/cargo
LUCI_GRAPH_LAB="$PWD/build_dir/cases" cargo test --locked --manifest-path components/luci/Cargo.toml \
  --bin luci-rs graph::tests::export_browser_cases -- --ignored --exact
python3 -B tools/luci-homelab/graph_lab.py --work build_dir
~~~

通过回环端口 18089 打开实验首页。在 build_dir/graph-mode 写入 normal、full、one、
zero、empty、list-error、error 或 slow。检查不同初始历史时重载清空窗口。
本机 private/homelab 保存截图与报告，不入库。重算差分时返回 1 表示有差异，2 表示输入无效。

~~~sh
p=private/homelab
"$p/venv/bin/python" -B tools/luci-homelab/visual.py batch "$p/shots" "$p/shots" \
  --mapping "$p/diffs/lab14/mapping.json" --require-state --out "$p/diffs/lab14-repeat"
~~~
