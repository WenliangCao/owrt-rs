# uhttpd：认证文件、重载与证书故障

[0058](../../decisions/0058-native-uhttpd.md) 的独立候选，不更改默认镜像。
**重载成功不等于授权已变化**。单独更新一个测试 httpauth 节的口令，
H、V 原入口返回 0 且仍接受旧值、拒绝新值；候选相反。重启后两边都
接受新值。这里使用合成身份、临时页面和新生成的客体密钥；不保存其内容。

## 输入与复核

[原根、通用 ARM64 内核与工具链](../native-init/README.md) 同前，基于
[0051](../native-steering/README.md)。`components/init/src` tree
`04fcc13be1d5b0baa80c87b06f290c994345014e`。本次 ARM64 ELF 790,648 B，
SHA-256 `4dca2cfe9a8782395c909f7b5cccb719daee0e1a938c84aaec994b8944865653`。
两根原入口见[哈希清单](../../../components/init/examples/originals.sha256)。
合规 CI 或指定构建机上复核：

```sh
m=components/init/Cargo.toml
sh tools/cargo.sh test --locked --manifest-path "$m"
sh tools/cargo.sh test --locked --bins --target aarch64-unknown-linux-musl --manifest-path "$m"
sh tools/cargo.sh build --locked --release --target aarch64-unknown-linux-musl --manifest-path "$m"
sh tools/cargo.sh run --locked --example stage --manifest-path "$m" -- "$ROM" "$ELF" "$NEW"
```

非发布 Linux CI：主机和 Filogic SDK/QEMU 各 18/18；另有 monitor 1/1、
fmt、Clippy -D warnings、选测规则 16/16。H、V 输出到新目录；逐一改动
V 的 uhttpd、rpcd、ntpd-hotplug 源内容，3/3 创建输出前拒绝。

## 可重放的服务对照

每次从 H 或 V 另起无 NIC/无磁盘的 RAM 客体。只起 lo、ubusd、
procd、ubus monitor；候选只覆盖 /usr/libexec/owrt-init 和
/etc/init.d/uhttpd。首次试验里客体 / 为 1777，两根候选均不启动；
H 的诊断为 `unsafe uhttpd TLS directory`。没有放宽检查。在**一次性客体**
所有后续实验两边先把 / 模式设为 0755；这不是修复设备的指令。

[逐项结果](probes.csv) 每根四组 87 行。每组用不同的新客体，不沿用
上一轮文件。真实 uhttpd、px5g、HTTP 请求、uclient-fetch HTTPS 请求；
使用 --no-check-certificate，核对返回正文，不是 PKI 验证。

1. **root**：一个禁用通配监听节和 main。后者 home=/www、realm 为
   两词、cgi_prefix=/cgi-bin、no_dirlists=1、script_timeout=60、
   network_timeout=10、ubus_prefix=/ubus；监听 127.0.0.1 的
   18080/18443，index_page=hello.txt，证书、密钥用 /etc/uhttpd.crt
   和 /etc/uhttpd.key，cert 节选 EC、测试 CN 和两词组织名，httpauth
   仅保护 /private.txt。检查 enabled，调用 S50uhttpd boot。初始公开
   页面 200，受保护页面未授权 401、初始授权 200；TLS 正文一致。
   仅改合成口令，uci commit uhttpd，/etc/init.d/uhttpd reload，
   两秒后用两次独立 HTTP/1.0 连接重测。原版 200/401，候选 401/200。
   stop 后增加显式空配置的第二实例（18082，别名、解释器、超时、
   请求上限、索引、错误页）、另一个带未知地址的禁用节，再 start，
   首实例新值均返回 200。生成的认证配置模式 0644→0600，密钥 0600，
   证书 0644。
2. **repeat**：新根重做，并在重载前后比较服务 PID、密钥和证书；
   只在 RAM 内比较字节。两根原 PID 未变，候选更换；证书和私钥四臂
   均未换。紧接着再做一次不改配置的 reload，四臂 PID 都不再变化，
   旧/新请求的结果也维持上述差别，HTTPS 页面均可读。两组与原根的
   对照区分了配置写盘、提交服务定义和实际访问效果。
3. **events**：候选在 procd 就绪后移开 /bin/sh、/sbin/uci、
   /usr/bin/ucode、/usr/bin/jshn、/etc/rc.common。常驻 PID 1 驱动
   仍在；不是整根无 Shell。start，HTTP/HTTPS，依次提交 service event：
   interface.other.up 等 2 s、interface.loopback.up 等 3 s、acme.renew
   等 2 s 再等 5 s、config.change(package=uhttpd) 等 3 s。四臂采样
   的 monitor 双向 set 行累计 2/2/4/4/6/8；只取一侧均 4 次 set。
   这是时间窗和请求核对，不能推断真实接口、ACME 或精确毫秒延迟。
4. **negative**：仅在该组替换客体 px5g 为受控失败源：仅写部分测试
   key、无 cert、退出 7；已有单边测试 key 时再做一次；清除该测试文件
   后同样不写 cert、退出 0。每次观察服务和文件再 stop。两根原版三次
   都返回 0、服务在运行，留下部分 key 且第二次覆盖了单边输入；不说明
   HTTPS 有效。候选三次均返回 1、未注册，第二次原值还在，其余无公开
   半成品。移走测试故障、恢复真实 px5g 后四臂 TLS 数据均通过。

[服务事件](service.csv) 比较单向 invoke 的 method 与有序 data，不比较
临时对象 ID。H、V 各 15 对 set/delete。每次 set 只从候选 instance1.file
抽出末项 /var/etc/uhttpd/httpd.main.conf，再比较全值，30/30 一致。
表中摘要是保持键顺序的紧凑 JSON data 的 SHA-256 前 16 位，仅供定位。
没有把认证值放到 argv 或观察消息。注意 stop/start 时第一实例的文件
观察和带独立 config 的第二实例不同。没有测试浏览器登录、多个并发
写入者、真实外部证书管理器或第二个链接建立时的掉电。

## 成本与撤回

全暂存目录叠加后按 0051 同口径压缩整根，每项两次哈希一致。H
5,081,398→5,392,070 B，V 10,311,416→10,621,972 B；相对 0051 分别
**+14,544 / +14,548 B**。并非单入口独立安装大小；未测真机性能。

丢弃独立客体，另用兼容的原始根复核。在另行授权且有恢复通道的实验板，
先比对原根目录模式、证书已有对和空目录两种启动，再只更换上述两个
入口，按 root/repeat 检查登录、事件、ACME 后证书身份及错误恢复；
口令未生效、覆盖旧私钥或重启后不可访问均拒收。两次链接不是跨文件
掉电事务，半对需独立恢复；未做设备操作。
