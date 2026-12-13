"""Reproducible *shape* inventory, not semantic review or a target build."""
import contextlib
import csv
import hashlib
import subprocess
import tarfile

from tree_sitter import Language, Parser, Query, QueryCursor
import tree_sitter_c


GRAMMAR = Language(tree_sitter_c.language())
PARSER = Parser(GRAMMAR)
FUNCTIONS = Query(GRAMMAR, "(function_definition) @func")
PARTS = Query(GRAMMAR, """
    [(for_statement) (while_statement) (do_statement)] @loop
    (call_expression) @call
    (subscript_expression) @subscript
    [(if_statement) (switch_statement) (conditional_expression)] @choice
    (gnu_asm_expression) @asm
""")
# Exact roots, before patching/configuring. Count even out-of-scope C/H and .S.
ROOTS = {
    'linux': ('arch/arm64/', 'crypto/', 'kernel/', 'lib/', 'mm/', 'net/',
              'security/', 'fs/squashfs/', 'fs/ubifs/', 'drivers/crypto/',
              'drivers/net/ethernet/mediatek/', 'drivers/net/phy/', 'drivers/mtd/',
              'drivers/thermal/', 'drivers/hwmon/', 'drivers/pinctrl/mediatek/'),
    'backports': ('net/mac80211/', 'net/wireless/', 'include/net/', 'include/linux/'),
    'u-boot': ('lib/', 'boot/', 'env/', 'tools/'),
    'openwrt': ('package/system/mtd/', 'package/utils/fitblk/', 'package/utils/px5g-mbedtls/',
                'target/linux/mediatek/', 'target/linux/generic/files/'),
    'luci': ('libs/rpcd-mod-luci/', 'libs/rpcd-mod-rrdns/', 'contrib/package/ucode-mod-html/',
             'modules/luci-base/src/', 'modules/luci-mod-status/src/'),
}


@contextlib.contextmanager
def archive(path):
    if path.name.endswith('.zst'):
        with subprocess.Popen(['zstd', '-qdc', path.resolve()], stdout=subprocess.PIPE) as z:
            with tarfile.open(fileobj=z.stdout, mode='r|') as t:
                yield t
            z.stdout.read()
            if z.wait():
                raise RuntimeError(path)
    else:
        with tarfile.open(path, 'r|*') as t:
            yield t


def functions(root):
    found = QueryCursor(FUNCTIONS).captures(root).get('func', [])
    for f in sorted(found, key=lambda n: (n.start_byte, n.end_byte)):
        name = f.child_by_field_name('declarator')
        while name and name.type != 'identifier':
            name = name.child_by_field_name('declarator')
        scope = f.child_by_field_name('body') or f
        parts = QueryCursor(PARTS).captures(scope)
        counts = [len(parts.get(k, [])) for k in ('loop', 'call', 'subscript', 'choice', 'asm')]
        clean = not f.has_error and name is not None
        screen = clean and counts[0] and not counts[1] and not counts[4]
        yield [f.start_point.row + 1, f.end_point.row + 1,
               name.text.decode(errors='replace') if name else '?',
               int(not clean), *counts, int(bool(screen))]


def writer(fp, fields):
    w = csv.writer(fp, delimiter='\t', lineterminator='\n')
    w.writerow(fields.split())
    return w


def build(archives, out):
    with (out / 'sources-by-function.tsv').open('w', newline='') as f, \
         (out / 'sources-by-file.tsv').open('w', newline='') as g, \
         (out / 'shape.tsv').open('w', newline='') as h:
        fn = writer(f, 'archive file first last symbol partial loops calls subscripts choices asm screen')
        files = writer(g, 'archive file bytes status definitions partial screen')
        summary = writer(h, 'archive C_H selected syntax_errors assembly_files definitions partial loops_in_def screened')
        for path in archives:
            kind = next((k for k in ROOTS if path.name.startswith(k + '-')), None)
            n = selected = errors = assembly = definitions = partial = loops = screen = 0
            with archive(path) as t:
                for member in t:
                    if not member.isfile():
                        continue
                    rel = member.name.removeprefix('./').partition('/')[2]
                    prefix = [path.name, rel]
                    if rel.endswith(('.s', '.S')):
                        assembly += 1
                        files.writerow([*prefix, member.size, 'asm', '', '', ''])
                        continue
                    if not rel.endswith(('.c', '.h')):
                        continue
                    n += 1
                    if kind and not rel.startswith(ROOTS[kind]):
                        files.writerow([*prefix, member.size, 'outside', '', '', ''])
                        continue
                    selected += 1
                    root = PARSER.parse(t.extractfile(member).read()).root_node
                    count = bad = hits = 0
                    for row in functions(root):
                        fn.writerow([*prefix, *row])
                        count += 1
                        bad += row[3]
                        loops += row[4]
                        hits += row[-1]
                    files.writerow([*prefix, member.size, 'parse-errors' if root.has_error else 'parsed', count, bad, hits])
                    errors += int(root.has_error)
                    definitions += count
                    partial += bad
                    screen += hits
            summary.writerow([path.name, n, selected, errors, assembly, definitions, partial, loops, screen])
            h.flush()
            print(path.name, selected, definitions, screen, flush=True)
    for name in ('sources-by-function.tsv', 'sources-by-file.tsv'):
        with (out / name).open('rb') as fp:
            print(name, hashlib.file_digest(fp, 'sha256').hexdigest())
