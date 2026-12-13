# 一条命令复现研究

[读结果](evidence.md) · [主报告](README.md) · [可选上游核验](upstream.md) · [采样与真机实验](field.md)

本页是本次实验的**完整可提取附录**，不安装软件、不改仓库、不启动产品守护进程、不访问实际路由设备。默认只下载四个固定公开输入并验 SHA；有缓存可离线。桌面执行了原程序的特定入口和受限脚本，不是完整启动或硬件仿真。压缩结果是缺少设备节点等的研究副本，**不能刷写**。脚本本身也是需要审阅的代码。在一次性、无凭据、无真实 OpenWrt 配置/挂载的隔离 Linux x86_64 环境中以非 root 用户运行；QEMU user-mode、Node vm 和权限选项均不是安全沙箱。

## 环境与入口

完整历史的本仓库（M、V 和冻结 pin 已是同一历史上的对象，浅克隆需先补足）。本次用 CPython 3.12.16，zlib 1.3.2，Node 24.24.0（支持 `--permission`），Git 2.56.1、curl、GNU readelf 2.44、Debian qemu-aarch64 10.0.13、squashfs-tools 4.6.1（支持 XZ、zstd）、POSIX sh 和 awk。命令放在正常 PATH；工作空间和 TMPDIR 可执行、路径不带空白，至少预留 300 MiB 临时空间。封装工具、压缩库版本或文件名排序不同可能改哈希，先复核输入、工具和 per-file 内容，不要直接更新期望值。

从**仓库根**运行下面整个命令块。若已缓存，先将 `OWRT_CACHE` 设为只包含或已备齐 `v041.bin`、`stock.bin`、`manifest.json`、`build-inputs.json` 的**绝对目录**（名称按下文 assets）。默认下载来自 release 与 OpenWrt 官方站，不下载或执行额外测试代码。完整数据保留在打印的临时目录，清理该目录即可；缓存链接指向的原件不属于临时数据。

```sh
(
set -eu
d="$PWD/docs/reviews/rewrite-discovery"
export OWRT_TREE="$PWD"
t=$(mktemp -d)
printf 'lab: %s\n' "$t"
awk '/^```python$/{f=1;next} f && /^```$/{exit} f' "$d/reproduce.md" > "$t/lab.py"
if [ -n "${OWRT_CACHE:-}" ]; then
    case "$OWRT_CACHE" in /*) ;; *) exit 2 ;; esac
    for f in v041.bin stock.bin manifest.json build-inputs.json; do
        test -f "$OWRT_CACHE/$f"
    done
    ln -s "$OWRT_CACHE" "$t/inputs"
fi
cd "$t"
python3 -I lab.py
for src in "$d"/data/*; do
    key=${src##*/}
    case "$key" in
        upstream.csv) continue ;;
        decode.csv|guest.csv) test -s "results/$key" ;;
        *) cmp "$src" "results/$key" ;;
    esac
done
python3 -I - "$d/data" <<'PY'
import csv, statistics as st, sys
from pathlib import Path
def records(root, name):
    with open(Path(root)/name) as f:
        return list(csv.DictReader(f))
def signatures(root):
    stable = ['fixture','event','path','repeat','instances','clone','execve','pipe2']
    return [tuple(x[k] for k in stable) for x in records(root,'guest.csv')]
assert signatures(sys.argv[1]) == signatures('results')
for root in (sys.argv[1], 'results'):
    a = records(root,'decode.csv')
    for codec in ('xz','zstd'):
        times = [float(r['child_cpu_ms']) for r in a if r['codec']==codec]
        assert len(times)==10 and min(times)>0
        print(root,codec,'median child CPU-ms',st.median(times))
    for row in records(root,'guest.csv'):
        if row['repeat']=='1':
            print(row['fixture'],row['event'],row['path'],'mmap/munmap',row['mmap'],row['munmap'])
print('Matched deterministic outputs and guest launch signatures.')
PY
)
```

## 只核对源码分类

在仓库根执行。只读 Git 和已提交的 CSV，不下载镜像，也不运行回放。完整实验也会在生成 `rust-files.csv` 后执行同一个检查。

```sh
(
set -eu
d="$PWD/docs/reviews/rewrite-discovery"
awk '/^```python$/{f=1;next} f && /^```$/{exit} f' "$d/reproduce.md" |
    OWRT_TREE="$PWD" python3 -I - verify-rust "$d/data/rust-files.csv"
)
```

生成器按两棵树的同路径 blob 比较。核验器独立读取 M 的路径和 `git diff --raw --no-renames`，逐行校验相对 V 和研究起点的分类，另计只在旧树出现的文件。负控把整列改成 `new` 后必须被同一判定拒绝；仅重复执行生成器不能发现这类错误。

## 判读和证伪

- 先验模型：V 中 Rust 的压缩边际大于 4 MiB、恢复小于 1 MiB；不同压缩器会以更大的镜像换取较低的主机解包 CPU。v4 单网关仍应经过两次 ipcalc 和一次通知，v6 路由按源展开，steering 探测应随 PID 总数而非接口数增长。配置发布次数取决于 commit 次数而非进程数。E1 的 hostapd 差应是 3–5 ms/s 量级而非整个 NAPI；E6 的全机 forks 不应据此直接归到每次不变租约。Q 的计数冷启动、跨平台和脚本裁剪影响见[成本账](evidence.md)。
- 程序对照**执行结果**：发布/恢复 SHA、helper 非空输出、地址与路由顺序、错误/空路径、计划文本、UCI 最终字节、S4 漂移修复、跨轮 LuCI 结果、日志逐条回读、解包后逐文件还原。脚本只在临时树截获或替代边界，未跑目标网络、凭据、无线或闪存逻辑。遇到断言失败先保留失败，不能把空输出当作变快。
- 除三个例外，直接比较所有数据文件。`guest.csv` 逐行比较入口/clone/execve/pipe2 签名；读分段、堆映射和 wait 重试受运行环境影响，所以打印映射数而非硬编码时延或物理页。`decode.csv` 为 10 对交替 CPU 时间，不强求相同；先看离群值和 A/A。`upstream.csv` 是独立的固定源码输入，按[上游复核](upstream.md)验证。`cpu.csv`、`deltas.json` 的 D 原始数字是公开记录的手工转录，下文复现的是**计算**而不是历史设备运行；情景、冷页和组合前沿为模型。
- `python3 -I lab.py collector` 只输出文本；`compare` 只处理明确给出的端点文件。无参数才运行镜像研究。没有生产设备接入、远程执行或 CI 配置。

## 完整附录

