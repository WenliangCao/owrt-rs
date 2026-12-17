//! Benign offline packet fixtures, driven through the production scheduler.
//! The fake transport has no file descriptors and no access to the network.
use super::*;
use crate::config::Exchange;
use crate::wire::{Options, put};
use std::collections::{BTreeMap, VecDeque};
use std::net::Ipv6Addr;

#[derive(Default)]
struct Fake {
    dhcp: VecDeque<Vec<u8>>,
    ra: VecDeque<Vec<u8>>,
    sent: Vec<Vec<u8>>,
    rs: usize,
    resets: usize,
    seq: u8,
    iid_draws: u64,
    no_iid: bool,
    fail_random: bool,
    fail_send: bool,
    carrier: bool,
    wrong_link: bool,
}
impl Transport for Fake {
    fn random(&mut self) -> io::Result<[u8; 8]> {
        if self.fail_random {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.seq = self.seq.wrapping_add(1);
        Ok([self.seq, 2, 3, 4, 0, 0, 0, 0])
    }
    fn identity(&self, d: &Dhcp) -> Identity {
        Identity::new("wan6", d, [2, 0, 0, 0, 0, 1], "router.test")
    }
    fn reconfigure(&mut self, _: &Dhcp) -> io::Result<()> {
        self.resets += 1;
        self.dhcp.clear();
        Ok(())
    }
    fn carrier_changed(&mut self) -> io::Result<bool> {
        Ok(self.carrier)
    }
    fn iid(&mut self) -> Option<[u8; 8]> {
        if self.no_iid {
            return None;
        }
        self.iid_draws += 1;
        Some(self.iid_draws.to_be_bytes())
    }
    fn point_to_point(&self) -> bool {
        false
    }
    fn mac(&self) -> Option<[u8; 6]> {
        Some([2, 0, 0, 0, 0, 1])
    }
    fn index(&self) -> u32 {
        3
    }
    fn receive(&mut self, ch: Channel, buf: &mut [u8]) -> io::Result<Option<Datagram>> {
        let queue = match ch {
            Channel::Dhcp => &mut self.dhcp,
            Channel::Router => &mut self.ra,
        };
        let Some(data) = queue.pop_front() else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        buf[..data.len()].copy_from_slice(&data);
        Ok(Some(Datagram {
            length: data.len(),
            source: "fe80::1".parse().unwrap(),
            destination: "fe80::2".parse().unwrap(),
            hops: Some(255),
            interface: if self.wrong_link { 2 } else { 3 },
            port: 547,
        }))
    }
    fn send(&mut self, tx: Transmission, packet: &[u8]) -> io::Result<()> {
        assert_eq!(tx.kind.number(), packet[0]);
        if self.fail_send {
            return Err(io::ErrorKind::NetworkUnreachable.into());
        }
        self.sent.push(packet.to_vec());
        Ok(())
    }
    fn solicit(&mut self, packet: &[u8]) -> io::Result<()> {
        assert_eq!(packet[0], 133);
        self.rs += 1;
        Ok(())
    }
}
fn config(flags: &str) -> Config {
    let mut c = Config::parse(
        format!("-E -l0 {flags} wan6")
            .split_whitespace()
            .map(str::to_owned),
    )
    .unwrap();
    c.dhcp.retry[Exchange::Solicit as usize].delay = 0;
    c.dhcp.retry[Exchange::Info as usize].delay = 0;
    c
}
fn tick(d: &mut Driver<'_>, io: &mut Fake, t: u64, signals: Signals) -> bool {
    d.turn(
        io,
        Time(t * 1000),
        Ready {
            bus: false,
            link: io.carrier,
            ra: !io.ra.is_empty(),
            dhcp: !io.dhcp.is_empty(),
        },
        signals,
    )
    .unwrap()
}
fn run(d: &mut Driver<'_>, io: &mut Fake, t: u64) {
    assert!(tick(d, io, t, Signals::default()));
}
fn new<'a>(c: &'a Config, io: &mut Fake) -> Driver<'a> {
    let mut d = Driver::new(c, Time(0), io.identity(&c.dhcp));
    run(&mut d, io, 0);
    d
}
fn reply(io: &Fake, server: u8, preference: u8) -> Vec<u8> {
    let packet = io.sent.last().unwrap();
    let mut out = packet[..4].to_vec();
    out[0] = if packet[0] == 1 { 2 } else { 7 };
    put(&mut out, 1, &[0, 3, 0, 1, 2, 0, 0, 0, 0, 1]);
    put(&mut out, 2, &[0, 3, 0, 1, 2, 0, 0, 0, 0, server]);
    if packet[0] == 1 {
        put(&mut out, 7, &[preference]);
    }
    out
}
fn ia(packet: &mut Vec<u8>, id: u32, pd: bool, valid: u32) {
    let mut association = id.to_be_bytes().to_vec();
    association.extend_from_slice(&40u32.to_be_bytes());
    association.extend_from_slice(&80u32.to_be_bytes());
    let mut body = Vec::new();
    if !pd {
        body.extend_from_slice(&"2001:db8::23".parse::<Ipv6Addr>().unwrap().octets())
    }
    body.extend_from_slice(&(valid / 2).to_be_bytes());
    body.extend_from_slice(&valid.to_be_bytes());
    if pd {
        body.push(56);
        body.extend_from_slice(&"2001:db8:3400::".parse::<Ipv6Addr>().unwrap().octets());
        put(&mut body, 67, &[64, 0xab]);
    }
    put(&mut association, if pd { 26 } else { 5 }, &body);
    put(packet, if pd { 25 } else { 3 }, &association);
}
fn lease(d: &Driver<'_>, io: &Fake, server: u8, preferred: u8) -> Vec<u8> {
    let mut p = reply(io, server, preferred);
    ia(&mut p, d.client.identity.iaid.0, false, 100);
    if !d.base.hints.is_empty() {
        ia(&mut p, d.base.hints[0].id.0, true, 100)
    }
    put(
        &mut p,
        23,
        &"2001:db8::53".parse::<Ipv6Addr>().unwrap().octets(),
    );
    p
}
fn bind<'a>(c: &'a Config, io: &mut Fake) -> Driver<'a> {
    let mut d = new(c, io);
    assert_eq!(io.sent[0][0], 1);
    io.dhcp.push_back(lease(&d, io, 9, 255));
    run(&mut d, io, 1);
    assert_eq!(io.sent[1][0], 3);
    io.dhcp.push_back(lease(&d, io, 9, 0));
    run(&mut d, io, 2);
    assert!(d.client.is_bound());
    d
}
fn sent(io: &Fake) -> Vec<u8> {
    io.sent.iter().map(|p| p[0]).collect()
}
fn env(d: &Driver<'_>, t: u64) -> BTreeMap<String, String> {
    View::new(&d.client, &d.ra)
        .env(Time(t * 1000))
        .into_iter()
        .map(|(k, v)| (k.into_owned(), v))
        .collect()
}

