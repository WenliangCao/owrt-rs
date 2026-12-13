//! Mounted as a child of dns::daemon in archived copies only. No transport.
use super::*;
use crate::config::logging::QueryLogging;
use crate::dns::{
    forward::{Flags, ForwardTable, GroupId, Pending, Recipient, Scope, ServerId},
    wire::{Message, PacketWriter, Question, Section},
};
use std::hint::black_box;

struct Fixed;
impl Random for Fixed {
    fn next_u32(&mut self) -> io::Result<u32> {
        Ok(74)
    }
}

struct Trial {
    daemon: DnsDaemon<Fixed>,
    pending: Pending,
    wire: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Mode {
    Plain,
    KeepOpt,
    StripOpt,
    NoMatch,
    Filter,
    Negative,
    Truncated,
    Refresh,
    SilentDuplicate,
    Trailing,
    CD,
    RawCD,
    Notify,
    Proxy,
    SignedMarker,
    Extended,
    Cname,
    Allowed,
    Blocked,
    BlockedOpt,
    Bogus,
    Error,
}

impl Trial {
    fn new(mode: Mode, n: u16, count: u8, cache: bool) -> Self {
        let mut config = DnsConfig::default();
        config.no_resolv = true;
        let mut daemon =
            DnsDaemon::with_random(config, Hosts::new(), &[], DaemonOptions::default(), Fixed)
                .unwrap();
        if cache {
            daemon.enable_cache(150, 0, 0, StalePolicy::Disabled);
            daemon.enable_negative_cache(30, true);
        }
        daemon.policy.stop_rebind =
            matches!(mode, Mode::Allowed | Mode::Blocked | Mode::BlockedOpt);
        if matches!(mode, Mode::Bogus) {
            daemon.policy.bogus_addresses =
                vec![AddressPrefix::new([192, 0, 2, 0].into(), 24).unwrap()];
        }
        if matches!(mode, Mode::Allowed) {
            daemon.policy.rebind_domains = ["other.test", "example", "TeSt"]
                .map(|s| Name::from_ascii(s).unwrap().as_wire().to_vec())
                .into();
        }
        daemon.proxy_dnssec = matches!(mode, Mode::Proxy);
        daemon.filter_rr = match mode {
            Mode::NoMatch => vec![28],
            Mode::Filter | Mode::Notify | Mode::Extended => vec![1],
            _ => Vec::new(),
        };
        let flags = Flags {
            checking_disabled: matches!(mode, Mode::CD),
            had_opt: matches!(
                mode,
                Mode::KeepOpt | Mode::Filter | Mode::NoMatch | Mode::BlockedOpt | Mode::Bogus
            ),
            ..Flags::default()
        };
        let mut table = ForwardTable::new(ForwardOptions::default());
        let mut key = None;
        for i in 0..n {
            let name = if i % 2 == 0 {
                "reply.test"
            } else {
                "RePly.TEST"
            };
            let mut writer = PacketWriter::new(100 + i, 0x100, 512).unwrap();
            writer
                .question(&Name::from_ascii(name).unwrap(), 1, 1)
                .unwrap();
            let client = Client {
                source: ([192, 0, 2, 1], 4100 + i).into(),
                destination: [192, 0, 2, 2].into(),
                interface: u32::from(i),
                listener: None,
                reply_requested: match mode {
                    Mode::Refresh => i != 0,
                    Mode::SilentDuplicate => i != 1,
                    _ => true,
                },
                udp_limit: if i % 2 == 0 { 512 } else { 1232 },
                log_id: u64::from(100 + i),
            };
            key = Some(
                table
                    .submit(
                        &writer.finish(),
                        client,
                        GroupId(1),
                        flags,
                        Scope::Shared,
                        100,
                        &mut Fixed,
                    )
                    .unwrap()
                    .id,
            );
        }
        let pending = table.finish(key.unwrap()).unwrap();
        assert_eq!(pending.recipients.len(), usize::from(n));
        let suffix = match mode {
            Mode::Negative => 3,
            Mode::Truncated => 0x200,
            Mode::Error => 2,
            Mode::RawCD => 0x10,
            Mode::Notify => 4 << 11,
            _ => 0,
        };
        let mut writer = PacketWriter::new(pending.upstream_id, 0x8120 | suffix, 4096).unwrap();
        writer.question(&pending.question.name, 1, 1).unwrap();
        if !matches!(mode, Mode::Negative | Mode::Error) {
            let owner = if matches!(mode, Mode::Cname) {
                let alias = Name::from_ascii("Target.Test").unwrap();
                writer
                    .record_at(Section::Answer, 12, 5, 1, 60, alias.as_wire())
                    .unwrap();
                (writer.position() - alias.as_wire().len()) as u16
            } else {
                12
            };
            for i in 1..=count {
                writer
                    .record_at(Section::Answer, owner, 1, 1, 60, &[192, 0, 2, i])
                    .unwrap();
            }
        }
        if flags.had_opt || matches!(mode, Mode::StripOpt | Mode::Extended | Mode::SignedMarker) {
            let ttl = u32::from(matches!(mode, Mode::Extended)) << 24;
            writer
                .record(Section::Additional, &Name::root(), 41, 4096, ttl, &[])
                .unwrap();
        }
        if matches!(mode, Mode::SignedMarker) {
            // Exercise the envelope's final-type/class marker only, not TSIG validation.
            writer
                .record(Section::Additional, &Name::root(), 250, 255, 0, &[])
                .unwrap();
        }
        let mut wire = writer.finish();
        if matches!(mode, Mode::Trailing) {
            wire.extend_from_slice(&[0; 16]);
        }
        Self {
            daemon,
            pending,
            wire,
        }
    }

