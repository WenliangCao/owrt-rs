//! WAN callback interpreter. Plan a whole event without I/O, then consume
//! the plan once. Only the admission side can elect to run the stock hook.
//! This is a separate invocation, never work in the daemon's poll loop.

mod dynamic;
mod runtime;
#[cfg(test)]
mod tests;
mod v4;
mod v6;

use dynamic::Tunnel;
use owrt_ubus::BlobBuf;
use std::ffi::OsString;

pub(super) use runtime::run;

// Native admission budget, not truncation. Above it the unmodified stock
// transaction runs, including for bound (do not withdraw first). In the
// release replay 256 classless routes occupy 29,324 B and 32×4 RA routes
// occupy 19,984 B on the wire. Retain the prototype's 64 KiB wire budget;
// bound the source lists independently of the size of their product.
const MAX_BYTES: usize = 64 * 1024;
// The single dynamic request copies each selected field at most once;
// leave space for all attribute headers, two extra interface references
// (<=63 bytes each), a 1023-byte inferred zone and the signature blanks.
const MAX_ENV: usize = MAX_BYTES - 4096;
const MAX_WORDS: usize = 2048;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Four,
    Six,
}

impl Family {
    fn script(self) -> &'static str {
        match self {
            Self::Four => "/lib/netifd/dhcp.script",
            Self::Six => "/lib/netifd/dhcpv6.script",
        }
    }

    fn from_path(path: &std::ffi::OsStr) -> Option<Self> {
        [Self::Four, Self::Six]
            .into_iter()
            .find(|f| f.script() == path)
    }
}

/// A device may become a directory component under procfs. Never pass an
/// invalid name to either implementation, including on the fallback path.
#[derive(Clone, Copy)]
struct Device<'a>(&'a str);

impl<'a> Device<'a> {
    fn parse(name: &'a str) -> Option<Self> {
        (name.len() < 16 && !matches!(name, "." | ".." | "all" | "default") && name_token(name))
            .then_some(Self(name))
    }
}

fn name_token(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:@+-".contains(&b))
}

/// Keep OS strings for the exec fallback. Only a native transaction needs
/// text; no lossy conversion, logging or re-export of private lease data.
struct Env(Vec<(OsString, OsString)>);

impl Env {
    fn admit(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Option<Self> {
        let mut budget = MAX_ENV;
        let mut words = MAX_WORDS;
        let mut pairs = Vec::new();
        for (k, v) in vars {
            budget = budget.checked_sub(k.len() + v.len() + 2)?;
            let key = k.to_str()?;
            let value = v.to_str()?;
            words = words.checked_sub(1 + split(value).count())?;
            if !value.is_empty() && matches!(key, "NETIFD_MAIN_DIR" | "JSON_PREFIX") {
                return None;
            }
            pairs.push((k, v));
        }
        pairs.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        if pairs.windows(2).any(|p| p[0].0 == p[1].0) {
            return None;
        }
        Some(Self(pairs))
    }

    fn get(&self, key: &str) -> &str {
        self.0
            .binary_search_by(|(k, _)| k.as_os_str().cmp(key.as_ref()))
            .ok()
            .and_then(|i| self.0[i].1.to_str())
            .unwrap_or_default()
    }

    fn words(&self, key: &str) -> Option<impl Iterator<Item = &str>> {
        let field = self.get(key);
        // Unquoted shell list expansion would depend on the caller's cwd.
        (!field.contains(['*', '?', '['])).then(|| split(field))
    }
}

fn split(text: &str) -> impl Iterator<Item = &str> {
    text.split([' ', '\n', '\t']).filter(|x| !x.is_empty())
}

fn put_string(b: &mut BlobBuf, key: &str, value: &str) {
    if !value.is_empty() {
        b.msg_string(key, value);
    }
}

/// jshn parses an int64. libblobmsg_json narrows exactly the *signed*
/// 32-bit range. In particular UINT32_MAX is not an Int32 -1.
fn integer(b: &mut BlobBuf, key: &str, value: i64) {
    if let Ok(n) = i32::try_from(value) {
        b.msg_u32(key, n as u32);
    } else {
        b.msg_i64(key, value);
    }
}

fn strings<'a>(b: &mut BlobBuf, key: &str, values: impl IntoIterator<Item = &'a str>) {
    let mut values = values.into_iter().peekable();
    if values.peek().is_none() {
        return;
    }
    let array = b.msg_open_array(key);
    for value in values {
        b.msg_string("", value);
    }
    b.msg_close(array);
}

/// Write one route at a time; don't retain a second gateways × sources list.
/// netifd-proto.sh puts the metric before the lifetime, then the source.
struct Routes<'a> {
    message: &'a mut BlobBuf,
    key: &'static str,
    array: Option<owrt_ubus::blob::MsgCookie>,
}

