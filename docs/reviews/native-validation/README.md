# 原生配置验证：规则引擎、兼容命令与注册

**不默认启用，也没有部署。** 本变更替换 Rust 原生路径上对
`libvalidate` 的调用和 `/sbin/validate_data` 的实现，不替换整个
`ubox` 包，也不移除所有 C UCI 消费者。设备升级、签名和恢复判定另行进行。

* [方案与刻意差异](../../decisions/0040-native-config-validation.md)
* [逐函数/执行边界覆盖](coverage.md)
* [预先冻结的判断标准](PLAN.md) · [实测、负面结果与原始样本](measurements.md)
* [依赖消除账本](dependencies.md)

## 变更如何接到调用链

* Rust 调用者在 `owrt-uci` 上选择 `features = ["validation"]`。
  在 [`Rule`](../../../components/uci/src/validate/mod.rs) 上一次编译、按需短路；
  单次可用 `check`。结果是 `Result<Option<Kind>, Syntax>`，不是只有一个布尔值：
  语法错、无效、布尔、数值、字符串可区分。只接受可信规则；输入值是字节串。
  `validate_pure` 在求值前排除包含配置/OS 谓词的整个程序，不能用反向条件
  绕过能力检查。`validate_in` 显式借用已有 `Context`，遵循调用者的路径、
  增量、已加载包和 I/O 预算；调用者负责快照的新鲜度。默认 `validate`
  不在调用之间共享状态。
* [`Field`](../../../components/uci/src/validate/field.rs) 解码
  `option:rule:default`。`field.values(section)` 惰性遍历标量、非空列表项或
  单个默认值。`result` 暴露原始校验结果，`conversion` 才应用旧默认值规则。
  列表共用一份编译结果；每次执行跨包规则仍按原命令作用域加载，除非原生调用
  者显式选择 `Rule::validate_in`。不需要调用 shell。
* [注册 API](../../../components/ubus/src/service.rs) 只追加一个 blobmsg 表，
  上层管理 `validate` 数组以及发送失败。例：

```rust
use owrt_uci::validate::Field;
use owrt_ubus::{BlobBuf, service::append_validator};

fn declaration() -> std::io::Result<Vec<u8>> {
    let field = Field::parse(br#"proto:or("tcp", "udp"):udp"#).unwrap();
    let (key, display) = field.registered_description().unwrap();
    let mut request = BlobBuf::new();
    request.msg_string("name", "example");
    let array = request.msg_open_array("validate");
    append_validator(&mut request, "system", "system", &[(&key, &display)])?;
    request.msg_close(array);
    Ok(request.into_payload())
}
```

这里的 unwrap 只针对固定编译期样例。外部文本必须处理缺失分隔符和无效 UTF-8；
发送前仍须检查完整 ubus 报文。`Field::description` 是原始规则，
`registered_description` 则保留已有展示方式：90 个真实字段中有 5 个含普通
内层双引号，经旧 shell 会丢掉引号。不能再用展示形式校验。`list(ports)`
等未知标签在注册时仍然是数据；PID 1 继续按既有协议存储和查询，而不执行它们。

* 兼容入口仍是一个独立命令，三类调用如下。`/sbin/uci` 的命令行不加新子命令。
  直接模式结果写 stderr，语法诊断按上游写 stdout；正常直接状态为 0 或 1；
  用法/加载/选项/写入失败为 255。描述/取值分别为 jshn 片段或赋值片段。
  只将输出交给原来的可信调用链，不把任意输入当作脚本执行。

```sh
validate_data cidr6 '2001:db8::/56'
validate_data system system '' 'log_proto:or("tcp", "udp"):udp'
validate_data system system named 'enabled:bool:1' 'port:port:53'
```

## 离线复现

适用于仓库允许的 Linux CI / Oracle，不能在路由器上跑这组工具。准备：

1. Git checkout 中包含 `6254af6a83417186080ee5703ff1077645548ad6`；
   仓库级 `make check-tools` 还需 `9ff2a206506c60bf8e5749e17877baebe865a2df`，建议用完整 checkout。
   用仓库规定的 huacnlee/cargo、Rust 1.100.1（含 aarch64-unknown-linux-musl
   标准库、rustfmt、Clippy）和已缓存的锁定依赖。不要覆盖 `CARGO_TARGET_DIR`。
   本次为 x86-64 Linux、Python 3.12、GNU make/tar、zstd、cc、readelf、QEMU
   user 10.0.13、squashfs-tools 4.6.1。设置 `LC_ALL=C`，在路径不含空格、
   逗号、括号、引号的临时目录运行。
2. 完整解包 [OpenWrt 25.12.6 Filogic SDK](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/openwrt-sdk-25.12.6-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64.tar.zst)
   （SHA-256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`），
   `SDK` 指向 **staging_dir**，包括 toolchain 和 host/bin 下的 apk-tools 3.0.5
   与 fakeroot。分开存放时用 `--host /path/to/staging_dir/host`。
   `QEMU` 指向 qemu-aarch64 的绝对路径。
3. `SOURCES` 包含 [sources.openwrt.org](https://sources.openwrt.org/) 的
   `ubox-2025.10.30~6f78fa49.tar.zst`、`uci-2025.12.02~66127cd7.tar.zst`、
   `libubox-2026.06.19~7dd12784.tar.zst`。
   [构建器](../../../tools/validation/build.py)解包前校验三个 SHA-256。
4. 使用[发布的 v0.4.1 AX3000T 镜像](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin)
   而非同名官方镜像。只提取根文件系统，保持普通文件、目录权限和链接，
   不创建设备节点。下面 `IMAGE`、`INPUT` 为绝对路径，`INPUT` 是空目录：

```sh
printf '%s  %s\n' e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38 "$IMAGE" | sha256sum -c -
tar -xOf "$IMAGE" sysupgrade-xiaomi_mi-router-ax3000t/root > "$INPUT/v041.sq"
unsquashfs -processors 1 -no-xattrs -no-progress -excludes -d "$INPUT/v041" "$INPUT/v041.sq" dev/console
```

主复现命令（从仓库根执行）。`OUT` 必须是 checkout 和输入树以外的新目录。
不用 root、不启用网络、不执行 APK 生命周期脚本。不接触设备。

```sh
python3 -B tools/validation/verify.py --root "$INPUT/v041" --sources "$SOURCES" \
  --sdk "$SDK" --qemu "$QEMU" --out "$OUT" --packages