    fn run(&mut self) -> Vec<ClientResponse> {
        let p = &self.pending;
        let reply = UncheckedReply {
            packet: self.wire.clone(),
            upstream_name: p.question.name.clone(),
            truncated: self.wire[2] & 2 != 0,
            flags: p.flags,
            server: ServerId(7),
            cache_eligible: true,
            recipients: p
                .recipients
                .iter()
                .map(|r| Recipient {
                    client: r.client.clone(),
                    original_id: r.original_id,
                    question_name: r.question_name.clone(),
                })
                .collect(),
        };
        self.daemon.finish_upstream_events_with_doctor(
            vec![UpstreamEvent {
                id: p.id,
                result: Ok(reply),
            }],
            100,
            None,
            None,
        )
    }

    fn verify(&mut self, mode: Mode) {
        self.daemon.set_query_logging(QueryLogging {
            enabled: true,
            extra: true,
            ..Default::default()
        });
        let responses = self.run();
        let mut expected = self
            .pending
            .recipients
            .iter()
            .filter(|r| r.client.reply_requested);
        for answer in &responses {
            let recipient = expected.next().unwrap();
            let parsed = Message::parse(&answer.packet).unwrap();
            assert_eq!(parsed.header.id, recipient.original_id);
            assert_eq!(answer.destination, recipient.client.source);
            assert_eq!(answer.interface, recipient.client.interface);
            assert_eq!(
                Question::parse(&answer.packet, 12).unwrap().name,
                recipient.question_name
            );
            assert_eq!(parsed.header.flags & 0x10 != 0, matches!(mode, Mode::CD));
            assert_ne!(parsed.header.flags & 0x80, 0);
            assert_eq!(
                parsed.header.flags & 0x20 != 0,
                matches!(mode, Mode::Proxy | Mode::SignedMarker)
            );
            assert_eq!(
                parsed.header.additionals != 0,
                self.pending.flags.had_opt || matches!(mode, Mode::SignedMarker)
            );
            assert_eq!(answer.packet.len(), parsed.end);
            if matches!(mode, Mode::Blocked | Mode::BlockedOpt | Mode::Bogus) {
                assert_eq!(parsed.header.answers, 0);
                assert_eq!(parsed.header.flags & 0x200, 0);
            }
            if matches!(mode, Mode::BlockedOpt | Mode::Bogus) {
                let opt = find_pseudoheader(&answer.packet, false)
                    .unwrap()
                    .opt
                    .unwrap();
                assert_eq!(
                    opt.options().next().unwrap().unwrap(),
                    (15, [0, 15].as_slice())
                );
                assert_eq!(
                    parsed.header.rcode(),
                    if matches!(mode, Mode::Bogus) { 3 } else { 0 }
                );
            }
            if matches!(
                mode,
                Mode::Plain | Mode::Notify | Mode::Allowed | Mode::Cname
            ) {
                let tc = self.wire.len() > usize::from(recipient.client.udp_limit);
                assert_eq!(parsed.header.flags & 0x200 != 0, tc);
                assert_eq!(parsed.header.answers == 0, tc);
            }
        }
        assert!(expected.next().is_none());
        if let Some(cache) = self.daemon.cache.as_ref() {
            if matches!(
                mode,
                Mode::Plain
                    | Mode::CD
                    | Mode::RawCD
                    | Mode::Notify
                    | Mode::Extended
                    | Mode::Cname
                    | Mode::Allowed
                    | Mode::Blocked
                    | Mode::BlockedOpt
            ) {
                assert_eq!(
                    cache.contains_forward_name(&self.pending.question.name, 100),
                    matches!(mode, Mode::Plain | Mode::Allowed | Mode::Cname)
                );
            }
        }
        assert_eq!(self.daemon.poll_failures(), PollFailures::default());
        let counters = self.daemon.upstream.server_counters(ServerId(7));
        assert_eq!(
            counters.nxdomain,
            u32::from(matches!(mode, Mode::Negative | Mode::Bogus))
        );
        println!(
            "{responses:?} {:?} {:?} {:?} {}",
            responses
                .iter()
                .map(|r| r.packet.capacity())
                .collect::<Vec<_>>(),
            self.daemon.take_query_events(),
            self.daemon.cache_counters(),
            counters.nxdomain
        );
    }
}

pub fn verify() {
    use Mode::*;
    for mode in [
        Plain,
        KeepOpt,
        StripOpt,
        NoMatch,
        Filter,
        Negative,
        Truncated,
        Refresh,
        SilentDuplicate,
        Trailing,
        CD,
        RawCD,
        Notify,
        Proxy,
        SignedMarker,
        Extended,
        Cname,
        Allowed,
        Blocked,
        BlockedOpt,
        Bogus,
        Error,
    ] {
        for n in [1, 2, 8] {
            for count in [1, 4, 32, 64] {
                for cache in [false, true] {
                    Trial::new(mode, n, count, cache).verify(mode);
                }
            }
        }
    }
}

pub fn profile(mut measure: impl FnMut(&str, u32, &mut dyn FnMut() -> Vec<ClientResponse>)) {
    use Mode::*;
    for (name, mode, n, count, cache, rounds) in [
        ("a", Plain, 1, 1, true, 20_000),
        ("a4", Plain, 1, 4, true, 12_000),
        ("a8x4", Plain, 8, 4, true, 4_000),
        ("keep", KeepOpt, 2, 4, true, 8_000),
        ("strip", StripOpt, 2, 4, true, 8_000),
        ("nocache", Plain, 1, 1, false, 40_000),
        ("large", KeepOpt, 2, 64, false, 3_000),
        ("miss", NoMatch, 2, 4, true, 8_000),
        ("filter", Filter, 2, 4, true, 8_000),
        ("negative", Negative, 1, 1, true, 20_000),
        ("cname", Cname, 2, 4, true, 8_000),
        ("allowed", Allowed, 2, 4, true, 8_000),
        ("blocked", BlockedOpt, 1, 4, false, 16_000),
    ] {
        let mut trial = Trial::new(mode, n, count, cache);
        let first = trial.run();
        assert_eq!(first.len(), n as usize);
        let mut run = || black_box(trial.run());
        measure(name, rounds, &mut run);
        assert_eq!(trial.run(), first);
        assert_eq!(trial.daemon.poll_failures(), PollFailures::default());
    }
}