#[test]
fn complete_lifecycle_and_valid_withdrawal() {
    let c = config("-P56:23");
    let mut io = Fake::default();
    let mut d = bind(&c, &mut io);
    assert_eq!(env(&d, 2)["ADDRESSES"], "2001:db8::23/128,50,100,40,80");
    assert_eq!(
        env(&d, 3)["PREFIXES"],
        "2001:db8:3400::/56,49,99,39,79,class=00000023,excluded=2001:db8:3400:ab::/64"
    );
    run(&mut d, &mut io, 41);
    assert_eq!(sent(&io), [1, 3]);
    run(&mut d, &mut io, 42);
    assert_eq!(sent(&io), [1, 3, 5]);
    let mut reply = reply(&io, 9, 0);
    ia(&mut reply, d.client.identity.iaid.0, false, 100);
    ia(&mut reply, 0x23, true, 0);
    io.dhcp.push_back(reply);
    run(&mut d, &mut io, 43);
    assert!(env(&d, 43)["PREFIXES"].starts_with("2001:db8:3400::/56,0,0,"));
    run(&mut d, &mut io, 83);
    let next = Options::parse(&io.sent.last().unwrap()[4..]).unwrap();
    assert!(next.first(3).is_some());
    assert!(next.first(25).is_none());
    run(&mut d, &mut io, 123);
    assert_eq!(sent(&io), [1, 3, 5, 5, 6]);
    assert!(
        Options::parse(&io.sent.last().unwrap()[4..])
            .unwrap()
            .first(2)
            .is_none()
    );
    io.dhcp.push_back(lease(&d, &io, 10, 0));
    run(&mut d, &mut io, 124);
    assert!(d.client.is_bound());
    d.unbind(&mut io, Time(125000), true);
    d.unbind(&mut io, Time(125000), true);
    assert_eq!(sent(&io), [1, 3, 5, 5, 6, 8]);
    assert_eq!(
        Options::parse(&io.sent.last().unwrap()[4..])
            .unwrap()
            .first(2)
            .unwrap()[9],
        10
    );
    assert!(!env(&d, 125).contains_key("PREFIXES"));
    assert_eq!(d.client.event_label(Action::Unbound), "EXIT");
}
#[test]
fn no_binding_restarts_request_and_t2_rebinds() {
    let c = config("");
    let mut io = Fake::default();
    let mut d = bind(&c, &mut io);
    tick(
        &mut d,
        &mut io,
        3,
        Signals {
            renew: true,
            ..Default::default()
        },
    );
    let mut reply = reply(&io, 9, 0);
    let mut a = d.client.identity.iaid.0.to_be_bytes().to_vec();
    a.resize(12, 0);
    put(&mut a, 13, &[0, 3]);
    put(&mut reply, 3, &a);
    io.dhcp.push_back(reply);
    run(&mut d, &mut io, 4);
    assert_eq!(sent(&io), [1, 3, 5, 3]);
    io.dhcp.push_back(lease(&d, &io, 9, 0));
    run(&mut d, &mut io, 5);
    assert!(d.client.is_bound());
    run(&mut d, &mut io, 85);
    assert_eq!(sent(&io), [1, 3, 5, 3, 6]);
    io.dhcp.push_back(lease(&d, &io, 10, 0));
    run(&mut d, &mut io, 105); // final expiry wins over simultaneous Reply
    assert!(!d.client.is_bound());
    assert_eq!(d.client.stats.discarded, 1);
    assert_eq!(d.client.event_label(Action::Unbound), "INVALID_STATE");
    run(&mut d, &mut io, 106);
    assert_eq!(io.sent.last().unwrap()[0], 1);
}
#[test]
fn carrier_and_shutdown_win_over_old_datagrams() {
    for mask in 0u8..32 {
        let c = config("-k");
        let mut io = Fake::default();
        let mut d = bind(&c, &mut io);
        io.carrier = mask & 1 != 0;
        if mask & 2 != 0 {
            io.dhcp.push_back(lease(&d, &io, 9, 0))
        }
        let signals = Signals {
            stop: mask & 4 != 0,
            restart: mask & 8 != 0,
            renew: mask & 16 != 0,
            child: false,
        };
        let proceed = tick(&mut d, &mut io, 3, signals);
        if mask & 4 != 0 {
            assert!(!proceed);
            d.unbind(&mut io, Time(3000), c.dhcp.release);
            assert_eq!(sent(&io), [1, 3]);
        } else if mask & 9 != 0 {
            assert!(proceed);
            assert_eq!(sent(&io), [1, 3, 8, 1]);
            assert_eq!(io.resets, 1);
            assert!(!d.client.is_bound());
        } else if mask & 16 != 0 {
            assert_eq!(sent(&io), [1, 3, 5]);
        } else {
            assert_eq!(sent(&io), [1, 3]);
        }
    }
}
#[test]
fn stateless_refresh_and_invalid_interface() {
    let c = config("-Nnone");
    let mut io = Fake::default();
    let mut d = new(&c, &mut io);
    assert_eq!(sent(&io), [11]);
    let mut packet = reply(&io, 9, 0);
    put(&mut packet, 32, &2u32.to_be_bytes());
    put(&mut packet, 24, b"\x04demo\x04test\0");
    io.wrong_link = true;
    io.dhcp.push_back(packet.clone());
    run(&mut d, &mut io, 0);
    assert!(!d.client.is_bound());
    io.wrong_link = false;
    io.dhcp.push_back(packet);
    run(&mut d, &mut io, 0);
    assert!(d.client.is_bound());
    assert_eq!(env(&d, 0)["DOMAINS"], "demo.test");
    assert_eq!(env(&d, 0)["PREFIXES"], "");
    run(&mut d, &mut io, 599);
    assert_eq!(sent(&io), [11]);
    run(&mut d, &mut io, 600);
    assert_eq!(sent(&io), [11, 11]);
}
#[test]
fn transient_failures_and_burst_budgets() {
    let c = config("");
    let mut io = Fake {
        fail_random: true,
        ..Default::default()
    };
    let mut d = new(&c, &mut io);
    assert_eq!(d.entropy_retry, Time(1000));
    assert!(io.sent.is_empty());
    io.fail_random = false;
    io.fail_send = true;
    run(&mut d, &mut io, 1);
    assert_eq!(d.client.stats.failures, 1);
    io.fail_send = false;
    run(&mut d, &mut io, 3);
    assert_eq!(sent(&io), [1]);
    for _ in 0..65 {
        io.dhcp.push_back(vec![2, 0, 0, 0])
    }
    let mut ra = vec![134, 0, 0, 0, 64, 0, 7, 8];
    ra.resize(16, 0);
    io.ra.push_back(ra);
    run(&mut d, &mut io, 4);
    assert_eq!(io.dhcp.len(), 49);
    assert_eq!(io.rs, 1);
    assert_eq!(d.ra.routes.len(), 1);
    for _ in 0..4 {
        run(&mut d, &mut io, 4)
    }
    assert_eq!(d.client.stats.discarded, 65);
    run(&mut d, &mut io, 1804);
    assert!(d.ra.routes.is_empty());
}
#[test]
fn candidate_ranking_and_fallback() {
    let mut c = config("");
    c.dhcp.retry[Exchange::Request as usize].attempts = 1;
    let mut io = Fake::default();
    let mut d = new(&c, &mut io);
    for i in [3, 6, 5, 2, 4, 1, 5, 7] {
        io.dhcp.push_back(lease(&d, &io, i, i * 10))
    }
    run(&mut d, &mut io, 1);
    for (time, choice) in [(2, 7), (4, 6), (6, 5), (8, 4), (10, 3)] {
        run(&mut d, &mut io, time);
        run(&mut d, &mut io, time);
        let options = Options::parse(&io.sent.last().unwrap()[4..]).unwrap();
        assert_eq!(options.first(2).unwrap()[9], choice);
    }
    run(&mut d, &mut io, 12);
    run(&mut d, &mut io, 12);
    assert_eq!(io.sent.last().unwrap()[0], 1);
}
#[test]
fn strict_7550_vs_access_network_workaround() {
    for strict in [false, true] {
        let c = config(if strict {
            "-P56 --strict-rfc7550"
        } else {
            "-P56"
        });
        let mut io = Fake::default();
        let mut d = new(&c, &mut io);
        let mut advert = reply(&io, 9, 255);
        ia(&mut advert, 1, true, 100);
        io.dhcp.push_back(advert);
        run(&mut d, &mut io, 1);
        let packet = io.sent.last().unwrap();
        assert_eq!(packet[0], if strict { 3 } else { 1 });
        assert_eq!(
            Options::parse(&packet[4..]).unwrap().first(3).is_some(),
            strict
        );
    }
}
#[test]
fn access_network_workaround_keeps_the_transaction() {
    // A server that delegates a prefix but offers no address, as on a SLAAC
    // uplink. Keep the real initial delay, which config() removes.
    let mut c = config("-P56");
    c.dhcp.retry[Exchange::Solicit as usize].delay = 1;
    let mut io = Fake::default();
    let mut d = new(&c, &mut io);
    run(&mut d, &mut io, 1);
    assert_eq!(sent(&io), [1]);
    let mut advert = reply(&io, 9, 0);
    ia(&mut advert, 1, true, 100);
    io.dhcp.push_back(advert);
    run(&mut d, &mut io, 1);
    assert_eq!(sent(&io), [1], "other servers may still answer");
    // The collection window ends: ask again without IA_NA, undelayed.
    run(&mut d, &mut io, 3);
    assert_eq!(sent(&io), [1, 1]);
    assert_eq!(io.sent[0][..4], io.sent[1][..4], "same transaction ID");
    let o = Options::parse(&io.sent[1][4..]).unwrap();
    assert!(o.first(3).is_none() && o.first(25).is_some());
    // Elapsed time counts from the first Solicit, in hundredths.
    let elapsed = o.first(8).unwrap();
    assert_eq!(u16::from_be_bytes([elapsed[0], elapsed[1]]), 200);
    // The first answer to a repeated Solicit is used without waiting.
    let mut advert = reply(&io, 9, 0);
    ia(&mut advert, 1, true, 100);
    io.dhcp.push_back(advert);
    run(&mut d, &mut io, 3);
    assert_eq!(sent(&io), [1, 1, 3]);
}
#[test]
fn access_network_workaround_is_not_skipped_by_queued_offers() {
    // The second Advertise answers the first Solicit but is read in the same
    // batch, before the repeated Solicit leaves. It must not cause a Request.
    for (server, preference) in [(8, 0), (8, 255), (9, 255)] {
        let c = config("-P56");
        let mut io = Fake::default();
        let mut d = new(&c, &mut io);
        for (server, preference) in [(9, 255), (server, preference)] {
            let mut advert = reply(&io, server, preference);
            ia(&mut advert, 1, true, 100);
            io.dhcp.push_back(advert);
        }
        run(&mut d, &mut io, 1);
        run(&mut d, &mut io, 1);
        assert_eq!(sent(&io), [1, 1], "server {server} preference {preference}");
        let o = Options::parse(&io.sent[1][4..]).unwrap();
        assert!(o.first(3).is_none() && o.first(25).is_some());
        let mut advert = reply(&io, 9, 0);
        ia(&mut advert, 1, true, 100);
        io.dhcp.push_back(advert);
        run(&mut d, &mut io, 1);
        assert_eq!(sent(&io), [1, 1, 3]);
    }
}

