"""Small executable oracles linked to the checkout; no daemon or I/O backends."""
from fractions import Fraction
from hashlib import md5
from pathlib import Path
from random import Random
import struct
import subprocess as sp
import tempfile


def module(name, file):
    return f'#[path=r"{Path(file).resolve()}"] mod {name};\n'


def function(file, name):
    """Extract a top-level function, including any nested local helpers."""
    source = Path(file).read_text()
    a = source.index("fn " + name + "(")
    return source[a:source.index("\n}", a) + 2] + "\n"


def source():
    code = "use std::net::Ipv6Addr;\n"
    for name, file in [
        ("net", "components/netifd/src/ip.rs"), ("dhcp", "components/odhcpd/src/model.rs"),
        ("fw", "components/fw4/src/ip.rs"), ("reg", "components/ubusd/src/obj.rs"),
        ("log", "components/logd/src/ring.rs"), ("digest", "components/ubus/src/digest.rs"),
        ("reload", "components/reload-config/src/md5.rs"), ("bench", "tools/benchmark/src/fw4_output.rs"),
    ]:
        code += module(name, file)
    for file, method in [
        ("components/ubus/src/json.rs", "string_needs_escape"),
        ("components/dnsmasq/src/dhcp/allocation.rs", "client_hash"),
        ("components/uci/src/ops.rs", "djbhash"), ("components/uci/src/ops.rs", "strtol"),
        ("components/rpcd/src/rtnl.rs", "gen_netmask"),
        ("components/odhcpd/src/dhcpv6.rs", "place_pd"),
        ("components/procd/src/trigger.rs", "matches"),
        ("tools/owrt-tools/src/bench/stats.rs", "fractional_mean"),
    ]:
        code += function(file, method)
    dates = Path("components/httpd/src/http.rs").read_text()
    code += dates[dates.index("const DAYS:"):dates.index("pub fn now_unix()")]
    return code + CHECKS


