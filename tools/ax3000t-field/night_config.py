"""Verify synthetic C3-C6/S3/S5/S6 state transitions, offline by default."""
import argparse
import csv
import json
import re
from pathlib import Path

D = Path(__file__).resolve().parents[2] / 'docs/reviews/ax3000t-night-20261213'
RUNS = {f'{task}.{v}' for task, versions in {
    'direct': 'VMH', 'rpc': 'VM', 'apply': 'VM', 'gap': 'VM', 'partial': 'VM',
    'full': 'VMR', 'missing': 'VMR', 'busy': 'VMR', 'lock': 'VMH', 's4': 'VMH', 'overlay': 'VMH',
    'defaults': 'VMH',
}.items() for v in versions}
COLUMNS = {
    'runs': 'run hashes',
    'lock': 'run action blocked rc reader current',
    'overlay': 'run script case attempt rc swap upper fw_upper delta owner options sha256',
    'defaults': ('run script case attempt rc wireless_rc insert_rc global_rc global_io sync hook '
                 'extra_disk owner_disk options wifi_pending extra_pending'),
    'steps': ('run step rc dirty config digest draft other snapshots other_notifications '
              'trigger_runs event_trigger config_change last_trigger_rc service kernel netifd '
              'http changed delivery_status'),
    's4': ('run script case attempt rc calls fault fw_swap wifi_swap fw_pending wifi_pending '
           'effective disk other_package other_savedir operations'),
}


def address(value):
    assert re.fullmatch(r'192\.0\.2\.1[0-3]', value)
    return 'ABCD'[int(value[-1])]


def parse_steps(run, text):
    for block in text.split('\nstep ')[1:]:
        step, *lines = block.splitlines()
        row = dict(run=run, step=step)
        for line in lines:
            tag, *rest = line.split()
            if tag == 'status':
                row['rc'], row['dirty'], value, row['digest'] = rest
                row['config'] = address(value)
            elif tag == 'draft':
                row['draft'] = address(rest[0])
            elif tag == 'pair':
                row['other'], row['snapshots'], row['other_notifications'] = rest
            elif tag == 'events':
                row['trigger_runs'], row['event_trigger'], row['config_change'] = rest[:3]
                if len(rest) == 4:
                    row['last_trigger_rc'] = rest[3]
            elif tag == 'service':
                row['service'], = rest
            elif tag == 'kernel':
                addr, = rest
                row['kernel'] = address(addr.removesuffix('/32'))
            elif tag == 'live':
                row['http'] = row.get('http', '') + address('192.0.2.' + rest[0])
            elif tag == '"address":':
                row['netifd'] = row.get('netifd', '') + address(json.loads(rest[0].rstrip(',')))
            elif tag.startswith('{"schema":'):
                trace = json.loads(line)
                if trace['kind'] == 'comparison':
                    assert trace['changed_entries'] in ([], ['network'])
                    row['changed'] = str(len(trace['changed_entries']))
                if trace['kind'] == 'delivery':
                    assert trace['package'] == 'network'
                    row['delivery_status'] = str(trace['status'])
        yield row


def parse_s4(run, text):
    for block in text.split('\ncase ')[1:]:
        key, calls, files, effective, disk, separate, *lines = block.splitlines()
        row = dict(run=run)
        row['script'], row['case'], row['attempt'] = key.split()
        _, row['rc'], row['calls'], *hit = calls.split()
        row['fault'] = ' '.join(hit)
        _, row['fw_swap'], row['wifi_swap'], row['fw_pending'], row['wifi_pending'] = files.split()
        for line in (effective, disk):
            label, values = line.split(' ', 1)
            assert re.fullmatch('[a-z0-9_= ]+', values)
            row[label] = values.replace('tx_queue_data2_', '')
        _, row['other_package'], row['other_savedir'] = separate.split()
        ops = []
        for line in lines[:int(row['calls'])]:
            cmd = line.removeprefix('-q ')
            assert re.fullmatch(r'[a-z0-9_=. @\[\]]+', cmd)
            ops.append(cmd.replace('wireless.radio.', '').replace('firewall.@defaults[0].', '')
                       .replace('hostapd_options=tx_queue_data2_', '').replace('tx_queue_data2_', ''))
        row['operations'] = '|'.join(ops)
        yield row


