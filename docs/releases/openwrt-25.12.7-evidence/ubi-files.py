#!/usr/bin/env python3
"""Measure a real sysupgrade's two payloads in file-only UBI volumes. Never use an MTD device."""
import argparse
import collections
import hashlib
import json
from pathlib import Path
import stat
import struct
import subprocess as sp
import tarfile
import tempfile
import zlib

PEB = 128*1024
PAGE = 2048
LAYOUT = 0x7fffffff-4096
BOARD = 'sysupgrade-xiaomi_mi-router-ax3000t'
def sha(data):
    return hashlib.sha256(data).hexdigest()


def properties(data):
    magic,size,pos,strings=struct.unpack_from('>4I',data)
    assert magic==0xd00dfeed and 40<=pos<size<=len(data)
    stack=[]
    while pos<size:
        tag,=struct.unpack_from('>I',data,pos);pos+=4
        if tag==1:
            end=data.index(0,pos,size);stack.append(data[pos:end].decode());pos=(end+4)&~3
        elif tag==2:stack.pop()
        elif tag==3:
            n,off=struct.unpack_from('>II',data,pos);pos+=8
            start=strings+off;end=data.index(0,start,size);assert pos+n<=size
            yield '/'.join(stack),data[start:end].decode(),data[pos:pos+n]
            pos=(pos+n+3)&~3
        elif tag==9:
            assert not stack;return
        elif tag!=4:raise ValueError(('unexpected device-tree token',tag))
    raise ValueError('incomplete device tree')


def crc_header(data):
    if (zlib.crc32(data[:-4])^0xffffffff) != int.from_bytes(data[-4:],'big'):
        raise ValueError('invalid UBI header CRC')


def volume(tool,work,label,blob,partition_size):
    src=work/(label+'.bin');src.write_bytes(blob)
    ini=work/(label+'.ini'); out=work/(label+'.ubi')
    ini.write_text(f'[payload]\nmode=ubi\nimage={src.name}\nvol_id=0\nvol_type=dynamic\nvol_name={label}\n'
                   + ('[data]\nmode=ubi\nvol_id=1\nvol_type=dynamic\nvol_name=rootfs_data\nvol_size=126976\nvol_flags=autoresize\n' if label=='rootfs' else ''))
    sp.run([tool,'-p',str(PEB),'-m',str(PAGE),'-s',str(PAGE),'-Q','1','-o',out.name,ini.name],
           cwd=work,check=True,stdout=sp.PIPE,stderr=sp.PIPE)
    assert stat.S_ISREG(out.lstat().st_mode)
    data=out.read_bytes();assert len(data)%PEB==0 and len(data)<=partition_size
    rows=collections.defaultdict(dict)
    for start in range(0,len(data),PEB):
        block=data[start:start+PEB];assert block[:5]==b'UBI#\x01';crc_header(block[:64])
        vid,offset=struct.unpack_from('>II',block,16);assert (vid,offset)==(PAGE,PAGE*2)
        header=block[vid:vid+64];assert header[:5]==b'UBI!\x01';crc_header(header)
        vol,lnum=struct.unpack_from('>II',header,8)
        assert lnum not in rows[vol];rows[vol][lnum]=block[offset:]
    assert set(rows)=={0,LAYOUT} and set(rows[LAYOUT])=={0,1}
    table=rows[LAYOUT][0];assert table==rows[LAYOUT][1]
    reserved={}
    for i,name in enumerate((label,'rootfs_data') if label=='rootfs' else (label,)):
        r=table[172*i:172*(i+1)];crc_header(r)
        count,align,pad,kind,update,n=struct.unpack_from('>IIIBBH',r)
        assert (r[16:16+n].decode(),align,pad,kind,update,r[144])==(name,1,0,1,0,int(name=='rootfs_data'))
        reserved[name]=count
    leb=PEB-2*PAGE; count=(len(blob)+leb-1)//leb
    assert set(rows[0])==set(range(count)) and reserved[label]==count
    if label=='rootfs':assert reserved['rootfs_data']==1
    rebuilt=b''.join(rows[0][i] for i in range(count))
    assert rebuilt[:len(blob)]==blob and not rebuilt[len(blob):].strip(b'\xff')
    return dict(member_bytes=len(blob),member_sha256=sha(blob),leb_bytes=leb,payload_LEBs=count,
                raw_partition_PEBs=partition_size//PEB,layout_copies=2,volume_reservations=reserved,
                raw_PEBs_minus_layout_and_reserved_volumes=partition_size//PEB-2-sum(reserved.values()))


def measure(tool,archive):
    assert stat.S_ISREG(archive.lstat().st_mode)
    with tarfile.open(archive,mode='r:') as t:
        members={}
        for name in ('kernel','root'):
            m,=[m for m in t if m.name==BOARD+'/'+name]
            assert m.isreg() and 0<m.size<96<<20
            members[name]=t.extractfile(m).read()
    dt,=[d for path,k,d in properties(members['kernel']) if (path,k)==('/images/fdt-1','data')]
    props=collections.defaultdict(dict)
    for path,k,d in properties(dt):props[path][k]=d
    assert props['']['compatible'].split(b'\0')[0]==b'xiaomi,mi-router-ax3000t'
    partitions={}
    for v in props.values():
        n=v.get('label',b'').rstrip(b'\0').decode(errors='replace')
        if n in ('ubi','ubi_kernel'):
            assert n not in partitions;partitions[n]=struct.unpack('>II',v['reg'])
    assert partitions=={'ubi_kernel':(0x600000,0x2200000),'ubi':(0x2800000,0x4e00000)}
    with tempfile.TemporaryDirectory() as w:
        return {'sysupgrade_sha256':sha(archive.read_bytes()),'DTB_sha256':sha(dt),
                'kernel':volume(tool,Path(w),'kernel',members['kernel'],partitions['ubi_kernel'][1]),
                'rootfs':volume(tool,Path(w),'rootfs',members['root'],partitions['ubi'][1])}


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('ubinize',type=Path);p.add_argument('image',type=Path,nargs='+')
    a=p.parse_args()
    print(json.dumps({i.name:measure(str(a.ubinize.resolve()),i) for i in a.image},sort_keys=True,indent=2))