CHECKS = r'''
// Fixed object IDs only; do not generate IDs or random interface addresses.
extern crate self as owrt_ubus;
mod sys { pub fn random_id(_: u32) -> u32 { unreachable!() } }
mod clock { pub fn now_ms() -> u64 { unreachable!() } }
const AF_INET: u8 = 2;

fn masks() {
    for v6 in [false,true] {
        let bits = if v6 {128} else {32};
        for len in 0..=bits {
            let text = fw::to_mask(len,v6).unwrap();
            assert_eq!(fw::to_bits(&text),Some(len));
            assert_eq!(fw::iptoarr(&text).unwrap(), gen_netmask(if v6 {10} else {2},len as u8));
        }
    }
    for len in 0..=128u8 {
        for raw in (0..128).map(|i| 1u128<<i).chain([0,u128::MAX]) {
            let addr = Ipv6Addr::from(raw);
            let pd = dhcp::Prefix::new(addr,len).unwrap();
            let text = fw::apply_mask(&addr.to_string(), fw::Mask::Bits(len.into())).unwrap();
            assert_eq!(fw::iptoarr(&text).unwrap(), pd.address.octets());
            assert_eq!(net::clear_if_addr(addr,len),pd.address);
            assert!(pd.contains(addr));
        }
    }
    for deadline in [0,1,1<<32,u64::MAX-1,u64::MAX] {
        for now in [0,1,1<<32,u64::MAX-1,u64::MAX] {
            let expected = if deadline == u64::MAX {u32::MAX}
                else {(i128::from(deadline)-i128::from(now)).clamp(0,u32::MAX.into()) as u32};
            assert_eq!(dhcp::remaining(deadline,now),expected);
        }
    }
}

fn placement() {
    for mask in 0u16..=255 {
        let occupied: Vec<_> = (0..8u64).filter(|i| mask & (1<<i)!=0).map(|i|(i,1)).collect();
        for len in 60..=64 {
            let size = 1u64<<(64-len);
            for hint in (0..=9).chain([u64::MAX]) {
                let allowed = |x: &u64| *x % size == 0 && x+size<=8
                    && (*x..x+size).all(|i| mask & (1<<i)==0);
                let mut free = (1..8).filter(allowed);
                let expected = if free.clone().any(|id| id == hint) {Some(hint)} else {free.next()};
                assert_eq!(place_pd(&occupied,8,len,hint),expected);
            }
        }
    }
    for length in 2..=64 {
        for requested in 48..=64 {
            let mut p = net::DevicePrefix::new(Ipv6Addr::UNSPECIFIED,length,"wan",Some("wan"));
            let r = net::AssignRequest{name:"lan".into(),length:requested,hint:None,weight:0,classes:vec![]};
            let got = net::assign(&p,std::slice::from_ref(&r));
            assert_eq!((got.len(),got[0].length,got[0].assigned),(1,length.max(requested),0));
            if length < 32 {
                p.excl = Some((Ipv6Addr::UNSPECIFIED,32));
                assert!(net::assign(&p,std::slice::from_ref(&r)).is_empty());
                p.excl = Some((Ipv6Addr::from(1u128<<96),32));
                assert_eq!(net::assign(&p,std::slice::from_ref(&r)),got);
            }
        }
    }
}

fn observe(r: &reg::Registry, model: &[u32]) {
    assert!(r.get(3).unwrap().subscribers().eq(model.iter().rev().copied()));
    for src in 1..=2 {
        assert_eq!(r.get(src).unwrap().newest_target(), model.contains(&src).then_some(3));
    }
}

fn indexes() {
    // All four-action words of length 0..=7. Replaying shorter prefixes
    // lets us *consume* each state via the public API and check exact
    // outgoing multiplicity, not just inspect a private Vec or its head.
    for depth in 0..=7 {
        for mut word in 0..4usize.pow(depth) {
            let mut r = reg::Registry::default();
            for id in 1..=3 { r.create(None,Some(id)).unwrap(); }
            let mut model = Vec::new();
            for _ in 0..depth {
                let id = (word % 2 + 1) as u32;
                if word & 2 == 0 {
                    assert_eq!(r.subscribe(id,3),model.is_empty());
                    model.push(id);
                } else if let Some(i) = model.iter().rposition(|&x| x == id) {
                    model.remove(i);
                    assert_eq!(r.unsubscribe(id,3),Some(model.is_empty()));
                } else {
                    assert_eq!(r.unsubscribe(id,3),None);
                }
                observe(&r, &model);
                word /= 4;
            }
            while let Some(id) = model.pop() {
                assert_eq!(r.unsubscribe(id,3),Some(model.is_empty()));
                observe(&r, &model);
            }
            for id in 1..=3 {
                assert!(r.destroy(id).is_some());
            }
        }
    }
    for cap in [36,72,100,132,180,256,1024] {
        let mut ring = log::Ring::new(cap);
        for id in 0..192u32 {
            let msg = vec![b'x'; ((id*73)%257) as usize];
            let entry = ring.add(&msg,id,1,u64::from(id));
            assert_eq!(entry.id,id);
            let ids: Vec<_> = ring.list(0).map(|r| r.id).collect();
            assert_eq!(ids.last(),Some(&id));
            assert!(ids.windows(2).all(|p| p[0] < p[1]));
            for count in [-1,1,2,5,1000] {
                let expected = ids.iter().copied().filter(|&x| i64::from(id-x)<count);
                assert!(ring.list(count).map(|r|r.id).eq(expected));
            }
        }
    }
}

fn bytes() {
    for n in 0..=65535u16 {
        let pair = n.to_be_bytes();
        let [a,b] = pair.map(u32::from);
        assert_eq!(client_hash(&pair),(65599*a+b).max(1));
        assert_eq!(djbhash(u32::MAX,&pair),(5381*33*33+a*33+b) & 0x7fff_ffff);
        for i in 0..7 {
            let mut bytes = [b' ';8];
            bytes[i..i+2].copy_from_slice(&pair);
            let special = pair.iter().any(|&v| v<32 || v==34 || v==92);
            assert_eq!(string_needs_escape(u64::from_ne_bytes(bytes)),special);
        }
    }
    for n in [i64::MIN as i128-1,i64::MIN as i128,-1,0,1,i64::MAX as i128,i64::MAX as i128+1] {
        for prefix in [""," ","\t","\x0b","\r\n"] {
            let token = format!("{prefix}{n}");
            assert_eq!(strtol(token.as_bytes()),Some(n.clamp(i64::MIN.into(),i64::MAX.into()) as i64));
        }
    }
    for event in ["","a","a.b","aX","other"] {
        for (pattern,expected) in [("a",event=="a"), ("a.*",event.starts_with('a')),
            (".*",true),("a.*.b",event.starts_with('a')),("a*",false)] {
            assert_eq!(matches(event,pattern),expected);
        }
    }
    let members = ["10.0.0.0/8","192.0.2.0/24","2001:db8::/32"];
    for mut word in 0..3usize.pow(5) {
        let mut items: Vec<_> = (0..5).map(|_| {let v=members[word%3];word/=3;v}).collect();
        let canonical = |xs:&[&str]| bench::normalize(format!("define lan_subnets = {{ {} }}\n",xs.join(", ")).as_bytes());
        let sorted = canonical(&items);
        items.reverse();
        assert_eq!(canonical(&items),sorted);
        assert_eq!(bench::normalize(&sorted),sorted);
        items.pop();
        assert_ne!(canonical(&items),sorted);
    }
}

fn main() {
    use std::io::BufRead;
    masks();
    placement();
    indexes();
    bytes();
    for day in -73048..=73048_i64 {
        let instant = day*86400 + day.rem_euclid(86400);
        assert_eq!(parse_http_date(&http_date(instant)),Some(instant));
    }
    let data: Vec<_> = (0..=8192).map(|x| x as u8).collect();
    for n in (0..=256).chain([8191,8192,8193]) {
        let digest = digest::md5(&data[..n]);
        assert_eq!(digest,digest::md5_reader(&mut &data[..n]).unwrap());
        let token = reload::Checksum::of(&data[..n]);
        assert_eq!(reload::Checksum::parse(token.as_bytes()), Some(token));
        let hex = std::str::from_utf8(token.as_bytes()).unwrap();
        // Compare both raw bytes and the external text to Python's independent oracle.
        for (byte, pair) in digest.iter().zip(hex.as_bytes().chunks_exact(2)) {
            assert_eq!(u8::from_str_radix(std::str::from_utf8(pair).unwrap(),16).unwrap(),*byte);
        }
        println!("{hex}");
    }
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (n,d) = line.split_once(' ').unwrap();
        println!("{}",fractional_mean(n.parse().unwrap(),d.parse().unwrap()).to_bits());
    }
}
'''


