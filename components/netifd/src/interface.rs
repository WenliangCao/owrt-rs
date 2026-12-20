//! Interfaces: the state an interface carries and the `network.interface`
//! status projection of it.
//!
//! As with devices, both the field order and the omissions are the interface.
//! `netifd_dump_status` prints the whole IP block only while the interface is
//! `IFS_UP`, and each list is the concatenation of the config-derived entries
//! and the protocol-derived ones, in that order.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use owrt_ubus::blob::BlobBuf;

/// `enum interface_state`. Only the states this build reaches are named.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Down,
    Setup,
    Up,
    Teardown,
}

/// `iface->updated`, reported as the `updated` array.
pub mod updated {
    pub const ADDRESS: u32 = 1 << 0;
    pub const ROUTE: u32 = 1 << 1;
    pub const PREFIX: u32 = 1 << 2;
    pub const DATA: u32 = 1 << 3;
}

/// One address on an interface, as the status reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub addr: IpAddr,
    pub mask: u8,
    /// Position in this protocol's address-family list, part of C's vlist key.
    pub index: usize,
    pub point_to_point: Option<IpAddr>,
    /// DEADLINES on the monotonic clock, as `preferred_until`/`valid_until`
    /// are in the C (`parse_address_item` adds `now`); the status prints what
    /// is left. Storing the lifetime the protocol reported printed a constant
    /// forever (R81 F08). `None` means the field is omitted.
    pub preferred_until: Option<u32>,
    pub valid_until: Option<u32>,
    pub class: Option<String>,
    /// What the protocol asked for besides the prefix, kept so the address can
    /// be re-applied (`interface_ip_set_enabled`) without the protocol.
    pub broadcast: Option<std::net::Ipv4Addr>,
    pub offlink: bool,
    /// Applied to the device, as opposed to held back — the `inactive` table.
    pub enabled: bool,
    /// A failed re-apply must be retried even when the next lease is identical.
    pub failed: bool,
}

impl Address {
    pub fn new(addr: IpAddr, mask: u8) -> Self {
        Self {
            addr,
            mask,
            index: 0,
            point_to_point: None,
            preferred_until: None,
            valid_until: None,
            class: None,
            broadcast: None,
            offlink: false,
            enabled: true,
            failed: false,
        }
    }
}

/// `blobmsg_add_u32(&b, "preferred", preferred_until - now)`, clamped at 0
/// the way the C's `int preferred` check does.
fn preferred_left(until: u32, now: u32) -> u32 {
    until.saturating_sub(now)
}

/// `blobmsg_add_u32(&b, "valid", valid_until - now)`: no clamp in the C, so
/// a deadline just past prints as a wrapped u32, exactly like `time_t` cast.
fn valid_left(until: u32, now: u32) -> u32 {
    until.wrapping_sub(now)
}

fn rtime() -> u32 {
    crate::clock::now().min(u32::MAX as u64) as u32
}

/// netifd's `DEVROUTE_*` flags, which decide which route fields are printed.
pub mod devroute {
    pub const MTU: u32 = 1 << 0;
    pub const PROTO: u32 = 1 << 1;
    pub const METRIC: u32 = 1 << 2;
    pub const TABLE: u32 = 1 << 3;
    pub const SRCTABLE: u32 = 1 << 4;
    pub const ONLINK: u32 = 1 << 5;
    pub const TYPE: u32 = 1 << 6;
    /// `DEVROUTE_NODEV`: a `config route` with no interface -- installed with
    /// no output device from `loopback`.
    pub const NODEV: u32 = 1 << 7;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub target: IpAddr,
    pub mask: u8,
    pub nexthop: IpAddr,
    pub source: IpAddr,
    pub sourcemask: u8,
    pub flags: u32,
    pub ty: u32,
    pub proto: u32,
    pub mtu: u32,
    pub metric: u32,
    pub table: u32,
    /// A deadline on the monotonic clock; the status prints what is left.
    pub valid_until: Option<u32>,
    pub enabled: bool,
    pub failed: bool,
}

impl Route {
    pub fn new(target: IpAddr, mask: u8, nexthop: IpAddr) -> Self {
        let source = if target.is_ipv4() {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            IpAddr::V6(Ipv6Addr::UNSPECIFIED)
        };
        Self {
            target,
            mask,
            nexthop,
            source,
            sourcemask: 0,
            flags: 0,
            ty: 0,
            proto: 0,
            mtu: 0,
            metric: 0,
            table: 0,
            valid_until: None,
            enabled: true,
            failed: false,
        }
    }
}

