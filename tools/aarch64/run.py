"""One-command reproduction, Linux x86_64. See docs/reviews/aarch64/README.md."""
import argparse
import csv
import hashlib
import os
from pathlib import Path
import subprocess as sp
import tempfile

import atlas
import measure


LAB = Path(__file__).resolve().parent
DATA = LAB.parents[1] / 'docs/reviews/aarch64/data'
IMAGE = 'openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin'
RELEASE = 'https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/'
OFFICIAL = 'https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/'
IMAGES = {
    'v041.bin': (RELEASE + IMAGE, 'e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38'),
    'stock.bin': (OFFICIAL + IMAGE, '286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043'),
    'manifest.json': (RELEASE + 'manifest.json', '9097f1ce76206d523467f363e4e4d60ee78e349e03253564a53168d31e301a46'),
}
REQUIRED = ('musl-', 'libnl-tiny-', 'ucode-', 'zlib-', 'odhcp6c-', 'procd-', 'hostapd-')


def sha(path):
    with path.open('rb') as fp:
        return hashlib.file_digest(fp, 'sha256').hexdigest()


def acquire(cache, offline, filename, url, expected):
    path = cache / filename
    if not path.exists():
        if offline:
            raise FileNotFoundError(path)
        # Exclusive temporary destination; publish only a verified download.
        with tempfile.NamedTemporaryFile(dir=cache) as tmp:
            sp.run(['curl', '-q', '--proto', '=https', '--proto-redir', '=https', '-fsSL',
                    '--retry', '2', '--max-time', '300', url, '-o', tmp.name], check=True)
            assert sha(Path(tmp.name)) == expected, filename
            os.link(tmp.name, path)
    assert sha(path) == expected, filename
    return path


def verify(out, fast):
    # Whole-program QEMU counts vary with environment, ASLR and hash seeds.
    # Require the expected rows; never bless precise totals or wall times.
    expected = 'activation constructor edges guest leaves linked negative objects packages shape streams'
    for ref in [DATA / (name + '.tsv') for name in expected.split()]:
        if ref.name == 'shape.tsv' and fast:
            continue
        if ref.name == 'activation.tsv':
            def coverage(p):
                with p.open() as fp:
                    records = list(csv.DictReader(fp, delimiter='\t'))
                profiles = []
                for item in records:
                    calls = int(item['returns'])
                    body = int(item['guest_in_leaf'])
                    total = int(item['guest_total'])
                    assert 0 <= calls <= body < total and bool(calls) == bool(body)
                    modeled = item['asm_model']
                    if modeled != '-':
                        assert calls <= int(modeled) < total
                    profiles.append((item['client'], item['leaf'], bool(calls), modeled != '-'))
                return profiles
            assert coverage(ref) == coverage(out / ref.name)
        else:
            assert ref.read_bytes() == (out / ref.name).read_bytes(), ref.name
    receipts = (DATA / 'SHA256SUMS').read_text().splitlines()
    assert len(receipts) == 8
    for line in receipts:
        want, name = line.split()
        if fast and name.startswith('sources-by-'):
            continue
        assert want == sha(out / name), name
    print('Matched committed tables and raw ledger digests (activation coverage only).')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--sdk', type=Path, required=True, help='Filogic SDK toolchain directory')
    parser.add_argument('--cache', type=Path, required=True, help='input cache, populated if missing')
    parser.add_argument('--out', type=Path, required=True, help='new output directory')
    parser.add_argument('--offline', action='store_true', help='fail on a missing cache entry')
    parser.add_argument('--fast', action='store_true', help='skip general source census only')
    args = parser.parse_args()
    if not __debug__ or not os.geteuid():
        raise SystemExit('Run as an ordinary unprivileged user with Python assertions enabled.')
    os.environ['LC_ALL'] = 'C'
    sdk, cache, out = (p.resolve() for p in (args.sdk, args.cache, args.out))
    cache.mkdir(parents=True, exist_ok=True)
    out.mkdir(parents=True, exist_ok=False)
    images = {name: acquire(cache, args.offline, name, *spec) for name, spec in IMAGES.items()}
    with (LAB / 'sources.tsv').open() as fp:
        pins = list(csv.DictReader(fp, delimiter='\t'))
    assert len(pins) == len({row['archive'] for row in pins}) == 47
    archives = []
    for pin in pins:
        name, recipe = pin['archive'], pin['recipe']
        if args.fast and not name.startswith(REQUIRED):
            continue
        url = ('https://codeload.github.com/' + recipe.replace('@', '/tar.gz/') if '@' in recipe
               else 'https://sources.openwrt.org/' + name)
        archives.append(acquire(cache, args.offline, name, url, pin['sha256']))
    with tempfile.TemporaryDirectory() as work:
        tmp = Path(work).resolve()
        root, stock = atlas.unpack(images, tmp)
        atlas.inventory(root, stock, images['manifest.json'], out)
        measure.experiment(archives, tmp, sdk, root, out)
        measure.applications(root, tmp, out)
        measure.streams(archives, tmp, sdk, root, out)
    if not args.fast:
        import shapes
        shapes.build(archives, out)
    verify(out, args.fast)


if __name__ == '__main__':
    main()
