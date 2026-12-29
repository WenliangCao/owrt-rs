#!/usr/bin/env python3
"""Boot an exact kernel+userspace pair in RAM. Watch only the reserved pstore region."""
from pathlib import Path
import os
import re
import subprocess as sp
import sys
import time

name, = sys.argv[1:]
if name not in ('stock-25.12.7','owrt-rs-v0.6.0','candidate','pre-migration-main'):raise ValueError(name)
memory=512; offset_mb=memory-2; phys=0x40000000+offset_mb*1024*1024
q=['qemu-system-aarch64','-cpu','cortex-a53','-accel','tcg','-smp','2','-m',f'{memory}M',
   '-nodefaults','-nic','none','-display','none','-monitor','none','-serial','none','-no-reboot']
sp.run(q+['-machine','virt,dumpdtb=virt.dtb'],check=True,timeout=20)
node=f'/reserved-memory/ramoops@{phys:x}';dtb='virt.dtb'
for args in (['-cp',dtb,node],['-t','i',dtb,'/reserved-memory','#address-cells','2'],
             ['-t','i',dtb,'/reserved-memory','#size-cells','2'],[dtb,'/reserved-memory','ranges'],
             ['-t','s',dtb,node,'compatible','ramoops'],['-t','x',dtb,node,'reg','0',f'{phys:x}','0','100000'],
             ['-t','x',dtb,node,'console-size','80000'],['-t','x',dtb,node,'record-size','80000']):
    sp.run(['fdtput',*args],check=True)
# Filogic normally receives a bootloader-supplied seed. Give this *private VM*
# real, fresh entropy, not a constant and never from the owner or a device.
# A generated DTB supplied via -dtb may not receive QEMU's auto-generated seed.
# Do not display it, publish guest RAM, or alter the firmware/physical defaults.
sp.run(['fdtput','-t','bx',dtb,'/chosen','rng-seed',*[f'{b:02x}' for b in os.urandom(64)]], check=True)
ram=Path(name+'.ram')
with ram.open('xb') as f:f.truncate(memory*1024*1024)
# The CPIO itself also contains the observer. Searching *all* guest RAM would
# give a false pass merely because its script was present. Reserve the pstore
# console in DT, then look only within its explicit 1 MiB window.
p=sp.Popen(q+['-machine','virt,memory-backend=mem','-object',f'memory-backend-file,id=mem,size={memory}M,mem-path={ram},share=on',
              '-dtb',dtb,'-kernel',name+'.Image','-initrd',name+'.cpio','-append',
              'rdinit=/sbin/init random.trust_bootloader=on printk.devkmsg=on loglevel=8 panic=1'])
region=b'';passed=False
try:
    deadline=time.monotonic()+210
    with ram.open('rb',buffering=0) as f:
        while time.monotonic()<deadline:
            f.seek(offset_mb*1024*1024);region=f.read(1024*1024)
            config_done = (os.environ.get('MATCHED_CONFIG_RELOAD') != '1' or
                           re.search(rb'OWRT-QUAL-CONFIG initial=[01] [^\r\n]{10,150} restored=[01]', region))
            if config_done and b'OWRT-QUAL-RCS-AND-IPC-PASS' in region and b'OWRT-QUAL-PID1 ' in region:
                passed=True;break
            if p.poll() is not None:break
            time.sleep(.5)
finally:
    p.terminate()
    try:p.wait(5)
    except sp.TimeoutExpired:p.kill();p.wait()
    lines=[x.decode('ascii') for x in re.findall(rb'[ -~]{4,}',region)]
    Path(name+'-matched.log').write_text('\n'.join(lines)+'\n')
    print('\n'.join(lines[-42:]))
    ram.unlink()
if not passed:raise SystemExit(name+': exact kernel/userland did not reach late IPC gate; see pstore log')
print(name+': matched kernel and complete userspace reached late rc.d and IPC without NIC or persistent storage')