/// `route_cmp`: longest mask first, then metric, then flags **descending**,
/// then sourcemask, table, source and target. netifd keeps routes in a vlist
/// ordered by this, and the status prints them in that order.
// Keep one comparator shared by sorting, lookup and removal instead
// of inlining the mixed-family comparison into each loop.
#[inline(never)]
pub fn route_order(a: &Route, b: &Route) -> std::cmp::Ordering {
    // The vlist compares raw octets, not the address-family tag. Equal
    // four-byte prefixes sort before the longer IPv6 key, as before.
    fn addr_order(a: IpAddr, b: IpAddr) -> std::cmp::Ordering {
        use IpAddr::{V4, V6};
        match (a, b) {
            (V4(a), V4(b)) => a.octets().cmp(&b.octets()),
            (V6(a), V6(b)) => a.octets().cmp(&b.octets()),
            (V4(a), V6(b)) => a.octets().as_slice().cmp(&b.octets()),
            (V6(a), V4(b)) => a.octets().as_slice().cmp(&b.octets()),
        }
    }
    if a.mask != b.mask {
        return b.mask.cmp(&a.mask);
    }
    if a.metric != b.metric {
        return a.metric.cmp(&b.metric);
    }
    if a.flags != b.flags {
        return b.flags.cmp(&a.flags);
    }
    if a.sourcemask != b.sourcemask {
        return a.sourcemask.cmp(&b.sourcemask);
    }
    if a.table != b.table {
        return a.table.cmp(&b.table);
    }
    addr_order(a.source, b.source).then_with(|| addr_order(a.target, b.target))
}

/// A delegated prefix and what has been assigned out of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefix {
    pub addr: Ipv6Addr,
    pub length: u8,
    pub preferred_until: Option<u32>,
    pub valid_until: Option<u32>,
    pub class: String,
    /// interface name → (address, length)
    pub assigned: Vec<(String, Ipv6Addr, u8)>,
}

/// One assignment out of a delegated prefix, from the receiving interface's
/// point of view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefixAssignment {
    pub addr: Ipv6Addr,
    pub length: u8,
    /// Deadlines (the parent prefix's); the status prints what is left.
    pub preferred_until: Option<u32>,
    pub valid_until: Option<u32>,
    /// `local-address` is an empty table when the assignment is not enabled.
    pub local: Option<(Ipv6Addr, u8)>,
    /// The route key installed for this generation, including its metric/table.
    pub route: Option<crate::sys::Route>,
    /// Which parent prefix produced this assignment: the uplink it came from
    /// (`None` for the ULA) and the parent's address and length.
    ///
    /// `prefix_cmp` keys the prefix vlist on the parent's address AND length,
    /// so `2001:db8:100::/56` and `/60` are two different prefixes that can
    /// hand out the identical `/64` local address. Deciding a withdrawal by
    /// whether that local address survived therefore skips a withdrawal the C
    /// performs -- measured on the reference, where the address ends up
    /// deprecated with the OLD prefix's valid deadline while this build kept
    /// it live. Ownership has to be tracked, not inferred.
    pub owner: Option<(Option<String>, Ipv6Addr, u8)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IpSettings {
    /// Device on which successful entries were installed; a reused name is
    /// not sufficient to keep addresses or routes after link replacement.
    pub device_index: Option<u32>,
    pub addresses: Vec<Address>,
    pub routes: Vec<Route>,
    pub prefixes: Vec<Prefix>,
    pub dns_servers: Vec<IpAddr>,
    pub dns_search: Vec<String>,
    pub neighbors: Vec<Neighbor>,
    /// `no_dns`: the lists move to `inactive`.
    pub no_dns: bool,
    /// `no_defaultroute`: a mask-0 route moves to `inactive`.
    pub no_defaultroute: bool,
    pub no_delegation: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Neighbor {
    pub addr: IpAddr,
    pub mac: Option<[u8; 6]>,
    pub proxy: u32,
    pub router: u32,
    pub enabled: bool,
}

/// An interface error, as `netifd_add_interface_errors` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IfaceError {
    pub subsystem: String,
    pub code: String,
    pub data: Vec<String>,
}

/// `interface_config_state`: what a config change asked for, performed once
/// the interface is down (`interface_handle_config_change`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConfigState {
    #[default]
    Normal,
    Reload,
    Remove,
}

/// One interface.
#[derive(Clone, Debug, Default)]
pub struct Interface {
    pub name: String,
    pub state: State,
    pub config_state: ConfigState,
    pub available: bool,
    pub autostart: bool,
    /// `iface->enabled`: whether the main device is claimed and up. It comes
    /// from `DEV_EVENT_UP`/`DOWN`, not from the `disabled` option, and
    /// `interface_check_state` tears the interface down when it goes false.
    pub enabled: bool,
    pub dynamic: bool,
    /// Daemon-owned monotonic start time. It follows this interface through
    /// sorting and disappears with it on teardown or configuration reload.
    pub started_at: Option<u64>,
    pub l3_device: Option<String>,
    pub proto: Option<String>,
    /// `main_dev`, printed unless the proto handler is `PROTO_FLAG_NODEV`.
    pub device: Option<String>,
    pub updated: u32,
    pub ip4table: u32,
    pub ip6table: u32,
    pub metric: u32,
    pub dns_metric: u32,
    pub assignment_weight: u32,
    /// From the config sections.
    pub config_ip: IpSettings,
    /// From the protocol handler.
    pub proto_ip: IpSettings,
    pub prefix_assignments: Vec<PrefixAssignment>,
    pub zone: Option<String>,
    /// `set_data` entries, in name order (an AVL walk).
    pub data: Vec<(String, owrt_ubus::json::Json)>,
    pub errors: Vec<IfaceError>,
}

