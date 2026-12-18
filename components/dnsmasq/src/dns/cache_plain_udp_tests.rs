use super::*;
use crate::config::{dns::DnsConfig, lex_line};
use crate::dhcp::persistence::DnsLeaseRecord;
use crate::dns::cache::{EntryId, Policy, StalePolicy};
use crate::dns::daemon::{DnsDaemon, QueryResult};
use crate::dns::forward::Question;
use crate::dns::lease_names::{LeaseNames, LeasePolicy};
use crate::dns::upstream::OsRandom;
use crate::hosts::Hosts;
use std::net::Ipv4Addr;
use std::sync::Arc;

fn in_place_answer(
    cache: &mut Cache,
    query: &[u8],
    local: &mut LocalDnsService,
    now: i64,
    scratch: &mut Vec<u8>,
) -> Option<Result<Vec<u8>, CacheError>> {
    let mut packet = vec![0xa5; query.len().max(512)];
    packet[..query.len()].copy_from_slice(query);
    let before = packet.clone();
    let length =
        CacheContext::try_plain_udp_in_place(cache, &mut packet, query.len(), local, now, scratch);
    match length {
        Some(length) => {
            assert!(packet[length..].iter().all(|&byte| byte == 0xa5));
            packet.truncate(length);
            Some(Ok(packet))
        }
        None => {
            assert_eq!(packet, before, "fallback changed packet bytes");
            None
        }
    }
}

fn name(value: &str) -> Name {
    Name::from_ascii(value).unwrap()
}

fn query(owner: &Name, rrtype: u16) -> Vec<u8> {
    let mut writer = PacketWriter::new(0x1234, 0x0100, 512).unwrap();
    writer.question(owner, rrtype, 1).unwrap();
    writer.finish()
}

fn address(owner: Name, rrtype: u16, last: u8) -> Record {
    Record {
        name: owner,
        kind: if rrtype == 1 { Kind::Ipv4 } else { Kind::Ipv6 },
        negative: false,
        data: if rrtype == 1 {
            vec![192, 0, 2, last]
        } else {
            vec![last; 16]
        },
    }
}

fn insert(cache: &mut Cache, counters: &mut CacheCounters, record: Record) -> EntryId {
    cache.start_insert();
    let id = cache.insert_counted(record, 100, 60, counters).unwrap();
    assert!(cache.commit_counted(counters));
    id
}

fn fixture(owner: &Name, rrtype: u16, policy: Policy) -> (Cache, CacheCounters, LocalDnsService) {
    // C permits at most capacity/10 long names; keep the boundary fixture insertable.
    let capacity = if owner.dnsmasq_bytes_len() >= 75 {
        10
    } else {
        4
    };
    let mut cache = Cache::new(capacity, policy);
    let mut counters = CacheCounters::default();
    insert(&mut cache, &mut counters, address(owner.clone(), rrtype, 7));
    for index in 0..3 {
        insert(
            &mut cache,
            &mut counters,
            address(name(&format!("other{index}.test")), 1, index),
        );
    }
    let mut local = LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);
    local.recycle_cached_reply(vec![0xee; 128]);
    (cache, counters, local)
}

fn general(
    cache: &mut Cache,
    local: &mut LocalDnsService,
    packet: &[u8],
    now: i64,
) -> Option<QueryResult> {
    let header = Header::parse(packet).unwrap();
    let question = Question::parse_with_header(packet, header).unwrap();
    DnsDaemon::<OsRandom>::answer_local_or_cached(
        Some(cache),
        packet,
        header,
        &question,
        local,
        now,
        true,
        false,
    )
    .unwrap()
    .answer
}

fn entries(cache: &Cache) -> String {
    format!("{:?}", cache.entries().collect::<Vec<_>>())
}

// Exercise externally visible eviction order rather than exposing the LRU's
// private links solely for tests. Time 100 keeps the original records live.
fn eviction_trace(cache: &Cache, counters: CacheCounters) -> Vec<(String, CacheCounters)> {
    let mut cache = cache.snapshot();
    let mut counters = counters;
    (0..cache.capacity())
        .map(|index| {
            insert(
                &mut cache,
                &mut counters,
                address(name(&format!("evict{index}.test")), 1, 99),
            );
            (entries(&cache), counters)
        })
        .collect()
}

