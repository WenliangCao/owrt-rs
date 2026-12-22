#!/usr/bin/env python3
"""Compare kernel-observed UCI config propagation, with a working manual control."""
from pathlib import Path
import json
import re
import sys
rx = re.compile(r'OWRT-QUAL-CONFIG initial=([01]) baseline_rc=(\d+) notify_rc=(\d+) auto=([01]) same_value=(na|[01]) explicit=(na|[01]) restored=([01])')
keys = ['initial_match','baseline_rc','notification_rc','auto','same_value','explicit','restored']
records = {}
for label in sys.argv[1:]:
    if label not in ('candidate','pre-migration-main','owrt-rs-v0.6.0','stock-25.12.7'):
        raise ValueError(label)
    found = set(rx.findall(Path(label+'-matched.log').read_text()))
    if len(found) != 1:
        raise ValueError((label,'missing or contradictory real guest receipt',found))
    rec = dict(zip(keys,found.pop(),strict=True))
    records[label] = rec
    print(label, rec)
Path('config-reload.json').write_text(json.dumps(records,indent=2,sort_keys=True)+'\n')
for label, r in records.items():
    if r['restored'] != '1' or r['auto'] != '1' and r['same_value'] != '1' and r['explicit'] != '1':
        raise ValueError((label,'neither the ordinary reload nor the direct service control worked',r))
if 'candidate' in records:
    # Even if a historical control also fails, manual recovery is not the
    # supported candidate path. The fresh installed system and live kernel
    # must agree before the edit, and one normal notification must apply it.
    new = records['candidate']
    required = {'initial_match':'1', 'baseline_rc':'0', 'notification_rc':'0',
                'auto':'1', 'same_value':'na', 'explicit':'na', 'restored':'1'}
    mismatch = {k:(new[k],expected) for k,expected in required.items()
                if new[k] != expected}
    if mismatch:
        raise ValueError(('candidate did not apply the ordinary config transaction', mismatch))