/// Find the first matching interface in the daemon's name-ordered list.
/// Call only after additions have been sorted; construction-time lookups
/// may still need a linear scan. Tiny lists avoid the binary-search overhead.
pub fn find_by_name<'a>(interfaces: &'a [Interface], name: &str) -> Option<&'a Interface> {
    if interfaces.len() <= 2 {
        return interfaces.iter().find(|i| i.name == name);
    }
    let at = interfaces.partition_point(|i| i.name.as_str() < name);
    interfaces.get(at).filter(|i| i.name == name)
}

#[inline]
fn write_u8_dec(dst: &mut [u8], v: u8) -> usize {
    if v >= 100 {
        dst[0] = b'0' + (v / 100);
        dst[1] = b'0' + ((v / 10) % 10);
        dst[2] = b'0' + (v % 10);
        3
    } else if v >= 10 {
        dst[0] = b'0' + (v / 10);
        dst[1] = b'0' + (v % 10);
        2
    } else {
        dst[0] = b'0' + v;
        1
    }
}

#[inline]
fn write_ipv4(dst: &mut [u8], octets: [u8; 4]) -> usize {
    let mut n = write_u8_dec(dst, octets[0]);
    dst[n] = b'.';
    n += 1;
    n += write_u8_dec(&mut dst[n..], octets[1]);
    dst[n] = b'.';
    n += 1;
    n += write_u8_dec(&mut dst[n..], octets[2]);
    dst[n] = b'.';
    n += 1;
    n += write_u8_dec(&mut dst[n..], octets[3]);
    n
}

#[inline]
fn write_u16_hex(dst: &mut [u8], v: u16) -> usize {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut n = 0;
    if v >= 0x1000 {
        dst[n] = HEX[(v >> 12) as usize];
        n += 1;
    }
    if v >= 0x100 {
        dst[n] = HEX[((v >> 8) & 0xf) as usize];
        n += 1;
    }
    if v >= 0x10 {
        dst[n] = HEX[((v >> 4) & 0xf) as usize];
        n += 1;
    }
    dst[n] = HEX[(v & 0xf) as usize];
    n + 1
}

/// Format an IPv6 address byte-for-byte identically to `std::net::Ipv6Addr::fmt`
/// (RFC 5952 longest leftmost zero-run >= 2, plus IPv4-mapped `::ffff:a.b.c.d`).
fn write_ipv6(dst: &mut [u8], addr: Ipv6Addr) -> usize {
    let seg = addr.segments();
    // IPv4-mapped IPv6 (`::ffff:a.b.c.d`)
    if seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0xffff {
        dst[..7].copy_from_slice(b"::ffff:");
        let o = addr.octets();
        return 7 + write_ipv4(&mut dst[7..], [o[12], o[13], o[14], o[15]]);
    }
    // Find longest run of consecutive zero segments (leftmost wins ties, len >= 2).
    let mut best_start = 0usize;
    let mut best_len = 0usize;
    let mut cur_start = 0usize;
    let mut cur_len = 0usize;
    for (i, &s) in seg.iter().enumerate() {
        if s == 0 {
            if cur_len == 0 {
                cur_start = i;
            }
            cur_len += 1;
            if cur_len > best_len {
                best_start = cur_start;
                best_len = cur_len;
            }
        } else {
            cur_len = 0;
        }
    }
    let mut n = 0usize;
    if best_len >= 2 {
        let mut i = 0;
        while i < best_start {
            if i > 0 {
                dst[n] = b':';
                n += 1;
            }
            n += write_u16_hex(&mut dst[n..], seg[i]);
            i += 1;
        }
        dst[n] = b':';
        dst[n + 1] = b':';
        n += 2;
        i = best_start + best_len;
        while i < 8 {
            if i > best_start + best_len {
                dst[n] = b':';
                n += 1;
            }
            n += write_u16_hex(&mut dst[n..], seg[i]);
            i += 1;
        }
    } else {
        for (i, &s) in seg.iter().enumerate() {
            if i > 0 {
                dst[n] = b':';
                n += 1;
            }
            n += write_u16_hex(&mut dst[n..], s);
        }
    }
    n
}

/// Copy the standard IP display, with a suffix only for route sources.
/// IPs occupy at most 45 ASCII bytes; a slash and decimal u8 add at most four.
fn put_ip(b: &mut BlobBuf, name: &str, addr: IpAddr, mask: Option<u8>) {
    let mut buf = [0u8; 45 + 1 + 3];
    let mut len = match addr {
        IpAddr::V4(v4) => write_ipv4(&mut buf, v4.octets()),
        IpAddr::V6(v6) => write_ipv6(&mut buf, v6),
    };
    if let Some(bits) = mask {
        buf[len] = b'/';
        len += 1;
        len += write_u8_dec(&mut buf[len..], bits);
    }
    b.msg_string_bytes(name, &buf[..len]);
}