fn reject_unchanged(
    cache: &mut Cache,
    counters: CacheCounters,
    local: &mut LocalDnsService,
    packet: &[u8],
    now: i64,
) {
    let before_entries = entries(cache);
    let before_evictions = eviction_trace(cache, counters);
    let before_hosts = local.hosts.entries().to_vec();
    let before_leases = Arc::clone(&local.leases);
    let before_config = Arc::clone(&local.config);
    let before_buffer = local.cached_reply_buffer.clone();
    let before_capacity = local.cached_reply_buffer.capacity();
    let witness = name("other0.test");
    let (_, hint) = cache.inspect_name(&witness, 100);
    let witness_id =
        cache.single_fresh_address_id_with_hint(&witness, Kind::Ipv4, 100, hint.as_ref());
    let mut scratch = Vec::with_capacity(64);
    assert!(in_place_answer(cache, packet, local, now, &mut scratch).is_none());
    assert_eq!(
        entries(cache),
        before_entries,
        "fallback changed records/expiry"
    );
    assert_eq!(
        eviction_trace(cache, counters),
        before_evictions,
        "fallback changed LRU/eviction counts"
    );
    assert_eq!(
        cache.single_fresh_address_id_with_hint(&witness, Kind::Ipv4, 100, hint.as_ref()),
        witness_id,
        "fallback invalidated an existing name-revision hint"
    );
    assert!(
        Arc::ptr_eq(&before_leases, &local.leases),
        "fallback detached lease publication"
    );
    assert!(Arc::ptr_eq(&before_config, &local.config));
    assert_eq!(local.hosts.entries(), before_hosts);
    assert_eq!(local.cached_reply_buffer, before_buffer);
    assert_eq!(local.cached_reply_buffer.capacity(), before_capacity);
    assert!(local.take_query_events().is_empty());
}

#[test]
fn plain_hit_matches_original_bytes_ttl_lru_and_counted_eviction() {
    for owner in [name("hit.test"), name("HiT.test"), Name::root()] {
        for rrtype in [1, 28] {
            for policy in [
                Policy::default(),
                Policy {
                    max_reply_ttl: 7,
                    ..Policy::default()
                },
                Policy {
                    stale: StalePolicy::Forever,
                    ..Policy::default()
                },
            ] {
                for now in [99, 100, 159, 160] {
                    if now == 160 && policy.stale == StalePolicy::Disabled {
                        continue;
                    }
                    for capacity in [0, 64, 128, 512] {
                        let (mut left, counters, mut reference) = fixture(&owner, rrtype, policy);
                        let mut right = left.snapshot();
                        let mut candidate =
                            LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);
                        reference.cached_reply_buffer = vec![0xab; capacity];
                        candidate.cached_reply_buffer = vec![0xab; capacity];
                        let packet = query(&owner, rrtype);
                        let expected = general(&mut left, &mut reference, &packet, now).unwrap();
                        let mut scratch = Vec::with_capacity(64);
                        let actual =
                            in_place_answer(&mut right, &packet, &mut candidate, now, &mut scratch)
                                .expect("fresh single address is eligible")
                                .unwrap();
                        assert_eq!(expected, QueryResult::Cached(actual.clone()));
                        let message = Message::parse(&actual).unwrap();
                        let answer = message.records(Section::Answer).next().unwrap();
                        let ttl = (160i64 - now) as u32;
                        assert_eq!(
                            answer.ttl,
                            if policy.max_reply_ttl == 0 {
                                ttl
                            } else {
                                ttl.min(7)
                            }
                        );
                        assert_eq!(entries(&left), entries(&right));
                        assert_eq!(
                            eviction_trace(&left, counters),
                            eviction_trace(&right, counters)
                        );
                        assert!(reference.take_query_events().is_empty());
                        assert!(candidate.take_query_events().is_empty());
                        assert!(scratch.capacity() >= owner.as_wire().len());
                        // A subsequent client must receive its own ID; the
                        // reusable reply must not retain previous packet data.
                        candidate.recycle_cached_reply(actual);
                        let mut next = packet.clone();
                        next[..2].copy_from_slice(&0x5678u16.to_be_bytes());
                        let answer =
                            in_place_answer(&mut right, &next, &mut candidate, now, &mut scratch)
                                .unwrap()
                                .unwrap();
                        assert_eq!(&answer[..2], &0x5678u16.to_be_bytes());
                    }
                }
            }
        }
    }
}

