"""Inputs of c_cache_diff.py, unchanged from the drivers that first used them.

Every expected result comes from running the C code; nothing here states one.
"""
import struct


def name(value):
    return b"".join(bytes([len(label)]) + label for label in value.encode().split(b".")) + b"\0"


def packet(host: str, qtype: int, flags: int = 0x100, answers=(), authority=(), qclass=1) -> bytes:
    result = struct.pack('!6H', 0x1234, flags, 1, len(answers), len(authority), 0)
    result += name(host) + struct.pack('!HH', qtype, qclass)
    for owner, rrtype, ttl, data in [*answers, *authority]:
        result += name(owner) + struct.pack('!HHIH', rrtype, 1, ttl, len(data)) + data
    return result


def answers():
    rows = []
    def emit(label, op, wire=b'', now=100, limit=512):
        rows.append((label, 'RESET' if op == 'RESET' else f'{op} {now} {limit} {wire.hex()}'))
    def ask(label, host='alias.test', qtype=5, now=100, flags=0x100, **kwargs):
        emit(label, 'Q', packet(host, qtype, flags, qclass=kwargs.pop('qclass', 1)), now, **kwargs)
    # Independent calibration requires cache miss, successful insert, hit and
    # expiry to be visibly different before any differential claim is accepted.
    emit('calibration-reset', 'RESET')
    ask('calibration-miss', host='missing.test')
    emit('calibration-insert', 'P', packet('missing.test', 1, 0x8183))
    ask('calibration-hit', host='missing.test')
    ask('calibration-expired', host='missing.test', now=130)
    for negative in ['positive', 'nxdomain', 'nodata']:
        for depth in [1, 2, 5]:
            prefix = f'chain-{depth}-{negative}'
            emit(prefix + '-reset', 'RESET')
            hosts = ['alias.test'] + [f'hop{i}.test' for i in range(1, depth)] + ['target.test']
            answer = [(hosts[i], 5, 60-i, name(hosts[i+1])) for i in range(depth)]
            if negative == 'positive':
                answer.append(('target.test', 1, 40, bytes([192, 0, 2, 1])))
            emit(prefix + '-insert', 'P', packet('alias.test', 1, 0x8183 if negative == 'nxdomain' else 0x8180, answer))
            for moment in [100, 105, 129]:
                ask(prefix + f'-cname-{moment}', now=moment)
            ask(prefix + '-other-family', qtype=28)
            ask(prefix + '-own-family', qtype=1)
            ask(prefix + '-cd', flags=0x110)
            ask(prefix + '-no-rd', flags=0)
            ask(prefix + '-wrong-class', qclass=3)
            ask(prefix + '-truncated', limit=40)
            ask(prefix + '-terminal-expired', qtype=1, now=140)
            ask(prefix + '-expired', now=160)
    for flags in [0x8180, 0x8183]:
        for have_answer in [False, True]:
            prefix = f'cname-insert-{flags:x}-{int(have_answer)}'
            emit(prefix + '-reset', 'RESET')
            answers = [('alias.test', 5, 60, name('target.test'))] if have_answer else []
            emit(prefix + '-insert', 'P', packet('alias.test', 5, flags, answers))
            for qtype in [1, 5, 28]:
                ask(prefix + f'-query-{qtype}', qtype=qtype)
    long_owner = '.'.join(['a' * 60] * 3 + ['test'])
    long_target = '.'.join(['b' * 60] * 3 + ['test'])
    emit('long-name-reset', 'RESET')
    emit('long-name-insert', 'P', packet(long_owner, 1, 0x8180,
        [(long_owner, 5, 60, name(long_target)), (long_target, 1, 60, bytes([192, 0, 2, 1]))]))
    ask('long-name-cname-fits', host=long_owner)
    ask('long-name-address-fits', host=long_owner, qtype=1)
    soa = name('ns.test') + name('hostmaster.test') + struct.pack('!5I', 1, 2, 3, 4, 10)
    for source_type in [1, 5, 28]:
        prefix = f'soa-nxdomain-source-{source_type}'
        emit(prefix + '-reset', 'RESET')
        emit(prefix + '-insert', 'P', packet('missing.test', source_type, 0x8183, authority=[('test', 6, 40, soa)]))
        ask(prefix + '-hit', host='missing.test', now=105)
        ask(prefix + '-expired', host='missing.test', now=110)
    for qtype in [1, 5, 6, 15, 28, 33, 255, 65401]:
        emit(f'negative-any-{qtype}-reset', 'RESET')
        emit(f'negative-any-{qtype}-insert', 'P', packet('missing.test', 1, 0x8183))
        ask(f'negative-any-{qtype}-hit', host='missing.test', qtype=qtype)
        ask(f'negative-any-{qtype}-no-rd', host='missing.test', qtype=qtype, flags=0)
    emit('rrset-1-reset', 'RESET')
    emit('rrset-1-insert', 'P', packet('Service.Test', 1, 0x8180,
        [('Service.Test', 1, 60, bytes([192, 0, 2, last])) for last in [1, 2]]))
    for attempt in range(4):
        ask(f'rrset-1-hit-{attempt}', host='Service.Test', qtype=1)
    ask('rrset-1-unknown-type', host='Service.Test', qtype=65401)
    ask('rrset-1-expired', host='Service.Test', qtype=1, now=160)
    emit('generic-type-filter-reset', 'RESET')
    emit('generic-type-filter-soa-insert', 'P', packet('missing.test', 1, 0x8183, authority=[('test', 6, 40, soa)]))
    for qtype in [6, 33, 15, 255, 65401]:
        ask(f'generic-type-filter-{qtype}', host='test', qtype=qtype)
    return rows


