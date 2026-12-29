# 0128. LuCI 网桥静态 VLAN 的内核成员关系

LuCI 设备编辑器通过 UCI 暂存并在审核应用后触发 network reload。原候选跳过了
bridge-vlan，导致页面已保存而端口仍在默认 VLAN。实验分支按 VID 顺序应用本机、
带标签、不带标签和主 VLAN。显式 vlan_filtering 优先。迟到的成员在加入时同步。

与原版的宽松解析有意不同，重复 VID、同端口多个显式主 VLAN、越界和非法成员会
拒绝重载。首次启动跳过有问题网桥的静态端口，保留无关网桥。只撤下默认 VID 1
和此前管理的成员。内核错误返回重载失败，操作不保证跨端口原子性。不支持动态
VLAN 范围和创建三层 VLAN 子设备，不改变发布预检。实机 DSA 转发隔离仍待台架核验。

回归见 tools/netifd_config_diff.sh 和 config、bridge_vlan 单测。两个 6.12.112 客机
对 br-audit 和 dummy0 的 bridge -j vlan show、vlan_filtering 和 ubus bridge-vlans
逐步对照，覆盖 76:t/79:u*、主 VLAN 调换、本机切换、删除一行及恢复默认 VID 1。