#[test]
fn plain_dual_family_hit_matches_general_bytes_and_eviction_order() {
    for owner in [name("dual.example"), name("DuAl.example")] {
        for order in [[1, 28], [28, 1]] {
            for round_robin in [false, true] {
                let mut reference = Cache::new(8, Policy::default());
                let mut counters = CacheCounters::default();
                for rrtype in order {
                    insert(
                        &mut reference,
                        &mut counters,
                        address(owner.clone(), rrtype, 7),
                    );
                }
                insert(
                    &mut reference,
                    &mut counters,
                    address(name("other.example"), 1, 8),
                );
                let mut actual = reference.snapshot();
                let mut local = LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);
                Arc::make_mut(&mut local.config).no_round_robin = !round_robin;
                for rrtype in [1, 28, 1, 28] {
                    let packet = query(&owner, rrtype);
                    let header = Header::parse(&packet).unwrap();
                    let question = Question::parse_with_header(&packet, header).unwrap();
                    // Bypass every shortcut in the reference, including the
                    // general owner's newly eligible dual-family hint.
                    let expected = CacheContext::answer_records_general(
                        &mut reference,
                        &question,
                        header,
                        101,
                        &mut local,
                        512,
                        false,
                        false,
                        None,
                    )
                    .unwrap()
                    .packet
                    .unwrap();
                    let answer = in_place_answer(
                        &mut actual,
                        &packet,
                        &mut local,
                        101,
                        &mut Vec::with_capacity(64),
                    )
                    .expect("one address per family is eligible")
                    .unwrap();
                    assert_eq!(answer, expected);
                    assert_eq!(entries(&actual), entries(&reference));
                    assert_eq!(
                        eviction_trace(&actual, counters),
                        eviction_trace(&reference, counters)
                    );
                }
            }
        }
    }
}

#[test]
fn plain_dual_family_rejects_other_member_expiry_and_invalid_addresses() {
    let owner = name("dual.example");
    for requested in [1, 28] {
        let other = if requested == 1 { 28 } else { 1 };
        for mode in [
            "expired",
            "stale",
            "negative",
            "wrong-length",
            "third-record",
        ] {
            let policy = Policy {
                stale: if mode == "stale" {
                    StalePolicy::Forever
                } else {
                    StalePolicy::Disabled
                },
                ..Policy::default()
            };
            let mut cache = Cache::new(8, policy);
            let mut counters = CacheCounters::default();
            insert(
                &mut cache,
                &mut counters,
                address(owner.clone(), requested, 7),
            );
            cache.start_insert();
            let mut record = address(owner.clone(), other, 8);
            if mode == "negative" {
                record.negative = true;
                record.data.clear();
            }
            if mode == "wrong-length" {
                record.data.pop();
            }
            cache
                .insert_counted(
                    record,
                    100,
                    if mode == "expired" || mode == "stale" {
                        1
                    } else {
                        60
                    },
                    &mut counters,
                )
                .unwrap();
            if mode == "third-record" {
                cache
                    .insert_counted(address(owner.clone(), other, 9), 100, 60, &mut counters)
                    .unwrap();
            }
            assert!(cache.commit_counted(&mut counters));
            let mut local = LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);
            reject_unchanged(
                &mut cache,
                counters,
                &mut local,
                &query(&owner, requested),
                102,
            );
        }
    }
}

#[test]
fn plain_packet_rejections_leave_semantics_untouched() {
    let owner = name("hit.test");
    let original = query(&owner, 1);
    let mut packets = Vec::new();
    for bit in 0..16 {
        let mut packet = original.clone();
        packet[2..4].copy_from_slice(&(0x0100u16 ^ (1 << bit)).to_be_bytes());
        packets.push(packet);
    }
    for offset in [4, 6, 8, 10] {
        let mut packet = original.clone();
        packet[offset..offset + 2].copy_from_slice(&2u16.to_be_bytes());
        packets.push(packet);
    }
    for rrtype in [5, 16, 255] {
        packets.push(query(&owner, rrtype));
    }
    let mut wrong_class = original.clone();
    let length = wrong_class.len();
    wrong_class[length - 2..].copy_from_slice(&3u16.to_be_bytes());
    packets.push(wrong_class);
    let mut opt = original.clone();
    opt[10..12].copy_from_slice(&1u16.to_be_bytes());
    opt.extend_from_slice(&[0, 0, 41, 4, 208, 0, 0, 0, 0, 0, 0]);
    packets.push(opt);
    let mut trailing = original.clone();
    trailing.push(0);
    packets.push(trailing);
    packets.push(vec![0; 1233]);
    // The valid pointer resolves to the original name after the fixed fields.
    let mut compressed = original[..12].to_vec();
    compressed.extend_from_slice(&[0xc0, 18, 0, 1, 0, 1]);
    compressed.extend_from_slice(owner.as_wire());
    assert!(Question::parse(&compressed).is_ok());
    packets.push(compressed);
    for end in 0..original.len() {
        packets.push(original[..end].to_vec());
    }
    for packet in packets {
        let (mut cache, counters, mut local) = fixture(&owner, 1, Policy::default());
        reject_unchanged(&mut cache, counters, &mut local, &packet, 101);
    }
}