fn authenticated(io: &Fake, kind: u8) -> Vec<u8> {
    let mut p = reply(io, 9, 0);
    p[..4].copy_from_slice(&[10, 12, 34, 56]); // deliberately nonzero; §18.2.11
    put(&mut p, 19, &[kind]);
    put(&mut p, 11, &[&[0; 11][..], b"fixture"].concat());
    p
}
fn listen<'a>(cfg: &'a Config, io: &mut Fake) -> Driver<'a> {
    let mut d = new(cfg, io);
    let mut a = lease(&d, io, 9, 255);
    put(&mut a, 20, &[]);
    io.dhcp.push_back(a);
    run(&mut d, io, 1);
    io.dhcp.push_back(lease(&d, io, 9, 0));
    run(&mut d, io, 2);
    assert_eq!(d.client.label(), "BOUND_PROCESSING");
    d
}
#[test]
fn authenticated_commands_are_serialized_and_information_cannot_mask_t1() {
    let mut c = config("");
    c.dhcp.auth = crate::config::Authentication::Token;
    c.dhcp.token = Some("fixture".to_owned());
    for kind in [5, 6, 11] {
        let mut io = Fake::default();
        let mut d = listen(&c, &mut io);
        let command = authenticated(&io, kind);
        io.dhcp.push_back(command.clone());
        run(&mut d, &mut io, 3);
        assert_eq!(sent(&io), [1, 3, kind]);
        assert_eq!(d.client.label(), "RECONF_PROCESSING");
        let o = Options::parse(&io.sent.last().unwrap()[4..]).unwrap();
        assert_eq!(o.first(2).is_some(), kind != 6);
        assert_eq!(o.first(3).is_some(), kind != 11);
        io.dhcp.push_back(command);
        run(&mut d, &mut io, 3);
        assert_eq!(d.client.stats.discarded, 1);
        assert_eq!(d.client.stats.packets[9], 1);
        let response = if kind == 11 {
            reply(&io, 9, 0)
        } else {
            lease(&d, &io, 9, 0)
        };
        let origin = "fe80::1".parse().unwrap();
        let dst = "fe80::2".parse().unwrap();
        let action = d
            .client
            .receive(Time(4000), origin, dst, &response)
            .unwrap();
        assert_eq!(action.name(), "updated");
        assert_eq!(d.client.event_label(action), "BOUND");
        assert_eq!(d.client.label(), "BOUND_PROCESSING");
    }
    let mut io = Fake::default();
    let mut d = listen(&c, &mut io);
    io.dhcp.push_back(authenticated(&io, 11));
    run(&mut d, &mut io, 3);
    let unrelated = reply(&io, 10, 0);
    io.dhcp.push_back(unrelated);
    run(&mut d, &mut io, 3);
    assert_eq!(d.client.stats.discarded, 1);
    run(&mut d, &mut io, 42);
    assert_eq!(sent(&io), [1, 3, 11, 5]);
}