fn put_addr(b: &mut BlobBuf, a: &Address) {
    let t = b.msg_open_table("");
    put_ip(b, "address", a.addr, None);
    b.msg_u32("mask", a.mask as u32);
    if let Some(p) = a.point_to_point {
        put_ip(b, "ptpaddress", p, None);
    }
    // Only a lifetime-bearing address needs the clock; static addresses are
    // the common case and a dump touches every one of them.
    if a.preferred_until.is_some() || a.valid_until.is_some() {
        let now = rtime();
        if let Some(p) = a.preferred_until {
            b.msg_u32("preferred", preferred_left(p, now));
        }
        if let Some(v) = a.valid_until {
            b.msg_u32("valid", valid_left(v, now));
        }
    }
    if let Some(c) = &a.class {
        b.msg_string("class", c);
    }
    b.msg_close(t);
}

fn put_route(b: &mut BlobBuf, r: &Route) {
    let t = b.msg_open_table("");
    put_ip(b, "target", r.target, None);
    b.msg_u32("mask", r.mask as u32);
    put_ip(b, "nexthop", r.nexthop, None);
    if r.flags & devroute::TYPE != 0 {
        b.msg_u32("type", r.ty);
    }
    if r.flags & devroute::PROTO != 0 {
        b.msg_u32("proto", r.proto);
    }
    if r.flags & devroute::MTU != 0 {
        b.msg_u32("mtu", r.mtu);
    }
    if r.flags & devroute::METRIC != 0 {
        b.msg_u32("metric", r.metric);
    }
    if r.flags & devroute::TABLE != 0 {
        b.msg_u32("table", r.table);
    }
    if let Some(v) = r.valid_until {
        b.msg_u32("valid", valid_left(v, rtime()));
    }
    // `source` is always printed, as "<address>/<sourcemask>", even when the
    // source is unspecified and the mask is zero.
    put_ip(b, "source", r.source, Some(r.sourcemask));
    b.msg_close(t);
}

fn put_neighbor(b: &mut BlobBuf, n: &Neighbor) {
    let t = b.msg_open_table("");
    if let Some(m) = n.mac {
        b.msg_string_bytes("mac", &crate::device::mac_bytes(&m));
    }
    put_ip(b, "address", n.addr, None);
    if n.proxy != 0 {
        b.msg_u32("proxy", n.proxy);
    }
    if n.router != 0 {
        b.msg_u32("router", n.router);
    }
    b.msg_close(t);
}

impl IpSettings {
    fn dump_addresses(&self, b: &mut BlobBuf, v6: bool, enabled: bool) {
        for a in self.addresses.iter().filter(|a| a.enabled == enabled) {
            if a.addr.is_ipv6() == v6 {
                put_addr(b, a);
            }
        }
    }

    fn dump_routes(&self, b: &mut BlobBuf, enabled: bool) {
        for r in self.routes.iter().filter(|r| r.enabled == enabled) {
            // a default route is suppressed on the side `no_defaultroute`
            // does not select
            if self.no_defaultroute == enabled && r.mask == 0 {
                continue;
            }
            put_route(b, r);
        }
    }

    fn dump_dns_servers(&self, b: &mut BlobBuf, enabled: bool) {
        if self.no_dns == enabled {
            return;
        }
        for d in &self.dns_servers {
            put_ip(b, "", *d, None);
        }
    }

    fn dump_dns_search(&self, b: &mut BlobBuf, enabled: bool) {
        if self.no_dns == enabled {
            return;
        }
        for d in &self.dns_search {
            b.msg_string("", d);
        }
    }

    fn dump_neighbors(&self, b: &mut BlobBuf, enabled: bool) {
        for n in self.neighbors.iter().filter(|n| n.enabled == enabled) {
            put_neighbor(b, n);
        }
    }

    fn dump_prefixes(b: &mut BlobBuf, prefixes: &[Prefix]) {
        for p in prefixes {
            let t = b.msg_open_table("");
            put_ip(b, "address", p.addr.into(), None);
            b.msg_u32("mask", p.length as u32);
            let now = rtime();
            if let Some(v) = p.preferred_until {
                b.msg_u32("preferred", preferred_left(v, now));
            }
            if let Some(v) = p.valid_until {
                b.msg_u32("valid", valid_left(v, now));
            }
            b.msg_string("class", &p.class);
            let c = b.msg_open_table("assigned");
            for (name, addr, len) in &p.assigned {
                let d = b.msg_open_table(name);
                put_ip(b, "address", (*addr).into(), None);
                b.msg_u32("mask", *len as u32);
                b.msg_close(d);
            }
            b.msg_close(c);
            b.msg_close(t);
        }
    }
}

