"""Check syntax and run each tracked tools/test_*.py, including nested suites."""
from pathlib import Path
import subprocess
import sys
import unittest


def main():
    if len(sys.argv) == 2:
        path = Path(sys.argv[1])
        cases = unittest.TestLoader().discover(str(path.parent), pattern=path.name)
        if not cases.countTestCases():
            sys.exit(f'no tests discovered in {path}')
        if not unittest.TextTestRunner().run(cases).wasSuccessful():
            sys.exit(1)
        return
    paths = subprocess.check_output(['git', 'ls-files', '-z', 'tools/*.py']).split(b'\0')
    tests = []
    for raw in filter(None, paths):
        path = Path(raw.decode())
        compile(path.read_bytes(), str(path), 'exec')
        if path.match('test_*.py'):
            tests.append(path)
    if not tests:
        sys.exit('no Python tests found')
    for path in tests:
        # Separate processes preserve sibling imports, even for duplicate basenames.
        print(f'Running {path}', flush=True)
        subprocess.run([sys.executable, '-B', __file__, path], check=True)


if __name__ == '__main__':
    main()