def stale_profiles():
    for label, stale, minimum, maximum, reply in [
        ("disabled", None, 0, 0, 0), ("finite", 5, 0, 0, 0),
        ("forever", 0, 0, 0, 0), ("min-max", 5, 4, 12, 0),
        ("max-reply-library", 5, 0, 3, 2),
    ]:
        yield {"label": label, "cache_size": 32, "stale_seconds": stale,
               "min_cache_ttl": minimum, "max_cache_ttl": maximum, "max_reply_ttl": reply,
               "negative_ttl": 5, "scope": "library Policy boundary; max-ttl CLI remains rejected" if reply else "cache caller boundary"}


def effective_ttl(ttl, profile):
    # Used only to choose frozen input clocks, from C really_insert's clamp
    # order. Expected packets and metadata always come from the actual C run.
    if profile["max_cache_ttl"]:
        ttl = min(ttl, profile["max_cache_ttl"])
    return max(ttl, profile["min_cache_ttl"])


def stale(profile):
    rows = []
    def emit(label, op, wire=None, now=100, limit=512):
        command = op if op in ("RESET", "M") else f"{op} {now} {limit} {wire.hex()}"
        rows.append({"case": label, "command": command})
    def ask(label, host, kind=1, now=100, limit=512, flags=0x100):
        emit(label, "T", packet(host, kind, flags), now, limit)
    def clocks(ttl):
        expiry = 100 + effective_ttl(ttl, profile)
        values = [99, 100, expiry-1, expiry, expiry+1]
        stale = profile["stale_seconds"]
        if stale is not None and stale > 0:
            values += [expiry+stale-1, expiry+stale, expiry+stale+1]
        elif stale == 0:
            values += [expiry+1000]
        else:
            values += [expiry+2]
        return sorted(set(values))
    def scenario(label, response, host, query_type, ttl):
        emit(label+"-reset", "RESET"); emit(label+"-reset-metrics", "M")
        emit(label+"-insert", "P", response); emit(label+"-insert-metrics", "M")
        for now in clocks(ttl):
            ask(label+f"-at-{now}", host, query_type, now)

    ipv4, ipv6 = bytes([192, 0, 2, 1]), bytes.fromhex("20010db8000000000000000000000001")
    soa = name("ns.test") + name("hostmaster.test") + struct.pack("!5I", 1, 2, 3, 4, 5)
    emit("initial-reset", "RESET"); emit("initial-metrics", "M")
    ask("initial-miss", "missing.test")
    for kind, data in [(1, ipv4), (28, ipv6)]:
        host = "a.test" if kind == 1 else "aaaa.test"
        scenario("address-"+str(kind), packet(host, kind, 0x8180, [(host, kind, 5, data)]), host, kind, 5)
    for label, rcode in [("nx", 3), ("nodata", 0)]:
        for have_soa in [False, True]:
            host = label + ".test"
            response = packet(host, 1, 0x8180 | rcode, authority=[("test", 6, 20, soa)] if have_soa else [])
            scenario(label+("-soa" if have_soa else "-fallback"), response, host, 1, 5)

    for label, alias_ttl, target_ttl, negative in [
        ("short-target", 20, 5, None), ("short-alias", 5, 20, None),
        ("cname-nx", 20, 5, 3), ("cname-nodata", 20, 5, 0),
    ]:
        answers = [("alias.test", 5, alias_ttl, name("target.test"))]
        if negative is None:
            answers.append(("target.test", 1, target_ttl, ipv4))
        response = packet("alias.test", 1, 0x8180 | (negative or 0), answers,
                          [("test", 6, 20, soa)] if negative is not None else [])
        # Distinct reset streams avoid one query type's expiry pruning hiding
        # what the other query type would observe at the same clock.
        for query_type in [1, 5]:
            scenario(label+f"-q{query_type}", response, "alias.test", query_type,
                     alias_ttl if query_type == 5 else min(alias_ttl, target_ttl))

    for wire_ttl in [0, 1, 20]:
        scenario(f"clamp-wire-{wire_ttl}", packet("clamp.test", 1, 0x8180, [("clamp.test", 1, wire_ttl, ipv4)]),
                 "clamp.test", 1, wire_ttl)

    expiry = 100 + effective_ttl(5, profile)
    for label, first in [("rollback-retained", expiry+1),
                         ("rollback-after-cutoff", expiry+(profile["stale_seconds"] or 0))]:
        emit(label+"-reset", "RESET")
        emit(label+"-insert", "P", packet("clock.test", 1, 0x8180, [("clock.test", 1, 5, ipv4)]))
        for index, now in enumerate([first, expiry-1, 99]):
            ask(label+f"-{index}", "clock.test", now=now)

    emit("coexist-reset", "RESET")
    emit("coexist-old-nx", "P", packet("coexist.test", 1, 0x8183))
    ask("coexist-old-nx-before", "coexist.test", now=expiry+1)
    emit("coexist-new-positive", "P", packet("coexist.test", 1, 0x8180, [("coexist.test", 1, 120, bytes([192, 0, 2, 9]))]), expiry+1)
    for kind in [1, 28, 5, 65401]:
        ask("coexist-new-query-"+str(kind), "coexist.test", kind, expiry+1)
    ask("coexist-after-old-cutoff", "coexist.test", now=expiry+5)
    emit("coexist-reload", "RESET"); emit("coexist-reload-metrics", "M")
    ask("coexist-after-reload", "coexist.test", now=expiry+5)

    emit("special-reset", "RESET")
    response = packet("alias.test", 1, 0x8180, [("alias.test", 5, 5, name("target.test")), ("target.test", 1, 5, ipv4)])
    emit("special-insert", "P", response)
    ask("stale-truncated", "alias.test", now=expiry+1, limit=40)
    ask("stale-no-rd", "alias.test", now=expiry+1, flags=0)
    ask("stale-any", "target.test", 255, expiry+1)
    emit("final-reset", "RESET"); emit("final-metrics", "M")
    return rows