impl<'a> Routes<'a> {
    fn new(message: &'a mut BlobBuf, key: &'static str) -> Self {
        Self {
            message,
            key,
            array: None,
        }
    }

    fn add(
        &mut self,
        dst: (&str, &str),
        via: &str,
        source: &str,
        ra: Option<(u32, u32)>,
    ) -> Option<()> {
        let b = &mut self.message;
        if self.array.is_none() {
            self.array = Some(b.msg_open_array(self.key));
        }
        let row = b.msg_open_table("");
        b.msg_string("target", dst.0).msg_string("netmask", dst.1);
        put_string(b, "gateway", via);
        if let Some((metric, valid)) = ra {
            integer(b, "metric", metric.into());
            integer(b, "valid", valid.into());
        }
        put_string(b, "source", source);
        b.msg_close(row);
        (b.payload().len() <= MAX_BYTES).then_some(())
    }

    fn finish(self) {
        if let Some(cookie) = self.array {
            self.message.msg_close(cookie);
        }
    }
}

fn down(interface: &str) -> BlobBuf {
    let mut b = BlobBuf::with_capacity(96);
    b.msg_u32("action", 0)
        .msg_bool("link-up", false)
        .msg_bool("keep", false)
        .msg_string("interface", interface);
    b
}

fn up(data: impl FnOnce(&mut BlobBuf) -> Option<()>) -> Option<BlobBuf> {
    let mut b = BlobBuf::with_capacity(640);
    b.msg_u32("action", 0).msg_bool("link-up", true);
    let nested = b.msg_open_table("data");
    data(&mut b)?;
    b.msg_close(nested);
    b.msg_bool("keep", false);
    Some(b)
}

enum Call {
    Notify,
    Dynamic,
}

impl Call {
    fn target(&self) -> (&'static str, &'static str) {
        match self {
            Self::Notify => ("network.interface", "notify_proto"),
            Self::Dynamic => ("network", "add_dynamic"),
        }
    }
}

/// All effects of a validated event, in script order. Errors from individual
/// operations do not restart the transaction or suppress the next operation.
trait Effects {
    fn publish(&mut self, call: Call, message: BlobBuf);
    fn hop_limit(&mut self, dev: Device<'_>) -> Option<u32>;
    fn write(&mut self, dev: Device<'_>, knob: v6::Knob, value: u32);
    fn available(&mut self, plugin: dynamic::Plugin) -> bool;
    fn zone(&mut self, interface: &str) -> String;
    fn deprecated(&mut self);
}

enum Plan<'a> {
    Ignore,
    Withdraw(BlobBuf),
    V4 {
        link: BlobBuf,
        deprecated: bool,
        tunnel: Option<Tunnel<'a>>,
    },
    V6 {
        withdraw: Option<BlobBuf>,
        nd: v6::Nd<'a>,
        link: BlobBuf,
        dynamic: Option<dynamic::Candidates<'a>>,
    },
}

impl<'a> Plan<'a> {
    fn prepare(device: Option<Device<'a>>, action: &str, env: &'a Env) -> Option<Self> {
        let interface = env.get("INTERFACE");
        if !name_token(interface) || interface.len() > 63 {
            return None;
        }
        match (device, action) {
            (None, "bound" | "renew") => v4::setup(env, interface),
            (None, "deconfig") | (Some(_), "started" | "stopped" | "unbound") => {
                Some(Self::Withdraw(down(interface)))
            }
            (Some(_), "ra-updated")
                if ["ADDRESSES", "RA_ADDRESSES", "PREFIXES", "USERPREFIX"]
                    .into_iter()
                    .all(|k| env.get(k).is_empty()) =>
            {
                Some(Self::Ignore)
            }
            (Some(dev), "bound" | "informed" | "updated" | "rebound" | "ra-updated") => {
                v6::setup(env, interface, dev, action == "bound")
            }
            _ => Some(Self::Ignore),
        }
    }

    fn commit(self, io: &mut impl Effects) {
        let tunnel = match self {
            Self::Ignore => return,
            Self::Withdraw(message) => return io.publish(Call::Notify, message),
            Self::V4 {
                link,
                deprecated,
                tunnel,
            } => {
                if deprecated {
                    io.deprecated();
                }
                io.publish(Call::Notify, link);
                tunnel
            }
            Self::V6 {
                withdraw,
                nd,
                link,
                dynamic,
            } => {
                if let Some(message) = withdraw {
                    io.publish(Call::Notify, message);
                }
                nd.apply(io);
                io.publish(Call::Notify, link);
                dynamic.and_then(|c| c.select(io))
            }
        };
        if let Some(tunnel) = tunnel {
            let message = tunnel.message(io);
            io.publish(Call::Dynamic, message);
        }
    }
}