```

命令构建对照、跑差分和故障注入、造三组实际本地 APK 和 SquashFS、跑定量
基准，写 `report.json`。`--packages` 只额外留下带 C 回退的**未签名离线**
APK；不保留无回退包。测试 APK 使用全新非 tmpfs 临时根，因此 checkout
的父目录需可写。Cargo 路径影响产物，编译临时树使用固定的
`/tmp/owrt-validate-comparison-v1`；若已存在则拒绝复用，禁止并行启动第二份。
没有清除 Cargo 共享缓存。主机上 `mksquashfs` 和 `unsquashfs` 不在 PATH
时可令 `MKSQUASHFS` 指向前者，二者须在同一目录。

**仓库隔离**：SDK 的 apk-tools 3.0.5 在 `--no-network --no-cache` 下仍可能
尝试获取仓库索引，失败后本地安装也可能返回 0。三种方案的 `add` 与
`info --who-owns` 均显式指定 `--repositories-file /dev/null`。还给每次
调用单独建立 PATH，只含 SDK 启动器所需的 bash、dirname 和记录调用后失败的
wget 替身；即使 apk 成功，只要触发替身就拒绝该结果。它检查的是固定 SDK
的外部下载器，不是任意工具的网络沙箱。

用上述命令留下的 r902 包运行[独立负控](../../../tools/validation/feed_control.py)。
如 SDK 的 host 单独存放，将下方 `"$SDK/host"` 换为对应路径。

```sh
python3 -B tools/validation/feed_control.py "$INPUT/v041" "$SDK/host" \
  "$OUT/owrt-control-plane-0.4.1-r902.apk"
```

负控校验 SDK 的 apk 启动器和二进制摘要，在发行根**副本**内将发行源换为
一条合成的 `.invalid` 地址。旧参数应出现一次替身错误和
`detected: apk attempted 1 download(s), exit status 0`，并确认包确实装上；
新参数必须安装成功且所有归属查询均无下载器调用。原发行根前后复校。

补充宿主/目标测试（含 ABI、fmt、Clippy、UCI 默认与开启的 feature）：

```sh
sh tools/validation/check.sh "$SDK" "$QEMU"
python3 -B tools/validation/sensitivity.py
for c in uci platform ubus; do
  RUSTDOCFLAGS="-D warnings" sh tools/cargo.sh doc --offline --locked --no-deps \
    --all-features --lib --manifest-path "components/$c/Cargo.toml"
done
make check-tools
```

[对照程序](../../../tools/validation/oracle.c)只做输入/输出和 DSO 适配。
宿主用 -Os 构建上游校验和 UCI 的实际读取路径，未链接不用的 blob 转换单元。
目标直接调用镜像内的动态库和命令：原 DSO 的 UCI 依赖由原 CLI 带入，
所以测试载入顺序也先全局装入 libuci。包根、工具链和语义 oracle 不能互换。
[注册对照](../../../tools/validation/wire.c)使用发行版 libblobmsg_json，
而非用 Rust 编码器给自己打分。所有 UCI 样例均为临时合成数据。

## 激活和恢复边界

* 默认 Cargo、分层包和原生发行构建都保持关闭。单独检查
  `sh tools/cargo.sh build --locked --release --features validation --manifest-path components/uci/Cargo.toml`
  所产出的 `uci-rs` 时，需要以精确名称 `validate_data` 调用它。单独切换
  `/sbin/uci` 不会激活验证。已有分层开发包显式配置
  `CONFIG_OWRT_UCI_VALIDATION=y` 才增加私有
  `/usr/libexec/owrt-uci/validate_data`，不修改系统入口和开机服务。
* 离线原生方案在临时根内装入 `owrt-control-plane-0.4.1-r902`，
  共享 ELF 的两个硬链接分别由 apk 记录。用 `owrt-select-validation stock`
  或 `owrt-select-validation native` 选择单个入口；使用前必须已验证
  当前入口、备份、解释器以及发布版依赖的摘要。无法在 overlay 创建硬链接时
  可复制；重复选择不重写。在维护窗口串行操作，不支持与 apk、其他恢复或
  手工替换并发。脚本不管理进程，也不重启机器。
* 先选 stock，再使用既有 `owrt-recover-c` 恢复其他组件。即使先恢复 UCI，
  验证硬链接也不会随之变成 C UCI。此时仍能选 stock，但不可从已恢复的
  `/sbin/uci` 构造原生入口，需重新提供经核验的原生文件。拒绝未知/损坏的
  入口或依赖；这种情况需走[完整恢复流程](../../RUNBOOK_AX3000T_RECOVERY.md)。
  选择器本身不改变 apk 所有权；选 stock 后，原生清单按预期不再匹配。
* 实验性 `r903` + `ubox ...-r901` 没有本地 C 验证恢复，禁止实机使用。
  本地 APK 不是可直接发布的升级，不能用它绕开[发行门禁](../../RELEASE.md)。
  这里没有签名、sysupgrade、真实 opkg/apk hooks、U-Boot、硬件或供电验收。