def lease_query(host, kind=1, flags=0x100):
    return struct.pack("!6H",0x2930,flags,1,0,0,0)+name(host)+struct.pack("!HH",kind,1)


def lease_negative(host, kind=1, nxdomain=True):
    q=lease_query(host,kind)
    return q[:2]+struct.pack("!5H",0x8183 if nxdomain else 0x8180,1,0,0,0)+q[12:]


def request(owner, kind=1, now=101, operation="Q"):
    return f"{operation} {now} {lease_query(owner, kind).hex()}"


def response(owner, records, kind=1, rcode=0):
    wire = struct.pack("!6H", 0x2930, 0x8180 | rcode, 1, len(records), 0, 0)
    wire += name(owner) + struct.pack("!HH", kind, 1)
    for owner, rrtype, ttl, data in records:
        wire += name(owner) + struct.pack("!HHIH", rrtype, 1, ttl, len(data)) + data
    return wire


def put(owner="lease", address=7, now=100, alias=None, kind=1):
    records = []
    query = alias or owner
    if alias:
        records.append((alias, 5, 60, name(owner)))
    data = bytes([192, 0, 2, address]) if kind == 1 else bytes.fromhex("20010db8000000000000000000000007")
    records.append((owner, kind, 90, data))
    return f"P {now} {response(query, records, kind).hex()}"