```python
from pathlib import Path
import sys, json, collections

# ---- field ----
# Optional owner-run lab tool. Never auto-select /proc or contact a router.
collector = r"""#!/bin/sh
set -fu
[ "$#" = 1 ] && [ -n "$1" ] || exit 2
root=${1%/}
proc="$root/proc"
stamp() {
    read -r up idle < "$proc/uptime" || exit 2
    printf '%s %s\n' "$1" "$up"
}
stamp begin
while read -r key vals; do
    case "$key" in
        cpu|cpu0|cpu1|ctxt|processes|procs_running|procs_blocked|softirq)
            printf '%s %s\n' "$key" "$vals" ;;
        intr) printf 'intr %s\n' "${vals%% *}" ;;
    esac
done < "$proc/stat"
while read -r key val unit; do
    case "$key" in
        MemTotal:|MemAvailable:|Slab:|SReclaimable:|SUnreclaim:|KernelStack:|PageTables:|Cached:|Shmem:|Dirty:|Writeback:|VmallocUsed:)
            printf '%s %s\n' "${key%:}" "$val" ;;
    esac
done < "$proc/meminfo"
scalar() {
    if [ -r "$2" ] && read -r number < "$2"; then
        printf '%s %s\n' "$1" "$number"
    fi
}
for what in count max; do
    scalar "ct_$what" "$proc/sys/net/netfilter/nf_conntrack_$what"
done
scalar temp_mC "$root/sys/class/thermal/thermal_zone0/temp"
for dev in wan eth0; do
    for what in rx_bytes tx_bytes rx_packets tx_packets rx_dropped tx_dropped; do
        scalar "${dev}_$what" "$root/sys/class/net/$dev/statistics/$what"
    done
done
set +f
for dir in "$proc"/[0-9]*; do
    set -f
    [ -r "$dir/stat" ] && read -r line < "$dir/stat" || continue
    pid=${dir##*/}
    name=${line#*(}
    name=${name%)*}
    case "$name" in
        hostapd|wpa_supplicant|netifd|dnsmasq|odhcpd|odhcp6c|udhcpc|pppd|ubusd|logd|procd|rpcd|uhttpd|ujail|ubihealthd|dropbear|ubus|uci|nft|fw4|ucode|jshn|jsonfilter|irqbalance) ;;
        napi/phy*) name=napi-wifi ;;
        napi/mtk_eth*) name=napi-eth ;;
        mt76-tx*) name=mt76-tx ;;
        ksoftirqd*) name=ksoftirqd ;;
        *) name=other ;;
    esac
    set -- ${line##*) }
    [ "$#" -ge 22 ] || continue
    start=${20}
    counters="$8 $9 ${10} ${12} ${13} ${14} ${15} ${22}"
    hwm=-; anon=-; file=-; shared=-; pss=-
    if [ -r "$dir/status" ]; then
        while read -r key value unit; do
            case "$key" in
                VmHWM:) hwm=$value ;;
                RssAnon:) anon=$value ;;
                RssFile:) file=$value ;;
                RssShmem:) shared=$value ;;
            esac
        done < "$dir/status"
    fi
    if [ "${DETAIL:-0}" = 1 ] && [ -r "$dir/smaps_rollup" ]; then
        while read -r key value unit; do
            case "$key" in Pss:) pss=$value; break ;; esac
        done < "$dir/smaps_rollup"
    fi
    read -r verify < "$dir/stat" || continue
    set -- ${verify##*) }
    [ "$#" -ge 22 ] && [ "${20}" = "$start" ] || continue
    printf 'p %s %s %s %s %s %s %s %s %s\n' "$pid" "$start" "$name" "$counters" "$hwm" "$anon" "$file" "$shared" "$pss"
done
stamp end
"""
def parse_capture(raw):
    stats, procs = {}, {}
    for ln in raw.splitlines():
        key,*a = ln.split()
        if key == 'p':
            assert len(a)==16
            key = (int(a[0]),int(a[1]),a[2])
            assert key not in procs
            procs[key] = [None if x=='-' else int(x) for x in a[3:]]
        else:
            assert key not in stats
            stats[key] = [float(x) for x in a]
    assert len(stats['cpu']) >= 8 and stats['end'][0]>=stats['begin'][0] and procs
    return stats, procs
def compare(a,b,hz):
    left,x = parse_capture(a)
    right,y = parse_capture(b)
    seconds = right['begin'][0]-left['begin'][0]
    assert seconds>0 and hz>0 and left['end'][0]<right['begin'][0]
    def minus(key,n=0):
        return right[key][n]-left[key][n]
    # Do NOT add guest fields, waited-child ticks, task RSS, or interface layers.
    changes = [minus('cpu',i) for i in [0,1,2,5,6,7]]
    assert min(changes)>=0, 'counter reset; check boot'
    total = sum(changes)
    common = x.keys() & y.keys()
    assert any(p[0]==1 for p in common), 'no matching init; check boot and scope'
    lanes = collections.defaultdict(collections.Counter)
    for p in common:
        def change(i):
            return y[p][i]-x[p][i]
        direct = change(3)+change(4)
        assert direct>=0 and change(0)>=0
        lanes[p[2]].update(direct=direct,waited=change(5)+change(6),minflt=change(0))
    gaps = total-sum(d['direct'] for d in lanes.values())
    rate = lambda n: round(1000*n/(seconds*hz),5)
    return dict(seconds=seconds,read_spans_s=[s['end'][0]-s['begin'][0] for s in (left,right)],
        busy_ms_s=rate(total),residual_ms_s=rate(gaps),
        matched=len(common),appeared=len(y.keys()-x.keys()),gone=len(x.keys()-y.keys()),
        stable_only={k:dict(cpu_ms_s=rate(d['direct']),child_ticks_not_added=d['waited'],
        minflt_s=round(d['minflt']/seconds,5)) for k,d in sorted(lanes.items())},
        delta_counters={k:minus(k) for k in ('processes','ctxt','intr') if k in left and k in right})
if sys.argv[1:] == ['collector']:
    print(collector,end='')
    sys.exit(0)
if sys.argv[1:2] == ['compare']:
    assert len(sys.argv)==5
    print(json.dumps(compare(Path(sys.argv[2]).read_text(),Path(sys.argv[3]).read_text(),
                             int(sys.argv[4])), indent=2))
    sys.exit(0)

# ---- rustcheck ----
import os, csv, subprocess
V = '0779ba252728b38761843698ed1c226c7aa588bb'
M0 = 'fc31d52b7e1cd81375a53bed5bc1b31dc8765db6' # start of discovery
M = 'c44ebfd90907cc9168a7dfcb5eb016a98c281b8b' # merged source pin
def git(*args):
    return subprocess.check_output(['git', '-C', os.environ['OWRT_TREE'], *args])

def verify_rust(path):
    # Independent of snapshot(), APK traversal and the rows used to write the CSV.
    if not __debug__:
        raise SystemExit('enable assertions')
    with path.open(newline='') as f:
        records = list(csv.DictReader(f))
    names = {p for p in git('ls-tree','-r','--name-only','-z',M).decode().split('\0')
             if p.endswith('.rs')}
    for column, old, counts in [('against_release',V,(361,109,26,3)),
                                ('against_start',M0,(373,98,25,0))]:
        expected = dict.fromkeys(names,'same')
        removed = set()
        raw = git('diff','--raw','--no-abbrev','--no-renames','--no-ext-diff',
                  '-z',old,M,'--','*.rs').decode().split('\0')
        assert raw.pop() == ''
        for meta, name in zip(raw[::2],raw[1::2],strict=True):
            _,_,before,after,op = meta.split()
            if op == 'D':
                assert name not in names
                removed.add(name)
                continue
            assert name in names and op in ('A','M')
            if before != after:
                expected[name] = 'new' if op == 'A' else 'modified'
        tally = collections.Counter(expected.values())
        assert (tally['same'],tally['modified'],tally['new'],len(removed)) == counts
        def matches(items):
            return len(items)==len(expected) and {r['path']:r[column] for r in items}==expected
        assert matches(records), f'{path}: {column} differs from Git'
        # Regression: a module-level provider loop used to replace the entire release tree.
        assert not matches([dict(r, **{column:'new'}) for r in records])
        print(column, 'same/modified/new/old-only:', *counts)

if sys.argv[1:2] == ['verify-rust'] and len(sys.argv)==3:
    verify_rust(Path(sys.argv[2]))
    sys.exit(0)
if len(sys.argv)!=1:
    raise SystemExit('usage: lab.py [collector | compare before after USER_HZ | verify-rust CSV]')

# ---- common ----
"""Run unprivileged from a new, empty scratch directory, never on a router."""
import hashlib, re, shutil, statistics
import tarfile, tempfile, time, resource, itertools, struct, random, pathlib
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor

def run(*a, **kw):
    return subprocess.run(a, capture_output=True, check=True, **kw)
def sha(b):
    return hashlib.sha256(b).hexdigest()
def save(name, value):
    (out / name).write_text(json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + '\n')
def table(name, header, rows):
    with (out / name).open('w', newline='') as f:
        writer = csv.writer(f, lineterminator='\n')
        writer.writerow(header.split())
        writer.writerows(rows)

assert os.geteuid() and __debug__, 'run as non-root with assertions enabled'
os.environ['LC_ALL'] = 'C'
os.environ.pop('SOURCE_DATE_EPOCH', None)
inputs = Path('inputs').resolve()
out = Path('results').resolve()
inputs.mkdir(exist_ok=True)
out.mkdir(exist_ok=True)
release = 'https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/'
stock = 'https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/'
image = 'openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin'
assets = {
    'build-inputs.json': (release + 'build-inputs.json', '32df78fe598b3582d803ad82270168a26b750d7a63e9fe0405ba1cbbf05c91a1'),
    'v041.bin': (release + image, 'e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38'),
    'stock.bin': (stock + image, '286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043'),
    'manifest.json': (release + 'manifest.json', '9097f1ce76206d523467f363e4e4d60ee78e349e03253564a53168d31e301a46'),
}
for key, (url, digest) in assets.items():
    p = inputs / key
    if not p.exists():
        run('curl', '-fsSL', '--retry', '2', '--max-time', '180', url, '-o', p)
    assert sha(p.read_bytes()) == digest, key
m = json.loads((inputs / 'manifest.json').read_text())
native = {v['path'][1:]: v for v in m['components'].values()}
assert len(native) == 11
tmp = tempfile.TemporaryDirectory()
work = Path(tmp.name).resolve()
def extract(name):
    with tarfile.open(inputs / (name + '.bin')) as t:
        sq = work / (name + '.sq')
        sq.write_bytes(t.extractfile('sysupgrade-xiaomi_mi-router-ax3000t/root').read())
    unpacked = sq.read_bytes()
    assert struct.unpack_from('<I',unpacked,12)[0] == 262144
    assert struct.unpack_from('<H',unpacked,20)[0] == 4  # XZ
    assert struct.unpack_from('<Q',unpacked,40)[0] == {'v041':10206660,'stock':5053466}[name]
    root = work / name
    run('unsquashfs', '-processors', '1', '-no-xattrs', '-no-progress',
        '-excludes', '-d', root, sq, 'dev/console')
    return root
R, S = extract('v041'), extract('stock')
def tree(root):
    return {str(p.relative_to(root)): p for p in sorted(root.rglob('*'))
            if p.is_symlink() or p.is_file()}
files, stockfiles = tree(R), tree(S)
assert (len(files), len(stockfiles)) == (1151, 1094)
for f, spec in native.items():
    assert sha(files[f].read_bytes()) == spec['rust_sha256'] == m['binary_sha256'][spec['binary']]
    assert sha(files[spec['recovery_path'][1:]].read_bytes()) == sha(stockfiles[f].read_bytes()) == spec['stock_sha256']
for spec in m['integration_files'].values():
    assert sha(files[spec['path'][1:]].read_bytes()) == spec['replacement_sha256']
    assert sha(files[spec['recovery_path'][1:]].read_bytes()) == spec['stock_sha256']

# ---- source ----
import tomllib
M17 = '4e0189f2466689b23777beb75d5b7b313ea6cf30'
P18 = 'ca50d211167f62585fb23b3b1a0ee283a47e923e'
P17 = 'bac8f99d8197aa8cf2a5e01a6b578491dee19905'
assert m['source_commit'] == V
def snapshot(commit):
    lines = git('ls-tree','-r',commit).decode().splitlines()
    return {f:meta.split()[2] for meta,f in (ln.split('\t',1) for ln in lines)}
release_tree, previous_source, base = snapshot(V), snapshot(M0), snapshot(M)
after17 = snapshot(M17)
assert git('show','-s','--format=%P',M17).decode().split() == [M0,P17]
assert git('show','-s','--format=%P',M).decode().split() == [M17,P18]
review = csv.DictReader(git('show',M+':docs/reviews/engineering-rust.csv').decode().splitlines())
reviewed = {x['file']:x['sha256'] for x in review}
assert set(reviewed)=={f for f in base if f.endswith('.rs')}
mismatch = sorted(f for f,digest in reviewed.items() if sha(git('show',M+':'+f))!=digest)
mismatch17 = sorted(f for f,digest in reviewed.items() if sha(git('show',M17+':'+f))!=digest)
assert len(mismatch17)==8
assert all(after17[f]==previous_source[f] for f in mismatch17)
assert len(mismatch)==17
build = json.loads((inputs/'build-inputs.json').read_text())
d = build['dnsmasq']
assert build['image']['source_commit'] == build['core']['source_commit'] == d['source_commit'] == V
assert build['image']['binary_sha256'] | build['core']['binary_sha256'] | d['binary_sha256'] == m['binary_sha256']
assert d['source_file_count'] == len(d['source_files']) == 233
pin = d['accepted_product_git_commit']
assert pin == 'ec224265325e0a8af81d5aa6f82cb2d35274b26c'
for f,digest in d['source_files'].items():
    assert sha(git('show', pin + ':' + f)) == digest, f
frozen = snapshot(pin)
save('source-delta.json',{
    'release':V,'discovery_start':M0,'source':M,'pr17_head':P17,'accepted_dns_product':pin,
    'pr17_merge':M17,'pr18_head':P18,'after_pr17_diff_from_engineering_rust_csv':mismatch17,
    'changes_during_pr17':sum(after17.get(f)!=previous_source.get(f) for f in after17.keys() | previous_source.keys()),
    'changes_during_pr18':[f for f in sorted(after17.keys()|base.keys()) if after17.get(f)!=base.get(f)],
    'merged_diff_from_engineering_rust_csv':mismatch,
    'source_changes_since_start':sum(base.get(f)!=previous_source.get(f) for f in base.keys() | previous_source.keys()),
    'source_packaging_changes_since_start':[f for f in sorted(base.keys()|previous_source.keys())
        if f.startswith('packaging/') and base.get(f)!=previous_source.get(f)],
    'dns_inputs':len(d['source_files']),
    'dns_inputs_diff_release':[f for f in d['source_files'] if frozen[f]!=release_tree.get(f)],
    'dns_inputs_diff_source':[f for f in d['source_files'] if frozen[f]!=base.get(f)],
    'main_files':len(base),'main_rs':sum(f.endswith('.rs') for f in base),
    'main_scopes':dict(collections.Counter(f.split('/')[0] for f in base)),
    'component_changes':[f for f in sorted(release_tree.keys() | base.keys())
        if f.startswith('components/') and release_tree.get(f)!=base.get(f)]
})
manifests = sorted(f for f in base if f.endswith('/Cargo.toml'))
def crate(f):
    return max((k for k in manifests if f.startswith(k.removesuffix('Cargo.toml'))),key=len,default=None)
rows = []
for k in manifests:
    data = tomllib.loads(git('show',M+':'+k).decode())
    deps0 = data.get('dependencies',{})
    deps1 = sorted(d for d,t in deps0.items() if isinstance(t,dict) and 'path' in t)
    inside = [f for f in base if f.endswith('.rs') and crate(f)==k]
    baseline = [f for f in release_tree if f.endswith('.rs') and crate(f)==k]
    targets = [a['name'] for a in data.get('bin',[])]
    if 'reload-config-rs' in targets:  # packaging/openwrt/owrt-reload-config/Makefile:70-71
        targets.append('reload_config_rs')
    deployed = [f for f in native if native[f]['binary'] in targets]
    role = ('product' if deployed else 'tool' if k.startswith('tools/') or 'fuzz' in k else 'library')
    rows.append([k,data['package']['name'],role,' '.join(deployed),len(baseline),len(inside),
        sum(release_tree.get(f)!=base.get(f) for f in set(inside+baseline)), ' '.join(deps1),
        ' '.join(sorted(set(deps0)-set(deps1)))])
assert len(manifests)==17 and sum(bool(r[3]) for r in rows)==11
table('sources.csv','manifest package role path release_rs source_rs changed_rs local_deps other_deps',rows)
for f, meta in m['kernel_module_overrides'].items():
    assert sha(files[f].read_bytes()) == meta['replacement_sha256']
    assert sha(stockfiles[f].read_bytes()) == meta['stock_sha256']
    assert sha(git('show', V+':'+meta['patch'])) == meta['patch_sha256']
for f, meta in m['platform_files'].items():
    if files[f].is_symlink():
        assert os.readlink(files[f]) == meta['link']
    else:
        assert sha(files[f].read_bytes()) == meta['sha256']

# ---- inventory ----
def apks(root):
    packages, owners = {}, {}
    for block in (root / 'lib/apk/db/installed').read_text().strip().split('\n\n'):
        records = [row.split(':',1) for row in block.splitlines()]
        d = dict(records)
        name = d['P']
        assert name not in packages
        packages[name] = d
        for k, v in records:
            if k == 'F':
                directory = v
            if k == 'R':
                f = (directory + '/' + v).lstrip('/')
                assert f not in owners
                owners[f] = name
    return packages, owners
pkgs, owners = apks(R)
original, previous = apks(S)
assert owners.keys() <= files.keys()
# Role of the upstream package, not the current contents of substituted paths.
classes = {
    'base': 'base-files busybox getrandom ubox urandom-seed urngd',
    'boot': 'procd procd-seccomp procd-ujail',
    'cfg': 'uci jshn jsonfilter libuci20250120',
    'bus': 'ubus ubusd libubus20251202 libubox20260213 libblobmsg-json20260213 libjson-script20260213 libudebug',
    'log': 'logd',
    'names': 'dnsmasq odhcpd-ipv6only',
    'wan': 'netifd odhcp6c',
    'ppp': 'ppp ppp-mod-pppoe',
    'rf': 'hostapd-common wpad-mbedtls wpad-basic-mbedtls wifi-scripts iw ethtool libiwinfo-data libiwinfo20230701 libnl-tiny1 wireless-regdb',
    'forward': 'firewall4 nftables-json libmnl0 libnftnl11 jansson4',
    'flash': 'fstools fit-check-sign fitblk fwtool mtd ubi-utils uboot-envtools',
    'update': 'apk-mbedtls attendedsysupgrade-common openwrt-keyring owut uclient-fetch usign libuclient20201210',
    'web': 'uhttpd uhttpd-mod-ubus cgi-io liblucihttp-ucode liblucihttp0',
    'crypto': 'dropbear px5g-mbedtls ca-bundle libmbedtls21 libustream-mbedtls20201210',
    'libs': 'libc libgcc1 zlib libjson-c5 libucode20230711',
    'product': 'owrt-control-plane',
}
lanes = {p:k for k, v in classes.items() for p in v.split()}
def lane(p):
    for prefix, family in [('luci','ui'), ('rpcd','rpc'), ('ucode','vm'),
            ('kmod-nf','netfilter'),('kmod-crypto','kcrypto'),('kmod-ppp','ppp'),
            ('kmod-slhc','ppp'),('kmod-cfg','radio'),('kmod-mac','radio'),('kmod-mt','radio'),
            ('kmod-','board'),('kernel','board'),('eip197','kcrypto'),('mt7981','radio')]:
        if p.startswith(prefix):
            return family
    return lanes[p]
def token(s):
    return re.split(r'[=~<>]',s)[0]
providers = collections.defaultdict(set)
for name, data in pkgs.items():
    providers[name].add(name)
    for provided in data.get('p','').split():
        providers[token(provided)].add(name)
def deps(data):
    for raw in data.get('D','').split():
        if not raw.startswith('!'):
            assert token(raw) in providers, raw
            yield token(raw)
by = collections.defaultdict(list)
for f, p in files.items():
    by[owners.get(f,'unowned')].append(f)
package_rows = []
for k in sorted(pkgs.keys() | original.keys()):
    data = pkgs.get(k,{})
    package_rows.append([k,lane(k), data.get('V',''),original.get(k,{}).get('V',''),
        data.get('o',''),len(by[k]),sum(files[f].stat().st_size for f in by[k] if not files[f].is_symlink()),
        data.get('D',''), ' '.join(sorted(set(x for d in deps(data) for x in providers[d]))),
        data.get('p',''),data.get('r','')])
table('packages.csv', 'package lane version stock_version origin paths bytes dependencies available_providers provides replaces',package_rows)

def signature(p):
    if p is None:
        return None
    if p.is_symlink():
        return 'link:' + os.readlink(p)
    return sha(p.read_bytes())
def inspect(f,p):
    if p.is_symlink():
        return 'link', os.readlink(p)
    b = p.read_bytes()
    if f.endswith('.ko'):
        match = re.search(rb'(?:^|\x00)depends=([^\x00]*)\x00', b)
        assert match, f
        return 'ko', match[1].decode().replace(',', ' ')
    if b.startswith(b'\x7fELF'):
        assert int.from_bytes(b[18:20],'little') == 183
        raw = run('readelf','-d',p).stdout.decode()
        need = re.findall(r'\(NEEDED\).*?\[(.*?)\]',raw)
        return ('rust' if f in native else 'dso' if '.so' in p.name else 'elf'), ' '.join(need)
    if f.endswith(('.uc','.ut')) or (b.startswith(b'#!') and b'ucode' in b.partition(b'\n')[0]) or f.startswith('usr/share/rpcd/ucode/'):
        return 'ucode', ' '.join(sorted(set(re.findall(
            r"""\b(?:from\s+|require\s*\(\s*)["']([\w./-]+)["']""", b.decode()))))
    if f.endswith('.js'):
        return 'js', ''
    if (b.startswith(b'#!') or f.endswith('.sh') or f.startswith(('etc/uci-defaults/',
       'etc/hotplug.d/','etc/board.d/','lib/preinit/','etc/rc.button/','etc/rc.wps/'))
       or f in ('etc/profile','etc/shinit','etc/rc.local','etc/odhcp6c.user','etc/udhcpc.user')):
        src = b.decode()
        refs = re.findall(r'(?m)^\s*\.\s+([^;\s]+)',src)
        shebang = src.splitlines()[0][2:] if src.startswith('#!') else ''
        return 'shell', ' '.join(filter(None,[shebang,*sorted(set(refs))]))
    return ('json' if f.endswith('.json') else 'data'), ''
components = []
counts, size = collections.Counter(), collections.Counter()
needs = collections.defaultdict(list)
for f in sorted(files.keys() | stockfiles.keys()):
    p, before = files.get(f),stockfiles.get(f)
    status = ('removed' if not p else 'added' if not before else
        'same' if signature(p) == signature(before) else 'changed')
    kind, edges = inspect(f,p) if p else ('removed','')
    current = p.lstat().st_size if p and not p.is_symlink() else 0
    count_as = ('recovery' if f.startswith('usr/libexec/owrt-stock/') else
                'rust' if f in native else 'mt76-patch' if f in m['kernel_module_overrides'] else
                'integration' if f in m['integration_files'] else
                'platform' if f in m['platform_files'] else
                'boot' if f.startswith('etc/rc.d/') else
                lane(owners[f]) if f in owners else 'index')
    owner = owners.get(f,'')
    components.append([f,kind,owner,count_as,current,
                       before.lstat().st_size if before and not before.is_symlink() else 0,
                       previous.get(f,''),status,edges,signature(p) if p and not p.is_symlink() else ''])
    counts[kind]+=1
    size[kind]+=current
    if kind in ('elf','rust','dso'):
        for d in edges.split():
            assert 'lib/'+d in files or 'usr/lib/'+d in files, (f,d)
            needs[d].append(f)
assert not any(r[-2] for r in components if r[1]=='rust')
table('image.csv', 'path kind owner lane bytes stock_bytes stock_owner content immediate_edges sha256', components)
summary = {'files':dict(counts), 'raw_bytes':dict(size), 'owners':len(owners),
    'apk':len(pkgs),'stock_apk':len(original),'unowned':len(by['unowned']),
    'change':dict(collections.Counter(r[-3] for r in components)),
    'direct_elf_users':{lib:len(users) for lib,users in needs.items()},
    'positive_apk_edges':sum(len(list(deps(d))) for d in pkgs.values()),
    'busybox_links':sum(r[1]=='link' and r[-2].endswith('busybox') for r in components),
    'starts':sum(f.startswith('etc/rc.d/S') for f in files),
    'stops':sum(f.startswith('etc/rc.d/K') for f in files)}
# Exact nonzero aligned blocks shared ACROSS distinct static programs.
# Neither a linker model nor a bound for unaligned/relocated code.
common = {}
for n in [64,256,1024,4096]:
    groups0 = collections.defaultdict(set)
    for f in native:
        a = files[f].read_bytes()
        for i in range(0,len(a)-n+1,n):
            block = a[i:i+n]
            if block != bytes(n):
                groups0[block].add(f)
    common[n] = sum(len(v)-1 for v in groups0.values())*n
summary['extra_cross_program_raw_block_bytes'] = common
save('totals.json', summary)
# modules.builtin is a compiled-in index, NOT a list of active drivers.
builtin = (R/'lib/modules/6.12.112/modules.builtin').read_text().splitlines()
assert len(builtin)==251
bands = [(10,'arm-crypto'),(24,'filesystems-and-boot'),(84,'core-crypto-and-codecs'),
         (157,'platform-io'),(181,'flash'),(206,'ethernet'),(239,'platform-health'),(251,'network')]
table('builtins.csv','row name family',[(i,x,next(f for end,f in bands if i<=end)) for i,x in enumerate(builtin,1)])
rc = collections.defaultdict(list)
for f,p in files.items():
    if f.startswith('etc/rc.d/'):
        rc[Path(os.readlink(p)).name].append(p.name[:3])
units = []
for f,p in files.items():
    if not f.startswith('etc/init.d/'):
        continue
    text = p.read_text()
    def scan(pattern):
        return ' ; '.join(f'{i}:{s.strip()}' for i,s in enumerate(text.splitlines(),1)
                          if re.match(pattern,s.strip()))
    units.append([p.name,' '.join(sorted(rc[p.name])),len(text.splitlines()),'USE_PROCD=1' in text,
        scan('(?:PROG=|procd_set_param (?:command|watch) )'),
        scan('.*procd_add_.*trigger.*')])
assert len(units)==28
table('services.csv','init links lines procd launch_lines trigger_lines',units)

# ---- scope ----
# Lexical path index, not a call graph or a dynamic invocation count.
def scripts_bucket(f,kind):
    if f.startswith('usr/libexec/owrt-stock/') or f.startswith('usr/share/firewall4/') or f.endswith('/ucode/fw4.uc'):
        return 'recovery'
    if f in ('lib/netifd/dhcp.script','bin/ipcalc.sh','lib/netifd/proto/dhcp.sh','usr/share/udhcpc/default.script','etc/udhcpc.user'):
        return 'R4'
    if f in ('lib/netifd/dhcpv6.script','lib/netifd/proto/dhcpv6.sh','etc/odhcp6c.user'):
        return 'R6'
    if 'datapath-tune' in f or 'owrt-s4' in f:
        return 'S'
    if 'packet-steering' in f or 'packet_steering' in f:
        return 'P'
    if f in ('lib/netifd/netifd-proto.sh','usr/share/libubox/jshn.sh','lib/functions/network.sh'):
        return 'R4+R6'
    if f in ('etc/init.d/ucitrack','lib/config/uci.sh','lib/functions/uci-defaults.sh'):
        return 'C'
    if f in ('etc/hotplug.d/iface/20-firewall','etc/init.d/firewall','etc/init.d/network','etc/init.d/dnsmasq','etc/init.d/odhcpd','usr/lib/dnsmasq/dhcp-script.sh','usr/sbin/odhcpd-update'):
        return 'F'
    if f=='etc/init.d/log' or f.endswith('06-owrt-log-settings') or f.endswith('syslog-wrapper'):
        return 'L'
    if 'ppp' in f:
        return 'PPP'
    if f.startswith(('etc/uci-defaults/','etc/board.d/','lib/preinit/','lib/upgrade/','etc/owut.d/')):
        return 'lifecycle'
    if f.startswith(('www/','usr/share/ucode/luci/','usr/share/rpcd/','usr/libexec/luci-')):
        return 'U' if '/view/status/' in f or f.endswith(('/luci.js','/rpc.js','/luci','/header.ut')) else 'management'
    if f.startswith(('usr/share/ucode/wifi/','usr/share/hostap/','lib/wifi/','etc/rc.wps/','etc/hotplug.d/ieee80211/')) or f.startswith('lib/netifd/') or f in ('sbin/wifi','etc/init.d/wpad','usr/bin/iwinfo','usr/share/ucode/iwinfo.uc'):
        return 'W+A'
    if f.startswith(('etc/init.d/','etc/hotplug.d/','etc/rc.button/')):
        return 'service'
    return 'support'
markers = ['uci','ubus','jsonfilter','jshn','fw3','fw4','nft','ipcalc','iw','ethtool','sleep','taskset','logger','grep','awk','sed','cut','md5sum','cat','rpc.declare','rpc.call','uci.load','setInterval','poll.add']
index = []
for f,kind,*_ in components:
    if kind not in ('shell','ucode','js'):
        continue
    body = files[f].read_text()
    hits = {}
    for k in markers:
        pos = re.search(r'(?<![\w-])'+re.escape(k)+r'(?![\w-])',body)
        if pos:
            hits[k] = body.count('\n',0,pos.start())+1
    index.append([f,kind,scripts_bucket(f,kind),len(body.splitlines()),
                  ' '.join(k+':'+str(v) for k,v in hits.items())])
assert len(index)==334
table('scripts.csv','path kind scope lines first_lexical_match', index)
# All Rust files have a scope, including non-cargo probes. No source text is copied.
scope = []
for f in sorted(base):
    if not f.endswith('.rs'):
        continue
    own = crate(f)
    if not own:
        role = 'probe'
    else:
        role = next(row[2] for row in rows if row[0]==own)
    scope.append([f,own or '',role,'new' if f not in release_tree else 'modified' if release_tree[f]!=base[f] else 'same',
                  'new' if f not in previous_source else 'modified' if previous_source[f]!=base[f] else 'same',
                  'differs' if f in mismatch else 'same'])
assert len(scope) == 496
table('rust-files.csv','path manifest scope against_release against_start engineering_csv_hash',scope)
verify_rust(out/'rust-files.csv')

# ---- dhcp ----
q = shutil.which('qemu-aarch64')
assert q and re.fullmatch(r'[./_a-zA-Z0-9-]+', str(work))
helpers = work / 'helpers'
helpers.mkdir()
def wrapper(name, target):
    p = helpers / name
    p.write_text('#!/bin/sh\necho '+name+' >>"$TRACE"\nexec "$Q" -L "$R" "$R/'+target+'" "$@"\n')
    p.chmod(0o700)
for a in ('cat', 'md5sum', 'cut', 'basename'):
    wrapper(a, 'bin/busybox" "' + a)
writer = helpers / 'jshn'
writer.write_text('#!' + sys.executable + '\n' + """
import os, sys
e = os.environ
entries = [(k,v) for k,v in os.environb.items()
           if k.startswith((b'J_',b'T_J_',b'K_J_',b'U_J_',b'N_J_',b'S_J_',b'JSON_'))]
with open(e['TRACE'],'a') as f:
    print('jshn', file=f)
    print('payload', len(entries), sum(len(k)+len(v)+2 for k,v in entries), file=f)
os.execv(e['Q'], [e['Q'],'-L',e['R'],e['R']+'/usr/bin/jshn',*sys.argv[1:]])
""")
writer.chmod(0o700)
wrapper('ipcalc.sh','bin/busybox" sh "$R/bin/ipcalc.sh')
def run_hook(version, mode, lazy_iaid=False, **values):
    family = 'dhcp' if version == 4 else 'dhcpv6'
    sh = (R / f'lib/netifd/{family}.script').read_text().split('# user rules')[0]
    sh = sh.replace('/proc/', str(work) + '/proc/')
    if lazy_iaid:
        key = 'network_generate_iface_iaid iaid "$device"'
        assert version == 6 and sh.count(key)==1
        sh = sh.replace(key, 'case "$PREFIXES" in *,class=*) '+key+' ;; esac')
    stub = """ubus() {
    [ "$#" = 4 ] && [ "$1 $2 $3" = "call network.interface notify_proto" ] || exit 17
    printf '%s\\n' "$4"
}
"""
    hook = work / 'hook.sh'
    hook.write_text(stub + sh + '\nexit 0\n')
    proc = work / 'proc/sys/net/ipv6/conf/fixture0/hop_limit'
    proc.parent.mkdir(exist_ok=True, parents=True)
    proc.write_text('64\n')
    trace = work / 'trace'
    trace.write_text('')
    env = dict(PATH=str(helpers), TRACE=str(trace), Q=q, R=str(R), DYNAMIC='0',
               INTERFACE='wan' if version == 4 else 'wan6', **values)
    a = [mode] if version == 4 else ['fixture0', mode]
    p = run(q, '-L', R, R / 'bin/busybox', 'sh', hook, *a, env=env, timeout=60)
    if p.stderr:
        raise ValueError(p.stderr.decode()[:500])
    messages = [json.loads(v) for v in p.stdout.splitlines()]
    log = trace.read_text().splitlines()
    calls = collections.Counter(c for c in log if not c.startswith('payload '))
    payloads = [list(map(int, c.split()[1:])) for c in log if c.startswith('payload ')]
    assert len(payloads) == len(messages)
    assert calls['jshn'] == len(messages)
    return messages, calls, len(p.stdout), payloads
v4 = dict(ip='192.0.2.2', subnet='255.255.255.0',mask='24',router='192.0.2.1',
          dns='203.0.113.53', domain='example.test', lease='60', serverid='192.0.2.1')
v6 = dict(ADDRESSES='2001:db8:1::a/64,600,1200', PREFIXES='2001:db8:2::/56,1200,2400',
          RA_DNS='2001:db8::53', RDNSS='2001:db8::53', RA_ROUTES='::/0,fe80::1,1800,1024')

# ---- hooks ----
hooks = []
def fixture(label, version, mode, env, expected=1):
    msgs, calls, size, payloads = run_hook(version, mode, **env)
    assert len(msgs) == expected
    assert all(m['interface'] == ('wan' if version == 4 else 'wan6') and m['action'] == 0 for m in msgs)
    last = msgs[-1] if msgs else {}
    hooks.append([label, mode, len(msgs), size, *(calls[a] for a in
        ('ipcalc.sh','basename','md5sum','cut','cat','jshn')),
        sum(x[0] for x in payloads), sum(x[1] for x in payloads),
        len(last.get('routes',[])), len(last.get('routes6',[])),
        sha(json.dumps(msgs,sort_keys=True).encode())])
    return msgs
base4 = fixture('v4',4,'bound',v4)
assert base4 == fixture('v4',4,'renew',v4) == fixture('v4-AA',4,'renew',v4)
assert base4[0]['routes'][0]['gateway'] == '192.0.2.1'
assert base4[0]['data'] == {'leasetime':60, 'dhcpserver':'192.0.2.1'}
assert fixture('v4-lease',4,'renew',dict(v4,lease='61'))[0]['data']['leasetime'] == 61
assert fixture('v4-dns',4,'renew',dict(v4,dns='203.0.113.54'))[0]['dns'] == ['203.0.113.54']
assert not fixture('v4',4,'deconfig',v4)[0]['link-up']
off = fixture('v4-offlink',4,'renew',dict(v4,router='198.51.100.1'))
assert [(v['target'],v['netmask']) for v in off[0]['routes']] == [('198.51.100.1','32'),('0.0.0.0','0')]
for n in [1,16,128,129]:
    static = ' '.join(f'198.51.{i}.0/24 192.0.2.1' for i in range(n))
    msg = fixture('v4-classless-'+str(n),4,'renew',dict(v4,staticroutes=static))[0]
    assert [r['target'] for r in msg['routes'][1:]] == [f'198.51.{i}.0' for i in range(min(n,128))]
base6 = fixture('v6',6,'updated',v6)
assert base6 == fixture('v6-AA',6,'updated',v6) == fixture('v6',6,'ra-updated',v6)
bound = fixture('v6',6,'bound',v6,2)
assert not bound[0]['link-up'] and bound[1] == base6[0] and base6[0]['dns']==['2001:db8::53']
assert not fixture('v6-empty',6,'ra-updated',{},0)
assert not fixture('v6',6,'unbound',v6)[0]['link-up']
assert fixture('v6-lifetime',6,'updated',dict(v6,
       ADDRESSES='2001:db8:1::a/64,600,1201'))[0]['ip6addr'][0]['valid']==1201
# Prototype only the decision to expand route sources. Reproduce the order and
# values of each emitted route, including the on-link/gateway duplicate rule.
def indexed(rows, sources, disable):
    direct = {p for p,g,v,m in rows if not g}
    result = []
    for p,g,v,m in rows:
        a, prefix = p.split('/')
        item = dict(target=a,netmask=prefix,valid=int(v),metric=int(m))
        if g:
            item['gateway'] = g
        if not g or disable or p in direct:
            result.append(item)
        else:
            result.extend(dict(item,source=s) for s in sources)
    return result
for n, sources in [(1,2),(4,2),(16,2),(16,4),(32,4),(64,1)]:
    for kind in ['all','mixed','no-filter']:
        src = [f'2001:db8:{i+2}::/56' for i in range(sources-1)]
        rows = [(f'2001:db8:{i//2 if kind=="mixed" else i:x}::/64',
                 '' if kind=='mixed' and i % 2 else 'fe80::1','1800','1024') for i in range(n)]
        env = dict(v6,PREFIXES=' '.join(s + ',1200,2400' for s in src),
                   RA_ROUTES=' '.join(','.join(r) for r in rows),
                   NOSOURCEFILTER='1' if kind=='no-filter' else '0')
        actual = fixture(f'v6-{kind}-{n}x{sources}',6,'updated',env)[0]['routes6']
        assert actual == indexed(rows, src + ['2001:db8:1::a/64'], kind=='no-filter')
table('hooks.csv', 'fixture event messages stdout_bytes ipcalc basename md5sum cut cat jshn env_fields env_bytes routes routes6 messages_sha256',hooks)

# ---- cost ----
# Guest syscall entries in the controlled part of the chain. Excludes real
# ubus, host wrappers, user hooks, client and all downstream subscribers.
def costs(binary):
    global q
    profiles = []
    terms = ['clone','execve','pipe2','wait4','mmap','munmap','brk','openat','read','write','writev']
    tests = [
        ('v4',4,'renew',v4),
        ('v4-offlink',4,'renew',dict(v4,router='198.51.100.1')),
        ('v4-classless-128',4,'renew',dict(v4,staticroutes=' '.join(
            f'198.51.{i}.0/24 192.0.2.1' for i in range(128)))),
        ('v6',6,'updated',v6),
        ('v6-empty',6,'ra-updated',{}),
        ('v6',6,'bound',v6),
        ('v6-all-32x4',6,'updated',dict(v6,
             PREFIXES=' '.join(f'2001:db8:{i+2}::/56,1200,2400' for i in range(3)),
             RA_ROUTES=' '.join(f'2001:db8:{i:x}::/64,fe80::1,1800,1024' for i in range(32))))]
    # Extra equivalence controls outside the base 36, including both
    # matching and non-matching IAID suffixes and an absent prefix.
    own = hashlib.md5(b'fixture0',usedforsecurity=False).hexdigest()[:8]
    controls = []
    for label,suffix in [('own',own),('other','00000000'),('absent',None)]:
        env = dict(v6,PREFIXES=v6['PREFIXES']+',class='+suffix if suffix else '')
        msg, a, _, _ = run_hook(6,'updated',**env)
        trial, b, _, _ = run_hook(6,'updated',lazy_iaid=True,**env)
        assert msg == trial and a['md5sum']==a['cut']==1
        assert b['md5sum']==b['cut']==int(suffix is not None)
        assert msg[0]['routes6']
        if suffix:
            assert (',class=' in str(msg[0]))==(label=='other')
        controls.append([label, a['md5sum'],b['md5sum'],sha(json.dumps(msg,sort_keys=True).encode())])
    table('iaid.csv','suffix md5_before md5_trial common_message_sha256',controls)
    assert re.fullmatch(r'[./_a-zA-Z0-9-]+', binary)
    runner = work/'trace-guest'
    for label,version,mode,values,lazy in ([(*t,False) for t in tests]+[(*t,True) for t in tests if t[1]==6]):
        control, = [r for r in hooks if (r[0],r[1])==(label,mode)]
        cases = []
        for iteration in range(2):
            trace_dir = Path(tempfile.mkdtemp(dir=work))
            runner.write_text("""#!/bin/sh
case "$3:$4:$5" in
    */jshn:*) part=jshn ;;
    *:sh:*/ipcalc.sh) part=ipcalc ;;
    *:sh:*/hook.sh) part=event ;;
    *) part=applet ;;
esac
exec """+'"'+binary+'" -d strace -D "' + str(trace_dir) + '/$part.$$" "$@"\n')
            runner.chmod(0o700)
            q = str(runner)
            try:
                msgs, calls, size, payloads = run_hook(version, mode, lazy_iaid=lazy, **values)
            finally:
                q = binary
            assert sha(json.dumps(msgs,sort_keys=True).encode())==control[-1]
            logs = list(trace_dir.iterdir())
            assert len(logs)==1+sum(calls.values()),(label,len(logs),calls)
            text = '\n'.join(p.read_text(errors='replace') for p in logs)
            operations = collections.Counter(re.findall(r'\b([a-z0-9_]+)\(',text))
            groups = ['event','applet','ipcalc','jshn']
            sizes = collections.Counter()
            for item in logs:
                part = item.name.split('.')[0]
                assert part in groups
                sizes[part] += len(re.findall(r'\bmmap\(',item.read_text(errors='replace')))
            assert sizes['event']>0 and sum(sizes.values())==operations['mmap']
            assert operations['execve'] == sum(calls.values())
            cases.append([len(logs),*(operations[k] for k in terms),*(sizes[k] for k in groups)])
        assert cases[0][:4] == cases[1][:4]
        profiles.extend([label,mode,'lazy' if lazy else 'original',i,*c] for i,c in enumerate(cases,1))
    table('guest.csv','fixture event path repeat instances '+' '.join(terms)+ ' event_mmap applet_mmap ipcalc_mmap jshn_mmap', profiles)
costs(q)

# ---- dynamic ----
# Exercise the default dynamic branch separately. Preserve ZONE at the
# user-hook boundary as an observation, but never run arbitrary hooks.
def dynamic():
    src = (R/'lib/netifd/dhcpv6.script').read_text().split('# user rules')[0]
    proto = work/'empty-proto'
    proto.mkdir()
    for family in ('dslite','464xlat','map'):
        assert 'lib/netifd/proto/' + family + '.sh' not in files
    src = src.replace('/lib/netifd/proto/', str(proto)+'/').replace('/proc/',str(work)+'/proc/')
    case = work/'dynamic'
    case.mkdir()
    assert os.readlink(R/'sbin/fw3') == 'fw4'
    helper = helpers/'fw3'
    helper.write_text("""#!/bin/sh
[ "$#" = 3 ] && [ "$1 $2 $3" = "-q network wan6" ] || exit 2
echo fw3 >>"$TRACE"
[ "$RESULT" = success ] || exit 1
echo demo
""")
    helper.chmod(0o700)
    stub = """ubus() {
    [ "$#" = 4 ] && [ "$1 $2 $3" = "call network.interface notify_proto" ] || exit 17
    printf '%s\\n' "$4"
}
"""
    hook = case/'event'
    hook.write_text(stub+src+'\nprintf "%s\\n" "$ZONE" > "$BOUNDARY"\n')
    trace,boundary = (case/k for k in ['calls','hook'])
    rows = []
    for mode,status,zone,aftr,requested,expected in [
        ('updated',1,'','',1,1),
        ('bound',1,'','',1,2),('ra-updated',1,'','',1,1),
        ('rebound',1,'','example.test',1,1),('unbound',1,'','',0,1),
        ('updated',1,'preset','',0,1),('updated',0,'','',1,1)]:
        trace.write_text('')
        env = dict(PATH=str(helpers), TRACE=str(trace), Q=q, R=str(R), INTERFACE='wan6',
            RESULT='success' if status else 'failure',DYNAMIC='1',
            BOUNDARY=str(boundary), ZONE=zone, AFTR=aftr, **v6)
        p = run(q,'-L',R,R/'bin/busybox','sh',hook,'fixture0',mode,env=env,timeout=60)
        assert not p.stderr
        msgs = [json.loads(v) for v in p.stdout.splitlines()]
        assert len(msgs)==expected
        lookups = trace.read_text().splitlines().count('fw3')
        assert requested == lookups
        seen = boundary.read_text().strip()
        assert seen == (zone or ('demo' if requested and status else ''))
        if not zone and mode != 'unbound':
            assert msgs[-1] == base6[0]  # lookup occurs AFTER notify_proto
        elif zone:
            assert msgs[-1]['data']['zone']==zone
        elif mode=='unbound':
            assert not msgs[0]['link-up']
        rows.append([mode,status if requested else '',zone, bool(aftr), len(msgs),lookups,
                     seen,sha(json.dumps(msgs,sort_keys=True).encode())])
    table('dynamic.csv','event mock_found preset_zone aftr messages fw3_request hook_zone messages_sha256',rows)
dynamic()

# ---- plan ----
def plan(n, mode):
    fake = work / (f'steer-{n}-{mode}')
    def put(path, text):
        p = fake / path
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
    for i in range(2):
        put(f'sys/bus/cpu/devices/cpu{i}/topology/core_id', str(i) + '\n')
    for dev, driver in [('eth0','mtk_soc_eth'),('wifi0','mt7915e')]:
        path = fake / 'sys/class/net' / dev / 'device'
        path.mkdir(parents=True)
        (path / 'driver').symlink_to('../' + driver)
        if dev == 'wifi0':
            put('sys/class/net/wifi0/phy80211/index', '0\n')
        for key in ['rps_cpus','rps_flow_cnt']:
            put('sys/class/net/' + dev + '/queues/rx-0/' + key, '0\n')
    names = ['napi/mtk_eth-6','napi/phy0-7','mt76-tx phy0','init-worker']
    for i in range(n):
        pid = 1000+i
        put(f'proc/{pid}/status', 'Name:\t' + (names[i] if i < 4 else 'user') + '\n')
        (fake / f'proc/{pid}/exe').symlink_to('./user')
    # Normal symlinks cannot yield the ENOENT of a kernel task in live procfs.
    # Return it via a deliberately absent sibling for exactly four tasks.
    s = (R / 'usr/libexec/network/packet-steering.uc').read_text()
    assert s.count('readlink(path);') == 1
    s = s.replace('readlink(path);',
        'readlink(int(basename(dirname(path))) < 1004 ? path + ".none" : path);')
    s = s.replace('/proc/', str(fake) + '/proc/').replace('/sys/', str(fake) + '/sys/')
    s = s.replace('system(', 'die(').replace('writefile(queue,', 'die(queue,')
    assert '/proc/' not in s.replace(str(fake) + '/proc/', '')
    src = fake / 'plan.uc'
    src.write_text(s)
    trace = fake / 'calls'
    r = run(q, '-L', R, '-d', 'strace','-D',trace,R / 'usr/bin/ucode',src,'-n',mode,
            env={'PATH':str(helpers)})
    decisions = r.stderr.decode().replace(str(fake), '').splitlines()
    calls = trace.read_text().splitlines()
    probes = sum('/proc/' in c and '/exe' in c and 'readlinkat(' in c for c in calls)
    task_reads = sum('/proc/' in c and '/status' in c and 'openat(' in c for c in calls)
    assert probes == n and task_reads == 7, (probes,task_reads,decisions)
    assert len(decisions) == 7 and sum('taskset ' in c for c in decisions) == 3, decisions
    assert all((fake / 'sys/class/net' / dev / 'queues/rx-0/rps_cpus').read_text() == '0\n'
               for dev in ['eth0','wifi0'])
    return [mode, n, probes, task_reads, ' ; '.join(decisions)]
plans = [plan(n,mode) for mode in ('0','1','2') for n in (32,128,512)]
for i in [0,3,6]:
    assert plans[i][-1] == plans[i+1][-1] == plans[i+2][-1]
table('steering.csv', 'mode proc_entries readlinks status_reads dry_run', plans)

# ---- uci ----
def transaction(style, size, count, binary):
    u = Path(tempfile.mkdtemp(dir=work))
    for folder in 'csx':
        (u / folder).mkdir()
    pkg = 'owrtdiscoverylab'
    config = u / 'c' / pkg
    base = "\nconfig basic 'test'\n" + ''.join(
        f"\toption k{i:03d} 'start-{i:04d}'\n" for i in range(size)) + '\n'
    config.write_text(base)
    actions = [f'set {pkg}.test.k{i:03d}=final-{i:04d}' for i in range(count)]
    commit = 'commit ' + pkg
    if style == 'serial':
        batches = [[v] for s in actions for v in (s, commit)]
    elif style == 'single':
        batches = [[*actions, commit]]
    elif style == 'one-process':
        batches = [[v for s in actions for v in (s, commit)]]
    elif style == 'once':
        batches = [[s] for s in [*actions,commit]]
    elif style == 'same':
        batches = [[s.replace('final-', 'start-') for s in actions] + [commit]]
    elif style == 'empty':
        batches = [[commit]]
    counts = collections.Counter()
    for lines in batches:
        trace = u / 'trace'
        guest = R / ('sbin/uci' if binary == 'rust' else 'usr/libexec/owrt-stock/sbin/uci')
        cmd = [q,'-L',R,'-d','strace','-D',trace,guest,'-c',u/'c','-C',u/'x','-t',u/'s']
        # Single commands use argv. Grouped commands go through the public batch interface.
        if len(lines) == 1:
            p = run(*cmd,*lines[0].split(),env={})
        else:
            p = run(*cmd,'batch',input=('\n'.join(lines)+'\n').encode(),env={})
        assert not p.stdout and not p.stderr, (style, binary, p.stderr)
        fds = {}
        for call in trace.read_text().splitlines():
            opened = re.search(r'openat\(AT_FDCWD,"([^"]+)",(.*)\) = (\d+)$', call)
            if opened:
                path,flags,fd = opened.groups()
                fds[fd] = path
                if any(k in flags for k in ('O_CREAT','O_WRONLY','O_RDWR')):
                    assert path.startswith(str(u)+'/'), call
                counts['opens'] += 1
            w = re.search(r'writev?\((\d+),.*\) = (\d+)$', call)
            if w:
                where = fds[w[1]]
                assert where.startswith((str(u/'c')+'/',str(u/'s')+'/')), where
                counts['config' if where.startswith(str(u/'c')+'/') else 'delta'] += int(w[2])
            for op in ('fsync','renameat','linkat','ftruncate','flock'):
                if ' '+op+'(' in call and call.endswith(' = 0'):
                    counts[op] += 1
            assert not re.search(r' (pwrite|sendfile|copy_file_range)',call), call
    final = config.read_text()
    expected = base
    if style not in ('same','empty'):
        for i in range(count):
            expected = expected.replace(f'start-{i:04d}', f'final-{i:04d}')
    assert final == expected, (binary, style, final[:100], expected[:100])
    assert not (u/'s'/pkg).exists() or not (u/'s'/pkg).read_bytes()
    assert len(list((u/'c').iterdir())) == 1
    if style not in ('same','empty'):
        assert counts['renameat'] == (count if style in ('serial','one-process') else 1)
        assert counts['config'] == len(base) * counts['renameat']
    return [binary,size,count,style,len(batches),len(base),
            *(counts[k] for k in 'config delta opens fsync renameat linkat ftruncate flock'.split()),sha(final.encode())]
# -t replaces the save dir, but the default read-only search path can survive.
# Require a fresh lab namespace for that package, even for this negative control.
assert not os.path.lexists('/tmp/.uci/owrtdiscoverylab')
transactions = [transaction(style,size,8,binary) for size in (32,256)
                for binary in ('rust','recovery')
                for style in ('serial','one-process','once','single','same','empty')]
table('transactions.csv', 'binary options sets_requested style launches initial_bytes config_write delta_write successful_opens fsync renameat linkat ftruncate flock final_sha256',transactions)

# ---- s4 ----
# Execute the actual file reconciliation, NEVER the live radio reconciliation.
def s4():
    for k in ('wireless','firewall'):
        assert not os.path.lexists('/tmp/.uci/' + k)
    u = work / 's4'
    for d in ['config','delta','override','trace']:
        (u/d).mkdir(parents=True)
    env = dict(PATH=str(helpers), TRACE=str(u/'calls'), Q=q, R=str(R), U=str(u))
    wrapper('awk','bin/busybox" "awk')
    cli = helpers / 'uci'
    cli.write_text("""#!/bin/sh
echo uci >>"$TRACE"
exec "$Q" -L "$R" -d strace -D "$U/trace/$$" "$R/sbin/uci" -c "$U/config" -C "$U/override" -t "$U/delta" "$@"
""")
    cli.chmod(0o700)
    src = (R/'etc/init.d/owrt-s4').read_text().split('find_active_5g_conf()')[0]
    src = src.replace('/etc/owrt-s4.conf',str(u/'s4.conf')).replace('/etc/modules.d/mt7915e',str(u/'module'))
    assert 'apply_live' not in src and '/sys/' not in src
    (u/'sync').write_text(src + '\nload_conf\nsync_config_files\n')
    (u/'s4.conf').write_bytes((R/'etc/owrt-s4.conf').read_bytes())
    (u/'module').write_bytes((R/'etc/modules.d/mt7915e').read_bytes())
    f, w = u/'config/firewall', u/'config/wireless'
    f.write_text("\nconfig defaults\n\toption flow_offloading '0'\n\toption flow_offloading_hw '0'\n\n")
    lite = "\nconfig wifi-device 'radio0'\n\toption band '2g'\n\n"
    w.write_text(lite + "config wifi-device 'radio1'\n\toption band '5g'\n\tlist hostapd_options 'keep=on'\n\n")
    rows = []
    for phase in ('configure','repeat-1','repeat-2','drift','guard-hit','guard-miss','no-5g'):
        if phase in ('drift','guard-miss'):
            w.write_text(w.read_text().replace('cwmax=255','cwmax=511'))
        if phase=='no-5g':
            w.write_text(lite)
        before = (f.read_bytes(),w.read_bytes(),(u/'module').read_bytes())
        (u/'calls').write_text('')
        path = u/'trace'
        # Narrow oracle: two exact canonical packages, no deltas, no other
        # writers, known desired state. Not a general UCI equivalence test.
        skip = False
        if phase.startswith('guard-'):
            probe = run(cli,'batch',input=b'changes firewall\nchanges wireless\n',env=env)
            skip = not probe.stdout and not probe.stderr and before==stable
            assert skip == (phase=='guard-hit')
        if not skip:
            p = run(q,'-L',R,R/'bin/busybox','sh',u/'sync',env=env)
            assert not p.stdout and not p.stderr, (p.stdout,p.stderr)
        calls = (u/'calls').read_text().splitlines().count('uci')
        logs = list(path.iterdir())
        assert len(logs) == calls
        trace = '\n'.join(x.read_text() for x in logs)
        path.rename(u/phase)
        path.mkdir()
        after = (f.read_bytes(),w.read_bytes(),(u/'module').read_bytes())
        assert b"flow_offloading_hw '1'" in after[0] and after[2] == b'mt7915e wed_enable=1\n'
        if phase != 'no-5g':
            assert all(after[1].count(k)==1 for k in
                (b'keep=on', b'aifs=4', b'cwmin=31', b'cwmax=255', b"tx_queue_data2_burst '0'"))
        if phase=='configure':
            stable = after
        elif phase=='no-5g':
            assert w.read_text()==lite
        else:
            assert after == stable
        if phase.startswith('repeat'):
            assert before == after
        renames = [c for c in trace.splitlines() if ' renameat(' in c and c.endswith(' = 0')]
        assert all(str(u/'config')+'/' in c for c in renames)
        fw, radio = [sum('/'+k+'"' in c for c in renames) for k in ('firewall','wireless')]
        syncs = len(re.findall(r' fsync\(\d+\) = 0',trace))
        rows.append([phase,calls,fw,radio,syncs, int(before!=after), len(after[0]),len(after[1]),
                     sha(after[1])])
    assert [r[1:6] for r in rows] == [
        [14,1,1,2,1],[15,0,1,1,0],[15,0,1,1,0],[15,0,1,1,1],
        [1,0,0,0,0],[16,0,1,1,1],[5,0,0,0,0]]
    table('s4.csv', 'phase uci_launches fw_rename radio_rename fsync changed fw_bytes radio_bytes radio_sha256',rows)
s4()

# ---- ui ----
# Execute SHA-pinned JS load methods in an isolated Node process with
# stubbed RPC + UCI. No DOM, HTTP, credentials or activation of oneshot().
scripts = R/'www/luci-static/resources/view/status'
panels = ['10_system','11_upgrades','20_memory','25_storage']
modules = [(scripts/'index.js').read_text()] + [(scripts/'include'/(n+'.js')).read_text() for n in panels]
js = r"""
const vm = require('node:vm'), assert = require('node:assert/strict');
const sources = JSON.parse(require('node:fs').readFileSync(0,'utf8'));
async function tick(first, hidden, share, epoch) {
  const calls = [], cache = new Map(), uci = [];
  function request(key) { calls.push(key); return Promise.resolve({key,epoch}); }
  const ctx = vm.createContext({
    _:s=>s, baseclass:{extend:x=>x}, view:{extend:x=>x},
    L:{resolveDefault:(p,d)=>p.catch(()=>d),bind:(f,a,...b)=>f.bind(a,...b)},
    uci:{load:async k=>{uci.push(k);return {k};}},
    rpc:{declare:({object,method})=>(...args)=>{
      assert.equal(args.length,0);
      const key=object+'.'+method;
      if (!share || !['system.board','system.info'].includes(key)) return request(key);
      if (!cache.has(key)) cache.set(key,request(key));
      return cache.get(key);
    }}
  }, {codeGeneration:{strings:false,wasm:false}});
  const [index,...inc]=sources.map(src=>vm.runInContext('(function(){'+src+'\n})()',ctx,{timeout:1000}));
  for (const i of hidden) inc[i].hide=true;
  const rows=await index.invokeIncludesLoad(inc,first);
  assert(!inc.some(i=>i.failed));
  return {calls,uci,rows:JSON.stringify(rows)};
}
(async()=>{
  const results=[];
  for(const [name,first,hidden] of [['first',true,[1,2,3]],['shown',false,[]],['one',false,[1,2,3]]]) {
    const a=await tick(first,hidden,false,1),b=await tick(first,hidden,true,1);
    assert.deepEqual(a.uci,b.uci);
    assert.equal(a.rows,b.rows);
    assert.notEqual(b.rows,(await tick(first,hidden,true,2)).rows);
    assert.equal(a.calls.length,name=='one'?4:8);
    assert.equal(b.calls.length,name=='one'?4:5);
    results.push([name,a.calls.join(' '),b.calls.join(' '),a.uci.join(' ')]);
  }
  console.log(JSON.stringify(results));
})().catch(err=>{console.error(err);process.exit(1);});
"""
r = run('node','--permission','-e',js,input=json.dumps(modules).encode(),timeout=20,env={'PATH':os.environ['PATH']})
table('luci.csv','view baseline proposed uci_loads',json.loads(r.stdout))

# ---- logpages ----
# Space-only model of sealed pages in a logical ring; no daemon timing.
import zlib
def sealed(kind):
    cap, page, stride = 2048*1024, 4096, 164
    rng = random.Random(17)
    logical = bytearray(cap)
    offsets = []
    for i in range(cap//stride):
        if kind == 'opaque':
            data = rng.randbytes(128).replace(b'\x00', b'\x01')
        elif kind == 'distinct':
            data = rng.randbytes(64).hex().encode()
        elif kind == 'mixed' and i % 4:
            data = (f'fixture status: slot={i%32} seq={i} ' + rng.randbytes(32).hex()).encode().ljust(128,b' ')
        else:
            data = b'fixture recurring link update'.ljust(128,b' ')
        row = struct.pack('<IIIIQ8x',129,i,5,1,1000*i) + data + bytes(4)
        offsets.append(i*stride)
        logical[i*stride:(i+1)*stride] = row
    chunks = [logical[j:j+page] for j in range(0,cap,page)]
    blocks = []
    for raw in chunks[:-1]:
        packed = zlib.compress(raw,1)
        blocks.append(packed if len(packed)<page else raw)
    blocks.append(chunks[-1])
    unpacked = b''.join(zlib.decompress(b) if len(b)<page else b for b in blocks)
    assert unpacked==logical and all(unpacked[o:o+stride]==logical[o:o+stride] for o in reversed(offsets))
    total = sum(map(len,blocks)) + 8*len(blocks)
    return [kind,len(offsets),cap,total,cap-total,4*len(offsets),sum(len(b)<page for b in blocks)]
table('log-model.csv','traffic entries arena modeled_bytes raw_saving common_offset_bytes sealed_pages',
      [sealed(k) for k in ('repeated','mixed','distinct','opaque')])

# ---- model ----
# Transcribed device inputs (D), NOT new device runs. See evidence.md.
T, busy = 160440, 4755.6
samples = [('hostapd',800,1936419,3868),('napi/phy0-7',677.2,0,0),
           ('napi/phy0-12',143.2,0,0),('napi/phy0-10',92.1,0,0),
           ('napi/mtk_eth-6',79.3,0,0),('mt76-tx phy0',56.3,0,0),
           ('netifd',50.6,177564,1240),('dnsmasq',34.9,968,2788),
           ('wpa_supplicant',23,381,3156),('odhcpd',20.6,402777,848)]
def pct(item,denom):
    return round(item/denom*100,5)
rest = round(busy-sum(v[1] for v in samples),2)
table('cpu.csv','row cpu_s minflt rss_KiB ms_per_s busy_pct dual_pct',[
    (k,cpu,faults,rss,round(cpu*1000/T,5),pct(cpu,busy),pct(cpu,2*T))
    for k,cpu,faults,rss in samples+[('unassigned',rest,'',''),('total',busy,'','')]])
# Per 300 s. One event consumes one original helper launch OR command,
# not one fork/scheduling event. Baseline S4 excluded from recurring budget.
def opportunity(n4,n6,p):
    return {'v4':6*n4,'v6':5*n6,'steer':5*p}
scenarios = [('quiet',10,1,1),('mixed',10,25,8),('churn',10,100,60)]
cases = []
for case,n4,n6,p in scenarios:
    bins = opportunity(n4,n6,p)
    combined = bins['v4']+bins['v6']
    n = sum(bins.values())
    for name,value in [*bins.items(),('both-hooks',combined),('all',n)]:
        cases.append((case,n4,n6,p,name,value,pct(value,n),round(value*1.289/300,6)))
table('scenarios.csv','case v4 v6 plan candidate launch_slots share_pct equiv_ms_per_s',cases)
def delta(seq):
    a,b,c,d=seq
    return round((a+d-b-c)/2,6)
result = {
    'D_E1_hostapd_ms_s':delta([5.33,1.67,1,5.67]),
    'D_E1_faults_s':delta([13.3,2.3,1.5,12]),
    'D_E1_IPI1_s':delta([342.4,194.2,98.9,174.5]),
    'D_E1_ctxt_s':delta([994,921.6,671.6,1129.7]),
    'D_E2_cpu_ms_per_1000_dumps':delta([160.18,144.21,157.32,157.23]),
    'D_E2_faults_per_1000_dumps':delta([1187,243,243,1187]),
    'D_E4_faults_per_35s':delta([139,1,0,154]),
    'D_E6_total_forks_per_65s_not_attributed':delta([160,69,130,323]),
    'scenario_conntrack_increment_MiB':{n:(32768-15360)*n/1048576 for n in (256,512,1024)}
}
save('deltas.json',result)

# ---- front ----
# Exhaust the 2^3-1 portfolios without optimizing an arbitrary weighted score.
frontier = []
for case,n4,n6,p in scenarios:
    for definition, bins in [
            ('actions', opportunity(n4,n6,p)),
            ('without-ubus-cli', {'v4':5*n4,'v6':4*n6,'steer':5*p})]:
        n = sum(bins.values())
        for size in (1,2,3):
            sets = [(sum(bins[k] for k in subset), subset)
                    for subset in itertools.combinations(bins,size)]
            top = max(x for x,_ in sets)
            for x,subset in sets:
                frontier.append([case,definition,size,'+'.join(subset),x,n,pct(x,n),int(x==top)])
table('frontier.csv','case definition targets portfolio slots total share_pct best_at_size',frontier)

# ELF mapping envelopes. p_filesz of X-bearing segments includes data;
# p_memsz-p_filesz is virtual zero-fill, not a resident byte count.
programs = []
for k in sorted(native):
    blob = files[k].read_bytes()
    assert blob[:6]==b'\x7fELF\x02\x01'
    et = struct.unpack_from('<H',blob,16)[0]
    ph = struct.unpack_from('<Q',blob,32)[0]
    step,count = struct.unpack_from('<HH',blob,54)
    assert step==56
    headers=[struct.unpack_from('<IIQQQQQQ',blob,ph+i*step) for i in range(count)]
    loads=[x for x in headers if x[0]==1]
    assert loads and not any(x[0]==3 for x in headers)
    sizes=[sum(x[5] for x in loads if x[1]&flag) for flag in (1,2)]
    zero=sum(x[6]-x[5] for x in loads)
    programs.append([k,sha(blob),len(blob),{2:'EXEC',3:'DYN'}[et],len(loads),*sizes,zero,
                     sum(x[5] for x in headers if x[0]==0x6474e550)])
table('elf.csv','path sha256 bytes type load_segments x_filesz w_filesz zero_fill eh_frame_hdr',programs)
assert sum(x[2] for x in programs)==11047761

# ---- checkfield ----
def fakeproc(i):
    base = work / ('test'+str(i))
    proc = base / 'proc'
    proc.mkdir(parents=True)
    (proc/'uptime').write_text(str(100+i*10)+' 42\n')
    (proc/'stat').write_text(f'cpu  {100+i*60} 0 {70+i*30} {100+i*1900} 0 0 {10+i*10} 0 2 0\nintr {17+i} 8 9\nctxt {16+50*i}\nprocesses {100+5*i}\n')
    (proc/'meminfo').write_text('MemTotal: 239024 kB\nMemAvailable: 91100 kB\nSlab: 29012 kB\n')
    for pid,comm,started,user in [(1,'procd',1,10+10*i),(2,'mt76-tx phy0',23,20+40*i),
            (3,'name ) x',25,5+i*5),(4,'unknown',28+i,29999),(8+i,'temp',40,9999)]:
        path = proc / str(pid)
        path.mkdir()
        tail = ['S']+['0']*23
        for field,value in {10:100+2*i,14:user,15:1,16:40+4*i,22:started,24:12}.items():
            tail[field-3] = str(value)
        (path/'stat').write_text(f'{pid} ({comm}) '+' '.join(tail)+'\n')
        (path/'status').write_text('VmHWM: 52 kB\nRssAnon: 24 kB\nRssFile: 24 kB\n')
        (path/'smaps_rollup').write_text('Pss: 32 kB\n')
    script = base / 'collect'
    script.write_text(collector)
    p = run(q,'-L',R,R/'bin/busybox','sh',script,base,env={'DETAIL':'1'})
    assert not p.stderr and b'name ) x' not in p.stdout
    return p.stdout.decode()
x0,x1 = fakeproc(0),fakeproc(1)
stats0, procs0 = parse_capture(x0)
assert procs0[(2,23,'mt76-tx')][-6:] == [12,52,24,24,None,32]
test_delta = compare(x0,x1,100)
assert test_delta['busy_ms_s']==100 and test_delta['residual_ms_s']==45
assert test_delta['stable_only']['mt76-tx']['cpu_ms_s']==40
assert (test_delta['matched'],test_delta['appeared'],test_delta['gone']) == (3,2,2)
print('Two synthetic snapshots: 3 stable tasks, 2 arrivals/departures; residual verified.')

# Check the documented interfaces, not just the internal functions.
if '__file__' in globals() and Path(__file__).is_file():
    entry = [sys.executable,'-I',str(Path(__file__).resolve())]
    assert run(*entry,'collector').stdout.decode()==collector
    before, after = work/'before', work/'after'
    before.write_text(x0)
    after.write_text(x1)
    assert json.loads(run(*entry,'compare',before,after,'100').stdout)==test_delta
    assert subprocess.run([*entry,'compare',after,before,'100'],capture_output=True).returncode

# ---- pack ----
def group(*paths):
    return sorted(f for f, p in files.items() if not p.is_symlink() and
                  any(f == a or f.startswith(a + '/') for a in paths))
groups = {
    'control-11': sorted(native),
    'rollback': group('usr/libexec/owrt-stock'),
    'wifi-firmware': group('lib/firmware/mediatek'),
    'modules': group('lib/modules'),
    'www': group('www'),
    'zh': group('usr/lib/lua/luci/i18n'),
    'ucode-sources': sorted(f for f in files if f.endswith(('.uc','.ut'))),
    'ppp': group('usr/sbin/pppd', 'usr/lib/pppd', 'lib/netifd/proto/ppp.sh'),
    'dhcp-hooks': group('lib/netifd/dhcp.script', 'lib/netifd/dhcpv6.script'),
    'packet-plan': group('etc/init.d/packet_steering','usr/libexec/network/packet-steering.uc'),
    'wireless-scripts': group('usr/share/hostap', 'usr/share/ucode/wifi', 'lib/netifd/wireless'),
    'rc': group('etc/init.d'),
    'dispatch': group('bin/ubus','usr/bin/jsonfilter','usr/bin/jshn','usr/share/libubox/jshn.sh'),
    'plugins': group('usr/lib/rpcd', 'usr/lib/uhttpd_ubus.so'),
    'recovery-fw4': group('usr/share/firewall4','usr/share/ucode/fw4.uc'),
    'crypto-safexcel': sorted(f for f in files if f.endswith('/crypto_safexcel.ko') or 'eip197' in f),
}
for f in sorted(native) + ['usr/sbin/wpad','usr/sbin/odhcp6c','usr/sbin/dropbear',
        'bin/busybox','usr/lib/libnftables.so.1.1.0','usr/lib/libucode.so.20230711']:
    groups[f] = [f]
def pack(name):
    src = S if name == 'stock' else R
    algorithm = 'zstd' if name.startswith('zstd') else 'xz'
    block = '131072' if name.endswith('-128k') else '262144'
    target = work / (name.replace('/', '-') + '.img')
    cut = groups.get(name, [])
    assert not (name in groups and not cut), name
    run('mksquashfs', src, target, '-comp', algorithm, '-b', block, '-noappend',
        '-no-xattrs', '-all-root', '-all-time', '0', '-mkfs-time', '0', '-processors', '1',
        '-nopad', '-quiet', '-no-progress', *(['-e', *cut] if cut else []))
    buf = target.read_bytes()
    assert struct.unpack_from('<Q', buf, 40)[0] == len(buf)
    if cut:
        verify = run('unsquashfs', '-ls', target).stdout.decode().splitlines()
        assert all('squashfs-root/' + f not in verify for f in cut)
        target.unlink()
    return name, len(cut), sum(files[f].stat().st_size for f in cut), len(buf), sha(buf)
with ThreadPoolExecutor(3) as executor:
    maps = list(executor.map(pack, ['xz','aa','stock','zstd','xz-128k','zstd-128k',*groups]))
assert maps[0][1:] == maps[1][1:]
table('compression.csv', 'trial files_removed bytes_removed bytes_used saving_vs_xz sha256',
      [(*r[:4], maps[0][3]-r[3], r[4]) for r in maps])
print('Validated leave-out trials', len(groups), flush=True)
# Process CPU time for a complete single-worker user-space decode+extract.
def readback(method, verify):
    path = work / 'unpack'
    begin = resource.getrusage(resource.RUSAGE_CHILDREN)
    run('unsquashfs', '-processors', '1', '-no-xattrs', '-no-progress',
        '-d', path, work / (method + '.img'))
    finish = resource.getrusage(resource.RUSAGE_CHILDREN)
    elapsed = (finish.ru_utime + finish.ru_stime - begin.ru_utime - begin.ru_stime)
    if verify:
        dst = tree(path)
        assert dst.keys() == files.keys()
        for f, p in dst.items():
            assert p.is_symlink() == files[f].is_symlink()
            if p.is_symlink():
                assert os.readlink(p) == os.readlink(files[f])
            else:
                assert p.read_bytes() == files[f].read_bytes()
    shutil.rmtree(path)
    return round(elapsed * 1000, 3)
for method in ('xz','zstd','xz-128k','zstd-128k'):
    readback(method, True)
pairs = [(i,method,readback(method, False)) for i in range(10)
         for method in (('xz','zstd') if i % 2 == 0 else ('zstd','xz'))]
table('decode.csv', 'pair codec child_cpu_ms', pairs)

# ---- end ----
assert len(hooks)==36 and len(transactions)==24 and len(plans)==9
for path in out.glob('*.csv'):
    rows = list(csv.reader(path.open()))
    assert rows and all(len(r)==len(rows[0]) for r in rows), path
    assert not any(c.strip().startswith(('=','+','-','@')) for r in rows for c in r
                   if c and not re.fullmatch(r'-?[0-9.]+',c)), path
print('All offline controls passed. Results:',out)
```
