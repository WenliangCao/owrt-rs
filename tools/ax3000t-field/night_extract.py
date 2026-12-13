"""Extract only synthetic event state, never addresses or process identifiers."""
import csv
from pathlib import Path
import re
import sys


def parse(path):
    text = Path(path).read_text()
    assert text.startswith('isolated\n')
    contents, inodes = {}, {}
    for i, block in enumerate(re.split(r'^event', text, flags=re.M)[1:]):
        family, action = block.splitlines()[0].split()
        up = re.search(r'^(true|false)$', block, re.M)[1]
        v4, v6 = re.search(r'^addr (\d+) (\d+)$', block, re.M).groups()
        inode, digest = re.search(r'^\s*(\d+) /tmp/resolv.conf.d/resolv.conf.auto\n([0-9a-f]{64}) ', block, re.M).groups()
        yield [i+1, family, action, up, v4, v6, int('\n56\n' in block),
               inodes.setdefault(inode, len(inodes)+1), contents.setdefault(digest, len(contents)+1)]


if __name__ == '__main__':
    writer = csv.writer(sys.stdout, lineterminator='\n')
    writer.writerow(['side','seq','family','action','up','addresses4','addresses6','pd56','inode_group','content_group'])
    for side, name in zip(('M','E'), sys.argv[1:], strict=True):
        rows = list(parse(name))
        assert len(rows) == 10
        writer.writerows([[side,*r] for r in rows])