def extract(raw, directory):
    tables = {k: [] for k in COLUMNS}
    for run in sorted(RUNS):
        text = (raw / run).read_text()
        assert text.startswith('start ' + run + '\n') and text.endswith('done ' + run + '\n')
        assert 'huacnlee/cargo' in text
        hashes = re.findall(r'^([0-9a-f]{64})  /', text, re.M)
        tables['runs'].append(dict(run=run, hashes=' '.join(hashes)))
        if run.startswith('s4.'):
            tables['s4'].extend(parse_s4(run, text))
        elif run.startswith(('lock.', 'overlay.', 'defaults.')):
            table = run.split('.')[0]
            prefix = 'handoff ' if table == 'lock' else table + ' '
            for line in text.splitlines():
                if line.startswith(prefix):
                    data = [run, *line.split()[1:]]
                    tables[table].append(dict(zip(COLUMNS[table].split(), data, strict=True)))
        else:
            tables['steps'].extend(parse_steps(run, text))
    for name, rows in tables.items():
        with (directory / f'config-{name}.csv').open('x', newline='') as f:
            writer = csv.DictWriter(f, fieldnames=COLUMNS[name].split(), lineterminator='\n')
            writer.writeheader()
            writer.writerows(rows)


def identities(rows):
    with (D / 'artifacts.csv').open() as f:
        hashes = {r['name']: r['sha256'] for r in csv.DictReader(f)
                  if r['source'] in ('v0.4.1', '6254af6a')}
    assert sorted(r['run'] for r in rows) == sorted(RUNS)
    for row in rows:
        task, v = row['run'].split('.')

        def binary(name):
            if v == 'M' or (v == 'R' and name == 'rpcd'):
                return hashes['bin/' + name + ('_rs' if name == 'reload_config' else '-rs')]
            return hashes['/sbin/' + name]

        if v == 'H':
            expected = ['050e9ab320b794f636174536ca4dbca2f615a1c6c37bc19e9ca06bfd6d6e7278',
                        'f1527a793209e14b6325e8afd57e0e11600a285016e5b854f299a59bb6fa4e15']
        else:
            expected = [binary('uci'), binary('reload_config')]
        expected.append('9bc20e73e500c724e0ad8132b894e7dba7ca49a41cd20c38dd0b9fa23f9412eb')
        if task in ('s4', 'overlay', 'defaults'):
            expected.append('dd8ae95c78d10cccf78cb487874f163ace4c1ee14dace05fe28393b19ba639e4')
            if task == 'defaults':
                expected += ['d46ef875240d6ed2d82b6c4c0d7852ba6b8677c9aa07bab0b202101b1f1c8e58',
                             'c45dbc07c543eb651a538b3919e4d02317f7239171601aef68b0f2c6a2e23386']
            expected += [hashes['/etc/init.d/owrt-s4'],
                         'ba311df0e87acd51e7652214033af78927ce3320c66b816ff29cdd115611ca9a']
        elif task != 'lock':
            expected += [binary('ubusd'), binary('netifd'), hashes['/usr/sbin/uhttpd']]
            if task != 'direct':
                expected.append(binary('rpcd'))
            expected += [binary('procd')] * (2 if task == 'rpc' else 1)
        assert row['hashes'].split() == expected, row['run']


