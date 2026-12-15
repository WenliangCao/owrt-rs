# 0080. LuCI 软件包命令入口不再通过 Shell 和 jshn

**仅隔离候选。** 在 [0079](0079-luci-upgrade-notice.md) 的 CGI 上增加独立的
硬链接入口。见[实测与限制](../reviews/luci-package-call/README.md)。

## 保留授权和返回语义，消掉共享输出

- H、V 中 view/package-manager.js:220、231 通过 fs.exec_direct 调
  /cgi-bin/cgi-exec，rpcd 先查 cgi-io 的 exec，再查完整文件命令。
  luci-app-package-manager.json 分开列举两个只读查询和带参数的修改命令。
  不改 ACL、不把软件包操作暴露为普通 CGI 字段、不在 CGI 中直接运行 apk。
  [分发](../../components/luci/src/main.rs)仅认绝对 argv[0]，与日志入口
  一样使用一份 ELF、独立进程。必须以硬链接或等同的可执行文件整组切换。
- [请求](../../components/luci/src/packages.rs)只认两个查询、四个变更动词。
  直接 exec apk query，保持星号和参数边界，不再在路由器内解析一遍包索引。
  修改选项保留原顺序；apk 映射 add、del、-r，自动去除依赖不另传开关。
  兼容原页面忽略未知的前置选项，但包名开始后不再接受开关。
  [旧索引](../../components/luci/src/packages/legacy.rs)在没有 apk 时读取
  opkg status 或末项绝对列表目录，跳过签名和符号链接，保留 gzip 解码。
  不解析任意 opkg 方言，不保证超出系统参数上限的目录能一次送给 gzip。
- [执行](../../components/luci/src/packages/transaction.rs)的锁对象属于路径
  /tmp/ipkg.lock 的同一 inode。新建模式 0600，要求普通文件、root 所有、
  单链接、无组或其他人写权限，不跟随最后一跳链接；阻塞等待后再次核对 inode。
  **不删除锁文件**，存在不表示正被使用。锁描述符有意交给实际管理器，
  父进程退出时仍串行。该设计不约束命令行直接运行的包管理器、不支持旧脚本
  同时删除锁；切换前应确认没有在途命令。继承者若长期不退出也会延迟下一次请求。
- stdout、stderr 各自使用匿名临时文件，避免两个管道的读写互等及
  /tmp/ipkg.out、/tmp/ipkg.err 的覆盖和外部路径替换。命令退出后不等浏览器
  读完就释放本进程的锁。输出去末尾 LF、空字段省略，命令失败保留 code，
  成功封装 JSON 则入口返回 0。pkmcmd 只供显示，不可用它重新执行命令。
  发生锁错误回报 255，不重试结果未知的命令。

## 限制和回退

修改回复每流读取最多 1 MiB 正文，超出时加截断提示；不可解码字节替换为
U+FFFD。这不是临时卷写入限额，命令仍可能耗尽可用空间。匿名文件要求
/tmp 支持 O_TMPFILE，不支持时失败关闭，不向可猜测的命名文件降级。
信号状态按 128+信号编号，除 TERM、KILL 外的文字不保证与 ash 相同。

该入口不再需要 sh、jshn、flock 命令、cat、sed、find、xargs 或删临时文件
的 rm。保留 apk 或 opkg、包脚本、旧索引 gzip、cgi-io、rpcd 权限边界。
本次没有接管软件页面，也没有从镜像删除这些工具或其他调用者。回退时停止
接纳新请求，待现有包进程结束后整组撤回候选，恢复原脚本、原 CGI 和页面。
回退入口不等于撤销已经发生的包事务。
