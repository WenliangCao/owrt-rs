#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Normal local HTTPS between a product's own uhttpd and uclient-fetch.
Use OpenSSL's ordinary APIs to supply a fresh fixture CA and valid server
certificate. Never upload secrets, write the system CA store, or bypass TLS.
"""
from pathlib import Path
import hashlib
import re
import ssl
import subprocess as sp

def check(root, label, base, env, start, wait):
    # The entire public bundle should match the release, not just its name.
    expected=('acbad743c331359fb1a5093606bc44088b4127b2b0d827cdd2f61fb5db4d3889',118) if label in ('stock-25.12.7','candidate') else ('5a88c31547f4676417351019576c7e8eaf8f724ff21105a9ee586ffa83866c88',121)
    trust=root/'etc/ssl/certs/ca-certificates.crt'
    bundle=trust.read_bytes()
    certs=re.findall(r'-----BEGIN CERTIFICATE-----.*?-----END CERTIFICATE-----',bundle.decode('ascii'),re.S)
    count=len({hashlib.sha256(ssl.PEM_cert_to_DER_cert(c)).digest() for c in certs})
    digest=hashlib.sha256(bundle).hexdigest()
    if (digest,count)!=expected:raise ValueError((label,'actual trust bundle differs',digest,count))
    key=root/'tmp/qa-local-tls';key.mkdir(mode=0o700);(key/'www').mkdir()
    token=b'owrt-rs normal trusted TLS from the installed web server\n'
    (key/'www/message.txt').write_bytes(token)
    def cmd(*args):
        p=sp.run(['openssl',*args],cwd=key,stdin=sp.DEVNULL,stdout=sp.PIPE,stderr=sp.PIPE,timeout=12)
        if p.returncode:raise ValueError(('local TLS fixture failed',p.stderr.decode()[-150:]))
    cmd('req','-x509','-newkey','rsa:2048','-sha256','-nodes','-days','1',
        '-subj','/CN=Ephemeral OWRT CI test authority','-addext','basicConstraints=critical,CA:TRUE',
        '-addext','keyUsage=critical,keyCertSign,cRLSign','-keyout','ca.key','-out','ca.crt')
    cmd('req','-new','-newkey','rsa:2048','-sha256','-nodes','-subj','/CN=localhost','-keyout','leaf.key','-out','leaf.csr')
    (key/'ext.cnf').write_text('basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1,DNS:localhost\n')
    cmd('x509','-req','-sha256','-days','1','-in','leaf.csr','-CA','ca.crt','-CAkey','ca.key',
        '-set_serial','2','-extfile','ext.cnf','-out','leaf.crt')
    # The private CA signing key has no further purpose and is never staged.
    (key/'ca.key').unlink()
    proc=start('uhttpd-https',base+['/usr/sbin/uhttpd','-f','-h','/tmp/qa-local-tls/www',
        '-s','127.0.0.1:18443','-C','/tmp/qa-local-tls/leaf.crt','-K','/tmp/qa-local-tls/leaf.key'],env)
    def fetch():
        if proc.poll() is not None:raise RuntimeError(('installed uhttpd exited',proc.returncode))
        r=sp.run(base+['/bin/uclient-fetch','-T','3','-O','-','--ca-certificate=/tmp/qa-local-tls/ca.crt',
                  'https://127.0.0.1:18443/message.txt'],env=env,stdout=sp.PIPE,stderr=sp.PIPE,timeout=5)
        if r.returncode or r.stdout!=token:raise ValueError((r.returncode,r.stdout[-100:],r.stderr[-180:]))
        return True
    wait(fetch,10,'ordinary validated uhttpd → uclient HTTPS GET')
    return {'system_bundle_sha256':digest,'trusted_root_count':count,'trusted_https_bytes':len(token),
            'body_sha256':hashlib.sha256(token).hexdigest(),'authority':'fresh fixture passed explicitly; system defaults not altered'}
