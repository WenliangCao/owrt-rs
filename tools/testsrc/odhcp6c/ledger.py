#!/usr/bin/env python3
"""Check that the ledger covers each definition in the pinned input tree."""
import csv
from collections import Counter
import sys
import tempfile

import verify as v

from pathlib import Path
import re

def index(path):
    data = path.read_text()
    clean = re.sub(r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'',
                   lambda m: '\n'*m[0].count('\n'), data, flags=re.S)
    # Only the ten fixed, pinned sources. Definition headers begin in
    # column zero. Match both brace styles, never invocations or prototypes.
    pattern = r'^(?:[\w*]+[ \t\n]+)+\**(\w+)\s*\([^;{}]*\)\s*\{'
    for m in re.finditer(pattern, clean, flags=re.M):
        yield (clean.count('\n', 0, m.start())+1, m[1])


def check(root):
    ledger = v.REPO / 'docs/reviews/odhcp6c/functions.tsv'
    with ledger.open() as stream:
        rows = list(csv.DictReader(stream, delimiter='\t'))
    expected = []
    for path in sorted(root.glob('*')):
        expected.extend((path.name, line, name) for line, name in index(path))
    actual = [(row['file'], int(row['line']), row['function']) for row in rows]
    v.check(actual == expected and len(actual) == 154, 'review the upstream inventory')
    v.check(all(all(row.values()) for row in rows), 'empty coverage field')
    v.check(all(row['scope'] in ['diff', 'model', 'review', 'target'] for row in rows),
            'unreviewed status')
    print(f'{len(rows)} indexed definitions', dict(Counter(row['scope'] for row in rows)))


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as tmp:
        v.load(Path(sys.argv[1]).resolve(), Path(tmp))
        check(Path(tmp) / 'odhcp6c/src')
