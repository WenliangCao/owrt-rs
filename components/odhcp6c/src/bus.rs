//! ubus control plane. Decode into a complete candidate before committing.
//! Losing the optional bus never drops the lease or resets a transaction.
use std::io;
use std::net::Ipv6Addr;
use std::num::NonZeroU8;
use std::os::fd::RawFd;
use std::time::Duration;

use crate::client::{Action, Client, Statistics};
use crate::config::{Authentication, Dhcp, Exchange, Mode, PrefixHint, Retry};
use crate::event::View;
use crate::ra::RouterState;
use crate::wire::{Iaid, MAX_STATE, Prefix, Time};
use owrt_ubus::{BlobBuf, Connection, Field, Incoming, MsgType, blob, status};

const POLICY: &[(&str, MsgType)] = &[
    ("dscp", MsgType::Int32),
    ("release", MsgType::Int8),
    ("sol_timeout", MsgType::Int32),
    ("sk_prio", MsgType::Int32),
    ("opt_requested", MsgType::Array),
    ("opt_strict", MsgType::Int8),
    ("opt_reconfigure", MsgType::Int8),
    ("opt_fqdn", MsgType::Int8),
    ("opt_unicast", MsgType::Int8),
    ("opt_send", MsgType::Array),
    ("req_addresses", MsgType::String),
    ("req_prefixes", MsgType::Int32),
    ("stateful_only", MsgType::Int8),
    ("msg_solicit", MsgType::Table),
    ("msg_request", MsgType::Table),
    ("msg_renew", MsgType::Table),
    ("msg_rebind", MsgType::Table),
    ("msg_release", MsgType::Table),
    ("msg_decline", MsgType::Table),
    ("msg_inforeq", MsgType::Table),
    ("irt_default", MsgType::Int32),
    ("irt_min", MsgType::Int32),
    ("rand_factor", MsgType::Int32),
    ("auth_protocol", MsgType::String),
    ("auth_token", MsgType::String),
];
type Method = (&'static str, &'static [(&'static str, MsgType)]);
const METHODS: &[Method] = &[
    ("get_state", &[]),
    ("get_statistics", &[]),
    ("reset_statistics", &[]),
    ("reconfigure_dhcp", POLICY),
    ("renew", &[]),
    ("release", &[]),
];

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Control {
    #[default]
    None,
    Renew,
    Restart,
}

fn each<'a>(data: &'a [u8], mut visit: impl FnMut(Field<'a>) -> Option<()>) -> Option<()> {
    let mut offset = 0;
    while offset < data.len() {
        let (attr, end) = blob::attr_at(data, offset)?;
        let field = attr.field()?;
        if attr.payload.get(2 + field.name.len()) != Some(&0) {
            return None;
        }
        visit(field)?;
        offset = end;
    }
    Some(())
}
fn integer(f: Field<'_>) -> Option<u32> {
    if f.ty != MsgType::Int32 as u32 {
        return None;
    }
    f.as_u32()
}
fn retry(r: &mut Retry, kind: Exchange, data: &[u8]) -> Option<()> {
    if data.is_empty() {
        return None;
    }
    each(data, |field| {
        let n = integer(field)?;
        match field.name {
            // The pinned config accepts all four keys but applies only
            // those which exist in the corresponding RFC exchange.
            "delay_max" => {
                let delay = u8::try_from(n).ok()?;
                if matches!(kind, Exchange::Solicit | Exchange::Info) {
                    r.delay = delay
                }
            }
            "timeout_init" => r.initial = NonZeroU8::new(u8::try_from(n).ok()?)?,
            "timeout_max" => {
                let maximum = u16::try_from(n).ok()?;
                if !matches!(kind, Exchange::Release | Exchange::Decline) {
                    r.maximum = u32::from(maximum)
                }
            }
            "rc_max" => {
                let count = u8::try_from(n).ok()?;
                if matches!(
                    kind,
                    Exchange::Request | Exchange::Release | Exchange::Decline
                ) {
                    r.attempts = count
                }
            }
            _ => return None,
        }
        Some(())
    })
}
fn configure(d: &mut Dhcp, data: &[u8]) -> Option<Control> {
    let mut values = [None; POLICY.len()];
    each(data, |f| {
        if let Some(i) = POLICY.iter().position(|(name, _)| *name == f.name) {
            if f.ty != POLICY[i].1 as u32 || values[i].is_some() {
                return None;
            }
            values[i] = Some(f);
        }
        Some(())
    })?;
    if values.iter().all(Option::is_none) {
        return None;
    }
    let mut next = d.clone();
    let mut control = Control::None;
    for f in values.into_iter().flatten() {
        if f.name != "release" {
            control = Control::Restart
        }
        match f.name {
            "dscp" => next.class = u8::try_from(integer(f).filter(|n| *n <= 63)?).ok()?,
            "release" => next.release = f.as_bool()?,
            "sol_timeout" => {
                next.retry[Exchange::Solicit as usize].maximum =
                    u32::from(u16::try_from(integer(f)?).ok()?)
            }
            "sk_prio" => next.priority = u8::try_from(integer(f).filter(|n| *n <= 6)?).ok()?,
            "opt_requested" => {
                next.requested.clear();
                each(f.data, |option| {
                    next.add_request(u16::try_from(integer(option)?).ok()?)
                })?;
                next.requested.reverse();
            }
            "opt_strict" => next.strict_oro = f.as_bool()?,
            "opt_reconfigure" => next.accept_reconfigure = f.as_bool()?,
            "opt_fqdn" => next.fqdn = f.as_bool()?,
            "opt_unicast" => next.ignore_unicast = f.as_bool()?,
            "opt_send" => {
                next.sent.clear();
                each(f.data, |option| next.option(option.as_str()?))?;
            }
            "req_addresses" => next.addresses(f.as_str()?)?,
            "req_prefixes" => {
                let n = integer(f)?;
                next.hints.clear();
                if next.pd != Mode::Force {
                    next.pd = if n > 128 { Mode::None } else { Mode::Try }
                }
                if n <= 128 {
                    next.hints.push(PrefixHint {
                        id: Iaid(1),
                        network: Prefix::new(Ipv6Addr::UNSPECIFIED, n as u8)?,
                    })
                }
            }
            "stateful_only" => next.stateful_only = f.as_bool()?,
            "irt_default" => next.irt_default = integer(f).filter(|x| *x != 0)?,
            "irt_min" => next.irt_min = integer(f).filter(|x| *x != 0)?,
            "rand_factor" => {
                next.random_factor = integer(f).filter(|x| (10..=999).contains(x))? as u16
            }
            "auth_protocol" => {
                next.auth = match f.as_str()? {
                    "None" => Authentication::None,
                    "ConfigurationToken" => Authentication::Token,
                    "ReconfigureKeyAuthentication" => Authentication::ReconfigureKey,
                    _ => return None,
                }
            }
            "auth_token" => {
                next.token = Some(
                    f.as_str()?
                        .get(..f.data.len().checked_sub(1)?)
                        .filter(|s| s.len() <= MAX_STATE)?
                        .into(),
                )
            }
            _ => {
                let (_, kind) = Exchange::POLICIES
                    .into_iter()
                    .find(|(name, _)| *name == f.name)?;
                retry(&mut next.retry[kind as usize], kind, f.data)?;
            }
        }
    }
    *d = next;
    Some(control)
}
fn statistics(s: &Statistics) -> BlobBuf {
    let mut b = BlobBuf::new();
    for (name, count) in [
        "dhcp_solicit",
        "dhcp_advertise",
        "dhcp_request",
        "dhcp_confirm",
        "dhcp_renew",
        "dhcp_rebind",
        "dhcp_reply",
        "dhcp_release",
        "dhcp_decline",
        "dhcp_reconfigure",
        "dhcp_information_request",
    ]
    .into_iter()
    .zip(s.packets)
    {
        b.msg_u64(name, count);
    }
    b.msg_u64("dhcp_discarded_packets", s.discarded)
        .msg_u64("dhcp_transmit_failures", s.failures);
    b
}
fn dispatch(
    method: &str,
    data: &[u8],
    now: Time,
    config: &mut Dhcp,
    client: &mut Client,
    ra: &RouterState,
) -> Result<(Control, Option<BlobBuf>), i32> {
    let mut control = Control::None;
    let reply = match method {
        "get_state" => Some(View::new(client, ra).blob(now, client.label())),
        "get_statistics" => Some(statistics(&client.stats)),
        "reset_statistics" => {
            client.stats = Statistics::default();
            None
        }
        "reconfigure_dhcp" => {
            control = configure(config, data).ok_or(status::INVALID_ARGUMENT)?;
            None
        }
        "renew" => {
            control = Control::Renew;
            None
        }
        "release" => {
            control = Control::Restart;
            None
        }
        _ => return Err(status::METHOD_NOT_FOUND),
    };
    Ok((control, reply))
}

struct Connected {
    conn: Connection,
    id: u32,
    subscribers: bool,
}
impl Connected {
    fn connect(device: &str) -> io::Result<Self> {
        const IO: Duration = Duration::from_millis(250);
        let mut conn = Connection::connect_timeout(None, IO)?;
        conn.set_server_io_timeout(IO);
        let id = conn.add_object(&format!("odhcp6c.{device}"), METHODS, 250)?;
        Ok(Self {
            conn,
            id,
            subscribers: false,
        })
    }
    fn service(
        &mut self,
        now: Time,
        config: &mut Dhcp,
        client: &mut Client,
        ra: &RouterState,
        control: &mut Control,
    ) -> io::Result<()> {
        // At most one command consuming a protocol turn or eight passive
        // requests before yielding back to UDP, RA and signal processing.
        for _ in 0..8 {
            let Some(frame) = self.conn.incoming_if_complete()? else {
                break;
            };
            match frame {
                Incoming::SubscribeState { objid, active } if objid == self.id => {
                    self.subscribers = active
                }
                Incoming::Invoke(req) => {
                    let result = if req.objid == self.id {
                        dispatch(&req.method, &req.data, now, config, client, ra)
                    } else {
                        Err(status::NOT_FOUND)
                    };
                    let (code, data) = match result {
                        Ok((cmd, payload)) => {
                            *control = cmd;
                            (status::OK, payload)
                        }
                        Err(code) => (code, None),
                    };
                    if let Some(b) = data {
                        self.conn.reply_data_status(&req, b.payload(), code)?;
                    } else {
                        self.conn.reply_status(&req, code, None)?
                    }
                    self.conn.recycle_request(req);
                    if *control != Control::None {
                        break;
                    }
                }
                _ => (),
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub(crate) struct Bus {
    transport: Option<Connected>,
    retry: Time,
    failures: u8,
}
impl Bus {
    fn disconnected(&mut self, now: Time) {
        self.transport = None;
        self.retry = now.later((1000u64 << self.failures.min(5)).min(30000));
        self.failures = self.failures.saturating_add(1);
    }
    pub fn reconnect(&mut self, device: &str, now: Time) {
        if self.transport.is_none() && now >= self.retry {
            if let Ok(transport) = Connected::connect(device) {
                self.transport = Some(transport);
                self.failures = 0;
            } else {
                self.disconnected(now)
            }
        }
    }
    pub fn fd(&self) -> RawFd {
        self.transport.as_ref().map_or(-1, |t| t.conn.as_raw_fd())
    }
    pub fn next(&self) -> Time {
        match &self.transport {
            None => self.retry,
            Some(t) if t.conn.has_pending() => Time(0),
            Some(_) => Time(u64::MAX),
        }
    }
    pub fn notify(&mut self, now: Time, action: Action, client: &Client, ra: &RouterState) {
        if let Some(t) = &mut self.transport
            && t.subscribers
        {
            let b = View::new(client, ra).blob(now, client.event_label(action));
            if t.conn.notify(t.id, action.name(), b.payload()).is_err() {
                self.disconnected(now)
            }
        }
    }
    pub fn service(
        &mut self,
        now: Time,
        config: &mut Dhcp,
        client: &mut Client,
        ra: &RouterState,
    ) -> Control {
        let mut control = Control::None;
        if let Some(t) = &mut self.transport
            && t.service(now, config, client, ra, &mut control).is_err()
        {
            self.disconnected(now);
        }
        // An applied command survives losing the transport while replying.
        control
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::Identity;
    #[test]
    fn transaction_is_atomic() {
        let mut config = Dhcp::default();
        for n in [0, 256, 65536] {
            let mut b = BlobBuf::new();
            b.msg_u32("dscp", 12).msg_bool("release", false);
            let c = b.msg_open_table("msg_renew");
            b.msg_u32("timeout_init", n);
            b.msg_close(c);
            assert_eq!(configure(&mut config, b.payload()), None);
            assert_eq!(config.class, 0);
            assert!(config.release);
        }
        let mut b = BlobBuf::new();
        b.msg_bool("release", false);
        assert_eq!(configure(&mut config, b.payload()), Some(Control::None));
        assert!(!config.release);
        let c = b.msg_open_array("opt_requested");
        b.msg_u32("", 64).msg_u32("", 94);
        b.msg_close(c);
        b.msg_u32("req_prefixes", 56)
            .msg_u32("dscp", 63)
            .msg_u32("rand_factor", 999);
        for (name, _) in Exchange::POLICIES {
            let c = b.msg_open_table(name);
            b.msg_u32("timeout_init", 3);
            b.msg_close(c);
        }
        for end in 1..b.payload().len() {
            if end % 4 != 0 {
                assert!(configure(&mut config, &b.payload()[..end]).is_none());
            }
        }
        assert_eq!(configure(&mut config, b.payload()), Some(Control::Restart));
        assert_eq!(config.requested, [94, 64]);
        assert_eq!(config.hints[0].network.len(), 56);
        assert!(config.retry.iter().all(|r| r.initial.get() == 3));
    }
    #[test]
    fn methods_and_backoff() {
        let mut config = Dhcp::default();
        let id = Identity::new("wan6", &config, [1; 6], "test");
        let mut client = Client::new(Time(0), config.clone(), id);
        let r = RouterState::default();
        client.stats.discard();
        let mut call =
            |name: &str| dispatch(name, &[], Time(0), &mut config, &mut client, &r).unwrap();
        let stats = call("get_statistics").1.unwrap();
        assert_eq!(blob::fields(stats.payload()).count(), 13);
        assert_eq!(
            blob::fields(stats.payload()).nth(11).unwrap().as_u64(),
            Some(1)
        );
        call("reset_statistics");
        assert_eq!(call("release").0, Control::Restart);
        assert_eq!(call("renew").0, Control::Renew);
        assert_eq!(client.stats.discarded, 0);
        let mut bus = Bus::default();
        for n in 0..512 {
            bus.disconnected(Time(n));
            assert!((1000..=30000).contains(&bus.next().since(Time(n))))
        }
    }
}
