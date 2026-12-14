# 0046：将根挂载与恢复出厂设置分成可验证的两次提交

状态：可选实现，默认关闭。适用于 AX3000T v0.4.1 对照和独立候选镜像。
**不是首启、刷写或部署许可。** 证据和未决项见[复核记录](../reviews/native-fstools/README.md)。

## 为什么不用原来的清理路径

1. 内核 [OverlayFS 文档](https://docs.kernel.org/filesystems/overlayfs.html#changes-to-underlying-filesystems)
   不保证正在使用 OverlayFS 时直接修改其上下层的行为。目标固件
   `factoryreset -y` 在已挂载时直接删除上层内容，再 remount；实测 C 经
   `/sbin/firstboot` 后正常文件已清，但隐藏目录内的测试文件在下一次启动后仍可读。
2. 旧的 `.fs_state` 为 1 既可能表示重置，也可能是首次启动尚未结束；
   仅凭它无法证明用户选择了清除数据。断电后自动删目录不安全。
3. “未识别”“打不开”“挂载失败”“空白”“已获准重置”是五件不同的事。
   因此不把 mount 失败翻译成 mkfs、UBI 卷截断、原始 MTD 写入或调用旧版重试。

## 选择

将四个入口装为同一独立、无 setuid、静态 ARM ELF。两个正式名字为同包硬链接，
`jffs2reset`、`jffs2mark` 仍指向 `factoryreset`。不向 procd/PID 1 加权限或生命周期；
原来的 preinit、按键、rpcd、升级脚本及 block 仍是调用方。复用 platform、rustix
及 `/sbin/kmodloader` 的入口，不再复制 UCI/fstab 解释器。共享 UCI ELF 单独计价：
它是两份同内容的独立 APK 载荷，不靠跨包链接维持早期启动。

* `mount_root [start [opts]]` 保持 PREINIT 或 `/tmp/.preinit` 门槛；`stop`
  要求 SHUTDOWN；未知命令拒绝。实际根由 mountinfo 的 dev_t 和 sysfs 决定，
  不把显示名 `/dev/root` 当身份。目标只接受同一 UBI 控制器的只读
  `rootfs` SquashFS 及健康、未被 ubiblock 占用、唯一匹配名称的动态数据卷。
  首次空卷仅在明确启动入口、默认 `rootfs_data`、几何一致、**全部**逻辑擦除块
  的映射查询成功且均未映射时，才让内核正常建立 UBIFS。识别后由内核验证
  超级块；不写自制文件系统。已映射但头部全 FF 不是空卷。
  自定义 fstools_overlay_name 可选择已有、经过核验的卷，但不能授权自动初始化或重置。
  只接受无歧义的启动参数、受限设备名和同盘分区；旧式宽松解析不作为兼容目标。
* 非本机的旧式 MTD 不把全 FF 前缀当授权，也不假设文件系统在第一个块已有内容。
  实验中有效的 8 MiB JFFS2 首个 cleanmarker 出现在 0x780000，前 60 个擦除块开头
  都是 FF。只在已确定的 MTD 后端有界查看块头，遇到首个非 FF 头，按
  [Linux 6.12.117 的检查](https://raw.githubusercontent.com/gregkh/linux/v6.12.117/fs/jffs2/scan.c)
  核对长度和头 CRC，读错或内容不明即拒绝。只验证前 8 B 的原始零起始 CRC，
  不引入 #38 针对大文件的逐命令四表、反推表；文件系统本身仍由内核验证。
* 在 `/tmp/overlay` 私有挂载下先验证并兑现有效的重置请求，再考虑可选的
  内层 `block extroot`，避免执行将被删除的上层程序。ROM 中的 helper 优先，
  但内部设备识别失败时不把不确定的卷交给能自行挂载它的 helper。
  helper 必须是受信、root 所有的常规文件，不能经目录链接跳转。
  只接受子进程成功且出现唯一实际挂载。保留直接根和外部上层两种契约；
  `LD_LIBRARY_PATH` 只随子进程传递。外部根不冒充内部卷，不写其状态或重置标志。
* 新上层以 `.fs_state -> 1` 开始，先放好唯一的 `sysupgrade.tgz`，再挂载
  `lowerdir=/,upperdir=/overlay/upper,workdir=/overlay/work`。移动 proc，
  提交 pivot，再恢复 dev、tmp、sys 与 overlay。失败仅在原根及各基本挂载 ID
  未变时允许临时 RAM；提交后不二次 pivot，不卸载活动上层。
  `done` 核对活动根、工作目录、挂载独占性和未决请求，先 syncfs 再将
  `.owrt-ready-next -> 2` 原子改名为 `.fs_state`，最后同步父目录。重复 ready 不重写。
  若为 RAM，拒绝冒充持久完成。修复后下次冷启动再取持久层，不把临时白化项、
  短期凭据或未验证的 RAM 内容复制到持久层。裸 JFFS2 实时切换不在该硬件契约内。
* `factoryreset` 仅接受小写确认 `y` 或 `-y`。交互确认沿用小写首字节，不再跨读其后的
  输入；显式 -y 不读 stdin，直接复用 CGI 已验证的 rustix 单次读取方式，避免仅为
  一个字节分配全局缓冲。`-k` 只保留真实升级归档，
  同名冲突、链接或错误所有者拒绝。无效选项、路径参数一律失败；不沿用旧 getopt
  报错后继续的行为。`jffs2mark` 按 basename 固定为**离线**请求，不接受 `-r`。
  挂载态和离线态均要求真实的已初始化内部上层与可核验 UUID，拒绝嵌套/别名、
  共享、只读、未确认或身份不明的挂载。禁止把用户参数解释为清除路径。
* Linux 没有跨重启的挂载 ID。已确认请求记录为卷顶层、root 所有、单链接的
  `.owrt-reset-v1 -> owrt-reset-v1:{discard-all|preserve-upgrade}:{文件系统}:{设备}:{UUID}`
  （loop 保存父设备及偏移，不绑定槽号）。同步父目录和文件系统，读回一致后才报成功。
  `-r` 随后同步、等待两秒并请求内核重启；不再在失败时死循环。重复相同请求幂等，
  不同策略拒绝覆盖。**未带 -r 的命令成功意味着已排程，当前会话仍可读取原数据。**
  原按键脚本会再 reboot，rpcd 调用 `jffs2reset -y -r`；人工 `firstboot` 必须重启。
  若写入后同步或读回失败，命令非零但请求可能已落盘，应停止操作并先检查。
* 活动上层本身能证明内核已支持 OverlayFS；离线确认、兑现请求及挂载空白
  UBI 创建首个 UBIFS 前必须另查 /proc/filesystems。无驱动时保留旧请求和原卷，
  不把无法进入新上层视作授权。驱动存在不保证后续挂载或 pivot 必定成功。
* 只有后续原根启动在独占、离线的内部数据卷上核对身份和精确的请求内容后，
  才能执行清除。先遍历检查界限、按需提升归档，再逐目录 fd 遍历，不跟随链接、
  不越过挂载边界，不使用 glob；再次遍历确认、同步删除后才移除请求并同步。
  中断后以仍在的授权重做，不以 `.fs_state` 或任意失败推导授权。没有覆盖写或
  安全擦除保证。已提交的重置不会因中间业务数据变化而自动撤销。

## 信任与恢复边界

这是单机、同一挂载命名空间、受信 preinit/根管理员下的协议。tmpfs 根 inode
的非阻塞 flock 只序列化这些 applet；不锁外部特权管理器、独立命名空间或外部
写盘器。挂载、sysfs 和 UUID 复核不能鉴别特权伪造或保留 UUID 的完整克隆。
启动路径假设 ROM、内核和获授权的 root 代码可信，不提供离线密码学认证。
遇到只读、空间不足、状态不一致、无 UUID 或不能证明独占，保留数据并拒绝，
而不是“努力清完”。

保留单独旧版救援镜像路径，不做失败即自动回退。**不得在重置未决、初始化未决或
升级归档尚未验证时混用两个版本。** 旧版不识别新请求，可能忽略它或按旧 pending
语义删除文件；之后重新选用原生版又可能继续执行。详见[镜像与恢复](../../packaging/fstools/README.md)。