#[test]
fn ra_burst_only_restarts_for_a_net_change_with_dhcp() {
    let c = config("");
    let mut io = Fake::default();
    let mut d = bind(&c, &mut io);
    let mut p = vec![134, 0, 0, 0, 64, 128, 7, 8, 0, 0, 0, 0, 0, 0, 0, 0];
    p.extend_from_slice(&[3, 4, 64, 192, 0, 0, 7, 8, 0, 0, 3, 132, 0, 0, 0, 0]);
    p.extend_from_slice(&"2001:db8:3400::".parse::<Ipv6Addr>().unwrap().octets());
    let mut withdrawn = p.clone();
    withdrawn[20..28].fill(0);
    io.ra.extend([p.clone(), withdrawn]);
    run(&mut d, &mut io, 3);
    assert!(d.client.is_bound());
    assert_eq!(io.resets, 0);
    io.ra.push_back(p.clone());
    run(&mut d, &mut io, 4);
    assert_eq!(io.resets, 1);
    assert_eq!(sent(&io), [1, 3, 8, 1]);
    p[5] = 8; // flags and metric change, not the set of SLAAC prefixes
    io.ra.push_back(p);
    run(&mut d, &mut io, 5);
    assert_eq!(io.resets, 1);
    assert!(!d.ra.advertises_dhcp());
    assert_eq!(
        env(&d, 5)["RA_ROUTES"].split_whitespace().next(),
        Some("::/0,fe80::1,1800,384")
    );
}