def steps(rows):
    assert len(rows) == 131

    def check(run, names, config, http, triggers, rc=None):
        selected = [r for r in rows if r['run'] == run]
        assert [r['step'] for r in selected] == names.split(), run
        for r, file, live, actions in zip(selected, config, http, triggers, strict=True):
            assert r['config'] == file and r['netifd'] == r['kernel'] == r['http'] == live, r
            assert r['trigger_runs'] == actions and r['event_trigger'] == r['config_change'], r
            assert r['rc'] == (rc or {}).get(r['step'], '0'), r
        return {r['step']: r for r in selected}

    for v in 'VMH':
        d = check('direct.' + v, 'base missing retry commit manual fresh reject retry2 rescue',
                  'ABBBBCDDD', 'AAAABCCCD', '000012334', {} if v == 'H' else {'missing': '2'})
        assert d['base']['digest'] != d['missing']['digest'] == d['retry']['digest'] == d['commit']['digest']
        assert d['fresh']['digest'] != d['reject']['digest'] == d['retry2']['digest']
        assert d['missing']['dirty'] == '1' and d['commit']['dirty'] == '0'
        assert d['missing']['service'] == '0' and d['retry']['service'] == '1'
        assert all(r['config_change'] == r['trigger_runs'] for r in d.values())
        if v != 'H':
            assert d['missing']['delivery_status'] == '4' and d['retry']['changed'] == '0'
            assert d['reject']['delivery_status'] == '0' and d['retry2']['changed'] == '0'
        assert d['reject']['last_trigger_rc'] == '17' and d['rescue']['last_trigger_rc'] == '0'
    for v in 'VM':
        r = check('rpc.' + v, 'base delayed retry manual rpc_commit auto sync', 'ABBBCCC', 'AAABBCC', '0001123')
        assert r['base']['digest'] != r['delayed']['digest'] == r['auto']['digest'] != r['sync']['digest']
        assert r['delayed']['digest'] == r['retry']['digest'] == r['rpc_commit']['digest']
        assert r['rpc_commit']['service'] == '0' and r['auto']['service'] == '1'
        g = check('gap.' + v, 'base no_rule registered repair', 'ABBB', 'AAAB', '0001')
        assert g['no_rule']['config_change'] == g['registered']['config_change'] == '1'
        a = check('apply.' + v, 'base private apply auto confirm timed expired late replay undo',
                  'AABBBCBBCB', 'AAABBCBBCB', '0001123345', {'late': '251'})
        assert a['private']['draft'] == 'B' and a['expired']['draft'] == a['undo']['draft'] == 'C'
        p = check('partial.' + v, 'base partial restored late', 'ABAA', 'ABAA', '0122',
                  {'partial': '247', 'late': '251'})
        assert p['partial']['other'] == 'old' and p['partial']['snapshots'] == '2'
        assert p['restored']['snapshots'] == '0' and p['restored']['draft'] == 'B'
    for v in 'VMR':
        for task in ['full', 'missing', 'busy']:
            failed = task != 'full'
            lost = v == 'V' and task == 'missing'
            rc = {'replay': '251'}
            if failed and not lost:
                rc['undo'] = '247'
            live = 'AAAAAA' if not failed or v != 'V' else ('AAABBB' if lost else 'AAABAA')
            count = '000111' if not failed or lost else ('000122' if v == 'V' else '000011')
            b = check(task + '.' + v, 'base pair undo held repaired replay',
                      ('ABBBBB' if lost else 'ABBBAA') if failed else 'ABAAAA', live, count, rc)
            assert b['pair']['snapshots'] == '2' and b['pair']['other'] == 'new' and b['held']['other'] == 'old'
            assert b['held']['service'] == '1' and b['repaired']['snapshots'] == ('1' if lost else '0')
            for row in b.values():
                assert row['other_notifications'] == row['trigger_runs']
                assert int(row['config_change']) == 2 * int(row['trigger_runs'])
    print('C3-C6', len(rows), 'steps, netifd/kernel/HTTP agree. V lost rollback, M/R recover.')


