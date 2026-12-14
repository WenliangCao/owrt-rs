"""Prepare a disposable Oracle namespace payload. No package installation."""
import hashlib
import shutil
import sys
from pathlib import Path

src, image, out = map(Path, sys.argv[1:])
out.mkdir()
sys.path.insert(0, str(src/'packaging/validation'))
from apk_profile import selector, BACKUP, SELECTOR


def digest(f):
    return hashlib.sha256(f.read_bytes()).hexdigest()


def put(f, dest):
    t = out/dest
    t.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(f, t)
    t.chmod(0o755)
    return t


for name in ['ubusd', 'rpcd', 'netifd', 'procd', 'uci']:
    put(src.parent/'bin'/(name+'-rs'), 'sbin/'+name)
server = put(src.parent/'suite/httpd-rs', 'usr/sbin/uhttpd')
uci = digest(out/'sbin/uci')
for name in ('validate_data', 'kmodloader'):
    put(image/'sbin'/name, BACKUP.with_name(name))
selector(out, image, uci)
selector(out, image, uci, live=Path('sbin/kmodloader'), backup=BACKUP.with_name('kmodloader'),
         action=SELECTOR.with_name('owrt-select-kmodloader'), label='kmodloader',
         providers=('libubox.so.20260213', 'libgcc_s.so.1', 'libc.so'))
for name, live in [('cgi-io','usr/libexec/cgi-io'), ('uclient','bin/uclient-fetch'),
                   ('fwtool','usr/bin/fwtool'), ('ujail','sbin/ujail')]:
    store = 'usr/libexec/owrt-'+name+'/'
    stock = put(image/live, store+'stock')
    native = server
    if name == 'ujail':
        native = put(src.parent/'bin/ujail-rs', store+'native')
    if name == 'fwtool':
        native = put(src/'components/fwtool/target/aarch64-unknown-linux-musl/release/fwtool', store+'native')
    body = (src/'packaging'/name/'select.in').read_text()
    for k, v in dict(STOCK=digest(stock), NATIVE=digest(native), SOURCE='usr/sbin/uhttpd',
                     C_SHA=digest(stock), RUST_SHA=digest(native), LIBC=digest(image/'lib/libc.so'),
                     LIBGCC=digest(image/'lib/libgcc_s.so.1')).items():
        body = body.replace('@'+k+'@', v)
    f = out/'usr/sbin'/('owrt-select-'+name)
    f.write_text(body)
    f.chmod(0o755)
for f in sorted(out.rglob('*')):
    if f.is_file():
        print(digest(f), f.relative_to(out))
