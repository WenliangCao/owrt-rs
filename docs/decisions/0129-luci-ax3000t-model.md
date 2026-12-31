# 0129. 概览显示可旋转的 AX3000T

> 部分有效：型号识别、网口映射和实拍来源仍有效。CSS 3D 已由 [0134](0134-luci-console-views.md) 的 WebGL2 模型取代。尺寸依据和前灯状态见 [0135](0135-luci-ax3000t-console.md)。

实验分支只使用已获授权的 system.board 和网口快照。板名优先，缺少板名时仅接受明确的型号。其他型号保留通用图。机身网口按 OpenWrt 25.12 的 wan、lan2、lan3、lan4 映射，不以 RPC 返回顺序或网络区名称猜测。缺失 carrier 为未知。网口下的标记是链路可视化，前面指示灯不模拟运行状态。

- [小米规格](https://www.mi.com/global/product/xiaomi-router-ax3000t/specs/)给出 225 × 172 × 208.8 mm。[手册](https://i05.appmifile.com/User-Guide-Upload-mi.com/Instruction-manual/55404-Xiaomi-Router-AX3000T-UserGuide-EU.pdf)和[外观说明](https://www.mi.com/global/support/faq/details/KA-235685/)用于核对天线、指示灯及按键。
- [快科技外观实拍](https://news.mydrivers.com/1/932/932557_all.htm)与[硬是要学实拍](https://www.soft4fun.net/product-test-report/xiaomi-ax3000t-review.htm)用于估算面板、底壳斜度、铰链和开孔。背面照片中面板高宽比约 76/434，推算约 39 mm。报道所述 51 mm 未能确认为不含折叠天线的机身高度。未取得 [FCC 7221161](https://fccid.io/2AIMRRD23/External-Photos/External-Photos-7221161) 原图，不作测量依据。
- [设备树](https://github.com/openwrt/openwrt/blob/openwrt-25.12/target/linux/mediatek/dts/mt7981b-xiaomi-mi-router-common.dtsi)定义端口编号。背面从左到右的实物对应关系仍需逐口插拔核实。

CSS 3D 用毫米比例构形，无外部模型和贴图。按概览路由加载样式，使用原有 Rust WASM 处理指针和方向键，静止无动画循环。Home 复位，纵向手势交给浏览器。减少动态效果时关闭过渡。无脚本或 CSS 时使用内联 SVG。回归见两端 chassis 单测。隔离客机临时设置测试板名，手机和桌面核对四个视角、主题、拖动、键盘、缺测与滚动。轮询恢复焦点时禁止滚动，防止把用户拉回页首。未测试实体触屏。
