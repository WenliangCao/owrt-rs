"""Compare the same host-test plan with and without overlapping private suites."""
from collections import Counter
from pathlib import Path
import re
import resource
import subprocess
import tempfile
import time


def inventory(directory):
    events = Counter()
    for log in directory.glob('*.log'):
        for line in log.read_text(errors='replace').splitlines():
            # Some tests write daemon diagnostics between '...' and 'ok'.
            case = re.match(r'test (.+?) \.\.\. ', line)
            if case:
                events[log.name, case[1]] += 1
            elif line.startswith(('process test:', 'process owner', 'test result:')):
                events[log.name, line.split('; finished in')[0]] += 1
    if not events:
        raise SystemExit('no test evidence')
    return events


def cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def main():
    runner = subprocess.check_output(['sh', 'tools/owrt-tools.sh', '--path'], text=True).strip()
    with tempfile.TemporaryDirectory(prefix='ci-host-') as temp:
        for i, mode in enumerate(['warmup', 'serial', 'parallel', 'parallel', 'serial']):
            folder = Path(temp) / str(i)
            args = [runner, 'rust-check', 'test', '--output', folder]
            if mode == 'serial':
                args.append('--serial')
            start, before = time.monotonic(), cpu()
            subprocess.run(args, stdout=subprocess.DEVNULL, check=True)
            print(f'{mode}: wall={time.monotonic()-start:.2f}s child_cpu={cpu()-before:.2f}s', flush=True)
            events = inventory(folder)
            if not i:
                baseline = events
            elif baseline != events:
                raise SystemExit(f'missing={baseline-events}, added={events-baseline}')
    print(f'All five runs matched ({baseline.total()} case, process and result records each).')


if __name__ == '__main__':
    main()