def lease_insert():
    before = ["R", "D 130 192.0.2.7 lease"]
    inspect = [request("lease"), request("lease", operation="N")]
    release = ["R", request("lease", now=102), request("lease", now=102, operation="N")]
    yield "calibration-miss-hit-expiry", "", [request("lease", now=100), put(), request("lease"),
        request("lease", operation="N"), request("lease", now=190), request("lease", now=190, operation="N")]
    for address in (7, 99):
        label = "same" if address == 7 else "different"
        yield f"late-dhcp-{label}-address", "", before + [put(address=address)] + inspect + release
        yield f"late-hosts-{label}-address", "host-record=lease,192.0.2.7\n", [put(address=address)] + inspect + ["S"] + inspect
    for addresses in ((7,99), (99,7)):
        packet = response("lease", [("lease",1,90,bytes([192,0,2,address])) for address in addresses])
        yield f"dhcp-multi-address-{addresses[0]}-first", "", before + [f"P 100 {packet.hex()}"] + inspect + release
    yield "other-family-coexists-after-release", "", before + [put(kind=28),request("lease",28),request("lease",28,operation="N"),"R",request("lease",28,now=102)]
    yield "local-nonterminal-is-not-address-blocker", "", ["R","D 130 192.0.2.7 child.lease",put(address=99)] + inspect + release
    yield "expired-untouched-local-blocks", "", before + [put(address=99,now=131),request("lease",operation="N",now=131),"R",request("lease",now=132)]
    yield "expired-looked-up-local-no-longer-blocks", "", before + [request("lease",now=130),put(address=99,now=131),request("lease",now=132),request("lease",operation="N",now=132)]
    for source, config, start in [
        ("dhcp", "", before), ("hosts", "host-record=lease,192.0.2.7\n", []),
    ]:
        for address in (7, 99):
            label = "same" if address == 7 else "different"
            yield f"alias-to-{source}-{label}-address", config, start + [put(alias="alias",address=address),
                request("alias"), request("alias",5),request("alias",operation="N",kind=5),request("lease",operation="N")]
    yield "alias-to-lease-release", "", before + [put(alias="alias"),request("alias"),"R",request("alias",5,now=102),request("alias",now=102),request("alias",5,now=102,operation="N")]
    yield "alias-to-lease-expiry", "", before + [put(alias="alias"),request("alias",now=129),request("alias",now=130),request("alias",5,now=131),request("alias",5,now=131,operation="N")]
    for renamed, address in [("lease",7),("renamed",7),("other",8)]:
        yield f"alias-target-republished-as-{renamed}", "", before + [put(alias="alias"),request("alias"),"R",f"D 160 192.0.2.{address} {renamed}",request("alias",now=102),request("alias",5,now=102),request("alias",5,now=102,operation="N"),request(renamed,now=102)]
    yield "alias-target-hosts-reload", "host-record=lease,192.0.2.7\n", [put(alias="alias"),request("alias"),"S",request("alias",now=102),request("alias",5,now=102,operation="N"),request("lease",now=102)]
    yield "alias-target-dhcp-hup-republication", "", before + [put(alias="alias"),request("alias"),"S","R","D 160 192.0.2.7 lease",request("alias",now=102),request("alias",5,now=102,operation="N"),request("lease",now=102)]
    yield "local-config-cname-blocks-address", "cname=lease,static\nhost-record=static,192.0.2.7\n", [put(alias="alias"),request("alias"),request("alias",5,operation="N"),request("lease")]
    chain = response("alias", [("alias",5,60,name("middle")),("middle",5,45,name("lease")),("lease",1,90,bytes([192,0,2,7]))])
    yield "two-cnames-to-local-target", "", before + [f"P 100 {chain.hex()}",request("alias"),request("middle"),request("alias",5),request("middle",5),request("lease",operation="N")]
    # NXDOMAIN has no IPv4 bit and can coexist with a lease; replacing that
    # source must not silently clear the surviving name-wide negative entry.
    nx = f"P 100 {lease_negative('lease').hex()}"
    yield "prior-nxdomain-survives-publication", "", [nx]+before+[request("lease"),request("lease",28),"R",request("lease",now=102)]
    yield "late-nxdomain-coexists-with-lease", "", before+[nx,request("lease"),request("lease",28),"R",request("lease",now=102)]
    fqdn = ["R","D 130 192.0.2.7 lease.example","D 130 192.0.2.7 lease",put(owner="lease.example",alias="alias"),request("alias")]
    for label, replacement in [
        ("same", ["D 160 192.0.2.7 lease.example","D 160 192.0.2.7 lease"]),
        ("new-leaf", ["D 160 192.0.2.7 renamed.example","D 160 192.0.2.7 renamed"]),
        ("new-domain", ["D 160 192.0.2.7 lease.other","D 160 192.0.2.7 lease"]),
        ("newest-other-lease", ["D 170 192.0.2.8 other.example","D 170 192.0.2.8 other",
            "D 160 192.0.2.7 lease.example","D 160 192.0.2.7 lease"]),
    ]:
        yield f"fqdn-short-republication-{label}", "", fqdn+["R"]+replacement+[request("alias",now=102),request("alias",5,now=102),request("alias",5,now=102,operation="N")]
    for reverse in (True, False):
        config = "cname=lease,static\nhost-record=static,192.0.2.9\n"
        if not reverse: config += "host-record=owner,192.0.2.7\n"
        config += "host-record=lease,192.0.2.7\n"
        yield f"alias-local-cname-with-{'reverse' if reverse else 'nonreverse'}-host", config, [
            put(alias="alias"),request("alias",5,operation="N"),request("alias"),request("alias",5),request("lease")]
    yield "replacement-suppressed-by-static-does-not-reuse-target", "host-record=static,192.0.2.9\n", before+[
        put(alias="alias"),request("alias"),"R","D 160 192.0.2.9 static",request("alias",5,now=102),request("alias",now=102),request("alias",5,now=102,operation="N")]
    yield "alias-local-other-family-any-and-unknown", "", before+[
        put(alias="alias"),request("alias",28),request("alias",255),request("alias",65280)]
    yield "alias-local-configured-cname-other-types", "cname=lease,static\nhost-record=static,192.0.2.9\nhost-record=lease,192.0.2.7\n", [
        put(alias="alias"),request("alias",28),request("alias",255),request("alias",65280)]
    # Lease-file recovery retains name bytes, so publication is not restricted
    # to Name::from_ascii's input domain. Wire lengths count encoded bytes.
    opaque = "lÿase"
    yield "restored-byte-name-invalidates-prior-address", "", [
        put(owner=opaque,address=99),"R",f"D 130 192.0.2.7 {opaque}",request(opaque),"R",request(opaque,now=102)]