#[test]
fn cache_miss_stale_expired_multiple_negative_and_cname_fall_back() {
    let owner = name("hit.test");
    let packet = query(&owner, 1);
    for (policy, now) in [
        (Policy::default(), 160),
        (Policy::default(), 161),
        (
            Policy {
                stale: StalePolicy::Forever,
                ..Policy::default()
            },
            161,
        ),
        (
            Policy {
                stale: StalePolicy::Seconds(30),
                ..Policy::default()
            },
            190,
        ),
    ] {
        let (mut cache, counters, mut local) = fixture(&owner, 1, policy);
        reject_unchanged(&mut cache, counters, &mut local, &packet, now);
    }
    for mode in [
        "missing",
        "wrong-family",
        "multiple",
        "negative",
        "cname",
        "invalid-address",
    ] {
        let (mut cache, mut counters, mut local) = fixture(&owner, 1, Policy::default());
        cache.clear();
        match mode {
            "missing" => {}
            "wrong-family" => {
                insert(&mut cache, &mut counters, address(owner.clone(), 28, 7));
            }
            "multiple" => {
                cache.start_insert();
                cache.insert(address(owner.clone(), 1, 7), 100, 60).unwrap();
                cache.insert(address(owner.clone(), 1, 8), 100, 60).unwrap();
                assert!(cache.commit_counted(&mut counters));
                assert_eq!(cache.entries().count(), 2);
            }
            "negative" => {
                insert(
                    &mut cache,
                    &mut counters,
                    Record {
                        name: owner.clone(),
                        kind: Kind::NxDomain,
                        negative: true,
                        data: vec![],
                    },
                );
            }
            "cname" => {
                cache.start_insert();
                let target = cache
                    .insert(address(name("target.test"), 1, 9), 100, 60)
                    .unwrap();
                let alias = cache
                    .insert(
                        Record {
                            name: owner.clone(),
                            kind: Kind::Cname,
                            negative: false,
                            data: name("target.test").as_wire().to_vec(),
                        },
                        100,
                        60,
                    )
                    .unwrap();
                assert!(cache.set_cname_target(alias, target));
                assert!(cache.commit_counted(&mut counters));
            }
            "invalid-address" => {
                insert(
                    &mut cache,
                    &mut counters,
                    Record {
                        name: owner.clone(),
                        kind: Kind::Ipv4,
                        negative: false,
                        data: vec![1, 2, 3],
                    },
                );
            }
            _ => unreachable!(),
        }
        reject_unchanged(&mut cache, counters, &mut local, &packet, 101);
    }
}

#[test]
fn local_configuration_owns_fallback_before_cache() {
    for directive in [
        "cname=hit.test,target.test",
        "dns-rr=hit.test,1,c0000263",
        "address=/hit.test/192.0.2.99",
        "address=/hit.test/#",
        "local=/hit.test/",
        "interface-name=hit.test,eth0",
        "synth-domain=test,192.0.2.1,192.0.2.20,host-",
        "filter-A",
        "add-mac",
    ] {
        let owner = name("hit.test");
        let (mut cache, counters, mut local) = fixture(&owner, 1, Policy::default());
        Arc::make_mut(&mut local.config)
            .apply(&lex_line(directive.as_bytes()).unwrap().unwrap())
            .unwrap();
        reject_unchanged(&mut cache, counters, &mut local, &query(&owner, 1), 101);
    }
    for mode in ["host", "unpublished-hosts", "logging"] {
        let owner = name("localhost");
        let (mut cache, counters, mut local) = fixture(&owner, 1, Policy::default());
        match mode {
            "host" => {
                assert!(local.hosts.insert(
                    b"localhost".to_vec(),
                    Ipv4Addr::LOCALHOST.into(),
                    60,
                    0
                ));
            }
            "unpublished-hosts" => {
                local.hosts.begin_bulk(1232, 4, 4).unwrap();
            }
            "logging" => {
                local.query_logging = true;
            }
            _ => unreachable!(),
        }
        let packet = query(&owner, 1);
        reject_unchanged(&mut cache, counters, &mut local, &packet, 101);
        if mode == "host" {
            assert!(matches!(
                general(&mut cache, &mut local, &packet, 101),
                Some(QueryResult::Local(_))
            ));
        }
    }
}