#[test]
fn withdraw_final_delegation_before_rediscovery() {
    let c = config("-P56:23");
    let mut io = Fake::default();
    let mut d = bind(&c, &mut io);
    run(&mut d, &mut io, 42);
    let mut response = reply(&io, 9, 0);
    ia(&mut response, d.client.identity.iaid.0, false, 0);
    ia(&mut response, 0x23, true, 0);
    let now = Time(43000);
    let action = d
        .client
        .receive(
            now,
            "fe80::1".parse().unwrap(),
            "fe80::2".parse().unwrap(),
            &response,
        )
        .unwrap();
    // The pinned handler and its script writer expose the withdrawn PD
    // even if this reply leaves no other valid leases.
    assert_eq!(action.name(), "updated");
    assert_eq!(d.client.event_label(action), "RENEW_REPLY");
    assert_eq!(
        env(&d, 43)["PREFIXES"],
        "2001:db8:3400::/56,0,0,40,80,class=00000023,excluded=2001:db8:3400:ab::/64"
    );
    assert_eq!(env(&d, 43)["ADDRESSES"], "");
    assert!(!d.client.is_bound());
    d.transaction_event(&io, now, action);
    run(&mut d, &mut io, 43);
    assert_eq!(sent(&io), [1, 3, 5, 1]);
    assert!(!env(&d, 43).contains_key("PREFIXES"));
    let new = Options::parse(&io.sent.last().unwrap()[4..]).unwrap();
    assert!(new.first(2).is_none());
    assert_eq!(&new.first(25).unwrap()[25..], &[0; 16]);
}