def transfer():
    rows = []
    def add(label, child, after, *, pre=(), between=(), now=103, capacity=8, config=""):
        rows.append(dict(label=label, child=list(child), after=list(after), pre=list(pre),
                         between=list(between), now=now, capacity=capacity, config=config))
    for stale in [None, 5, 0]:
        for now in [103, 110, 111, 116]:
            add(f"expiry-{stale}-{now}", ["B", "I a.test 1 10 7 0 100", "C", "Q a.test 1 100"],
                [f"Q a.test 1 {now}"], now=now,
                config="" if stale is None else f"use-stale-cache={stale}\n")
    for low, high, ttl in [(10, 0, 1), (0, 20, 120), (30, 20, 1)]:
        add(f"ttl-clamp-{low}-{high}", ["B", f"I a.test 1 {ttl} 7 0 100", "C"],
            ["Q a.test 1 103"], config=f"min-cache-ttl={low}\nmax-cache-ttl={high}\n")
    add("multiple-transactions", ["B", "I a.test 1 60 7 0 100", "C", "B", "I b.test 1 60 8 0 100", "C"],
        ["Q a.test 1 103", "Q b.test 1 103"])
    old = ["B", "I a.test 1 60 1 0 100", "C"]
    add("uncommitted-child-removal", ["B", "I a.test 1 60 2 0 100", "Q a.test 1 100"],
        ["Q a.test 1 103"], pre=old)
    add("failed-child-removal", ["B", "I a.test 1 60 2 0 100", "I bad.test 1 0 3 0 100", "C", "Q a.test 1 100"],
        ["Q a.test 1 103"], pre=old)
    add("empty-successful-transaction", ["B", "C"], ["Q a.test 1 103", "Q b.test 1 103"],
        pre=old, between=["B", "I b.test 1 60 4 0 101"])
    add("parent-intervening-replacement", ["B", "I a.test 1 60 2 0 100", "C"], ["Q a.test 1 103"],
        pre=old, between=["B", "I a.test 1 60 3 0 101", "C"])
    add("parent-live-eviction", ["B", "I a.test 1 60 2 0 100", "C"], ["Q a.test 1 103", "Q b.test 1 103"],
        between=["B", "I b.test 1 60 3 0 101", "C"], capacity=1)
    add("parent-abort-after-removal", ["B", "I a.test 1 10 2 0 100", "I b.test 1 60 3 0 100", "C"],
        ["Q a.test 1 110", "Q b.test 1 110"], pre=old, now=110,
        between=["B", "I b.test 1 60 4 0 101", "C"])
    add("cname-multi-address", ["B", "I alias.test 5 60 0 0 100", "I target.test 1 60 7 0 100",
        "I target.test 1 60 8 0 100", "L 0 1", "C", "Q alias.test 5 100", "Q target.test 1 100"],
        ["Q alias.test 5 103", "Q target.test 1 103"])
    add("cname-chain", ["B", "I first.test 5 60 0 0 100", "I second.test 5 60 0 0 100",
        "I target.test 1 60 7 0 100", "L 0 1", "L 1 2", "C"],
        ["Q first.test 5 103", "Q second.test 5 103", "Q target.test 1 103"])
    add("dangling-cname", ["B", "I alias.test 5 60 0 0 100", "I other.test 1 60 7 0 100", "C"],
        ["Q alias.test 5 103", "Q other.test 1 103"])
    for kind in [1, 65536]:
        add(f"negative-soa-{kind}", ["B", "G zone.test 6 60 7 0 100", f"N absent.zone.test {kind} 20 zone.test 100", "C"],
            [f"Q absent.zone.test {kind} 103", "Q zone.test 6 103"])
        add(f"cname-negative-soa-{kind}", ["B", "I alias.test 5 60 0 0 100",
            f"N absent.zone.test {kind} 20 zone.test 100", "L 0 1", "G zone.test 6 60 7 0 100", "C"],
            ["Q alias.test 5 103", f"Q absent.zone.test {kind} 103", "Q zone.test 6 103"])
    for value in [7, 9]:
        add(f"parent-local-{value}", ["B", "I a.test 1 60 7 0 100", "C"], ["Q a.test 1 103"],
            between=[f"H a.test {value} 200"])
        add(f"parent-local-cname-{value}", ["B", "I alias.test 5 60 0 0 100", "I target.test 1 60 7 0 100", "L 0 1", "C"],
            ["Q alias.test 5 103", "Q target.test 1 103"], between=[f"H target.test {value} 200"])
    add("child-local-target-not-transferred", ["B", "I alias.test 5 60 0 0 100",
        "I target.test 1 60 7 0 100", "L 0 1", "C", "Q alias.test 5 100"],
        ["Q alias.test 5 103", "Q target.test 1 103"], pre=["H target.test 7 200"])
    add("parent-local-abort-after-removal", ["B", "I a.test 1 60 7 0 100", "I b.test 1 60 2 0 100", "C"],
        ["Q a.test 1 103", "Q b.test 1 103"], pre=["B", "I b.test 1 60 1 0 100", "C"],
        between=["H a.test 9 200"])
    long = 'x' * 60 + '.' + 'y' * 16
    older = 'z.' + long
    between = ["B", "I oldest.test 1 60 1 0 101", "C", "B", f"I {older} 1 60 2 0 101", "C"]
    for index in range(8):
        between += ["B", f"I filler{index}.test 1 60 3 0 101", "C"]
    add("parent-eviction-before-long-name-abort", ["B", f"I {long} 1 60 7 0 100", "C"],
        ["Q oldest.test 1 103", f"Q {long} 1 103", f"Q {older} 1 103"], capacity=10, between=between)
    return rows