def ratios():
    rng = Random(93482)
    for d in [2,3,7,10,257,2**32-1,2**59-1]:
        for q in [0,1,2**52-1,2**53,2**53+1,2**62,2**63-2]:
            for r in sorted({1,d//2,d-1}):
                for sign in [1,-1]:
                    yield sign * (q*d+r), d
    for _ in range(10_000):
        d = rng.randrange(2, 2**rng.randrange(2, 60))
        yield rng.randrange(-2**63, 2**63-1)*d+rng.randrange(1,d), d


def main():
    pairs = list(ratios())
    with tempfile.TemporaryDirectory() as work:
        tmp = Path(work)
        (tmp / "probe.rs").write_text(source())
        sp.run(["rustc", "--edition=2021", "-Copt-level=1", "-Coverflow-checks=yes",
                "-Adead_code", "probe.rs"], cwd=tmp, check=True, timeout=60)
        output = sp.check_output([tmp / "probe"], input="".join(f"{n} {d}\n" for n,d in pairs),
                                 text=True, timeout=60).splitlines()
    data = bytes(range(256))*33
    for i, size in enumerate([*range(257),8191,8192,8193]):
        if output[i] != md5(data[:size], usedforsecurity=False).hexdigest():
            raise ValueError(f"digest mismatch at size {size}")
    for (n,d), bits in zip(pairs, output[260:], strict=True):
        want = struct.unpack(">Q", struct.pack(">d", float(Fraction(n,d))))[0]
        if int(bits) != want:
            raise ValueError(f"rounding mismatch at {n}/{d}")
    print("Source properties passed;", len(pairs), "integer ratios matched Python Fraction")


if __name__ == "__main__":
    main()
