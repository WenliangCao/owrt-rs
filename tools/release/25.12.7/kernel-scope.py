#!/usr/bin/env python3
"""Intersect the complete upstream Linux delta with *actual* .7 ARM Kbuild dependencies.

Build observation, not proof of hardware execution. No access outside the
named kernel tree and no host/build absolute paths in the output.
"""
import argparse
import collections
import csv
import gzip
import hashlib
import io
import json
from pathlib import Path
import re
import tempfile


def read_edges(kernel, paths):
    edges = collections.defaultdict(set)
    objects = set()
    for fp in kernel.rglob('.*.o.cmd'):
        if fp.is_symlink() or not fp.is_file():
            continue
        obj = str(fp.parent.relative_to(kernel) / fp.name[1:-4])
        dep = False
        for line in fp.read_text(errors='replace').splitlines():
            m = re.match(r'^source_[^ ]+\s*:=\s*(\S+)', line)
            if m:
                tokens = [(m[1], 'source')]
                objects.add(obj)
            elif re.match(r'^deps_[^ ]+\s*:=', line):
                dep = line.endswith('\\')
                continue
            elif dep:
                tokens = [(word, 'include') for word in line.split() if word != '\\']
                dep = line.endswith('\\')
            else:
                continue
            for path, how in tokens:
                prefix = str(kernel) + '/'
                if path.startswith(prefix):
                    path = path[len(prefix):]
                elif path.startswith('$(srctree)/'):
                    path = path[len('$(srctree)/'):]
                while path.startswith('./'):
                    path = path[2:]
                if path in paths:
                    edges[path].add((how, obj))
    return objects, edges


def scope(kernel, ledger, out):
    if not (kernel/'.config').is_file() or not (kernel/'arch/arm64').is_dir():
        raise ValueError('not the configured ARM64 product kernel tree')
    with gzip.open(ledger,'rt') as fp:
        rows = list(csv.DictReader(fp,delimiter='\t'))
    obs, edges = read_edges(kernel, {row['path'] for row in rows})
    if len(rows) != 5341 or len(obs) < 100:
        raise ValueError(('insufficient released delta or Kbuild evidence',len(rows),len(obs)))
    out.mkdir()
    report = io.StringIO()
    writer = csv.writer(report, delimiter='\t', lineterminator='\n')
    writer.writerow(['source_status','classification','path','consumer_count','actual_objects'])
    counts = collections.Counter()
    for row in rows:
        path = row['path']
        record = sorted(edges.get(path, set()))
        how = ('compiled-source' if any(r[0]=='source' for r in record) else
               'included-by-compiled-object' if record else
               'removed-in-new-source' if row['status']=='D' else
               'not-observed-in-this-build')
        counts[how] += 1
        writer.writerow([row['status'],how,path,len({r[1] for r in record}),
                         ','.join(r[0]+':'+r[1] for r in record)])
    data = report.getvalue().encode()
    (out/'linux-5341-scope.tsv.gz').write_bytes(gzip.compress(data,mtime=0))
    summary = {'release':'6.12.122','upstream_paths':len(rows),'kbuild_objects_with_source':len(obs),
               'classifications':dict(counts),'uncompressed_scope_sha256':hashlib.sha256(data).hexdigest(),
               'meaning':'Configured build, including optional modules and build tools; not evidence of installed modules or physical execution.'}
    (out/'linux-scope.json').write_text(json.dumps(summary,indent=2,sort_keys=True)+'\n')
    print(json.dumps(summary,sort_keys=True))


def selftest():
    with tempfile.TemporaryDirectory() as work:
        k = Path(work)
        d = k/'drivers/net'
        d.mkdir(parents=True)
        (d/'.radio.o.cmd').write_text('source_drivers/net/radio.o := drivers/net/radio.c\n'
            'deps_drivers/net/radio.o := \\\n  ./include/linux/mac.h \\\n  $(wildcard include/config/unused) \\\n'
            f'  {k}/arch/arm64/thing.h\n'+'drivers/net/radio.o: $(deps_drivers/net/radio.o)\n')
        p = {'drivers/net/radio.c','include/linux/mac.h','arch/arm64/thing.h','arch/x86/thing.h'}
        objects, edges = read_edges(k,p)
        assert objects == {'drivers/net/radio.o'} and set(edges) == p-{'arch/x86/thing.h'}
        assert edges['drivers/net/radio.c'] == {('source','drivers/net/radio.o')}
        assert edges['include/linux/mac.h'] == {('include','drivers/net/radio.o')}


if __name__ == '__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--selftest',action='store_true')
    p.add_argument('paths',nargs='*',type=Path)
    args=p.parse_args()
    if args.selftest: selftest()
    else:
        if len(args.paths)!=3:p.error('kernel directory, released linux.tsv.gz, new output required')
        scope(args.paths[0].resolve(),args.paths[1],args.paths[2])