#[test]
fn lease_ownership_and_sticky_expiry_are_left_to_original_lookup() {
    let owner = name("hit.test");
    for (lease_name, expires, now) in [
        (b"hit.test".as_slice(), Some(150), 101),
        (b"hit.test".as_slice(), Some(100), 101),
        (b"hit.test".as_slice(), None, 101),
    ] {
        let (mut cache, counters, mut local) = fixture(&owner, 1, Policy::default());
        local.leases = Arc::new(LeaseNames::build(
            &[DnsLeaseRecord {
                name: lease_name,
                address: Ipv4Addr::new(192, 0, 2, 99),
                expires,
            }],
            &mut local.hosts,
            &[],
            LeasePolicy::default(),
            &mut (),
        ));
        let packet = query(&owner, 1);
        reject_unchanged(&mut cache, counters, &mut local, &packet, now);
        if lease_name == b"hit.test" && expires == Some(100) {
            assert_eq!(local.leases.active_entries().count(), 1);
            assert!(matches!(
                general(&mut cache, &mut local, &packet, now),
                Some(QueryResult::Cached(_))
            ));
            assert_eq!(local.leases.active_entries().count(), 0);
            assert!(
                local.leases.lookup(lease_name, 99).next().is_none(),
                "expiry stays removed after clock rollback"
            );
        }
    }
}

#[test]
fn replacement_generation_and_rejected_parse_cannot_reuse_an_old_answer() {
    let owner = name("hit.test");
    let packet = query(&owner, 1);
    let (mut cache, mut counters, mut local) = fixture(&owner, 1, Policy::default());
    let mut scratch = Vec::with_capacity(64);
    let first = in_place_answer(&mut cache, &packet, &mut local, 101, &mut scratch)
        .unwrap()
        .unwrap();
    local.recycle_cached_reply(first);
    assert!(in_place_answer(
        &mut cache,
        &packet[..packet.len() - 1],
        &mut local,
        101,
        &mut scratch
    )
    .is_none());
    cache.clear();
    insert(&mut cache, &mut counters, address(owner, 1, 99));
    let actual = in_place_answer(&mut cache, &packet, &mut local, 101, &mut scratch)
        .unwrap()
        .unwrap();
    let mut reference_cache = cache.snapshot();
    let mut reference_local = LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);
    assert_eq!(
        general(&mut reference_cache, &mut reference_local, &packet, 101),
        Some(QueryResult::Cached(actual.clone()))
    );
    assert_eq!(
        Message::parse(&actual)
            .unwrap()
            .records(Section::Answer)
            .next()
            .unwrap()
            .rdata,
        &[192, 0, 2, 99]
    );
}

#[test]
fn in_place_bounds_and_long_names_preserve_fallback_bytes() {
    let longest = [
        "A".repeat(63),
        "b".repeat(63),
        "C".repeat(63),
        "d".repeat(61),
    ]
    .join(".");
    for owner in [name("short.test"), name(&longest)] {
        for rrtype in [1, 28] {
            let query = query(&owner, rrtype);
            let answer_len = query.len() + if rrtype == 1 { 16 } else { 28 };
            for capacity in [query.len(), answer_len - 1, answer_len, 512] {
                let (mut left, counters, mut reference) =
                    fixture(&owner, rrtype, Policy::default());
                let mut right = left.snapshot();
                let mut candidate =
                    LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);
                let mut packet = vec![0xa5; capacity];
                packet[..query.len()].copy_from_slice(&query);
                let before = packet.clone();
                let mut scratch = Vec::with_capacity(256);
                let actual = CacheContext::try_plain_udp_in_place(
                    &mut right,
                    &mut packet,
                    query.len(),
                    &mut candidate,
                    101,
                    &mut scratch,
                );
                if capacity < answer_len {
                    assert!(actual.is_none());
                    assert_eq!(packet, before);
                    assert_eq!(
                        eviction_trace(&left, counters),
                        eviction_trace(&right, counters)
                    );
                } else {
                    assert_eq!(actual, Some(answer_len));
                    assert_eq!(
                        general(&mut left, &mut reference, &query, 101),
                        Some(QueryResult::Cached(packet[..answer_len].to_vec()))
                    );
                    assert_eq!(&packet[answer_len..], &before[answer_len..]);
                }
            }
            let (mut cache, counters, mut local) = fixture(&owner, rrtype, Policy::default());
            local.max_udp = answer_len - 1;
            reject_unchanged(&mut cache, counters, &mut local, &query, 101);
        }
    }
}

