# Linux 通用网络栈和 Rust 硬件驱动的交界

这些不是 11 个独立的“性能优化”。从 6.12.112、6.12.122 正式归档取字节，按实际两次 OpenWrt 补丁顺序重放其中改到这些路径的各 hunk。新侧 11/11 与完整打过 .7 generic 和 MediaTek 补丁的树逐字节相同。[11 个路径的两端 SHA](network-core-paths.tsv)。核心判断如下：

* **普通 VLAN 标记不应把同一 VID 变成另一条查表身份。** 对两个实际发行源码的 `nf_flow_tuple_encap`，旧版把整个 16 位 TCI 当成 id；新版硬件元数据取 12 位 VID，线内标签也只保留 VID，PPPoE 会话标识则保持完整。Linux 的后续 flow dissector 分开传递 VID/TPID（VID mask 0x0fff），PPE 的 C 适配只读 `key->vlan_id`，再进入 Rust 的桥查找/动作。应保留 .7 生产者的规范化，**不把所有发出的 VLAN TCI 都抹掉优先级位**，也不让 Rust 再按一套规则解释原始包。
* [正常标记差分](vlan-lookup.py)：编译并调用两份经 SHA 验证的上述原始 C 函数，仅用最少字段的宿主结构提供合法输入。4,094 个普通 VID × 8 个 PCP × 2 个 DEI × 4 种表示（硬件元数据、线内 802.1Q、双标记、VLAN + PPPoE）= **262,016 项**。全部输出逐字段满足预期；12,282 项新旧相同、249,734 项改变，双标记各自保留自己的 VID，PPPoE 标识保持不变。这是查表键对照，未发送数据，没有测量排队优先级、上板转发或网速。另一份[匹配 .7 内核上的普通 C/Rust PPE 规则检查](https://github.com/WenliangCao/owrt-rs/actions/runs/50822438476)检验 192 条路由/桥规则；两类实验不是一套端到端真机测量。
* **谁管理 conntrack 超时，谁负责硬件槽。** `nf_flow_table_core.c` 在安装时用一天的连接跟踪期限，并由 GC 在剩余不足阈值时按协议/状态续期。它先取得活引用，复核 confirmed / offload，再用比较交换避免覆盖较新的正常数据面更新；已过期的不复活。TCP 已建立与关闭中的状态并不享有相同续期。拆除只在第一次进入时修订 CT；核心不再在工作项持有流时回收。`nf_flow_table_offload.c` 的销毁标志和最后清除 pending 的发布次序配套，`nf_flow_table.h` 也移动了内部标志位。项目的 PPE/WED **生产代码没有硬编码这些位或自行拥有 CT 超时**，接收的是 flow-rule 的增加、统计、删除回调；保留整套发布内核/模块，不把一天的 CT 期限写进 Rust 硬件槽计时。真实长时间 NAT、队列调度与重复重连仍需独立验收。普通 .7 PPE 重放不等于穷举 GC/worker 交错。
* **同一芯片的有线、无线 RX 并非都从同一个分片接口分配。** 新 `page_pool_alloc_frag_netmem` 用 DMA 缓存对齐与 skb 共享尾部结构对齐的较大值推进分片。这里的 FE 页池路径通过 `packaging/kernel/fe/dma.h` 的 `page_pool_alloc_pages` 取整页；已打项目补丁的 mt76 WED 路径通过 `mt76_get_page_pool_buf` 得到分片和实际偏移，再用页 DMA 地址加该偏移。保留内核做分配并消费其返回值，而不是自算“第二个分片固定偏移”或普遍扩大 RX 槽。内核修订并不证明 MT7981 的实际占用或吞吐改变。
* **GRO（接收合并）仍是停止重复实现的边界。** 新 `net/core/gro.c` 的候选匹配显式比较 skb 的协议；仅在需要的头部已可线性读取时保留该 skb 供合并，并避免无法按 GSO 段长拆分的 frag-list 聚合。`gro_cells` 对带关联 socket 的 skb 选正常接收路径。FE 的 `rx.c::fe_os_rx_deliver` 已先调用 `eth_type_trans` 设置协议，再调用标准 `napi_gro_receive`；不在 Rust 复制 GRO 分类、所有权或合并机制。合并失败可正常递交，不能仅按“合并更多”推断更快。

`vlan-lookup.py OLD_PATCHED_KERNEL NEW_PATCHED_KERNEL` 可重新做 262,016 次字段对照。真实物理网口、片上内存、硬件卸载命中和电源行为没有被这些实验覆盖。