X = 'c0000201'
Y = 'c0000202'
Z = 'c0000203'
V6 = '20010db8000000000000000000000001'


def reverse_transfer():
    rows = []
    def add(label, child, after, *, pre=(), between=(), now=103, capacity=8, config='', ordering=False):
        rows.append(dict(label=label, child=list(child), after=list(after), pre=list(pre),
                         between=list(between), now=now, capacity=capacity, config=config, ordering=ordering))
    def tx(*records): return ['B', *records, 'C']
    old = tx(f'V Old.test 4 {X} 60 100')
    add('replace-v4-preserves-forward', tx(f'V New.test 4 {X} 60 100') + ['T'],
        ['T', f'A 4 {X} 103', 'Q New.test 4 103', 'Q Old.test 4 103'],
        pre=old + tx(f'I New.test 4 {Y} 60 100', f'I Old.test 4 {Z} 60 100'),
        between=tx(f'V Parent.test 4 {X} 60 101'))
    add('replace-v6', tx(f'V New6.test 6 {V6} 60 100'), ['T', f'A 6 {V6} 103', 'Q New6.test 6 103'],
        pre=tx(f'V Old6.test 6 {V6} 60 100', f'I New6.test 6 {V6} 60 100'))
    add('same-target-different-address', tx(f'V Same.test 4 {Y} 60 100'),
        ['T', f'A 4 {X} 103', f'A 4 {Y} 103'], pre=tx(f'V Same.test 4 {X} 60 100'))
    add('parent-local-reverse-coexist', tx(f'V Dynamic.test 4 {X} 60 100'),
        ['T', f'A 4 {X} 103', 'Q Local.test 4 103', 'Q Dynamic.test 4 103'],
        between=[f'H Local.test 4 {X} 200'])
    add('parent-same-target-local-forward', tx(f'V Local.test 4 {X} 60 100'),
        ['T', f'A 4 {X} 103', 'Q Local.test 4 103'], between=[f'H Local.test 4 {Y} 200'])
    add('parent-configured-cname-target', tx(f'V Alias.test 4 {X} 60 100'),
        ['T', f'A 4 {X} 103'], config='host-record=Local.test,192.0.2.2\ncname=Alias.test,Local.test\n')
    add('parent-mixed-shared-pressure', tx(f'V New.test 4 {X} 60 100'),
        ['T', 'Q First.test 4 103', f'A 4 {Y} 103', 'Q Last.test 4 103', f'A 4 {X} 103'], capacity=3,
        between=tx(f'I First.test 4 {X} 60 101') + tx(f'V Middle.test 4 {Y} 60 101') + tx(f'I Last.test 4 {Z} 60 101'))
    add('reverse-victim-removes-rrset', tx(f'I New.test 4 {Z} 60 100'),
        ['T', f'A 4 {X} 103', 'Q New.test 4 103'], capacity=3,
        between=tx(f'V First.test 4 {X} 60 101', f'V Second.test 4 {X} 60 101') + tx(f'I Last.test 4 {Y} 60 101'))
    add('empty-clears-parent-pending', ['B', 'C'], ['T', f'A 4 {X} 103'], pre=old,
        between=['B', f'V Pending.test 4 {X} 60 101'])
    add('uncommitted-child-removal', ['B', f'V New.test 4 {X} 60 100', f'A 4 {X} 100'],
        ['T', f'A 4 {X} 103'], pre=old)
    add('failed-child-no-transfer', ['B', f'V New.test 4 {X} 60 100', f'V Zero.test 4 {Y} 0 100', 'C'],
        ['T', f'A 4 {X} 103'], pre=old)
    add('parent-abort-retains-removal', tx(f'V Expired.test 4 {X} 10 100', f'V Replace.test 4 {Y} 60 100'),
        ['T', f'A 4 {X} 110', f'A 4 {Y} 110', 'B', 'T'], now=110,
        pre=tx(f'V OldX.test 4 {X} 60 100', f'V OldY.test 4 {Y} 60 100'))
    for stale, now in [(None,103),(None,110),(None,111),(5,110),(5,111),(0,116)]:
        add(f'expiry-{stale}-{now}', tx(f'V Clock.test 4 {X} 10 100'), ['T', f'A 4 {X} {now}'], now=now,
            config='' if stale is None else f'use-stale-cache={stale}\n')
    add('min-ttl-not-reclamped', tx(f'V Min.test 4 {X} 1 100'), ['T', f'A 4 {X} 103'], config='min-cache-ttl=10\n')
    add('max-ttl-not-reclamped', tx(f'V Max.test 4 {X} 120 100'), ['T', f'A 4 {X} 103'], config='max-cache-ttl=20\n')
    add('multiple-ptr-export-order', tx(f'V First.test 4 {X} 60 100', f'V Second.test 4 {X} 60 100', f'V Third.test 4 {X} 60 100') + ['T', f'A 4 {X} 100', 'T'],
        ['T', f'A 4 {X} 103', 'T'], ordering=True)
    return rows