def s4(rows):
    tail = 'aifs=4 cwmin=31 cwmax=255'
    lookup = {(r['run'], r['script'], r['case'], r['attempt']): r for r in rows}
    assert len(rows) == len(lookup) == 180
    for r in rows:
        assert r['other_package'] == r['other_savedir'] == '1'
        assert len(r['operations'].split('|')) == int(r['calls'])
        if r['attempt'] == 'retry':
            assert r['rc'] == '0' and r['wifi_pending'] == r['fw_pending'] == '0'
            assert r['effective'] == r['disk'] and r['disk'].startswith('1 ')
            assert r['disk'].endswith(' ' + tail) and len(r['disk'].split()) == 8
    for v in 'VMH':
        for script in 'VM':
            def read(case, attempt='first'):
                return lookup['s4.' + v, script, case, attempt]

            assert read('stable')['wifi_swap'] == str(int(script == 'V'))
            assert read('stable')['calls'] == ('15' if script == 'V' else '11')
            assert read('stable', 'retry')['calls'] == ('14' if script == 'V' else '10')
            for mode in ('strip', 'burst', 'hfo', 'band'):
                assert read(mode)['fault'] == 'injected' and read(mode)['rc'] == '0'
            assert read('strip')['disk'].endswith('cwmin=19 ' + tail)
            assert read('burst')['disk'].startswith('1 none none none keep ')
            assert read('hfo')['disk'].startswith('0 ')
            assert read('band')['disk'] == '1 none none none keep'
            assert read('late_read')['fault'] == ('injected' if script == 'M' else '')
            assert read('late_read')['disk'].endswith(tail)
            assert read('pending')['disk'].startswith('1 edit edit 0 keep ')
            for mode in ('add', 'delta'):
                r = read(mode)
                assert r['fault'] == ('real-1' if mode == 'delta' else 'injected')
                assert r['rc'] == '0' and r['disk'] == '1 edit edit 0 keep aifs=4 cwmax=255'
            for mode in ('fw_busy', 'wifi_busy'):
                r = read(mode)
                assert r['fault'] == 'real-1' and r['rc'] == str(int(mode == 'wifi_busy'))
                expected = '0 none edit 0 keep ' + tail if mode == 'fw_busy' else '1 edit none none keep'
                assert r['disk'] == expected
                pending = ('2', '0') if mode == 'fw_busy' else ('0', '5')
                assert (r['fw_pending'], r['wifi_pending']) == (('0', '0') if v == 'H' else pending)
                assert read(mode, 'retry')['disk'].count('edit') == (1 if v == 'H' else 2)
            assert read('steady_busy')['fault'] == ('real-1' if script == 'V' else 'real-0')
            assert ('cwmin=31' in read('steady_add')['disk']) == (script == 'M')
            assert read('racing')['disk'].endswith('replace ' + tail)
            assert read('late')['disk'].endswith(' replace') and read('late')['rc'] == '0'
    print('S3', len(rows), 'rows. All 6 delta failures masked. Independent edits lost on stock C commit failure.')


def overlay(rows):
    index = {(r['run'], r['script'], r['case'], r['attempt']): r for r in rows}
    assert len(rows) == len(index) == 84
    for v in 'VMH':
        for script in 'VM':
            def read(case, attempt='first'):
                return index['overlay.' + v, script, case, attempt]

            image = read('get')['sha256']
            for mode in ('get', 'commit', 'same', 'stable', 'drift', 'pending', 'busy'):
                control = mode in ('get', 'commit', 'same')
                one, two = read(mode), read(mode, 'retry')
                for r in (one, two):
                    assert r['options'] == '3' and r['fw_upper'] == str(int(not control))
                    assert re.fullmatch('[0-9a-f]{64}', r['sha256'])
                assert one['rc'] == str(int(mode == 'busy')) and two['rc'] == '0'
                assert one['upper'] == ('absent' if mode == 'get' else 'first')
                if mode == 'get':
                    assert two['upper'] == 'absent'
                else:
                    assert two['upper'] == ('kept' if two['swap'] == '0' else 'replaced')
                if control or (mode == 'stable' and script == 'M'):
                    assert one['swap'] == two['swap'] == '0'
                    assert one['sha256'] == two['sha256'] == image
                elif mode != 'busy':
                    assert one['swap'] == '1' and two['swap'] == str(int(script == 'V'))
                    assert one['sha256'] == two['sha256'] != image
            assert read('pending')['owner'] == '1'
            assert read('busy')['delta'] == ('0' if v == 'H' else '7')
            assert read('busy', 'retry')['owner'] == str(int(v != 'H'))
    print('S5', len(rows), 'rows. All 3 M stable runs copy up with no wireless inode change.')