#[test]
fn unrelated_expired_lease_does_not_disable_a_plain_hit_or_expire_globally() {
    let owner = name("hit.test");
    let (mut left, counters, mut reference) = fixture(&owner, 1, Policy::default());
    reference.leases = Arc::new(LeaseNames::build(
        &[DnsLeaseRecord {
            name: b"unrelated.test",
            address: Ipv4Addr::new(192, 0, 2, 99),
            expires: Some(100),
        }],
        &mut reference.hosts,
        &[],
        LeasePolicy::default(),
        &mut (),
    ));
    let mut right = left.snapshot();
    let mut candidate = LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);
    candidate.leases = Arc::clone(&reference.leases);
    let generation = Arc::clone(&candidate.leases);
    let packet = query(&owner, 1);
    let expected = general(&mut left, &mut reference, &packet, 101);
    let actual = in_place_answer(
        &mut right,
        &packet,
        &mut candidate,
        101,
        &mut Vec::with_capacity(64),
    )
    .expect("an unrelated lease does not own this name")
    .unwrap();
    assert_eq!(expected, Some(QueryResult::Cached(actual)));
    assert!(Arc::ptr_eq(&generation, &candidate.leases));
    assert_eq!(candidate.leases.active_entries().count(), 1);
    assert_eq!(
        eviction_trace(&left, counters),
        eviction_trace(&right, counters)
    );
}

#[test]
fn plain_name_constructor_matches_general_decode_and_rejects_pointers() {
    let mut names = vec![vec![0]];
    for byte in 0..=255 {
        for length in [1, 63] {
            let mut wire = vec![length];
            wire.extend(std::iter::repeat_n(byte, usize::from(length)));
            wire.extend_from_slice(&[1, b'A', 0]);
            names.push(wire);
        }
    }
    let longest = [
        "A".repeat(63),
        "b".repeat(63),
        "C".repeat(63),
        "d".repeat(61),
    ]
    .join(".");
    names.push(name(&longest).as_wire().to_vec());
    let mut scratch = Vec::with_capacity(256);
    for wire in names {
        let (expected, end) = super::super::wire::decode_name(&wire, 0, 0).unwrap();
        assert_eq!(end, wire.len());
        let actual = Name::from_uncompressed_reusing(&wire, &mut scratch).unwrap();
        assert_eq!(actual, expected);
        scratch = actual.into_wire_buffer();
        for end in 0..wire.len() {
            let before = scratch.clone();
            assert!(Name::from_uncompressed_reusing(&wire[..end], &mut scratch).is_none());
            assert_eq!(scratch, before, "a rejected plain parse keeps scratch too");
        }
    }
    for invalid in [vec![], vec![0, 0], vec![0xc0, 0], vec![64, 0], vec![0; 256]] {
        assert!(Name::from_uncompressed_reusing(&invalid, &mut scratch).is_none());
    }
}

#[test]
fn plain_unrelated_local_rules_keep_public_hits_eligible() {
    // OpenWrt supplies local and RFC6761 rules even when no local name is queried.
    for directive in [
        "local=/lan/",
        "local=/invalid/",
        "local=/localhost/",
        "address=/blocked.test/192.0.2.99",
        "address=/blocked.test/#",
    ] {
        for rrtype in [1, 28] {
            let owner = name("Public.Example");
            let (mut cache, counters, mut local) = fixture(&owner, rrtype, Policy::default());
            Arc::make_mut(&mut local.config)
                .apply(&lex_line(directive.as_bytes()).unwrap().unwrap())
                .unwrap();
            let mut reference_cache = cache.snapshot();
            let mut reference =
                LocalDnsService::new((*local.config).clone(), Hosts::new(), 60, 1232);
            let packet = query(&owner, rrtype);
            let expected = general(&mut reference_cache, &mut reference, &packet, 101);
            let actual = in_place_answer(
                &mut cache,
                &packet,
                &mut local,
                101,
                &mut Vec::with_capacity(256),
            )
            .expect("an unrelated local rule cannot own this public name")
            .unwrap();
            assert_eq!(expected, Some(QueryResult::Cached(actual)));
            assert_eq!(
                eviction_trace(&cache, counters),
                eviction_trace(&reference_cache, counters)
            );
        }
    }
}

