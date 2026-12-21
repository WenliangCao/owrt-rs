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
    new = records['candidate']
    for label in ('pre-migration-main','stock-25.12.7'):
        if label not in records: continue
        old = records[label]
        if new['auto']=='0' and old['auto']=='1':
            raise ValueError(('automatic hostname propagation regressed',label,new))
        for key in ('baseline_rc','notification_rc'):
            if old[key]=='0' and new[key]!='0':
                raise ValueError(('ordinary reload status regressed',label,key,new))