def defaults(rows):
    index = {(r['run'], r['script'], r['case'], r['attempt']): r for r in rows}
    assert len(rows) == len(index) == 144
    for v in 'VMH':
        for script in 'VM':
            for mode in ('empty', 'neutral', 'reject', 'normal', 'transient', 'stuck', 'delta', 'noapply'):
                first, again, repair = (index['defaults.' + v, script, mode, a]
                                        for a in ('first', 'again', 'repair'))
                assert first['rc'] == again['rc'] == repair['rc'] == '0'
                global_commit = mode not in ('empty', 'noapply')
                assert first['global_rc'] == ('0' if global_commit else '-')
                assert first['sync'] == first['extra_disk'] == str(int(global_commit))
                assert first['hook'] == again['hook'] == str(int(mode == 'reject'))
                assert again['global_rc'] == ('0' if mode == 'reject' else '-')
                for field in ('owner_disk', 'extra_disk', 'options', 'wifi_pending', 'extra_pending'):
                    assert first[field] == again[field]
                assert first['global_io'] == str(int(mode == 'stuck' and v != 'H'))
                failed_commit = mode in ('transient', 'stuck', 'noapply')
                lost = failed_commit and v == 'H'
                if failed_commit:
                    assert first['wireless_rc'] == '1'
                    rescued = mode == 'transient' and v != 'H'
                    assert first['owner_disk'] == str(int(rescued))
                    assert first['options'] == ('3' if rescued else '0')
                    assert first['wifi_pending'] == ('0' if rescued or lost else '5')
                if mode == 'delta':
                    assert first['wireless_rc'] == '0' and first['insert_rc'] == '1'
                    assert first['options'] == '2'
                if mode == 'normal':
                    assert first['wireless_rc'] == '0' and first['options'] == '3'
                assert repair['options'] == '3' and repair['owner_disk'] == str(int(not lost))
                assert repair['extra_pending'] == str(int(not global_commit))
    print('S6', len(rows), 'rows. Hook consumed on failure, transient failure recovered only by Rust UCI.')


def audit(directory=D):
    if not __debug__:
        raise SystemExit('Enable assertions')

    def rows(name):
        with (directory / f'config-{name}.csv').open() as f:
            return list(csv.DictReader(f))

    identities(rows('runs'))
    steps(rows('steps'))
    s4(rows('s4'))
    overlay(rows('overlay'))
    defaults(rows('defaults'))
    lock = rows('lock')
    assert len(lock) == 6
    assert {(r['run'], r['action']) for r in lock} == {
        ('lock.' + v, action) for v in 'VMH' for action in ('control', 'switch')}
    for r in lock:
        assert r['blocked'] == '1' and r['rc'] == '0'
        assert r['current'] == ('new' if r['action'] == 'switch' else 'old')
        assert r['reader'] == (r['current'] if r['run'] == 'lock.M' else 'old')
    print('UCI lock handoff', len(lock), 'rows. Only M follows the replacement.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--extract', type=Path, help='private raw output from night_config.sh')
    parser.add_argument('--directory', type=Path, default=D)
    args = parser.parse_args()
    if args.extract:
        extract(args.extract, args.directory)
    audit(args.directory)