impl Interface {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            ..Default::default()
        }
    }

    /// Read live elapsed time without searching a second name-keyed list.
    /// Standalone status probes supply uptime directly to the encoder.
    pub fn current_uptime(&self) -> u32 {
        self.started_at
            .map(|t| crate::clock::now().saturating_sub(t) as u32)
            .unwrap_or(0)
    }

    /// The daemon supplies current uptime and its global delegated-prefix
    /// view; every other field is read directly from this interface.
    pub fn dump_status_with(&self, b: &mut BlobBuf, uptime: u32, proto_prefixes: &[Prefix]) {
        b.msg_bool("up", self.state == State::Up);
        b.msg_bool("pending", self.state == State::Setup);
        b.msg_bool("available", self.available);
        b.msg_bool("autostart", self.autostart);
        b.msg_bool("dynamic", self.dynamic);

        if self.state == State::Up {
            b.msg_u32("uptime", uptime);
            if let Some(d) = &self.l3_device {
                b.msg_string("l3_device", d);
            }
        }
        if let Some(p) = &self.proto {
            b.msg_string("proto", p);
        }
        if let Some(d) = &self.device {
            b.msg_string("device", d);
        }

        if self.state == State::Up {
            if self.updated != 0 {
                let a = b.msg_open_array("updated");
                if self.updated & updated::ADDRESS != 0 {
                    b.msg_string("", "addresses");
                }
                if self.updated & updated::ROUTE != 0 {
                    b.msg_string("", "routes");
                }
                if self.updated & updated::PREFIX != 0 {
                    b.msg_string("", "prefixes");
                }
                if self.updated & updated::DATA != 0 {
                    b.msg_string("", "data");
                }
                b.msg_close(a);
            }
            if self.ip4table != 0 {
                b.msg_u32("ip4table", self.ip4table);
            }
            if self.ip6table != 0 {
                b.msg_u32("ip6table", self.ip6table);
            }
            b.msg_u32("metric", self.metric);
            b.msg_u32("dns_metric", self.dns_metric);
            b.msg_bool("delegation", !self.proto_ip.no_delegation);
            if self.assignment_weight != 0 {
                b.msg_u32("ip6weight", self.assignment_weight);
            }

            self.dump_ip_block(b, Some(proto_prefixes));

            let inactive = b.msg_open_table("inactive");
            self.dump_ip_block(b, None);
            b.msg_close(inactive);
        }

        let a = b.msg_open_table("data");
        if let Some(z) = &self.zone {
            b.msg_string("zone", z);
        }
        for (name, value) in &self.data {
            owrt_ubus::convert::json_to_fields(b, name, value);
        }
        b.msg_close(a);

        if !self.errors.is_empty() {
            let e = b.msg_open_array("errors");
            for err in &self.errors {
                let t = b.msg_open_table("");
                b.msg_string("subsystem", &err.subsystem);
                b.msg_string("code", &err.code);
                if !err.data.is_empty() {
                    let d = b.msg_open_array("data");
                    for v in &err.data {
                        b.msg_string("", v);
                    }
                    b.msg_close(d);
                }
                b.msg_close(t);
            }
            b.msg_close(e);
        }
    }

    /// Both views emit each list in config-then-protocol order. Only the
    /// enabled view has a prefix section, even when its live slice is empty.
    fn dump_ip_block(&self, b: &mut BlobBuf, proto_prefixes: Option<&[Prefix]>) {
        let enabled = proto_prefixes.is_some();
        let a = b.msg_open_array("ipv4-address");
        self.config_ip.dump_addresses(b, false, enabled);
        self.proto_ip.dump_addresses(b, false, enabled);
        b.msg_close(a);
        let a = b.msg_open_array("ipv6-address");
        self.config_ip.dump_addresses(b, true, enabled);
        self.proto_ip.dump_addresses(b, true, enabled);
        b.msg_close(a);
        if let Some(prefixes) = proto_prefixes {
            self.dump_prefix_block(b, prefixes);
        }
        let a = b.msg_open_array("route");
        self.config_ip.dump_routes(b, enabled);
        self.proto_ip.dump_routes(b, enabled);
        b.msg_close(a);
        let a = b.msg_open_array("dns-server");
        self.config_ip.dump_dns_servers(b, enabled);
        self.proto_ip.dump_dns_servers(b, enabled);
        b.msg_close(a);
        let a = b.msg_open_array("dns-search");
        self.config_ip.dump_dns_search(b, enabled);
        self.proto_ip.dump_dns_search(b, enabled);
        b.msg_close(a);
        let a = b.msg_open_array("neighbors");
        self.config_ip.dump_neighbors(b, enabled);
        self.proto_ip.dump_neighbors(b, enabled);
        b.msg_close(a);
    }

    fn dump_prefix_block(&self, b: &mut BlobBuf, proto_prefixes: &[Prefix]) {
        let a = b.msg_open_array("ipv6-prefix");
        IpSettings::dump_prefixes(b, &self.config_ip.prefixes);
        IpSettings::dump_prefixes(b, proto_prefixes);
        b.msg_close(a);
        let a = b.msg_open_array("ipv6-prefix-assignment");
        for p in &self.prefix_assignments {
            let t = b.msg_open_table("");
            put_ip(b, "address", p.addr.into(), None);
            b.msg_u32("mask", p.length as u32);
            let now = rtime();
            if let Some(v) = p.preferred_until {
                b.msg_u32("preferred", preferred_left(v, now));
            }
            if let Some(v) = p.valid_until {
                b.msg_u32("valid", valid_left(v, now));
            }
            let c = b.msg_open_table("local-address");
            if let Some((addr, len)) = &p.local {
                put_ip(b, "address", (*addr).into(), None);
                b.msg_u32("mask", *len as u32);
            }
            b.msg_close(c);
            b.msg_close(t);
        }
        b.msg_close(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::{parse, Json};

    #[test]
    fn ip_formatting_matches_std_display() {
        let cases: &[IpAddr] = &[
            "0.0.0.0".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
            "192.168.1.1".parse().unwrap(),
            "255.255.255.255".parse().unwrap(),
            "10.0.99.100".parse().unwrap(),
            "::".parse().unwrap(),
            "::1".parse().unwrap(),
            "::2".parse().unwrap(),
            "::1:2".parse().unwrap(),
            "::ffff:192.0.2.1".parse().unwrap(),
            "::ffff:0.0.0.0".parse().unwrap(),
            "::ffff:255.255.255.255".parse().unwrap(),
            "2001:db8::1".parse().unwrap(),
            "2001:db8:0:1::1".parse().unwrap(),
            "2001:db8::1:0:0:1".parse().unwrap(),
            "1:0:0:2:0:0:0:3".parse().unwrap(),
            "1:0:0:2:0:0:3:4".parse().unwrap(),
            "fe80::1".parse().unwrap(),
            "fe80::a:b:c:d".parse().unwrap(),
            "1:2:3:4:5:6:7:8".parse().unwrap(),
            "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff".parse().unwrap(),
            "1:0:2:0:3:0:4:0".parse().unwrap(),
            "1::".parse().unwrap(),
        ];
        for &addr in cases {
            for mask in [None, Some(0), Some(24), Some(64), Some(128)] {
                let mut b = BlobBuf::new();
                put_ip(&mut b, "a", addr, mask);
                let got = owrt_ubus::blob::fields(b.payload())
                    .next()
                    .and_then(|f| f.as_str())
                    .unwrap();
                let expected = match mask {
                    Some(m) => format!("{addr}/{m}"),
                    None => format!("{addr}"),
                };
                assert_eq!(got, expected, "addr={addr:?} mask={mask:?}");
            }
        }
    }

    #[test]
    fn named_lookup_preserves_first_match_and_tracks_list_changes() {
        for count in [0, 1, 2, 3, 32, 128] {
            let mut interfaces: Vec<_> = (0..count)
                .map(|n| Interface::new(&format!("interface{n:03}")))
                .collect();
            for n in 0..=count {
                let name = format!("interface{n:03}");
                let found = find_by_name(&interfaces, &name);
                assert_eq!(
                    found.map(|i| i.name.as_str()),
                    (n < count).then_some(name.as_str())
                );
            }
            for missing in ["", "Interface000", "interface", "interface000x", "z"] {
                assert!(find_by_name(&interfaces, missing).is_none());
            }
            let mut first = Interface::new("duplicate");
            first.metric = 42;
            interfaces.push(first);
            interfaces.push(Interface::new("duplicate"));
            interfaces.sort_by(|a, b| a.name.cmp(&b.name));
            assert_eq!(find_by_name(&interfaces, "duplicate").unwrap().metric, 42);
            interfaces.remove(0);
            assert_eq!(find_by_name(&interfaces, "duplicate").unwrap().metric, 0);
            interfaces.retain(|i| i.name != "duplicate");
            assert!(find_by_name(&interfaces, "duplicate").is_none());
        }
    }

    fn json(i: &Interface) -> Json {
        let mut b = BlobBuf::new();
        i.dump_status_with(&mut b, 5, &i.proto_ip.prefixes);
        owrt_ubus::convert::fields_to_json(b.payload()).unwrap()
    }

    #[test]
    fn status_preserves_wire_types_order_and_omissions_in_each_state() {
        use owrt_ubus::blob::{
            fields,
            MsgType::{self, *},
        };

        const ADDRESSES: [&str; 2] = ["ipv4-address", "ipv6-address"];
        const PREFIXES: [&str; 2] = ["ipv6-prefix", "ipv6-prefix-assignment"];
        const REST: [&str; 4] = ["route", "dns-server", "dns-search", "neighbors"];
        let mut i = Interface::new("lan");
        i.available = true;
        i.l3_device = Some("br-lan".into());
        i.proto = Some("static".into());
        i.device = Some("br-lan".into());
        for (state, updates, values) in [
            (State::Down, 0, &[][..]),
            (State::Setup, 15, &[]),
            (State::Teardown, 15, &[]),
            (State::Up, 0, &[]),
            (State::Up, updated::ADDRESS, &["addresses"]),
            (
                State::Up,
                updated::ROUTE | updated::DATA,
                &["routes", "data"],
            ),
            (State::Up, 15, &["addresses", "routes", "prefixes", "data"]),
        ] {
            i.state = state;
            i.updated = updates;
            let mut b = BlobBuf::new();
            i.dump_status_with(&mut b, 77, &[]);
            let mut rows = fields(b.payload());
            let mut take = |name: &str, ty: MsgType| {
                let row = rows.next().unwrap();
                assert_eq!((row.name, row.ty), (name, ty as u32), "{state:?}");
                row
            };
            let up = state == State::Up;
            for (key, value) in [
                ("up", up),
                ("pending", state == State::Setup),
                ("available", true),
                ("autostart", false),
                ("dynamic", false),
            ] {
                assert_eq!(take(key, Int8).as_bool(), Some(value));
            }
            if up {
                assert_eq!(take("uptime", Int32).as_u32(), Some(77));
                assert_eq!(take("l3_device", String).as_str(), Some("br-lan"));
            }
            assert_eq!(take("proto", String).as_str(), Some("static"));
            assert_eq!(take("device", String).as_str(), Some("br-lan"));
            if up {
                if !values.is_empty() {
                    assert!(fields(take("updated", Array).data)
                        .map(|f| (f.name, f.as_str().unwrap()))
                        .eq(values.iter().map(|&value| ("", value))));
                }
                assert_eq!(take("metric", Int32).as_u32(), Some(0));
                assert_eq!(take("dns_metric", Int32).as_u32(), Some(0));
                assert!(take("delegation", Int8).as_bool().unwrap());
                for key in ADDRESSES.into_iter().chain(PREFIXES).chain(REST) {
                    assert!(take(key, Array).data.is_empty());
                }
                let inactive = fields(take("inactive", Table).data);
                assert!(inactive.map(|f| (f.name, f.ty, f.data.len())).eq(ADDRESSES
                    .into_iter()
                    .chain(REST)
                    .map(|key| (key, Array as u32, 0))));
            }
            assert!(take("data", Table).data.is_empty());
            assert!(rows.next().is_none());
        }
    }

    fn lists(status: &Json, name: &str, active: &str, inactive: &str) {
        assert_eq!(status.get(name), Some(&parse(active).unwrap()));
        assert_eq!(
            status.get("inactive").unwrap().get(name),
            Some(&parse(inactive).unwrap())
        );
    }

    #[test]
    fn config_precedes_protocol_until_the_address_moves_to_inactive() {
        let mut i = Interface::new("lan");
        i.state = State::Up;
        i.config_ip
            .addresses
            .push(Address::new("192.168.1.1".parse().unwrap(), 24));
        i.proto_ip
            .addresses
            .push(Address::new("10.0.0.1".parse().unwrap(), 8));
        lists(
            &json(&i),
            "ipv4-address",
            r#"[{"address":"192.168.1.1","mask":24},{"address":"10.0.0.1","mask":8}]"#,
            "[]",
        );
        i.config_ip.addresses[0].enabled = false;
        lists(
            &json(&i),
            "ipv4-address",
            r#"[{"address":"10.0.0.1","mask":8}]"#,
            r#"[{"address":"192.168.1.1","mask":24}]"#,
        );
    }

    #[test]
    fn daemon_status_overrides_uptime_and_protocol_prefixes_without_mutating_state() {
        let prefix = |address: &str| Prefix {
            addr: address.parse().unwrap(),
            length: 64,
            preferred_until: None,
            valid_until: None,
            class: "wan6".into(),
            assigned: Vec::new(),
        };
        let mut i = Interface::new("wan6");
        i.state = State::Up;
        i.started_at = Some(1);
        i.config_ip.prefixes.push(prefix("fd00:1::"));
        i.proto_ip.prefixes.push(prefix("2001:db8:1::"));
        i.proto_ip
            .addresses
            .push(Address::new("2001:db8::1".parse().unwrap(), 64));
        let mut current = prefix("2001:db8:2::");
        current
            .assigned
            .push(("lan".into(), "2001:db8:2::".parse().unwrap(), 64));
        let mut b = BlobBuf::new();
        i.dump_status_with(&mut b, 77, &[current]);
        let j = owrt_ubus::convert::fields_to_json(b.payload()).unwrap();
        assert_eq!(j.get("uptime"), Some(&Json::Int(77)));
        let Some(Json::Array(prefixes)) = j.get("ipv6-prefix") else {
            panic!("missing prefixes")
        };
        assert_eq!(prefixes.len(), 2);
        assert_eq!(
            prefixes[0].get("address").and_then(Json::as_str),
            Some("fd00:1::")
        );
        assert_eq!(
            prefixes[1].get("address").and_then(Json::as_str),
            Some("2001:db8:2::")
        );
        assert!(prefixes[1].get("assigned").unwrap().get("lan").is_some());
        assert_eq!(i.started_at, Some(1));
        assert_eq!(
            i.proto_ip.prefixes[0].addr,
            "2001:db8:1::".parse::<Ipv6Addr>().unwrap()
        );
        assert_eq!(i.proto_ip.addresses.len(), 1);
        // An empty live prefix view removes stale delegated prefixes, while
        // configuration-owned prefixes and the base interface remain intact.
        b.reset();
        i.dump_status_with(&mut b, 78, &[]);
        let j = owrt_ubus::convert::fields_to_json(b.payload()).unwrap();
        let Some(Json::Array(prefixes)) = j.get("ipv6-prefix") else {
            panic!("missing prefixes")
        };
        assert_eq!(prefixes.len(), 1);
        i.state = State::Down;
        b.reset();
        i.dump_status_with(&mut b, 79, &[]);
        let j = owrt_ubus::convert::fields_to_json(b.payload()).unwrap();
        assert!(j.get("uptime").is_none() && j.get("ipv6-prefix").is_none());
    }

    #[test]
    fn default_route_needs_both_policy_and_install_state_to_move_to_inactive() {
        // Source always appears but optional numeric fields require their flags.
        const DEFAULT: &str =
            r#"[{"target":"0.0.0.0","mask":0,"nexthop":"10.0.0.2","source":"0.0.0.0/0"}]"#;
        const SUBNET: &str =
            r#"[{"target":"10.9.0.0","mask":24,"nexthop":"10.0.0.2","source":"0.0.0.0/0"}]"#;
        let mut i = Interface::new("wan");
        i.state = State::Up;
        let gateway = "10.0.0.2".parse().unwrap();
        i.proto_ip
            .routes
            .push(Route::new("0.0.0.0".parse().unwrap(), 0, gateway));
        lists(&json(&i), "route", DEFAULT, "[]");

        i.proto_ip.no_defaultroute = true;
        i.proto_ip
            .routes
            .push(Route::new("10.9.0.0".parse().unwrap(), 24, gateway));
        // An enabled default is absent on both sides under this policy.
        lists(&json(&i), "route", SUBNET, "[]");
        i.proto_ip.routes[0].enabled = false;
        lists(&json(&i), "route", SUBNET, DEFAULT);
    }

    #[test]
    fn route_order_compares_the_vlist_key_not_the_nexthop_or_ip_variant() {
        use std::cmp::Ordering::{Equal, Less};
        let mut a = Route::new(
            "32.1.13.184".parse().unwrap(),
            24,
            "0.0.0.0".parse().unwrap(),
        );
        let mut b = a.clone();
        b.nexthop = "192.0.2.1".parse().unwrap();
        assert_eq!(route_order(&a, &b), Equal);
        // Shorter equal byte prefix first; the family tag isn't a key.
        b.target = "2001:db8::".parse().unwrap();
        assert_eq!(route_order(&a, &b), Less);
        b.target = "::1".parse().unwrap();
        assert_eq!(route_order(&b, &a), Less);
        // Each earlier key overrides the current result, on a tie above it.
        b.source = "192.0.2.1".parse().unwrap();
        assert_eq!(route_order(&a, &b), Less);
        a.table = 1;
        assert_eq!(route_order(&b, &a), Less);
        b.sourcemask = 24;
        assert_eq!(route_order(&a, &b), Less);
        b.flags = devroute::METRIC;
        assert_eq!(route_order(&b, &a), Less);
        b.metric = 5;
        assert_eq!(route_order(&a, &b), Less);
        b.mask = 25;
        assert_eq!(route_order(&b, &a), Less);
    }

    #[test]
    fn delegation_is_the_negation_of_no_delegation() {
        let mut i = Interface::new("lan");
        i.state = State::Up;
        assert_eq!(json(&i).get("delegation"), Some(&Json::Bool(true)));
        i.proto_ip.no_delegation = true;
        assert_eq!(json(&i).get("delegation"), Some(&Json::Bool(false)));
    }

    #[test]
    fn an_unassigned_prefix_still_prints_an_empty_local_address_table() {
        let mut i = Interface::new("lan");
        i.state = State::Up;
        i.prefix_assignments.push(PrefixAssignment {
            addr: "2001:db8::".parse().unwrap(),
            length: 64,
            preferred_until: Some(rtime() + 1800),
            valid_until: Some(rtime() + 3600),
            local: None,
            route: None,
            owner: None,
        });
        let j = json(&i);
        let [row] = j.get("ipv6-prefix-assignment").unwrap().as_array().unwrap() else {
            panic!()
        };
        assert_eq!(row.get("local-address"), Some(&Json::Object(vec![])));
    }

    #[test]
    fn errors_are_appended_after_data() {
        let mut i = Interface::new("lan");
        i.errors.push(IfaceError {
            subsystem: "interface".into(),
            code: "NO_DEVICE".into(),
            data: vec![],
        });
        let j = json(&i);
        let Json::Object(rows) = j else { panic!() };
        let [.., (data, values), (errors, list)] = rows.as_slice() else {
            panic!()
        };
        assert_eq!((data.as_str(), errors.as_str()), ("data", "errors"));
        assert_eq!(values, &Json::Object(vec![]));
        assert_eq!(
            list,
            &parse(r#"[{"subsystem":"interface","code":"NO_DEVICE"}]"#).unwrap()
        );
    }
}
