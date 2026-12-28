# 0122. 实验界面的手机控制台与主导航

沿用[设置目录](0117-luci-settings-directory.md)和[授权搜索](0119-luci-search.md)。
控制台只重排当前账号可见的快捷入口。卡片副标题标识实际入口或模块，不显示无法从
本页取得的速率、设备数和温度。退出仅在原菜单允许时提供，不列入搜索和最近记录。

* 控制台和搜索各用一个原生对话框。取消搜索回到调用它的控件。选择同页目录或
  有效的租约行时关闭两层，焦点交给目标。当前设置页从目录返回时聚焦正文，
  保留原表单。换页、提交和退出仍走原来的 LuCI 路径。
* 视口宽度至多 767 个 CSS 像素时，按 HomeLab OS 的连续滚动位置处理底栏。
  距顶小于 40 像素或单次向上超过 14 像素时展开，其他位置向下超过 18 像素
  时收起。收起后只提供展开按钮，首次点击不导航。编辑文字时隐藏底栏。

回归见[浏览器记录](../reviews/homelab/console.md)、
console_uses_only_authorized_shortcuts_and_keeps_logout_out_of_search 和
keeps_navigation_open_at_the_top_and_ignores_small_scrolls。未增加接口或存储项。
