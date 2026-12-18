# SPDX-License-Identifier: GPL-2.0-only
"""Compare the packaged BusyBox observer in ARM64 virt with the offline image."""
import json
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[5] / 'tools/wed-bench'))
from bench import metadata
from evidence import require, verify_build


def main(own, other, messages):
    expected, wrong = (json.loads(file.read_text()) for file in (own, other))
    text = re.sub(r'^\[\s*\d+\.\d+\] ', '', messages.read_text(), flags=re.M)
    records = re.findall(r'^WED-OBSERVE-BEGIN\n(.*?)^END\nWED-OBSERVE-END$', text, re.M | re.S)
    require(len(records) == 6, 'incomplete guest observer output')
    boots = set()
    for index, record in enumerate(records):
        observed = metadata(record.strip())
        boots.add(observed['boot'])
        require(observed['hfo'] == str(index % 2) and observed['wed'] == 'N', 'incorrect switches')
        verify_build(expected, expected['image'], observed, diagnostic=expected['diagnostic'])
        try:
            verify_build(wrong, wrong['image'], observed, diagnostic=wrong['diagnostic'])
        except ValueError as error:
            require(str(error) == 'missing or mismatched notes', 'wrong cross-image failure')
        else:
            raise ValueError('accepted foreign kernel notes')
    require(len(boots) == 1, 'guest boot changed')
    print('WED-IDENTITY-PASS', expected['image'])


if __name__ == '__main__':
    main(*map(Path, sys.argv[1:]))