#[test]
fn carrier_cycles_retain_the_slaac_identity() {
    // Same PIO and deterministic -i random source as carrier.c. A failed
    // first lookup must not poison later attempts. After success, neither
    // DHCP resets nor twenty down/up cycles may draw a second identity.
    let cfg = config("-irandom");
    let mut io = Fake::default();
    let mut driver = new(&cfg, &mut io);
    let ra = [
        134, 0, 0, 0, 64, 128, 7, 8, 0, 0, 0, 0, 0, 0, 0, 0, 3, 4, 64, 192, 0, 0, 14, 16, 0, 0, 7,
        8, 0, 0, 0, 0, 0x20, 1, 0x0d, 0xb8, 0x12, 0x34, 0x56, 0x78, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    io.no_iid = true;
    io.ra.push_back(ra.to_vec());
    run(&mut driver, &mut io, 0);
    assert!(driver.ra.addresses.is_empty());
    io.no_iid = false;
    for cycle in 0..=20 {
        let t = 3 * cycle;
        // Ten down/up pairs arrive as separate turns. The other ten
        // are drained together (carrier_order), ready alongside this RA.
        if cycle > 0 && cycle <= 10 {
            io.carrier = true;
            run(&mut driver, &mut io, t - 1);
            run(&mut driver, &mut io, t);
        }
        io.carrier = cycle > 10;
        io.ra.push_back(ra.to_vec());
        run(&mut driver, &mut io, t + 1);
        io.carrier = false;
        assert_eq!(io.iid_draws, 1, "cycle {cycle}");
        assert_eq!(driver.ra.addresses.len(), 1);
        assert_eq!(
            driver.ra.addresses[0].value,
            "2001:db8:1234:5678::1".parse::<Ipv6Addr>().unwrap()
        );
    }
    assert_eq!(io.resets, 31); // first managed prefix + 20 edges + 10 pairs
    let mut refresh = ra;
    refresh[20..24].copy_from_slice(&90u32.to_be_bytes());
    refresh[24..28].copy_from_slice(&45u32.to_be_bytes());
    io.ra.push_back(refresh.to_vec());
    run(&mut driver, &mut io, 62);
    assert_eq!(
        env(&driver, 62)["RA_ADDRESSES"],
        "2001:db8:1234:5678::1/64,45,90,0,0"
    );

    refresh[23] = 150;
    refresh[27] = 75;
    io.ra.push_back(refresh.to_vec());
    run(&mut driver, &mut io, 63);
    assert_eq!(
        env(&driver, 63)["RA_ADDRESSES"],
        "2001:db8:1234:5678::1/64,75,150,0,0"
    );

    refresh[20..28].fill(0);
    io.ra.push_back(refresh.to_vec());
    run(&mut driver, &mut io, 64);
    assert!(driver.ra.addresses.is_empty());
    assert_eq!(env(&driver, 64)["RA_ADDRESSES"], "");
    refresh[23] = 10;
    refresh[27] = 5;
    io.ra.push_back(refresh.to_vec());
    run(&mut driver, &mut io, 65);
    run(&mut driver, &mut io, 74);
    assert_eq!(
        env(&driver, 74)["RA_ADDRESSES"],
        "2001:db8:1234:5678::1/64,0,1,0,0"
    );
    run(&mut driver, &mut io, 75);
    assert!(driver.ra.addresses.is_empty());
    assert_eq!(io.iid_draws, 1);

    // RTM_DELLINK ends this owner (link::tests::carrier_order). A
    // supervisor's replacement must not inherit the previous identity.
    drop(driver);
    let mut replacement = Driver::new(&cfg, Time(76000), io.identity(&cfg.dhcp));
    io.ra.push_back(ra.to_vec());
    run(&mut replacement, &mut io, 76);
    assert_eq!(io.iid_draws, 2);
    assert_eq!(
        env(&replacement, 76)["RA_ADDRESSES"],
        "2001:db8:1234:5678::2/64,1800,3600,0,0"
    );
}

fn first_connect_ra(dns: bool) -> Vec<u8> {
    let mut p = vec![134, 0, 0, 0, 64, 0xc0, 7, 8, 0, 0, 0, 0, 0, 0, 0, 0];
    p.extend_from_slice(&[3, 4, 64, 192, 0, 0, 21, 24, 0, 0, 21, 24, 0, 0, 0, 0]);
    p.extend_from_slice(&"2001:db8:3400::".parse::<Ipv6Addr>().unwrap().octets());
    if dns {
        p.extend_from_slice(&[25, 3, 0, 0, 0, 0, 21, 24]);
        p.extend_from_slice(&"2001:db8::53".parse::<Ipv6Addr>().unwrap().octets());
    }
    p
}

#[test]
fn first_connect_after_router_restart_does_not_wait_for_redundant_dns() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let root = std::env::temp_dir().join(format!("odhcp6c-first-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let script = root.join("local-callback");
    let log = root.join("local-callback.out");
    fs::write(
        &script,
        r#"#!/bin/sh
printf '%s|%s|%s|%s|%s\n' "$2" "$ADDRESSES" "$RA_ADDRESSES" "$RA_ROUTES" "$RA_DNS" >> "$0.out"
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    for (flags, dns, repeat) in [
        ("-m60", true, true),
        ("-m60", true, false),
        ("-m60", false, true),
        ("-m60 -L", true, true),
        ("-m0", true, true),
    ] {
        let mut c = config(flags);
        c.script = Some(script.to_str().unwrap().to_owned());
        let mut io = Fake::default();
        let mut d = bind(&c, &mut io);
        assert_eq!(d.hooks.next(), Time(12000)); // ordinary initial binding
        assert!(!log.exists());
        io.ra.push_back(first_connect_ra(dns));
        run(&mut d, &mut io, 4);
        assert_eq!(sent(&io), [1, 3, 8, 1]);
        assert!(!d.client.is_bound());
        d.hooks.finish_test_child();
        d.service_hooks(Time(4000));
        d.hooks.finish_test_child();
        if repeat {
            io.ra.push_back(first_connect_ra(dns));
        }
        io.dhcp.push_back(lease(&d, &io, 9, 255));
        run(&mut d, &mut io, 5);
        assert_eq!(sent(&io), [1, 3, 8, 1, 3]);
        if dns {
            let at = Time(5000);
            let remaining = d.ra.dns[0].times.valid.remaining(at);
            let expected = match flags {
                "-m60 -L" => 5399,
                "-m0" => 1800,
                _ => 1799,
            };
            assert_eq!(remaining, expected);
        }
        io.dhcp.push_back(lease(&d, &io, 9, 0));
        run(&mut d, &mut io, 6);
        assert!(d.client.is_bound());
        assert_eq!(
            d.hooks.next(),
            Time(u64::MAX),
            "{flags} dns={dns} repeat={repeat}"
        );
        d.hooks.finish_test_child();
        let events = fs::read_to_string(&log).unwrap();
        let rows: Vec<_> = events.lines().collect();
        assert_eq!(rows.len(), 2, "{events}");
        assert!(rows[0].starts_with("unbound|"));
        assert!(rows[1].starts_with("bound|2001:db8::23/128,50,100,40,80|2001:db8:3400::1/64,"));
        assert!(rows[1].contains("|::/0,fe80::1,"));
        assert_eq!(rows[1].ends_with("|2001:db8::53"), dns);
        for t in 7..=22 {
            run(&mut d, &mut io, t);
            assert!(d.client.is_bound());
            assert!(env(&d, t)["RA_ROUTES"].contains("::/0,fe80::1,"));
        }
        d.hooks.finish_test_child();
        assert_eq!(fs::read_to_string(&log).unwrap(), events);
        fs::remove_file(&log).unwrap();
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn router_restart_pairing_does_not_cross_reset_or_withdrawal() {
    // -S isolates the lease clock; an unbound RA-only hook cannot wake it.
    for cause in [
        "carrier",
        "explicit",
        "no-default",
        "no-prefix",
        "extra-prefix",
    ] {
        let c = config("-m60 -S");
        let mut io = Fake::default();
        let mut d = bind(&c, &mut io);
        let mut p = first_connect_ra(true);
        io.ra.push_back(p.clone());
        run(&mut d, &mut io, 4);
        assert!(d.router_phase == RouterPhase::Reacquiring);
        let mut signals = Signals::default();
        match cause {
            "carrier" => io.carrier = true,
            "explicit" => signals.restart = true,
            _ => {
                match cause {
                    "no-default" => p[6..8].fill(0),
                    "no-prefix" => p[20..28].fill(0),
                    _ => p[37] = 1, // a second /64 during the same acquisition
                }
                io.ra.push_back(p);
            }
        }
        assert!(tick(&mut d, &mut io, 5, signals));
        assert_eq!(
            d.router_phase == RouterPhase::Reacquiring,
            cause == "extra-prefix",
            "{cause}"
        );
        io.carrier = false;
        io.dhcp.push_back(lease(&d, &io, 9, 255));
        run(&mut d, &mut io, 6);
        io.dhcp.push_back(lease(&d, &io, 9, 0));
        run(&mut d, &mut io, 7);
        assert!(d.client.is_bound());
        assert!(d.router_phase != RouterPhase::Reacquiring);
    }
}

fn blocking_callback(name: &str) -> std::path::PathBuf {
    use std::{fs, os::unix::fs::PermissionsExt};

    let root = std::env::temp_dir().join(format!("odhcp6c-{name}-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let script = root.join("callback");
    fs::write(
        &script,
        r#"#!/bin/sh
printf '%s|%s|%s\n' "$2" "$ADDRESSES" "$RA_ROUTES" >> "$0.out"
if [ "$2" = bound ] && [ -p "$0.wait" ] && [ ! -e "$0.ready" ]; then
    trap '' TERM
    exec 3< "$0.wait"
    : > "$0.ready"
    # EOF must also record completion: simply dropping the writer is
    # not proof that the driver's cancellation deadline was enforced.
    read -r resume <&3
    : > "$0.finished"
fi
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();

    root
}

fn block_bound(fifo: &std::path::Path) -> File {
    use rustix::fs::{CWD, Mode, mkfifoat};
    mkfifoat(CWD, fifo, Mode::RUSR | Mode::WUSR).unwrap();
    File::options().read(true).write(true).open(fifo).unwrap()
}

fn wait_for_bound(ready: &std::path::Path) {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    while !ready.exists() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn running_bound_does_not_replay_teardown_on_router_refresh() {
    use std::{fs, io::Write};
    let root = blocking_callback("refresh");
    let script = root.join("callback");
    let log = root.join("callback.out");
    let ready = root.join("callback.ready");
    let fifo = root.join("callback.wait");
    for (mode, flags, preference, metric) in [
        ("fast", "-m60", 0xc8, Some(384)),
        ("fast", "-m0", 0xc0, Some(512)),
        ("slow", "-m60", 0xc8, Some(384)),
        ("slow", "-m0", 0xc0, Some(512)),
        ("slow", "-m60", 0xc0, None),
        ("stuck", "-m60", 0xc8, Some(640)),
        ("withdraw", "-m60", 0xc8, None),
        ("stop", "-m60", 0xc8, None),
    ] {
        let mut c = config(flags);
        c.script = Some(script.to_str().unwrap().to_owned());
        let mut io = Fake::default();
        let mut d = bind(&c, &mut io);
        let mut ra = first_connect_ra(true);
        io.ra.push_back(ra.clone());
        run(&mut d, &mut io, 4);
        d.hooks.finish_test_child();
        io.dhcp.push_back(lease(&d, &io, 9, 255));
        run(&mut d, &mut io, 5);
        let mut gate = (mode != "fast").then(|| block_bound(&fifo));
        io.dhcp.push_back(lease(&d, &io, 9, 0));
        run(&mut d, &mut io, 6);
        if gate.is_some() {
            // The first setup was observed, but the child has NOT exited.
            wait_for_bound(&ready);
        } else {
            d.hooks.finish_test_child();
        }
        ra[5] = preference;
        io.ra.push_back(ra.clone());
        run(&mut d, &mut io, 7);
        let finished = root.join("callback.finished");
        match mode {
            "fast" => (),
            "slow" => {
                writeln!(gate.as_mut().unwrap(), "done").unwrap();
                d.hooks.finish_test_child();
                assert!(finished.exists());
                fs::remove_file(finished).unwrap();
            }
            "stuck" | "withdraw" | "stop" => {
                assert_eq!(d.hooks.next(), Time(8000));
                if mode == "stuck" {
                    // Newer snapshot, same drain deadline. TERM is ignored.
                    ra[5] = 0xd8;
                    io.ra.push_back(ra);
                    d.turn(
                        &mut io,
                        Time(7500),
                        Ready {
                            ra: true,
                            ..Ready::default()
                        },
                        Signals::default(),
                    )
                    .unwrap();
                    assert_eq!(d.hooks.next(), Time(8000));
                    d.service_hooks(Time(8000));
                    assert_eq!(d.hooks.next(), Time(9000));
                    d.service_hooks(Time(9000));
                } else {
                    d.unbind(&mut io, Time(7500), true);
                    if mode == "stop" {
                        d.publish(Time(7500), Action::Stopped);
                    }
                    assert_eq!(d.hooks.next(), Time(8500));
                    d.service_hooks(Time(8500));
                }
                assert_eq!(d.hooks.next(), Time(u64::MAX));
                drop(gate.take());
                d.hooks.finish_test_child();
                assert!(!finished.exists());
            }
            _ => unreachable!(),
        }
        drop(gate);
        if mode != "fast" {
            fs::remove_file(&fifo).unwrap();
            fs::remove_file(&ready).unwrap();
        }
        for t in 9..=22 {
            d.service_hooks(Time(t * 1000));
            d.hooks.finish_test_child();
        }
        let events = fs::read_to_string(&log).unwrap();
        let rows: Vec<_> = events.lines().collect();
        assert!(rows[0].starts_with("unbound|"));
        assert!(rows[1].starts_with("bound|2001:db8::23/128,50,100,40,80|"));
        if let Some(metric) = metric {
            assert_eq!(rows.len(), 3, "{events}");
            assert!(
                rows[2].starts_with("ra-updated|2001:db8::23/128,"),
                "{mode} {flags}: {events}"
            );
            assert!(rows[2].contains(&format!(",{metric}")), "{events}");
        } else if matches!(mode, "withdraw" | "stop") {
            assert_eq!(rows.len(), 3, "{events}");
            assert!(rows[2].starts_with(if mode == "stop" {
                "stopped|"
            } else {
                "unbound|"
            }));
        } else {
            assert_eq!(rows.len(), 2, "{events}");
        }
        fs::remove_file(&log).unwrap();
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn renew_during_bound_does_not_replay_teardown() {
    use std::{fs, io::Write};
    for mode in ["pending", "finished", "running", "stuck", "zero", "partial"] {
        let root = blocking_callback(mode);
        let mut c = config(if mode == "partial" { "-P56:23" } else { "-m60" });
        c.script = Some(root.join("callback").to_str().unwrap().to_owned());
        let mut io = Fake::default();
        let mut d = bind(&c, &mut io);
        let mut gate = matches!(mode, "running" | "stuck" | "zero" | "partial")
            .then(|| block_bound(&root.join("callback.wait")));
        let t = if mode == "pending" {
            // The original bound is still waiting for its peer at t=12.
            3
        } else {
            d.service_hooks(Time(12_000));
            if gate.is_some() {
                wait_for_bound(&root.join("callback.ready"));
            } else {
                d.hooks.finish_test_child();
            }
            13
        };
        let signals = Signals {
            renew: true,
            ..Default::default()
        };
        assert!(tick(&mut d, &mut io, t, signals));
        assert_eq!(sent(&io), [1, 3, 5]);
        let mut response = reply(&io, 9, 0);
        let valid = if mode == "zero" { 0 } else { 200 };
        ia(&mut response, d.client.identity.iaid.0, false, valid);
        if mode == "partial" {
            ia(&mut response, 0x23, true, 0);
        }
        io.dhcp.push_back(response);
        run(&mut d, &mut io, t + 1);
        assert_eq!(d.client.is_bound(), mode != "zero");
        match mode {
            "running" => writeln!(gate.as_mut().unwrap(), "done").unwrap(),
            "stuck" | "zero" | "partial" => {
                assert_eq!(d.hooks.next(), Time(15_000));
                d.service_hooks(Time(15_000));
                if mode == "stuck" {
                    assert_eq!(d.hooks.next(), Time(16_000));
                    d.service_hooks(Time(16_000));
                }
                assert_eq!(d.hooks.next(), NEVER);
            }
            _ => (),
        }
        drop(gate);
        d.hooks.finish_test_child();
        if mode == "running" {
            assert!(root.join("callback.finished").exists());
        }
        let dispatched = match mode {
            "stuck" => 16,
            "zero" | "partial" => 15,
            _ => t + 1,
        };
        d.service_hooks(Time(dispatched * 1000));
        d.hooks.finish_test_child();
        let events = fs::read_to_string(root.join("callback.out")).unwrap();
        let initial = "bound|2001:db8::23/128,40,90,30,70|\n";
        let expected = match mode {
            "pending" => "bound|2001:db8::23/128,100,200,40,80|\n".to_owned(),
            "zero" => format!("{initial}updated||\n"),
            "partial" => format!("{initial}updated|2001:db8::23/128,99,199,39,79|\n"),
            "stuck" => format!("{initial}updated|2001:db8::23/128,98,198,38,78|\n"),
            _ => format!("{initial}updated|2001:db8::23/128,100,200,40,80|\n"),
        };
        assert_eq!(events, expected, "{mode}");
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn router_refresh_keeps_an_undelivered_withdrawal() {
    use std::{fs, os::unix::fs::PermissionsExt};
    // The peer ends NA and PD, then a route-only RA arrives before a callback
    // has applied that. The stock script ignores an empty ra-updated.
    // Block either the first setup or the withdrawal itself.
    for blocked in ["bound", "updated"] {
        let root =
            std::env::temp_dir().join(format!("odhcp6c-ended-{blocked}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let script = root.join("callback");
        // Record only completed callbacks. TERM ends the blocked one early.
        fs::write(
            &script,
            format!(
                r#"#!/bin/sh
if [ "$2" = {blocked} ] && [ ! -e "$0.ready" ]; then
    exec 3< "$0.wait"
    : > "$0.ready"
    read -r resume <&3
fi
printf '%s|%s|%s|%s\n' "$2" "$ADDRESSES" "$PREFIXES" "$RA_ROUTES" >> "$0.out"
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let gate = block_bound(&root.join("callback.wait"));
        let mut c = config("-P56:23");
        c.script = Some(script.to_str().unwrap().to_owned());
        let mut io = Fake::default();
        let mut d = bind(&c, &mut io);
        d.service_hooks(Time(12_000));
        if blocked == "bound" {
            wait_for_bound(&root.join("callback.ready"));
        } else {
            d.hooks.finish_test_child();
        }
        let renew = Signals {
            renew: true,
            ..Default::default()
        };
        assert!(tick(&mut d, &mut io, 13, renew));
        let mut response = reply(&io, 9, 0);
        ia(&mut response, d.client.identity.iaid.0, false, 0);
        ia(&mut response, 0x23, true, 0);
        io.dhcp.push_back(response);
        run(&mut d, &mut io, 14);
        assert!(!d.client.is_bound());
        if blocked == "updated" {
            wait_for_bound(&root.join("callback.ready"));
        }
        // Two refreshes before the grace period ends. Keep the latest route.
        let mut ra = first_connect_ra(false);
        ra.truncate(16);
        for (now, flags) in [(14_500, 0xc0), (14_600, 0xc8)] {
            ra[5] = flags;
            io.ra.push_back(ra.clone());
            let ready = Ready {
                ra: true,
                ..Default::default()
            };
            assert!(
                d.turn(&mut io, Time(now), ready, Signals::default())
                    .unwrap()
            );
        }
        d.hooks.finish_test_child();
        d.service_hooks(Time(15_000));
        d.hooks.finish_test_child();
        drop(gate);
        let events = fs::read_to_string(root.join("callback.out")).unwrap();
        let mut seen = events.lines();
        if blocked == "updated" {
            assert!(seen.next().unwrap().starts_with("bound|2001:db8::23/128,"));
        }
        let mut last = None;
        for line in seen {
            assert!(
                line.starts_with("updated||2001:db8:3400::/56,0,0,"),
                "{events}"
            );
            last = Some(line);
        }
        let route = last.unwrap().rsplit('|').next().unwrap();
        assert!(
            route.starts_with("::/0,fe80::1,") && route.ends_with(",384"),
            "{events}"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
