"""Independent, valid synthetic RFC documentation-address fixtures only."""
import hashlib
from ipaddress import IPv6Address
from struct import pack


def ip(text):
    return IPv6Address(text).packed


def option(code, data):
    return pack('!HH', code, len(data)) + data


def nd(code, data):
    length = (len(data) + 9) // 8
    return bytes([code, length]) + data.ljust(length * 8 - 2, b'\0')


def advert(flags, life, options=b'', hop=64, reach=0, retransmit=0):
    return (pack('!BBHBBHII', 134, 0, 0, hop, flags, life, reach, retransmit) + options).hex()


def route(flags, life=600, bits=48):
    return nd(24, pack('!BBI', bits, flags, life) + ip('2001:db8:3400::')[:(bits+7)//8])


def prefix(flags=192, valid=3600, preferred=1800):
    return nd(3, pack('!BBIII', 64, flags, valid, preferred, 0) + ip('2001:db8:1234:5678::'))


def dns(life=900):
    return (nd(25, pack('!HI', 0, life) + ip('2001:db8::53') + ip('2001:db8::54'))
            + nd(31, pack('!HI', 0, life) + b'\x03lab\x04test\0'))


DUID = bytes.fromhex('00030001020000000001')
SERVER = bytes.fromhex('00030001020000000009')
IDENTITY = option(1, DUID) + option(2, SERVER)
IAID = hashlib.md5(b'wan6', usedforsecurity=False).digest()[:4]


def assign(pd, exclude=False, valid=900, preferred=450):
    timers = pack('!II', 225, 360)
    lifetime = pack('!II', preferred, valid)
    na = option(3, IAID + timers + option(5, ip('2001:db8::23') + lifetime))
    if not pd:
        return na
    prefix_data = lifetime + b'\x38' + ip('2001:db8:3400::')
    if exclude:
        prefix_data += option(67, b'\x40\xab')
    return na + option(25, pack('!I', 1) + timers + option(26, prefix_data))


def service_options():
    base = option(23, ip('2001:db8::53') + ip('2001:db8::54'))
    dom = b'\x03lab\x04test\0'
    name = b'\x03ntp\x03lab\x04test\0'
    ntp = option(1, ip('2001:db8::123')) + option(3, name)
    sip = option(21, dom) + option(22, ip('2001:db8::5060'))
    timings = option(31, ip('2001:db8::123')) + option(56, ntp)
    custom = option(65000, bytes.fromhex('0001ff'))
    rule = bytes.fromhex('010e18c00002002020010db8') + option(93, bytes.fromhex('06080081'))
    relay = option(90, ip('2001:db8::46'))
    dmr = option(91, bytes([96]) + ip('64:ff9b::')[:12])
    lw = option(92, bytes.fromhex('c00002012020010db8')) + relay
    return [
        b'', base, option(24, dom), timings, sip, option(64, name), custom,
        base + option(24, dom + name) + timings + sip + custom,
        option(103, b'https://portal.test/'), option(103, b'urn:ietf:params:capport:unrestricted'),
        option(94, option(89, rule) + relay), option(95, option(89, rule) + dmr), option(96, lw),
    ]


def cases():
    # One row is one invocation at the semantic boundary, not a branch count.
    cases = {}
    for hold in [0, 3, 60]:
        for flags in [0, 8, 24, 64, 128, 192]:
            cases[f'ra-{hold}-{flags}'] = [f'Z {hold} 1'] + [
                f'R {at} {advert(flags, life)}' for at, life in [
                    (0, 1800), (1, 1800), (2, 1800), (3, 1800), (10, 1800),
                    (59, 1800), (60, 1800), (61, 1800), (62, 900), (63, 0)]]
    rich = [prefix(), prefix(128), prefix(64), route(0), route(8), route(24), dns(),
            nd(5, pack('!HI', 0, 1500)), nd(37, b'https://portal.test/'),
            prefix() + dns() + route(8) + nd(5, pack('!HI', 0, 1500))]
    for i, data in enumerate(rich):
        for cap in [0, 1]:
            cases[f'nd-{i}-{cap}'] = [f'Z 0 {cap}', f'R 0 {advert(0, 600, data, 64, 15000, 2000)}',
                                      f'R 10 {advert(0, 600, data, 64, 15000, 2000)}']
    for i, service in enumerate(service_options()):
        for pd in [0, 1]:
            ia = assign(pd, pd and i % 2 == 0)
            offer = bytes([2, 1, 2, 3]) + IDENTITY + option(7, b'\xff') + ia
            reply = bytes([7, 1, 2, 3]) + IDENTITY + ia + service
            cases[f'lease-{pd}-{i}'] = [
                'Z 3 1', f'S 1 {pd}', f'D 1 {offer.hex()}', 'P 3 0', f'D 3 {reply.hex()}', 'P 5 0', 'P 8 0', 'P 6 0']
        reply = bytes([7, 1, 2, 3]) + IDENTITY + service
        cases[f'info-{i}'] = ['Z 3 1', 'S 11 0', f'D 11 {reply.hex()}']
    return cases


def differences():
    # C and Rust outcomes are checked independently, never waived en masse.
    return {
        'short-life': ['Z 60 1', f'R 0 {advert(0,30)}', f'R 10 {advert(0,30)}'],
        'preference': ['Z 60 1', f'R 0 {advert(0,1800)}', f'R 10 {advert(8,1800)}'],
        'rio-zero': ['Z 60 1', f'R 0 {advert(0,1800,route(24,900,0))}',
                     f'R 10 {advert(8,1800,route(24,900,0))}'],
        'flags': ['Z 60 1', f'R 0 {advert(0,1800)}', f'R 10 {advert(128,1800)}'],
    }


CLI_FLAGS = [
    '',
    '-Nnone -m60 -t120',
    '-Ntry -P0 -L -t120',
    '-Nforce -P56 -F -D -C47 -K6 -t300 -l6',
    '-S -k -a -f -U -P64:00000023 --strict-rfc7550',
    '-Nnone -P2001:db8:3400::/56:abcdef -P48 -P64,wan6',
    '-Nnone -P0 -P64:1234 -R -r64 -r94,95,96',
    '-R -r1,6,8,11,15,16,21,22,23,24,31,32,39,56,64,67,82,83,94,95,96,103,112,65000',
    '-c00030001001122334455 -i::42 -r23 -r24 -r31 -r56',
    '-uoffice -V000000090003313233 -x0x1f4:ABBA',
    "-x15:office -x202:'file'",
    '-xuserclass:lab,fixture -xsipserver_d:lab.test',
    '-xdns:2001:db8::1,2001:db8::2 -xsearch:lab.test',
    '-xsntpservers:2001:db8::123 -xsipserver_a:2001:db8::23',
    '-xntpserver:00030006036c61620000 -xvss:0101',
    '-xmud_url_v6:https://test.invalid/device',
    '-Nnone -f -a -R -r23,24,32 -x65000:01020304',
    '-E -Nnone -r23 -c00030001001122334455',
]


def final_withdrawal():
    lease = cases()['lease-1-0'][:5]
    removed = assign(True, True, 0, 0)
    return lease + ['M 5 0', 'D 5 ' + (bytes([7, 1, 2, 3]) + IDENTITY + removed).hex()]


def transitions():
    """Renewal and RA sequences, separate from the initial-binding cohort."""
    initial = cases()
    services = service_options()
    traces = []
    # Vary the previous and current service set independently. With PD
    # configured, refresh both associations, only NA or only PD.
    subsets = (0, 1, 3, 7, 8, 10, 12)
    for pd in (0, 1):
        for old in subsets:
            na = assign(False)
            both = assign(pd, pd and old % 2 == 0)
            for new in subsets:
                for subset in ([both, na, both[len(na):]] if pd else [na]):
                    packet = bytes([7, 1, 2, 3]) + IDENTITY + subset + services[new]
                    bound = initial[f'lease-{pd}-{old}'][:5]
                    traces.append([*bound, 'M 5 0', f'D 5 {packet.hex()}'])
    for cap in (0, 1):
        for flags in (0, 8, 24, 64, 128, 192):
            for fields in (route(0), dns(), prefix(), prefix() + dns() + route(8)):
                packet = advert(flags, 1800, fields)
                traces.append([f'Z 3 {cap}', *[f'R {at} {packet}' for at in (0, 1, 3, 12, 16, 61, 72)]])
    return traces