#[test]
fn plain_local_rule_matching_preserves_boundaries_wildcards_and_binary_fallback() {
    for (directive, owner, eligible) in [
        ("local=/lan/", "LAN", false),
        ("local=/lan/", "a.LaN", false),
        ("local=/lan/", "notlan", true),
        ("local=/lan/", "lan.example", true),
        ("local=//", "printer", false),
        ("local=//", "printer.example", true),
        ("local=/*blocked.test/", "notblocked.test", false),
        ("local=/*.blocked.test/", "blocked.test", true),
        ("local=/*.blocked.test/", "x.blocked.test", false),
        ("local=/*.blocked.test/", "notblocked.test", true),
        ("address=/#/192.0.2.99", "public.example", false),
    ] {
        for rrtype in [1, 28] {
            let owner = name(owner);
            let (mut cache, counters, mut local) = fixture(&owner, rrtype, Policy::default());
            Arc::make_mut(&mut local.config)
                .apply(&lex_line(directive.as_bytes()).unwrap().unwrap())
                .unwrap();
            let packet = query(&owner, rrtype);
            if eligible {
                let mut reference_cache = cache.snapshot();
                let mut reference =
                    LocalDnsService::new((*local.config).clone(), Hosts::new(), 60, 1232);
                let expected = general(&mut reference_cache, &mut reference, &packet, 101);
                let actual = in_place_answer(
                    &mut cache,
                    &packet,
                    &mut local,
                    101,
                    &mut Vec::with_capacity(256),
                )
                .expect("unmatched suffix retains a plain cached answer")
                .unwrap();
                assert_eq!(expected, Some(QueryResult::Cached(actual)));
            } else {
                reject_unchanged(&mut cache, counters, &mut local, &packet, 101);
            }
        }
    }
    for byte in [0, 1, b'.'] {
        let wire = [1, byte, 7, b'e', b'x', b'a', b'm', b'p', b'l', b'e', 0];
        let owner = super::super::wire::decode_name(&wire, 0, 0).unwrap().0;
        let (mut cache, counters, mut local) = fixture(&owner, 1, Policy::default());
        Arc::make_mut(&mut local.config)
            .apply(&lex_line(b"local=/lan/").unwrap().unwrap())
            .unwrap();
        reject_unchanged(&mut cache, counters, &mut local, &query(&owner, 1), 101);
    }
}

fn fast_in_place_answer(
    cache: &mut Cache,
    query: &[u8],
    local: &mut LocalDnsService,
    now: i64,
) -> Option<Vec<u8>> {
    let mut packet = vec![0xa5; query.len().max(1232)];
    packet[..query.len()].copy_from_slice(query);
    let before = packet.clone();
    let length =
        CacheContext::try_fast_udp_in_place(cache, &mut packet, query.len(), local, now, None)
            .map(|(len, _)| len);
    match length {
        Some(length) => {
            assert!(packet[length..].iter().all(|&byte| byte == 0xa5));
            packet.truncate(length);
            Some(packet)
        }
        None => {
            assert_eq!(packet, before, "fast fallback changed packet bytes");
            None
        }
    }
}

fn edns_query(
    owner: &Name,
    rrtype: u16,
    flags: u16,
    udp_size: u16,
    opt_ttl: u32,
    rdata: &[u8],
) -> Vec<u8> {
    let mut writer = PacketWriter::new(0x4321, flags, 1232).unwrap();
    writer.question(owner, rrtype, 1).unwrap();
    let mut packet = writer.finish();
    packet[10..12].copy_from_slice(&1u16.to_be_bytes());
    packet.extend_from_slice(&[0, 0, 41]);
    packet.extend_from_slice(&udp_size.to_be_bytes());
    packet.extend_from_slice(&opt_ttl.to_be_bytes());
    packet.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
    packet.extend_from_slice(rdata);
    packet
}

#[test]
fn fast_in_place_handles_edns0_ad_cd_cookie_and_multi_rrset_round_robin() {
    let owner = name("Multi.Example");
    for rrtype in [1u16, 28] {
        for round_robin in [true, false] {
            let mut reference = Cache::new(16, Policy::default());
            let mut counters = CacheCounters::default();
            reference.start_insert();
            for last in 1..=4u8 {
                reference
                    .insert_counted(address(owner.clone(), rrtype, last), 100, 60, &mut counters)
                    .unwrap();
            }
            reference
                .insert_counted(
                    address(owner.clone(), if rrtype == 1 { 28 } else { 1 }, 99),
                    100,
                    60,
                    &mut counters,
                )
                .unwrap();
            assert!(reference.commit_counted(&mut counters));
            insert(
                &mut reference,
                &mut counters,
                address(name("other.test"), 1, 5),
            );
            let mut actual = reference.snapshot();

            let mut ref_local = LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);
            Arc::make_mut(&mut ref_local.config).no_round_robin = !round_robin;
            let mut act_local =
                LocalDnsService::new((*ref_local.config).clone(), Hosts::new(), 60, 1232);

            let cookie = [0, 10, 0, 8, 1, 2, 3, 4, 5, 6, 7, 8];
            let queries = [
                query(&owner, rrtype),
                edns_query(&owner, rrtype, 0x0100, 1232, 0, &[]),
                edns_query(&owner, rrtype, 0x0120, 4096, 0, &[]),
                edns_query(&owner, rrtype, 0x0110, 1232, 0, &cookie),
                edns_query(&owner, rrtype, 0x0130, 512, 0, &cookie),
            ];
            for pkt in &queries {
                let expected = general(&mut reference, &mut ref_local, pkt, 101).unwrap();
                let got = fast_in_place_answer(&mut actual, pkt, &mut act_local, 101)
                    .expect("eligible EDNS0/multi-RRset hit must use fast path");
                assert_eq!(expected, QueryResult::Cached(got));
                assert_eq!(entries(&actual), entries(&reference));
                assert_eq!(
                    eviction_trace(&actual, counters),
                    eviction_trace(&reference, counters)
                );
            }
        }
    }
}

