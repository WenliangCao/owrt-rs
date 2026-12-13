"""Serial J2 runner. Requires preflighted private controller, no default target."""
import argparse
import subprocess
import sys
from pathlib import Path


def schedule():
    for phase in ('AA','AB'):
        for block in range(6):
            order = 'BAAB' if block%2 else 'ABBA'
            for i,arm in enumerate(order):
                yield f'J{phase}{block}{i}',phase,block,order,i,'V' if phase=='AA' or arm=='A' else 'M'


if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--approved',action='store_true',required=True)
    p.add_argument('controller',type=Path)
    args=p.parse_args()
    for name,_,_,_,_,side in schedule():
        subprocess.run([sys.executable,'-IB',args.controller,name,'meter',side],check=True)