#[test]
fn fast_in_place_rejects_do_bit_fit_boundary_and_local_rules_unchanged() {
    let owner = name("hit.test");
    let (mut cache, counters, mut local) = fixture(&owner, 1, Policy::default());
    // DO=1 must fall back without mutating packet or cache.
    let do_pkt = edns_query(&owner, 1, 0x0120, 1232, 0x8000, &[]);
    let before = eviction_trace(&cache, counters);
    assert!(fast_in_place_answer(&mut cache, &do_pkt, &mut local, 101).is_none());
    assert_eq!(eviction_trace(&cache, counters), before);

    // OPT fit boundary: answer_end + 15 > edns_packet_max must fall back.
    local.edns_packet_max = 50;
    let opt_pkt = edns_query(&owner, 1, 0x0100, 1232, 0, &[]);
    assert!(fast_in_place_answer(&mut cache, &opt_pkt, &mut local, 101).is_none());
    assert_eq!(eviction_trace(&cache, counters), before);
}

#[test]
fn fast_in_place_handles_reverse_ptr_and_nxdomain_identically_to_general_path() {
    let mut reference = Cache::new(32, Policy::default());
    let mut counters = CacheCounters::default();
    reference.start_insert();
    reference
        .insert_counted(
            Record {
                name: name("alpha.rev.test"),
                kind: Kind::ReverseIpv4,
                negative: false,
                data: vec![192, 0, 2, 10],
            },
            100,
            60,
            &mut counters,
        )
        .unwrap();
    reference
        .insert_counted(
            Record {
                name: name("beta.rev.test"),
                kind: Kind::ReverseIpv4,
                negative: false,
                data: vec![192, 0, 2, 10],
            },
            100,
            60,
            &mut counters,
        )
        .unwrap();
    reference
        .insert_counted(
            Record {
                name: name("missing.test"),
                kind: Kind::NxDomain,
                negative: true,
                data: Vec::new(),
            },
            100,
            60,
            &mut counters,
        )
        .unwrap();
    assert!(reference.commit_counted(&mut counters));
    insert(
        &mut reference,
        &mut counters,
        address(name("other.test"), 1, 9),
    );
    let mut actual = reference.snapshot();

    let mut ref_local = LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);
    let mut act_local = LocalDnsService::new(DnsConfig::default(), Hosts::new(), 60, 1232);

    let ptr_name = name("10.2.0.192.in-addr.arpa");
    let nx_name = name("missing.test");
    let queries = [
        query(&ptr_name, 12),
        edns_query(&ptr_name, 12, 0x0120, 1232, 0, &[]),
        query(&nx_name, 1),
        edns_query(&nx_name, 28, 0x0120, 1232, 0, &[]),
    ];
    for pkt in &queries {
        let expected = general(&mut reference, &mut ref_local, pkt, 101).unwrap();
        let got = fast_in_place_answer(&mut actual, pkt, &mut act_local, 101)
            .expect("eligible PTR/NXDOMAIN hit must use fast path");
        assert_eq!(expected, QueryResult::Cached(got));
        assert_eq!(entries(&actual), entries(&reference));
        assert_eq!(
            eviction_trace(&actual, counters),
            eviction_trace(&reference, counters)
        );
    }

    // Local hosts reverse entry must reject fast path without mutating cache.
    let mut hosts = Hosts::new();
    assert!(hosts.insert(
        b"local.rev.test".to_vec(),
        std::net::IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)),
        60,
        0,
    ));
    let mut local_with_host = LocalDnsService::new(DnsConfig::default(), hosts, 60, 1232);
    let before = eviction_trace(&actual, counters);
    assert!(fast_in_place_answer(&mut actual, &queries[0], &mut local_with_host, 101).is_none());
    assert_eq!(eviction_trace(&actual, counters), before);
}
